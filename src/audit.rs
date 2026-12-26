//! Checks beyond the format: do the tests pass, and is anything shared where people do not see it?

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

use crate::piece::{Basis, EXTENSION, Piece};

/// Notes about pieces, as (piece name, what happened).
pub type Notes = Vec<(String, String)>;

/// Runs the tests that pieces name in Basis, but only the commands in `allowed`, word for word.
/// Agents write the commands, so a person decides which ones run. Returns the tests that failed
/// and those that did not run.
pub fn run_tests<'a>(
    pieces: impl Iterator<Item = &'a Piece>,
    allowed: &[String],
    root: &Path,
) -> (Notes, Notes) {
    let (mut failed, mut skipped) = (Vec::new(), Vec::new());
    let mut results: BTreeMap<&str, Option<String>> = BTreeMap::new();
    for piece in pieces {
        for command in piece.basis.iter().filter_map(|b| match b {
            Basis::Test(command) => Some(command.as_str()),
            _ => None,
        }) {
            if !allowed.iter().any(|a| a == command) {
                skipped.push((piece.name.clone(), command.into()));
            } else if let Some(problem) = results.entry(command).or_insert_with(|| run(command, root)) {
                failed.push((piece.name.clone(), format!("the test `{command}` failed: {problem}")));
            }
        }
    }
    (failed, skipped)
}

fn run(command: &str, root: &Path) -> Option<String> {
    #[cfg(windows)]
    let mut shell = {
        use std::os::windows::process::CommandExt;
        let mut shell = Command::new("cmd");
        shell.raw_arg(format!("/D /S /C \"{command}\""));
        shell
    };
    #[cfg(not(windows))]
    let mut shell = {
        let mut shell = Command::new("sh");
        shell.arg("-c").arg(command);
        shell
    };
    match shell.current_dir(root).stdin(Stdio::null()).output() {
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

/// Text that people do not see when the Markdown is rendered, or do not see at all.
fn hidden_text(text: &str) -> Vec<String> {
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
fn mentions(text: &str, path: &str) -> bool {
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

fn git(root: &Path, args: &[&str]) -> Result<Vec<String>> {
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
/// revision `since` and that no piece names. Files that git ignores are not looked at.
pub fn unseen(dir: &Path, root: &Path, since: &str) -> Result<Vec<String>> {
    let (mut out, mut all) = (Vec::new(), String::new());
    let mut names = BTreeSet::new();
    for entry in fs::read_dir(dir).with_context(|| format!("cannot open folder {}", dir.display()))? {
        names.insert(entry?.file_name().to_string_lossy().into_owned());
    }
    for name in &names {
        if let Some(piece) = name.strip_suffix(EXTENSION) {
            let text = fs::read_to_string(dir.join(name)).unwrap_or_default();
            out.extend(hidden_text(&text).into_iter().map(|h| format!("{piece}: {h}")));
            all.push_str(&text);
            all.push('\n');
        } else if name != "README.md" && !name.strip_suffix(".sig").is_some_and(|n| names.contains(n)) {
            out.push(format!("{name}: is in the puzzle folder, but is not a piece"));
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
        if !mentions(&all, path.trim_end_matches('/')) {
            let what = if path.ends_with('/') { "folder" } else { "file" };
            out.push(format!("{path}: no piece names this new or changed {what}"));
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
    fn only_allowed_tests_run() {
        let piece = |name: &str, command: &str| {
            let text = format!(
                "---\nby: a\nintent: finding\nconfidence: low\n---\nx\n## Basis\n- test: `{command}`\n"
            );
            Piece::parse(name, &text).unwrap()
        };
        let pieces = [piece("good", "exit 0"), piece("bad", "echo why && exit 3"), piece("other", "exit 0 ")];
        let allowed = ["exit 0".to_string(), "echo why && exit 3".to_string()];
        let (failed, skipped) = run_tests(pieces.iter(), &allowed, Path::new("."));
        assert!(failed.len() == 1 && failed[0].0 == "bad" && failed[0].1.contains("why"), "{failed:?}");
        assert_eq!(skipped, [("other".to_string(), "exit 0 ".to_string())]);
        assert_eq!(run_tests(pieces.iter(), &[], Path::new(".")).1.len(), 3);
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
        fs::remove_dir_all(&root).unwrap();
    }
}
