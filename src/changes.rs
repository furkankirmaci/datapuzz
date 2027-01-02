//! What changed in the project, and does a piece name it?

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result};

use crate::files::{changed_lines, git, lost_checks, mentions, old_file};
use crate::hidden::hidden_text;
use crate::mutate::{is_text, runs};
use crate::piece::{Basis, EXTENSION, Intent, Piece, is_setup};
use crate::policy::{self, Policy};
use crate::puzzle::Puzzle;
use crate::record;
use crate::sign::is_private_key;

/// Whether the piece was there in this git revision already.
pub(crate) fn is_from(dir: &Path, root: &Path, revision: &str, piece: &str) -> bool {
    let file = format!("{piece}{EXTENSION}");
    let old = match place(dir, root) {
        Some(place) => old_file(root, revision, &place.join(file).to_string_lossy().replace('\\', "/")),
        None => old_file(dir, revision, &file),
    };
    old.is_ok_and(|old| old.is_some())
}

/// What is new since a git revision, as far as it is there to be proven.
#[derive(Default)]
pub(crate) struct Change {
    /// Files that were not there. Not what git ignores.
    new: BTreeSet<String>,
    /// New and changed files that are no text, no pieces, and none that the rules name.
    code: BTreeSet<String>,
    /// New pieces.
    pieces: BTreeSet<String>,
    /// Those of them that say that they changed such code.
    pub told: BTreeSet<String>,
}

impl Change {
    pub fn since(root: &Path, since: &str, puzzle: &Puzzle, policy: &Policy) -> Result<Self> {
        let diff = |filter: &str| {
            let args = [
                "diff",
                "--name-only",
                "-z",
                "--no-renames",
                "--relative",
                filter,
                "--end-of-options",
                since,
                "--",
            ];
            git(root, &args)
        };
        let mut new: BTreeSet<String> = diff("--diff-filter=A")?.into_iter().collect();
        new.extend(git(root, &["ls-files", "-z", "--others", "--exclude-standard"])?);
        let mut code: BTreeSet<String> = diff("--diff-filter=MT")?.into_iter().collect();
        code.extend(new.iter().cloned());
        code.retain(|f| {
            let part_of_puzzle = [EXTENSION, ".sig", record::FILE].iter().any(|end| f.ends_with(end));
            let page = || {
                let text = fs::read_to_string(root.join(f)).unwrap_or_default();
                f.ends_with(".html") && runs(&text, &changed_lines(root, since, f, &text))
            };
            !part_of_puzzle && (!is_text(f) || page()) && !policy.protects(f) && !policy.ignores(f)
        });
        let names = new.iter().filter_map(|f| f.rsplit('/').next()?.strip_suffix(EXTENSION));
        let pieces: BTreeSet<String> =
            names.filter(|n| puzzle.pieces.contains_key(*n)).map(Into::into).collect();
        let tells = |p: &Piece| {
            let said = p.statements();
            p.intent != Intent::Task && code.iter().any(|f| mentions(&said, f))
        };
        let told = pieces.iter().filter(|n| tells(&puzzle.pieces[*n])).cloned().collect();
        Ok(Self { new, code, pieces, told })
    }

    /// Whether a command names a new file. Without it, the old revision tells nothing.
    pub fn brings(&self, command: &str) -> bool {
        self.new.iter().any(|f| mentions(command, f))
    }

    /// Changed code that needs a proof, and the new piece that tells of it. Tests, lock files and what is no text need none.
    pub fn to_prove<'a>(&'a self, root: &Path, puzzle: &Puzzle) -> Vec<(&'a String, &'a String)> {
        let files = self.code.iter().filter(|f| {
            let name = f.rsplit('/').next().unwrap_or_default();
            let lock = [".lock", "-lock.json", "-lock.yaml", ".sum"].iter().any(|end| name.ends_with(end));
            let text = fs::read_to_string(root.join(f));
            !lock && !name.starts_with(".git") && text.is_ok_and(|t| !is_test(f, &t))
        });
        let teller = |f: &String| self.told.iter().find(|n| mentions(&puzzle.pieces[*n].statements(), f));
        files.filter_map(|f| Some((f, teller(f)?))).collect()
    }

    /// What was checked before the change and is not any more. No proof can tell if that is right.
    pub fn lost(&self, root: &Path, since: &str) -> Vec<String> {
        let mut out = Vec::new();
        for file in self.code.iter().filter(|f| !self.new.contains(*f)) {
            let text = fs::read_to_string(root.join(file)).unwrap_or_default();
            let lost = lost_checks(root, since, file, &text);
            if !lost.is_empty() {
                let some: Vec<_> = lost.iter().take(3).map(|l| format!("`{l}`")).collect();
                let more =
                    if lost.len() > 3 { format!(" and {} more", lost.len() - 3) } else { String::new() };
                out.push(format!(
                    "{file}: gone since {since}, so see if that is right: {}{more}",
                    some.join(", ")
                ));
            }
        }
        out
    }

    /// What no check can decide, but readers should look at: changed code that nothing shows to be right, and evidence that
    /// came with the change. `shows` tells whether a command of a piece counts.
    pub fn notes(&self, puzzle: &Puzzle, shows: &dyn Fn(&Piece, &String) -> bool) -> Vec<String> {
        let mut out = Vec::new();
        let pieces: Vec<&Piece> = self.pieces.iter().map(|n| &puzzle.pieces[n]).collect();
        let backed = |file: &String| {
            pieces.iter().any(|p| {
                let quotes = |b: &Basis| matches!(b, Basis::Quote { file: f, .. } if f == file);
                let about = mentions(&p.statements(), file) || p.basis.iter().any(quotes);
                about && p.basis.iter().filter_map(Basis::command).any(|c| shows(p, c))
            })
        };
        let bare: Vec<&str> = self.code.iter().filter(|f| !backed(f)).map(String::as_str).collect();
        if !bare.is_empty() {
            out.push(format!("no proof or test shows that this change is right: {}", bare.join(", ")));
        }
        for p in pieces.iter().filter(|p| p.intent.is_claim()) {
            let files: BTreeSet<&str> = p
                .basis
                .iter()
                .filter_map(|b| match b {
                    Basis::Quote { tool, file, .. }
                        if self.new.contains(file) && (*tool || is_text(file)) =>
                    {
                        Some(file.as_str())
                    }
                    _ => None,
                })
                .collect();
            for file in files {
                out.push(format!(
                    "{}: {file} is as new as the piece that quotes it, so {} may have written it",
                    p.name, p.by
                ));
            }
        }
        out
    }
}

/// Whether a file is a test: it is in a folder for tests, or has the name of one and tests something. So `src/latest.py` is
/// none, and neither is `src/test_mode.py` if it only has code.
pub(crate) fn is_test(path: &str, text: &str) -> bool {
    let folders = ["test", "tests", "__tests__", "spec", "specs", "testdata", "fixtures"];
    if path.rsplit('/').skip(1).any(|f| folders.contains(&f.to_ascii_lowercase().as_str())) {
        return true;
    }
    let marks = [
        "assert",
        "def test",
        "unittest",
        "pytest",
        "expect(",
        "describe(",
        "it(",
        "test(",
        "@Test",
        "[test]",
        "func Test",
        "[Fact]",
    ];
    if !marks.iter().any(|m| text.contains(m)) {
        return false;
    }
    let words = ["test", "tests", "spec", "specs", "conftest"];
    let stem = path.rsplit('/').next().unwrap_or_default().split('.').next().unwrap_or_default();
    path.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| words.contains(&w))
        || ["Test", "Tests", "Spec"].iter().any(|end| stem.ends_with(end))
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

/// Whether the repository has no commit at all, on any branch. An empty new branch does not count, or an agent
/// could get rid of everything that its work is compared with.
pub(crate) fn no_commits(root: &Path) -> Result<bool> {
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
            if is_link(&dir.join(name)) {
                // Said already, and its text belongs to another file.
                continue;
            }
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
    use crate::audit::{Audit, Rules, audit};

    #[test]
    fn readers_hear_what_nothing_shows() {
        let root = std::env::temp_dir().join(format!("datapuzz-bare-{}", std::process::id()));
        let dir = root.join("p");
        fs::create_dir_all(&dir).unwrap();
        fs::write(root.join("a.py"), "x = 1\n").unwrap();
        git(&root, &["init", "-q"]).unwrap();
        git(&root, &["add", "."]).unwrap();
        let who = ["-c", "user.name=t", "-c", "user.email=t@t.invalid", "-c", "commit.gpgsign=false"];
        git(&root, &[&who[..], &["commit", "-qm", "x"]].concat()).unwrap();
        let find = |word: &str| {
            if cfg!(windows) { format!("findstr {word} a.py") } else { format!("grep {word} a.py") }
        };
        let look = |text: &str, basis: &str, tests: &[String]| -> Audit {
            let text =
                format!("---\nby: ann\nintent: finding\nconfidence: low\n---\n{text}\n## Basis\n{basis}\n");
            fs::write(dir.join("fix.puzz.md"), text).unwrap();
            let run = tests.to_vec();
            audit(
                &dir,
                Some(&root),
                &Rules { run, tested: true, since: Some("HEAD".into()), ..Rules::default() },
            )
            .unwrap()
        };
        let bare = |a: &Audit| a.notes.iter().any(|n| n.ends_with("that this change is right: a.py"));
        // Whoever only looks into something may show it with a test that always passed.
        let old = find("x");
        let a = look("x is there.", &format!("- test: `{old}`"), std::slice::from_ref(&old));
        assert!(a.puzzle.problems.is_empty() && a.weak.is_empty() && !bare(&a), "{:?}", a.puzzle.problems);
        // Whoever changed something may not.
        fs::write(root.join("a.py"), "x = 2\n").unwrap();
        let a = look("I changed a.py.", &format!("- test: `{old}`"), std::slice::from_ref(&old));
        assert!(a.weak.len() == 1 && bare(&a) && a.puzzle.problems.len() == 1);
        let new = find("2");
        let a = look("I changed a.py.", &format!("- test: `{new}`"), std::slice::from_ref(&new));
        // findstr and grep name the file, and it is there in the old revision too, but without the 2.
        assert!(a.puzzle.problems.is_empty() && a.weak.is_empty() && !bare(&a), "{:?}", a.puzzle.problems);
        // Output that came with the piece.
        fs::write(root.join("out.log"), "all good\n").unwrap();
        let a = look("I changed a.py and out.log.", "- source out.log: \"all good\"", &[]);
        assert!(a.notes.iter().any(|n| n.contains("out.log is as new as the piece")) && bare(&a));
        fs::remove_dir_all(&root).unwrap();
    }
}
