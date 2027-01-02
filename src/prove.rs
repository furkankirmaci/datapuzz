//! Does a test or proof show anything? It must fail without the change, without the code, or if the code is broken.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, bail};

use crate::ask::{Question, questions};
use crate::files::{changed_lines, git, has_link, inside, lend, mentions, packages, private_dir, take_back};
use crate::mutate::{comment, is_text, mutants, own_tests};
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
    let folders = packages(root);
    let policy = &policy.in_copy(root, &folders);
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
        lend(root, &base, &folders, policy.contains());
        if copied.is_ok() && run(command, &base, policy).is_none() {
            passing.insert(command.clone());
        }
        if !take_back(&base, &folders) {
            bail!(
                "cannot remove a link to packages in {path}. Remove it by hand before you delete that folder"
            );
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

/// Whether a command loads the file as code, as in `node -e "require('./src/cart.js')"`. Then it is no test that it runs.
fn loads(command: &str, file: &str) -> bool {
    command.match_indices(file).any(|(i, _)| {
        let before = command[..i].trim_end_matches("./").trim_end_matches(['"', '\'', '`', '\\']);
        ["require(", "import(", "require ", "import ", "from "].iter().any(|w| before.ends_with(w))
    })
}

/// A proof that does not count, as (piece, command, problem).
pub(crate) type EmptyProof = (String, String, String);

/// What a look at the proofs found.
#[derive(Default)]
pub(crate) struct Found {
    pub empty: Vec<EmptyProof>,
    /// Lines that no proof looks at: it also passes if they are gone or do the opposite. As (piece, problem).
    pub open: Vec<(String, String)>,
    pub notes: Vec<String>,
    /// How many lines have a break that no proof noticed.
    pub spots: usize,
    /// How many lines have only a reason why nothing proves them.
    pub excused: usize,
    /// How many changed lines there was no time to break.
    pub untried: usize,
    /// Files with a proof that was seen to notice broken code.
    pub covered: BTreeSet<String>,
    /// Files of new pieces whose proofs could not be looked at, and why.
    pub unclear: BTreeMap<String, &'static str>,
}

/// Proofs that say nothing about the code: they also pass if the files that their piece quotes are empty. Looks at it
/// in copies, and then whether the others notice broken code. `fresh` are the pieces that came with the change.
pub(crate) fn empty_proofs(
    puzzle: &Puzzle,
    fresh: &BTreeSet<String>,
    proofs: &[&(String, String)],
    root: &Path,
    revision: &str,
    policy: &Policy,
) -> Result<Found> {
    let (mut out, mut sound, mut todo) = (Found::default(), Vec::new(), Vec::new());
    if proofs.is_empty() {
        return Ok(out);
    }
    let list = git(root, &["ls-files", "-z", "--cached", "--others", "--exclude-standard"])?;
    let folders = packages(root);
    let policy = &policy.in_copy(root, &folders);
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
        lend(root, &to, &folders, policy.contains());
        Ok(to)
    };
    let remove = |place: &Path| {
        if take_back(place, &folders) {
            let _ = fs::remove_dir_all(place);
        }
    };
    for (name, command) in proofs {
        let Some(piece) = puzzle.pieces.get(name) else { continue };
        let code: BTreeSet<&str> = piece
            .basis
            .iter()
            .filter_map(|b| match b {
                // The test itself is not what it tests.
                Basis::Quote { tool: false, file, .. }
                    if !mentions(command, file) || loads(command, file) =>
                {
                    Some(file.as_str())
                }
                _ => None,
            })
            .filter(|f| inside(root, f).is_some() && !has_link(root, f))
            .collect();
        if code.is_empty() {
            // The code of an older piece can have moved since.
            if fresh.contains(name) {
                let problem =
                    format!("quote the code that the proof `{command}` is about, with source FILE: \"...\"");
                out.empty.push((name.clone(), command.clone(), problem));
            }
            continue;
        }
        todo.push((name, command, code));
    }
    // Whether it passes in a copy, how long that takes, whether it passes without the code, and whether a comment breaks it.
    let tries = in_parallel(todo.len(), |i| {
        let (_, command, code) = &todo[i];
        let place = copy()?;
        let start = Instant::now();
        let whole = run(command, &place, policy).is_none();
        let first = start.elapsed();
        // The first time can have to build everything. What counts is how long it takes after that.
        let (mut took, mut harmless) = (first, true);
        let noted: Vec<_> = code.iter().filter(|f| !comment(f).is_empty()).collect();
        if whole && (first >= SLOW || !noted.is_empty()) {
            for file in noted {
                let path = place.join(file);
                let text = fs::read_to_string(&path)?;
                let gap = if text.ends_with('\n') || text.is_empty() { "" } else { "\n" };
                fs::write(&path, format!("{text}{gap}{} datapuzz\n", comment(file)))?;
            }
            let start = Instant::now();
            harmless = run(command, &place, policy).is_none();
            took = took.min(start.elapsed());
        }
        let mut blank = Ok(());
        for file in code {
            let path = place.join(file);
            blank = blank.and_then(|()| fs::create_dir_all(path.parent().unwrap_or(&place)));
            // Without its own tests, nothing in it could fail.
            let text = fs::read_to_string(&path).unwrap_or_default();
            let tests: Vec<&str> =
                own_tests(file, &text).map_or(Vec::new(), |n| text.lines().skip(n - 1).collect());
            blank = blank.and_then(|()| fs::write(&path, tests.join("\n")));
        }
        let without = blank.is_ok() && run(command, &place, policy).is_none();
        remove(&place);
        blank?;
        Ok((whole, took, first >= SLOW, without, harmless))
    })?;
    for ((name, command, code), (whole, took, builds, without, harmless)) in todo.into_iter().zip(tries) {
        let files: BTreeSet<String> = code.iter().map(ToString::to_string).collect();
        let code = code.into_iter().collect::<Vec<_>>().join(", ");
        if without {
            let problem = format!(
                "the proof `{command}` also passes if {code} is empty, so it proves nothing about it"
            );
            out.empty.push((name.clone(), command.clone(), problem));
        } else if whole && !harmless {
            let problem = format!(
                "the proof `{command}` fails if only a comment is added to {code}: it reads the text of the code instead of \
                 running it, or cannot run twice"
            );
            out.empty.push((name.clone(), command.clone(), problem));
        } else if !whole {
            out.notes.push(format!(
                "{name}: cannot tell if the proof `{command}` needs {code}, because it fails in a copy of the project"
            ));
            if fresh.contains(name) {
                let why = "its proof fails in a copy of the project, which lacks files that git ignores, other than \
                           packages, and what an earlier run left behind";
                out.unclear.extend(files.into_iter().map(|f| (f, why)));
            }
        } else {
            sound.push(Sound { piece: name, command, files, took, builds });
        }
    }
    blind_proofs(puzzle, fresh, &sound, root, revision, policy, &copy, &remove, &mut out)?;
    Ok(out)
}

/// Does `work` for each number below `count` in a few threads. The results are in order.
fn in_parallel<T: Send>(count: usize, work: impl Fn(usize) -> Result<T> + Sync) -> Result<Vec<T>> {
    let next = AtomicUsize::new(0);
    let some = || -> Result<Vec<(usize, T)>> {
        let mut out = Vec::new();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            if i >= count {
                return Ok(out);
            }
            out.push((i, work(i)?));
        }
    };
    let mut all = Vec::new();
    for part in in_threads(count, some) {
        all.extend(part?);
    }
    all.sort_by_key(|(i, _)| *i);
    Ok(all.into_iter().map(|(_, t)| t).collect())
}

fn in_threads<T: Send>(most: usize, work: impl Fn() -> Result<T> + Sync) -> Vec<Result<T>> {
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get() / 2).clamp(1, 8).min(most);
    std::thread::scope(|s| {
        let all: Vec<_> = (0..threads).map(|_| s.spawn(&work)).collect();
        all.into_iter().map(|t| t.join().unwrap_or_else(|_| bail!("a check stopped"))).collect()
    })
}

/// A proof that passes with the code and fails without it.
struct Sound<'a> {
    piece: &'a String,
    command: &'a String,
    files: BTreeSet<String>,
    took: Duration,
    /// Whether it is slow the first time in a copy, so that it has to run once before the code is broken.
    builds: bool,
}

/// A change of the code by its number, and for each proof by its number: did it notice?
type Tried = (usize, Vec<(usize, bool)>);

/// How many changes of the code are tried at most, how many if they are small ones, and for how long. A proof that is slower than `SLOW` is left out.
const CHANGES: usize = 256;
const SMALL: usize = 16;
/// How many lines without a proof are told one by one.
const MOST_SHOWN: usize = 10;
const PATIENCE: Duration = Duration::from_secs(30);
const SLOW: Duration = Duration::from_secs(10);

/// Breaks the changed lines of the code in many small ways, in copies, and looks which proofs notice. If a piece has only
/// proofs that notice nothing, they do not count. A new piece must have a proof that notices when a line of its code breaks.
#[allow(clippy::too_many_arguments)]
fn blind_proofs(
    puzzle: &Puzzle,
    fresh: &BTreeSet<String>,
    proofs: &[Sound],
    root: &Path,
    revision: &str,
    policy: &Policy,
    copy: &(dyn Fn() -> Result<PathBuf> + Sync),
    remove: &(dyn Fn(&Path) + Sync),
    out: &mut Found,
) -> Result<()> {
    let (mut proofs, slow): (Vec<&Sound>, Vec<&Sound>) = proofs.iter().partition(|p| p.took < SLOW);
    // One that notices saves the others of its piece, so the quick ones come first.
    proofs.sort_by_key(|p| p.took);
    out.notes.extend(slow.iter().map(|p| {
        format!("{}: the proof `{}` is too slow to see if it notices broken code", p.piece, p.command)
    }));
    for p in slow.iter().filter(|p| fresh.contains(p.piece)) {
        let why = "its proof takes longer than 10 seconds, so nobody can see if it notices broken code";
        out.unclear.extend(p.files.iter().map(|f| (f.clone(), why)));
    }
    let mut asked: Vec<(&Sound, &str, Question)> = Vec::new();
    let mut lines_in_all = 0;
    let mut changes = Vec::new();
    let names: BTreeSet<&String> = proofs.iter().flat_map(|p| &p.files).filter(|f| !is_text(f)).collect();
    let files: Vec<_> =
        names.into_iter().filter_map(|f| Some((f, fs::read_to_string(root.join(f)).ok()?))).collect();
    // Without one of its checks a test still passes, so breaks of it tell nothing.
    let breakable = |file: &str, text: &str| !crate::changes::is_test(file, text);
    let count = files.iter().filter(|(f, text)| breakable(f, text)).count();
    for (file, text) in &files {
        let mut lines = changed_lines(root, revision, file, text);
        let new = |p: &&&Sound| p.files.contains(*file) && fresh.contains(p.piece);
        if lines.is_empty() && proofs.iter().any(|p| new(&p)) {
            lines = (1..=text.lines().count()).collect();
        }
        let mut all = questions(file, text, &lines);
        all.retain(|q| policy.questions || q.sure());
        if let Some(p) = proofs.iter().find(|p| !all.is_empty() && new(p)) {
            let tests = tests(root, puzzle, p.piece, file)?;
            for q in all {
                let place = format!("{file}:{}", q.line);
                let inputs = said(puzzle, fresh, "tried ", &place);
                let inputs: Vec<&str> = inputs
                    .into_iter()
                    .filter_map(|(_, i)| i.trim().strip_prefix('"')?.strip_suffix('"'))
                    .collect();
                let seen = tests.iter().any(|t| q.seen(t));
                if !seen
                    && !inputs
                        .iter()
                        .filter(|_| q.takes_input())
                        .any(|i| q.fits(i) && tests.iter().any(|t| t.contains(i)))
                {
                    asked.push((p, file, q));
                }
            }
        }
        if !breakable(file, text) {
            continue;
        }
        let most = (CHANGES / count).max(2);
        let all = mutants(file, text, &lines, usize::MAX);
        lines_in_all += all.iter().map(|m| m.line).collect::<BTreeSet<_>>().len();
        changes.extend(mutants(file, text, &lines, most).into_iter().map(|m| (file.as_str(), m)));
    }
    ask(puzzle, fresh, &asked, root, out)?;
    if changes.is_empty() {
        out.covered.extend(proofs.iter().flat_map(|p| p.files.iter().cloned()));
        return Ok(());
    }
    let builds = proofs.iter().any(|p| p.builds);
    // For each change that was tried: which proofs look at the file, and whether they noticed.
    let work = |next: &AtomicUsize, todo: &[usize]| -> Result<Vec<Tried>> {
        let (place, mut tried) = (copy()?, Vec::new());
        for p in proofs.iter().filter(|p| p.builds) {
            run(p.command, &place, policy);
        }
        let start = Instant::now();
        while let Some(&i) = todo.get(next.fetch_add(1, Ordering::Relaxed)) {
            if start.elapsed() >= PATIENCE {
                break;
            }
            let (file, change) = &changes[i];
            let path = place.join(file);
            let text = fs::read_to_string(&path)?;
            // Python and make do not see a change of the same length within a second.
            let put = |text: &str, later: u64| -> Result<()> {
                fs::write(&path, text)?;
                let time = SystemTime::now() + Duration::from_secs(later);
                Ok(fs::File::options().write(true).open(&path)?.set_modified(time)?)
            };
            put(&change.apply(&text), 4 * i as u64 + 2)?;
            let (mut noticed, mut done) = (Vec::new(), BTreeSet::new());
            for (k, p) in proofs.iter().enumerate().filter(|(_, p)| p.files.contains(*file)) {
                if done.contains(p.piece) {
                    continue;
                }
                let limit = (p.took.as_secs_f64() * 4.0).ceil() as u64 + 2;
                let limit = limit.min(policy.timeout.unwrap_or(u64::MAX));
                let policy = Policy { timeout: Some(limit), ..policy.clone() };
                let broken = run(p.command, &place, &policy).is_some();
                if broken {
                    done.insert(p.piece);
                }
                noticed.push((k, broken));
            }
            tried.push((i, noticed));
            put(&text, 4 * i as u64 + 4)?;
        }
        remove(&place);
        Ok(tried)
    };
    let (mut strong, mut weak): (Vec<usize>, Vec<usize>) =
        (0..changes.len()).partition(|i| changes[*i].1.strong);
    // Spread over the code, in case the time is up before the end.
    strong.sort_by_key(|i| i.reverse_bits());
    let mut tried: Vec<Tried> = Vec::new();
    let next = AtomicUsize::new(0);
    // Each thread builds all of it once, so a build gets few of them.
    let most = if builds { 2 } else { usize::MAX };
    for part in in_threads(strong.len().min(most), || work(&next, &strong)) {
        tried.extend(part?);
    }
    // If nothing looks at a line, smaller changes of it tell nothing new.
    let place = |i: usize| (changes[i].0, changes[i].1.line);
    let open: BTreeSet<_> =
        tried.iter().filter(|(_, r)| !r.iter().any(|(_, n)| *n)).map(|(i, _)| place(*i)).collect();
    weak.retain(|i| !open.contains(&place(*i)));
    weak.truncate(if builds { 0 } else { SMALL.saturating_sub(strong.len()) });
    let most = strong.len() + weak.len();
    let next = AtomicUsize::new(0);
    for part in in_threads(weak.len(), || work(&next, &weak)) {
        tried.extend(part?);
    }
    tried.sort();
    let lines_tried = tried.iter().map(|(i, _)| place(*i)).collect::<BTreeSet<_>>().len();
    let skipped = |i: &&usize| !tried.iter().any(|(t, _)| t == *i);
    let left: BTreeSet<_> = strong.iter().filter(skipped).map(|i| place(*i)).collect();
    out.untried = left.len()
        + lines_in_all
            .saturating_sub(changes.iter().map(|(f, m)| (f, m.line)).collect::<BTreeSet<_>>().len());
    if out.untried > 0 {
        out.notes.push(format!(
            "only {lines_tried} of {lines_in_all} changed lines were tried, so others can be unproven too"
        ));
    } else if tried.len() < most {
        out.notes.push(format!("only {} of {} small changes of the code were tried", tried.len(), most));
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
                out.empty.push((piece.clone(), p.command.clone(), problem));
            }
        }
    }
    let seeing = proofs.iter().filter(|p| !blind.contains(p.piece));
    out.covered.extend(seeing.flat_map(|p| p.files.iter().cloned()));
    // For each line: what it became unnoticed, and whether that shows that nothing looks at it.
    let mut lines: BTreeMap<(&str, usize), (Vec<String>, bool)> = BTreeMap::new();
    for (i, result) in &tried {
        let mut good = result.iter().filter(|(k, _)| !blind.contains(proofs[*k].piece)).peekable();
        if good.peek().is_none() {
            continue;
        }
        let (file, change) = &changes[*i];
        if !good.any(|(_, n)| *n) {
            let (unnoticed, unseen) = lines.entry((file, change.line)).or_default();
            unnoticed.push(change.says());
            // Right code often does the same after a small change, so only those who want hard questions have to answer.
            *unseen |= change.strong || policy.questions;
        }
    }
    let mut more = Vec::new();
    for ((file, line), (unnoticed, unseen)) in lines {
        let place = format!("{file}:{line}");
        let text = fs::read_to_string(root.join(file))?;
        let old = text.lines().nth(line - 1).unwrap_or_default().trim();
        let what = format!("no proof notices if `{old}` {}", unnoticed.join(" or "));
        let new = |p: &&&Sound| fresh.contains(p.piece) && !blind.contains(p.piece);
        let owner = proofs.iter().filter(new).find(|p| p.files.contains(file));
        if let Some((piece, why)) = excuse(puzzle, fresh, &place) {
            out.excused += 1;
            out.notes.push(format!("{place}: {what}. {piece} says: {why}"));
            continue;
        }
        out.spots += 1;
        // So many that a list of them helps nobody.
        if unseen && owner.is_some() && out.open.len() >= MOST_SHOWN {
            more.push(place);
            continue;
        }
        match owner.filter(|_| unseen) {
            Some(p) => {
                // To say once what to do is enough.
                let hint = if out.open.iter().any(|(name, t)| name == p.piece && t.contains("Prove a case")) {
                    String::new()
                } else {
                    format!(". Prove a case that needs this line, or write `- unproven {place}: REASON`")
                };
                out.open.push((p.piece.clone(), format!("{place}: {what}{hint}")));
            }
            None => out.notes.push(format!("{place}: {what}")),
        }
    }
    if let Some((name, _)) = out.open.last().filter(|_| !more.is_empty()) {
        out.open.push((
            name.clone(),
            format!("{} more lines that no proof looks at: {}", more.len(), more.join(", ")),
        ));
    }
    Ok(())
}

/// The text where an input of a proof can be: the commands of a piece, the files that they name, and all tests.
fn tests(root: &Path, puzzle: &Puzzle, piece: &str, code: &str) -> Result<Vec<String>> {
    let basis = puzzle.pieces.get(piece).map(|p| &p.basis[..]).unwrap_or_default();
    let mut all: Vec<String> = basis
        .iter()
        .filter_map(|b| if let Basis::Proof { command, .. } = b { Some(command.clone()) } else { None })
        .collect();
    let commands = all.join("\n");
    for file in git(root, &["ls-files", "-z", "--cached", "--others", "--exclude-standard"])? {
        let test = (is_test(&file) || mentions(&commands, &file)) && !is_text(&file) && file != code;
        if test && inside(root, &file).is_some() && !has_link(root, &file) {
            all.extend(fs::read_to_string(root.join(&file)));
        }
    }
    Ok(all)
}

/// Asks for inputs that often show a mistake, and that no proof is known to have tried.
fn ask(
    puzzle: &Puzzle,
    fresh: &BTreeSet<String>,
    asked: &[(&Sound, &str, Question)],
    root: &Path,
    out: &mut Found,
) -> Result<()> {
    for (p, file, q) in asked {
        let (line, what) = (q.line, q.ask());
        let place = format!("{file}:{line}");
        // A reason for the whole file is about its proofs, and not about code that is wrong.
        let reason = excuse(puzzle, fresh, &place);
        if let Some((piece, why)) = reason.or_else(|| excuse(puzzle, fresh, file).filter(|_| !q.sure())) {
            out.excused += 1;
            out.notes.push(if q.sure() {
                format!("{place}: this {}. {piece} says: {why}", q.danger())
            } else {
                format!("{place}: no proof is known to try {what}. {piece} says: {why}")
            });
            continue;
        }
        let text = fs::read_to_string(root.join(file))?;
        let code = text.lines().nth(line - 1).unwrap_or_default().trim();
        if q.sure() {
            let tried = if q.takes_input() {
                format!("prove {what} and write `- tried {place}: \"INPUT\"`, or ")
            } else {
                String::new()
            };
            out.spots += 1;
            out.open.push((
                p.piece.clone(),
                format!("{place}: `{code}` {}. If it is right all the same, {tried}write `- unproven {place}: REASON`", q.danger()),
            ));
            continue;
        }
        let hint = if out.open.iter().any(|(name, t)| name == p.piece && t.contains("Add it to a proof")) {
            String::new()
        } else {
            format!(
                ". Add it to a proof and write `- tried {place}: \"INPUT\"`, with the input as the proof has it, or write \
                 `- unproven {place}: REASON`"
            )
        };
        out.spots += 1;
        out.open.push((p.piece.clone(), format!("{place}: `{code}` is often wrong for {what}{hint}")));
    }
    Ok(())
}

/// What new pieces say in Basis about a line or file, as (piece, text), for `WORD FILE:LINE: TEXT`.
fn said<'a>(
    puzzle: &'a Puzzle,
    fresh: &BTreeSet<String>,
    word: &str,
    place: &str,
) -> Vec<(&'a str, &'a str)> {
    let new = puzzle.live().filter(|p| fresh.contains(&p.name));
    new.flat_map(|p| p.basis.iter().map(move |b| (p, b)))
        .filter_map(|(p, b)| {
            let Basis::Inference(text) = b else { return None };
            let text = text.strip_prefix(word)?.trim_start().strip_prefix(place)?.strip_prefix(':')?.trim();
            (!text.is_empty()).then_some((p.name.as_str(), text))
        })
        .collect()
}

/// Why no proof can notice a break of this line or file, as a new piece says it in Basis: `unproven FILE:LINE: REASON` or
/// `unproven FILE: REASON`.
pub(crate) fn excuse<'a>(
    puzzle: &'a Puzzle,
    fresh: &BTreeSet<String>,
    place: &str,
) -> Option<(&'a str, &'a str)> {
    // A reason for one line is none for the file.
    let line = |why: &str| why.split_once(':').is_some_and(|(n, _)| n.parse::<usize>().is_ok());
    said(puzzle, fresh, "unproven ", place).into_iter().find(|(_, why)| !line(why))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::{Rules, audit};

    /// A command that runs `a.py` and looks at it.
    fn python(what: &str) -> String {
        let name = if cfg!(windows) { "python" } else { "python3" };
        format!("{name} -B -c \"import a; assert {what}\"")
    }

    #[test]
    fn code_that_a_command_loads_is_no_test() {
        for command in [
            "node -e \"require('./src/a.js')\"",
            "node -e \"import(\\\"./src/a.js\\\").then(f)\"",
            "node --input-type=module -e \"import f from './src/a.js'\"",
            "php -r \"require 'src/a.js';\"",
        ] {
            assert!(loads(command, "src/a.js"), "{command}");
        }
        for command in ["node src/a.js", "node -e \"fs.readFileSync('src/a.js')\"", "node \"./src/a.js\""] {
            assert!(!loads(command, "src/a.js"), "{command}");
        }
    }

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
        fs::write(root.join("a.py"), "a = 1 + 2\nb = 7\nc = 'x'\n").unwrap();
        let find = |word: &str| {
            if cfg!(windows) {
                format!("type a*.py | findstr /C:\"{word}\"")
            } else {
                format!("cat a*.py | grep -F '{word}'")
            }
        };
        let (one, three) = (python("a.a == 3"), python("a.c"));
        let look = |proofs: &[String]| {
            let head =
                "---\nby: ann\nintent: finding\nconfidence: high\n---\nDone.\n## Must\n- own: d\n## Basis\n";
            let mut text = format!("{head}- source a.py: \"b = 7\"\n");
            proofs.iter().for_each(|p| text += &format!("- proof own: `{p}`\n"));
            fs::write(dir.join("fix.puzz.md"), text).unwrap();
            audit(&dir, Some(&root), &Rules { prove: true, ..Rules::default() }).unwrap()
        };
        // One runs the file, but only sees whether something is in it. The other only reads its text.
        for (proof, problem) in [
            (python("set('abc') & set(dir(a))"), "does not look at what the code does"),
            (find("b = 7"), "does not look at what the code does"),
            (python("len(open('a' + '.py').read()) == 24"), "fails if only a comment is added to a.py"),
        ] {
            let a = look(&[proof]);
            assert!(format!("{:?}", a.puzzle.problems).contains(problem), "{:?}", a.puzzle.problems);
            assert!(a.proven()[0].2.is_none());
        }
        let a = look(&[one.clone(), three.clone()]);
        // Nothing looks at the second line.
        assert_eq!(a.puzzle.problems.len(), 1, "{:?}", a.puzzle.problems);
        let problem = &a.puzzle.problems[0].1;
        assert!(
            problem.starts_with("a.py:2: no proof notices if `b = 7` is gone or becomes `b = 15`."),
            "{problem}"
        );
        assert!(a.proven()[0].2.is_some());
        assert!(crate::report::report(&a).contains("**1 of 1 proven, 1 possible weak spot**"));
        // A test that the piece quotes is no code that needs a proof.
        fs::create_dir(root.join("tests")).unwrap();
        fs::write(root.join("tests/a.py"), "x = 7\nassert x == 7\n").unwrap();
        let a = look(&[one.clone(), format!("{three}`\n- source tests/a.py: \"x = 7\"\n- because `x")]);
        assert_eq!(a.puzzle.problems.len(), 1, "{:?}", a.puzzle.problems);
        assert!(a.puzzle.problems[0].1.starts_with("a.py:2: ") && a.unnoticed == 1);
        // A reason settles it, and a person sees the reason. It is about this line only.
        let with = |why: &str| {
            let a = look(&[one.clone(), format!("{three}`\n{why}\n- because `x")]);
            (a.puzzle.problems.len(), a.unnoticed, a.notes.iter().any(|n| n.ends_with("fix says: a label")))
        };
        assert_eq!(with("- unproven a.py:2: a label"), (0, 0, true));
        assert_eq!(with("- unproven a.py:2:"), (1, 1, false));
        assert_eq!(with("- unproven a.py:21: a label"), (1, 1, false));
        // One break of the line is noticed, so the other is only a note.
        let a = look(&[one.clone(), python("a.b < 9"), three.clone()]);
        assert!(a.puzzle.problems.is_empty() && a.unnoticed == 1, "{:?}", a.puzzle.problems);
        let note = "a.py:2: no proof notices if `b = 7` becomes `b = 8`";
        assert!(a.notes.iter().any(|n| n == note), "{:?}", a.notes);
        assert_eq!(fs::read_to_string(root.join("a.py")).unwrap(), "a = 1 + 2\nb = 7\nc = 'x'\n");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_input_that_was_asked_for_must_be_in_a_proof() {
        let root = private_dir("ask").unwrap();
        let dir = root.join("p");
        fs::create_dir_all(&dir).unwrap();
        git(&root, &["init", "-q"]).unwrap();
        fs::write(root.join("datapuzz.json"), "{\"questions\": true}").unwrap();
        fs::write(root.join("a.py"), "def f(a, b=[]):\n    return b + [a]\n").unwrap();
        let look = |more: &str| {
            let text = format!(
                "---\nby: ann\nintent: finding\nconfidence: high\n---\nDone.\n## Must\n- own: d\n## Basis\n\
                 - source a.py: \"def f(a, b=[]):\"\n- proof own: `{}`\n{more}\n",
                python("a.f(7) == [7]")
            );
            fs::write(dir.join("fix.puzz.md"), text).unwrap();
            let a = audit(&dir, Some(&root), &Rules { prove: true, ..Rules::default() }).unwrap();
            (a.puzzle.problems.iter().map(|(_, p)| p.clone()).collect::<Vec<_>>(), a.excused)
        };
        let (problems, _) = look("- because");
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].starts_with("a.py:1: `def f(a, b=[]):` is often wrong for two calls"),
            "{problems:?}"
        );
        assert_eq!(look("- tried a.py:1: \"a.f(7)\""), (vec![], 0));
        // Not in the proof, empty, and another line.
        for no in ["- tried a.py:1: \"a.f(9)\"", "- tried a.py:1: \"\"", "- tried a.py:2: \"a.f(7)\""] {
            assert_eq!(look(no).0.len(), 1, "{no}");
        }
        assert_eq!(look("- unproven a.py:1: b is never changed"), (vec![], 1));
        // Only if the rules want it.
        fs::remove_file(root.join("datapuzz.json")).unwrap();
        assert_eq!(look("- because"), (vec![], 0));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn every_changed_file_needs_a_proof_also_in_ci() {
        let root = private_dir("files").unwrap();
        let dir = root.join("p");
        let write = |name: &str, text: &str| fs::write(root.join(name), text).unwrap();
        let who = ["-c", "user.name=t", "-c", "user.email=t@t.invalid", "-c", "commit.gpgsign=false"];
        let commit = || {
            git(&root, &["add", "."]).unwrap();
            git(&root, &[&who[..], &["commit", "-qm", "x", "--no-verify"]].concat()).unwrap();
        };
        fs::create_dir_all(&dir).unwrap();
        git(&root, &["init", "-q"]).unwrap();
        for name in ["a.py", "b.py", "test_a.py", "x.lock"] {
            write(name, "");
        }
        commit();
        git(&root, &["branch", "base"]).unwrap();
        write("a.py", "a = 1\nb = 2\n");
        write("b.py", "c = 3\n");
        write("test_a.py", "assert 3\n");
        write("x.lock", "c = 3\n");
        let look = |since: &str, more: &str| {
            if !more.is_empty() {
                let text = format!(
                    "---\nby: ann\nintent: finding\nconfidence: high\n---\nI changed a.py, b.py, test_a.py and x.lock.\n\
                     ## Must\n- own: d\n## Basis\n- source a.py: \"a = 1\"\n- proof own: `{}`\n{more}\n",
                    python("a.a == 1")
                );
                write("p/fix.puzz.md", &text);
            }
            let rules = Rules { prove: true, since: Some(since.into()), ..Rules::default() };
            let a = audit(&dir, Some(&root), &rules).unwrap();
            let problems: Vec<_> = a.puzzle.problems.iter().map(|(_, p)| p[..6].to_string()).collect();
            (problems, a.excused)
        };
        // The second line of a.py, and all of b.py. Nobody proves a test or a lock file.
        let all = (vec!["a.py:2".to_string(), "b.py i".into()], 0);
        assert_eq!(look("HEAD", "- because"), all);
        // A reason for a line is none for its file.
        assert_eq!(look("HEAD", "- unproven b.py:1: x"), all);
        assert_eq!(look("HEAD", "- unproven b.py: x\n- unproven a.py:2: y"), (vec![], 2));
        // The same once it is in the record and committed.
        look("HEAD", "- because");
        crate::seal::seal(&dir, Some(&root)).unwrap();
        commit();
        assert_eq!(look("base", ""), all);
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
