//! Runs the scanners that the rules name, such as ruff or eslint, and keeps what they say about changed lines.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use crate::files::{changed_lines, has_link, inside};
use crate::policy::{FILE, Policy};
use crate::prove::excuse;
use crate::puzzle::Puzzle;
use crate::shell::output;

/// What a scanner says about a line, as (file, line, text). Reads `FILE:LINE:COLUMN: TEXT`, and a line with the file above
/// lines such as `3:5  error  TEXT`.
fn findings(text: &str, root: &Path) -> Vec<(String, usize, String)> {
    let top = std::path::absolute(root).unwrap_or_default().to_string_lossy().replace('\\', "/");
    let file = |name: &str| -> Option<String> {
        let name = name.trim().replace('\\', "/");
        let name = name.strip_prefix(&top).map_or(name.as_str(), |n| n.trim_start_matches('/'));
        let name = name.trim_start_matches("./");
        (!name.is_empty() && inside(root, name).is_some() && root.join(name).is_file()).then(|| name.into())
    };
    let number = |s: &str| -> Option<(usize, String)> {
        let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
        let rest = s[end..].trim_start_matches(|c: char| c == ':' || c.is_ascii_digit());
        s[end..].starts_with(':').then(|| Some((s[..end].parse().ok()?, rest.trim().to_string())))?
    };
    let (mut out, mut above) = (Vec::new(), None);
    for line in text.lines() {
        if let Some(name) = file(line) {
            above = Some(name);
            continue;
        }
        let same = line.match_indices(':').find_map(|(i, _)| {
            let (n, said) = number(&line[i + 1..])?;
            Some((file(&line[..i])?, n, said))
        });
        let under = || {
            let (n, said) = number(line.trim_start())?;
            Some((above.clone()?, n, said))
        };
        out.extend(same.or_else(under));
    }
    out
}

/// Mistakes that the scanners find in changed lines, as (piece, problem), and notes about those with a reason.
pub(crate) fn scan(
    puzzle: &Puzzle,
    fresh: &BTreeSet<String>,
    root: &Path,
    revision: &str,
    policy: &Policy,
) -> (Vec<(String, String)>, Vec<String>) {
    let (mut problems, mut notes) = (Vec::new(), Vec::new());
    for command in &policy.scan {
        let (good, text) = match output(command, root, policy) {
            Ok((status, text)) => (status.is_some_and(|s| s.success()), text),
            Err(e) => (false, e.to_string()),
        };
        let found = findings(&text, root);
        if !good && found.is_empty() {
            let last = text.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("no output").trim();
            problems.push((FILE.into(), format!("the scanner `{command}` did not work: {last}")));
        }
        for (file, line, said) in found {
            let text = fs::read_to_string(root.join(&file)).unwrap_or_default();
            if has_link(root, &file) || !changed_lines(root, revision, &file, &text).contains(&line) {
                continue;
            }
            let place = format!("{file}:{line}");
            if let Some((name, why)) = excuse(puzzle, fresh, &place) {
                notes.push(format!("{place}: {said}. {name} says: {why}"));
                continue;
            }
            let teller = fresh.iter().find(|n| puzzle.pieces[*n].statements().contains(&file));
            problems.push((
                teller.cloned().unwrap_or_else(|| FILE.into()),
                format!("{place}: {said}. Correct that, or write `- unproven {place}: REASON`"),
            ));
        }
    }
    problems.dedup();
    (problems, notes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::private_dir;

    #[test]
    fn what_scanners_say_is_read() {
        let root = private_dir("scan").unwrap();
        fs::write(root.join("a.py"), "x\n").unwrap();
        let full = std::path::absolute(root.join("a.py")).unwrap().display().to_string();
        let text = format!(
            "a.py:3:5: S608 a query: bad\n{full}:4: b\n\n{full}\n  7:2  error  no good\nother.py:1:1: x\n\
             Found 2 errors.\n"
        );
        let want = [(3, "S608 a query: bad"), (4, "b"), (7, "error  no good")];
        let want: Vec<_> = want.iter().map(|(n, t)| ("a.py".to_string(), *n, t.to_string())).collect();
        assert_eq!(findings(&text, &root), want);
        fs::remove_dir_all(&root).unwrap();
    }
}
