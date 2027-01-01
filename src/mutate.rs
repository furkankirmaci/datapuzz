//! Small changes that break code. A proof that notices none of them does not look at what the code does.

use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mutant {
    /// Counted from 1.
    pub line: usize,
    pub old: String,
    pub new: String,
    /// The line is gone or its condition is the opposite. If that changes nothing, nothing looks at the line.
    pub strong: bool,
}

impl Mutant {
    /// `text` with this change.
    pub fn apply(&self, text: &str) -> String {
        let change = |(i, l): (usize, &str)| {
            if i + 1 == self.line { l.replacen(&self.old, &self.new, 1) } else { l.to_string() }
        };
        text.split('\n').enumerate().map(change).collect::<Vec<_>>().join("\n")
    }
}

const SWAPS: [(&str, &str); 22] = [
    ("<=", "<"),
    (">=", ">"),
    ("==", "!="),
    ("!=", "=="),
    (" < ", " <= "),
    (" > ", " >= "),
    (" + ", " - "),
    (" - ", " + "),
    (" * ", " + "),
    (" / ", " * "),
    (" // ", " * "),
    (" and ", " or "),
    (" or ", " and "),
    (" && ", " || "),
    (" || ", " && "),
    (" not ", " "),
    ("True", "False"),
    ("False", "True"),
    ("true", "false"),
    ("false", "true"),
    ("min(", "max("),
    ("max(", "min("),
];

/// Whether this is text and not code, so that a change of it breaks nothing.
pub fn is_text(file: &str) -> bool {
    let end = file.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
    ["md", "txt", "rst", "adoc", "html", "log", "csv"].contains(&end.as_str())
}

/// The line with every character of a string in it, and of a comment at its end, as `\0`. The length stays.
fn bare(line: &str, python: bool) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(c) = rest.chars().next() {
        let comment = if python { c == '#' } else { rest.starts_with("// ") };
        if comment {
            out.extend(std::iter::repeat_n('\0', rest.len()));
            break;
        }
        let inside = rest[c.len_utf8()..].find(c).filter(|_| matches!(c, '"' | '\''));
        let len = inside.map_or(c.len_utf8(), |end| end + 2);
        if inside.is_some() || !c.is_ascii() {
            out.extend(std::iter::repeat_n('\0', len));
        } else {
            out.push(c);
        }
        rest = &rest[len..];
    }
    out
}

/// Where the condition of an `if` is, and its opposite. It must stay valid, or any proof would notice it.
fn opposite(code: &str, line: &str, python: bool) -> Option<(usize, usize, String)> {
    if python {
        let at = code.find(" if ").map(|at| at + 4).or_else(|| {
            let start = code.len() - code.trim_start().len();
            ["if ", "elif "].iter().find(|w| code[start..].starts_with(**w)).map(|w| start + w.len())
        })?;
        return (!code[at..].starts_with("not ")).then(|| (at, at, "not ".into()));
    }
    let at = code.find("if (").map(|at| at + 3);
    let (from, to) = match at {
        Some(at) => {
            let mut depth = 0;
            let end = code[at..].char_indices().find(|(_, c)| {
                depth += i32::from(*c == '(') - i32::from(*c == ')');
                depth == 0
            })?;
            (at + 1, at + end.0)
        }
        // As in Rust and Go.
        None => (code.find("if ")? + 3, code.trim_end().strip_suffix('{')?.trim_end().len()),
    };
    let inner = code.get(from..to)?;
    let whole = !inner.trim().is_empty() && !inner.contains("let ") && !inner.contains([';', '{']);
    whole.then(|| (from, to, format!("!({})", &line[from..to])))
}

/// Changes of these lines, at most `most`, and spread over them.
pub fn mutants(file: &str, text: &str, lines: &BTreeSet<usize>, most: usize) -> Vec<Mutant> {
    let python = file.ends_with(".py");
    let mut all: Vec<(usize, Mutant)> = Vec::new();
    let mut doc = false;
    for (i, line) in text.split('\n').enumerate() {
        let marks = line.matches("\"\"\"").count() + line.matches("'''").count();
        let was = doc;
        doc ^= marks % 2 == 1;
        let line = line.trim_end_matches('\r');
        let start = line.trim_start();
        let comment = ["#", "//", "/*", "* ", "--", "@"].iter().any(|c| start.starts_with(c));
        if was || marks > 0 || comment || start.is_empty() || !lines.contains(&(i + 1)) {
            continue;
        }
        let code = bare(line, python);
        // Where it starts and ends, and what comes there.
        let mut found: Vec<(usize, usize, String)> = opposite(&code, line, python).into_iter().collect();
        let mut strong = found.len();
        for (from, to) in SWAPS {
            found.extend(code.match_indices(from).map(|(at, _)| (at, at + from.len(), to.to_string())));
        }
        let mut at = 0;
        for part in code.split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '.') {
            if let Ok(n) = part.parse::<u32>() {
                found.push((at, at + part.len(), (u64::from(n) + 1).to_string()));
            }
            at += part.len() + 1;
        }
        let first = start.split(|c: char| !c.is_alphanumeric()).next().unwrap_or_default();
        let even = |a, b| code.matches(a).count() == code.matches(b).count();
        let whole = even('(', ')') && even('[', ']') && even('{', '}');
        let named = ["import", "from", "use", "let", "const", "var", "pass", "else", "try", "global"];
        let code_end = code.trim_end_matches(['\0', ' ']);
        let ends = if python { !code_end.ends_with([':', ',', '\\']) } else { start.ends_with(';') };
        if whole && ends && !named.contains(&first) && start.starts_with(char::is_alphabetic) {
            let gone = if python { "pass" } else { "" };
            let change = (line.len() - start.len(), line.len(), gone.into());
            // Nobody has to prove what only tells a person something.
            if ["print", "println", "eprintln", "log", "logger", "logging", "console", "debug"]
                .contains(&first)
            {
                found.push(change);
            } else {
                found.insert(0, change);
                strong += 1;
            }
        }
        for (k, (from, to, new)) in found.into_iter().enumerate() {
            let new = format!("{}{new}{}", &line[..from], &line[to..]);
            all.push((k, Mutant { line: i + 1, old: line.into(), new, strong: k < strong }));
        }
    }
    // The first change of every line before the second of any.
    all.sort_by_key(|(k, m)| (*k, m.line));
    let step = all.len().div_ceil(most.max(1)).max(1);
    let firsts = all.iter().filter(|(k, _)| *k == 0).count();
    let step = if firsts > most { step.min(firsts.div_ceil(most)) } else { 1 };
    all.into_iter().step_by(step).take(most).map(|(_, m)| m).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_is_changed_and_text_is_not() {
        let text = "def f(a):\n    \"\"\"If 1 < 2.\"\"\"\n    # 1 < 2\n    if a < 10:  # 1 < 2\n        \
                    return 'x < 1'\n    return [\n        é + 1]\n";
        let all = mutants("a.py", text, &(1..9).collect(), 99);
        let new: Vec<_> = all.iter().map(|m| (m.line, m.new.trim())).collect();
        let want = [
            (4, "if not a < 10:  # 1 < 2"),
            (5, "pass"),
            (7, "é - 1]"),
            (4, "if a <= 10:  # 1 < 2"),
            (7, "é + 2]"),
            (4, "if a < 11:  # 1 < 2"),
        ];
        assert_eq!(new, want);
        assert_eq!(
            all.iter().map(|m| m.strong).collect::<Vec<_>>(),
            [true, true, false, false, false, false]
        );
        assert!(all[0].apply(text).contains("if not a < 10:") && all[0].apply(text).ends_with("é + 1]\n"));
        assert_eq!(mutants("a.py", text, &(1..9).collect(), 2).len(), 2);
        assert!(mutants("a.py", text, &BTreeSet::from([1, 2, 3]), 9).is_empty());
        let js = mutants("a.js", "  if (a && b) {\n  go(1);\n  let c = 'it''s';", &(1..4).collect(), 99);
        let new: Vec<_> = js.iter().map(|m| m.new.trim()).collect();
        assert_eq!(new, ["if (!(a && b)) {", "", "if (a || b) {", "go(2);"]);
        let first = |file: &str, line: &str| {
            mutants(file, line, &BTreeSet::from([1]), 9).first().map(|m| (m.new.clone(), m.strong))
        };
        for (file, line, new) in [
            ("a.py", "elif a:", "elif not a:"),
            ("a.py", "x = [a for a in b if a]", "pass"),
            ("a.rs", "} else if a == f(1) {", "} else if !(a == f(1)) {"),
            ("a.c", "if (f(a) > 1) return 2;", "if (!(f(a) > 1)) return 2;"),
        ] {
            let found = mutants(file, line, &BTreeSet::from([1]), 9);
            assert!(found.iter().any(|m| m.new == new && m.strong), "{line}: {found:?}");
        }
        assert_eq!(first("a.rs", "if let Some(a) = b {"), None);
        assert_eq!(first("a.py", "print(a)"), Some(("pass".into(), false)));
    }
}
