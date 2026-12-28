//! Runs an agent in a private copy of the project. Only what it says in pieces comes back.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

use crate::audit::{Said, git, is_private_key, private_dir, shell};
use crate::hidden::hidden_text;
use crate::piece::EXTENSION;
use crate::policy::Policy;
use crate::puzzle::Puzzle;
use crate::record;
use crate::sign;

/// Path from the project folder with `/` -> file. An empty folder ends in `/`.
type Files = BTreeMap<String, File>;

/// What git keeps of a file.
#[derive(Debug, Default, PartialEq)]
struct File {
    content: Vec<u8>,
    executable: bool,
}

impl File {
    /// Without `modes`, no file counts as executable.
    fn read(path: &Path, modes: bool) -> Result<Self> {
        let read = || Ok::<_, std::io::Error>((fs::read(path)?, modes && is_executable(path)?));
        let (content, executable) = read().with_context(|| format!("cannot read {}", path.display()))?;
        Ok(Self { content, executable })
    }

    fn text(&self) -> String {
        String::from_utf8_lossy(&self.content).into_owned()
    }

    fn write(&self, path: &Path, modes: bool) -> Result<()> {
        let write = || {
            fs::write(path, &self.content)?;
            if modes && is_executable(path)? != self.executable {
                set_executable(path, self.executable)?;
            }
            Ok::<_, std::io::Error>(())
        };
        write().with_context(|| format!("cannot write {}", path.display()))
    }
}

/// Whether the owner may run the file, which is what git looks at.
#[cfg(unix)]
fn is_executable(path: &Path) -> std::io::Result<bool> {
    use std::os::unix::fs::PermissionsExt;
    Ok(fs::metadata(path)?.permissions().mode() & 0o100 != 0)
}

#[cfg(not(unix))]
fn is_executable(_: &Path) -> std::io::Result<bool> {
    Ok(false)
}

/// Whoever may read the file may then also run it, or nobody may.
#[cfg(unix)]
fn set_executable(path: &Path, on: bool) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(path)?.permissions().mode();
    let mode = if on { mode | ((mode & 0o444) >> 2) } else { mode & !0o111 };
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_executable(_: &Path, _: bool) -> std::io::Result<()> {
    Ok(())
}

#[derive(Debug)]
pub enum Outcome {
    /// The files that came back.
    Accepted(Vec<String>),
    /// Nothing came back. The copy is kept in the folder.
    Rejected(Vec<String>, PathBuf),
}

/// What a run came to.
#[derive(Debug)]
pub struct Run {
    pub outcome: Outcome,
    /// What changed in the project itself while the agent ran, without the work that other runs took over.
    /// The agent went around its copy, or somebody else worked there: nobody can tell which.
    pub outside: Vec<String>,
}

/// Path -> hash. `None` if there is nothing to read.
type State = BTreeMap<String, Option<String>>;

/// The parts of git that start programs, or that say what git ignores.
fn git_files(root: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for name in ["config", "info/exclude", "hooks"] {
        let path = git(root, &["rev-parse", "--git-path", name])?.concat();
        out.push(PathBuf::from(path.trim_end_matches(['\n', '\r'])));
    }
    Ok(out)
}

/// The hash of a file, or of the place that a link names.
pub(crate) fn hash_of(path: &Path) -> Option<String> {
    let link = fs::read_link(path).map(|l| l.to_string_lossy().into_owned().into_bytes());
    link.or_else(|_| fs::read(path)).ok().map(|c| record::hash_bytes(&c))
}

/// What all runs took over into this project, in a file that git does not track. Its lock keeps a run from
/// copying the project while another one writes to it, and two runs from taking over the same file.
/// An agent that goes around its copy could write here too, so this is no protection against one that knows it.
struct Taken(fs::File);

impl Taken {
    fn open(root: &Path) -> Result<Self> {
        let path = git(root, &["rev-parse", "--git-path", "datapuzz-taken.log"])?.concat();
        let path = root.join(path.trim_end_matches(['\n', '\r']));
        let file = fs::OpenOptions::new().read(true).append(true).create(true).open(&path);
        Ok(Self(file.with_context(|| format!("cannot open {}", path.display()))?))
    }

    /// While others may read the project too, but not write to it.
    fn reading(root: &Path) -> Result<Self> {
        let out = Self::open(root)?;
        out.0.lock_shared()?;
        Ok(out)
    }

    fn writing(root: &Path) -> Result<Self> {
        let out = Self::open(root)?;
        out.0.lock()?;
        Ok(out)
    }

    fn len(&self) -> Result<u64> {
        Ok(self.0.metadata()?.len())
    }

    /// The last state of each file that was taken over since the list had this length.
    fn since(&mut self, start: u64) -> Result<State> {
        let mut text = String::new();
        self.0.seek(SeekFrom::Start(start))?;
        self.0.read_to_string(&mut text)?;
        Ok(text.lines().filter_map(|l| serde_json::from_str::<(String, Option<String>)>(l).ok()).collect())
    }

    fn add(&mut self, root: &Path, paths: impl Iterator<Item = String>) -> Result<()> {
        let mut lines = String::new();
        for path in paths {
            let hash = hash_of(&root.join(&path));
            lines += &serde_json::to_string(&(path, hash))?;
            lines.push('\n');
        }
        Ok(self.0.write_all(lines.as_bytes())?)
    }
}

/// The project as it is now: all files that git does not ignore, those in `more`, the last commit and `git_files`.
fn state(root: &Path, git_files: &[PathBuf], more: &State) -> Result<State> {
    let mut paths = git(root, &["ls-files", "-z", "--cached", "--others", "--exclude-standard"])?;
    paths.extend(more.keys().filter(|p| *p != HEAD).cloned());
    for path in git_files {
        paths.push(path.to_string_lossy().replace('\\', "/"));
        for entry in fs::read_dir(root.join(path)).into_iter().flatten() {
            paths.push(path.join(entry?.file_name()).to_string_lossy().replace('\\', "/"));
        }
    }
    let mut out: State = paths.into_iter().map(|p| (p.clone(), hash_of(&root.join(&p)))).collect();
    // Fails before the first commit.
    let head = git(root, &["rev-parse", "--verify", "-q", "HEAD"]).ok().map(|h| h.concat());
    out.insert(HEAD.into(), head);
    Ok(out)
}

const HEAD: &str = "the last commit";

fn read_all(dir: &Path, path: &str, modes: bool, out: &mut Files, links: &mut Vec<String>) -> Result<()> {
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
            read_all(&entry.path(), &format!("{below}/"), modes, out, links)?;
        } else {
            out.insert(below, File::read(&entry.path(), modes)?);
        }
    }
    if empty && !path.is_empty() {
        out.insert(path.into(), File::default());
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

/// A folder that is removed again, whatever happens.
struct Temporary(PathBuf);

impl Drop for Temporary {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Whether a path could reach the repository of git itself, or another file than it seems to.
fn is_trick(path: &str) -> bool {
    path.trim_end_matches('/').split('/').any(|part| {
        // Windows ignores dots and spaces at the end, `:` names a stream, and `~1` is a short name.
        let short = || part.split('~').skip(1).any(|p| p.starts_with(|c: char| c.is_ascii_digit()));
        let odd = cfg!(windows) && (part.ends_with(['.', ' ']) || part.contains([':', '\\']) || short());
        part.eq_ignore_ascii_case(".git") || odd
    })
}

/// Whether the path, or a folder on the way to it, is a link.
fn has_link(root: &Path, path: &str) -> bool {
    let mut full = root.to_path_buf();
    path.trim_end_matches('/').split('/').any(|part| {
        full.push(part);
        fs::symlink_metadata(&full).is_ok_and(|m| m.file_type().is_symlink())
    })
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
pub fn run(root: &Path, dir: &str, author: &str, key: Option<&Path>, command: &str) -> Result<Run> {
    let mut outside = Vec::new();
    let outcome = run_in_copy(root, dir, author, key, command, &mut outside)?;
    Ok(Run { outcome, outside })
}

fn run_in_copy(
    root: &Path,
    dir: &str,
    author: &str,
    key: Option<&Path>,
    command: &str,
    outside: &mut Vec<String>,
) -> Result<Outcome> {
    if git(root, &["rev-parse", "--show-prefix"])?.iter().any(|p| !p.trim().is_empty()) {
        bail!("start in the top folder of the git repository");
    }
    let dir = dir.replace('\\', "/");
    let dir = format!("{}/", dir.trim_start_matches("./").trim_end_matches('/'));
    if !root.join(&dir).is_dir() {
        bail!("there is no folder {dir}");
    }

    // Read first, so that a wrong key does not turn up when the work is already taken over.
    let key = key.map(sign::read_key).transpose()?;
    // From the real project, before the agent starts.
    let policy = Policy::load(root)?;
    let taken = Taken::reading(root)?;
    let paths = git(root, &["ls-files", "-z", "--cached", "--others", "--exclude-standard"])?;
    if let Some(path) = paths.iter().find(|p| is_private_key(&root.join(p))) {
        bail!("{path} is a private key, and the agent would get it. Move it out of the project");
    }
    // Where git does not trust the file system with this, as on a Windows drive, neither do we.
    let modes = git(root, &["config", "--type=bool", "core.fileMode"]).ok();
    let modes = cfg!(unix) && modes.is_none_or(|m| m.concat().trim() != "false");
    let real = fs::canonicalize(root)?;
    let copy = long(&private_dir("run")?);
    let mut before = Files::new();
    for path in paths {
        let from = root.join(&path);
        // A link to a place outside would show the agent more than the project.
        if from.is_file() && fs::canonicalize(&from)?.starts_with(&real) {
            let to = copy.join(&path);
            fs::create_dir_all(to.parent().unwrap_or(&copy))?;
            fs::copy(&from, &to)?;
            before.insert(path, File::read(&to, modes)?);
        }
    }
    let watched = git_files(root)?;
    let start = state(root, &watched, &State::new())?;
    let known = taken.len()?;
    drop(taken);
    // Agents expect a repository. It has no history, which could carry messages too.
    git(&copy, &["init", "-q"])?;
    git(&copy, &["-c", "core.safecrlf=false", "add", "-A"])?;
    let who =
        ["-c", "user.name=datapuzz", "-c", "user.email=datapuzz@localhost", "-c", "commit.gpgsign=false"];
    git(&copy, &[&who[..], &["commit", "-q", "--allow-empty", "--no-verify", "-m", "start"]].concat())?;

    let mut agent = shell(command);
    policy.limit(&mut agent);
    agent.current_dir(&copy).env("DATAPUZZ_COPY", &copy).env("DATAPUZZ_AUTHOR", author);
    if policy.timeout.is_some() {
        agent.stdin(Stdio::null());
    }
    let mut problems = Vec::new();
    match policy.wait(&mut agent.spawn().context("cannot start the agent")?)? {
        None => problems
            .push(format!("the agent was stopped after {} seconds", policy.timeout.unwrap_or_default())),
        Some(status) if !status.success() => problems.push(format!("the agent failed ({status})")),
        Some(_) => {}
    }
    // Before anything is taken over.
    let mut taken = Taken::reading(root)?;
    let (end, others) = (state(root, &watched, &start)?, taken.since(known)?);
    drop(taken);
    let changed = end.into_iter().filter(|(p, h)| start.get(p).unwrap_or(&None) != h);
    outside.extend(changed.filter(|(p, h)| others.get(p) != Some(h)).map(|(p, _)| p));

    let (mut after, mut links) = (Files::new(), Vec::new());
    read_all(&copy, "", modes, &mut after, &mut links)?;
    problems.extend(links.into_iter().map(|l| format!("{l}: links to other places are not allowed")));
    let gone = before.keys().filter(|p| !after.contains_key(*p));
    let changed: Vec<&String> =
        after.iter().filter(|(p, c)| before.get(*p) != Some(*c)).map(|(p, _)| p).chain(gone).collect();
    let dropped = ignored(root, &changed)?;
    let is_new = |p: &&&String| before.contains_key(**p) || !dropped.contains(**p);
    let changed: Vec<&String> = changed.iter().filter(is_new).copied().collect();

    for path in &changed {
        if is_trick(path) && !before.contains_key(*path) {
            problems.push(format!("{path}: this name is not allowed"));
        } else if !path.starts_with(&dir)
            && path.get(..dir.len()).is_some_and(|p| p.eq_ignore_ascii_case(&dir))
        {
            // On many computers that is the same folder.
            problems.push(format!("{path}: differs from {dir} only in upper and lower case"));
        } else if has_link(root, path) {
            problems.push(format!("{path}: is behind a link in the project"));
        }
    }
    if !problems.is_empty() {
        return Ok(Outcome::Rejected(problems, copy));
    }

    // A program that the agent left behind can still write to its copy, but not to this one.
    let checked = Temporary(private_dir("checked")?);
    for (path, file) in &after {
        let to = checked.0.join(path);
        if path.ends_with('/') {
            fs::create_dir_all(&to)?;
        } else {
            fs::create_dir_all(to.parent().unwrap_or(&checked.0))?;
            fs::write(&to, &file.content)?;
        }
    }
    fs::create_dir_all(checked.0.join(&dir))?;
    let old = |_: &Path, file: &str| before.get(file.trim_start_matches("./")).map(File::text);
    let folder = checked.0.join(&dir);
    let puzzle = Puzzle::load_with(&folder, Some(&checked.0), record::Record::load(&folder)?, &old)?;
    let (mut said, mut own) = (Said::default(), Vec::new());
    for path in &changed {
        let Some(file) = path.strip_prefix(&dir) else {
            continue;
        };
        let Some(name) = file.strip_suffix(EXTENSION) else {
            problems.push(format!("{path}: only pieces belong in the puzzle folder"));
            continue;
        };
        let old = before.get(*path).map(File::text);
        let old = old.map(|t| crate::piece::Piece::parse(name, &t));
        if old.is_some_and(|o| o.map_or(true, |o| o.by != author)) || !after.contains_key(*path) {
            problems.push(format!("{path}: is not a piece that {author} may change or delete"));
            continue;
        }
        let text = after[*path].text();
        problems.extend(hidden_text(&text).into_iter().map(|h| format!("{path}: {h}")));
        if puzzle.pieces.get(name).is_some_and(|p| p.by != author) {
            problems.push(format!("{path}: 'by' must be {author}"));
        }
        let wrong = puzzle.problems.iter().filter(|(n, _)| n == name);
        problems.extend(wrong.map(|(_, p)| format!("{path}: {p}")));
        said.add(&text);
        own.push((*path).clone());
    }
    if own.is_empty() {
        problems.push(format!("{author} wrote no piece"));
    }
    for path in changed.iter().filter(|p| !p.starts_with(&dir)) {
        if policy.protects(path) {
            problems.push(format!("{path}: is protected. Only a person may change it"));
        } else if !policy.allows(author, path) {
            problems.push(format!("{path}: {author} may not change this, by the rules in datapuzz.json"));
        }
        if !policy.ignores(path) && !said.names(path, !before.contains_key(*path)) {
            let only =
                if said.names(path, true) { ". To quote it is not enough: say what changed" } else { "" };
            problems.push(format!("{path}: no new piece names this change{only}"));
        }
    }
    // Until the end, so that no other run comes between this look and the writing.
    let mut taken = Taken::writing(root)?;
    for path in &changed {
        if File::read(&root.join(path), modes).ok().as_ref() != before.get(*path) && !path.ends_with('/') {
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
            after[*path].write(&to, modes)?;
        } else {
            fs::remove_file(&to)?;
        }
    }
    if let Some(key) = &key {
        for path in &own {
            sign::sign(key, &root.join(path))?;
        }
    }
    record::seal_with(&root.join(&dir), Some(root), &old)?;
    let signatures = own.iter().filter(|_| key.is_some()).map(|p| format!("{p}.sig"));
    let files = changed.iter().map(|p| (*p).clone()).chain(signatures);
    taken.add(root, files.chain([format!("{dir}{}", record::FILE)]))?;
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
        let out = run(root, "puzzle", "ann", None, &copy).unwrap().outcome;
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
        // One agent finds a bug and fixes it. The file was never committed.
        let found =
            "---\nby: ann\nintent: finding\nconfidence: low\n---\na.txt\n## Basis\n- source a.txt: \"2\"\n";
        assert!(matches!(
            agent(&root, &[("puzzle/f.puzz.md", found), ("a.txt", "3")], ""),
            Outcome::Accepted(_)
        ));
        assert!(record::Record::load(&root.join("puzzle")).unwrap().of("f").is_some());
        bad(&[(q, &piece("ann", "changed later"))], "", "was changed after it was recorded");
        assert!(root.join(q).exists() && !root.join("x.tmp").exists());
        fs::remove_dir_all(&root).unwrap();
    }

    fn rejected(root: &Path, files: &[(&str, &str)], extra: &str, part: &str) {
        match agent(root, files, extra) {
            Outcome::Rejected(p, _) => assert!(p.iter().any(|p| p.contains(part)), "{part}: {p:?}"),
            Outcome::Accepted(files) => panic!("{part}: accepted {files:?}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn files_stay_executable() {
        let root = project("modes");
        let runs = |file: &str| is_executable(&root.join(file)).unwrap();
        fs::write(root.join("tool.sh"), "x").unwrap();
        set_executable(&root.join("tool.sh"), true).unwrap();
        let mine = piece("ann", "I made a.txt and new.sh executable, and changed tool.sh");
        let files = [("puzzle/q.puzz.md", mine.as_str()), ("new.sh", "x")];
        let modes = " && chmod +x new.sh a.txt && echo 2 > tool.sh";
        match agent(&root, &files, modes) {
            Outcome::Accepted(files) => assert_eq!(files, ["a.txt", "new.sh", "puzzle/q.puzz.md", "tool.sh"]),
            Outcome::Rejected(p, _) => panic!("{p:?}"),
        }
        assert!(runs("a.txt") && runs("new.sh") && runs("tool.sh") && !runs("puzzle/q.puzz.md"));
        // Nobody would hear of it otherwise.
        let other = [("puzzle/r.puzz.md", &*piece("ann", "x"))];
        rejected(&root, &other, " && chmod -x tool.sh", "tool.sh: no new piece names this change");
        // Git can be told not to look at it.
        git(&root, &["config", "core.fileMode", "false"]).unwrap();
        assert!(matches!(agent(&root, &other, " && chmod -x tool.sh"), Outcome::Accepted(_)));
        assert!(runs("tool.sh"));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn to_quote_a_file_is_not_to_say_that_it_changed() {
        let root = project("quote");
        let quoting = |text: &str| piece("ann", text) + "## Basis\n- source a.txt: \"2\"\n";
        for text in ["Nothing new.", "See old.a.txt."] {
            let files = [("a.txt", "2"), ("puzzle/q.puzz.md", &*quoting(text))];
            rejected(&root, &files, "", "To quote it is not enough");
        }
        let files = [("a.txt", "2"), ("puzzle/q.puzz.md", &*quoting("I set `a.txt` to 2."))];
        assert!(matches!(agent(&root, &files, ""), Outcome::Accepted(_)));
        #[cfg(target_os = "linux")]
        rejected(&root, &[("PUZZLE/bob.puzz.md", &piece("bob", "x"))], "", "only in upper and lower case");
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_policy_limits_agents() {
        let root = project("policy");
        let policy =
            r#"{"agents": {"ann": ["src/", "*.lock"]}, "ignore": ["*.lock"], "timeout": 20, "env": []}"#;
        fs::write(root.join("datapuzz.json"), policy).unwrap();
        let q = "puzzle/q.puzz.md";
        let mine = piece("ann", "I changed a.txt, src/a, datapuzz.json, .claude/settings.json and AGENTS.md");
        rejected(&root, &[(q, &mine), ("a.txt", "2")], "", "a.txt: ann may not");
        for path in ["datapuzz.json", ".claude/settings.json", "AGENTS.md"] {
            rejected(&root, &[(q, &mine), (path, "{}")], "", "is protected");
        }
        // CARGO is set while tests run.
        let has = if cfg!(windows) { " && if defined CARGO exit 7" } else { " && test -z \"$CARGO\"" };
        match agent(&root, &[(q, &mine), ("src/a", "2"), ("x.lock", "2")], has) {
            Outcome::Accepted(files) => assert_eq!(files, [q, "src/a", "x.lock"]),
            Outcome::Rejected(p, _) => panic!("{p:?}"),
        }
        fs::write(root.join("datapuzz.json"), r#"{"timeout": 1}"#).unwrap();
        let slow = if cfg!(windows) { " && ping -n 30 127.0.0.1 >nul" } else { " && sleep 30" };
        let start = std::time::Instant::now();
        rejected(&root, &[("puzzle/r.puzz.md", &piece("ann", "x"))], slow, "stopped after 1 seconds");
        assert!(start.elapsed().as_secs() < 20);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn keys_and_git_itself_are_out_of_reach() {
        let root = project("reach");
        let mine = piece("ann", "I made sub/.GIT/config");
        rejected(&root, &[("puzzle/q.puzz.md", &mine), ("sub/.GIT/config", "x")], "", "name is not allowed");
        for path in [".GIT/hooks/x", "a/.git", "a/.Git/"] {
            assert!(is_trick(path), "{path}");
        }
        for path in [".gitignore", ".github/x", "a.git/x"] {
            assert!(!is_trick(path), "{path}");
        }
        assert_eq!(is_trick("GIT~1/hooks/x") && is_trick(".git./x") && is_trick("a:b"), cfg!(windows));
        #[cfg(unix)]
        {
            let outside = root.with_extension("outside");
            fs::write(&outside, "secret").unwrap();
            std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
            let mine = piece("ann", "I changed link");
            let files = [("puzzle/q.puzz.md", mine.as_str())];
            rejected(&root, &files, " && test -e link", "the agent failed");
            rejected(&root, &[files[0], ("link", "2")], "", "behind a link");
            assert_eq!(fs::read_to_string(&outside).unwrap(), "secret");
            fs::remove_file(&outside).unwrap();
            fs::remove_file(root.join("link")).unwrap();
        }
        sign::new_key("ann", &root.join("ann.key")).unwrap();
        let error = run(&root, "puzzle", "ann", None, "exit 0").unwrap_err();
        assert!(error.to_string().contains("private key"), "{error}");
        fs::remove_file(root.join("ann.key")).unwrap();

        // The agent does not even start with a key that cannot be read.
        for (file, text) in [("missing.key", None), ("wrong.key", Some("x"))] {
            let key = root.with_extension(file);
            if let Some(text) = text {
                fs::write(&key, text).unwrap();
            }
            let started = root.with_extension("started");
            let command = format!("echo x > \"{}\"", started.display());
            assert!(run(&root, "puzzle", "ann", Some(&key), &command).is_err());
            assert!(!started.exists(), "{file}");
            let _ = fs::remove_file(&key);
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn changes_in_the_project_itself_are_told() {
        let root = project("outside");
        let outside = |command: &str| {
            let run = run(&root, "puzzle", "ann", None, command).unwrap();
            if let Outcome::Rejected(_, copy) = run.outcome {
                fs::remove_dir_all(copy).unwrap();
            }
            run.outside
        };
        assert_eq!(outside("exit 0"), [""; 0]);
        // What the agent does in its copy does not count.
        assert_eq!(outside("echo 2 > a.txt"), [""; 0]);
        let quoted = |path: &str| {
            let path = root.join(path).display().to_string();
            format!("\"{}\"", if cfg!(windows) { path.replace('/', "\\") } else { path })
        };
        let write = |path: &str| format!("echo 9 > {}", quoted(path));
        assert_eq!(outside(&write("a.txt")), ["a.txt"]);
        // Also if the agent fails, and if the file is new or gone.
        assert_eq!(outside(&format!("{} && exit 3", write("new.txt"))), ["new.txt"]);
        let delete = if cfg!(windows) { "del" } else { "rm" };
        assert_eq!(outside(&format!("{delete} {}", quoted("new.txt"))), ["new.txt"]);
        // A hook would run with the next commit.
        fs::create_dir_all(root.join(".git/hooks")).unwrap();
        assert_eq!(outside(&write(".git/hooks/pre-commit")), [".git/hooks/pre-commit"]);
        // To ignore a file does not hide it if it was there before.
        let hide = format!("echo 8 > {} && echo a.txt > {}", quoted("a.txt"), quoted(".git/info/exclude"));
        assert_eq!(outside(&hide), [".git/info/exclude", "a.txt"]);
        let commit = format!(
            "git -C \"{}\" -c user.name=t -c user.email=t@t.invalid -c commit.gpgsign=false commit -q --no-verify --allow-empty -m x",
            root.display()
        );
        assert_eq!(outside(&commit), [HEAD]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn the_work_of_other_runs_is_not_outside() {
        let root = project("parallel");
        fs::write(root.join("b.txt"), "1").unwrap();
        let quoted = |path: &Path| {
            let path = path.display().to_string();
            format!("\"{}\"", if cfg!(windows) { path.replace('/', "\\") } else { path })
        };
        let (started, go) = (root.with_extension("started"), root.with_extension("go"));
        // Ann waits until the work of bob is taken over. Then she changes something, or nothing.
        let ann = |then: &str| {
            for file in [&started, &go] {
                let _ = fs::remove_file(file);
            }
            let wait = if cfg!(windows) {
                format!("(for /L %i in (1,1,60) do @if not exist {} ping -n 2 127.0.0.1 >nul)", quoted(&go))
            } else {
                format!("while ! test -e {}; do sleep 0.1; done", quoted(&go))
            };
            let command = format!("echo x > {} && {wait} && {then}", quoted(&started));
            std::thread::scope(|s| {
                let ann = s.spawn(|| run(&root, "puzzle", "ann", None, &command).unwrap());
                while !started.exists() {
                    assert!(!ann.is_finished(), "{:?}", ann.join());
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
                let name = format!("puzzle/{}.puzz.md", then.len());
                let text = piece("bob", "I changed a.txt");
                let write = format!("echo {} > a.txt && echo {} > c.txt", then.len(), then.len());
                let source = root.with_extension("piece");
                fs::write(&source, text.replace("a.txt", "a.txt and c.txt")).unwrap();
                let copy = if cfg!(windows) { "copy /Y" } else { "cp" };
                let command = format!("{write} && {copy} {} {}", quoted(&source), quoted(Path::new(&name)));
                let key = root.with_extension("key");
                let _ = fs::remove_file(&key);
                sign::new_key("bob", &key).unwrap();
                let bob = run(&root, "puzzle", "bob", Some(&key), &command).unwrap();
                assert!(matches!(bob.outcome, Outcome::Accepted(_)), "{bob:?}");
                fs::write(&go, "").unwrap();
                let run = ann.join().unwrap();
                if let Outcome::Rejected(_, copy) = run.outcome {
                    fs::remove_dir_all(copy).unwrap();
                }
                fs::remove_file(source).unwrap();
                fs::remove_file(key).unwrap();
                run.outside
            })
        };
        assert_eq!(ann("exit 0"), [""; 0]);
        // Real changes are still told, also in a file that bob changed before.
        assert_eq!(ann(&format!("echo 99 > {}", quoted(&root.join("b.txt")))), ["b.txt"]);
        assert_eq!(ann(&format!("echo 999 > {}", quoted(&root.join("a.txt")))), ["a.txt"]);
        for file in [&started, &go] {
            fs::remove_file(file).unwrap();
        }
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
