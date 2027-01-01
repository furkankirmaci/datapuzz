//! Sets up a project so that agents are reminded of work that no piece tells of, and nobody can commit it.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::files::git;
use crate::piece::SETUP;

const MARK: &str = "<!-- datapuzz -->";

const RELEASES: &str = "https://github.com/furkankirmaci/datapuzz/releases";

/// The commands for the hooks of Claude Code: when a turn starts, and when it ends.
fn hook_commands(dir: &str) -> (String, String) {
    let hook = format!("datapuzz hook \"${{CLAUDE_PROJECT_DIR}}/{dir}\" --root \"${{CLAUDE_PROJECT_DIR}}\"");
    // 2 would keep Claude from reading the prompt.
    let start = format!("if command -v datapuzz >/dev/null; then {hook} || exit 1; fi");
    // Without the program 2 would send Claude back to work that it cannot do, so 1 only tells the person.
    let stop = format!(
        "if ! command -v datapuzz >/dev/null; then echo \"Nothing was checked: datapuzz, which keeps the record in \
         {dir}, is not installed or not in the PATH. Get it from {RELEASES}\" >&2; exit 1; fi; {hook} || exit 2"
    );
    (start, stop)
}

/// The command up to version 0.2.10.
fn old_hook_command(dir: &str) -> String {
    format!(
        "datapuzz check \"${{CLAUDE_PROJECT_DIR}}/{dir}\" --root \"${{CLAUDE_PROJECT_DIR}}\" --strict --hook || exit 2"
    )
}

/// What an agent must know to record a change of its own. All of it, because every file that it has to look for or open
/// costs time and money.
pub fn rule(dir: &str) -> String {
    format!(
        "## Shared record

If you change files, record it in one new file, `{dir}/SHORT-NAME.puzz.md`. Here is all you need for that, so do not look
around in `{dir}/` or for the program:

```markdown
---
by: YOUR_NAME
intent: finding
confidence: high
---

`average` in `src/cart.py` divided by zero for an empty cart. Now it returns 0.

## Must
- empty: an empty cart costs 0
- average: other carts cost the average of their prices
- input: a price below 0 raises ValueError

## Basis
- source src/cart.py: \"if not items: return 0\"
- proof empty: `python -c \"from src.cart import average as a; assert a([]) == 0\"`
- proof average: `python -c \"from src.cart import average as a; assert a([2, 4]) == 3\"`
```

- The text says what you changed, and names every file that you created, changed or deleted.
- `Must` lists what the changed code has to do: the task, and every promise in its docstring, comments and docs, also those
  that nobody complained about. Keep them all. What you leave undone stays there without a proof, as `input` here.
- Each proof is a command on one line that fails if the code breaks that promise. Choose the case that is most likely to
  break it: something empty inside something else, zero, equal values, a limit. Better still, loop over all small inputs
  and compare with a second, simpler way to the answer.
- `source` quotes the code word for word.

The proofs are your tests, so do not try the same by hand before. Run them all with one command from the top folder, and
correct what it calls a mistake: `datapuzz check {dir} --strict --prove`

Only to ask, answer, review or object to other agents, read `{dir}/README.md`.
"
    )
}

/// The git hook up to version 0.2.10.
fn old_pre_commit(dir: &str) -> String {
    format!(
        "#!/bin/sh\n# datapuzz: agents must record their work\ndatapuzz check {dir} --strict --hook || exit 1\ndatapuzz seal {dir} && git add -- {dir}\n"
    )
}

fn pre_commit(dir: &str) -> String {
    format!(
        "#!/bin/sh
# datapuzz: agents must record their work
if ! command -v datapuzz >/dev/null; then
  echo \"Not committed: this project keeps a record of all changes in {dir}, and the program for it is missing.\" >&2
  echo \"Get datapuzz from {RELEASES} and put it into a folder of your PATH.\" >&2
  exit 1
fi
datapuzz check {dir} --strict --hook || exit 1
datapuzz seal {dir} && git add -- {dir}
"
    )
}

/// Adds our hooks to the settings of Claude Code, and keeps everything else in them. Hooks of an older
/// version are replaced.
fn add_hooks(settings: &str, dir: &str) -> Result<String> {
    let (start, stop) = hook_commands(dir);
    let old = old_hook_command(dir);
    let mut all: Value = if settings.trim().is_empty() { json!({}) } else { serde_json::from_str(settings)? };
    let hooks = all.as_object_mut().context("is not an object")?.entry("hooks").or_insert(json!({}));
    let events =
        [("UserPromptSubmit", &start), ("SubagentStart", &start), ("Stop", &stop), ("SubagentStop", &stop)];
    for (event, command) in events {
        let hooks = hooks.as_object_mut().context("'hooks' is not an object")?;
        let list = hooks.entry(event).or_insert(json!([]));
        let list = list.as_array_mut().with_context(|| format!("'{event}' is not a list"))?;
        let all = list.iter_mut().filter_map(|h| h.get_mut("hooks")?.as_array_mut()).flatten();
        for ours in all.filter_map(|h| h.get_mut("command")).filter(|c| **c == json!(old)) {
            *ours = json!(command);
        }
        let known = |h: &Value| ["datapuzz check", "datapuzz hook"].iter().any(|c| h.to_string().contains(c));
        if !list.iter().any(known) {
            list.push(json!({"hooks": [{"type": "command", "command": command}]}));
        }
    }
    Ok(format!("{all:#}\n"))
}

fn read(path: &Path) -> Result<String> {
    if path.exists() {
        return fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()));
    }
    Ok(String::new())
}

/// Makes pieces mandatory in the git repository at `root`, for the puzzle folder `dir` in it.
/// Returns what was set up, and a warning if a git hook of the project is in the way.
pub fn enforce(root: &Path, dir: &str) -> Result<(Vec<String>, Option<String>)> {
    if git(root, &["rev-parse", "--show-prefix"])?.iter().any(|p| !p.trim().is_empty()) {
        bail!("start in the top folder of the git repository");
    }
    let dir = dir.replace('\\', "/");
    let dir = dir.trim_start_matches("./").trim_end_matches('/');
    let plain = |c: char| c.is_alphanumeric() || matches!(c, '/' | '-' | '_' | '.');
    if dir.is_empty() || dir.starts_with('/') || dir.contains("..") || !dir.chars().all(plain) {
        bail!("the puzzle folder must be a simple path inside the project");
    }

    // Everything is prepared first, so that a mistake leaves the project as it was.
    let mut files: Vec<(String, String)> = Vec::new();
    let settings = ".claude/settings.json";
    let text = add_hooks(&read(&root.join(settings))?, dir);
    files.push((settings.into(), text.with_context(|| format!("cannot add to {settings}"))?));
    for name in ["AGENTS.md", "CLAUDE.md"] {
        let old = read(&root.join(name))?;
        if !old.contains(MARK) {
            let gap = if old.is_empty() { "" } else { "\n" };
            // Claude gets the rule from the hook, so here it would only cost twice.
            let rule = if name == "CLAUDE.md" {
                format!(
                    "## Shared record\n\nRecord every change of a file in `{dir}/`. `datapuzz` says how when a session \
                     starts.\nIf you were not told, read `AGENTS.md`.\n"
                )
            } else {
                rule(dir)
            };
            let rule = format!("{old}{gap}{MARK}\n{rule}");
            files.push((name.into(), rule));
        }
    }
    let names: Vec<_> = files.iter().map(|(n, _)| format!("`{n}`")).collect();
    let setup = format!("{dir}/setup.puzz.md");
    if !root.join(&setup).exists() {
        let text = format!("---\nby: datapuzz\nintent: task\n---\n\n{SETUP}{}.\n", names.join(", "));
        files.push((setup, text));
    }

    let hooks = git(root, &["rev-parse", "--git-path", "hooks"])?;
    let hooks = root.join(PathBuf::from(hooks.first().context("no folder for git hooks")?.trim()));
    let hook = hooks.join("pre-commit");
    let old = read(&hook)?;
    let mut warning = None;
    if old.is_empty() || old == old_pre_commit(dir) {
        fs::create_dir_all(&hooks)?;
        fs::write(&hook, pre_commit(dir))?;
        #[cfg(unix)]
        fs::set_permissions(&hook, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
    } else if !old.contains("datapuzz check") {
        warning = Some(format!(
            "{} exists. Add to it: datapuzz check {dir} --strict --hook || exit 1; datapuzz seal {dir} && git add -- {dir}",
            hook.display()
        ));
    }
    let mut done = Vec::new();
    for (name, text) in files {
        let path = root.join(&name);
        fs::create_dir_all(path.parent().unwrap_or(root))?;
        fs::write(path, text)?;
        done.push(name);
    }
    if warning.is_none() {
        done.push("the git hook pre-commit".into());
    }
    Ok((done, warning))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::changes::changes;
    use crate::piece::{Piece, is_setup};
    use crate::policy::Policy;

    #[test]
    fn settings_are_kept() {
        let old =
            r#"{"model": "x", "hooks": {"Stop": [{"hooks": [{"type": "command", "command": "mine"}]}]}}"#;
        let (start, stop) = hook_commands("p");
        let new = add_hooks(old, "p").unwrap();
        let v: Value = serde_json::from_str(&new).unwrap();
        assert_eq!(v["model"], "x");
        assert_eq!(v["hooks"]["Stop"][0]["hooks"][0]["command"], "mine");
        assert_eq!(v["hooks"]["Stop"][1]["hooks"][0]["command"], stop);
        assert_eq!(v["hooks"]["UserPromptSubmit"][0]["hooks"][0]["command"], start);
        assert_eq!(v["hooks"]["SubagentStop"].as_array().unwrap().len(), 1);
        assert_eq!(add_hooks(&new, "p").unwrap(), new, "not added twice");
        // What version 0.2.10 wrote.
        let older = new.replace(&json!(stop).to_string(), &json!(old_hook_command("p")).to_string());
        assert!(older != new && !older.contains("Nothing was checked"));
        assert_eq!(add_hooks(&older, "p").unwrap(), new, "replaced");
        // One that somebody changed stays.
        let own = older.replace("--strict", "--strict --tests");
        assert_eq!(add_hooks(&own, "p").unwrap(), own);
        assert!(add_hooks("[]", "x").is_err() && add_hooks("{ // note\n}", "x").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_missing_program_is_explained() {
        let (start, stop) = hook_commands("puzzle");
        for (script, code, says) in
            [(start, 0, ""), (stop, 1, "Nothing was checked"), (pre_commit("puzzle"), 1, "Not committed")]
        {
            let sh =
                std::process::Command::new("/bin/sh").args(["-c", &script]).env("PATH", "/none").output();
            let out = sh.unwrap();
            let text = String::from_utf8(out.stderr).unwrap();
            assert_eq!(out.status.code(), Some(code), "{text}");
            assert!(text.starts_with(says) && text.contains(RELEASES) != says.is_empty(), "{text}");
        }
    }

    #[test]
    fn a_new_project_is_enforced_and_clean() {
        let root = std::env::temp_dir().join(format!("datapuzz-enforce-{}", std::process::id()));
        fs::create_dir_all(root.join("puzzle")).unwrap();
        fs::write(root.join("CLAUDE.md"), "My rules\n").unwrap();
        git(&root, &["init", "-q"]).unwrap();
        git(&root, &["add", "."]).unwrap();
        let who = ["-c", "user.name=t", "-c", "user.email=t@t.invalid", "-c", "commit.gpgsign=false"];
        git(&root, &[&who[..], &["commit", "-qm", "x"]].concat()).unwrap();
        assert_eq!(enforce(&root, "puzzle").unwrap().1, None);
        let found = changes(&root.join("puzzle"), &root, "HEAD", &Policy::default(), false).unwrap();
        assert_eq!(found.0, [""; 0]);
        let setup = fs::read_to_string(root.join("puzzle/setup.puzz.md")).unwrap();
        assert!(is_setup(&Piece::parse("setup", &setup).unwrap()));
        assert!(!is_setup(&Piece::parse("setup", &(setup + "psst")).unwrap()));
        assert!(fs::read_to_string(root.join("CLAUDE.md")).unwrap().starts_with("My rules\n"));
        let first = fs::read_to_string(root.join("AGENTS.md")).unwrap();
        enforce(&root, "puzzle").unwrap();
        assert_eq!(fs::read_to_string(root.join("AGENTS.md")).unwrap(), first);
        let hook = root.join(".git/hooks/pre-commit");
        fs::write(&hook, old_pre_commit("puzzle")).unwrap();
        assert_eq!(enforce(&root, "puzzle").unwrap().1, None);
        assert_eq!(fs::read_to_string(&hook).unwrap(), pre_commit("puzzle"));
        fs::write(&hook, "#!/bin/sh\nmine\n").unwrap();
        assert!(enforce(&root, "puzzle").unwrap().1.is_some());
        assert!(fs::read_to_string(root.join(".git/hooks/pre-commit")).unwrap().contains("mine"));
        assert!(enforce(&root, "../x").is_err() && enforce(&root, "a; b").is_err());
        fs::remove_dir_all(&root).unwrap();
    }
}
