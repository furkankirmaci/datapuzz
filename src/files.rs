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

/// Folders with the packages that a project uses. Too large to copy, and nothing is built in them.
const PACKAGES: [&str; 5] = ["node_modules", "bower_components", ".venv", "venv", "vendor"];

/// The folders of packages in the project that git ignores, so that a copy of its files lacks them.
pub(crate) fn packages(root: &Path) -> Vec<String> {
    let args = ["ls-files", "-z", "--others", "--ignored", "--exclude-standard", "--directory"];
    let all = git(root, &args).unwrap_or_default().into_iter();
    let folders = all.filter_map(|p| p.strip_suffix('/').map(String::from));
    let known = |p: &String| PACKAGES.contains(&p.rsplit('/').next().unwrap_or_default());
    folders.filter(|p| known(p) && !has_link(root, p) && root.join(p).is_dir()).collect()
}

/// Makes folders of `root` visible in a copy of it, through links. With `empty`, only places for them, where a container
/// can put them. What cannot be lent is missing there.
pub(crate) fn lend(root: &Path, copy: &Path, folders: &[String], empty: bool) {
    for folder in folders {
        let (from, to) = (std::path::absolute(root.join(folder)), copy.join(folder));
        let (Ok(from), Some(parent)) = (from, to.parent()) else { continue };
        if fs::symlink_metadata(&to).is_ok() || fs::create_dir_all(parent).is_err() {
            continue;
        }
        let _ = if empty { fs::create_dir(&to) } else { link(&from, &to) };
    }
}

#[cfg(unix)]
fn link(from: &Path, to: &Path) -> std::io::Result<()> {
    std::os::unix::fs::symlink(from, to)
}

/// A junction, because Windows lets not everybody make a symbolic link.
#[cfg(windows)]
fn link(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    let (from, to) =
        (from.display().to_string().replace('/', "\\"), to.display().to_string().replace('/', "\\"));
    Command::new("cmd").raw_arg(format!("/D /S /C \"mklink /J \"{to}\" \"{from}\"\"")).output().map(drop)
}

/// Takes the links of `lend` away again, and nothing behind them. False if one is still there. Then the copy must stay, so
/// that nobody deletes the packages of the project together with it.
pub(crate) fn take_back(copy: &Path, folders: &[String]) -> bool {
    folders.iter().all(|folder| {
        let to = copy.join(folder);
        let is_link = || fs::symlink_metadata(&to).is_ok_and(|m| m.file_type().is_symlink());
        if is_link() {
            // Both remove only the link itself: the first on Windows, the second elsewhere.
            let _ = fs::remove_dir(&to).or_else(|_| fs::remove_file(&to));
        }
        !is_link()
    })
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
    fn packages_are_lent_and_never_deleted() {
        let root = private_dir("lend").unwrap();
        let (project, copy) = (root.join("my p"), root.join("copy"));
        for folder in ["node_modules/x", "app/node_modules/y", "dist", "target"] {
            fs::create_dir_all(project.join(folder)).unwrap();
            fs::write(project.join(folder).join("f"), "mine").unwrap();
        }
        fs::create_dir_all(&copy).unwrap();
        git(&project, &["init", "-q"]).unwrap();
        fs::write(project.join(".gitignore"), "node_modules/\ndist/\ntarget/\n").unwrap();
        let mut folders = packages(&project);
        folders.sort();
        assert_eq!(folders, ["app/node_modules", "node_modules"]);
        lend(&project, &copy, &folders, false);
        assert_eq!(fs::read_to_string(copy.join("app/node_modules/y/f")).unwrap(), "mine");
        assert!(has_link(&copy, "node_modules"), "a link and no copy");
        assert!(take_back(&copy, &folders) && !copy.join("node_modules").exists());
        // Even if somebody deletes a copy with the links in it.
        lend(&project, &copy, &folders, false);
        fs::remove_dir_all(&copy).unwrap();
        for file in ["node_modules/x/f", "app/node_modules/y/f"] {
            assert_eq!(fs::read_to_string(project.join(file)).unwrap(), "mine");
        }
        fs::remove_dir_all(&root).unwrap();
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
