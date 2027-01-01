//! Git, and files in general. Knows nothing of pieces.

use std::fs;
use std::path::{Component, Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, anyhow, bail};

pub(crate) fn git(root: &Path, args: &[&str]) -> Result<Vec<String>> {
    let out = Command::new("git").arg("-C").arg(root).args(args).output().context("cannot run git")?;
    if !out.status.success() {
        bail!("git: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(text.split('\0').filter(|s| !s.is_empty()).map(Into::into).collect())
}

/// A file as it was in a git revision, or `None` if it was not there.
pub(crate) fn old_file(root: &Path, revision: &str, path: &str) -> Result<Option<String>> {
    let path = path.trim_start_matches("./");
    if git(root, &["ls-tree", "-z", "--name-only", "--end-of-options", revision, "--", path])?.is_empty() {
        return Ok(None);
    }
    let text = git(root, &["show", "--end-of-options", &format!("{revision}:./{path}")])?;
    Ok(Some(text.concat()))
}

/// A new temporary folder with a name that nobody can guess, and that other users cannot open.
pub(crate) fn private_dir(what: &str) -> Result<PathBuf> {
    let mut random = [0; 8];
    getrandom::fill(&mut random).map_err(|e| anyhow!("no random numbers from the system: {e}"))?;
    let path = std::env::temp_dir().join(format!("datapuzz-{what}-{:016x}", u64::from_ne_bytes(random)));
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(&path).with_context(|| format!("cannot create {}", path.display()))?;
    Ok(path)
}

/// Whether the path, or a folder on the way to it, is a link.
pub(crate) fn has_link(root: &Path, path: &str) -> bool {
    let mut full = root.to_path_buf();
    path.trim_end_matches('/').split('/').any(|part| {
        full.push(part);
        fs::symlink_metadata(&full).is_ok_and(|m| m.file_type().is_symlink())
    })
}

/// The file at `path` in `root`, if it is a real file there. Not one that is somewhere else, by `..`, a full path or a link.
pub(crate) fn inside(root: &Path, path: &str) -> Option<PathBuf> {
    let plain = |c| matches!(c, Component::Normal(_) | Component::CurDir);
    let full = Path::new(path).components().all(plain).then(|| root.join(path))?;
    let real = fs::canonicalize(&full).ok()?;
    (real.starts_with(fs::canonicalize(root).ok()?) && real.is_file()).then_some(full)
}

/// For a terminal or a log: without characters that move the cursor or turn the direction of the text, and without lines
/// that a CI system takes for a command.
pub fn printable(text: &str) -> String {
    let odd = |c: char| {
        (c.is_control() && !matches!(c, '\n' | '\t'))
            || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{200e}' | '\u{200f}')
    };
    let text = text.replace("\r\n", "\n");
    let line = |l: &str| {
        let start = l.trim_start();
        let command = ["::", "##[", "##vso["].iter().any(|c| start.starts_with(c));
        format!("{}{}", if command { "| " } else { "" }, l.replace(odd, "\u{fffd}"))
    };
    text.split('\n').map(line).collect::<Vec<_>>().join("\n")
}

/// Whether `text` has `path` as a whole, and not as a part of a longer path.
pub(crate) fn mentions(text: &str, path: &str) -> bool {
    let part = |c: char| c.is_alphanumeric() || matches!(c, '_' | '-' | '/' | '\\');
    text.match_indices(path).any(|(i, _)| {
        let (before, after) = (&text[..i], &text[i + path.len()..]);
        let before = before.strip_suffix("./").unwrap_or(before);
        let mut next = after.chars();
        let ends = match next.next() {
            Some('.') => !next.next().is_some_and(char::is_alphanumeric),
            Some(c) => !part(c),
            None => true,
        };
        ends && !before.ends_with(part) && !before.ends_with('.')
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_log_shows_everything_and_obeys_nothing() {
        assert_eq!(printable("a\u{1b}[2Kb\r\n\tc\rd\u{202e}"), "a\u{fffd}[2Kb\n\tc\u{fffd}d\u{fffd}");
        assert_eq!(printable("x\n::error::y\n  ##vso[z]\n## ok"), "x\n| ::error::y\n|   ##vso[z]\n## ok");
    }

    #[test]
    fn a_file_outside_is_not_inside() {
        let root = private_dir("inside").unwrap();
        let project = root.join("p");
        fs::create_dir_all(project.join("d")).unwrap();
        fs::write(project.join("d/a"), "").unwrap();
        fs::write(root.join("secret"), "").unwrap();
        assert!(inside(&project, "d/a").is_some() && inside(&project, "./d/a").is_some());
        let full = root.join("secret").to_string_lossy().into_owned();
        for path in ["../secret", "d/../../secret", "d", "", "none", full.as_str()] {
            assert!(inside(&project, path).is_none(), "{path}");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("secret"), project.join("link")).unwrap();
            std::os::unix::fs::symlink(&root, project.join("up")).unwrap();
            assert!(inside(&project, "link").is_none() && inside(&project, "up/secret").is_none());
            assert!(has_link(&project, "up/secret") && !has_link(&project, "d/a"));
        }
        fs::remove_dir_all(&root).unwrap();
    }
}
