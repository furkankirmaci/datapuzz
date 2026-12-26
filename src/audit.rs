//! Checks beyond the format: do the tests pass, and is anything shared where people do not see it?

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

use crate::piece::{Basis, EXTENSION, Intent, Rel};
use crate::puzzle::Puzzle;
use crate::record;
use crate::sign::Signers;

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
    /// Look for hidden text, and for changes since this git revision that no piece names.
    pub since: Option<String>,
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
    pub signatures: bool,
    pub strict: bool,
}

pub fn audit(dir: &Path, root: Option<&Path>, rules: &Rules) -> Result<Audit> {
    let mut out = Audit { puzzle: Puzzle::load(dir, root)?, ..Audit::default() };
    // A wrong path must not look like a passed audit.
    if out.puzzle.pieces.is_empty() && out.puzzle.problems.is_empty() {
        bail!("no pieces (NAME.puzz.md) in {}. Is it the right folder?", dir.display());
    }
    let base = root.unwrap_or(Path::new("."));
    // Before the tests, which can leave files behind.
    if let Some(since) = &rules.since {
        out.unseen = unseen(dir, base, since)?;
        out.strict = true;
    }
    let mut tests: Notes = Vec::new();
    for p in out.puzzle.live() {
        tests.extend(p.basis.iter().filter_map(|b| match b {
            Basis::Test(command) => Some((p.name.clone(), command.clone())),
            _ => None,
        }));
    }
    let (tests, skipped): (Notes, Notes) = tests.into_iter().partition(|(_, c)| rules.run.contains(c));
    out.skipped = skipped;
    let commands: BTreeSet<&String> = tests.iter().map(|(_, c)| c).collect();
    let mut failed = BTreeMap::new();
    for command in commands {
        match run(command, base) {
            None => drop(out.passed.insert(command.clone())),
            Some(problem) => drop(failed.insert(command, problem)),
        }
    }
    let mut good = out.passed.clone();
    if let Some(before) = &rules.before {
        let weak = still_passing(&out.passed, base, before)?;
        good.retain(|c| !weak.contains(c));
        out.weak = tests.iter().filter(|(_, c)| weak.contains(c)).cloned().collect();
    }
    if rules.tested {
        let bad = untested(&out.puzzle, &|c| good.contains(c));
        out.puzzle.problems.extend(bad);
    }
    for (name, command) in &tests {
        if let Some(problem) = failed.get(command) {
            out.puzzle.problems.push((name.clone(), format!("the test `{command}` failed: {problem}")));
        }
    }
    if let Some(signers) = &rules.signers {
        let bad = signers.check(dir, out.puzzle.pieces.values());
        out.puzzle.problems.extend(bad);
        out.signatures = true;
    }
    Ok(out)
}

/// The tests that also pass in an older revision, and so do not show what changed. Files that a
/// command names are taken from now, because the test itself is often new.
fn still_passing(commands: &BTreeSet<String>, root: &Path, revision: &str) -> Result<BTreeSet<String>> {
    let commit =
        git(root, &["rev-parse", "--verify", "--end-of-options", &format!("{revision}^{{commit}}")])?;
    let commit = commit.first().context("no such revision")?.trim().to_string();
    let prefix = git(root, &["rev-parse", "--show-prefix"])?;
    let prefix = prefix.first().map(|p| p.trim().to_string()).unwrap_or_default();
    let mut weak = BTreeSet::new();
    for (i, command) in commands.iter().enumerate() {
        let old = std::env::temp_dir().join(format!("datapuzz-old-{}-{i}", std::process::id()));
        let path = old.to_string_lossy().into_owned();
        git(root, &["worktree", "add", "-q", "--detach", &path, &commit])?;
        let base = old.join(&prefix);
        let copied = command
            .split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '=' | ':'))
            .filter(|w| {
                !w.is_empty() && !w.contains("..") && Path::new(w).is_relative() && root.join(w).is_file()
            })
            .try_for_each(|w| {
                let to = base.join(w);
                fs::create_dir_all(to.parent().unwrap_or(&base))?;
                fs::copy(root.join(w), to).map(drop)
            });
        if copied.is_ok() && run(command, &base).is_none() {
            weak.insert(command.clone());
        }
        git(root, &["worktree", "remove", "--force", &path])?;
        copied?;
    }
    Ok(weak)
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

fn run(command: &str, root: &Path) -> Option<String> {
    match shell(command).current_dir(root).stdin(Stdio::null()).output() {
        Err(e) => Some(e.to_string()),
        Ok(out) if out.status.success() => None,
        Ok(out) => {
            let text = [out.stdout, out.stderr].concat();
            let text = String::from_utf8_lossy(&text);
            let last = text.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("no output");
            Some(format!("{} ({})", last.trim(), out.status))
        }
    }
}

fn is_invisible(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}'
        | '\u{feff}' | '\u{fe00}'..='\u{fe0d}' | '\u{e0000}'..='\u{e01ef}')
}

/// Claims that no passing test backs. A finding or objection needs a test of its own. A decision or
/// result can also rest on claims that all have one.
pub fn untested(puzzle: &Puzzle, passed: &dyn Fn(&str) -> bool) -> Notes {
    let mut good: BTreeSet<&str> = BTreeSet::new();
    loop {
        let before = good.len();
        for p in puzzle.pieces.values().filter(|p| p.intent.is_claim()) {
            let own = p.basis.iter().any(|b| matches!(b, Basis::Test(c) if passed(c)));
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

/// Text that people do not see when the Markdown is rendered, or do not see at all.
pub(crate) fn hidden_text(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut code = false;
    for (n, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        let mut add = |what: &str| out.push(format!("line {} has {what}", n + 1));
        if let Some(c) = line.chars().find(|c| is_invisible(*c)) {
            add(&format!("an invisible character (U+{:04X})", c as u32));
        }
        code ^= line.trim_start().starts_with("```");
        if code {
            continue;
        }
        // An odd number of backticks before it means that it is shown as code.
        if line.find("<!--").is_some_and(|i| line[..i].matches('`').count() % 2 == 0) {
            add("an HTML comment, which is not shown");
        }
        if line.trim_start().starts_with('[') && line.contains("]: ") {
            add("a link definition, which is not shown");
        }
    }
    out
}

/// Whether `text` has `path` as a whole, and not as a part of a longer path.
pub(crate) fn mentions(text: &str, path: &str) -> bool {
    let part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '/');
    text.match_indices(path).any(|(i, _)| {
        let (before, after) = (&text[..i], &text[i + path.len()..]);
        let before = before.strip_suffix("./").unwrap_or(before);
        let mut next = after.chars();
        let ends = match next.next() {
            Some('.') => !next.next().is_some_and(char::is_alphanumeric),
            Some(c) => !part(c),
            None => true,
        };
        ends && !before.ends_with(part)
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

/// Lists what people who read the pieces would miss: hidden text in them, other files in the puzzle
/// folder, and files and empty folders in the project that are new or changed since the git
/// revision `since` and that no piece since then names. Files that git ignores are not looked at.
pub fn unseen(dir: &Path, root: &Path, since: &str) -> Result<Vec<String>> {
    let mut out = Vec::new();
    let mut names = BTreeSet::new();
    for entry in fs::read_dir(dir).with_context(|| format!("cannot open folder {}", dir.display()))? {
        names.insert(entry?.file_name().to_string_lossy().into_owned());
    }
    for name in &names {
        if let Some(piece) = name.strip_suffix(EXTENSION) {
            let text = fs::read_to_string(dir.join(name)).unwrap_or_default();
            out.extend(hidden_text(&text).into_iter().map(|h| format!("{piece}: {h}")));
        } else if name != "README.md"
            && name != record::FILE
            && !name.strip_suffix(".sig").is_some_and(|n| names.contains(n))
        {
            out.push(format!("{name}: is in the puzzle folder, but is not a piece"));
        }
    }

    // The record only grows. Without the file in the old revision there is nothing to compare.
    let old = format!("{since}:./{}", record::FILE);
    if let Ok(old) = git(dir, &["show", "--end-of-options", &old]) {
        let now = fs::read_to_string(dir.join(record::FILE)).unwrap_or_default();
        if !old.concat().lines().eq(now.lines().take(old.concat().lines().count())) {
            out.push(format!("{}: entries from {since} were changed or removed", record::FILE));
        }
    }

    let prefix = git(root, &["rev-parse", "--show-prefix"])?;
    let prefix = prefix.first().map(|p| p.trim_end_matches('\n')).unwrap_or_default();
    let changed =
        ["diff", "--name-only", "-z", "--no-renames", "--relative", "--end-of-options", since, "--"];
    let mut paths: BTreeSet<String> = git(root, &changed)?.into_iter().collect();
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
    let mut said = String::new();
    for path in paths.iter().filter(|p| p.ends_with(EXTENSION)) {
        said.push_str(&fs::read_to_string(root.join(path)).unwrap_or_default());
        said.push('\n');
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
        if !mentions(&said, path.trim_end_matches('/')) {
            let what = if path.ends_with('/') { "folder" } else { "file" };
            out.push(format!("{path}: no new piece names this new or changed {what}"));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_text_is_found() {
        let none: [&str; 0] = [];
        assert_eq!(
            hidden_text("\u{feff}plain é 🧩 ✔\u{fe0f}\n`<!-- x -->`\n```\n<!-- x\n```\n- [a](b): c"),
            none
        );
        for bad in ["a\u{200b}b", "x <!-- psst -->", "[//]: # (psst)", "a\u{e0041}"] {
            assert_eq!(hidden_text(bad).len(), 1, "{bad}");
        }
    }

    #[test]
    fn paths_are_matched_as_a_whole() {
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
        let open = untested(&puzzle, &|c| c == "good");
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
        fs::remove_dir_all(&root).unwrap();
    }
}
