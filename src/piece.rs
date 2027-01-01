//! One piece: a Markdown file that says what it is, why to believe it, and what it connects to.

use std::collections::BTreeMap;
use std::fmt;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::hidden::Fence;

/// Every piece is a file named `NAME.puzz.md`.
pub const EXTENSION: &str = ".puzz.md";

/// What the author wants the reader to do with a piece.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Intent {
    Task,
    Shape,
    Finding,
    Question,
    Objection,
    Review,
    Decision,
    Result,
}

impl Intent {
    /// Claims must say what they rest on and how sure the author is.
    pub fn is_claim(self) -> bool {
        matches!(self, Self::Finding | Self::Objection | Self::Decision | Self::Result)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Rel {
    BasedOn,
    Answers,
    Agrees,
    Contradicts,
    Replaces,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    pub rel: Rel,
    pub to: String,
    /// Which need of the target this answers. May be left out when there is only one.
    pub need: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Basis {
    /// Text quoted from a file. `tool` marks saved tool output.
    Quote {
        tool: bool,
        file: String,
        quote: String,
    },
    /// A command that succeeds if the claim holds.
    Test(String),
    /// A command that succeeds while a bug is there, and so no longer does once it is fixed.
    BugTest(String),
    /// A command that succeeds only if the code meets a requirement. `of` is its name, or `piece.name`.
    Proof {
        of: String,
        command: String,
    },
    Inference(String),
    Assumption(String),
}

impl Basis {
    /// The command that shows it, if there is one.
    pub fn command(&self) -> Option<&String> {
        match self {
            Basis::Test(command) | Basis::BugTest(command) | Basis::Proof { command, .. } => Some(command),
            _ => None,
        }
    }
}

impl fmt::Display for Basis {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Basis::Quote { file, quote, .. } => write!(f, "{file}: \"{quote}\""),
            Basis::Test(command) => write!(f, "test: `{command}`"),
            Basis::BugTest(command) => write!(f, "bug-test: `{command}`"),
            Basis::Proof { of, command } => write!(f, "proof {of}: `{command}`"),
            Basis::Inference(text) => f.write_str(text),
            Basis::Assumption(text) => write!(f, "assumption: {text}"),
        }
    }
}

/// A hole that another piece can fill.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Need {
    pub name: String,
    /// The shape that fits or, if there is no such shape, who is asked.
    pub from: Option<String>,
    pub ask: String,
}

/// Something that the work has to do. It is open until a command proves it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Must {
    pub name: String,
    pub what: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Number,
    Integer,
    Boolean,
    Choice,
}

/// One field that a shape asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub kind: Kind,
    pub list: bool,
    pub optional: bool,
    pub options: Vec<String>,
    pub about: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Piece {
    pub name: String,
    pub by: String,
    pub intent: Intent,
    pub shape: Option<String>,
    pub confidence: Option<String>,
    pub links: Vec<Link>,
    /// Header values of the project's own, whose keys start with `x_`.
    pub extra: BTreeMap<String, String>,
    /// Free Markdown before the first section.
    pub text: String,
    /// The `## field` sections, in order.
    pub body: Vec<(String, String)>,
    pub basis: Vec<Basis>,
    pub needs: Vec<Need>,
    pub must: Vec<Must>,
    /// Only when the intent is `shape`.
    pub fields: Vec<Field>,
}

/// Reads an intent or a relation by its name in the header.
fn word<T: DeserializeOwned>(s: &str) -> Option<T> {
    serde_json::from_value(json!(s)).ok()
}

/// Sections with a meaning of their own.
const RESERVED: [&str; 4] = ["Basis", "Needs", "Must", "Fields"];

fn is_name(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// A `## word` line starts a section. Anything longer is ordinary Markdown.
fn section_name(line: &str) -> Option<&str> {
    line.strip_prefix("## ").map(str::trim).filter(|s| is_name(s))
}

/// Joins the items of a Markdown list. Indented lines continue the item above.
fn items(text: &str) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        if let Some(item) = line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
            out.push(item.trim().into());
        } else if let (true, Some(last)) = (line.starts_with([' ', '\t']), out.last_mut()) {
            last.push(' ');
            last.push_str(line.trim());
        } else {
            return Err(format!("expected a '- ' list item, found '{}'", line.trim()));
        }
    }
    Ok(out)
}

/// Like `items`, but a line without a dash is an item too. Agents write prose here.
fn loose_items(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        match out.last_mut() {
            Some(last) if line.starts_with([' ', '\t']) => {
                last.push(' ');
                last.push_str(line.trim());
            }
            _ => out.push(line.trim().trim_start_matches(['-', '*']).trim().into()),
        }
    }
    out
}

/// The text between the first quotation mark and the last. A remark may follow it.
fn unquote(s: &str) -> Option<&str> {
    let s = s.trim();
    ['"', '`'].iter().find_map(|&q| {
        let (inner, _) = s.strip_prefix(q)?.rsplit_once(q)?;
        (!inner.trim().is_empty()).then_some(inner)
    })
}

/// A quote with its file is checked later. Everything else is the author's reasoning, in any form.
fn parse_basis(item: &str) -> Result<Basis, String> {
    let (rest, word) = ["source", "tool"]
        .iter()
        .find_map(|w| Some((item.strip_prefix(w)?.strip_prefix(' ')?, *w)))
        .unwrap_or((item, ""));
    if let Some((file, quote)) = rest.split_once(": ") {
        // A remark in parentheses may follow the file name.
        let file = file.split(" (").next().unwrap_or(file).trim().trim_matches('`');
        let is_path = !file.contains(char::is_whitespace) && file.contains(['.', '/']);
        if let (true, Some(quote)) = (word == "source" || is_path, unquote(quote)) {
            return Ok(Basis::Quote { tool: word == "tool", file: file.into(), quote: quote.into() });
        }
    }
    if word == "source" {
        return Err(format!("basis '{item}' must look like: source FILE: \"exact quote\""));
    }
    if let Some((of, text)) = item.strip_prefix("proof ").and_then(|t| t.split_once(':')) {
        let (of, text) = (of.trim(), text.trim());
        let known = of.split_once('.').map_or(is_name(of), |(piece, name)| is_name(piece) && is_name(name));
        match unquote(text).filter(|_| known && text.starts_with('`')) {
            Some(command) => return Ok(Basis::Proof { of: of.into(), command: command.into() }),
            // Otherwise it is a sentence that starts with this word.
            None if known || text.starts_with('`') => {
                return Err(format!(
                    "'{item}' must look like: proof NAME: `COMMAND`, on one line, with one name from '## Must'"
                ));
            }
            None => {}
        }
    }
    for kind in ["test", "bug-test"] {
        let text = item.strip_prefix(kind).and_then(|t| t.strip_prefix(':')).map(str::trim);
        // It would be taken for a sentence, and nobody would notice that the test never runs.
        if text.is_some_and(|t| t.starts_with('`') && unquote(t).is_none()) {
            return Err(format!("'{item}': put the whole command on one line, as in {kind}: `COMMAND`"));
        }
    }
    Ok(match item.split_once(':') {
        // Without quotation marks it is a sentence about a test.
        Some(("test", text)) if unquote(text).is_some() => {
            Basis::Test(unquote(text).unwrap_or_default().into())
        }
        Some(("bug-test", text)) if unquote(text).is_some() => {
            Basis::BugTest(unquote(text).unwrap_or_default().into())
        }
        Some(("assumption", text)) => Basis::Assumption(text.trim().into()),
        Some(("inference", text)) => Basis::Inference(text.trim().into()),
        _ => Basis::Inference(item.into()),
    })
}

/// Splits `name (inside): text`. The part in parentheses is optional.
fn named(item: &str) -> Option<(&str, Option<&str>, &str)> {
    let (head, text) = match (item.find('('), item.find(':')) {
        (Some(open), Some(colon)) if open < colon => {
            let close = item.find("):")?;
            (&item[..=close], &item[close + 2..])
        }
        _ => item.split_once(':')?,
    };
    let (name, inside) = match head.split_once('(') {
        Some((name, rest)) => (name, Some(rest.strip_suffix(')')?.trim())),
        None => (head, None),
    };
    let name = name.trim();
    is_name(name).then_some((name, inside, text.trim()))
}

fn parse_need(item: &str) -> Result<Need, String> {
    if let Some((name, from, ask)) = named(item).filter(|(_, _, ask)| !ask.is_empty()) {
        return Ok(Need { name: name.into(), from: from.map(Into::into), ask: ask.into() });
    }
    // `agent or agent: what` has no name of its own, so it gets one.
    match item.split_once(": ") {
        Some((who, ask)) if who.contains(|c: char| c.is_ascii_alphanumeric()) => {
            let words = who.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty());
            let name = words.collect::<Vec<_>>().join("-");
            Ok(Need { name, from: Some(who.trim().into()), ask: ask.trim().into() })
        }
        _ => Err(format!("need '{item}' must look like: name: what you need, or name (who): what you need")),
    }
}

fn parse_must(item: &str) -> Result<Must, String> {
    match named(item).filter(|(_, inside, what)| inside.is_none() && !what.is_empty()) {
        Some((name, _, what)) => Ok(Must { name: name.into(), what: what.into() }),
        None => Err(format!("'{item}' in '## Must' must look like: short-name: what the work has to do")),
    }
}

fn parse_field(item: &str) -> Result<Field, String> {
    let bad = || {
        format!(
            "field '{item}' must look like: name (text): meaning. Types: text, number, integer, \
             boolean, choice: a | b. Add 'list' or ', optional' after the type"
        )
    };
    let (name, inside, about) = named(item).ok_or_else(bad)?;
    let inside = inside.unwrap_or("text");
    let (kind, optional) = match inside.strip_suffix("optional") {
        Some(rest) => (rest.trim_end().strip_suffix(',').ok_or_else(bad)?.trim(), true),
        None => (inside, false),
    };
    let (kind, options) = match kind.strip_prefix("choice:") {
        Some(options) => ("choice", options.split('|').map(|o| o.trim().into()).collect()),
        None => (kind, Vec::new()),
    };
    let (kind, list) = match kind.strip_suffix(" list") {
        Some(kind) => (kind, true),
        None => (kind, false),
    };
    let kind = match kind {
        "text" => Kind::Text,
        "number" => Kind::Number,
        "integer" => Kind::Integer,
        "boolean" => Kind::Boolean,
        "choice" if options.len() > 1 && !options.contains(&String::new()) => Kind::Choice,
        _ => return Err(bad()),
    };
    if name.chars().any(|c| c.is_ascii_uppercase()) {
        return Err(format!("field '{name}' must be lower case"));
    }
    Ok(Field { name: name.into(), kind, list, optional, options, about: about.into() })
}

impl Field {
    /// Turns the text of a section into a JSON value.
    pub fn read(&self, text: &str) -> Result<Value, String> {
        let one = |text: &str| -> Option<Value> {
            match self.kind {
                Kind::Text => Some(json!(text)),
                Kind::Number => text.parse::<f64>().ok().filter(|n| n.is_finite()).map(|n| json!(n)),
                Kind::Integer => text.parse::<i64>().ok().map(|n| json!(n)),
                Kind::Boolean => text.parse::<bool>().ok().map(|b| json!(b)),
                Kind::Choice => self.options.iter().any(|o| o == text).then(|| json!(text)),
            }
        };
        let bad = |text: &str| {
            let wanted = match self.kind {
                Kind::Choice => format!("one of {}", self.options.join(", ")),
                kind => format!("{kind:?}").to_lowercase(),
            };
            format!("'{}' must be {wanted}, not '{text}'", self.name)
        };
        if self.list {
            let list = items(text).map_err(|e| format!("'{}': {e}", self.name))?;
            let values: Result<Vec<_>, _> = list.iter().map(|t| one(t).ok_or_else(|| bad(t))).collect();
            return values.map(Value::Array);
        }
        one(text).ok_or_else(|| bad(text))
    }
}

impl Piece {
    /// Reads a file. All problems are reported at once, so an agent can fix them in one go.
    pub fn parse(name: &str, content: &str) -> Result<Self, Vec<String>> {
        let content = content.trim_start_matches('\u{feff}').replace("\r\n", "\n");
        let mut bad = Vec::new();
        if !is_name(name) {
            bad.push("the file name may only have letters, digits, '-' and '_'".to_string());
        }
        let Some((head, rest)) = content
            .strip_prefix("---\n")
            .and_then(|c| c.split_once("\n---").map(|(h, r)| (h, r.trim_start_matches('-'))))
        else {
            bad.push("must start with a header between two '---' lines".into());
            return Err(bad);
        };

        let (mut by, mut intent, mut shape, mut confidence) = (None, None, None, None);
        let (mut links, mut extra) = (Vec::new(), BTreeMap::new());
        for line in head.lines().filter(|l| !l.trim().is_empty()) {
            let Some((key, value)) = line.split_once(':') else {
                bad.push(format!("header line '{line}' must be 'key: value'"));
                continue;
            };
            let (key, value) = (key.trim(), value.trim());
            if value.is_empty() {
                continue;
            }
            match key {
                "by" => by = Some(value.to_string()),
                "intent" => {
                    intent = word::<Intent>(value);
                    if intent.is_none() {
                        bad.push(format!("unknown intent '{value}'"));
                    }
                }
                "shape" => shape = Some(value.to_string()),
                "confidence" => {
                    let value = value.split_whitespace().next().unwrap_or_default();
                    if !["low", "medium", "high"].contains(&value) {
                        bad.push("confidence must be low, medium or high".into());
                    }
                    confidence = Some(value.to_string());
                }
                _ if key.starts_with("x_") && is_name(key) => {
                    if extra.insert(key.to_string(), value.to_string()).is_some() {
                        bad.push(format!("header key '{key}' appears twice"));
                    }
                }
                _ => match word::<Rel>(key) {
                    None => bad.push(format!("unknown header key '{key}'. Your own keys must start with x_")),
                    Some(rel) => {
                        let list = value.trim_start_matches('[').trim_end_matches(']');
                        for to in list.split(',').map(str::trim).filter(|t| !t.is_empty()) {
                            let to = to.trim_end_matches(EXTENSION);
                            let (to, need) = match to.split_once('.') {
                                Some((to, need)) if rel == Rel::Answers => (to, Some(need.into())),
                                _ => (to, None),
                            };
                            links.push(Link { rel, to: to.into(), need });
                        }
                    }
                },
            }
        }

        let mut sections: Vec<(String, String)> = vec![(String::new(), String::new())];
        let (mut now, mut fence) = (0, Fence::default());
        for line in rest.lines() {
            let code = fence.covers(line);
            if let (false, Some(title)) = (code, section_name(line)) {
                now = match sections.iter().position(|(t, _)| t == title) {
                    Some(_) if shape.is_some() && !RESERVED.contains(&title) => {
                        bad.push(format!("section '{title}' appears twice"));
                        continue;
                    }
                    Some(old) => old,
                    None => {
                        sections.push((title.into(), String::new()));
                        sections.len() - 1
                    }
                };
                continue;
            }
            // Any other heading ends a list and goes on with the free text.
            if !code && line.starts_with("## ") && RESERVED.contains(&sections[now].0.as_str()) {
                now = 0;
            }
            // `\## word` is text that would otherwise start a section.
            let line = line.strip_prefix('\\').filter(|l| !code && l.starts_with("## ")).unwrap_or(line);
            sections[now].1.push_str(line);
            sections[now].1.push('\n');
        }
        let mut sections = sections.into_iter().map(|(t, s)| (t, s.trim().to_string()));
        let text = sections.next().map(|(_, s)| s).unwrap_or_default();
        let (mut body, mut basis, mut needs, mut must, mut fields) = (vec![], vec![], vec![], vec![], vec![]);
        for (title, text) in sections {
            let mut read = |add: &mut dyn FnMut(&str) -> Result<(), String>| {
                let list = loose_items(&text);
                let none = |i: &str| {
                    let word = i.split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or_default();
                    word.eq_ignore_ascii_case("none") && !i.starts_with("none:")
                };
                bad.extend(list.iter().filter(|i| !none(i)).filter_map(|i| add(i).err()));
            };
            match title.as_str() {
                "Basis" => read(&mut |i| parse_basis(i).map(|b| basis.push(b))),
                "Needs" => read(&mut |i| parse_need(i).map(|n| needs.push(n))),
                "Must" => read(&mut |i| parse_must(i).map(|m| must.push(m))),
                "Fields" => read(&mut |i| parse_field(i).map(|f| fields.push(f))),
                _ => body.push((title, text)),
            }
        }
        for key in [("by", by.is_none()), ("intent", intent.is_none())] {
            if key.1 && !bad.iter().any(|b| b.contains("unknown intent")) {
                bad.push(format!("the header needs '{}'", key.0));
            }
        }
        let (Some(by), Some(intent)) = (by, intent) else {
            return Err(bad);
        };
        let piece = Piece {
            name: name.into(),
            by,
            intent,
            shape,
            confidence,
            links,
            extra,
            text,
            body,
            basis,
            needs,
            must,
            fields,
        };
        bad.extend(piece.rules());
        if bad.is_empty() { Ok(piece) } else { Err(bad) }
    }

    /// What the piece says in its own words. Quotes from files are left out: whoever quotes a file does not
    /// say that they changed it.
    pub fn statements(&self) -> String {
        let mut out = vec![self.text.clone()];
        out.extend(self.extra.values().cloned());
        out.extend(self.body.iter().map(|(_, text)| text.clone()));
        out.extend(self.basis.iter().filter(|b| !matches!(b, Basis::Quote { .. })).map(ToString::to_string));
        out.extend(self.needs.iter().map(|n| n.ask.clone()));
        out.join("\n")
    }

    pub fn targets(&self, rel: Rel) -> impl Iterator<Item = &str> {
        self.links.iter().filter(move |l| l.rel == rel).map(|l| l.to.as_str())
    }

    /// The need called `name`. Without a name, the only need there is.
    pub fn need(&self, name: Option<&str>) -> Option<&Need> {
        match (name, &self.needs[..]) {
            (Some(name), needs) => needs.iter().find(|n| n.name == name),
            (None, [only]) => Some(only),
            _ => None,
        }
    }

    fn links_with(&self, rel: Rel) -> bool {
        self.targets(rel).next().is_some()
    }

    /// Rules that need nothing but the piece itself.
    fn rules(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut need = |ok: bool, text: &str| {
            if !ok {
                out.push(text.to_string());
            }
        };
        if self.intent.is_claim() {
            need(!self.basis.is_empty(), "needs a '## Basis' section: why should anyone believe this?");
            need(self.confidence.is_some(), "the header needs 'confidence'");
        }
        let guessed = self.basis.iter().all(|b| matches!(b, Basis::Assumption(_)));
        need(
            !(guessed && self.confidence.as_deref() == Some("high") && !self.basis.is_empty()),
            "confidence cannot be high when everything is assumed",
        );
        match self.intent {
            Intent::Shape => need(!self.fields.is_empty(), "a shape needs a '## Fields' section"),
            Intent::Question => need(!self.needs.is_empty(), "a question needs a '## Needs' section"),
            Intent::Objection => need(self.links_with(Rel::Contradicts), "an objection needs 'contradicts'"),
            Intent::Review => {
                need(self.links_with(Rel::Agrees), "a review needs 'agrees'. To disagree, write an objection")
            }
            Intent::Decision | Intent::Result => {
                let shown = |b: &Basis| matches!(b, Basis::Quote { .. }) || b.command().is_some();
                need(
                    self.basis.iter().any(shown) || self.links_with(Rel::BasedOn),
                    "a decision or result needs 'based_on', or a quote or test in Basis",
                );
            }
            Intent::Task | Intent::Finding => {}
        }
        need(
            self.intent == Intent::Shape || self.fields.is_empty(),
            "only a shape has a '## Fields' section",
        );
        need(self.links.iter().all(|l| l.to != self.name), "a piece cannot link to itself");
        for (i, n) in self.needs.iter().enumerate() {
            need(self.needs[..i].iter().all(|m| m.name != n.name), "two needs have the same name");
        }
        for (i, m) in self.must.iter().enumerate() {
            need(
                self.must[..i].iter().all(|o| o.name != m.name),
                "two lines in '## Must' have the same name",
            );
        }
        for (i, f) in self.fields.iter().enumerate() {
            need(self.fields[..i].iter().all(|g| g.name != f.name), "two fields have the same name");
        }
        out
    }

    /// The body as JSON, typed by its shape. Without a shape every section is text.
    pub fn typed_body(&self, shape: Option<&Piece>) -> Result<Map<String, Value>, Vec<String>> {
        let mut out = Map::new();
        let Some(shape) = shape else {
            for (name, text) in &self.body {
                out.insert(name.clone(), json!(text));
            }
            return Ok(out);
        };
        let mut bad = Vec::new();
        for (name, text) in &self.body {
            match shape.fields.iter().find(|f| &f.name == name) {
                None => bad.push(format!("{} has no field '{name}'", shape.name)),
                Some(_) if text.is_empty() => {}
                Some(field) => match field.read(text) {
                    Ok(value) => drop(out.insert(name.clone(), value)),
                    Err(e) => bad.push(e),
                },
            }
        }
        for f in &shape.fields {
            let given = self.body.iter().any(|(n, t)| n == &f.name && !t.is_empty());
            if !f.optional && !given {
                bad.push(format!("'## {}' is missing: {}", f.name, f.about));
            }
        }
        if bad.is_empty() { Ok(out) } else { Err(bad) }
    }

    /// JSON Schema for the body of pieces with this shape, for structured model output.
    pub fn body_schema(&self) -> Value {
        let mut props = Map::new();
        for f in &self.fields {
            let mut v = match f.kind {
                Kind::Text => json!({"type": "string"}),
                Kind::Number => json!({"type": "number"}),
                Kind::Integer => json!({"type": "integer"}),
                Kind::Boolean => json!({"type": "boolean"}),
                Kind::Choice => json!({"type": "string", "enum": f.options}),
            };
            if f.list {
                v = json!({"type": "array", "items": v});
            }
            v["description"] = json!(f.about);
            props.insert(f.name.clone(), v);
        }
        let required: Vec<_> = self.fields.iter().filter(|f| !f.optional).map(|f| &f.name).collect();
        json!({
            "type": "object",
            "properties": props,
            "required": required,
            "additionalProperties": false,
        })
    }
}

pub(crate) const SETUP: &str = "Record all work in this folder. `datapuzz init` set this up in ";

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

#[cfg(test)]
mod tests {
    use super::*;

    const FIX: &str = "---\nby: coder\nintent: finding\nshape: CodeFix\nconfidence: high\n\
        answers: goal.fix, other\nbased_on: [a, b.puzz.md]\n---\n\nThe cause.\n\n\
        ## line\n3\n\n## change\n```python\n## setup\nif not items: return 0\n```\n\n\
        ## Basis\n- source src/cart.py: \"return total / len(items)\"\n\
        - tool run.txt: `{\"ok\": 1}`\n- inference: an empty list\n  has length 0\n\n\
        ## Needs\n- policy (Rule): reject or accept?\n- free: anything: really\n";

    fn errors(text: &str) -> String {
        Piece::parse("x", text).unwrap_err().join("\n")
    }

    #[test]
    fn own_header_keys() {
        let p = Piece::parse("a", "---\nby: a\nintent: task\nx_model: m: 1\n---\nx\n").unwrap();
        assert_eq!(p.extra["x_model"], "m: 1");
        assert!(Piece::parse("a", "---\nby: a\nintent: task\nx_a: 1\nx_a: 2\n---\nx\n").is_err());
    }

    #[test]
    fn reads_every_part() {
        for text in [FIX.to_string(), FIX.replace('\n', "\r\n")] {
            let p = Piece::parse("fix", &text).unwrap();
            assert_eq!(p.text, "The cause.");
            assert_eq!(p.links[0].need.as_deref(), Some("fix"));
            assert_eq!(p.links[1].need, None);
            assert_eq!(p.targets(Rel::BasedOn).collect::<Vec<_>>(), ["a", "b"]);
            assert_eq!(p.body[0], ("line".into(), "3".into()));
            assert!(p.body[1].1.contains("\n## setup\nif not"));
            assert!(matches!(&p.basis[0], Basis::Quote { file, tool: false, .. } if file == "src/cart.py"));
            assert!(matches!(&p.basis[1], Basis::Quote { quote, tool: true, .. } if quote == "{\"ok\": 1}"));
            assert_eq!(p.basis[2], Basis::Inference("an empty list has length 0".into()));
            assert_eq!(p.needs[0].from.as_deref(), Some("Rule"));
            assert_eq!(p.needs[1].ask, "anything: really");
        }
    }

    #[test]
    fn a_shape_types_the_body() {
        let shape = "---\nby: c\nintent: shape\n---\n## Fields\n- line (integer): where\n\
            - change (text): what\n- risk (choice: low | high, optional): r\n- tags (text list, optional): t\n";
        let shape = Piece::parse("CodeFix", shape).unwrap();
        let p = Piece::parse("fix", FIX).unwrap();
        assert_eq!(p.typed_body(Some(&shape)).unwrap()["line"], 3);
        assert_eq!(shape.body_schema()["required"], json!(["line", "change"]));
        let bad = FIX.replace("## line\n3", "## risk\nhuge\n\n## odd\n1");
        let bad = Piece::parse("fix", &bad).unwrap().typed_body(Some(&shape)).unwrap_err().join("\n");
        for part in ["one of low, high", "no field 'odd'", "'## line' is missing"] {
            assert!(bad.contains(part), "{bad}");
        }
        let tags = FIX.replace("## line", "## tags\n- a\n- b\n\n## line");
        let p = Piece::parse("fix", &tags).unwrap();
        assert_eq!(p.typed_body(Some(&shape)).unwrap()["tags"], json!(["a", "b"]));
    }

    #[test]
    fn natural_writing_is_fine_and_mistakes_are_explained() {
        let odd = "---\nby: a\nintent: finding\nconfidence: high (checked)\n---\nhi\n## Basis\n\
            - source a.txt (seen by b): \"q\" (line 3)\n- tool grep count: 8 lines\nplain words\n\n## What is open\nmore\n\
            ## Needs\n- none (all answered)\n- x (b or c): why?\n- b or c: how?\n";
        let p = Piece::parse("x", odd).unwrap();
        assert_eq!(p.text, "hi\n\n## What is open\nmore".replace("\n\n", "\n"));
        assert!(matches!(&p.basis[0], Basis::Quote { file, quote, .. } if file == "a.txt" && quote == "q"));
        assert_eq!(p.basis[1], Basis::Inference("tool grep count: 8 lines".into()));
        assert_eq!(p.basis.len(), 3);
        assert_eq!(p.needs[0].from.as_deref(), Some("b or c"));
        assert_eq!(p.needs[1].name, "b-or-c");
        assert_eq!(p.needs.len(), 2);
        assert!(errors("hello").contains("header between"));
        assert!(errors("---\nintent: finding\n---\n").contains("needs 'by'"));
        assert!(errors("---\nby: a\nintent: idea\n---\n").contains("unknown intent"));
        let all = errors("---\nby: a\nintent: finding\nmood: x\n---\nhi\n");
        assert!(all.contains("unknown header key 'mood'"));
        assert!(all.contains("## Basis") && all.contains("confidence"));
        let guess = "---\nby: a\nintent: finding\nconfidence: high\n---\n## Basis\n- assumption: x\n";
        assert!(errors(guess).contains("cannot be high"));
        let quote = guess.replace("assumption: x", "source a.txt: no quotes");
        assert!(errors(&quote).contains("must look like"));
        for (intent, part) in [
            ("objection", "contradicts"),
            ("question", "Needs"),
            ("result", "based_on"),
            ("review", "agrees"),
            ("shape", "Fields"),
        ] {
            assert!(errors(&format!("---\nby: a\nintent: {intent}\n---\n")).contains(part));
        }
    }

    #[test]
    fn a_test_is_on_one_line() {
        let read = |basis: &str| {
            let head = "---\nby: a\nintent: finding\nconfidence: high\n---\nx\n## Basis\n";
            Piece::parse("p", &format!("{head}{basis}"))
        };
        assert_eq!(read("- test: `a b`").unwrap().basis, [Basis::Test("a b".into())]);
        assert!(read("- test: `python -c \"x\ny\"`").unwrap_err()[0].contains("on one line"));
        assert_eq!(read("- bug-test: `a b`").unwrap().basis, [Basis::BugTest("a b".into())]);
        assert!(read("- bug-test: `a\nb`").unwrap_err()[0].contains("as in bug-test"));
        assert_eq!(read("- test: ran it by hand").unwrap().basis.len(), 1);
        let proof = |of: &str| Basis::Proof { of: of.into(), command: "a b".into() };
        assert_eq!(read("- proof empty: `a b`").unwrap().basis, [proof("empty")]);
        assert_eq!(read("- proof goal.empty: `a b`").unwrap().basis, [proof("goal.empty")]);
        for bad in ["- proof empty: a b", "- proof empty: `a\nb`", "- proof one two: `a b`"] {
            assert!(read(bad).unwrap_err()[0].contains("proof NAME"), "{bad}");
        }
        assert_eq!(read("- proof of this is in the log: see there").unwrap().basis.len(), 1);
    }
}
