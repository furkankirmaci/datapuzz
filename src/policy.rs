//! The rules of a project, in `datapuzz.json` in its top folder. People write them, agents keep them.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;
use std::process::{Child, Command, ExitStatus};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde::Deserialize;

pub const FILE: &str = "datapuzz.json";

/// What `datapuzz run` protects unless `protect` says otherwise: the files that control agents and checks.
const CONTROL: [&str; 5] = ["**/.claude/**", ".github/**", ".githooks/**", "**/AGENTS.md", "**/CLAUDE.md"];

/// Variables that programs need to start. They carry no secrets.
const BASIC_ENV: [&str; 31] = [
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "SHELL",
    "TERM",
    "LANG",
    "LC_ALL",
    "TZ",
    "TMPDIR",
    "TEMP",
    "TMP",
    "SYSTEMROOT",
    "SYSTEMDRIVE",
    "WINDIR",
    "COMSPEC",
    "PATHEXT",
    "OS",
    "USERNAME",
    "USERPROFILE",
    "HOMEDRIVE",
    "HOMEPATH",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMDATA",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "PROGRAMW6432",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
    "XDG_RUNTIME_DIR",
];

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Policy {
    /// Tests that `--tests` runs.
    pub tests: Vec<String>,
    /// Changed files that no piece has to name.
    pub ignore: Vec<String>,
    /// Files that no agent may change through `datapuzz run`. Takes the place of the standard list.
    pub protect: Option<Vec<String>>,
    /// Author -> the files that it may change through `datapuzz run`. `*` stands for all other authors.
    pub agents: Option<BTreeMap<String, Vec<String>>>,
    /// The only environment variables that agents and tests get, besides basic ones such as PATH.
    pub env: Option<Vec<String>>,
    /// Seconds after which an agent or a test is stopped.
    pub timeout: Option<u64>,
    /// The file with the public keys.
    pub signers: Option<String>,
    /// Commands such as `ruff check`, which `--prove` runs. What they say about a changed line is a mistake.
    pub scan: Vec<String>,
    /// Files that need proofs by two authors.
    pub independent: Vec<String>,
    /// Whether `--prove` asks for inputs that often show a mistake.
    pub questions: bool,
    /// Whether every line under `Must` needs an example.
    pub examples: bool,
    /// The image of a container in which `--prove` runs the proofs: without network, and without a way to change a file.
    pub container: Option<String>,
    /// Whether a command gets no variables that look like secrets. For commands that nobody read.
    #[serde(skip)]
    pub unread: bool,
    /// Folders that a container shows in a copy of the project, as (folder, place in the copy).
    #[serde(skip)]
    pub lent: Vec<(std::path::PathBuf, String)>,
}

fn is_secret(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    let words =
        ["TOKEN", "SECRET", "PASSWORD", "PASSWD", "CREDENTIAL", "_KEY", "APIKEY", "_PAT", "DATABASE_URL"];
    words.iter().any(|w| name.contains(w) && !name.contains("_PATH")) || name == "SSH_AUTH_SOCK"
}

fn glob(pattern: &[char], path: &[char]) -> bool {
    match pattern {
        [] => path.is_empty(),
        ['*', '*', '/', rest @ ..] => {
            glob(rest, path) || (0..path.len()).any(|i| path[i] == '/' && glob(rest, &path[i + 1..]))
        }
        ['*', '*', rest @ ..] => (0..=path.len()).any(|i| glob(rest, &path[i..])),
        ['*', rest @ ..] => {
            let end = path.iter().position(|c| *c == '/').unwrap_or(path.len());
            (0..=end).any(|i| glob(rest, &path[i..]))
        }
        ['?', rest @ ..] => path.first().is_some_and(|c| *c != '/') && glob(rest, &path[1..]),
        [c, rest @ ..] => path.first() == Some(c) && glob(rest, &path[1..]),
    }
}

/// Whether a path fits a pattern: `*` is anything but `/`, `**` anything, and `dir/` all in a folder.
pub fn matches(pattern: &str, path: &str) -> bool {
    let mut pattern: Vec<char> = pattern.trim_start_matches("./").chars().collect();
    if pattern.last() == Some(&'/') {
        pattern.extend(['*', '*']);
    }
    glob(&pattern, &path.chars().collect::<Vec<_>>())
}

/// Seconds after which a proof is stopped if the rules say nothing. Nobody read it, so it may never end.
const PROOF_TIMEOUT: u64 = 300;

impl Policy {
    /// The rules for commands that nobody read: no secrets, maybe a container, and always a time limit.
    pub(crate) fn for_proofs(&self, container: Option<String>) -> Policy {
        let timeout = self.timeout.or(Some(PROOF_TIMEOUT));
        Policy { unread: true, container, timeout, ..self.clone() }
    }

    /// Whether commands run in a container. Those that a person allowed do not.
    pub(crate) fn contains(&self) -> bool {
        self.unread && self.container.is_some()
    }

    /// The same for a copy of the project that lacks these folders.
    pub(crate) fn in_copy(&self, root: &std::path::Path, folders: &[String]) -> Policy {
        let lent = folders.iter().filter(|_| self.contains()).map(|f| (root.join(f), f.clone())).collect();
        Policy { lent, ..self.clone() }
    }

    pub fn parse(text: &str) -> Result<Self> {
        serde_json::from_str(text.trim_start_matches('\u{feff}'))
            .with_context(|| format!("mistake in {FILE}"))
    }

    /// Reads the rules in the folder `root`. Without the file there are none.
    pub fn load(root: &Path) -> Result<Self> {
        match fs::read_to_string(root.join(FILE)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            text => Self::parse(&text.with_context(|| format!("cannot read {FILE}"))?),
        }
    }

    pub fn ignores(&self, path: &str) -> bool {
        !self.protects(path) && self.ignore.iter().any(|p| matches(p, path))
    }

    /// Upper and lower case count as the same, because they are on many computers.
    pub fn protects(&self, path: &str) -> bool {
        let path = path.to_lowercase();
        let own = [Some(FILE), self.signers.as_deref()].into_iter().flatten();
        let more: Vec<&str> = match &self.protect {
            Some(list) => list.iter().map(String::as_str).collect(),
            None => CONTROL.to_vec(),
        };
        own.chain(more).any(|p| matches(&p.to_lowercase(), &path))
    }

    /// Whether `author` may change this file. Without a list of agents everybody may.
    pub fn allows(&self, author: &str, path: &str) -> bool {
        let Some(agents) = &self.agents else {
            return true;
        };
        let list = agents.get(author).or_else(|| agents.get("*"));
        list.is_some_and(|l| l.iter().any(|p| matches(p, path)))
    }

    /// Prepares a command: only the allowed environment and, with a time limit, a group that can be stopped.
    pub(crate) fn limit(&self, command: &mut Command) {
        if let Some(env) = &self.env {
            command.env_clear();
            for (name, value) in std::env::vars_os() {
                let known = |n: &str| name.to_str().is_some_and(|name| name.eq_ignore_ascii_case(n));
                if BASIC_ENV.iter().any(|n| known(n)) || env.iter().any(|n| known(n)) {
                    command.env(&name, value);
                }
            }
        }
        if self.env.is_none() && self.unread {
            for (name, _) in std::env::vars_os() {
                if is_secret(&name.to_string_lossy()) {
                    command.env_remove(&name);
                }
            }
        }
        #[cfg(unix)]
        if self.timeout.is_some() {
            std::os::unix::process::CommandExt::process_group(command, 0);
        }
    }

    /// Waits for a command from `limit`. `None` means that it took too long and was stopped.
    pub(crate) fn wait(&self, child: &mut Child) -> io::Result<Option<ExitStatus>> {
        let Some(seconds) = self.timeout else {
            return child.wait().map(Some);
        };
        let (start, mut pause) = (Instant::now(), 2);
        while start.elapsed() < Duration::from_secs(seconds) {
            if let Some(status) = child.try_wait()? {
                return Ok(Some(status));
            }
            std::thread::sleep(Duration::from_millis(pause));
            pause = (pause * 2).min(50);
        }
        // With everything that it started.
        let id = child.id().to_string();
        let mut stop = if cfg!(windows) { Command::new("taskkill") } else { Command::new("kill") };
        if cfg!(windows) {
            stop.args(["/T", "/F", "/PID", &id]);
        } else {
            stop.args(["-KILL", "--", &format!("-{id}")]);
        }
        let _ = stop.output();
        let _ = child.kill();
        child.wait()?;
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn secrets_are_known_by_their_names() {
        for name in ["GITHUB_TOKEN", "AWS_SECRET_ACCESS_KEY", "OPENAI_API_KEY", "db_password", "GH_PAT"] {
            assert!(is_secret(name), "{name}");
        }
        for name in ["PATH", "PYTHONPATH", "JAVA_HOME", "CARGO_HOME", "MY_PATH", "KEYBOARD"] {
            assert!(!is_secret(name), "{name}");
        }
    }

    #[test]
    fn proofs_always_have_a_time_limit() {
        let limit = |text: &str| Policy::parse(text).unwrap().for_proofs(None).timeout;
        assert_eq!(limit("{}"), Some(PROOF_TIMEOUT));
        assert_eq!(limit(r#"{"timeout": 900}"#), Some(900));
        assert_eq!(limit(r#"{"timeout": 1}"#), Some(1));
    }

    #[test]
    fn patterns() {
        for (pattern, path) in [
            ("Cargo.lock", "Cargo.lock"),
            ("src/*.rs", "src/a.rs"),
            ("src/**", "src/a/b.rs"),
            ("src/", "src/a/b.rs"),
            ("**/a.lock", "a.lock"),
            ("**/a.lock", "x/y/a.lock"),
            ("./a?c", "abc"),
        ] {
            assert!(matches(pattern, path), "{pattern} {path}");
        }
        for (pattern, path) in [
            ("*.rs", "src/a.rs"),
            ("src/*", "src/a/b"),
            ("**/a.lock", "xa.lock"),
            ("a?c", "a/c"),
            ("src", "src/a"),
        ] {
            assert!(!matches(pattern, path), "{pattern} {path}");
        }
    }

    #[test]
    fn rules_are_read_and_mistakes_reported() {
        let p = Policy::parse(r#"{"ignore": ["*"], "signers": "keys.txt", "agents": {"ann": ["src/"]}}"#)
            .unwrap();
        assert!(p.ignores("Cargo.lock") && !p.ignores("datapuzz.json") && !p.ignores("keys.txt"));
        assert!(
            p.protects("Sub/.Claude/settings.json") && p.protects("DATAPUZZ.json") && !p.protects("src/a")
        );
        assert!(p.allows("ann", "src/a") && !p.allows("ann", "a") && !p.allows("bob", "src/a"));
        let p = Policy::parse(r#"{"protect": [], "agents": {"*": ["**"]}}"#).unwrap();
        assert!(!p.protects("AGENTS.md") && p.protects(FILE) && p.allows("bob", "x/y"));
        assert!(Policy::parse(r#"{"ignored": []}"#).is_err(), "a typing mistake must not pass");
    }
}
