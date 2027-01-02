//! A folder of pieces: do they fit, and what is still missing?

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::path::{Component, Path};

use anyhow::{Context, Result};
use serde_json::{Value, json};

use crate::files::inside;
use crate::piece::{Basis, EXTENSION, Intent, Must, Need, Piece, Rel};
use crate::record::{Record, hash};

/// A requirement: the piece that has it, and the proofs for it as (piece, command).
pub type Requirement<'a> = (&'a Piece, &'a Must, Vec<(&'a Piece, &'a String)>);

#[derive(Debug, Default)]
pub struct Puzzle {
    pub pieces: BTreeMap<String, Piece>,
    /// Mistakes, as (piece name, what is wrong).
    pub problems: Vec<(String, String)>,
    /// How many quotes were found in their files.
    pub quotes: usize,
    /// Quotes from files that have changed since, as (piece name, what changed).
    pub dated: Vec<(String, String)>,
    pub record: Record,
    /// The quoted files, as they are now.
    pub sources: BTreeMap<String, Option<String>>,
    /// Quoted files as they were before the change, if a new piece quotes that version.
    pub(crate) before: BTreeMap<String, String>,
}

/// Something that keeps the puzzle from being finished. `Display` says who can do what about it.
#[derive(Debug, PartialEq, Eq)]
pub enum Gap<'a> {
    Hole {
        piece: &'a Piece,
        need: &'a Need,
        shape: Option<&'a Piece>,
    },
    /// Nobody gave a command that proves this.
    Unproven {
        piece: &'a Piece,
        must: &'a Must,
    },
    Conflict {
        piece: &'a Piece,
        target: &'a Piece,
    },
    Stale {
        piece: &'a Piece,
        on: &'a str,
        newest: &'a str,
    },
    Unreviewed {
        piece: &'a Piece,
    },
    /// The author of a task has not written a result for it, and has not agreed with one. `others` are results
    /// for it that the author could agree with, and `loose` those of the author that belong to no task.
    NoResult {
        task: Option<&'a Piece>,
        others: Vec<&'a str>,
        loose: Vec<&'a str>,
    },
}

impl fmt::Display for Gap<'_> {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Gap::Hole { piece, need, shape } => {
                let who = shape.map(|s| s.by.as_str()).or(need.from.as_deref()).unwrap_or("anyone");
                write!(f, "{who} must answer {}.{}", piece.name, need.name)?;
                if let Some(shape) = shape {
                    write!(f, " with a {}", shape.name)?;
                }
                write!(f, ": {}", need.ask)
            }
            Gap::Unproven { piece, must } => {
                write!(f, "nothing proves {}.{}: {}", piece.name, must.name, must.what)
            }
            Gap::Conflict { piece, target } => write!(
                f,
                "{} contradicts {}: {} replaces a piece, or someone else writes a decision based on both",
                piece.name,
                target.name,
                if piece.by == target.by {
                    piece.by.clone()
                } else {
                    format!("{} or {}", target.by, piece.by)
                },
            ),
            Gap::Stale { piece, on, newest } => write!(
                f,
                "{} must update {}: it is based on {on}, which {newest} replaced",
                piece.by, piece.name
            ),
            Gap::Unreviewed { piece } => {
                write!(f, "anyone but {} must review {}: agree, object or build on it", piece.by, piece.name)
            }
            Gap::NoResult { task, others, loose } => {
                match task {
                    Some(task) => write!(f, "{} must write a result for {}", task.by, task.name)?,
                    None => write!(f, "the lead must write a result")?,
                }
                if !others.is_empty() {
                    write!(f, ", or agree with {}", others.join(" or "))?;
                }
                if !loose.is_empty() {
                    write!(f, ". No link leads from {} to a task", loose.join(" or "))?;
                }
                Ok(())
            }
        }
    }
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether two names are the same author. `Ann` cannot pass as somebody else than `ann`.
fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

impl Puzzle {
    /// Reads every piece in `dir`. Quoted files are looked up from `root`. Without it, they are
    /// looked up from the current folder and then from the folder that `dir` is in.
    pub fn load(dir: &Path, root: Option<&Path>) -> Result<Self> {
        Self::load_since(dir, root, "HEAD")
    }

    /// Like `load`. A new piece can also quote files as they were in this git revision, because others may
    /// already have fixed what it found.
    pub fn load_since(dir: &Path, root: Option<&Path>, revision: &str) -> Result<Self> {
        Self::load_with(dir, root, Record::load(dir)?, &|root, file| {
            crate::files::old_file(root, revision, file).ok().flatten()
        })
    }

    /// `old` gives a file as it was before the change.
    pub(crate) fn load_with(
        dir: &Path,
        root: Option<&Path>,
        record: Record,
        old: &dyn Fn(&Path, &str) -> Option<String>,
    ) -> Result<Self> {
        let (mut files, mut links) = (BTreeMap::new(), Vec::new());
        for entry in fs::read_dir(dir).with_context(|| format!("cannot open folder {}", dir.display()))? {
            let path = entry?.path();
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            if let Some(name) = name.strip_suffix(EXTENSION) {
                // A link could show a file from anywhere on this computer.
                if !fs::symlink_metadata(&path).is_ok_and(|m| m.is_file()) {
                    links.push((name.to_string(), "is a link and not a file".to_string()));
                    continue;
                }
                let text =
                    fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))?;
                files.insert(name.to_string(), text);
            }
        }
        let beside = dir.join("..");
        let roots = root.map_or_else(|| vec![Path::new("."), &beside], |r| vec![r]);
        // Files inside the root only, so a piece cannot probe the rest of the disk.
        let now = |file: &str| {
            let bytes = roots.iter().find_map(|r| fs::read(inside(r, file)?).ok())?;
            Some(String::from_utf8_lossy(&bytes).into_owned())
        };
        // It may be gone by now, so only its path can be looked at. Git itself does not follow links.
        let plain = |file: &str| {
            Path::new(file).components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
        };
        let old = |file: &str| roots.iter().filter(|_| plain(file)).find_map(|r| old(r, file));
        let mut out = Self::build(files, record, now, old);
        out.problems.extend(links);
        Ok(out)
    }

    pub fn from_files(files: BTreeMap<String, String>, read: impl Fn(&str) -> Option<String>) -> Self {
        Self::build(files, Record::default(), read, |_| None)
    }

    fn build(
        files: BTreeMap<String, String>,
        record: Record,
        read: impl Fn(&str) -> Option<String>,
        old: impl Fn(&str) -> Option<String>,
    ) -> Self {
        let mut puzzle = Puzzle { problems: record.check(&files), record, ..Puzzle::default() };
        for (name, text) in files {
            match Piece::parse(&name, &text) {
                Ok(piece) => drop(puzzle.pieces.insert(name, piece)),
                Err(list) => puzzle.problems.extend(list.into_iter().map(|p| (name.clone(), p))),
            }
        }
        for b in puzzle.pieces.values().flat_map(|p| &p.basis) {
            if let Basis::Quote { file, .. } = b {
                puzzle.sources.entry(file.clone()).or_insert_with(|| read(file));
            }
        }
        let mut before = BTreeMap::new();
        for piece in puzzle.pieces.values().filter(|p| puzzle.record.of(&p.name).is_none()) {
            for b in &piece.basis {
                let Basis::Quote { file, quote, .. } = b else {
                    continue;
                };
                let now = puzzle.sources.get(file).and_then(Option::as_ref);
                if !before.contains_key(file) && !now.is_some_and(|t| has_quote(t, quote)) {
                    before.extend(old(file).map(|t| (file.clone(), t)));
                }
            }
        }
        puzzle.before = before;
        let mut found = Vec::new();
        let mut dated = Vec::new();
        for piece in puzzle.pieces.values() {
            let mut list = puzzle.check_links(piece);
            list.extend(puzzle.check_body(piece));
            list.extend(puzzle.check_quotes(piece, &mut dated));
            found.extend(list.into_iter().map(|p| (piece.name.clone(), p)));
        }
        if let Some(name) = puzzle.find_loop() {
            found.push((name, "its links lead back to itself".into()));
        }
        puzzle.problems.extend(found);
        let quoted = puzzle.pieces.values().flat_map(|p| &p.basis);
        let wrong = |t: &str| t.contains("' does not contain: ") || t.starts_with("cannot read '");
        puzzle.quotes = quoted.filter(|b| matches!(b, Basis::Quote { .. })).count()
            - puzzle.problems.iter().filter(|(_, t)| wrong(t)).count()
            - dated.len();
        puzzle.dated = dated;
        puzzle
    }

    fn broken(&self, name: &str) -> bool {
        !self.pieces.contains_key(name) && self.problems.iter().any(|(n, _)| n == name)
    }

    fn check_links(&self, piece: &Piece) -> Vec<String> {
        let mut out = Vec::new();
        for l in &piece.links {
            let Some(target) = self.pieces.get(&l.to) else {
                if !self.broken(&l.to) {
                    out.push(format!("links to '{}', which does not exist", l.to));
                }
                continue;
            };
            match l.rel {
                Rel::Answers => match target.need(l.need.as_deref()) {
                    None => {
                        let names: Vec<_> =
                            target.needs.iter().map(|n| format!("{}.{}", l.to, n.name)).collect();
                        out.push(format!("say which need of '{}' it answers: {}", l.to, names.join(", ")));
                    }
                    Some(n) => {
                        let want = self.need_shape(n).map(|s| s.name.as_str());
                        let have = piece.shape.as_deref().map(|s| self.newest(s));
                        if let Some(want) = want.filter(|_| want != have) {
                            out.push(format!(
                                "does not fit {}.{}, which takes the shape {want}",
                                l.to, n.name
                            ));
                        }
                    }
                },
                Rel::Replaces if target.by != piece.by => {
                    out.push(format!(
                        "only {} can replace '{}'. Write an objection instead",
                        target.by, l.to
                    ));
                }
                Rel::Agrees if same(&target.by, &piece.by) => {
                    out.push(format!("'{}' is your own piece: someone else must review it", l.to));
                }
                _ => {}
            }
        }
        for b in &piece.basis {
            if let Basis::Proof { of, .. } = b
                && self.required(piece, of).is_none()
                && !of.split_once('.').is_some_and(|(to, _)| self.broken(to))
            {
                out.push(format!("proves '{of}', which no '## Must' section asks for"));
            }
        }
        out
    }

    /// What a proof in `piece` is for: `name` in the piece itself, or `other.name`.
    fn required<'a>(&'a self, piece: &'a Piece, of: &str) -> Option<(&'a Piece, &'a Must)> {
        let (target, name) = match of.split_once('.') {
            Some((to, name)) => (self.pieces.get(to)?, name),
            None => (piece, of),
        };
        // The newest version counts. If that no longer asks for it, the old one still says what was meant.
        let newest = self.pieces.get(self.newest(&target.name)).unwrap_or(target);
        [newest, target].into_iter().find_map(|p| Some((p, p.must.iter().find(|m| m.name == name)?)))
    }

    /// Every requirement that stands, with the proofs for it as (piece, command).
    pub fn requirements(&self) -> Vec<Requirement<'_>> {
        let mut proofs = Vec::new();
        for p in self.live() {
            for b in &p.basis {
                if let Basis::Proof { of, command } = b
                    && let Some((target, must)) = self.required(p, of)
                {
                    proofs.push((target.name.as_str(), must.name.as_str(), p, command));
                }
            }
        }
        let of = |piece: &Piece, must: &Must| {
            let fits = proofs.iter().filter(|(t, m, ..)| *t == piece.name && *m == must.name);
            fits.map(|(_, _, p, c)| (*p, *c)).collect()
        };
        self.live().flat_map(|p| p.must.iter().map(move |m| (p, m))).map(|(p, m)| (p, m, of(p, m))).collect()
    }

    /// Whether a new piece has a quote that is no longer in the file, but was before the change.
    pub(crate) fn quotes_before(&self, file: &str, quote: &str) -> bool {
        let now = self.sources.get(file).and_then(Option::as_ref);
        !now.is_some_and(|t| has_quote(t, quote))
            && self.before.get(file).is_some_and(|t| has_quote(t, quote))
    }

    /// The quotes of a piece that are neither in their file now nor in what it was `before` the change, as (file, quote).
    pub(crate) fn lost_quotes(
        &self,
        name: &str,
        before: &dyn Fn(&str) -> Result<Option<String>>,
    ) -> Result<Vec<(&str, &str)>> {
        let mut out = Vec::new();
        for b in self.pieces.get(name).into_iter().flat_map(|p| &p.basis) {
            let Basis::Quote { file, quote, .. } = b else { continue };
            let now = self.sources.get(file).and_then(Option::as_ref);
            if !now.is_some_and(|t| has_quote(t, quote))
                && !before(file)?.is_some_and(|t| has_quote(&t, quote))
            {
                out.push((file.as_str(), quote.as_str()));
            }
        }
        Ok(out)
    }

    /// A recorded piece was checked when it was recorded, and a new one can quote what was there before
    /// the change. If the file has changed since, the quote is not wrong but from an older version.
    fn check_quotes(&self, piece: &Piece, dated: &mut Vec<(String, String)>) -> Vec<String> {
        let mut out = Vec::new();
        let entry = self.record.of(&piece.name);
        for b in &piece.basis {
            let Basis::Quote { file, quote, .. } = b else {
                continue;
            };
            let text = self.sources.get(file).and_then(Option::as_ref);
            let then = entry.and_then(|e| e.files.get(file));
            let recorded = then.is_some_and(|then| text.map(|t| hash(t)).as_ref() != Some(then));
            if recorded || (entry.is_none() && self.quotes_before(file, quote)) {
                dated.push((piece.name.clone(), format!("quotes '{file}', which has changed since")));
                continue;
            }
            match text {
                None => out.push(format!("cannot read '{file}'. Use a path inside the project")),
                Some(text) if !has_quote(text, quote) => {
                    out.push(format!("'{file}' does not contain: {quote}"));
                }
                Some(_) => {}
            }
        }
        out
    }

    fn shape_problem(&self, name: &str) -> Option<String> {
        match self.pieces.get(name) {
            Some(p) if p.intent == Intent::Shape => None,
            None if self.broken(name) => None,
            _ => Some(format!("there is no shape named '{name}'")),
        }
    }

    fn check_body(&self, piece: &Piece) -> Vec<String> {
        let Some(shape) = &piece.shape else {
            return vec![];
        };
        if let Some(problem) = self.shape_problem(shape) {
            return vec![problem];
        }
        let shape = self.pieces.get(self.newest(shape));
        shape.and_then(|s| piece.typed_body(Some(s)).err()).unwrap_or_default()
    }

    fn need_shape(&self, need: &Need) -> Option<&Piece> {
        let shape = self.pieces.get(self.newest(need.from.as_deref()?));
        shape.filter(|p| p.intent == Intent::Shape)
    }

    fn replacement(&self, name: &str) -> Option<&str> {
        // Others cannot make a piece disappear. That they tried is a mistake in their piece.
        let author = &self.pieces.get(name)?.by;
        let by = |p: &&Piece| p.by == *author && p.targets(Rel::Replaces).any(|t| t == name);
        self.pieces.values().find(by).map(|p| p.name.as_str())
    }

    /// Follows replacements to the piece that stands now.
    pub fn newest<'a>(&'a self, name: &'a str) -> &'a str {
        let mut now = name;
        // The bound ends the walk if replacements form a loop, which `find_loop` reports.
        for _ in 0..self.pieces.len() {
            match self.replacement(now) {
                Some(next) => now = next,
                None => break,
            }
        }
        now
    }

    /// Pieces that nothing has replaced.
    pub fn live(&self) -> impl Iterator<Item = &Piece> {
        self.pieces.values().filter(|p| self.replacement(&p.name).is_none())
    }

    /// The decision that settles a conflict. It is based on both pieces, and none of their authors wrote it.
    pub fn settled(&self, piece: &Piece, target: &Piece) -> Option<&Piece> {
        self.live().find(|d| {
            d.intent == Intent::Decision
                && ![piece, target].iter().any(|side| same(&side.by, &d.by))
                && [piece, target].iter().all(|side| d.targets(Rel::BasedOn).any(|t| t == side.name))
        })
    }

    /// The pieces that `piece` leads to through its links, also through several. Of a replaced piece, the newest
    /// version counts too.
    fn behind<'a>(&'a self, piece: &'a Piece) -> BTreeSet<&'a str> {
        let (mut seen, mut open) = (BTreeSet::new(), vec![piece]);
        while let Some(piece) = open.pop() {
            for name in piece.links.iter().flat_map(|l| [l.to.as_str(), self.newest(&l.to)]) {
                if seen.insert(name) {
                    open.extend(self.pieces.get(name));
                }
            }
        }
        seen
    }

    /// Whether `new` only brought `old` up to date with `piece`. Then `piece` need not be updated for it. Otherwise two
    /// pieces that build on each other would ask for updates without end.
    fn follows(&self, piece: &Piece, old: &str, new: &str) -> bool {
        let before = self.ground(old);
        let was = |name: &&str| *name != piece.name && self.newest(name) == piece.name;
        self.replacement(new).is_none()
            && self.ground(new).contains(piece.name.as_str())
            && !before.contains(piece.name.as_str())
            && before.iter().any(was)
    }

    /// What a piece is based on, also through others, in the versions that their authors named.
    fn ground<'a>(&'a self, name: &'a str) -> BTreeSet<&'a str> {
        let (mut seen, mut open) = (BTreeSet::new(), vec![name]);
        while let Some(piece) = open.pop().and_then(|n| self.pieces.get(n)) {
            open.extend(piece.targets(Rel::BasedOn).filter(|n| seen.insert(*n)));
        }
        seen
    }

    /// Whoever gave the work says when it is done: the author of each task that comes from no other piece writes a
    /// result for it, or agrees with one. An old result does not end a new task, so its links must lead to the task.
    /// Without any such link it still counts if its author gave only one task, as there is no doubt then.
    /// `datapuzz init` also leaves a task, which never ends.
    fn no_result(&self) -> Vec<Gap<'_>> {
        let results: Vec<&Piece> = self.live().filter(|p| p.intent == Intent::Result).collect();
        let is_task = |p: &&Piece| p.intent == Intent::Task && p.links.is_empty() && p.by != "datapuzz";
        let tasks: Vec<&Piece> = self.live().filter(is_task).collect();
        if tasks.is_empty() && results.is_empty() {
            return vec![Gap::NoResult { task: None, others: vec![], loose: vec![] }];
        }
        let behind: Vec<BTreeSet<&str>> = results.iter().map(|r| self.behind(r)).collect();
        let results = || results.iter().copied().zip(&behind);
        let is_loose = |behind: &BTreeSet<&str>| !tasks.iter().any(|t| behind.contains(t.name.as_str()));
        let mut out = Vec::new();
        for task in &tasks {
            let only = tasks.iter().filter(|t| t.by == task.by).count() == 1;
            let fits = |b: &BTreeSet<&str>| b.contains(task.name.as_str()) || (only && is_loose(b));
            let agreed = |r: &Piece| {
                self.live().any(|p| p.by == task.by && p.targets(Rel::Agrees).any(|t| t == r.name))
            };
            if results().any(|(r, b)| fits(b) && (r.by == task.by || agreed(r))) {
                continue;
            }
            let others = results().filter(|(_, b)| fits(b)).map(|(r, _)| r.name.as_str()).collect();
            let loose = results().filter(|(r, b)| r.by == task.by && is_loose(b));
            out.push(Gap::NoResult {
                task: Some(task),
                others,
                loose: loose.map(|(r, _)| r.name.as_str()).collect(),
            });
        }
        out
    }

    /// What is still missing. With `review`, also the claims that no other agent has looked at.
    pub fn gaps(&self, review: bool) -> Vec<Gap<'_>> {
        let mut out = Vec::new();
        for piece in self.live() {
            for need in &piece.needs {
                let filled = self.live().any(|p| {
                    p.links.iter().any(|l| {
                        l.rel == Rel::Answers
                            && self.newest(&l.to) == piece.name
                            && piece.need(l.need.as_deref()) == Some(need)
                    })
                });
                if !filled {
                    out.push(Gap::Hole { piece, need, shape: self.need_shape(need) });
                }
            }
        }
        let open = self.requirements().into_iter().filter(|(_, _, proofs)| proofs.is_empty());
        out.extend(open.map(|(piece, must, _)| Gap::Unproven { piece, must }));
        for piece in self.live() {
            for name in piece.targets(Rel::Contradicts) {
                let Some(target) = self.pieces.get(name).filter(|t| self.replacement(&t.name).is_none())
                else {
                    continue;
                };
                if self.settled(piece, target).is_none() {
                    out.push(Gap::Conflict { piece, target });
                }
            }
        }
        for piece in self.live() {
            let old = |n: &&str| self.replacement(n).is_some_and(|next| !self.follows(piece, n, next));
            for on in piece.targets(Rel::BasedOn).filter(old) {
                out.push(Gap::Stale { piece, on, newest: self.newest(on) });
            }
        }
        if review {
            for piece in self.live() {
                let matters = matches!(
                    piece.intent,
                    Intent::Shape | Intent::Finding | Intent::Decision | Intent::Result
                );
                let seen = self.live().filter(|p| !same(&p.by, &piece.by)).any(|p| {
                    [Rel::Agrees, Rel::BasedOn, Rel::Contradicts]
                        .into_iter()
                        .any(|rel| p.targets(rel).any(|t| t == piece.name))
                });
                if matters && !seen {
                    out.push(Gap::Unreviewed { piece });
                }
            }
        }
        out.extend(self.no_result());
        out
    }

    /// Sets aside every piece whose targets are all set aside. What remains is in or behind a loop.
    fn find_loop(&self) -> Option<String> {
        let mut left: BTreeSet<&str> = self.pieces.keys().map(String::as_str).collect();
        loop {
            let before = left.len();
            for p in self.pieces.values() {
                let shape = p.shape.as_deref().map(|s| self.newest(s));
                if !p.links.iter().map(|l| l.to.as_str()).chain(shape).any(|t| left.contains(t)) {
                    left.remove(p.name.as_str());
                }
            }
            if left.len() == before {
                return left.first().map(ToString::to_string);
            }
        }
    }

    /// The pieces as JSON for other programs.
    pub fn export(&self) -> Result<Value, String> {
        let mut out = Vec::new();
        for p in self.pieces.values() {
            let shape = p.shape.as_deref().and_then(|s| self.pieces.get(self.newest(s)));
            let links: Vec<_> = p
                .links
                .iter()
                .map(|l| {
                    let mut v = json!({"rel": l.rel, "to": l.to});
                    let need = self.pieces.get(&l.to).and_then(|t| t.need(l.need.as_deref()));
                    if let (Rel::Answers, Some(n)) = (l.rel, need) {
                        v["need"] = json!(n.name);
                    }
                    v
                })
                .collect();
            let basis: Vec<_> = p
                .basis
                .iter()
                .map(|b| match b {
                    Basis::Quote { tool, file, quote } => {
                        json!({"kind": if *tool { "tool" } else { "source" }, "file": file, "quote": quote})
                    }
                    Basis::Test(command) => json!({"kind": "test", "command": command}),
                    Basis::BugTest(command) => json!({"kind": "bug_test", "command": command}),
                    Basis::Proof { of, command } => json!({"kind": "proof", "of": of, "command": command}),
                    Basis::Inference(text) => json!({"kind": "inference", "text": text}),
                    Basis::Assumption(text) => json!({"kind": "assumption", "text": text}),
                })
                .collect();
            let needs: Vec<_> =
                p.needs.iter().map(|n| json!({"name": n.name, "from": n.from, "ask": n.ask})).collect();
            let mut v = json!({
                "name": p.name, "by": p.by, "intent": p.intent, "confidence": p.confidence,
                "shape": shape.map(|s| &s.name),
                "text": p.text, "body": p.typed_body(shape).map_err(|e| e.join("; "))?,
                "basis": basis, "links": links, "needs": needs,
            });
            if !p.must.is_empty() {
                let must = p.must.iter().map(|m| json!({"name": m.name, "what": m.what}));
                v["must"] = must.collect();
            }
            if !p.extra.is_empty() {
                v["extra"] = json!(p.extra);
            }
            if p.intent == Intent::Shape {
                v["body_schema"] = p.body_schema();
            }
            out.push(v);
        }
        Ok(json!({"datapuzz": "0.1", "pieces": out}))
    }
}

/// Whether `text` has the quote. `"a" and "b"` in one item are two quotes, with nothing else between them,
/// or a made-up sentence would look like a part of the file. `\"` is a quotation mark in the file.
fn has_quote(text: &str, quote: &str) -> bool {
    const ESCAPED: &str = "\u{1}";
    let text = squash(text);
    let has = |q: &str| !q.trim().is_empty() && text.contains(&squash(q));
    let marked = quote.replace("\\\"", ESCAPED);
    let either = |q: &str| has(&q.replace(ESCAPED, "\\\"")) || has(&q.replace(ESCAPED, "\""));
    let parts: Vec<&str> = marked.split('"').collect();
    let joined = |s: &str| matches!(s.trim(), "and" | "or" | "," | ", and" | ";" | "..." | "…");
    has(quote)
        || (parts.len() % 2 == 1
            && parts.iter().step_by(2).all(|q| either(q))
            && parts.iter().skip(1).step_by(2).all(|s| joined(s)))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TASK: (&str, &str) =
        ("goal", "---\nby: lead\nintent: task\n---\nWhy?\n## Needs\n- fix (Fix): where?\n");
    const SHAPE: (&str, &str) =
        ("Fix", "---\nby: coder\nintent: shape\n---\n## Fields\n- line (integer): n\n");
    const FIX: (&str, &str) = (
        "fix-1",
        "---\nby: coder\nintent: finding\nshape: Fix\nconfidence: high\nanswers: goal\n---\n\
        ## line\n3\n## Basis\n- source log: \"boom  now\"\n",
    );

    fn puzzle(files: &[(&str, &str)]) -> Puzzle {
        let files = files.iter().map(|(n, t)| (n.to_string(), t.to_string())).collect();
        Puzzle::from_files(files, |f| (f == "log").then(|| "big\nboom\nnow".into()))
    }

    #[test]
    fn nothing_can_be_put_between_quotes() {
        let text = "if state not in NEXT:\n  say(\"hi\")  # \\\"";
        for good in [
            "if state not in NEXT",
            "if state\" and \"NEXT",
            "if state\", \"not\" ... \"NEXT",
            "say(\"hi\")",
            "say(\\\"hi\\\")",
            "state\" and \"say(\\\"hi\\\")",
        ] {
            assert!(has_quote(text, good), "{good}");
        }
        for bad in [
            "if state\" is never checked against \"NEXT",
            "if state\" is wrong",
            "if state\" and \"",
            "if state\" and \"nothing",
            "say(\\\"ho\\\")",
        ] {
            assert!(!has_quote(text, bad), "{bad}");
        }
    }

    #[test]
    fn only_the_author_of_the_task_ends_it() {
        let task = piece("by: ann\nintent: task");
        let result = |by: &str| piece(&format!("by: {by}\nintent: result\nconfidence: high\nbased_on: goal"));
        let agree = |by: &str| piece(&format!("by: {by}\nintent: review\nagrees: r"));
        let open = |files: &[(&str, &str)]| {
            let p = puzzle(files);
            assert_eq!(p.problems, []);
            p.gaps(false).iter().map(ToString::to_string).collect::<Vec<_>>()
        };
        assert_eq!(open(&[("goal", &task)]), ["ann must write a result for goal"]);
        assert_eq!(
            open(&[("goal", &task), ("r", &result("bob"))]),
            ["ann must write a result for goal, or agree with r"]
        );
        // The task from `datapuzz init` waits for nobody.
        let setup = piece("by: datapuzz\nintent: task");
        assert_eq!(open(&[("setup", &setup), ("goal", &task)]), ["ann must write a result for goal"]);
        assert_eq!(open(&[("setup", &setup), ("goal", &task), ("r", &result("ann"))]), [""; 0]);
        // A task of one's own does not help.
        let own = piece("by: bob\nintent: task");
        assert_eq!(
            open(&[("goal", &task), ("own", &own), ("r", &result("bob"))]),
            ["ann must write a result for goal, or agree with r", "bob must write a result for own"]
        );
        assert_eq!(open(&[("goal", &task), ("r", &result("bob")), ("v", &agree("eve"))]).len(), 1);
        assert_eq!(open(&[("goal", &task), ("r", &result("bob")), ("v", &agree("ann"))]), [""; 0]);
        assert_eq!(open(&[("goal", &task), ("r", &result("ann"))]), [""; 0]);
    }

    #[test]
    fn a_result_ends_only_its_own_task() {
        let task = piece("by: ann\nintent: task");
        let asks = "---\nby: ann\nintent: task\n---\n## Needs\n- why: x?\n";
        let result = |links: &str| piece(&format!("by: ann\nintent: result\nconfidence: low\n{links}"));
        let quote = "---\nby: ann\nintent: result\nconfidence: low\n---\n## Basis\n- source log: \"big\"\n";
        let open = |files: &[(&str, &str)]| {
            let p = puzzle(files);
            assert_eq!(p.problems, []);
            p.gaps(false).iter().map(ToString::to_string).collect::<Vec<_>>()
        };
        let first = result("based_on: one");
        assert_eq!(open(&[("one", &task), ("r1", &first)]), [""; 0]);
        // The result of the first task is there already when the second one comes.
        let second = [("one", task.as_str()), ("two", asks), ("r1", &first)];
        assert_eq!(open(&second), ["anyone must answer two.why: x?", "ann must write a result for two"]);
        // The links can lead there through other pieces, also replaced ones.
        let found = piece("by: bob\nintent: finding\nconfidence: low\nanswers: two.why");
        let newer = piece("by: bob\nintent: finding\nconfidence: low\nanswers: two.why\nreplaces: f1");
        let r2 = result("based_on: f2");
        let all = [&second[..], &[("f1", &found), ("f2", &newer), ("r2", &r2)]].concat();
        assert_eq!(open(&all), [""; 0]);
        // Without a link it counts only if there is no doubt which task is meant.
        assert_eq!(open(&[("one", &task), ("r", quote)]), [""; 0]);
        let end = "ann must write a result for two. No link leads from r to a task";
        assert_eq!(open(&[("one", &task), ("two", &task), ("r1", &first), ("r", quote)]), [end]);
        let both = result("based_on: one, two");
        assert_eq!(open(&[("one", &task), ("two", &task), ("r", &both)]), [""; 0]);
    }

    #[test]
    fn nobody_settles_their_own_conflict() {
        let a = piece("by: ann\nintent: finding\nconfidence: high");
        let b = piece("by: bob\nintent: objection\nconfidence: high\ncontradicts: a");
        let end = |by: &str| {
            let d = piece(&format!("by: {by}\nintent: decision\nconfidence: high\nbased_on: a, b"));
            let p = puzzle(&[("a", &a), ("b", &b), ("d", &d)]);
            assert_eq!(p.problems, []);
            !p.gaps(false).iter().any(|g| matches!(g, Gap::Conflict { .. }))
        };
        assert_eq!(["ann", "bob", "Bob", "eve"].map(end), [false, false, false, true]);
        // Somebody else's replacement is a mistake, and does not make the piece disappear.
        let c = piece("by: bob\nintent: finding\nconfidence: high\nreplaces: a");
        let p = puzzle(&[("a", &a), ("c", &c)]);
        assert_eq!((p.problems.len(), p.live().count()), (1, 2));
    }

    #[test]
    fn reviews_are_optional() {
        let p = puzzle(&[("a", &piece("by: x\nintent: finding\nconfidence: low"))]);
        assert_eq!((p.gaps(false).len(), p.gaps(true).len()), (1, 2));
        assert_eq!(puzzle(&[TASK, SHAPE, FIX]).quotes, 1);
        assert_eq!(puzzle(&[TASK, SHAPE, ("f", &FIX.1.replace("boom", "x"))]).quotes, 0);
    }

    fn piece(head: &str) -> String {
        format!("---\n{head}\n---\ntext\n## Basis\n- inference: because\n")
    }

    fn gaps(p: &Puzzle) -> Vec<String> {
        assert_eq!(p.problems, []);
        p.gaps(true).iter().map(ToString::to_string).collect()
    }

    #[test]
    fn a_puzzle_from_start_to_finish() {
        let p = puzzle(&[TASK, SHAPE]);
        assert!(gaps(&p)[0].starts_with("coder must answer goal.fix with a Fix: where?"));
        let ask = "---\nby: x\nintent: question\n---\n## Needs\n- how (coder): which way?\n";
        assert!(gaps(&puzzle(&[("ask", ask)]))[0].starts_with("coder must answer ask.how: which"));
        let result = piece("by: lead\nintent: result\nconfidence: low\nbased_on: fix-1");
        let review = "---\nby: tester\nintent: review\nagrees: Fix, end\n---\n";
        let mut files = vec![TASK, SHAPE, FIX, ("end", &result), ("review", review)];
        assert_eq!(gaps(&puzzle(&files)), [""; 0]);

        let objection = piece("by: tester\nintent: objection\nconfidence: low\ncontradicts: fix-1");
        files.push(("no", &objection));
        assert!(gaps(&puzzle(&files))[0].contains("coder or tester replaces"));
        let ruling = piece("by: lead\nintent: decision\nconfidence: low\nbased_on: no, fix-1");
        let mut ruled = files.clone();
        ruled.push(("ruling", &ruling));
        assert!(gaps(&puzzle(&ruled))[0].contains("review ruling"));

        let newer = FIX.1.replace("answers: goal", "answers: goal\nreplaces: fix-1");
        files.push(("fix-2", &newer));
        let left = gaps(&puzzle(&files));
        assert!(left[0].contains("lead must update end") && left[1].contains("review fix-2"), "{left:?}");
        assert_eq!(left.len(), 2);
    }

    #[test]
    fn updates_of_pieces_that_build_on_each_other_end() {
        let make =
            |by: &str, links: &str| piece(&format!("by: {by}\nintent: finding\nconfidence: low{links}"));
        let mut files = vec![
            ("code", make("ann", "")),
            ("rule", make("bob", "\nbased_on: code")),
            ("code-2", make("ann", "\nbased_on: rule\nreplaces: code")),
        ];
        let stale = |files: &[(&str, String)]| -> Vec<String> {
            let p = puzzle(&files.iter().map(|(n, t)| (*n, t.as_str())).collect::<Vec<_>>());
            let gaps = p.gaps(false).iter().map(ToString::to_string).collect::<Vec<_>>();
            gaps.into_iter().filter(|g| g.contains("must update")).collect()
        };
        // The rule was made for the old code. Once it is about the new one, the code need not change again.
        let left = stale(&files);
        assert!(left.len() == 1 && left[0].starts_with("bob must update rule:"), "{left:?}");
        files.push(("rule-2", make("bob", "\nbased_on: code-2\nreplaces: rule")));
        assert_eq!(stale(&files), [""; 0]);
        // A rule that changes for another reason is news for the code.
        files.push(("rule-3", make("bob", "\nbased_on: code-2\nreplaces: rule-2")));
        let left = stale(&files);
        assert!(left.len() == 1 && left[0].starts_with("ann must update code-2:"), "{left:?}");
        files.push(("code-3", make("ann", "\nbased_on: rule-3\nreplaces: code-2")));
        assert_eq!(stale(&files), [""; 0]);
    }

    #[test]
    fn two_quotes_in_one_item() {
        assert!(has_quote("a b c", "a\" and \"c"));
        assert!(!has_quote("a b c", "a\" and \"x"));
        assert!(has_quote("say \"hi\" now", "say \"hi\""));
        assert!(!has_quote("a", "\""));
    }

    #[test]
    fn wrong_pieces_are_reported() {
        let bad = |name: &str, text: &str, part: &str| {
            let p = puzzle(&[TASK, SHAPE, FIX, (name, text)]);
            assert!(p.problems.iter().any(|(n, t)| n == name && t.contains(part)), "{:?}", p.problems);
        };
        bad("x", &FIX.1.replace("boom", "bang"), "does not contain");
        bad("x", &FIX.1.replace("source log", "source ../log"), "cannot read");
        bad("x", &FIX.1.replace("\n3\n", "\nthree\n"), "must be integer");
        bad("x", &FIX.1.replace("shape: Fix\n", ""), "does not fit goal.fix");
        bad("x", &FIX.1.replace("answers: goal", "answers: goal.nope"), "it answers: goal.fix");
        bad("x", &FIX.1.replace("shape: Fix", "shape: goal"), "no shape named");
        bad("x", &piece("by: a\nintent: finding\nconfidence: low\nbased_on: ghost"), "does not exist");
        bad(
            "x",
            &piece("by: a\nintent: finding\nconfidence: low\nreplaces: fix-1"),
            "only coder can replace",
        );
        bad("x", "---\nby: coder\nintent: review\nagrees: fix-1\n---\n", "your own piece");
        let loops = |to| piece(&format!("by: a\nintent: finding\nconfidence: low\nreplaces: {to}"));
        let p = puzzle(&[("a", &loops("b")), ("b", &loops("a"))]);
        assert!(p.problems.iter().any(|(_, t)| t.contains("back to itself")));
    }

    #[test]
    fn a_replaced_shape_applies_to_old_names() {
        let shape = "---\nby: coder\nintent: shape\nreplaces: Fix\n---\n## Fields\n- line (integer): n\n- why (text): w\n";
        let p = puzzle(&[TASK, SHAPE, FIX, ("Fix-2", shape)]);
        assert!(p.problems[0].1.contains("'## why' is missing"));
        let new = format!("{}\n## why\nx\n", FIX.1.replace("shape: Fix", "shape: Fix-2"));
        assert_eq!(puzzle(&[TASK, SHAPE, ("fix-1", &new), ("Fix-2", shape)]).problems, []);
    }

    #[test]
    fn the_export_is_typed() {
        let json = puzzle(&[TASK, SHAPE, FIX]).export().unwrap();
        let fix = json["pieces"].as_array().unwrap().iter().find(|p| p["name"] == "fix-1").unwrap();
        assert_eq!(fix["body"]["line"], 3);
        assert_eq!(fix["shape"], "Fix");
        assert_eq!(fix["links"], json!([{"rel": "answers", "to": "goal", "need": "fix"}]));
    }
}
