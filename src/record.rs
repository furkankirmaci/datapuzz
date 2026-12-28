//! The record of a puzzle: a chain of hashes that shows if a piece was changed or removed later.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::piece::{Basis, EXTENSION};
use crate::puzzle::Puzzle;

pub const FILE: &str = "record.log";

/// One line of the record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub n: usize,
    pub piece: String,
    /// Hash of the piece.
    pub sha256: String,
    /// Hashes of the files that it quotes, as they were.
    pub files: BTreeMap<String, String>,
    /// Seconds since 1970, by the clock of the computer.
    pub time: u64,
    /// Hash of the line before.
    pub prev: String,
}

#[derive(Debug, Clone, Default)]
pub struct Record {
    pub entries: Vec<Entry>,
    /// Hash of the last line. Whoever keeps it can tell later if anything before it was changed.
    pub head: String,
    /// Where the chain is broken.
    pub problem: Option<String>,
}

/// SHA-256 as hexadecimal digits. Line ends count as `\n`, because git can change them.
pub fn hash(text: &str) -> String {
    hash_bytes(text.replace("\r\n", "\n").as_bytes())
}

pub(crate) fn hash_bytes(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

impl Record {
    /// Whether all pieces of `other` are in this record too, unchanged.
    pub fn keeps(&self, other: &Self) -> bool {
        let kept = |e: &Entry| self.of(&e.piece).is_some_and(|own| own.sha256 == e.sha256);
        self.problem.is_none() && other.problem.is_none() && other.entries.iter().all(kept)
    }

    pub fn parse(text: &str) -> Self {
        let mut out = Self::default();
        for (i, line) in text.lines().enumerate() {
            match serde_json::from_str::<Entry>(line) {
                Ok(e) if e.n == i + 1 && e.prev == out.head && out.of(&e.piece).is_none() => {
                    out.entries.push(e);
                }
                _ => {
                    out.problem = Some(format!("the chain is broken at line {}", i + 1));
                    break;
                }
            }
            out.head = hash(line);
        }
        out
    }

    pub fn load(dir: &Path) -> Result<Self> {
        let path = dir.join(FILE);
        if !path.exists() {
            return Ok(Self::default());
        }
        let text = fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))?;
        Ok(Self::parse(&text))
    }

    pub fn of(&self, piece: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.piece == piece)
    }

    /// Compares the record with the pieces, given as name -> text.
    pub fn check(&self, files: &BTreeMap<String, String>) -> Vec<(String, String)> {
        let mut out: Vec<_> = self.problem.iter().map(|p| (FILE.to_string(), p.clone())).collect();
        for e in &self.entries {
            match files.get(&e.piece) {
                None => out.push((e.piece.clone(), "is in the record, but was removed. Restore it".into())),
                Some(text) if hash(text) != e.sha256 => out.push((
                    e.piece.clone(),
                    "was changed after it was recorded. Restore it, and write a new piece that replaces it"
                        .into(),
                )),
                Some(_) => {}
            }
        }
        out
    }
}

/// Adds every piece without mistakes that is not in the record yet. Returns their names.
pub fn seal(dir: &Path, root: Option<&Path>) -> Result<Vec<String>> {
    seal_with(dir, root, &|root, file| crate::audit::old_file(root, "HEAD", file).ok().flatten())
}

/// Like `seal`. `old` gives a file as it was before the change.
pub(crate) fn seal_with(
    dir: &Path,
    root: Option<&Path>,
    old: &dyn Fn(&Path, &str) -> Option<String>,
) -> Result<Vec<String>> {
    let path = dir.join(FILE);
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
        use crate::audit::git;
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
