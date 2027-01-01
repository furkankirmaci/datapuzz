//! Checks beyond the format: do the tests pass, and is anything shared where people do not see it?

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, anyhow, bail};

use crate::enforce::is_setup;
use crate::hidden::hidden_text;
use crate::piece::{Basis, EXTENSION, Intent, Piece, Rel};
use crate::policy::{self, Policy};
use crate::puzzle::Puzzle;
use crate::record;
use crate::sign::{KEY_LABEL, Signers};

/// Notes about pieces, as (piece name, what happened).
pub type Notes = Vec<(String, String)>;

/// What an audit looks at, apart from the pieces themselves.
#[derive(Debug, Default)]
pub struct Rules {
    /// Tests that may run, word for word. Agents write them, so a person decides which ones run.
    pub run: Vec<String>,
    /// Every claim needs a test that passed.
    pub tested: bool,
    /// A test counts only if it fails in this git revision.
    pub before: Option<String>,
    pub signers: Option<Signers>,
    /// Run the tests that the policy allows, too.
    pub tests: bool,
    /// Look for hidden text, and for changes since this git revision that no piece names.
    pub since: Option<String>,
    /// The agent that works in a copy from `datapuzz run`. Its new pieces need no signature yet, because
    /// `run` signs them later, with a key that the agent does not have. And it may not change protected files.
    pub agent: Option<String>,
}

/// The puzzle with everything that was found. The mistakes are in `puzzle.problems`.
#[derive(Debug, Default)]
pub struct Audit {
    pub puzzle: Puzzle,
    pub unseen: Vec<String>,
    pub passed: BTreeSet<String>,
    /// Tests that were not run, as (piece name, command).
    pub skipped: Notes,
    /// Tests that also pass in the revision before the change.
    pub weak: Notes,
    /// Tests of bugs that no longer succeed, because the bug is gone.
    pub fixed: Notes,
    pub signatures: bool,
    /// What a person should know, although it is not wrong.
    pub notes: Vec<String>,
    pub strict: bool,
}

pub fn audit(dir: &Path, root: Option<&Path>, rules: &Rules) -> Result<Audit> {
    let mut out = Audit {
        puzzle: Puzzle::load_since(dir, root, rules.since.as_deref().unwrap_or("HEAD"))?,
        ..Audit::default()
    };
    // A wrong path must not look like a passed audit.
    if out.puzzle.pieces.is_empty() && out.puzzle.problems.is_empty() {
        bail!("no pieces (NAME.puzz.md) in {}. Is it the right folder?", dir.display());
    }
    let base = root.unwrap_or(Path::new("."));
    // With a revision, the rules are those from before the change. So nobody can loosen them for it.
    let since = rules.since.as_deref();
    let first = since == Some("HEAD") && no_commits(base)?;
    let policy = match since {
        // Nothing to compare with, and nobody could have loosened anything.
        Some(_) if first => Policy::load(base)?,
        Some(since) => {
            let old = old_file(base, since, policy::FILE)?;
            let now = fs::read_to_string(base.join(policy::FILE)).unwrap_or_default();
            if old.as_deref().unwrap_or_default().replace("\r\n", "\n") != now.replace("\r\n", "\n") {
                out.notes
                    .push(format!("{} differs from {since}. The rules in {since} were used", policy::FILE));
            }
            old.map(|t| Policy::parse(&t)).transpose()?.unwrap_or_default()
        }
        None => Policy::load(base)?,
    };
    let own_signers = match (&rules.signers, &policy.signers) {
        (None, Some(file)) => {
            let text = match since {
                Some(since) if !first => old_file(base, since, file)?,
                _ => fs::read_to_string(base.join(file)).ok(),
            };
            Some(Signers::parse(&text.with_context(|| format!("cannot read the signers file {file}"))?)?)
        }
        _ => None,
    };
    // Before the tests, which can leave files behind.
    if let Some(since) = since {
        let (unseen, notes) = changes(dir, base, since, &policy, rules.agent.is_some())?;
        out.unseen = unseen;
        out.notes.extend(notes);
        out.strict = true;
    }
    let (mut tests, mut of_bugs): (Notes, BTreeSet<(String, String)>) = Default::default();
    for p in out.puzzle.live() {
        for b in &p.basis {
            if let Basis::Test(command) | Basis::BugTest(command) = b {
                tests.push((p.name.clone(), command.clone()));
                if matches!(b, Basis::BugTest(_)) {
                    of_bugs.insert((p.name.clone(), command.clone()));
                }
            }
        }
    }
    let (tests, skipped): (Notes, Notes) = tests
        .into_iter()
        .partition(|(_, c)| rules.run.contains(c) || (rules.tests && policy.tests.contains(c)));
    out.skipped = skipped;
    let commands: BTreeSet<&String> = tests.iter().map(|(_, c)| c).collect();
    let mut failed = BTreeMap::new();
    for command in commands {
        match run(command, base, &policy) {
            None => drop(out.passed.insert(command.clone())),
            Some(problem) => drop(failed.insert(command, problem)),
        }
    }
    let mut good = out.passed.clone();
    if let Some(before) = &rules.before {
        let weak = passing_in(&out.passed, base, before, &policy, true)?;
        good.retain(|c| !weak.contains(c));
        out.weak = tests.iter().filter(|(_, c)| weak.contains(c)).cloned().collect();
    }
    // The test of a bug fails once the bug is gone. Then it must have succeeded before the change.
    let gone: Notes =
        tests.iter().filter(|t| of_bugs.contains(t) && failed.contains_key(&t.1)).cloned().collect();
    if !gone.is_empty() {
        let revision = rules.before.as_deref().or(since).unwrap_or("HEAD");
        let commands = gone.iter().map(|(_, c)| c.clone()).collect();
        let (shown, why) = match passing_in(&commands, base, revision, &policy, false) {
            Ok(shown) => (shown, format!("nor in {revision}, so it does not show a bug")),
            Err(e) => (BTreeSet::new(), format!("and {revision} cannot be looked at: {e}")),
        };
        for (name, command) in gone {
            // A piece that was there already was checked when it was new.
            if shown.contains(&command) || is_from(dir, base, revision, &name) {
                out.fixed.push((name, command));
            } else {
                let now = &failed[&command];
                let problem = format!("the bug-test `{command}` does not succeed now ({now}), {why}");
                out.puzzle.problems.push((name, problem));
            }
        }
    }
    if rules.tested {
        let bad = untested(&out.puzzle, &|name, command| {
            good.contains(command) || out.fixed.iter().any(|(n, c)| n == name && c == command)
        });
        out.puzzle.problems.extend(bad);
    }
    for (name, command) in tests.iter().filter(|t| !of_bugs.contains(t)) {
        if let Some(problem) = failed.get(command) {
            out.puzzle.problems.push((name.clone(), format!("the test `{command}` failed: {problem}")));
        }
    }
    if let Some(signers) = rules.signers.as_ref().or(own_signers.as_ref()) {
        let record = record::Record::load(dir)?;
        let later = |p: &&Piece| {
            rules.agent.as_ref() == Some(&p.by)
                && record.of(&p.name).is_none()
                && !dir.join(format!("{}{EXTENSION}.sig", p.name)).exists()
        };
        let (later, now): (Vec<&Piece>, Vec<&Piece>) = out.puzzle.pieces.values().partition(later);
        out.notes.extend(later.iter().map(|p| {
            format!("{}: is not signed yet. That is not your task: `datapuzz run` does it with --key", p.name)
        }));
        let old = signers.not_post_quantum();
        if !old.is_empty() {
            out.notes.push(format!(
                "the signers file has old keys, which a quantum computer could break, of: {}. Make new ones with \
                 `datapuzz key`",
                old.join(", ")
            ));
        }
        let bad = signers.check(dir, now.into_iter());
        out.puzzle.problems.extend(bad);
        out.signatures = true;
    } else if out.strict && policy.agents.is_some() {
        out.notes.push(
            "without signatures, an agent can write as somebody else and so get around the rules for agents"
                .into(),
        );
    }
    Ok(out)
}

/// Whether the piece was there in this git revision already.
fn is_from(dir: &Path, root: &Path, revision: &str, piece: &str) -> bool {
    let file = format!("{piece}{EXTENSION}");
    let old = match place(dir, root) {
        Some(place) => old_file(root, revision, &place.join(file).to_string_lossy().replace('\\', "/")),
        None => old_file(dir, revision, &file),
    };
    old.is_ok_and(|old| old.is_some())
}

/// The tests that pass in an older revision. Files that a command names and that were not there are taken from
/// now, because the test itself is often new. With `newest`, all files that it names are.
fn passing_in(
    commands: &BTreeSet<String>,
    root: &Path,
    revision: &str,
    policy: &Policy,
    newest: bool,
) -> Result<BTreeSet<String>> {
    let commit =
        git(root, &["rev-parse", "--verify", "--end-of-options", &format!("{revision}^{{commit}}")])?;
    let commit = commit.first().context("no such revision")?.trim().to_string();
    let prefix = git(root, &["rev-parse", "--show-prefix"])?;
    let prefix = prefix.first().map(|p| p.trim().to_string()).unwrap_or_default();
    let mut passing = BTreeSet::new();
    for command in commands {
        let old = private_dir("old")?;
        let path = old.to_string_lossy().into_owned();
        git(root, &["worktree", "add", "-q", "--detach", &path, &commit])?;
        let base = old.join(&prefix);
        let copied = command
            .split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '=' | ':'))
            .filter(|w| {
                !w.is_empty() && !w.contains("..") && Path::new(w).is_relative() && root.join(w).is_file()
            })
            .filter(|w| newest || !base.join(w).exists())
            .try_for_each(|w| {
                let to = base.join(w);
                fs::create_dir_all(to.parent().unwrap_or(&base))?;
                fs::copy(root.join(w), to).map(drop)
            });
        if copied.is_ok() && run(command, &base, policy).is_none() {
            passing.insert(command.clone());
        }
        git(root, &["worktree", "remove", "--force", &path])?;
        copied?;
    }
    Ok(passing)
}

/// The command in `cmd` on Windows, and in `sh` elsewhere.
pub(crate) fn shell(command: &str) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut shell = Command::new("cmd");
        shell.raw_arg(format!("/D /S /C \"{command}\""));
        shell
    }
    #[cfg(not(windows))]
    {
        let mut shell = Command::new("sh");
        shell.arg("-c").arg(command);
        shell
    }
}

/// Runs a test, and says what went wrong, if anything.
fn run(command: &str, root: &Path, policy: &Policy) -> Option<String> {
    // Into a file, because a program that the test leaves behind would keep a pipe open.
    let path = match private_dir("output") {
        Ok(dir) => dir,
        Err(e) => return Some(e.to_string()),
    };
    let start = || -> Result<_> {
        let file = path.join("output");
        let out = fs::File::create(&file)?;
        let mut shell = shell(command);
        policy.limit(&mut shell);
        shell.current_dir(root).stdin(Stdio::null()).stdout(out.try_clone()?).stderr(out);
        let status = policy.wait(&mut shell.spawn()?)?;
        Ok((status, fs::read(file)?))
    };
    let result = start();
    let _ = fs::remove_dir_all(&path);
    match result {
        Err(e) => Some(e.to_string()),
        Ok((None, _)) => Some(format!("stopped after {} seconds", policy.timeout.unwrap_or_default())),
        Ok((Some(status), _)) if status.success() => None,
        Ok((Some(status), text)) => {
            let text = String::from_utf8_lossy(&text);
            let last = text.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("no output");
            Some(format!("{} ({status})", last.trim()))
        }
    }
}

/// A new temporary folder with a name that nobody can guess, and that other users cannot open.
pub(crate) fn private_dir(what: &str) -> Result<PathBuf> {
    let mut random = [0; 8];
    getrandom::fill(&mut random).map_err(|e| anyhow!("no random numbers from the system: {e}"))?;
    let path = std::env::temp_dir().join(format!("datapuzz-{what}-{:016x}", u64::from_ne_bytes(random)));
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(&path).with_context(|| format!("cannot create {}", path.display()))?;
    Ok(path)
}

/// A file as it was in a git revision, or `None` if it was not there.
pub(crate) fn old_file(root: &Path, revision: &str, path: &str) -> Result<Option<String>> {
    let path = path.trim_start_matches("./");
    if git(root, &["ls-tree", "-z", "--name-only", "--end-of-options", revision, "--", path])?.is_empty() {
        return Ok(None);
    }
    let text = git(root, &["show", "--end-of-options", &format!("{revision}:./{path}")])?;
    Ok(Some(text.concat()))
}

pub(crate) fn is_private_key(path: &Path) -> bool {
    let mut start = Vec::new();
    let read = fs::File::open(path).and_then(|f| f.take(KEY_LABEL.len() as u64).read_to_end(&mut start));
    read.is_ok() && start == KEY_LABEL.as_bytes()
}

/// Claims that no passing test backs. A finding or objection needs a test of its own. A decision or
/// result can also rest on claims that all have one.
/// `passed` takes the name of a piece and a command that it names.
pub fn untested(puzzle: &Puzzle, passed: &dyn Fn(&str, &str) -> bool) -> Notes {
    let mut good: BTreeSet<&str> = BTreeSet::new();
    loop {
        let before = good.len();
        for p in puzzle.pieces.values().filter(|p| p.intent.is_claim()) {
            let shows = |b: &Basis| matches!(b, Basis::Test(c) | Basis::BugTest(c) if passed(&p.name, c));
            let own = p.basis.iter().any(shows);
            let mut under = p
                .targets(Rel::BasedOn)
                .filter(|t| puzzle.pieces.get(*t).is_some_and(|t| t.intent.is_claim()))
                .peekable();
            let rests = matches!(p.intent, Intent::Decision | Intent::Result) && under.peek().is_some();
            if own || (rests && under.all(|t| good.contains(t))) {
                good.insert(&p.name);
            }
        }
        if good.len() == before {
            break;
        }
    }
    let open = puzzle.live().filter(|p| p.intent.is_claim() && !good.contains(p.name.as_str()));
    open.map(|p| (p.name.clone(), "no passing test backs this claim".into())).collect()
}

/// What pieces say about files.
#[derive(Default)]
pub(crate) struct Said {
    all: String,
    /// Without what they quote.
    own: String,
    /// What tasks say. They ask for a change, and do not tell that it was made.
    asked: String,
}

impl Said {
    pub fn add(&mut self, name: &str, text: &str) {
        let piece = Piece::parse(name, text);
        if piece.as_ref().is_ok_and(|p| p.intent == Intent::Task && !is_setup(p)) {
            self.asked += &format!("{text}\n");
            return;
        }
        let own = piece.map_or_else(|_| text.to_string(), |p| p.statements());
        self.all += &format!("{text}\n");
        self.own += &format!("{own}\n");
    }

    /// Whether a changed file is named. A new file may be named as evidence only, such as the saved output
    /// of a tool. If a file was there before, readers must be told that it changed.
    pub fn names(&self, path: &str, is_new: bool) -> bool {
        mentions(if is_new { &self.all } else { &self.own }, path.trim_end_matches('/'))
    }

    /// Why it does not count that a piece has the path, if one has it.
    pub fn hint(&self, path: &str) -> &'static str {
        if self.names(path, true) {
            ". To quote it is not enough: say what changed"
        } else if mentions(&self.asked, path.trim_end_matches('/')) {
            ". A task only asks for a change: say in another piece what changed"
        } else {
            ""
        }
    }
}

/// Whether `text` has `path` as a whole, and not as a part of a longer path.
fn mentions(text: &str, path: &str) -> bool {
    let part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '/' | '\\');
    text.match_indices(path).any(|(i, _)| {
        let (before, after) = (&text[..i], &text[i + path.len()..]);
        let before = before.strip_suffix("./").unwrap_or(before);
        let mut next = after.chars();
        let ends = match next.next() {
            Some('.') => !next.next().is_some_and(char::is_alphanumeric),
            Some(c) => !part(c),
            None => true,
        };
        ends && !before.ends_with(part) && !before.ends_with('.')
    })
}

pub(crate) fn git(root: &Path, args: &[&str]) -> Result<Vec<String>> {
    let out = Command::new("git").arg("-C").arg(root).args(args).output().context("cannot run git")?;
    if !out.status.success() {
        bail!("git: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(text.split('\0').filter(|s| !s.is_empty()).map(Into::into).collect())
}

/// Whether the repository has no commit at all, on any branch. An empty new branch does not count, or an agent
/// could get rid of everything that its work is compared with.
fn no_commits(root: &Path) -> Result<bool> {
    Ok(git(root, &["rev-list", "--all", "-n", "1"])?.concat().trim().is_empty())
}

/// The commits that are being merged into the last commit, if that is what `since` names.
fn merging(root: &Path, since: &str) -> Result<Vec<String>> {
    let commit =
        |r: &str| git(root, &["rev-parse", "--verify", "--end-of-options", &format!("{r}^{{commit}}")]);
    let path = git(root, &["rev-parse", "--git-path", "MERGE_HEAD"])?.concat();
    let heads = fs::read_to_string(root.join(path.trim_end_matches(['\n', '\r']))).unwrap_or_default();
    if heads.is_empty() || commit(since)? != commit("HEAD")? {
        return Ok(Vec::new());
    }
    Ok(heads.lines().map(Into::into).collect())
}

fn find_empty(dir: &Path, path: &str, ignored: &BTreeSet<String>, out: &mut Vec<String>) -> Result<()> {
    let mut empty = true;
    for entry in fs::read_dir(dir).with_context(|| format!("cannot open folder {}", dir.display()))? {
        let entry = entry?;
        empty = false;
        let name = entry.file_name();
        let below = format!("{path}{}/", name.to_string_lossy());
        if entry.file_type()?.is_dir() && name != OsStr::new(".git") && !ignored.contains(&below) {
            find_empty(&entry.path(), &below, ignored, out)?;
        }
    }
    if empty && !path.is_empty() {
        out.push(path.into());
    }
    Ok(())
}

/// Where the puzzle folder is in the project, as it is written. `None` if it is somewhere else.
fn place(dir: &Path, root: &Path) -> Option<PathBuf> {
    let clean = |p: &Path| -> Option<PathBuf> { Some(std::path::absolute(p).ok()?.components().collect()) };
    let (dir, root) = (clean(dir)?, clean(root)?);
    let inside = dir.strip_prefix(&root).ok()?;
    inside.components().all(|c| matches!(c, Component::Normal(_))).then(|| inside.to_path_buf())
}

/// Lists what people who read the pieces would miss: hidden text in them, other files in the puzzle
/// folder, and files and empty folders in the project that are new or changed since the git
/// revision `since` and that no piece since then names, or only pieces of authors who may not change them.
/// Files that git ignores are not looked at.
/// The second list has what is allowed, but good to know: protected files, and those that the policy ignores.
/// `in_run` is for the copy from `datapuzz run`, which rejects protected files. So there they are in the first list.
pub fn changes(
    dir: &Path,
    root: &Path,
    since: &str,
    policy: &Policy,
    in_run: bool,
) -> Result<(Vec<String>, Vec<String>)> {
    let (mut out, mut notes, mut skipped) = (Vec::new(), Vec::new(), Vec::new());
    // Before the first commit, everything is compared with an empty folder.
    let first = since == "HEAD" && no_commits(root)?;
    let empty =
        if first { git(root, &["hash-object", "-t", "tree", "--stdin"])?.concat() } else { String::new() };
    let since = if first { empty.trim() } else { since };
    let place = place(dir, root);
    // Behind a link, git would look for the old record in another place, and find nothing to compare.
    let mut above = place.iter().flat_map(|p| p.ancestors()).filter(|p| !p.as_os_str().is_empty());
    let is_link = |p: &Path| fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink());
    if above.any(|p| is_link(&root.join(p))) || is_link(dir) {
        out.push(format!("{}: is a link. The puzzle must be a real folder", dir.display()));
    }
    let was_in = |revision: &str, name: &str| match &place {
        // From the project, because the folder could have become a repository of its own.
        Some(place) => old_file(root, revision, &place.join(name).to_string_lossy().replace('\\', "/")),
        None => old_file(dir, revision, name),
    };
    let was = |name: &str| was_in(since, name);
    let mut names = BTreeSet::new();
    for entry in fs::read_dir(dir).with_context(|| format!("cannot open folder {}", dir.display()))? {
        names.insert(entry?.file_name().to_string_lossy().into_owned());
    }
    for name in &names {
        if let Some(piece) = name.strip_suffix(EXTENSION) {
            let text = fs::read_to_string(dir.join(name)).unwrap_or_default();
            let list = hidden_text(&text).into_iter().map(|h| format!("{piece}: {h}"));
            // A recorded piece cannot be corrected any more. So one from before is a note, not a mistake.
            let same = |old: String| old.replace("\r\n", "\n") == text.replace("\r\n", "\n");
            if list.len() > 0 && was(name)?.is_some_and(same) { notes.extend(list) } else { out.extend(list) }
        } else if name != "README.md"
            && name != record::FILE
            && !name.strip_suffix(".sig").is_some_and(|n| names.contains(n))
        {
            out.push(format!("{name}: is in the puzzle folder, but is not a piece"));
        }
    }

    // The record only grows. Without the file in the old revision there is nothing to compare.
    if let Some(old) = was(record::FILE)? {
        let now = fs::read_to_string(dir.join(record::FILE)).unwrap_or_default();
        let goes_on = |old: &str| old.lines().eq(now.lines().take(old.lines().count()));
        // In a merge it can also go on from the record of the other branch, if nothing from here is lost.
        let merged = || -> Result<bool> {
            if !record::Record::parse(&now).keeps(&record::Record::parse(&old)) {
                return Ok(false);
            }
            for other in merging(root, since)? {
                if was_in(&other, record::FILE)?.is_some_and(|r| goes_on(&r)) {
                    return Ok(true);
                }
            }
            Ok(false)
        };
        if !goes_on(&old) && !merged()? {
            out.push(format!("{}: entries from {since} were changed or removed", record::FILE));
        }
    }

    let prefix = git(root, &["rev-parse", "--show-prefix"])?;
    let prefix = prefix.first().map(|p| p.trim_end_matches('\n')).unwrap_or_default();
    let changed =
        ["diff", "--name-only", "-z", "--no-renames", "--relative", "--end-of-options", since, "--"];
    let mut paths: BTreeSet<String> = git(root, &changed)?.into_iter().collect();
    let mut known = changed;
    known[1] = "--diff-filter=a";
    let known = [&known[..1], &["--name-only"], &known[1..]].concat();
    let known: BTreeSet<String> = git(root, &known)?.into_iter().collect();
    let mut ignored = BTreeSet::new();
    let status = ["status", "--porcelain", "-z", "--no-renames", "-uall", "--ignored=matching", "--", "."];
    for line in git(root, &status)? {
        let (state, path) = line.split_at_checked(3).unwrap_or_default();
        let path = path.strip_prefix(prefix).unwrap_or(path).to_string();
        if state == "!! " {
            ignored.insert(path);
        } else {
            paths.insert(path);
        }
    }
    let mut empty = Vec::new();
    find_empty(root, "", &ignored, &mut empty)?;
    paths.extend(empty);

    let dir = fs::canonicalize(dir)?;
    let guide = include_str!("../GUIDE.md");
    // Only new and changed pieces count. An old one can name a file, but does not tell of this change.
    let mut said = Said::default();
    let mut authors = Vec::new();
    for path in paths.iter().filter(|p| p.ends_with(EXTENSION)) {
        let text = fs::read_to_string(root.join(path)).unwrap_or_default();
        let name = Path::new(path).file_name().unwrap_or_default().to_string_lossy();
        let name = name.trim_end_matches(EXTENSION);
        said.add(name, &text);
        // Signatures are checked only in the puzzle folder, so nobody else can speak for an author.
        let full = root.join(path);
        let here = full.parent().and_then(|p| fs::canonicalize(p).ok()).is_some_and(|p| p == dir);
        if let Some(Ok(piece)) = here.then(|| Piece::parse(name, &text)) {
            let mut own = Said::default();
            own.add(name, &text);
            authors.push((piece, own));
        }
    }
    for path in paths {
        let full = root.join(&path);
        let parent = full.parent().and_then(|p| fs::canonicalize(p).ok());
        if parent.is_some_and(|p| p == dir) {
            let is_guide = || {
                fs::read_to_string(&full)
                    .is_ok_and(|t| t.replace("\r\n", "\n") == guide.replace("\r\n", "\n"))
            };
            // The other files here were looked at above.
            if !path.ends_with("README.md") || is_guide() {
                continue;
            }
        }
        if is_private_key(&full) {
            out.push(format!(
                "{path}: is a private key. Move it out of the project, and make a new one if others saw it"
            ));
        }
        if policy.protects(&path) {
            if in_run {
                out.push(format!("{path}: is protected. Only a person may change it, so undo your change"));
                continue;
            }
            notes.push(format!("{path}: controls agents or checks, and was changed"));
        }
        if policy.ignores(&path) {
            skipped.push(path);
        } else if first {
            // What was in the folder before anybody used datapuzz cannot be told from new work.
        } else if !said.names(&path, !known.contains(&path)) {
            let what = if path.ends_with('/') { "folder" } else { "file" };
            out.push(format!("{path}: no new piece names this new or changed {what}{}", said.hint(&path)));
        } else if policy.agents.is_some() && path != policy::FILE {
            // The rules themselves stay a note. Otherwise a person who is not in them could never be added.
            let is_new = !known.contains(&path);
            let by: Vec<_> = authors.iter().filter(|(_, s)| s.names(&path, is_new)).map(|(p, _)| p).collect();
            if !by.iter().any(|p| policy.allows(&p.by, &path) || is_setup(p)) {
                let by: BTreeSet<_> = by.iter().map(|p| p.by.as_str()).collect();
                let by = by.into_iter().collect::<Vec<_>>().join(", ");
                let why = if by.is_empty() {
                    "no piece in the puzzle folder names it, as the rules for agents ask".into()
                } else {
                    format!("only {by} named it, and may not change it by the rules in {}", policy::FILE)
                };
                out.push(format!("{path}: {why}"));
            }
        }
    }
    if first {
        notes.push(
            "there is no commit yet, so nothing tells which files are new. They are not checked".into(),
        );
    }
    if !skipped.is_empty() {
        notes.push(format!("not checked, because the policy ignores them: {}", skipped.join(", ")));
    }
    Ok((out, notes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unseen(dir: &Path, root: &Path, since: &str) -> Result<Vec<String>> {
        changes(dir, root, since, &Policy::default(), false).map(|c| c.0)
    }

    #[test]
    fn paths_are_matched_as_a_whole() {
        for text in ["x.src/a.py", "../src/a.py", "old\\src/a.py"] {
            assert!(!mentions(text, "src/a.py"), "{text}");
        }
        for text in ["see src/a.py.", "`./src/a.py`", "source src/a.py: \"x\""] {
            assert!(mentions(text, "src/a.py"), "{text}");
        }
        for text in ["old/src/a.py", "src/a.pyc", "src/a.py.bak", "src/a"] {
            assert!(!mentions(text, "src/a.py"), "{text}");
        }
    }

    #[test]
    fn tests_run_only_if_allowed_and_must_show_the_change() {
        let root = std::env::temp_dir().join(format!("datapuzz-tests-{}", std::process::id()));
        let dir = root.join("p");
        fs::create_dir_all(&dir).unwrap();
        let piece = |name: &str, command: &str| {
            let text = format!(
                "---\nby: a\nintent: finding\nconfidence: low\n---\nx\n## Basis\n- test: `{command}`\n"
            );
            fs::write(dir.join(format!("{name}.puzz.md")), text).unwrap();
        };
        assert!(audit(&dir, Some(&root), &Rules::default()).is_err(), "there are no pieces");
        fs::write(root.join("a.txt"), "old").unwrap();
        git(&root, &["init", "-q"]).unwrap();
        git(&root, &["add", "."]).unwrap();
        let who = ["-c", "user.name=t", "-c", "user.email=t@t.invalid", "-c", "commit.gpgsign=false"];
        git(&root, &[&who[..], &["commit", "-qm", "x"]].concat()).unwrap();
        fs::write(root.join("a.txt"), "new").unwrap();
        // The change shows only through a script that does not name the changed file.
        let (script, real) = if cfg!(windows) {
            ("@findstr new a.txt >nul", r"call .\check.cmd")
        } else {
            ("grep -q new a.txt", "sh check.cmd")
        };
        fs::write(root.join("check.cmd"), script).unwrap();
        piece("real", real);
        piece("empty", "exit 0");
        piece("bad", "echo why && exit 3");
        piece("other", "exit 0 ");
        let run = vec![real.into(), "exit 0".into(), "echo why && exit 3".into()];
        let mut rules = Rules { run, tested: true, ..Rules::default() };
        let names = |a: &Audit, part: &str| {
            let list = a.puzzle.problems.iter().filter(|(_, t)| t.contains(part));
            list.map(|(n, _)| n.clone()).collect::<Vec<_>>()
        };
        let a = audit(&dir, Some(&root), &rules).unwrap();
        assert_eq!(a.skipped, [("other".to_string(), "exit 0 ".to_string())]);
        assert_eq!(names(&a, "failed: why"), ["bad"]);
        assert_eq!(names(&a, "no passing test"), ["bad", "other"]);
        rules.before = Some("HEAD".into());
        let a = audit(&dir, Some(&root), &rules).unwrap();
        assert_eq!(a.weak, [("empty".to_string(), "exit 0".to_string())]);
        assert_eq!(names(&a, "no passing test"), ["bad", "empty", "other"]);
        rules.before = Some("no-such".into());
        assert!(audit(&dir, Some(&root), &rules).is_err());
        assert_eq!(audit(&dir, Some(&root), &Rules::default()).unwrap().skipped.len(), 4);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_test_of_a_bug_may_fail_once_it_is_fixed() {
        let root = std::env::temp_dir().join(format!("datapuzz-bugs-{}", std::process::id()));
        let dir = root.join("p");
        fs::create_dir_all(&dir).unwrap();
        let write = |path: &str, text: &str| fs::write(root.join(path), text).unwrap();
        let who = ["-c", "user.name=t", "-c", "user.email=t@t.invalid", "-c", "commit.gpgsign=false"];
        let commit = || {
            git(&root, &["add", "."]).unwrap();
            git(&root, &[&who[..], &["commit", "-qm", "x"]].concat()).unwrap();
        };
        let find = if cfg!(windows) { "findstr" } else { "grep -q" };
        let (bug, never) = (format!("{find} bad a.txt"), format!("{find} nothing a.txt"));
        let piece = |name: &str, kind: &str, command: &str| {
            let head = "---\nby: a\nintent: finding\nconfidence: low\n---\nI changed a.txt.\n## Basis\n";
            write(&format!("p/{name}.puzz.md"), &format!("{head}- {kind}: `{command}`\n"));
        };
        let look = |before: Option<&str>| {
            let run = vec![bug.clone(), never.clone()];
            let rules = Rules { run, tested: true, before: before.map(Into::into), ..Rules::default() };
            let a = audit(&dir, Some(&root), &rules).unwrap();
            let names = |list: &Notes| list.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>().join(" ");
            (names(&a.puzzle.problems), names(&a.fixed), names(&a.weak))
        };
        let is = |a: &str, b: &str, c: &str| (a.to_string(), b.to_string(), c.to_string());
        write("a.txt", "bad");
        piece("bug", "bug-test", &bug);
        // Without git there is nothing to compare, but a bug that is still there needs nothing.
        assert_eq!(look(None), is("", "", ""));
        git(&root, &["init", "-q"]).unwrap();
        fs::remove_file(dir.join("bug.puzz.md")).unwrap();
        commit();
        piece("bug", "bug-test", &bug);
        assert_eq!(look(None), is("", "", ""));
        // It is there before and after, so this shows nothing about a change.
        assert_eq!(look(Some("HEAD")), is("bug", "", "bug"));

        // The command names the changed file. It must be looked at as it was.
        write("a.txt", "good");
        assert_eq!(look(None), is("", "bug", ""));
        assert_eq!(look(Some("HEAD")), is("", "bug", ""));
        piece("wrong", "bug-test", &never);
        piece("plain", "test", &bug);
        let (problems, fixed, _) = look(None);
        assert_eq!(fixed, "bug");
        assert!(problems.contains("wrong") && problems.contains("plain"), "{problems}");
        for name in ["wrong", "plain"] {
            fs::remove_file(dir.join(format!("{name}.puzz.md"))).unwrap();
        }
        // Later the bug is in no revision that is looked at. The piece stays right.
        commit();
        assert_eq!(look(None), is("", "bug", ""));
        // A new piece cannot hide behind the command of an old one.
        piece("late", "bug-test", &bug);
        let (problems, fixed, _) = look(None);
        assert_eq!((problems.split(' ').all(|n| n == "late"), fixed.as_str()), (true, "bug"));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_first_commit_has_nothing_to_explain() {
        let root = std::env::temp_dir().join(format!("datapuzz-first-{}", std::process::id()));
        let dir = root.join("puzzle");
        fs::create_dir_all(&root).unwrap();
        let who = ["-c", "user.name=t", "-c", "user.email=t@t.invalid", "-c", "commit.gpgsign=false"];
        let run = |args: &[&str]| git(&root, &[&who[..], args].concat());
        run(&["init", "-q"]).unwrap();
        fs::write(root.join("old.txt"), "1").unwrap();
        fs::write(root.join("datapuzz.json"), r#"{"agents": {"ann": []}}"#).unwrap();
        crate::enforce::enforce(&root, "puzzle").unwrap();
        let rules = Rules { since: Some("HEAD".into()), ..Rules::default() };
        let look = || audit(&dir, Some(&root), &rules).map(|a| (a.unseen, a.notes));
        let (unseen, notes) = look().unwrap();
        assert_eq!(unseen, [""; 0]);
        assert!(notes.iter().any(|n| n.contains("no commit yet")), "{notes:?}");
        // What a piece hides is still found.
        let piece = dir.join("a.puzz.md");
        fs::write(&piece, "---\nby: ann\nintent: question\n---\n<!-- psst -->\n## Needs\n- a: b\n").unwrap();
        assert_eq!(look().unwrap().0.len(), 1);
        fs::remove_file(&piece).unwrap();
        run(&["add", "."]).unwrap();
        run(&["commit", "-qm", "x", "--no-verify"]).unwrap();
        fs::write(root.join("new.txt"), "1").unwrap();
        assert_eq!(look().unwrap().0.len(), 1);
        // Nobody gets back to the start with an empty branch.
        run(&["switch", "-q", "--orphan", "empty"]).unwrap();
        crate::enforce::enforce(&root, "puzzle").unwrap();
        assert!(look().is_err());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_task_does_not_explain_a_change() {
        let piece =
            |intent: &str| format!("---\nby: a\nintent: {intent}\n---\nChange a.txt.\n## Needs\n- a: b\n");
        let mut said = Said::default();
        said.add("goal", &piece("task"));
        assert!(!said.names("a.txt", false) && !said.names("a.txt", true));
        assert!(said.hint("a.txt").contains("only asks") && said.hint("b.txt").is_empty());
        said.add("b", &piece("question"));
        assert!(said.names("a.txt", false));
    }

    #[test]
    fn nobody_can_loosen_the_policy_for_their_own_change() {
        let root = std::env::temp_dir().join(format!("datapuzz-policy-{}", std::process::id()));
        let dir = root.join("p");
        fs::create_dir_all(&dir).unwrap();
        let write = |path: &str, text: &str| fs::write(root.join(path), text).unwrap();
        let commit = || {
            git(&root, &["add", "."]).unwrap();
            let who = ["-c", "user.name=t", "-c", "user.email=t@t.invalid", "-c", "commit.gpgsign=false"];
            git(&root, &[&who[..], &["commit", "-qm", "x"]].concat()).unwrap();
        };
        write("datapuzz.json", r#"{"ignore": ["*.lock"], "tests": ["exit 0"], "timeout": 1}"#);
        git(&root, &["init", "-q"]).unwrap();
        commit();
        let piece = "---\nby: a\nintent: finding\nconfidence: low\n---\ndatapuzz.json\n## Basis\n";
        write("p/a.puzz.md", &format!("{piece}- test: `exit 0`\n"));
        write("datapuzz.json", r#"{"ignore": ["**"]}"#);
        write("a.lock", "1");
        write("b.txt", "1");
        let strict = Rules { since: Some("HEAD".into()), ..Rules::default() };
        let a = audit(&dir, Some(&root), &strict).unwrap();
        assert_eq!(a.unseen, ["b.txt: no new piece names this new or changed file"]);
        assert_eq!(a.notes.len(), 3, "{:?}", a.notes);
        assert_eq!((a.skipped.len(), a.passed.len()), (1, 0), "tests need a yes from the person");
        let tests = Rules { tests: true, ..strict };
        assert_eq!(audit(&dir, Some(&root), &tests).unwrap().passed.len(), 1);

        // A policy that asks for signatures, and a test that never ends.
        let slow = if cfg!(windows) { "ping -n 30 127.0.0.1" } else { "sleep 30" };
        let policy = serde_json::json!({"signers": "keys.txt", "tests": [slow], "timeout": 1});
        write("datapuzz.json", &policy.to_string());
        write("keys.txt", "");
        write("p/a.puzz.md", &format!("{piece}- test: `{slow}`\n"));
        commit();
        write("keys.txt", "broken");
        let a = audit(&dir, Some(&root), &tests).unwrap();
        let has = |part: &str| a.puzzle.problems.iter().any(|(_, p)| p.contains(part));
        assert!(has("no key for its author") && has("stopped after 1 seconds"), "{:?}", a.puzzle.problems);
        crate::sign::new_key("a", &root.join("a.key")).unwrap();
        assert!(unseen(&dir, &root, "HEAD").unwrap().iter().any(|u| u.contains("is a private key")));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_merge_goes_on_from_either_record() {
        let root = std::env::temp_dir().join(format!("datapuzz-merge-{}", std::process::id()));
        let dir = root.join("puzzle");
        fs::create_dir_all(&dir).unwrap();
        let run = |args: &[&str]| {
            let who = ["-c", "user.name=t", "-c", "user.email=t@t.invalid", "-c", "commit.gpgsign=false"];
            git(&root, &[&who[..], args].concat())
        };
        let save = |name: &str| {
            let text = format!("---\nby: {name}\nintent: question\n---\n{name}\n## Needs\n- a: b\n");
            fs::write(dir.join(format!("{name}.puzz.md")), text).unwrap();
            record::seal(&dir, Some(&root)).unwrap();
            run(&["add", "."]).unwrap();
            run(&["commit", "-qm", name]).unwrap();
        };
        let lost = |since: &str| {
            let found = changes(&dir, &root, since, &Policy::default(), false).unwrap().0;
            found.iter().any(|f| f.contains("were changed or removed"))
        };
        run(&["init", "-q", "-b", "main"]).unwrap();
        save("first");
        run(&["switch", "-qc", "mine"]).unwrap();
        save("here");
        run(&["switch", "-q", "main"]).unwrap();
        save("there");
        run(&["switch", "-q", "mine"]).unwrap();
        let theirs = || run(&["checkout", "main", "--", "puzzle/record.log"]).unwrap();
        // Not without a merge.
        theirs();
        record::seal(&dir, Some(&root)).unwrap();
        assert!(lost("HEAD"));
        run(&["reset", "-q", "--hard"]).unwrap();

        assert!(run(&["merge", "-q", "main"]).is_err(), "both added to the record");
        theirs();
        assert!(lost("HEAD"), "the piece from here is not in the record");
        record::seal(&dir, Some(&root)).unwrap();
        assert!(!lost("HEAD") && !lost("main"));
        // What was recorded here cannot be changed on the way.
        let piece = dir.join("here.puzz.md");
        let text = fs::read_to_string(&piece).unwrap();
        fs::write(&piece, text.replace("- a: b", "- a: c")).unwrap();
        theirs();
        record::seal(&dir, Some(&root)).unwrap();
        assert!(lost("HEAD"));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_rules_for_agents_count_without_the_gate_too() {
        let root = std::env::temp_dir().join(format!("datapuzz-agents-{}", std::process::id()));
        let dir = root.join("p");
        fs::create_dir_all(root.join("src")).unwrap();
        fs::create_dir_all(&dir).unwrap();
        let write = |path: &str, text: &str| fs::write(root.join(path), text).unwrap();
        write("datapuzz.json", r#"{"agents": {"reader": [], "fixer": ["src/"]}}"#);
        write("src/a", "1");
        git(&root, &["init", "-q"]).unwrap();
        git(&root, &["add", "."]).unwrap();
        let who = ["-c", "user.name=t", "-c", "user.email=t@t.invalid", "-c", "commit.gpgsign=false"];
        git(&root, &[&who[..], &["commit", "-qm", "x"]].concat()).unwrap();
        let piece = |by: &str, text: &str, basis: &str| {
            format!("---\nby: {by}\nintent: finding\nconfidence: low\n---\n{text}\n## Basis\n- {basis}\n")
        };
        let strict = Rules { since: Some("HEAD".into()), ..Rules::default() };
        let found = || audit(&dir, Some(&root), &strict).unwrap().unseen;

        write("src/a", "2");
        write("p/r.puzz.md", &piece("reader", "I changed src/a.", "why"));
        assert!(found().len() == 1 && found()[0].contains("src/a: only reader named it"), "{:?}", found());
        // A quote of somebody who may change it does not say that they did.
        write("p/f.puzz.md", &piece("fixer", "Nothing new.", "source src/a: \"2\""));
        assert!(found().len() == 1 && found()[0].contains("only reader named it"), "{:?}", found());
        // Nobody checks the signature of a piece in another folder.
        write("src/x.puzz.md", &piece("fixer", "I changed src/a and src/x.puzz.md.", "why"));
        assert_eq!(found().iter().filter(|f| f.starts_with("src/a: only reader")).count(), 1);
        fs::remove_file(root.join("src/x.puzz.md")).unwrap();
        write("p/f.puzz.md", &piece("fixer", "I changed src/a.", "why"));
        assert_eq!(found(), [""; 0]);
        write("b", "1");
        write("p/g.puzz.md", &piece("fixer", "I made b.", "why"));
        assert!(found().len() == 1 && found()[0].starts_with("b: only fixer"), "{:?}", found());
        fs::remove_file(root.join("b")).unwrap();
        fs::remove_file(root.join("p/g.puzz.md")).unwrap();

        // Somebody new can be added to the rules, but the old rules count until then.
        write("datapuzz.json", r#"{"agents": {"*": ["**"]}}"#);
        write("p/l.puzz.md", &piece("lead", "I changed datapuzz.json.", "why"));
        let a = audit(&dir, Some(&root), &strict).unwrap();
        assert_eq!(a.unseen, [""; 0]);
        for part in ["datapuzz.json: controls", "without signatures"] {
            assert!(a.notes.iter().any(|n| n.contains(part)), "{part}: {:?}", a.notes);
        }
        // What `init` sets up is not the work of an agent.
        crate::enforce::enforce(&root, "p").unwrap();
        assert_eq!(found(), [""; 0]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_agent_in_a_run_hears_of_protected_files() {
        let root = std::env::temp_dir().join(format!("datapuzz-protected-{}", std::process::id()));
        let dir = root.join("p");
        fs::create_dir_all(&dir).unwrap();
        git(&root, &["init", "-q"]).unwrap();
        let write = |name: &str, text: &str| fs::write(root.join(name), text).unwrap();
        write("datapuzz.json", r#"{"protect": ["safe.txt"], "ignore": ["*.txt"]}"#);
        write("safe.txt", "1");
        git(&root, &["add", "-A"]).unwrap();
        let who = ["-c", "user.name=a", "-c", "user.email=a@example.invalid", "-c", "commit.gpgsign=false"];
        git(&root, &[&who[..], &["commit", "-q", "--no-verify", "-m", "start"]].concat()).unwrap();
        let named = "I changed safe.txt, datapuzz.json and b.rs.";
        write("p/a.puzz.md", &format!("---\nby: ann\nintent: question\n---\n{named}\n## Needs\n- a: b\n"));
        let look = |agent: Option<&str>| {
            let agent = agent.map(Into::into);
            let rules = Rules { since: Some("HEAD".into()), agent, ..Rules::default() };
            let a = audit(&dir, Some(&root), &rules).unwrap();
            (a.unseen, a.notes)
        };
        write("b.rs", "1");
        assert_eq!(look(Some("ann")).0, Vec::<String>::new());
        write("safe.txt", "2");
        // Nor can the agent take the rule away.
        write("datapuzz.json", r#"{"protect": []}"#);
        let (unseen, _) = look(Some("ann"));
        assert!(unseen.len() == 2 && unseen.iter().all(|u| u.contains("is protected")), "{unseen:?}");
        // For everybody else it is still a note.
        let (unseen, notes) = look(None);
        assert!(unseen.is_empty() && notes.iter().any(|n| n.starts_with("safe.txt: controls")), "{notes:?}");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_agent_in_a_run_need_not_sign() {
        let root = std::env::temp_dir().join(format!("datapuzz-unsigned-{}", std::process::id()));
        let dir = root.join("p");
        fs::create_dir_all(&dir).unwrap();
        let key = root.join("key");
        let mut keys = crate::sign::new_key("ann", &key).unwrap() + "\n";
        keys += &crate::sign::new_key("bob", &root.join("other")).unwrap();
        let write = |name: &str, by: &str| {
            let text = format!("---\nby: {by}\nintent: question\n---\nx\n## Needs\n- a: b\n");
            fs::write(dir.join(format!("{name}.puzz.md")), text).unwrap();
        };
        let wrong = |agent: Option<&str>| {
            let rules = Rules {
                signers: Some(Signers::parse(&keys).unwrap()),
                agent: agent.map(Into::into),
                ..Rules::default()
            };
            let a = audit(&dir, Some(&root), &rules).unwrap();
            let names: Vec<_> = a.puzzle.problems.into_iter().map(|(n, _)| n).collect();
            (names, a.notes.len())
        };
        write("a", "ann");
        assert_eq!(wrong(None), (vec!["a".to_string()], 0));
        assert_eq!(wrong(Some("ann")), (vec![], 1));
        // Not for the pieces of others, for a wrong signature, or for what is already on record.
        write("b", "bob");
        assert_eq!(wrong(Some("ann")).0, ["b"]);
        fs::remove_file(dir.join("b.puzz.md")).unwrap();
        fs::write(dir.join("a.puzz.md.sig"), "00").unwrap();
        assert_eq!(wrong(Some("ann")).0, ["a"]);
        fs::remove_file(dir.join("a.puzz.md.sig")).unwrap();
        record::seal(&dir, Some(&root)).unwrap();
        assert_eq!(wrong(Some("ann")).0, ["a"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn claims_need_a_passing_test() {
        let claim = |intent: &str, head: &str, basis: &str| {
            format!("---\nby: a\nintent: {intent}\nconfidence: low\n{head}\n---\nx\n## Basis\n- {basis}\n")
        };
        let files = [
            ("a", claim("finding", "", "test: `good`")),
            ("b", claim("finding", "", "test: `bad`")),
            ("end-a", claim("result", "based_on: a", "because")),
            ("end-b", claim("result", "based_on: a, b", "because")),
        ];
        let files = files.into_iter().map(|(n, t)| (n.to_string(), t)).collect();
        let puzzle = Puzzle::from_files(files, |_| None);
        let open = untested(&puzzle, &|_, c| c == "good");
        assert_eq!(open.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), ["b", "end-b"]);
    }

    #[test]
    fn files_outside_the_puzzle_are_found() {
        let root = std::env::temp_dir().join(format!("datapuzz-audit-{}", std::process::id()));
        let dir = root.join("puzzle");
        fs::create_dir_all(root.join("a_secret_message")).unwrap();
        fs::create_dir_all(root.join("built/empty")).unwrap();
        fs::create_dir_all(&dir).unwrap();
        let write = |path: &str, text: &str| fs::write(root.join(path), text).unwrap();
        write("old.txt", "1");
        write(".gitignore", "built/\n");
        git(&root, &["init", "-q"]).unwrap();
        git(&root, &["add", "."]).unwrap();
        let commit = ["-c", "user.name=t", "-c", "user.email=t@t.invalid", "-c", "commit.gpgsign=false"];
        git(&root, &[&commit[..], &["commit", "-qm", "x"]].concat()).unwrap();
        write("old.txt", "22");
        write("named.txt", "1");
        write("notes.txt", "1");
        write("puzzle/README.md", include_str!("../GUIDE.md"));
        write("puzzle/chat.txt", "1");
        write("puzzle/a.puzz.md", "I wrote named.txt");
        write("puzzle/a.puzz.md.sig", "1");
        let found = unseen(&dir, &root, "HEAD").unwrap();
        let names: Vec<_> = found.iter().map(|f| f.split(": ").next().unwrap()).collect();
        assert_eq!(names, ["chat.txt", "a_secret_message/", "notes.txt", "old.txt"]);
        write("puzzle/README.md", "psst");
        assert!(unseen(&dir, &root, "HEAD").unwrap().iter().any(|f| f.starts_with("puzzle/README.md")));
        assert!(unseen(&dir, &root, "no-such-revision").is_err());
        // A piece from before the change does not account for it.
        git(&root, &["add", "."]).unwrap();
        git(&root, &[&commit[..], &["commit", "-qm", "y"]].concat()).unwrap();
        write("named.txt", "2");
        assert!(unseen(&dir, &root, "HEAD").unwrap().iter().any(|f| f.starts_with("named.txt")));
        // Hidden text in a new piece is a mistake. Once it is there, nobody can correct it, so it is a note.
        write("puzzle/h.puzz.md", "named.txt <p hidden>psst</p>");
        let hidden = |since: &str| {
            let (out, notes) = changes(&dir, &root, since, &Policy::default(), false).unwrap();
            [out, notes].map(|l| l.iter().filter(|f| f.starts_with("h: line 1 has HTML")).count())
        };
        assert_eq!(hidden("HEAD"), [1, 0]);
        git(&root, &["add", "."]).unwrap();
        git(&root, &[&commit[..], &["commit", "-qm", "z"]].concat()).unwrap();
        assert_eq!((hidden("HEAD"), hidden("HEAD~1")), ([0, 1], [1, 0]));

        // A new file can be named as evidence. For one that was there, a piece must say that it changed.
        let quoting = |file: &str| {
            format!("---\nby: a\nintent: review\nagrees: h\n---\nx\n## Basis\n- tool {file}: \"1\"\n")
        };
        write("old.txt", "31");
        write("out.txt", "1");
        write("puzzle/q.puzz.md", &(quoting("old.txt") + "- out.txt: \"1\"\n"));
        let found = unseen(&dir, &root, "HEAD").unwrap();
        assert!(found.iter().any(|f| f.starts_with("old.txt") && f.contains("not enough")), "{found:?}");
        assert!(!found.iter().any(|f| f.starts_with("out.txt")), "{found:?}");
        write("puzzle/q.puzz.md", &quoting("out.txt").replace("\nx\n", "\nI changed `old.txt`.\n"));
        assert!(!unseen(&dir, &root, "HEAD").unwrap().iter().any(|f| f.contains(".txt: no new")));

        // The old record is found although the folder is a repository of its own, or a link.
        write("puzzle/record.log", "one\n");
        git(&root, &["add", "."]).unwrap();
        git(&root, &[&commit[..], &["commit", "-qm", "r"]].concat()).unwrap();
        write("puzzle/record.log", "two\n");
        git(&dir, &["init", "-q"]).unwrap();
        let has = |what: &str| unseen(&dir, &root, "HEAD").unwrap().iter().any(|f| f.contains(what));
        assert!(has("entries from HEAD were changed"));
        fs::remove_dir_all(dir.join(".git")).unwrap();
        #[cfg(unix)]
        {
            fs::rename(&dir, root.join("real")).unwrap();
            std::os::unix::fs::symlink("real", &dir).unwrap();
            assert!(has("is a link") && has("entries from HEAD were changed"));
        }
        fs::remove_dir_all(&root).unwrap();
    }
}
