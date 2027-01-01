//! Inputs that often show a mistake. A proof can look at every line and still never try them, so datapuzz asks for them.

use std::collections::{BTreeMap, BTreeSet};

use crate::mutate::{bare, is_script};

/// A line of code that often is wrong for one kind of input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    /// Counted from 1.
    pub line: usize,
    kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Kind {
    Query,
    Path,
    Start,
    Fails,
    Sort,
    Shared,
    Many,
}

impl Question {
    /// Whether a proof does this already, so that nobody has to say it.
    pub fn seen(&self, test: &str) -> bool {
        self.kind == Kind::Many && self.fits(test)
    }

    /// What to try.
    pub fn ask(&self) -> &'static str {
        match self.kind {
            Kind::Query => "a value with a quote in it, such as `x' or '1'='1`",
            Kind::Path => "a name with `..` in it",
            Kind::Start => "a value that only starts the same, such as `ab` for `a`",
            Kind::Fails => "a call that fails, also with an error that the code does not expect",
            Kind::Sort => "numbers of different length, such as 9 and 10",
            Kind::Shared => "two calls one after the other without this argument",
            Kind::Many => {
                "inputs that nobody thought of: loop over all small or some hundred random ones, and compare with a \
                           second, simpler way to the answer"
            }
        }
    }

    /// Whether an input can be what was asked for, as far as its text tells.
    pub fn fits(&self, input: &str) -> bool {
        let low = input.to_ascii_lowercase();
        match self.kind {
            // Inside a value, and not around it.
            Kind::Query => {
                let all: Vec<char> = input.chars().collect();
                all.windows(3).any(|w| {
                    w[1] == '\'' && w[0].is_alphanumeric() && (w[2].is_alphanumeric() || " ;".contains(w[2]))
                })
            }
            Kind::Path => input.contains(".."),
            Kind::Fails => ["raise", "throw", "reject", "err", "exception", "fail", "panic"]
                .iter()
                .any(|w| low.contains(w)),
            Kind::Sort => input
                .split(|c: char| !c.is_ascii_digit())
                .filter(|n| !n.is_empty())
                .map(str::len)
                .collect::<BTreeSet<_>>()
                .len()
                .gt(&1),
            Kind::Many => {
                let random = ["random", "hypothesis", "fast-check", "product(", "permutations("];
                random.iter().any(|w| low.contains(w))
                    || low.contains("for ") && low.contains("range(")
                    || low.contains("for (let")
            }
            Kind::Start | Kind::Shared => !input.trim().is_empty(),
        }
    }
}

/// The first changed function that computes something with a loop or by calling itself. Few people see what it does with every
/// input. What waits for something else, or writes, cannot be called so often.
fn computes(file: &str, text: &str, lines: &BTreeSet<usize>) -> Option<usize> {
    let python = file.ends_with(".py");
    if !python && !is_script(file) {
        return None;
    }
    let all: Vec<String> = text.lines().map(|l| bare(l, python)).collect();
    let deep = |l: &str| l.len() - l.trim_start().len();
    (0..all.len()).find_map(|i| {
        let start = all[i].trim_start();
        let name = if python {
            start.strip_prefix("def ")?.split('(').next()?
        } else if let Some((_, rest)) = start.split_once("function ") {
            rest.split('(').next()?
        } else {
            let (before, _) = start.split_once(" = ").filter(|(_, v)| v.contains("=>"))?;
            before.rsplit([' ', '.']).next()?
        };
        let body: Vec<&String> =
            all[i + 1..].iter().take_while(|l| l.trim().is_empty() || deep(l) > deep(&all[i])).collect();
        let changed = (i + 1..=i + 1 + body.len()).any(|n| lines.contains(&n));
        let has = |words: &[&str]| body.iter().any(|l| words.iter().any(|w| l.contains(w)));
        let again = !name.is_empty() && has(&[&format!("{name}(")]);
        let loops = has(&["for ", "while ", "for(", "while(", ".reduce(", ".map(", ".filter("]);
        // Text that is put together is no number.
        let signs = [" + ", " - ", " * ", " / ", " // ", " % ", " < ", " > ", " <= ", " >= ", " += ", " -= "];
        let number = |l: &String, w: &str| {
            l.match_indices(w).any(|(i, _)| !l[..i].ends_with('\0') && !l[i + w.len()..].starts_with('\0'))
        };
        let counts = body.iter().any(|l| signs.iter().any(|w| number(l, w)));
        let acts = all[i].contains("async ")
            || has(&["await ", "open(", "print(", "execute(", "fetch(", "try:", "try {"]);
        let whole = has(&["return ", "yield "]) && body.len() > 2;
        (changed && whole && !acts && (loops || again) && counts).then_some(i + 1)
    })
}

/// What is between the brackets that open at the end of `word`, if the line has them.
fn inside<'a>(code: &'a str, word: &str) -> Option<&'a str> {
    let rest = &code[code.find(word)? + word.len()..];
    let mut depth = 1;
    let end = rest.find(|c| {
        depth += i32::from(c == '(') - i32::from(c == ')');
        depth == 0
    });
    Some(&rest[..end.unwrap_or(rest.len())])
}

/// Whether an argument is no plain text. In `code`, text is `\0`.
fn varies(argument: &str) -> bool {
    argument.trim().starts_with(|c: char| c.is_alphabetic() || c == '_')
}

fn kinds(file: &str, line: &str, code: &str, paths: bool) -> Vec<Kind> {
    let (python, script) = (file.ends_with(".py"), is_script(file));
    let mut out = Vec::new();
    let low = line.to_ascii_lowercase();
    let query = ["select ", "insert into ", "update ", "delete from "]
        .iter()
        .any(|w| low.match_indices(w).any(|(i, _)| low[..i].ends_with(['"', '\'', '`'])));
    if query && ["?", "%s", "{", " + ", "$", "=:", "= :"].iter().any(|w| low.contains(w)) {
        out.push(Kind::Query);
    }
    let join = ["path.join(", "path.resolve("].iter().find_map(|w| inside(code, w));
    let slash = paths && code.match_indices(" / ").any(|(i, _)| varies(&code[i + 3..]));
    if slash || join.is_some_and(|all| all.split(',').skip(1).any(varies)) {
        out.push(Kind::Path);
    }
    if [".startswith(", ".startsWith("].iter().filter_map(|w| inside(code, w)).any(varies) {
        out.push(Kind::Start);
    }
    let start = code.trim_start();
    let catches = python && start.starts_with("except") || script && code.contains("catch");
    let waits = code.contains("await ") || code.contains("async ");
    if catches || (python || script) && waits {
        out.push(Kind::Fails);
    }
    if script && code.contains(".sort()") {
        out.push(Kind::Sort);
    }
    let defines = start.starts_with("def ") || start.starts_with("async def ");
    if python && defines && ["=[]", "={}", "= []", "= {}"].iter().any(|w| code.contains(w)) {
        out.push(Kind::Shared);
    }
    out
}

/// What to ask about these lines. Each kind only once for a file, at the first line that has it.
pub fn questions(file: &str, text: &str, lines: &BTreeSet<usize>) -> Vec<Question> {
    let paths = file.ends_with(".py") && text.contains("pathlib");
    let python = file.ends_with(".py");
    let (mut found, mut doc) = (BTreeMap::new(), false);
    for (i, line) in text.lines().enumerate() {
        let marks = line.matches("\"\"\"").count() + line.matches("'''").count();
        let was = doc;
        doc ^= marks % 2 == 1;
        let start = line.trim_start();
        let remark = ["#", "//", "/*", "* ", "--"].iter().any(|c| start.starts_with(c));
        if was || remark || !lines.contains(&(i + 1)) {
            continue;
        }
        for kind in kinds(file, line, &bare(line, python), paths) {
            found.entry(kind).or_insert(i + 1);
        }
    }
    if let Some(line) = computes(file, text, lines) {
        found.insert(Kind::Many, line);
    }
    let mut all: Vec<_> = found.into_iter().map(|(kind, line)| Question { line, kind }).collect();
    all.sort_by_key(|q| q.line);
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_is_asked_about_what_it_does() {
        let asks = |file: &str, line: &str| -> Vec<Kind> {
            questions(file, line, &BTreeSet::from([1])).iter().map(|q| q.kind).collect()
        };
        for (file, line, kind) in [
            ("a.py", "db.execute(\"select a from b where c = ?\", (c,))", Kind::Query),
            ("a.py", "db.execute(f\"select a from b where c = '{c}'\")", Kind::Query),
            ("a.py", "p = os.path.join(root, name)", Kind::Path),
            ("a.js", "const p = path.join(root, name)", Kind::Path),
            ("a.py", "return ip.startswith(net)", Kind::Start),
            ("a.py", "except OSError:", Kind::Fails),
            ("a.js", "  await db.put(a)", Kind::Fails),
            ("a.js", "const f = async (db) => {", Kind::Fails),
            ("a.js", "a.sort()", Kind::Sort),
            ("a.py", "def f(a, b=[]):", Kind::Shared),
        ] {
            assert_eq!(asks(file, line), [kind], "{line}");
        }
        for (file, line) in [
            ("a.py", "p = os.path.join(root, \"a\")"),
            ("a.py", "return \"%s\" % name"),
            ("a.py", "return a / b"),
            ("a.py", "return a.startswith(\"x\")"),
            ("a.py", "# except this / that"),
            ("a.py", "print(\"select one\")"),
            ("a.js", "a.sort((x, y) => x - y)"),
            ("a.py", "def f(a, b=None):"),
            ("a.py", "a.sort()"),
        ] {
            assert!(asks(file, line).is_empty(), "{line}");
        }
        // Once for a file, and a path is not divided.
        let all = questions("a.js", "await f()\nawait g()\n", &BTreeSet::from([1, 2]));
        assert_eq!(all.iter().map(|q| q.line).collect::<Vec<_>>(), [1]);
        let all = questions("a.py", "import pathlib\na = root / name\n", &BTreeSet::from([1, 2]));
        assert_eq!(all.iter().map(|q| q.kind).collect::<Vec<_>>(), [Kind::Path]);
        let sum = "def total(a):\n    n = 0\n    for b in a:\n        n += b\n    return n\n";
        let all = questions("a.py", sum, &BTreeSet::from([4]));
        assert_eq!(all, [Question { line: 1, kind: Kind::Many }]);
        assert!(all[0].seen("for a in range(9):\n  assert f(a)") && !all[0].seen("assert f(1)"));
        assert!(questions("a.py", &sum.replace("n = 0", "n = open(a)"), &(1..6).collect()).is_empty());
        let text = sum.replace("n += b", "n = n + \"x\"");
        assert!(questions("a.py", &text, &(1..6).collect()).is_empty());
        let js = "exports.f = (n) => {\n  if (n < 2) {\n    return 1\n  }\n  return n * f(n - 1)\n}\n";
        assert_eq!(questions("a.js", js, &(1..7).collect()), all);
        let fits = |kind, input| Question { line: 1, kind }.fits(input);
        assert!(fits(Kind::Path, "../x") && !fits(Kind::Path, "x"));
        assert!(fits(Kind::Query, "o'neill") && !fits(Kind::Query, "f('ann')"));
        assert!(fits(Kind::Sort, "[10, 9]") && !fits(Kind::Sort, "[3, 1]"));
        assert!(fits(Kind::Fails, "throw new Error('x')") && !fits(Kind::Fails, "1"));
    }
}
