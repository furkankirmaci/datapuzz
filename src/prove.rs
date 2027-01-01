//! Does a test or proof show anything? It must fail without the change, without the code, or if the code is broken.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, bail};

use crate::files::{git, has_link, inside, mentions, old_file, private_dir};
use crate::mutate::{is_text, mutants};
use crate::piece::Basis;
use crate::policy::Policy;
use crate::puzzle::Puzzle;
use crate::shell::run;

/// The tests that pass in an older revision. Files that a command names and that were not there are taken from
/// now, because the test itself is often new. With `newest`, tests that it names are, too.
pub(crate) fn passing_in(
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
            .filter(|w| inside(root, w).is_some() && !has_link(root, w) && !has_link(&base, w))
            // What is no test can be the changed code itself, and the old one must be looked at.
            .filter(|w| (newest && is_test(w)) || !base.join(w).exists())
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

/// Whether a file looks like a test, by its name.
fn is_test(path: &str) -> bool {
    let path = path.to_ascii_lowercase();
    ["test", "spec", "check"].iter().any(|w| path.contains(w))
}

/// A proof that does not count, as (piece, command, problem).
pub(crate) type EmptyProof = (String, String, String);

/// Proofs that say nothing about the code: they also pass if the files that their piece quotes are empty. Looks at it
/// in a copy. Returns (piece, command, problem), what could not be told, and the breaks of the code that no proof noticed.
pub(crate) fn empty_proofs(
    puzzle: &Puzzle,
    proofs: &[&(String, String)],
    root: &Path,
    revision: &str,
    policy: &Policy,
) -> Result<(Vec<EmptyProof>, Vec<String>, Vec<String>)> {
    let (mut bad, mut notes, mut sound) = (Vec::new(), Vec::new(), Vec::new());
    if proofs.is_empty() {
        return Ok((bad, notes, Vec::new()));
    }
    let list = git(root, &["ls-files", "-z", "--cached", "--others", "--exclude-standard"])?;
    let copy = || -> Result<PathBuf> {
        let to = private_dir("proof")?;
        for file in &list {
            let from = root.join(file);
            if inside(root, file).is_some() && !has_link(root, file) {
                let to = to.join(file);
                fs::create_dir_all(to.parent().unwrap_or(&to))?;
                fs::copy(from, to)?;
            }
        }
        Ok(to)
    };
    for (name, command) in proofs {
        let Some(piece) = puzzle.pieces.get(name) else { continue };
        let code: BTreeSet<&str> = piece
            .basis
            .iter()
            .filter_map(|b| match b {
                // The test itself is not what it tests.
                Basis::Quote { tool: false, file, .. } if !mentions(command, file) => Some(file.as_str()),
                _ => None,
            })
            .filter(|f| inside(root, f).is_some() && !has_link(root, f))
            .collect();
        let mut add = |problem: String| bad.push((name.clone(), command.clone(), problem));
        if code.is_empty() {
            // The code of an older piece can have moved since.
            if puzzle.record.of(name).is_none() {
                add(format!("quote the code that the proof `{command}` is about, with source FILE: \"...\""));
            }
            continue;
        }
        let place = copy()?;
        let start = Instant::now();
        let whole = run(command, &place, policy).is_none();
        let took = start.elapsed();
        let mut blank = Ok(());
        for file in &code {
            let path = place.join(file);
            blank = blank.and_then(|()| fs::create_dir_all(path.parent().unwrap_or(&place)));
            blank = blank.and_then(|()| fs::write(&path, ""));
        }
        let without = blank.is_ok() && run(command, &place, policy).is_none();
        let _ = fs::remove_dir_all(&place);
        blank?;
        let files: BTreeSet<String> = code.iter().map(ToString::to_string).collect();
        let code = code.into_iter().collect::<Vec<_>>().join(", ");
        if without {
            add(format!(
                "the proof `{command}` also passes if {code} is empty, so it proves nothing about it"
            ));
        } else if !whole {
            notes.push(format!(
                "{name}: cannot tell if the proof `{command}` needs {code}, because it fails in a copy of the project"
            ));
        } else {
            sound.push(Sound { piece: name, command, files, took });
        }
    }
    let unnoticed = blind_proofs(puzzle, &sound, root, revision, policy, &copy, &mut bad, &mut notes)?;
    Ok((bad, notes, unnoticed))
}

/// A proof that passes with the code and fails without it.
struct Sound<'a> {
    piece: &'a String,
    command: &'a String,
    files: BTreeSet<String>,
    took: Duration,
}

/// A change of the code by its number, and for each proof by its number: did it notice?
type Tried = (usize, Vec<(usize, bool)>);

/// How many changes of the code are tried at most, and for how long. A proof that is slower than `SLOW` is left out.
const CHANGES: usize = 16;
const PATIENCE: Duration = Duration::from_secs(60);
const SLOW: Duration = Duration::from_secs(10);

/// Breaks the changed lines of the code in many small ways, in copies, and looks which proofs notice. If a piece has only
/// proofs that notice nothing, they do not count. Returns what no proof at all notices, which is worth a look.
#[allow(clippy::too_many_arguments)]
fn blind_proofs(
    puzzle: &Puzzle,
    proofs: &[Sound],
    root: &Path,
    revision: &str,
    policy: &Policy,
    copy: &(dyn Fn() -> Result<PathBuf> + Sync),
    bad: &mut Vec<EmptyProof>,
    notes: &mut Vec<String>,
) -> Result<Vec<String>> {
    let (proofs, slow): (Vec<&Sound>, Vec<&Sound>) = proofs.iter().partition(|p| p.took < SLOW);
    notes.extend(slow.iter().map(|p| {
        format!("{}: the proof `{}` is too slow to see if it notices broken code", p.piece, p.command)
    }));
    let mut changes = Vec::new();
    let files: BTreeSet<&String> = proofs.iter().flat_map(|p| &p.files).filter(|f| !is_text(f)).collect();
    for file in &files {
        let Ok(text) = fs::read_to_string(root.join(file)) else { continue };
        let old = old_file(root, revision, file).ok().flatten().unwrap_or_default();
        let old: BTreeSet<&str> = old.lines().map(str::trim).collect();
        let numbered = || text.lines().enumerate().map(|(i, l)| (i + 1, l.trim()));
        let mut lines: BTreeSet<usize> =
            numbered().filter(|(_, l)| !old.contains(l)).map(|(i, _)| i).collect();
        let new = |p: &&&Sound| p.files.contains(*file) && puzzle.record.of(p.piece).is_none();
        if lines.is_empty() && proofs.iter().any(|p| new(&p)) {
            lines = numbered().map(|(i, _)| i).collect();
        }
        let most = (CHANGES / files.len()).max(2);
        changes.extend(mutants(file, &text, &lines, most).into_iter().map(|m| (file.as_str(), m)));
    }
    if changes.is_empty() {
        return Ok(Vec::new());
    }
    let (start, next) = (Instant::now(), AtomicUsize::new(0));
    // For each change that was tried: which proofs look at the file, and whether they noticed.
    let work = || -> Result<Vec<Tried>> {
        let (place, mut out) = (copy()?, Vec::new());
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some((file, change)) = changes.get(i).filter(|_| start.elapsed() < PATIENCE) else { break };
            let path = place.join(file);
            let text = fs::read_to_string(&path)?;
            // Python and make do not see a change of the same length within a second.
            let put = |text: &str, later: u64| -> Result<()> {
                fs::write(&path, text)?;
                let time = SystemTime::now() + Duration::from_secs(later);
                Ok(fs::File::options().write(true).open(&path)?.set_modified(time)?)
            };
            put(&change.apply(&text), 4 * i as u64 + 2)?;
            let looks = proofs.iter().enumerate().filter(|(_, p)| p.files.contains(*file));
            let noticed = looks.map(|(k, p)| {
                let limit = (p.took.as_secs() * 4 + 5).min(policy.timeout.unwrap_or(u64::MAX));
                let policy = Policy { timeout: Some(limit), ..policy.clone() };
                (k, run(p.command, &place, &policy).is_some())
            });
            out.push((i, noticed.collect()));
            put(&text, 4 * i as u64 + 4)?;
        }
        let _ = fs::remove_dir_all(&place);
        Ok(out)
    };
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get() / 2).clamp(1, 4);
    let mut tried = Vec::new();
    for part in std::thread::scope(|s| {
        let all: Vec<_> = (0..threads).map(|_| s.spawn(work)).collect();
        all.into_iter().map(|t| t.join().unwrap_or_else(|_| bail!("a check stopped"))).collect::<Vec<_>>()
    }) {
        tried.extend(part?);
    }
    tried.sort();
    if tried.len() < changes.len() {
        notes.push(format!("only {} of {} small changes of the code were tried", tried.len(), changes.len()));
    }
    let pieces: BTreeSet<&String> = proofs.iter().map(|p| p.piece).collect();
    let mut blind = BTreeSet::new();
    for piece in pieces {
        let own = |r: &Vec<(usize, bool)>| -> Vec<bool> {
            r.iter().filter(|(k, _)| proofs[*k].piece == piece).map(|(_, n)| *n).collect()
        };
        let seen: Vec<_> = tried.iter().map(|(_, r)| own(r)).filter(|r| !r.is_empty()).collect();
        if seen.len() > 1 && !seen.iter().flatten().any(|n| *n) {
            blind.insert(piece);
            for p in proofs.iter().filter(|p| p.piece == piece) {
                let problem = format!(
                    "the proof `{}` does not look at what the code does: it also passed after each of {} changes that \
                     break the code",
                    p.command,
                    seen.len()
                );
                bad.push((piece.clone(), p.command.clone(), problem));
            }
        }
    }
    let mut unnoticed = Vec::new();
    for (i, result) in &tried {
        let good: Vec<_> = result.iter().filter(|(k, _)| !blind.contains(proofs[*k].piece)).collect();
        if !good.is_empty() && !good.iter().any(|(_, n)| *n) {
            let (file, change) = &changes[*i];
            let new = match change.new.trim() {
                "" => "is gone".into(),
                new => format!("becomes `{new}`"),
            };
            unnoticed.push(format!(
                "{file}:{}: no proof notices if `{}` {new}",
                change.line,
                change.old.trim()
            ));
        }
    }
    Ok(unnoticed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::{Rules, audit};

    #[test]
    fn a_proof_needs_the_code() {
        let root = std::env::temp_dir().join(format!("datapuzz-proofs-{}", std::process::id()));
        let dir = root.join("p");
        fs::create_dir_all(&dir).unwrap();
        git(&root, &["init", "-q"]).unwrap();
        fs::write(root.join("a.txt"), "right").unwrap();
        let find = |word: &str| {
            if cfg!(windows) {
                format!("type a*.txt | findstr {word}")
            } else {
                format!("cat a*.txt | grep {word}")
            }
        };
        let goal = "---\nby: lead\nintent: task\n---\nDo it.\n## Must\n- one: a\n- two: b\n- three: c\n";
        fs::write(dir.join("goal.puzz.md"), goal).unwrap();
        let fix = |basis: &str| {
            let head =
                "---\nby: ann\nintent: finding\nconfidence: high\n---\nDone.\n## Must\n- own: d\n## Basis\n";
            fs::write(dir.join("fix.puzz.md"), format!("{head}{basis}")).unwrap();
        };
        let look = |prove: bool| audit(&dir, Some(&root), &Rules { prove, ..Rules::default() }).unwrap();
        let good = find("right");
        fix(&format!(
            "- source a.txt: \"right\"\n- proof goal.one: `{good}`\n- proof own: `{good}`\n\
             - proof goal.two: `exit 0`\n- proof goal.no: `exit 0`\n"
        ));
        let a = look(false);
        assert!(a.passed.is_empty() && a.skipped.len() == 2, "nothing runs unless it is allowed");
        let a = look(true);
        let state: Vec<_> = a.proven().into_iter().map(|(_, m, by)| (m.name.clone(), by.is_some())).collect();
        let want = [("own", true), ("one", true), ("two", false), ("three", false)];
        assert_eq!(state, want.map(|(n, by)| (n.to_string(), by)));
        let text = format!("{:?}", a.puzzle.problems);
        assert!(text.contains("proves 'goal.no', which no"), "{text}");
        assert!(text.contains("the proof `exit 0` also passes if a.txt is empty"), "{text}");
        assert_eq!(a.puzzle.problems.len(), 2, "{text}");
        let gaps: Vec<_> = a.puzzle.gaps(false).iter().map(ToString::to_string).collect();
        assert!(gaps.contains(&"nothing proves goal.three: c".to_string()), "{gaps:?}");
        assert!(!gaps.iter().any(|g| g.contains("goal.two")), "{gaps:?}");
        // Proofs that held before the change are fine only next to one that shows it.
        git(&root, &["add", "."]).unwrap();
        let who = ["-c", "user.name=t", "-c", "user.email=t@t.invalid", "-c", "commit.gpgsign=false"];
        git(&root, &[&who[..], &["commit", "-qm", "x"]].concat()).unwrap();
        fs::write(root.join("a.txt"), "right new").unwrap();
        let weak = || {
            let rules = Rules { prove: true, before: Some("HEAD".into()), ..Rules::default() };
            audit(&dir, Some(&root), &rules).unwrap().weak.len()
        };
        fix(&format!("- source a.txt: \"right\"\n- proof own: `{good}`\n"));
        assert_eq!(weak(), 1);
        fix(&format!(
            "- source a.txt: \"right\"\n- proof own: `{good}`\n- proof goal.one: `{}`\n",
            find("new")
        ));
        assert_eq!(weak(), 0);
        // One that fails, and one that does not say which code it is about.
        fix(&format!("- proof own: `{}`\n- proof goal.one: `{good}`\n", find("wrong")));
        let a = look(true);
        assert!(a.proven().iter().all(|(.., by)| by.is_none()));
        let text = format!("{:?}", a.puzzle.problems);
        assert!(text.contains("failed: ") && text.contains("quote the code that the proof"), "{text}");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_proof_must_look_at_what_the_code_does() {
        let root = std::env::temp_dir().join(format!("datapuzz-blind-{}", std::process::id()));
        let dir = root.join("p");
        fs::create_dir_all(&dir).unwrap();
        git(&root, &["init", "-q"]).unwrap();
        fs::write(root.join("a.py"), "a = 1 + 2\nb = 7\nc = 3 < 4\n").unwrap();
        let find = |word: &str| {
            if cfg!(windows) {
                format!("type a*.py | findstr /C:\"{word}\"")
            } else {
                format!("cat a*.py | grep -F '{word}'")
            }
        };
        let look = |proofs: &[String]| {
            let head =
                "---\nby: ann\nintent: finding\nconfidence: high\n---\nDone.\n## Must\n- own: d\n## Basis\n";
            let mut text = format!("{head}- source a.py: \"b = 7\"\n");
            proofs.iter().for_each(|p| text += &format!("- proof own: `{p}`\n"));
            fs::write(dir.join("fix.puzz.md"), text).unwrap();
            audit(&dir, Some(&root), &Rules { prove: true, ..Rules::default() }).unwrap()
        };
        // It reads the file, but only whether something is in it.
        let a = look(&[find(" = ")]);
        assert!(format!("{:?}", a.puzzle.problems).contains("does not look at what the code does"));
        assert!(a.proven()[0].2.is_none());
        let a = look(&[find("a = 1 + 2"), find("c = 3 < 4")]);
        assert!(a.puzzle.problems.is_empty(), "{:?}", a.puzzle.problems);
        assert!(a.proven()[0].2.is_some());
        // The number is that of the notes, which name them.
        assert_eq!(a.notes.iter().filter(|n| n.contains("no proof notices")).count(), 2, "{:?}", a.notes);
        assert!(crate::report::report(&a).contains("**1 of 1 proven, 2 possible weak spots**"));
        assert!(
            a.notes.iter().any(|n| n == "a.py:2: no proof notices if `b = 7` becomes `b = 8`"),
            "{:?}",
            a.notes
        );
        assert!(!a.notes.iter().any(|n| n.starts_with("a.py:1") || n.starts_with("a.py:3")), "{:?}", a.notes);
        assert_eq!(fs::read_to_string(root.join("a.py")).unwrap(), "a = 1 + 2\nb = 7\nc = 3 < 4\n");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_piece_cannot_reach_files_outside() {
        let root = private_dir("reach").unwrap();
        let (project, other) = (root.join("p"), root.join("other.txt"));
        fs::create_dir_all(project.join("puzzle")).unwrap();
        fs::write(&other, "mine").unwrap();
        git(&project, &["init", "-q"]).unwrap();
        for path in [other.to_string_lossy().replace('\\', "/"), "../other.txt".into()] {
            let text = format!(
                "---\nby: a\nintent: finding\nconfidence: high\n---\nx\n## Must\n- e: x\n## Basis\n- source {path}: \"mine\"\n- proof e: `exit 0`\n"
            );
            fs::write(project.join("puzzle/a.puzz.md"), text).unwrap();
            let rules = Rules { prove: true, ..Rules::default() };
            let a = audit(&project.join("puzzle"), Some(&project), &rules).unwrap();
            assert!(!a.puzzle.problems.is_empty() && a.proven()[0].2.is_none());
            assert_eq!(fs::read_to_string(&other).unwrap(), "mine", "{path}");
        }
        fs::remove_dir_all(&root).unwrap();
    }
}
