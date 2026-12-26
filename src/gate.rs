//! Runs an agent in a private copy of the project. Only what it says in pieces comes back.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};

use crate::audit::{git, hidden_text, mentions, shell};
use crate::piece::EXTENSION;
use crate::puzzle::Puzzle;
use crate::record;
use crate::sign;

/// Path from the project folder with `/` -> content. An empty folder ends in `/`.
type Files = BTreeMap<String, Vec<u8>>;

#[derive(Debug)]
pub enum Outcome {
    /// The files that came back.
    Accepted(Vec<String>),
    /// Nothing came back. The copy is kept in the folder.
    Rejected(Vec<String>, PathBuf),
}

fn read_all(dir: &Path, path: &str, out: &mut Files, links: &mut Vec<String>) -> Result<()> {
    let mut empty = true;
    for entry in fs::read_dir(dir).with_context(|| format!("cannot open folder {}", dir.display()))? {
        let entry = entry?;
        empty = false;
        let below = format!("{path}{}", entry.file_name().to_string_lossy());
        let kind = entry.file_type()?;
        if below == ".git" {
            continue;
        } else if kind.is_symlink() {
            links.push(below);
        } else if kind.is_dir() {
            read_all(&entry.path(), &format!("{below}/"), out, links)?;
        } else {
            out.insert(below, fs::read(entry.path())?);
        }
    }
    if empty && !path.is_empty() {
        out.insert(path.into(), Vec::new());
    }
    Ok(())
}

/// The full path. On Windows the temporary folder can have a short name such as `ABCDEF~1`, which
/// some agents refuse to write to.
fn long(path: &Path) -> PathBuf {
    let Ok(full) = fs::canonicalize(path) else {
        return path.into();
    };
    // Other programs do not know this prefix.
    full.to_str()
        .and_then(|p| p.strip_prefix(r"\\?\"))
        .filter(|p| !p.starts_with("UNC"))
        .map_or(full.clone(), Into::into)
}

/// The paths that git ignores by the rules of the real project, which the agent cannot change.
fn ignored(root: &Path, paths: &[&String]) -> Result<BTreeSet<String>> {
    let mut child = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["check-ignore", "--no-index", "-z", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .context("cannot run git")?;
    let mut input = child.stdin.take().context("no input for git")?;
    let list: String = paths.iter().map(|p| format!("{p}\0")).collect();
    // From a thread, because git answers while it still reads.
    let writer = std::thread::spawn(move || input.write_all(list.as_bytes()));
    let out = child.wait_with_output()?;
    let _ = writer.join();
    // 1 means that nothing is ignored.
    if !matches!(out.status.code(), Some(0 | 1)) {
        bail!("git cannot tell which files are ignored");
    }
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(text.split('\0').filter(|s| !s.is_empty()).map(Into::into).collect())
}

/// Runs `command` as `author` in a copy of the project at `root`. `dir` is the puzzle folder, from
/// `root`. The agent must write a piece, and its changes come back only if every rule is kept.
/// Then the pieces go into the record. With `key`, its pieces are signed here, so that the agent never needs the key.
pub fn run(root: &Path, dir: &str, author: &str, key: Option<&Path>, command: &str) -> Result<Outcome> {
    if git(root, &["rev-parse", "--show-prefix"])?.iter().any(|p| !p.trim().is_empty()) {
        bail!("start in the top folder of the git repository");
    }
    let dir = dir.replace('\\', "/");
    let dir = format!("{}/", dir.trim_start_matches("./").trim_end_matches('/'));
    if !root.join(&dir).is_dir() {
        bail!("there is no folder {dir}");
    }

    let time = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let copy = long(&std::env::temp_dir()).join(format!("datapuzz-run-{}-{time}", std::process::id()));
    fs::create_dir(&copy)?;
    let mut before = Files::new();
    for path in git(root, &["ls-files", "-z", "--cached", "--others", "--exclude-standard"])? {
        let from = root.join(&path);
        if from.is_file() {
            let to = copy.join(&path);
            fs::create_dir_all(to.parent().unwrap_or(&copy))?;
            fs::copy(&from, &to)?;
            before.insert(path, fs::read(&to)?);
        }
    }
    // Agents expect a repository. It has no history, which could carry messages too.
    git(&copy, &["init", "-q"])?;
    git(&copy, &["-c", "core.safecrlf=false", "add", "-A"])?;
    let who =
        ["-c", "user.name=datapuzz", "-c", "user.email=datapuzz@localhost", "-c", "commit.gpgsign=false"];
    git(&copy, &[&who[..], &["commit", "-q", "--allow-empty", "--no-verify", "-m", "start"]].concat())?;

    let status = shell(command)
        .current_dir(&copy)
        .env("DATAPUZZ_COPY", &copy)
        .status()
        .context("cannot start the agent")?;
    let mut problems = Vec::new();
    if !status.success() {
        problems.push(format!("the agent failed ({status})"));
    }

    let (mut after, mut links) = (Files::new(), Vec::new());
    read_all(&copy, "", &mut after, &mut links)?;
    problems.extend(links.into_iter().map(|l| format!("{l}: links to other places are not allowed")));
    let gone = before.keys().filter(|p| !after.contains_key(*p));
    let changed: Vec<&String> =
        after.iter().filter(|(p, c)| before.get(*p) != Some(*c)).map(|(p, _)| p).chain(gone).collect();
    let dropped = ignored(root, &changed)?;
    let is_new = |p: &&&String| before.contains_key(**p) || !dropped.contains(**p);
    let changed: Vec<&String> = changed.iter().filter(is_new).copied().collect();

    let puzzle = Puzzle::load(&copy.join(&dir), Some(&copy))?;
    let (mut said, mut own) = (String::new(), Vec::new());
    for path in &changed {
        let Some(file) = path.strip_prefix(&dir) else {
            continue;
        };
        let Some(name) = file.strip_suffix(EXTENSION) else {
            problems.push(format!("{path}: only pieces belong in the puzzle folder"));
            continue;
        };
        let old = before.get(*path).map(|c| String::from_utf8_lossy(c).into_owned());
        let old = old.map(|t| crate::piece::Piece::parse(name, &t));
        if old.is_some_and(|o| o.map_or(true, |o| o.by != author)) || !after.contains_key(*path) {
            problems.push(format!("{path}: is not a piece that {author} may change or delete"));
            continue;
        }
        let text = String::from_utf8_lossy(&after[*path]);
        problems.extend(hidden_text(&text).into_iter().map(|h| format!("{path}: {h}")));
        if puzzle.pieces.get(name).is_some_and(|p| p.by != author) {
            problems.push(format!("{path}: 'by' must be {author}"));
        }
        let wrong = puzzle.problems.iter().filter(|(n, _)| n == name);
        problems.extend(wrong.map(|(_, p)| format!("{path}: {p}")));
        said.push_str(&text);
        said.push('\n');
        own.push((*path).clone());
    }
    if own.is_empty() {
        problems.push(format!("{author} wrote no piece"));
    }
    for path in changed.iter().filter(|p| !p.starts_with(&dir)) {
        if !mentions(&said, path.trim_end_matches('/')) {
            problems.push(format!("{path}: no new piece names this change"));
        }
    }
    for path in &changed {
        if fs::read(root.join(path)).ok().as_ref() != before.get(*path) && !path.ends_with('/') {
            problems.push(format!("{path}: someone else changed it in the meantime"));
        }
    }
    if !problems.is_empty() {
        return Ok(Outcome::Rejected(problems, copy));
    }

    for path in &changed {
        let to = root.join(path);
        if path.ends_with('/') {
            fs::create_dir_all(&to)?;
        } else if after.contains_key(*path) {
            fs::create_dir_all(to.parent().unwrap_or(root))?;
            // What was checked, even if something still writes to the copy.
            fs::write(&to, &after[*path])?;
        } else {
            fs::remove_file(&to)?;
        }
    }
    if let Some(key) = key {
        for path in &own {
            sign::sign(key, &root.join(path))?;
        }
    }
    record::seal(&root.join(&dir), Some(root))?;
    let done = changed.into_iter().cloned().collect();
    // The work is safe by now, so a file that is still open does not matter.
    let _ = fs::remove_dir_all(&copy);
    Ok(Outcome::Accepted(done))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("datapuzz-gate-{name}-{}", std::process::id()));
        fs::create_dir_all(root.join("puzzle")).unwrap();
        fs::write(root.join("a.txt"), "1").unwrap();
        fs::write(root.join(".gitignore"), "*.tmp\n").unwrap();
        fs::write(root.join("puzzle/other.puzz.md"), piece("bob", "a.txt")).unwrap();
        git(&root, &["init", "-q"]).unwrap();
        root
    }

    fn piece(by: &str, text: &str) -> String {
        format!("---\nby: {by}\nintent: question\n---\n{text}\n## Needs\n- a: b\n")
    }

    /// Runs an "agent" that copies prepared files over the project.
    fn agent(root: &Path, files: &[(&str, &str)], extra: &str) -> Outcome {
        let work = root.with_extension("work");
        let _ = fs::remove_dir_all(&work);
        for (path, text) in files {
            fs::create_dir_all(work.join(path).parent().unwrap()).unwrap();
            fs::write(work.join(path), text).unwrap();
        }
        fs::create_dir_all(&work).unwrap();
        let copy = if cfg!(windows) {
            format!("xcopy /E /Y /Q \"{}\" . >nul{extra}", work.display())
        } else {
            format!("cp -R \"{}/.\" .{extra}", work.display())
        };
        let out = run(root, "puzzle", "ann", None, &copy).unwrap();
        fs::remove_dir_all(&work).unwrap();
        if let Outcome::Rejected(_, copy) = &out {
            fs::remove_dir_all(copy).unwrap();
        }
        out
    }

    #[test]
    fn only_what_pieces_say_comes_back() {
        let root = project("rules");
        let bad = |files: &[(&str, &str)], extra: &str, part: &str| match agent(&root, files, extra) {
            Outcome::Rejected(p, _) => assert!(p.iter().any(|p| p.contains(part)), "{part}: {p:?}"),
            Outcome::Accepted(files) => panic!("{part}: accepted {files:?}"),
        };
        let mine = piece("ann", "I set a.txt to 2");
        let q = "puzzle/q.puzz.md";
        bad(&[("a.txt", "2")], "", "wrote no piece");
        bad(&[("a.txt", "2")], "", "a.txt: no new piece names");
        bad(&[(q, &mine), ("notes.txt", "psst")], "", "notes.txt: no new piece");
        bad(&[(q, &mine)], " && mkdir psst", "psst/: no new piece");
        bad(&[(q, &mine)], " && exit 3", "the agent failed");
        bad(&[(q, &format!("{mine}<!-- psst -->"))], "", "HTML comment");
        bad(&[(q, &piece("bob", "x"))], "", "'by' must be ann");
        bad(&[(q, "psst")], "", "must start with a header");
        bad(&[("puzzle/other.puzz.md", &mine)], "", "may change or delete");
        bad(&[(q, &mine), ("puzzle/q.puzz.md.sig", "00")], "", "only pieces belong");
        // New rules of the agent do not hide a file.
        let rules = piece("ann", "I changed .gitignore");
        bad(&[(q, &rules), (".gitignore", "*.txt"), ("notes.txt", "x")], "", "notes.txt: no new piece");
        assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "1");
        assert!(!root.join(q).exists() && !root.join("notes.txt").exists());

        match agent(&root, &[(q, &mine), ("a.txt", "2"), ("x.tmp", "psst")], "") {
            Outcome::Accepted(files) => assert_eq!(files, ["a.txt", q]),
            Outcome::Rejected(p, _) => panic!("{p:?}"),
        }
        assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "2");
        assert!(record::Record::load(&root.join("puzzle")).unwrap().of("q").is_some());
        bad(&[(q, &piece("ann", "changed later"))], "", "was changed after it was recorded");
        assert!(root.join(q).exists() && !root.join("x.tmp").exists());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn work_of_others_is_not_overwritten() {
        let root = project("race");
        let other = format!(" && echo 9 > \"{}\"", root.join("a.txt").display());
        let files = [("puzzle/q.puzz.md", piece("ann", "a.txt")), ("a.txt", "2".into())];
        let files = files.each_ref().map(|(p, t)| (*p, t.as_str()));
        match agent(&root, &files, &other) {
            Outcome::Rejected(p, _) => assert!(p[0].contains("in the meantime"), "{p:?}"),
            Outcome::Accepted(_) => panic!("accepted"),
        }
        fs::remove_dir_all(&root).unwrap();
    }
}
