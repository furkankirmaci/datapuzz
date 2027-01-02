//! Inputs that often show a mistake. A proof can look at every line and still never try them, so datapuzz asks for them.

use std::collections::{BTreeMap, BTreeSet};

use crate::danger::{dangers, has};
use crate::mutate::{bare, is_script};

/// A line of code that often is wrong for one kind of input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    /// Counted from 1.
    pub line: usize,
    kind: Kind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    // Almost always wrong, see `danger.rs`.
    Built,
    Page,
    Host,
    /// Nothing that a proof tries can show that it is right.
    Wrong(&'static str),
    // Only asked if the rules say so.
    Query,
    Path,
    Start,
    Fails,
    Sort,
    Shared,
    Empty,
    Whole,
    Number,
    Owner,
    Fields,
    Break,
    Marks,
    Ending,
    Date,
    Half,
    Away,
    Many,
}

impl Question {
    /// Whether a proof does this already, so that nobody has to say it.
    pub fn seen(&self, test: &str) -> bool {
        matches!(self.kind, Kind::Many | Kind::Empty) && self.fits(test)
    }

    /// Whether the code is wrong almost every time, so that this is told even if nobody turned questions on.
    pub fn sure(&self) -> bool {
        matches!(self.kind, Kind::Built | Kind::Page | Kind::Host | Kind::Wrong(_))
    }

    /// Whether an input can show that the code is right all the same.
    pub fn takes_input(&self) -> bool {
        !matches!(self.kind, Kind::Wrong(_))
    }

    /// What is wrong, for code that is wrong almost every time.
    pub fn danger(&self) -> &'static str {
        match self.kind {
            Kind::Built => {
                "puts a value into a query as text, so a quote in it changes the query. Give it as a parameter"
            }
            Kind::Page => "puts a value into a page as it is, so `<script>` in it runs. Escape it",
            Kind::Host => {
                "also trusts a name that only ends or looks the same, such as `evilexample.com` for `example.com`"
            }
            Kind::Wrong(what) => what,
            _ => "",
        }
    }

    /// What to try.
    pub fn ask(&self) -> &'static str {
        match self.kind {
            Kind::Built | Kind::Query => "a value with a quote in it, such as `x' or '1'='1`",
            Kind::Path => "a name with `..` in it",
            Kind::Start => "a value that only starts the same, such as `ab` for `a`",
            Kind::Fails => "a call that fails, also with an error that the code does not expect",
            Kind::Sort => "numbers of different length, such as 9 and 10",
            Kind::Shared => "two calls one after the other without this argument",
            Kind::Page => "a value with `<b>` in it",
            Kind::Host => "a name that only ends the same, such as `evilexample.com`",
            Kind::Empty => "something empty",
            Kind::Whole => "a text with more before and after what fits, also with a line break at its end",
            Kind::Number => "text that is only partly a number, such as `3x`, `1.5` or `-1`",
            Kind::Owner => "what belongs to somebody else",
            Kind::Fields => "a field that nobody thought of, such as `reset_token`",
            Kind::Break => "a value with a line break in it, such as `a\\r\\nb`",
            Kind::Marks => "a value with each of `&`, `<`, `>`, `\"` and `'`",
            Kind::Ending => "a name with two endings, such as `a.png.exe`, and one without any",
            Kind::Date => "29 February, the last day of a month, and another time zone",
            Kind::Away => "an address of another place, such as `//example.com`",
            Kind::Half => "a call that fails after the first half is done",
            Kind::Many => {
                "inputs that nobody thought of: loop over all small or some hundred random ones, and compare with a \
                           second, simpler way to the answer"
            }
            _ => "",
        }
    }

    /// Whether an input can be what was asked for, as far as its text tells.
    pub fn fits(&self, input: &str) -> bool {
        let low = input.to_ascii_lowercase();
        match self.kind {
            // Inside a value, and not around it.
            Kind::Built | Kind::Query => {
                let all: Vec<char> = input.chars().collect();
                all.windows(3).any(|w| {
                    w[1] == '\'' && w[0].is_alphanumeric() && (w[2].is_alphanumeric() || " ;".contains(w[2]))
                })
            }
            Kind::Path => input.contains(".."),
            Kind::Page => input.contains('<'),
            Kind::Empty => ["[]", "\"\"", "''", "{}", "set()", "new Map()"].iter().any(|w| input.contains(w)),
            Kind::Whole => input.contains("\\n"),
            Kind::Away => input.contains("//"),
            Kind::Number => {
                let all: Vec<char> = input.chars().collect();
                all.windows(2).any(|w| {
                    w[0].is_ascii_digit() && (w[1].is_alphabetic() || w[1] == '.')
                        || w[0] == '-' && w[1].is_ascii_digit()
                })
            }
            // In the middle, and not at the end, where it can be right.
            Kind::Break => input.split(['\n']).any(|l| {
                ["\\n", "\\r"].iter().any(|w| {
                    l.match_indices(w).any(|(i, _)| {
                        let rest = l[i..]
                            .trim_start_matches("\\n")
                            .trim_start_matches("\\r")
                            .trim_start_matches("\\n");
                        rest.starts_with(|c: char| c.is_alphanumeric())
                    })
                })
            }),
            Kind::Marks => has(input, &["\\\"", "'\"", "\"'", "\\'"]) && input.contains(['<', '>', '&']),
            Kind::Ending => input
                .split(|c: char| !c.is_alphanumeric() && c != '.')
                .any(|w| w.split('.').count() > 2 && w.split('.').all(|p| !p.is_empty())),
            Kind::Date => ["29", "30", "31"].iter().any(|w| input.contains(w)),
            Kind::Fails | Kind::Half => {
                ["raise", "throw", "reject", "err", "exception", "fail", "panic", "404", "500"]
                    .iter()
                    .any(|w| low.contains(w))
            }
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
            _ => !input.trim().is_empty(),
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
pub(crate) fn inside<'a>(code: &'a str, word: &str) -> Option<&'a str> {
    let rest = &code[code.find(word)? + word.len()..];
    let mut depth = 1;
    let end = rest.find(|c| {
        depth += i32::from(c == '(') - i32::from(c == ')');
        depth == 0
    });
    Some(&rest[..end.unwrap_or(rest.len())])
}

/// Whether an argument is no plain text. In `code`, text is `\0`.
pub(crate) fn varies(argument: &str) -> bool {
    argument.trim().starts_with(|c: char| c.is_alphabetic() || c == '_')
}

/// The function around a line, by how deep its lines are. Without one, only the line.
fn around<'a, 'b>(all: &'b [&'a str], at: usize) -> &'b [&'a str] {
    let deep = |l: &str| l.len() - l.trim_start().len();
    let starts = |l: &str| {
        let l = l.trim_start();
        l.starts_with("def ") || l.starts_with("async def ") || has(l, &["function ", "function(", "=> {"])
    };
    let own = starts(all[at]);
    let head = (0..=at).rev().find(|i| starts(all[*i]) && (own || deep(all[*i]) < deep(all[at])));
    let Some(head) = head else { return &all[at..=at] };
    let body =
        all[head + 1..].iter().take_while(|l| l.trim().is_empty() || deep(l) > deep(all[head])).count();
    &all[head..(head + 1 + body).max(at + 1)]
}

/// How many lines of the function come before this one, with it.
fn whole_start(all: &[&str], at: usize, whole: &[&str]) -> usize {
    (0..=at).rev().find(|i| std::ptr::eq(&raw const all[*i], whole.as_ptr())).map_or(1, |i| at - i + 1)
}

/// Kinds that need a look at the whole function.
fn more_kinds(line: &str, code: &str, whole: &[&str], python: bool, script: bool) -> Vec<Kind> {
    if !python && !script {
        return Vec::new();
    }
    let mut out = Vec::new();
    let head = whole.first().copied().unwrap_or_default().to_ascii_lowercase();
    let one = |w: &str| inside(code, w).is_some_and(|a| varies(a) && !a.contains(','));
    let some = |w: &str| {
        code.match_indices(w).any(|(i, _)| {
            code[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_' || c == ')')
                && varies(code[..i].rsplit([' ', '(']).next().unwrap_or_default())
        })
    };
    let first = python && (one("max(") || one("min(")) && !code.contains("default=")
        || has(code, &[" / len(", "Math.max(...", "Math.min(..."])
        || script && code.contains(" / ") && code.contains(".length")
        || some("[0]")
        || some("[-1]")
        || script
            && inside(code, ".reduce(")
                .is_some_and(|a| !a.contains("}, ") && !a.contains("), ") && a.matches(',').count() < 2);
    if first {
        out.push(Kind::Empty);
    }
    let decides = has(code, &["return ", "if "]);
    if decides && (python && has(code, &["re.match(", "re.search("]) || script && code.contains(".test(")) {
        out.push(Kind::Whole);
    }
    if script && has(code, &["parseInt(", "parseFloat(", "Number("]) {
        out.push(Kind::Number);
    }
    let args = head.split_once('(').map_or(head.as_str(), |(_, a)| a);
    let people =
        ["user", "owner", "actor", "viewer", "member", "customer", "current_user", "userid", "user_id"];
    let person = args.split(|c: char| !c.is_alphanumeric() && c != '_').any(|w| people.contains(&w));
    let takes =
        has(code, &["del ", "delete ", ".delete(", ".remove(", ".pop(", ".get(", "update(", ".find("]);
    if person && takes && args.contains(',') {
        out.push(Kind::Owner);
    }
    let hidden = ["password", "secret", "token"];
    if has(line, &["!= \"", "!= '", "!== '", "!== \"", "delete ", "pop(", "not in "])
        && has(&line.to_ascii_lowercase(), &hidden)
    {
        out.push(Kind::Fields);
    }
    if has(line, &["setHeader(", "headers["])
        || line.contains(": {") && line.contains("\\n") && line.contains(['"', '\''])
    {
        out.push(Kind::Break);
    }
    if has(line, &["&amp;", "&lt;", "&quot;"]) || line.contains(".replace(/") && line.contains('<') {
        out.push(Kind::Marks);
    }
    let ends = has(
        line,
        &["split('.')", "split(\".\")", "splitext(", "extname(", ".suffix", "rsplit(\".\"", "rsplit('.'"],
    );
    if ends {
        out.push(Kind::Ending);
    }
    if has(
        code,
        &[
            "strptime(",
            "fromisoformat(",
            "timedelta(",
            "relativedelta(",
            "setMonth(",
            "getMonth(",
            "setDate(",
            "getTimezoneOffset(",
            ".replace(month",
            ".replace(day",
            ".replace(year",
            "setFullYear(",
        ],
    ) {
        out.push(Kind::Date);
    }
    let moved = |sign: &str| {
        whole.iter().filter(|l| l.split_once(sign).is_some_and(|(to, _)| to.contains(['[', '.']))).count()
    };
    if [" -= ", " += "].iter().any(|s| code.split_once(s).is_some_and(|(to, _)| to.contains(['[', '.'])))
        && moved(" -= ") > 0
        && moved(" += ") > 0
    {
        out.push(Kind::Half);
    }
    let roles = ["role", "permission", "scope", "email", "type", "group", "plan"];
    let part = code
        .split_once(".includes(")
        .is_some_and(|(b, _)| roles.iter().any(|w| b.to_ascii_lowercase().ends_with(w)) && one(".includes("));
    let to = ["next", "to", "url", "redirect", "target", "path", "href", "return_to", "link"];
    let place = line
        .split_once(".startsWith('/')")
        .or_else(|| line.split_once(".startswith(\"/\")"))
        .is_some_and(|(b, _)| {
            to.contains(&b.rsplit(|c: char| !c.is_alphanumeric() && c != '_').next().unwrap_or_default())
        });
    if part {
        out.push(Kind::Start);
    }
    if place {
        out.push(Kind::Away);
    }
    out
}

fn kinds(file: &str, line: &str, code: &str, whole: &[&str], paths: bool) -> Vec<Kind> {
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
    out.extend(more_kinds(line, code, whole, python, script));
    let asks = ["requests.get(", "requests.post(", "urlopen("].iter().any(|w| code.contains(w));
    let catches = asks || python && start.starts_with("except") || script && code.contains("catch");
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

/// What to ask about these lines. What is almost always wrong is told for each line, and each other kind only once for a file, at
/// the first line that has it.
pub fn questions(file: &str, text: &str, lines: &BTreeSet<usize>) -> Vec<Question> {
    let paths = file.ends_with(".py") && text.contains("pathlib");
    let python = file.ends_with(".py");
    let (mut found, mut sure) = (BTreeMap::new(), Vec::new());
    let (mut doc, mut with_values) = (false, false);
    let all: Vec<&str> = text.lines().collect();
    for (i, &line) in all.iter().enumerate() {
        let marks = line.matches("\"\"\"").count() + line.matches("'''").count();
        let was = doc;
        doc ^= marks % 2 == 1;
        if doc && !was {
            with_values = has(line, &["f\"\"\"", "f'''"]);
        }
        let start = line.trim_start();
        let remark = ["#", "//", "/*", "* ", "--"].iter().any(|c| start.starts_with(c));
        if was && !with_values || remark || !lines.contains(&(i + 1)) {
            continue;
        }
        let (code, whole) = (bare(line, python), around(&all, i));
        let above = all[..i + 1 - whole_start(&all, i, whole)]
            .iter()
            .rev()
            .take_while(|l| l.trim_start().starts_with('@'));
        let above = above.copied().collect::<Vec<_>>().join("\n");
        let wrong = dangers(file, line, &code, whole, &above, text, was);
        sure.extend(wrong.into_iter().map(|kind| Question { line: i + 1, kind }));
        if was {
            continue;
        }
        for kind in kinds(file, line, &code, whole, paths) {
            found.entry(kind).or_insert(i + 1);
        }
    }
    if let Some(line) = computes(file, text, lines) {
        found.insert(Kind::Many, line);
    }
    if sure.iter().any(|q| q.kind == Kind::Built) {
        found.remove(&Kind::Query);
    }
    let mut all: Vec<_> = found.into_iter().map(|(kind, line)| Question { line, kind }).chain(sure).collect();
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
            ("a.py", "p = os.path.join(root, name)", Kind::Path),
            ("a.js", "const p = path.join(root, name)", Kind::Path),
            ("a.py", "return ip.startswith(net)", Kind::Start),
            ("a.py", "except OSError:", Kind::Fails),
            ("a.js", "  await db.put(a)", Kind::Fails),
            ("a.js", "const f = async (db) => {", Kind::Fails),
            ("a.js", "a.sort()", Kind::Sort),
            ("a.py", "def f(a, b=[]):", Kind::Shared),
            ("a.py", "return sum(a) / len(a)", Kind::Empty),
            ("a.py", "return rows[0]", Kind::Empty),
            ("a.js", "return Math.max(...list)", Kind::Empty),
            ("a.js", "return list.reduce((a, b) => a + b)", Kind::Empty),
            ("a.py", "return re.match(\"[a-z]+\", name)", Kind::Whole),
            ("a.js", "const n = parseInt(text, 10)", Kind::Number),
            ("a.py", "def drop(user, notes, key): del notes[key]", Kind::Owner),
            ("a.py", "return {k: v for k, v in a.items() if k != \"password\"}", Kind::Fields),
            ("a.js", "answer.setHeader('X-Name', name)", Kind::Break),
            ("a.js", "const marks = { '<': '&lt;' }", Kind::Marks),
            ("a.js", "const end = name.split('.')[1]", Kind::Ending),
            ("a.py", "return day + timedelta(days=30)", Kind::Date),
            ("a.js", "return user.role.includes(role)", Kind::Start),
            ("a.js", "return next.startsWith('/')", Kind::Away),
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
            ("a.py", "return max(a, b)"),
            ("a.js", "return list.reduce((a, b) => a + b, 0)"),
            ("a.js", "if (name == 'x') return [0]"),
            ("a.py", "for a in [0]:"),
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
        assert!(fits(Kind::Break, "a\\r\\nb") && !fits(Kind::Break, "a\\r\\n"));
        assert!(fits(Kind::Ending, "a.png.exe") && !fits(Kind::Ending, "a.png ../b.js"));
        assert!(fits(Kind::Number, "3x") && !fits(Kind::Number, "3"));
        assert!(fits(Kind::Empty, "f([])") && !fits(Kind::Empty, "f()"));
        assert!(fits(Kind::Sort, "[10, 9]") && !fits(Kind::Sort, "[3, 1]"));
        assert!(fits(Kind::Fails, "throw new Error('x')") && !fits(Kind::Fails, "1"));
    }
}
