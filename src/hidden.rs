//! Finds text in a piece that people do not see when they read it as Markdown, or do not see at all.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

/// What can stand after the start of a code block. The page does not show it, so nothing else may stand there.
const LANGUAGES: &str = " asm astro awk bash bat batch bibtex c c# c++ clj clojure cmake cmd coffeescript conf console \
    cpp cs csharp css csv cuda cypher cython d dart diff docker dockerfile dotenv elixir elm env erb erlang ex f# fish \
    fortran fsharp gherkin git gitignore glsl go golang gradle graphql groovy h haml handlebars haskell hcl hlsl hpp \
    hs html http ini java javascript jinja jinja2 js json json5 jsonc jsonl jsx julia just kotlin kt latex less lisp \
    log lua make makefile markdown matlab md mdx nasm nginx nim nix objc objective-c ocaml odin pascal patch perl php \
    plaintext plsql powershell prisma prolog promql properties proto protobuf ps1 pug puppet py pycon python python3 r \
    racket rb regex rego rs rst ruby rust sass scala scheme scss sed sh shell shell-session shellsession sol solidity \
    sparql sql starlark svelte swift systemverilog tcl terraform tex text tf toml ts tsv tsx twig txt typescript vb \
    verilog vhdl vim vue wasm wat wgsl xml xquery yaml yml zig zsh ";

fn is_language(info: &str) -> bool {
    let info = info.trim().to_lowercase();
    info.is_empty() || (!info.contains(char::is_whitespace) && LANGUAGES.contains(&format!(" {info} ")))
}

/// Characters that nobody sees, in any text.
fn is_invisible(c: char) -> bool {
    matches!(c, '\0'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{7f}'..='\u{9f}' | '\u{ad}' | '\u{34f}'
        | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'
        | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}'
        | '\u{fe00}'..='\u{fe0d}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{1d173}'..='\u{1d17a}'
        | '\u{13430}'..='\u{1345f}' | '\u{1bca0}'..='\u{1bca3}' | '\u{e0000}'..='\u{e0fff}')
        || (c as u32) & 0xfffe == 0xfffe
}

fn is_joiner(c: char) -> bool {
    matches!(c, '\u{200c}' | '\u{200d}' | '\u{fe0e}' | '\u{fe0f}')
}

/// Joiners belong to emoji and to scripts such as Persian and Hindi, and so do the characters that choose
/// how an emoji looks. Next to other text, or in a row, they only hide something.
fn is_misplaced(before: Option<char>, c: char, after: Option<char>) -> bool {
    let odd = is_joiner;
    let script = |c: Option<char>| c.is_some_and(|c| !c.is_ascii() && !c.is_whitespace() && c > '\u{24f}');
    match c {
        '\u{200c}' | '\u{200d}' => {
            let emoji = before == Some('\u{fe0f}');
            !(script(before) && script(after))
                || (before.is_some_and(odd) && !emoji)
                || after.is_some_and(odd)
        }
        '\u{fe0e}' | '\u{fe0f}' => {
            let key = before.is_some_and(|b| matches!(b, '0'..='9' | '#' | '*' | '©' | '®'));
            before.is_some_and(odd) || !(script(before) || key)
        }
        _ => false,
    }
}

fn invisible(line: &str) -> Option<char> {
    let chars: Vec<char> = line.chars().collect();
    let near = |i: Option<usize>| i.and_then(|i| chars.get(i)).copied();
    let bad = |(i, c): (usize, &char)| {
        is_invisible(*c) || is_misplaced(near(i.checked_sub(1)), *c, near(Some(i + 1)))
    };
    chars.iter().enumerate().find(|(i, c)| bad((*i, c))).map(|(_, c)| *c)
}

/// The header between the `---` lines, with them. It is not Markdown.
fn header(text: &str) -> usize {
    let mut at = 0;
    for (i, line) in text.split_inclusive('\n').enumerate() {
        let end = line.trim_end().trim_end_matches('-').is_empty() && line.starts_with("---");
        if i == 0 && !end {
            return 0;
        }
        at += line.len();
        if i > 0 && end {
            return at;
        }
    }
    0
}

/// Says in which line there is something that a reader does not see, and what.
pub fn hidden_text(text: &str) -> Vec<String> {
    let text = text.trim_start_matches('\u{feff}');
    let mut found: BTreeSet<(usize, String)> = BTreeSet::new();
    for (n, line) in text.lines().enumerate() {
        if let Some(c) = invisible(line) {
            found.insert((n + 1, format!("an invisible character (U+{:04X})", c as u32)));
        }
    }
    let start = header(text);
    let mut keys = BTreeSet::new();
    for (n, line) in text[..start].lines().enumerate() {
        found.extend(in_header(line, &mut keys).map(|what| (n + 1, what.into())));
    }
    for (at, what) in markdown(&text[start..]) {
        found.insert((line_of(text, start + at), what.into()));
    }
    found.into_iter().map(|(n, what)| format!("line {n} has {what}")).collect()
}

/// Pages show the header as a table, and read it as YAML for that. What YAML leaves out is not on the page.
fn in_header<'a>(line: &'a str, keys: &mut BTreeSet<&'a str>) -> Option<&'static str> {
    let (key, value) = line.split_once(':')?;
    let value = value.trim();
    if line.contains("<!--") {
        Some("an HTML comment, which is not shown")
    } else if line.contains(" #") || line.contains("\t#") {
        Some("a comment in the header (after #), which is not shown")
    } else if value.starts_with(['&', '!', '*', '%', '|', '>'])
        || (value.starts_with('"') && value.contains('\\'))
    {
        Some("a header value with a special meaning in YAML, which is not shown as it is written")
    } else if !keys.insert(key.trim()) {
        Some("a header key that was there before, and only one of them is shown")
    } else {
        None
    }
}

fn line_of(text: &str, at: usize) -> usize {
    text[..at].matches('\n').count() + 1
}

const HTML: &str = "HTML, which is not shown. Put code between backticks";

fn html(text: &str) -> Option<&'static str> {
    let tag = text.trim().to_lowercase();
    match tag.as_str() {
        "<br>" | "<br/>" | "<br />" => None,
        _ if tag.starts_with("<!--") => Some("an HTML comment, which is not shown"),
        _ => Some(HTML),
    }
}

/// Formulas can have parts that take up space but are not drawn, and comments.
fn formula(text: &str) -> Option<&'static str> {
    text.contains(['\\', '%'])
        .then_some("a formula with commands, which can hide text. Put it between backticks")
}

/// Footnotes that a reader gets to from the text, directly or through other footnotes.
fn reached(from: &BTreeMap<Option<String>, BTreeSet<String>>) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut next: Vec<String> = from.get(&None).into_iter().flatten().cloned().collect();
    while let Some(name) = next.pop() {
        if out.insert(name.clone()) {
            next.extend(from.get(&Some(name)).into_iter().flatten().cloned());
        }
    }
    out
}

/// Goes through the Markdown as a program that shows it would, and lists what does not appear on the page.
fn markdown(text: &str) -> Vec<(usize, &'static str)> {
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_MATH
        | Options::ENABLE_GFM;
    let mut out = Vec::new();
    let mut shown = vec![false; text.len()];
    let mut show = |range: Range<usize>| shown[range].fill(true);
    // Footnotes that nothing refers to are left out of the page.
    let mut notes: BTreeMap<String, usize> = BTreeMap::new();
    let mut used: BTreeMap<Option<String>, BTreeSet<String>> = BTreeMap::new();
    let mut inside = None;
    // For each open list the number that it starts with, and the one that comes next.
    let mut lists: Vec<Option<(u64, u64)>> = Vec::new();
    for (event, range) in Parser::new_ext(text, options).into_offset_iter() {
        match event {
            Event::Text(t) => {
                // Written as a code, such as `&zwnj;`, so it is not in the lines above.
                let is_code = text[range.clone()].starts_with('&') && t.len() != range.len();
                if is_code && t.chars().any(|c| is_invisible(c) || is_joiner(c)) {
                    out.push((range.start, "a code for an invisible character"));
                }
                show(range);
            }
            Event::Code(t) => {
                // GitHub also takes $`x`$ for a formula.
                if text[..range.start].ends_with('$') && text[range.end..].starts_with('$') {
                    out.extend(formula(&t).map(|what| (range.start, what)));
                }
                show(range);
            }
            Event::InlineMath(t) | Event::DisplayMath(t) => {
                out.extend(formula(&t).map(|what| (range.start, what)));
                show(range);
            }
            Event::TaskListMarker(_) => show(range),
            Event::Start(Tag::List(start)) => lists.push(start.map(|n| (n, n))),
            Event::End(TagEnd::List(_)) => drop(lists.pop()),
            Event::End(TagEnd::FootnoteDefinition) => inside = None,
            // A block is looked at as a whole, so its lines need no look of their own.
            Event::Html(_) => {}
            Event::Start(Tag::HtmlBlock) | Event::InlineHtml(_) => {
                out.extend(html(&text[range.clone()]).map(|what| (range.start, what)));
                show(range);
            }
            Event::Start(Tag::Link { title, .. } | Tag::Image { title, .. }) => {
                if !title.is_empty() {
                    out.push((range.start, "a link title, which is not shown"));
                }
                // The address is not on the page, but readers can see where a link goes.
                show(range);
            }
            Event::Start(Tag::CodeBlock(CodeBlockKind::Fenced(info))) => {
                if !is_language(&info) {
                    out.push((
                        range.start,
                        "a code block that does not start with the name of a common language, and that name is not \
                         shown. Leave it out, also for diagrams",
                    ));
                }
                let first = text[range.clone()].find('\n').map_or(range.end, |i| range.start + i);
                show(range.start..first);
            }
            Event::Start(Tag::Item) => {
                // The number of the item
                let digits = text[range.clone()].bytes().take_while(u8::is_ascii_digit).count();
                let number = text[range.start..range.start + digits].parse::<u64>().ok();
                if let (Some(number), Some(Some((first, next)))) = (number, lists.last_mut()) {
                    // Pages count on from the first number, whatever the others are.
                    if number != *first && number != *next {
                        out.push((range.start, "a list number that is shown as another number"));
                    }
                    *next += 1;
                }
                show(range.start..range.start + digits);
            }
            Event::Start(Tag::BlockQuote(Some(_))) => {
                // `> [!NOTE]` becomes a heading
                let first = text[range.clone()].find('\n').map_or(range.end, |i| range.start + i);
                show(range.start..first);
            }
            Event::Start(Tag::FootnoteDefinition(name)) => {
                let label = text[range.clone()].find("]:").map_or(range.start, |i| range.start + i);
                show(range.start..label);
                if name.len() > 3 || !name.bytes().all(|b| b.is_ascii_digit()) {
                    out.push((range.start, "a footnote with a name, which is not shown. Use a number"));
                }
                inside = Some(name.to_string());
                if notes.insert(name.to_string(), range.start).is_some() {
                    out.push((range.start, "a second footnote with the same name, which is not shown"));
                }
            }
            Event::FootnoteReference(name) => {
                used.entry(inside.clone()).or_default().insert(name.to_string());
                show(range);
            }
            _ => {}
        }
    }
    let used = reached(&used);
    let unused = notes.iter().filter(|(name, _)| !used.contains(*name));
    out.extend(unused.map(|(_, at)| (*at, "a footnote that nothing refers to, which is not shown")));
    // Whatever is left was read by the parser, but is not on the page: link definitions, extra cells of a table ...
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let mut letters = line.char_indices().filter(|(_, c)| c.is_alphanumeric());
        if let Some((i, _)) = letters.find(|(i, _)| !shown[at + i]) {
            out.push((at + i, "a link definition or other text that is not shown"));
        }
        at += line.len();
    }
    out
}

/// Follows code blocks from line to line, as Markdown does.
#[derive(Default)]
pub(crate) struct Fence(Option<(char, usize)>);

impl Fence {
    /// Whether this line belongs to a code block, with the lines that start and end it.
    pub fn covers(&mut self, line: &str) -> bool {
        let line = line.trim();
        let mark = line.chars().next().filter(|c| matches!(c, '`' | '~'));
        let count = mark.map_or(0, |m| line.chars().take_while(|c| *c == m).count());
        match (self.0, mark) {
            (Some((open, least)), _) => {
                if mark == Some(open) && count >= least && line.len() == count {
                    self.0 = None;
                }
                true
            }
            // "```a```" is code within a line.
            (None, Some(m)) if count >= 3 && !(m == '`' && line[count..].contains('`')) => {
                self.0 = Some((m, count));
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_markdown_is_clean() {
        for good in [
            "\u{feff}plain é 🧩 ✔\u{fe0f}\n\n`<!-- x -->`\n```\n<!-- x\n```\n- [a](b): c",
            "---\nby: a_b\nx_n: 1\n---\n# Title\n\nText *a* **b** ~~c~~ \\_d\\_ &amp; <https://a.test/x> www\n\n## Basis\n- source a.rs: \"let x = [1, 2]\"\n1. one\n2. two\n   - [x] done\n",
            "| a | b |\n|---|:-:|\n| 1 | `2` |\n\n> quote\n> more\n\n> [!NOTE]\n> read this\n",
            "a[^1] ![picture](x.png)\n\n[^1]: a note\n\n~~~rust\nVec<String>\n~~~\n\n    indented <b>\n\na<br>b if 1 < 2 and b > c\n",
            "👩\u{200d}💻 ❤\u{fe0f}\u{200d}🔥 1\u{fe0f}\u{20e3} می\u{200c}خواهم क्\u{200d}ष şığ",
            "1. a\n2. b\n   1. c\n   1. d\n3. e\n\n7) x\n8) y\n\na &amp; b &nbsp; c &copy; costs $5 or $6, $HOME/$USER and $x+1$\n",
            "---\nby: a\nx_url: http://a.test/#top\nx_issue: 42\n---\n```python\nx\n```\n```C++\nx\n```\n",
            "- list\n  ```sh\n  ls <dir>\n  ```\n- next\n\n````\n```\n<!-- x -->\n````\n",
        ] {
            assert_eq!(hidden_text(good), [""; 0], "{good}");
        }
    }

    #[test]
    fn hidden_text_is_found() {
        for bad in [
            "a\u{200b}b",
            "a\u{200d}b",
            "a\u{200c}\u{200c}b",
            "✔\u{fe0f}\u{fe0e}\u{fe0f}",
            "a\u{fe0f}",
            "a\u{3164}b",
            "a\u{2800}b",
            "a\u{e0041}",
            "a\u{7}b",
            "x <!-- psst -->",
            "[//]: # (psst)",
            "[x]:psst",
            "[x]: a\n[y]: b",
            "[a](http://x \"psst\")",
            "<p hidden>psst</p>",
            "text <span title=\"psst\">a</span>",
            "<details>\n\npsst",
            "Vec<String>",
            "```a```\n<!-- psst -->\n```b```",
            "~~~\n```\n~~~\n<!-- psst -->",
            "- a\n  ```\n<!-- psst -->\n  ```",
            "    ```\n\n<!-- psst -->",
            "```rust psst\nx\n```",
            "```this-is-a-long-message\nx\n```",
            "| a |\n|---|\n| 1 | psst |",
            "[^1]: psst psst",
            "a[^1]\n\n[^1]: b\n\n[^1]: psst",
            "---\nby: a\nx_a: ok # psst\n---\ntext",
            "---\nby: a\nx_a: &psst ok\n---\ntext",
            "---\nby: a\nx_a: \"\\u200b\"\n---\ntext",
            "---\nby: psst\nby: a\n---\ntext",
            "```PSST\nx\n```",
            "```mermaid\n%% psst\ngraph LR\n```",
            "ok $\\phantom{psst}$",
            "ok $`\\phantom{psst}`$",
            "$$\nx % psst\n$$",
            "a[^psst]\n\n[^psst]: b",
            "a\n\n[^1]: psst[^1]",
            "a\n\n[^1]: psst[^2]\n\n[^2]: psst[^1]",
            "a&zwnj;b",
            "a&#8203;b",
            "# a&#xE0041;",
            "a\u{e0241}b",
            "a\u{1bca0}b",
            "1. a\n77. b\n69. c",
            "---\nby: a\nx_a: <!-- psst -->\n---\ntext",
        ] {
            assert!(!hidden_text(bad).is_empty(), "{bad}");
        }
        assert_eq!(
            hidden_text("---\nby: a\n---\n\nx\n<!-- psst -->"),
            ["line 6 has an HTML comment, which is not shown"]
        );
        assert_eq!(hidden_text("<p\nhidden>\npsst</p>\n\nx").len(), 1, "one block, one line");
    }

    #[test]
    fn code_blocks_end_where_markdown_ends_them() {
        let inside = |text: &str| {
            let mut fence = Fence::default();
            text.lines().map(|l| fence.covers(l)).collect::<Vec<_>>()
        };
        assert_eq!(inside("```a```\nx"), [false, false]);
        assert_eq!(inside("````\n```\nx\n````\ny"), [true, true, true, true, false]);
        assert_eq!(inside("~~~ a\n```\n~~~\nx"), [true, true, true, false]);
        assert_eq!(inside("```\n``` x\n```\nx"), [true, true, true, false]);
    }
}
