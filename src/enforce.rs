//! Sets up a project so that agents cannot finish or commit work that no piece tells of.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::audit::git;
use crate::piece::Piece;

const MARK: &str = "<!-- datapuzz -->";

/// Adds our hook to the settings of Claude Code, and keeps everything else in them.
fn add_hooks(settings: &str, command: &str) -> Result<String> {
    let mut all: Value = if settings.trim().is_empty() { json!({}) } else { serde_json::from_str(settings)? };
    let hooks = all.as_object_mut().context("is not an object")?.entry("hooks").or_insert(json!({}));
    for event in ["Stop", "SubagentStop"] {
        let hooks = hooks.as_object_mut().context("'hooks' is not an object")?;
        let list = hooks.entry(event).or_insert(json!([]));
        let list = list.as_array_mut().with_context(|| format!("'{event}' is not a list"))?;
        if !list.iter().any(|h| h.to_string().contains("datapuzz check")) {
            list.push(json!({"hooks": [{"type": "command", "command": command}]}));
        }
    }
    Ok(format!("{all:#}\n"))
}

const SETUP: &str = "Record all work in this folder. `datapuzz init` set this up in ";

/// Whether a piece is the one that `init` writes, with nothing added. It needs no signature.
pub(crate) fn is_setup(piece: &Piece) -> bool {
    let list = piece.text.strip_prefix(SETUP).and_then(|t| t.strip_suffix('.'));
    let known = ["`.claude/settings.json`", "`AGENTS.md`", "`CLAUDE.md`"];
    let bare = piece.basis.is_empty()
        && piece.needs.is_empty()
        && piece.body.is_empty()
        && piece.links.is_empty()
        && piece.extra.is_empty()
        && piece.shape.is_none()
        && piece.confidence.is_none();
    piece.name == "setup" && bare && list.is_some_and(|l| l.split(", ").all(|n| known.contains(&n)))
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
    let command = format!(
        "datapuzz check \"${{CLAUDE_PROJECT_DIR}}/{dir}\" --root \"${{CLAUDE_PROJECT_DIR}}\" --strict --hook || exit 2"
    );
    let text = add_hooks(&read(&root.join(settings))?, &command);
    files.push((settings.into(), text.with_context(|| format!("cannot add to {settings}"))?));
    for name in ["AGENTS.md", "CLAUDE.md"] {
        let old = read(&root.join(name))?;
        if !old.contains(MARK) {
            let gap = if old.is_empty() { "" } else { "\n" };
            let rule = format!(
                "{old}{gap}{MARK}\n## Shared record\n\nEvery agent must record its work in `{dir}/`. Read \
                 `{dir}/README.md` first. Before you finish or commit,\nwrite a piece that names every file you \
                 created, changed or deleted. `datapuzz check {dir} --strict` must pass.\n"
            );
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
    let script = format!(
        "#!/bin/sh\n# datapuzz: agents must record their work\ndatapuzz check {dir} --strict --hook || exit 1\ndatapuzz seal {dir} && git add -- {dir}\n"
    );
    let old = read(&hook)?;
    let mut warning = None;
    if old.is_empty() {
        fs::create_dir_all(&hooks)?;
        fs::write(&hook, script)?;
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
    use crate::audit::changes;
    use crate::policy::Policy;

    #[test]
    fn settings_are_kept() {
        let old =
            r#"{"model": "x", "hooks": {"Stop": [{"hooks": [{"type": "command", "command": "mine"}]}]}}"#;
        let new = add_hooks(old, "datapuzz check p").unwrap();
        let v: Value = serde_json::from_str(&new).unwrap();
        assert_eq!(v["model"], "x");
        assert_eq!(v["hooks"]["Stop"][0]["hooks"][0]["command"], "mine");
        assert_eq!(v["hooks"]["Stop"][1]["hooks"][0]["command"], "datapuzz check p");
        assert_eq!(v["hooks"]["SubagentStop"].as_array().unwrap().len(), 1);
        assert_eq!(add_hooks(&new, "datapuzz check p").unwrap(), new, "not added twice");
        assert!(add_hooks("[]", "x").is_err() && add_hooks("{ // note\n}", "x").is_err());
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
        fs::write(root.join(".git/hooks/pre-commit"), "#!/bin/sh\nmine\n").unwrap();
        assert!(enforce(&root, "puzzle").unwrap().1.is_some());
        assert!(fs::read_to_string(root.join(".git/hooks/pre-commit")).unwrap().contains("mine"));
        assert!(enforce(&root, "../x").is_err() && enforce(&root, "a; b").is_err());
        fs::remove_dir_all(&root).unwrap();
    }
}
