//! The record of a puzzle: a chain of hashes that shows if a piece was changed or removed later.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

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
