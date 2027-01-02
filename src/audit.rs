//! Checks beyond the format: do the tests pass, and is anything shared where people do not see it?

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};

use crate::changes::{Change, changes, is_from, no_commits};
use crate::files::old_file;
use crate::piece::{Basis, EXTENSION, Intent, Must, Piece, Rel};
use crate::policy::{self, Policy};
use crate::prove::{empty_proofs, excuse, passing_in};
use crate::puzzle::Puzzle;
use crate::record;
use crate::scan::scan;
use crate::shell::{self, run};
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
    /// Run the tests that the policy allows, too.
    pub tests: bool,
    /// Run every proof, too, and see whether it needs the code that it is about.
    pub prove: bool,
    /// The image of a container for the proofs.
    pub container: Option<String>,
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
    /// Proofs that also pass without the code, as (piece name, command).
    pub empty: BTreeSet<(String, String)>,
    /// Tests of bugs that no longer succeed, because the bug is gone.
    pub fixed: Notes,
    pub signatures: bool,
    /// Whether the proofs were run.
    pub prove: bool,
    /// How many lines have a small break that no proof noticed. Mistakes and notes name them.
    pub unnoticed: usize,
    /// How many lines and files have only a reason why nothing proves them.
    pub excused: usize,
    /// How many changed lines there was no time to break.
    pub untried: usize,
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
    let (mut tests, mut of_bugs, mut proofs) = (Notes::new(), BTreeSet::new(), BTreeSet::new());
    for p in out.puzzle.live() {
        for b in &p.basis {
            let Some(command) = b.command() else { continue };
            let test = (p.name.clone(), command.clone());
            match b {
                Basis::BugTest(_) => drop(of_bugs.insert(test.clone())),
                Basis::Proof { .. } => drop(proofs.insert(test.clone())),
                _ => {}
            }
            // One command can prove several things.
            if !tests.contains(&test) {
                tests.push(test);
            }
        }
    }
    // What a person allowed by name. All other proofs get no secrets.
    let asked = |c: &String| rules.run.contains(c) || (rules.tests && policy.tests.contains(c));
    let container = rules.container.clone().or_else(|| policy.container.clone());
    let unread = policy.for_proofs(container);
    if rules.prove && !proofs.is_empty() {
        shell::ready(&unread)?;
    }
    let (tests, skipped): (Notes, Notes) =
        tests.into_iter().partition(|t| asked(&t.1) || (rules.prove && proofs.contains(t)));
    out.skipped = skipped;
    let commands: BTreeSet<&String> = tests.iter().map(|(_, c)| c).collect();
    let mut failed = BTreeMap::new();
    for command in commands {
        let limits = if asked(command) { &policy } else { &unread };
        match run(command, base, limits) {
            None => drop(out.passed.insert(command.clone())),
            Some(problem) => drop(failed.insert(command, problem)),
        }
    }
    let change = match since {
        Some(since) if !first => Change::since(base, since, &out.puzzle, &policy)?,
        _ => Change::default(),
    };
    // What backs its piece, as (piece name, command).
    let mut good: BTreeSet<(String, String)> =
        tests.iter().filter(|t| out.passed.contains(&t.1)).cloned().collect();
    // Whoever tells of a change shows nothing with a test that passed before it, too. Whoever only looks into something
    // can, so without `before` it does not count against them.
    let counts = |t: &&(String, String)| {
        rules.before.is_some()
            || (change.told.contains(&t.0) && !of_bugs.contains(*t) && !change.brings(&t.1))
    };
    let asking: BTreeSet<String> = good.iter().filter(counts).map(|(_, c)| c.clone()).collect();
    if let Some(before) = rules.before.as_deref().or(since).filter(|_| !asking.is_empty()) {
        let (known, other): (BTreeSet<_>, BTreeSet<_>) = asking.into_iter().partition(asked);
        let mut weak = passing_in(&known, base, before, &policy, true)?;
        weak.extend(passing_in(&other, base, before, &unread, true)?);
        let is_weak = |t: &&(String, String)| weak.contains(&t.1) && counts(t);
        good.retain(|t| !is_weak(&t));
        // What the code has to do can have held before. But then another proof of the piece must show the change.
        let shown = |name: &String| good.iter().any(|t| t.0 == *name && proofs.contains(t));
        let bare = |t: &&(String, String)| is_weak(t) && !(proofs.contains(*t) && shown(&t.0));
        out.weak = tests.iter().filter(bare).cloned().collect();
    }
    if rules.prove {
        out.prove = true;
        let ran: Vec<_> = tests.iter().filter(|t| proofs.contains(*t) && out.passed.contains(&t.1)).collect();
        let revision = rules.before.as_deref().or(since).unwrap_or("HEAD");
        // In CI the pieces of the change are in the record already.
        let fresh: BTreeSet<String> = (out.puzzle.live())
            .filter(|p| out.puzzle.record.of(&p.name).is_none() || !is_from(dir, base, revision, &p.name))
            .map(|p| p.name.clone())
            .collect();
        // A piece that explains this change must fit its end, although it was recorded on the way.
        let explains =
            |n: &&String| out.puzzle.pieces[*n].basis.iter().any(|b| matches!(b, Basis::Proof { .. }));
        let mut lost = Vec::new();
        for name in fresh.iter().filter(explains) {
            // What was never there is a mistake already, and not dated.
            let dated = |file: &str| {
                let says = format!("quotes '{file}'");
                out.puzzle.dated.iter().any(|(n, what)| n == name && what.starts_with(&says))
            };
            let before = |file: &str| if dated(file) { old_file(base, revision, file) } else { Ok(None) };
            for (file, quote) in out.puzzle.lost_quotes(name, &before)? {
                if dated(file) {
                    let text = format!(
                        "'{file}' no longer contains: {quote}. If that is right, quote what is there now, in a new piece \
                         that replaces this one if it is recorded"
                    );
                    lost.push((name.clone(), text));
                }
            }
        }
        out.puzzle.problems.extend(lost);
        let found = empty_proofs(&out.puzzle, &fresh, &ran, base, revision, &unread)?;
        for (name, command, _) in &found.empty {
            out.empty.insert((name.clone(), command.clone()));
        }
        good.retain(|t| !out.empty.contains(t));
        out.puzzle.problems.extend(found.empty.into_iter().map(|(name, _, problem)| (name, problem)));
        out.puzzle.problems.extend(found.open);
        out.notes.extend(found.notes);
        out.unnoticed = found.spots;
        out.excused = found.excused;
        out.untried = found.untried;
        out.notes.extend(change.lost(base, revision));
        let (mistakes, notes) = scan(&out.puzzle, &fresh, base, revision, &policy.for_proofs(None));
        out.excused += notes.len();
        out.puzzle.problems.extend(mistakes);
        out.notes.extend(notes);
        let more = strict_rules(&out.puzzle, &fresh, &good, &policy);
        out.puzzle.problems.extend(more);
        let quotes = |name: &String, file: &String| {
            let it = |b: &Basis| matches!(b, Basis::Quote { tool: false, file: f, .. } if f == file);
            out.puzzle.pieces[name].basis.iter().any(it)
        };
        let mut open = change.to_prove(base, &out.puzzle);
        for file in found.unclear.keys() {
            if let Some(piece) = fresh.iter().find(|n| quotes(n, file))
                && open.iter().all(|(f, _)| *f != file)
            {
                open.push((file, piece));
            }
        }
        let (mut problems, mut reasons) = (Vec::new(), Vec::new());
        for (file, piece) in open {
            // A proof that is wrong itself is a mistake already. A test that a person allowed is fine.
            let known =
                tests.iter().any(|t| quotes(&t.0, file) && (!good.contains(t) || !proofs.contains(t)));
            if found.covered.contains(file) || known {
                continue;
            }
            if let Some((name, why)) = excuse(&out.puzzle, &fresh, file) {
                reasons.push(format!("{file}: nothing proves it. {name} says: {why}"));
                continue;
            }
            let why = found.unclear.get(file).copied().unwrap_or("no piece with a proof quotes it");
            problems.push((
                piece.clone(),
                format!("{file} is unproven: {why}. Correct that, or write `- unproven {file}: REASON`"),
            ));
        }
        out.excused += reasons.len();
        out.puzzle.problems.extend(problems);
        out.notes.extend(reasons);
        if !proofs.is_empty() && unread.container.is_none() {
            out.notes.push(
                "the proofs ran with your rights. With --container IMAGE they have no network and change no file".into(),
            );
        }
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
            good.contains(&(name.to_string(), command.to_string()))
                || out.fixed.iter().any(|(n, c)| n == name && c == command)
        });
        out.puzzle.problems.extend(bad);
    }
    // Only what was asked for can be missing. Otherwise it is listed as not run.
    let ran = rules.prove || rules.tests || !rules.run.is_empty();
    let shows = |p: &Piece, c: &String| {
        let test = (p.name.clone(), c.clone());
        !ran || good.contains(&test) || out.fixed.contains(&test)
    };
    out.notes.extend(change.notes(&out.puzzle, &shows));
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

/// What new pieces lack if the rules ask for proofs by two authors, or for examples.
fn strict_rules(
    puzzle: &Puzzle,
    fresh: &BTreeSet<String>,
    good: &BTreeSet<(String, String)>,
    policy: &Policy,
) -> Notes {
    let mut out = Notes::new();
    let new = || puzzle.live().filter(|p| fresh.contains(&p.name));
    // The files that need it, with who proved something about them, and a piece that quotes them.
    let mut files: BTreeMap<&String, (BTreeSet<String>, &String)> = BTreeMap::new();
    for p in new() {
        let proves = p.basis.iter().any(|b| {
            matches!(b, Basis::Proof { .. })
                && b.command().is_some_and(|c| good.contains(&(p.name.clone(), c.clone())))
        });
        for b in &p.basis {
            let Basis::Quote { tool: false, file, .. } = b else { continue };
            if policy.independent.iter().any(|i| policy::matches(i, file)) {
                let (by, _) = files.entry(file).or_insert_with(|| (BTreeSet::new(), &p.name));
                by.extend(proves.then(|| p.by.to_lowercase()));
            }
        }
    }
    for (file, (by, name)) in files.into_iter().filter(|(_, (by, _))| by.len() < 2) {
        let who = by.into_iter().next().map_or("nobody".into(), |by| format!("only {by}"));
        out.push((
            name.clone(),
            format!(
                "{file} needs proofs by two authors, and {who} has one. Let another agent write its own piece with \
                 proofs, from the lines under Must and without a look at the code"
            ),
        ));
    }
    for p in new().filter(|_| policy.examples) {
        for m in p.must.iter().filter(|m| m.what.matches('`').count() < 2) {
            out.push((
                p.name.clone(),
                format!("'{}' in Must needs an example, such as: `f([])` is `0`", m.name),
            ));
        }
    }
    out
}

/// Claims that no passing test backs. A finding or objection needs a test of its own. A decision or
/// result can also rest on claims that all have one.
/// `passed` takes the name of a piece and a command that it names.
pub fn untested(puzzle: &Puzzle, passed: &dyn Fn(&str, &str) -> bool) -> Notes {
    let mut good: BTreeSet<&str> = BTreeSet::new();
    loop {
        let before = good.len();
        for p in puzzle.pieces.values().filter(|p| p.intent.is_claim()) {
            let shows = |b: &Basis| b.command().is_some_and(|c| passed(&p.name, c));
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

impl Audit {
    /// What to say after the number of proven requirements, so that it does not promise too much.
    pub fn weak_spots(&self) -> String {
        let mut out = match self.unnoticed {
            0 => String::new(),
            1 => ", 1 possible weak spot".into(),
            n => format!(", {n} possible weak spots"),
        };
        if self.untried > 0 {
            out += &format!(", {} changed lines not tried", self.untried);
        }
        if self.excused > 0 {
            out += &format!(", {} excused without proof", self.excused);
        }
        out
    }

    /// Each requirement as (piece, requirement, who proved it), without a name if it is open.
    pub fn proven(&self) -> Vec<(&Piece, &Must, Option<&str>)> {
        let holds = |(p, c): &&(&Piece, &String)| {
            self.passed.contains(*c) && !self.empty.contains(&(p.name.clone(), (*c).clone()))
        };
        let all = self.puzzle.requirements().into_iter();
        // Somebody else than the author is worth more.
        all.map(|(piece, must, proofs)| {
            let good: Vec<_> = proofs.iter().filter(holds).map(|(p, _)| p.by.as_str()).collect();
            let other = good.iter().find(|by| !by.eq_ignore_ascii_case(&piece.by)).or(good.first());
            (piece, must, other.copied())
        })
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::changes::Said;
    use crate::files::{git, mentions};
    use crate::seal::seal;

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
    fn rules_can_ask_for_more() {
        let root = crate::files::private_dir("more").unwrap();
        let dir = root.join("p");
        fs::create_dir_all(&dir).unwrap();
        git(&root, &["init", "-q"]).unwrap();
        fs::write(root.join("a.py"), "a = 3\n").unwrap();
        let python = if cfg!(windows) { "python" } else { "python3" };
        let piece = |by: &str, must: &str, more: &str| {
            let text = format!(
                "---\nby: {by}\nintent: finding\nconfidence: high\n---\nI changed a.py.\n## Must\n- own: {must}\n## Basis\n\
                 - source a.py: \"a = 3\"\n- proof own: `{python} -B -c \"import a; assert a.a == 3\"`\n{more}\n"
            );
            fs::write(dir.join(format!("{by}.puzz.md")), text).unwrap();
        };
        let look = |rules: &str| {
            fs::write(root.join(policy::FILE), rules).unwrap();
            let a = audit(&dir, Some(&root), &Rules { prove: true, ..Rules::default() }).unwrap();
            a.puzzle.problems.into_iter().map(|(_, p)| p).collect::<Vec<_>>()
        };
        piece("ann", "a is right", "");
        assert!(look("{}").is_empty());
        let found = look(r#"{"independent": ["*.py"]}"#);
        assert!(found.len() == 1 && found[0].contains("only ann has one"), "{found:?}");
        let found = look(r#"{"examples": true}"#);
        assert!(found.len() == 1 && found[0].contains("'own' in Must needs an example"), "{found:?}");
        let found = look(r#"{"scan": ["echo a.py:1:1: bad", "echo a.py:9:1: old"]}"#);
        assert!(found.len() == 1 && found[0].starts_with("a.py:1: bad"), "{found:?}");
        let found = look(r#"{"scan": ["exit 3"]}"#);
        assert!(found.len() == 1 && found[0].contains("did not work"), "{found:?}");
        piece("ann", "`a` is `3`", "- unproven a.py:1: wanted");
        piece("bob", "`a` is `3`", "");
        let all = r#"{"independent": ["*.py"], "examples": true, "scan": ["echo a.py:1:1: bad"]}"#;
        assert!(look(all).is_empty(), "{:?}", look(all));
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
            seal(&dir, Some(&root)).unwrap();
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
        seal(&dir, Some(&root)).unwrap();
        assert!(lost("HEAD"));
        run(&["reset", "-q", "--hard"]).unwrap();

        assert!(run(&["merge", "-q", "main"]).is_err(), "both added to the record");
        theirs();
        assert!(lost("HEAD"), "the piece from here is not in the record");
        seal(&dir, Some(&root)).unwrap();
        assert!(!lost("HEAD") && !lost("main"));
        // What was recorded here cannot be changed on the way.
        let piece = dir.join("here.puzz.md");
        let text = fs::read_to_string(&piece).unwrap();
        fs::write(&piece, text.replace("- a: b", "- a: c")).unwrap();
        theirs();
        seal(&dir, Some(&root)).unwrap();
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
        seal(&dir, Some(&root)).unwrap();
        assert_eq!(wrong(Some("ann")).0, ["a"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_new_piece_fits_the_end_of_the_change() {
        let root = std::env::temp_dir().join(format!("datapuzz-lost-{}", std::process::id()));
        let dir = root.join("p");
        fs::create_dir_all(&dir).unwrap();
        let commit = || {
            let who = ["-c", "user.name=t", "-c", "user.email=t@t.invalid", "-c", "commit.gpgsign=false"];
            git(&root, &["add", "."]).unwrap();
            git(&root, &[&who[..], &["commit", "-qm", "x"]].concat()).unwrap();
        };
        let write = |path: &str, text: &str| fs::write(root.join(path), text).unwrap();
        let piece = |name: &str, head: &str, quote: &str, basis: &str| {
            let text = format!(
                "---\nby: a\nintent: finding\nconfidence: low\n{head}\n---\na.py\n## Must\n- m: x\n## Basis\n- source a.py: \"{quote}\"\n{basis}"
            );
            write(&format!("p/{name}.puzz.md"), &text);
        };
        let lost = |since: &str| {
            let rules = Rules { since: Some(since.into()), prove: true, ..Rules::default() };
            let all = audit(&dir, Some(&root), &rules).unwrap().puzzle.problems;
            let names = all.into_iter().filter(|(_, t)| t.contains("no longer contains")).map(|(n, _)| n);
            names.collect::<Vec<_>>()
        };
        let proof = "- proof m: `git --version`\n";
        git(&root, &["init", "-q"]).unwrap();
        write("a.py", "old = 1\n");
        write("p/README.md", include_str!("../GUIDE.md"));
        commit();
        write("a.py", "new = 1\nsafe = 2\n");
        piece("first", "", "safe = 2", proof);
        // What the change removes can be quoted, and a finding without a proof stays as it was.
        piece("gone", "", "old = 1", proof);
        piece("seen", "", "safe = 2", "");
        seal(&dir, Some(&root)).unwrap();
        commit();
        assert!(lost("HEAD~1").is_empty());
        write("a.py", "new = 1\n");
        commit();
        assert_eq!(lost("HEAD~2"), ["first"]);
        // For a later change it is an old piece.
        assert!(lost("HEAD~1").is_empty());
        piece("second", "replaces: first", "new = 1", proof);
        seal(&dir, Some(&root)).unwrap();
        commit();
        assert!(lost("HEAD~3").is_empty());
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
