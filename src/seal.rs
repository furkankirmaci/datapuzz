//! Puts the pieces of a folder on record.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};

use crate::piece::{Basis, EXTENSION};
use crate::puzzle::Puzzle;
use crate::record::{Entry, FILE, Record, hash};

/// Adds every piece without mistakes that is not in the record yet. Returns their names.
pub fn seal(dir: &Path, root: Option<&Path>) -> Result<Vec<String>> {
    seal_with(dir, root, &|root, file| crate::files::old_file(root, "HEAD", file).ok().flatten())
}

/// Like `seal`. `old` gives a file as it was before the change.
pub(crate) fn seal_with(
    dir: &Path,
    root: Option<&Path>,
    old: &dyn Fn(&Path, &str) -> Option<String>,
) -> Result<Vec<String>> {
    let path = dir.join(FILE);
    if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
        bail!("{} is a link, and would write to another file", path.display());
    }
    let mut file = fs::OpenOptions::new()
        .read(true)
        .append(true)
        .create(true)
        .open(&path)
        .with_context(|| format!("cannot open {}", path.display()))?;
    // Two agents can finish at the same time.
    file.lock()?;
    let mut text = String::new();
    file.read_to_string(&mut text)?;
    let mut record = Record::parse(&text);
    if let Some(problem) = record.problem {
        bail!("{}: {problem}", path.display());
    }
    let puzzle = Puzzle::load_with(dir, root, record.clone(), old)?;
    let time = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let mut lines = String::new();
    let mut done = Vec::new();
    for (name, piece) in &puzzle.pieces {
        if record.of(name).is_some() || puzzle.problems.iter().any(|(n, _)| n == name) {
            continue;
        }
        let mut quoted = BTreeMap::new();
        for b in &piece.basis {
            if let Basis::Quote { file, quote, .. } = b {
                // The version that has the quote.
                if puzzle.quotes_before(file, quote) {
                    quoted.insert(file.clone(), hash(&puzzle.before[file]));
                } else if let Some(Some(now)) = puzzle.sources.get(file) {
                    quoted.entry(file.clone()).or_insert_with(|| hash(now));
                }
            }
        }
        let entry = Entry {
            n: record.entries.len() + 1,
            piece: name.clone(),
            sha256: hash(&fs::read_to_string(dir.join(format!("{name}{EXTENSION}")))?),
            files: quoted,
            time,
            prev: record.head.clone(),
        };
        let line = serde_json::to_string(&entry)?;
        record.head = hash(&line);
        record.entries.push(entry);
        lines += &line;
        lines.push('\n');
        done.push(name.clone());
    }
    if !text.is_empty() && !text.ends_with('\n') {
        lines.insert(0, '\n');
    }
    file.write_all(lines.as_bytes())?;
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finding_stands_after_the_fix() {
        use crate::files::git;
        let dir = std::env::temp_dir().join(format!("datapuzz-fixed-{}", std::process::id()));
        fs::create_dir_all(dir.join("p")).unwrap();
        let p = dir.join("p");
        let piece = |name: &str, quote: &str| {
            let text = format!(
                "---\nby: a\nintent: finding\nconfidence: low\n---\nx\n## Basis\n- source a.py: \"{quote}\"\n"
            );
            fs::write(p.join(format!("{name}.puzz.md")), text).unwrap();
        };
        fs::write(dir.join("a.py"), "bug = 1\n").unwrap();
        let who = ["-c", "user.name=t", "-c", "user.email=t@t.invalid", "-c", "commit.gpgsign=false"];
        git(&dir, &["init", "-q"]).unwrap();
        git(&dir, &["add", "."]).unwrap();
        git(&dir, &[&who[..], &["commit", "-qm", "x"]].concat()).unwrap();
        // Someone fixes the bug before the finding is recorded.
        fs::write(dir.join("a.py"), "good = 1\n").unwrap();
        piece("old", "bug = 1");
        piece("new", "good = 1");
        piece("lie", "never = 1");
        let load = || Puzzle::load(&p, Some(&dir)).unwrap();
        let names = |list: &[(String, String)]| list.iter().map(|(n, _)| n.clone()).collect::<Vec<_>>();
        assert_eq!((names(&load().problems), names(&load().dated)), (vec!["lie".into()], vec!["old".into()]));
        assert_eq!(load().quotes, 1);
        fs::remove_file(p.join("lie.puzz.md")).unwrap();
        assert_eq!(seal(&p, Some(&dir)).unwrap(), ["new", "old"]);
        // It also stands once the fix is committed.
        git(&dir, &["add", "."]).unwrap();
        git(&dir, &[&who[..], &["commit", "-qm", "y"]].concat()).unwrap();
        assert_eq!((load().problems.len(), names(&load().dated)), (0, vec!["old".into()]));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn changes_break_the_chain() {
        let dir = std::env::temp_dir().join(format!("datapuzz-record-{}", std::process::id()));
        fs::create_dir_all(dir.join("p")).unwrap();
        let (p, src) = (dir.join("p"), dir.join("a.py"));
        let piece = |q: &str| {
            format!(
                "---\nby: a\nintent: finding\nconfidence: low\n---\nx\n## Basis\n- source a.py: \"{q}\"\n"
            )
        };
        fs::write(&src, "x = 1\n").unwrap();
        fs::write(p.join("one.puzz.md"), piece("x = 1")).unwrap();
        fs::write(p.join("bad.puzz.md"), piece("x = 7")).unwrap();
        assert_eq!(seal(&p, Some(&dir)).unwrap(), ["one"], "mistakes are not recorded");
        fs::write(p.join("bad.puzz.md"), piece("x =")).unwrap();
        assert_eq!(seal(&p, Some(&dir)).unwrap(), ["bad"]);
        assert_eq!(seal(&p, Some(&dir)).unwrap(), [""; 0]);
        let load = || Puzzle::load(&p, Some(&dir)).unwrap();
        assert!(load().problems.is_empty() && load().dated.is_empty() && load().quotes == 2);

        // A fix changes the quoted file. The claim was right when it was made.
        fs::write(&src, "y = 2\n").unwrap();
        assert!(load().problems.is_empty(), "{:?}", load().problems);
        assert_eq!((load().dated.len(), load().quotes), (2, 0));
        fs::write(p.join("new.puzz.md"), piece("x = 1")).unwrap();
        assert!(load().problems[0].1.contains("does not contain"), "a new piece has no excuse");
        fs::remove_file(p.join("new.puzz.md")).unwrap();

        let good = fs::read_to_string(p.join("one.puzz.md")).unwrap();
        fs::write(p.join("one.puzz.md"), good.replace("\nx\n", "\nz\n")).unwrap();
        assert!(load().problems[0].1.contains("was changed"));
        fs::remove_file(p.join("one.puzz.md")).unwrap();
        assert!(load().problems[0].1.contains("was removed"));
        fs::write(p.join("one.puzz.md"), good.replace('\n', "\r\n")).unwrap();
        assert!(load().problems.is_empty());

        let log = fs::read_to_string(p.join(FILE)).unwrap();
        for bad in [log.replacen("\"time\":", "\"time\":1", 1), log.lines().nth(1).unwrap().to_string()] {
            assert!(Record::parse(&bad).problem.is_some());
        }
        fs::write(p.join(FILE), "x").unwrap();
        assert!(seal(&p, Some(&dir)).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }
}
