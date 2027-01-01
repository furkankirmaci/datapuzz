//! Answers the hooks of Claude Code. When a turn starts, it notes what is unexplained already. When the turn ends, only
//! what came after that keeps the agent from finishing, so it need not explain the work of others.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::audit::Audit;
use crate::files::git;
use crate::gate::hash_of;
use crate::piece::EXTENSION;
use crate::record;

/// What Claude Code writes to the standard input of a hook, as far as it matters here.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Input {
    hook_event_name: String,
    session_id: String,
    /// Only in sub-agents.
    agent_id: String,
    /// Whether a hook has kept this agent from finishing already.
    stop_hook_active: bool,
}

/// How often in a row an agent is sent back for the same. More would only cost turns: Claude Code itself ends the turn
/// after some more, and the person would not hear why.
const TRIES: usize = 3;

/// What the hook answers.
#[derive(Debug, PartialEq)]
pub enum Answer {
    Fine,
    /// A session has just begun, so the agent must hear what to do. Whoever hears it only at the end works twice.
    Begin,
    /// What keeps the agent from finishing.
    Back(Vec<String>),
    /// What the agent leaves unexplained, although it was sent back for it. The person must hear of it.
    GaveUp(Vec<String>),
}

/// What an agent does not answer for.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Start {
    /// Whether the start of a turn was seen. Not if the hooks were set up in the middle of one.
    seen: bool,
    /// What was found -> hash of the file that it is about.
    before: BTreeMap<String, Option<String>>,
    /// Whether the agent finished since, with nothing left to explain.
    done: bool,
    /// What the agent was sent back for the last time, and how often in a row.
    last: Vec<String>,
    tries: usize,
}

struct Finding {
    line: String,
    key: String,
    hash: Option<String>,
}

fn findings(audit: &Audit, dir: &Path, root: &Path) -> Vec<Finding> {
    let mistakes = audit.puzzle.problems.iter().map(|(name, problem)| {
        let line = format!("mistake  {name}: {problem}");
        let hash = hash_of(&dir.join(format!("{name}{EXTENSION}")));
        Finding { key: line.clone(), line, hash }
    });
    let unseen = audit.unseen.iter().map(|what| {
        // The file comes first. Its name can have a colon too.
        let file = what.rmatch_indices(": ").map(|(i, _)| &what[..i]).find_map(|name| {
            let places = [root.join(name), dir.join(name), dir.join(format!("{name}{EXTENSION}"))];
            places.into_iter().find(|p| fs::symlink_metadata(p).is_ok()).map(|p| (name, p))
        });
        // By the file and not by the words, which change when somebody quotes it.
        let (key, hash) = file.map_or((what.as_str(), None), |(name, path)| (name, hash_of(&path)));
        Finding { line: format!("unseen   {what}"), key: format!("unseen {key}"), hash }
    });
    mistakes.chain(unseen).collect()
}

/// The folder with one file for each session and sub-agent. Git does not track it. An agent that knows it could
/// write there, so the check before a commit and the one in CI do not look at it.
fn notes(root: &Path) -> Result<PathBuf> {
    let path = git(root, &["rev-parse", "--git-path", "datapuzz-hook"])?.concat();
    Ok(root.join(path.trim_end_matches(['\n', '\r'])))
}

/// Files of sessions that nobody has used for a month.
fn clean(dir: &Path) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let age = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
        if age.is_some_and(|a| a > Duration::from_secs(30 * 24 * 60 * 60)) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Whether the agent may finish. `input` is what Claude Code sent.
pub fn hook(input: &str, audit: &Audit, dir: &Path, root: &Path) -> Result<Answer> {
    // Without a session nothing is known from before, so everything counts.
    let input: Input = serde_json::from_str(input).unwrap_or_default();
    let found = findings(audit, dir, root);
    let starts = matches!(input.hook_event_name.as_str(), "UserPromptSubmit" | "SubagentStart");
    if input.session_id.is_empty() {
        let lines: Vec<_> = found.into_iter().map(|f| f.line).collect();
        return Ok(if starts || lines.is_empty() { Answer::Fine } else { Answer::Back(lines) });
    }
    let folder = notes(root)?;
    let id = record::hash(&format!("{}\n{}", input.session_id, input.agent_id));
    let file = folder.join(format!("{id}.json"));
    let old = fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str::<Start>(&t).ok());
    let new = old.is_none();
    let save = |start: &Start| -> Result<()> {
        fs::create_dir_all(&folder)?;
        fs::write(&file, serde_json::to_string(start)?)
            .with_context(|| format!("cannot write {}", file.display()))
    };
    if starts {
        // If the agent was interrupted, or still works, then what is unexplained can be its own.
        let before = match old {
            Some(old) if old.seen && !old.done => old.before,
            _ => found.into_iter().map(|f| (f.key, f.hash)).collect(),
        };
        clean(&folder);
        save(&Start { seen: true, before, ..Start::default() })?;
        let begins = new && input.hook_event_name == "UserPromptSubmit";
        return Ok(if begins { Answer::Begin } else { Answer::Fine });
    }
    // Once is enough for a sub-agent. It may be one that cannot write, and the main agent answers for it.
    if input.hook_event_name == "SubagentStop" && input.stop_hook_active {
        return Ok(Answer::Fine);
    }
    let mut start = old.unwrap_or_default();
    let own = found.into_iter().filter(|f| start.before.get(&f.key) != Some(&f.hash));
    let own: Vec<_> = own.map(|f| f.line).collect();
    // Whoever still gets on with it is not stuck.
    start.tries = if own == start.last { start.tries + 1 } else { 1 };
    start.done = own.is_empty();
    start.last = own.clone();
    save(&start)?;
    Ok(match own.is_empty() {
        true => Answer::Fine,
        false if start.tries > TRIES => Answer::GaveUp(own),
        false => Answer::Back(own),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audit::{Rules, audit};

    #[test]
    fn agents_answer_only_for_what_came_after_the_start() {
        let root = std::env::temp_dir().join(format!("datapuzz-hook-{}", std::process::id()));
        let dir = root.join("puzzle");
        fs::create_dir_all(&dir).unwrap();
        let write = |path: &str, text: &str| fs::write(root.join(path), text).unwrap();
        for file in ["a.txt", "b.txt", "gone.txt"] {
            write(file, "1");
        }
        write("puzzle/goal.puzz.md", "---\nby: lead\nintent: task\n---\nGo.\n");
        git(&root, &["init", "-q"]).unwrap();
        git(&root, &["add", "."]).unwrap();
        let who = ["-c", "user.name=t", "-c", "user.email=t@t.invalid", "-c", "commit.gpgsign=false"];
        git(&root, &[&who[..], &["commit", "-qm", "x"]].concat()).unwrap();
        let send = |event: &str, agent: &str, again: bool| {
            let input = serde_json::json!({
                "hook_event_name": event, "session_id": "s", "agent_id": agent, "stop_hook_active": again
            });
            let rules = Rules { since: Some("HEAD".into()), ..Rules::default() };
            let audit = audit(&dir, Some(&root), &rules).unwrap();
            hook(&input.to_string(), &audit, &dir, &root).unwrap()
        };
        let start = || assert_eq!(send("UserPromptSubmit", "", false), Answer::Fine);
        let stop = || send("Stop", "", false);
        let names = |answer: &Answer, parts: &[&str]| {
            let lines = match answer {
                Answer::Back(lines) => lines.as_slice(),
                Answer::Fine => &[],
                Answer::GaveUp(_) | Answer::Begin => panic!("{answer:?}"),
            };
            assert_eq!(lines.len(), parts.len(), "{lines:?}");
            assert!(lines.iter().zip(parts).all(|(l, p)| l.contains(p)), "{lines:?}");
        };

        // Without a start everything counts, as before.
        write("a.txt", "person");
        fs::remove_file(root.join("gone.txt")).unwrap();
        write("puzzle/bad.puzz.md", "psst");
        names(&stop(), &["bad", "a.txt", "gone.txt"]);
        // A person did all this, and the agent only answers.
        assert_eq!(send("UserPromptSubmit", "", false), Answer::Fine);
        names(&stop(), &[]);
        // Its own change counts, also in a file that the person had changed.
        start();
        write("b.txt", "agent");
        names(&stop(), &["b.txt"]);
        write("a.txt", "agent");
        names(&stop(), &["a.txt", "b.txt"]);
        // The next turn does not make that the work of somebody else.
        start();
        names(&stop(), &["a.txt", "b.txt"]);
        write(
            "puzzle/x.puzz.md",
            "---\nby: x\nintent: question\n---\nI changed a.txt and b.txt.\n## Needs\n- a: b\n",
        );
        names(&stop(), &[]);

        // A sub-agent does not answer for the main agent, but the main agent for the sub-agent.
        start();
        write("c.txt", "main");
        assert_eq!(send("SubagentStart", "1", false), Answer::Fine);
        names(&send("SubagentStop", "1", false), &[]);
        assert_eq!(send("SubagentStart", "2", false), Answer::Fine);
        write("d.txt", "sub");
        names(&send("SubagentStop", "2", false), &["d.txt"]);
        names(&send("SubagentStop", "2", true), &[]);
        names(&send("Stop", "", true), &["c.txt", "d.txt"]);
        // An agent that does nothing about it is let go, and the person hears of it.
        names(&stop(), &["c.txt", "d.txt"]);
        write("e.txt", "more");
        for _ in 0..TRIES {
            names(&stop(), &["c.txt", "d.txt", "e.txt"]);
        }
        assert!(matches!(stop(), Answer::GaveUp(l) if l.len() == 3 && l[2].contains("e.txt")));
        // That does not settle it.
        start();
        names(&stop(), &["c.txt", "d.txt", "e.txt"]);
        // A new session is told once what to do.
        let begin = || {
            let input = r#"{"hook_event_name": "UserPromptSubmit", "session_id": "new"}"#;
            hook(input, &Audit::default(), &dir, &root).unwrap()
        };
        assert_eq!((begin(), begin()), (Answer::Begin, Answer::Fine));
        // Nothing of this gets into git.
        assert!(!git(&root, &["status", "--porcelain", "-z"]).unwrap().concat().contains("hook"));
        fs::remove_dir_all(&root).unwrap();
    }
}
