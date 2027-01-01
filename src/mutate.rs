//! Small changes that break code. A proof that notices none of them does not look at what the code does.

use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mutant {
    /// Counted from 1.
    pub line: usize,
    pub old: String,
    pub new: String,
    /// The line is gone, its condition is the opposite, or its only number is another. If that changes nothing, nothing
    /// looks at the line.
    pub strong: bool,
    /// What starts a comment in this language. Empty if it is not known.
    mark: &'static str,
}

impl Mutant {
    /// `text` with this change. What the line was stays as a comment, so that a proof that only searches the text for it
    /// does not notice.
    pub fn apply(&self, text: &str) -> String {
        let old = self.old.trim();
        let note = self.strong && !self.mark.is_empty() && !old.ends_with('\\');
        let new = if note { format!("{}  {} {old}", self.new, self.mark) } else { self.new.clone() };
        let change = |(i, l): (usize, &str)| {
            if i + 1 == self.line { l.replacen(&self.old, &new, 1) } else { l.to_string() }
        };
        text.split('\n').enumerate().map(change).collect::<Vec<_>>().join("\n")
    }

    /// What the line became, in words.
    pub fn says(&self) -> String {
        let denied = |s: &str| s.matches("not ").count() + s.matches("!(").count();
        match self.new.trim() {
            "" | "pass" => "is gone".into(),
            new if new.ends_with("raise") || new.contains("throw 1") => "throws the error on".into(),
            new if self.strong && denied(new) > denied(&self.old) => "does the opposite".into(),
            new => format!("becomes `{new}`"),
        }
    }
}

fn end_of(file: &str) -> String {
    file.rsplit('.').next().unwrap_or_default().to_ascii_lowercase()
}

/// Whether this is JavaScript or TypeScript.
pub(crate) fn is_script(file: &str) -> bool {
    ["js", "jsx", "ts", "tsx", "mjs", "cjs", "mts", "cts"].contains(&end_of(file).as_str())
}

/// What starts a comment that goes on to the end of the line. Empty if that is not known.
pub fn comment(file: &str) -> &'static str {
    match end_of(file).as_str() {
        "py" | "rb" | "sh" | "bash" | "pl" | "r" | "yaml" | "yml" | "toml" | "tf" | "ex" | "exs" | "jl"
        | "ps1" => "#",
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts" | "go" | "rs" | "java" | "kt" | "kts"
        | "swift" | "c" | "h" | "cc" | "cpp" | "hpp" | "cs" | "scala" | "dart" | "groovy" => "//",
        _ => "",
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

/// The line where the tests in the code itself start, as in Rust. They are not what they test.
pub fn own_tests(file: &str, text: &str) -> Option<usize> {
    let lines: Vec<&str> = text.lines().map(str::trim).collect();
    let start = |i: &usize| {
        lines[*i].starts_with("#[cfg(test)]")
            && lines[*i..].iter().take(4).any(|l| l.contains("mod ") && l.ends_with('{'))
    };
    (end_of(file) == "rs").then(|| (0..lines.len()).find(start).map(|i| i + 1))?
}

/// Whether one of these lines of a web page runs code: it is in a script, or has a handler such as `onclick=`.
pub fn runs(text: &str, lines: &BTreeSet<usize>) -> bool {
    let mut script = false;
    text.lines().enumerate().any(|(i, line)| {
        let line = line.to_ascii_lowercase();
        let opens = line.contains("<script");
        let handler = line.split([' ', '\t']).any(|w| {
            w.strip_prefix("on")
                .and_then(|w| w.split_once('='))
                .is_some_and(|(n, _)| !n.is_empty() && n.chars().all(|c| c.is_ascii_lowercase()))
        });
        let code = script || opens || handler || line.contains("javascript:");
        script = (script || opens) && line.rfind("</script") <= line.rfind("<script");
        code && !line.trim().is_empty() && lines.contains(&(i + 1))
    })
}

/// Whether a call only tells a person something, as in `print(a)`, `self.log.info(a)` or `log::info!(a)`. The last name
/// does not count after others, because `audit.log(a)` does more.
fn only_tells(start: &str) -> bool {
    let words = ["print", "println", "eprintln", "log", "logger", "logging", "console", "debug", "tracing"];
    let end = start.find(|c: char| !c.is_alphanumeric() && !"_.:!".contains(c)).unwrap_or(start.len());
    let names: Vec<_> = start[..end].split(['.', ':', '!']).filter(|n| !n.is_empty()).collect();
    let most = (names.len() - usize::from(names.len() > 1)).min(names.len());
    names[..most].iter().any(|n| words.contains(&n.trim_matches('_').to_ascii_lowercase().as_str()))
}

/// Whether the line is a whole statement in a language that needs no `;`, as far as one can tell from it and the next one.
fn is_whole(file: &str, start: &str, code: &str, next: &str) -> bool {
    let free = [
        "js", "jsx", "ts", "tsx", "mjs", "cjs", "mts", "cts", "go", "kt", "kts", "swift", "rb", "scala",
        "groovy",
    ];
    let code = code.trim_end_matches(['\0', ' ']);
    let goes_on = code
        .ends_with(['{', '(', '[', ',', ':', '?', '.', '+', '-', '*', '/', '=', '&', '|', '<', '>', '\\'])
        && !code.ends_with("++")
        && !code.ends_with("--");
    let goes_on =
        goes_on || next.starts_with(['.', '?', ':', '+', '-', '*', '/', '&', '|', '=', ')', ']', ',']);
    let first = start.split(|c: char| !c.is_alphanumeric()).next().unwrap_or_default();
    let verb =
        ["return", "throw", "raise", "break", "continue", "await", "yield", "delete", "next", "defer", "go"];
    let sets = [" = ", " += ", " -= ", " *= ", " := "].iter().any(|w| code.contains(w));
    let name = code.trim_start().split('(').next().unwrap_or_default();
    let call = code.ends_with(')') && name.chars().all(|c| c.is_alphanumeric() || "_.$!?".contains(c));
    let counts = code.ends_with("++") || code.ends_with("--");
    free.contains(&end_of(file).as_str()) && !goes_on && (verb.contains(&first) || sets || call || counts)
}

/// Where an error is swallowed, and what comes there to throw it on.
fn swallowed(file: &str, code: &str, before: &str, next: &str) -> Option<(usize, usize, String)> {
    let end = code.trim_end().len();
    let start = code.len() - code.trim_start().len();
    match end_of(file).as_str() {
        "py" => {
            let handler = before.starts_with("except") || code[start..].starts_with("except");
            let from = code[..end].strip_suffix("pass")?.len();
            let alone = from == start || code[..from].trim_end().ends_with(':');
            (handler && alone).then(|| (from, end, "raise".into()))
        }
        "js" | "jsx" | "ts" | "tsx" | "mjs" | "cjs" | "mts" | "cts" if code.contains("catch") => {
            if let Some(head) = code[..end].strip_suffix("{}") {
                return Some((head.len(), end, "{ throw 1 }".into()));
            }
            (code[..end].ends_with('{') && next.starts_with('}')).then(|| (end, end, " throw 1".into()))
        }
        _ => None,
    }
}

/// The condition of `a ? b : c`, or of `b if a else c`, and what comes there so that only one of the two is ever taken.
/// A proof has to look at both.
fn choice(code: &str, python: bool) -> Vec<(usize, usize, String)> {
    let found = if python {
        code.find(" if ").and_then(|at| Some((at + 4, at + 4 + code[at + 4..].find(" else ")?)))
    } else {
        let to = code.find(" ? ").filter(|at| code[*at..].contains(" : "));
        let starts = ["return ", " = ", "=> ", "(", ", ", "{"];
        to.and_then(|to| {
            Some((starts.iter().filter_map(|w| Some(code[..to].rfind(w)? + w.len())).max()?, to))
        })
    };
    let Some((from, to)) = found else { return Vec::new() };
    let inner = &code[from..to];
    let whole = inner.matches('(').count() == inner.matches(')').count() && !inner.trim().is_empty();
    let values = if python { ["True", "False"] } else { ["true", "false"] };
    if whole { values.map(|v| (from, to, v.to_string())).into() } else { Vec::new() }
}

/// The first word, with a `:` after it even if there is a space between.
fn first_word(start: &str) -> String {
    let end = start.find(|c: char| !c.is_alphanumeric() && c != '_' && c != '.').unwrap_or(start.len());
    let colon = start[end..].trim_start().starts_with(':');
    format!("{}{}", &start[..end], if colon { ":" } else { "" })
}

/// What a line returns instead, if nobody may see that it is gone: without a last `return False`, Python returns `None`.
fn returned(file: &str, code: &str) -> Option<(usize, usize, String)> {
    let at = code.len() - code.trim_start().len();
    let from = at + code[at..].strip_prefix("return ").map(|_| 7)?;
    let value = code[from..].trim_end_matches(['\0', ' ', ';']);
    let plain = end_of(file) == "py" || ["js", "jsx", "mjs", "cjs"].contains(&end_of(file).as_str());
    let new = match value {
        "True" => "False",
        "False" => "True",
        "true" => "false",
        "false" => "true",
        "None" | "null" | "undefined" if plain => "1",
        _ => return None,
    };
    Some((from, from + value.len(), new.into()))
}

/// A division that rounds the other way. Nobody sees that if all numbers of the proofs divide evenly.
fn rounds(file: &str, code: &str) -> Vec<(usize, usize, String)> {
    if is_script(file) {
        let other = [("Math.floor(", "Math.ceil("), ("Math.ceil(", "Math.floor(")];
        let change = |(from, to): (&str, &str)| {
            let at = code.find(from).filter(|at| code[*at..].contains(" / "))?;
            Some((at, at + from.len(), to.to_string()))
        };
        return other.into_iter().filter_map(change).collect();
    }
    if end_of(file) != "py" {
        return Vec::new();
    }
    let name = |c: char| c.is_alphanumeric() || "_.".contains(c);
    let mut out = Vec::new();
    for (at, from) in code.match_indices(" // ") {
        let (left, right) = (&code[..at], &code[at + from.len()..]);
        let left = left.rfind(|c| !name(c)).map_or(0, |i| i + 1);
        let end = right.find(|c| !name(c)).unwrap_or(right.len());
        let named = right.starts_with(|c: char| c.is_alphabetic() || c == '_');
        // A middle such as `(a + b) // 2` can be either one.
        if left < at && named && !right[end..].starts_with('(') {
            let new = format!("-(-{} // {})", &code[left..at], &right[..end]);
            out.push((left, at + from.len() + end, new));
        }
    }
    out
}

/// The number in a table, as in `"day": 86400,`. Not in settings, where it is the whole line.
fn entry(file: &str, code: &str) -> Option<(usize, usize, String)> {
    let at = code.find(": ")? + 2;
    let number = code[at..].trim_end_matches(['\0', ' ', ',']);
    let n: u32 = number.parse().ok()?;
    let key = code[..at - 2].trim();
    let plain = !key.is_empty() && key.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '\0');
    let settings = ["yaml", "yml", "json", "toml"].contains(&end_of(file).as_str());
    (plain && !settings && n > 1).then(|| (at, at + number.len(), (u64::from(n) * 2 + 1).to_string()))
}

/// The number in `LIMIT = 10`, and one that is far from it.
fn constant(code: &str) -> Option<(usize, usize, String)> {
    let at = code.find(" = ")? + 3;
    let number = code[at..].trim_end_matches(['\0', ' ', ';']);
    let n: u32 = number.parse().ok()?;
    let name = code[..at - 3].trim();
    let plain = name.chars().all(|c| c.is_alphanumeric() || "_ :".contains(c));
    // `i = 0` only starts something.
    let counts = n > 1 || name.chars().any(char::is_uppercase) && !name.chars().any(char::is_lowercase);
    (plain && counts).then(|| (at, at + number.len(), (u64::from(n) * 2 + 1).to_string()))
}

/// Whether the line is only a decorator or an annotation, and whether it changes what the code does.
fn decorates(start: &str, python: bool) -> Option<bool> {
    let name = start.strip_prefix('@')?;
    let end = name.find(|c: char| !c.is_alphanumeric() && c != '_' && c != '.').unwrap_or(name.len());
    let rest = name[end..].trim_end_matches(['\0', ' ']);
    let whole = rest.is_empty()
        || (rest.starts_with('(')
            && rest.ends_with(')')
            && rest.matches('(').count() == rest.matches(')').count());
    let tells =
        ["cache", "lru_cache", "wraps", "override", "overload", "final", "Override", "Nullable", "NotNull"];
    let last = name[..end].rsplit('.').next().unwrap_or_default();
    (whole && end > 0).then(|| python && !tells.contains(&last))
}

/// The line with every character of a string in it, and of a comment at its end, as `\0`. The length stays.
pub(crate) fn bare(line: &str, python: bool) -> String {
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
    let end = own_tests(file, text).unwrap_or(usize::MAX);
    let trimmed: Vec<&str> = text.split('\n').map(str::trim).collect();
    for (i, line) in text.split('\n').enumerate() {
        let marks = line.matches("\"\"\"").count() + line.matches("'''").count();
        let was = doc;
        doc ^= marks % 2 == 1;
        if i + 1 >= end {
            break;
        }
        let line = line.trim_end_matches('\r');
        let start = line.trim_start();
        let remark = ["#", "//", "/*", "* ", "--"].iter().any(|c| start.starts_with(c));
        if was || marks > 0 || remark || start.is_empty() || !lines.contains(&(i + 1)) {
            continue;
        }
        let code = bare(line, python);
        let (indent, near) = (line.len() - start.len(), |l: &&&str| !l.is_empty());
        let before = trimmed[..i].iter().rfind(near).copied().unwrap_or_default();
        let next = trimmed[i + 1..].iter().find(near).copied().unwrap_or_default();
        // Only when it is run as a program, and a type without a value.
        let typed = python && first_word(start).ends_with(':') && !code.contains('=') && !code.contains('(');
        if python && (start.starts_with("if __name__") || typed && !start.ends_with(':')) {
            continue;
        }
        if start.starts_with('@') {
            if let Some(strong) = decorates(&code[indent..], python) {
                let (old, new) = (line.into(), line[..indent].into());
                all.push((0, Mutant { line: i + 1, old, new, strong, mark: comment(file) }));
            }
            continue;
        }
        // Where it starts and ends, and what comes there. First what nobody can miss who looks at the line.
        let mut sure: Vec<(usize, usize, String)> = opposite(&code, line, python).into_iter().collect();
        sure.extend(swallowed(file, &code, before, next));
        sure.extend(choice(&code, python));
        sure.extend(constant(&code).or_else(|| entry(file, &code)));
        // Often right code does the same with these, so they are only notes.
        let mut found = rounds(file, &code);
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
        let ends = if python {
            !code_end.ends_with([':', ',', '\\'])
        } else {
            start.ends_with(';') || is_whole(file, start, &code, next)
        };
        if whole && ends && !named.contains(&first) && start.starts_with(char::is_alphabetic) {
            let gone = if python { "pass" } else { "" };
            let change = returned(file, &code).unwrap_or((indent, line.len(), gone.into()));
            // An assertion never fails in code that is right, and nobody sees that a name was given up.
            let quiet = python && ["assert", "del"].contains(&first) || only_tells(start);
            // Nobody has to prove what only tells a person something.
            if quiet { found.push(change) } else { sure.insert(0, change) }
        }
        found.retain(|c| !sure.contains(c));
        let strong = sure.len();
        for (k, (from, to, new)) in sure.into_iter().chain(found).enumerate() {
            let new = format!("{}{new}{}", &line[..from], &line[to..]);
            all.push((
                k,
                Mutant { line: i + 1, old: line.into(), new, strong: k < strong, mark: comment(file) },
            ));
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
        let says = |file: &str, text: &str, line: usize| -> Vec<(String, bool)> {
            mutants(file, text, &BTreeSet::from([line]), 9).iter().map(|m| (m.says(), m.strong)).collect()
        };
        let gone = ("is gone".to_string(), true);
        // Without `;`, a line that goes on is not whole.
        assert_eq!(says("a.js", "{\n  return f(a)\n}", 2), std::slice::from_ref(&gone));
        assert_eq!(says("a.go", "a.b(c)\n", 1), std::slice::from_ref(&gone));
        assert!(says("a.js", "  f(a)\n    .then(b)", 1).is_empty());
        assert!(says("a.js", "  a = b +\n    c", 1).is_empty());
        assert!(says("a.jsx", "  Hello world\n", 1).is_empty());
        // Errors that are thrown away, decorators, choices and lone numbers.
        let throws = ("throws the error on".to_string(), true);
        assert_eq!(says("a.py", "try:\n  f()\nexcept E:\n  pass", 4), std::slice::from_ref(&throws));
        assert!(says("a.py", "class E:\n  pass", 2).is_empty());
        assert_eq!(says("a.js", "try { f() } catch (e) {}", 1), std::slice::from_ref(&throws));
        assert_eq!(says("a.js", "} catch (e) {\n}", 1), [throws]);
        assert_eq!(says("a.py", "@login_required\ndef f():", 1), std::slice::from_ref(&gone));
        assert_eq!(says("a.py", "@functools.cache\ndef f():", 1), [("is gone".to_string(), false)]);
        let all = mutants("a.js", "const a = b > 1 ? 2 : 3;", &BTreeSet::from([1]), 9);
        let new: Vec<_> = all.iter().filter(|m| m.strong).map(|m| m.new.as_str()).collect();
        assert_eq!(new, ["const a = true ? 2 : 3;", "const a = false ? 2 : 3;"]);
        assert!(
            says("a.py", "a = 2 if b else 3", 1).contains(&("becomes `a = 2 if False else 3`".into(), true))
        );
        assert!(says("a.py", "LIMIT = 10", 1).contains(&("becomes `LIMIT = 21`".into(), true)));
        // A last `return False`, and a table.
        let strong = |file: &str, text: &str, line: usize| -> Vec<String> {
            says(file, text, line).into_iter().filter(|(_, strong)| *strong).map(|(s, _)| s).collect()
        };
        assert_eq!(strong("a.py", "  return a < b", 1), ["is gone"]);
        assert_eq!(strong("a.py", "if a > most:\n  most = a", 1), ["does the opposite"]);
        assert_eq!(strong("a.py", "  return False", 1), ["becomes `return True`"]);
        assert_eq!(strong("a.js", "  return null;", 1), ["becomes `return 1;`"]);
        assert_eq!(strong("a.rs", "  return false;", 1), ["becomes `return true;`"]);
        assert_eq!(strong("a.py", "  \"d\": 86400,", 1), ["becomes `\"d\": 172801,`"]);
        assert!(strong("a.yaml", "  port: 80", 1).is_empty());
        assert!(says("a.py", "a = b // c", 1).contains(&("becomes `a = -(-b // c)`".into(), false)));
        assert!(
            says("a.js", "a = Math.floor(b / 2)", 1)
                .contains(&("becomes `a = Math.ceil(b / 2)`".into(), false))
        );
        // What nobody can see, or only starts something, is at most a note.
        for line in ["assert a", "del a", "if __name__ == \"__main__\":", "errors : list[int]"] {
            assert!(!says("a.py", line, 1).iter().any(|(_, strong)| *strong), "{line}");
        }
        assert_eq!(says("a.py", "i = 0", 1).iter().filter(|(_, strong)| *strong).count(), 1);
        // What the line was stays as a comment.
        let all = mutants("a.js", "  go(1);\n", &BTreeSet::from([1]), 1);
        assert_eq!(all[0].apply("  go(1);\n").trim(), "// go(1);");
        for (line, tells) in [
            ("self.log.info(a)", true),
            ("log::info!(a)", true),
            ("print(a)", true),
            ("audit.log(a)", false),
            ("f(log)", false),
        ] {
            assert_eq!(only_tells(line), tells, "{line}");
        }
        let rust =
            "fn f() {\n    g();\n}\n\n#[cfg(test)]\nmod tests {\n    fn a() {\n        g();\n    }\n}\n";
        assert_eq!(own_tests("a.rs", rust), Some(5));
        assert_eq!(mutants("a.rs", rust, &(1..11).collect(), 9).len(), 1);
        let page = "<p>on time = 1</p>\n<script>\nf()\n</script>\n<b onclick=\"f()\">a</b>\n<p>b</p>\n";
        let code: Vec<_> = (1..7).filter(|l| runs(page, &BTreeSet::from([*l]))).collect();
        assert_eq!(code, [2, 3, 4, 5]);
        assert_eq!(first("a.rs", "if let Some(a) = b {"), None);
        assert_eq!(first("a.py", "print(a)"), Some(("pass".into(), false)));
    }
}
