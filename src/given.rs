//! Follows what a request or a person gives to a program, through one function, to where it does harm if nobody looked at it.

use std::collections::BTreeSet;

use crate::ask::inside;
use crate::danger::{calls, has, names};

/// Where such values come from.
const SOURCES: [&str; 22] = [
    "request.args",
    "request.form",
    "request.values",
    "request.GET",
    "request.POST",
    "request.get_data(",
    "request.get_json(",
    "request.json",
    "request.files",
    "request.cookies",
    "request.headers",
    "request.data",
    "request.query",
    "request.body",
    "request.params",
    "req.query",
    "req.body",
    "req.params",
    "req.headers",
    "req.cookies",
    "searchParams.get(",
    "sys.stdin",
];

/// What makes a value harmless, or another one: a number, only the last part of a path, text that is safe in its place.
const SAFE: [&str; 30] = [
    "render_template(",
    "render(",
    "jsonify(",
    "dumps(",
    "int(",
    "float(",
    "bool(",
    "len(",
    "uuid",
    "UUID(",
    "escape(",
    "quote(",
    "basename(",
    "secure_filename(",
    "Number(",
    "parseInt(",
    "parseFloat(",
    "encodeURIComponent(",
    "sanitize",
    "clean",
    "valid",
    "check",
    "safe",
    "allow",
    "hash",
    "is_relative_to(",
    "ALLOWED",
    "url_for(",
    " in ",
    ".includes(",
];

fn safe(code: &str) -> bool {
    has(&code.replace("unsafe", ""), &SAFE)
}

/// The names in this function that hold what somebody gave, without those that it looks at before. `above` has the decorators.
fn given(whole: &[&str], above: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let head = whole.first().copied().unwrap_or_default();
    if let Some((_, rest)) = head
        .split_once('(')
        .filter(|_| has(above, &["route(", ".get(\"/", ".post(\"/", ".get('/", ".post('/"]))
    {
        for part in rest.rsplit_once(')').map_or(rest, |(a, _)| a).split(',') {
            let (name, kind) = part.split_once(':').unwrap_or((part, "str"));
            let name = name.split('=').next().unwrap_or_default().trim();
            let typed = above.contains(&format!("int:{name}>"));
            if kind.trim_start().starts_with("str")
                && !typed
                && !["", "self", "request", "db"].contains(&name)
            {
                out.insert(name.to_string());
            }
        }
    }
    for line in whole {
        let Some((to, value)) = line.split_once(" = ") else { continue };
        let to = to.trim().trim_start_matches("const ").trim_start_matches("let ").trim_start_matches("var ");
        let to = to.split(':').next().unwrap_or_default();
        if !comes(value, &out) || safe(value) {
            continue;
        }
        let all = to.trim_matches(['{', '}', '(', ')', ' ']).split(',').map(str::trim);
        out.extend(
            all.filter(|n| n.chars().all(|c| c.is_alphanumeric() || "_$".contains(c)) && !n.is_empty())
                .map(Into::into),
        );
    }
    // A look at the value, and not only whether there is one.
    let looks = |line: &str, name: &str| {
        let line = line.trim_start().trim_start_matches("} else ").trim_start_matches("el");
        let Some(rest) = line.strip_prefix("if ") else {
            return safe(line) && names(line).any(|n| n == name);
        };
        let rest = rest.trim_matches([' ', '(', ')', '{', ':', '!']).trim_start_matches("not ");
        let only = rest.strip_suffix(" is None").unwrap_or(rest);
        only != name
            && names(rest).any(|n| n == name)
            && !has(rest, &["== \"\"", "== ''", "=== undefined", "== null", "=== ''"])
    };
    out.retain(|name| !whole.iter().skip(1).any(|l| looks(l, name)));
    out
}

/// Whether a value has something in it that somebody gave.
fn comes(value: &str, given: &BTreeSet<String>) -> bool {
    has(value, &SOURCES) || calls(value, "input(").next().is_some() || names(value).any(|n| given.contains(n))
}

/// What a line does with a value that somebody gave, if that does harm.
pub(crate) fn harms(line: &str, whole: &[&str], above: &str, python: bool) -> Option<&'static str> {
    const FILE: &str = "opens or deletes a file that somebody else names, also with `..`. Look whether the whole path is inside of its folder";
    const AWAY: &str = "sends people to any address that a link names. Only allow your own";
    const PAGE: &str = "sends back what somebody else wrote as a page, so `<script>` in it runs. Escape it";
    const FETCH: &str =
        "asks any address that somebody else names, also inside of your network. Only allow known ones";
    const REGEX: &str = "uses a pattern that somebody else wrote, which can take forever. Escape it";
    const QUERY: &str = "puts what somebody else wrote into a query, so it can ask for anything. Escape it, or give it as a parameter";
    const RUNS: &str = "runs what somebody else wrote. Use what only reads data, or a list of arguments";
    const XML: &str = "reads XML of somebody else, which can name files of this computer. Use `defusedxml` or `resolve_entities=False`";
    let sinks: &[(&str, &str)] = if python {
        &[
            ("open(", FILE),
            ("os.remove(", FILE),
            ("os.unlink(", FILE),
            ("os.rmdir(", FILE),
            ("shutil.rmtree(", FILE),
            ("os.listdir(", FILE),
            ("send_file(", FILE),
            ("FileResponse(", FILE),
            ("Path(", FILE),
            ("redirect(", AWAY),
            ("HttpResponseRedirect(", AWAY),
            ("RedirectResponse(", AWAY),
            ("make_response(", PAGE),
            ("HttpResponse(", PAGE),
            ("HTMLResponse(", PAGE),
            ("Markup(", PAGE),
            ("mark_safe(", PAGE),
            ("render_template_string(", PAGE),
            ("requests.get(", FETCH),
            ("requests.post(", FETCH),
            ("requests.request(", FETCH),
            ("httpx.get(", FETCH),
            ("urlopen(", FETCH),
            ("urllib.request.urlopen(", FETCH),
            ("re.search(", REGEX),
            ("re.match(", REGEX),
            ("re.compile(", REGEX),
            ("re.findall(", REGEX),
            ("compile(", RUNS),
            ("eval(", RUNS),
            ("exec(", RUNS),
            ("os.system(", RUNS),
            ("os.popen(", RUNS),
            ("__import__(", RUNS),
            ("importlib.import_module(", RUNS),
            (".xpath(", QUERY),
            (".search_s(", QUERY),
            (".search_ext_s(", QUERY),
            (".execute(", QUERY),
            (".executescript(", QUERY),
            ("etree.fromstring(", XML),
            ("etree.parse(", XML),
            ("etree.XML(", XML),
            ("lxml.etree.fromstring(", XML),
            ("lxml.etree.parse(", XML),
        ]
    } else {
        &[
            ("fs.readFile(", FILE),
            ("fs.readFileSync(", FILE),
            ("fs.unlink(", FILE),
            ("fs.unlinkSync(", FILE),
            ("fs.writeFile(", FILE),
            ("fs.writeFileSync(", FILE),
            ("fs.createReadStream(", FILE),
            ("readFile(", FILE),
            ("res.sendFile(", FILE),
            ("res.download(", FILE),
            ("res.redirect(", AWAY),
            ("res.send(", PAGE),
            ("fetch(", FETCH),
            ("axios.get(", FETCH),
            ("axios(", FETCH),
            ("http.get(", FETCH),
            ("https.get(", FETCH),
            ("new RegExp(", REGEX),
            ("eval(", RUNS),
            ("exec(", RUNS),
            ("execSync(", RUNS),
            ("new Function(", RUNS),
            ("require(", RUNS),
            (".query(", QUERY),
            (".find(", QUERY),
            (".findOne(", QUERY),
            (".findOneAndUpdate(", QUERY),
        ]
    };
    // Only what comes before can have looked at it. A call can go on over some lines.
    let at = whole.iter().position(|l| std::ptr::eq(*l, line)).unwrap_or(whole.len() - 1);
    // What a person wrote about it is no look at it.
    let mut doc = false;
    let code = |l: &&&str| {
        let marks = l.matches("\"\"\"").count() + l.matches("'''").count();
        let was = doc;
        doc ^= marks % 2 == 1;
        !was && marks == 0 && !l.trim_start().starts_with(['#', '/'])
    };
    let before: Vec<&str> = whole[..=at].iter().filter(code).copied().collect();
    let given = given(&before, above);
    let open = |s: &str| s.matches('(').count() > s.matches(')').count();
    let mut call = line.to_string();
    for next in whole[at + 1..].iter().take(8) {
        if !open(&call) {
            break;
        }
        call = format!("{call} {}", next.trim());
    }
    let line = call.as_str();
    if has(line, &["['Location'] =", "[\"Location\"] =", "location.href =", "window.location ="])
        && comes(line, &given)
    {
        return Some(AWAY);
    }
    sinks.iter().find_map(|(sink, what)| {
        let member = sink.starts_with('.');
        let at = if member { line.find(sink) } else { calls(line, sink).next() }?;
        let all = inside(&line[at..], sink)?;
        // The values of a query that come after it are safe, and so is the text that a pattern is for.
        let first = first_of(all);
        let arg = match *what {
            QUERY if sink.contains(".find") => all,
            QUERY if sink.contains("search") => all,
            PAGE if all.contains(".replace(") => all,
            _ => first,
        };
        let call = calls_more(arg);
        let fixed = *what == FETCH && hosted(arg, whole);
        // A database that takes objects, and not a list in memory.
        let objects = !sink.contains(".find")
            || all.trim_start().starts_with('{') && !all.contains("=>") && !has(all, &["String(", "$eq"]);
        (comes(arg, &given) && !safe(arg) && !call && !fixed && objects).then_some(*what)
    })
}

/// The first argument, with all that is in its own brackets.
fn first_of(all: &str) -> &str {
    let (mut depth, mut text) = (0, None);
    let end = all.find(|c: char| {
        match (text, c) {
            (Some(mark), _) if c == mark => text = None,
            (Some(_), _) => {}
            (None, '"' | '\'' | '`') => text = Some(c),
            (None, '(' | '[' | '{') => depth += 1,
            (None, ')' | ']' | '}') => depth -= 1,
            _ => return c == ',' && depth == 0,
        }
        false
    });
    &all[..end.unwrap_or(all.len())]
}

/// Whether a value goes through a function that may look at it. Those that only change its form do not.
fn calls_more(arg: &str) -> bool {
    let form = [
        "join",
        "normpath",
        "abspath",
        "resolve",
        "format",
        "replace",
        "get",
        "getlist",
        "get_data",
        "get_json",
        "read",
        "str",
        "String",
        "Path",
        "input",
        "strip",
        "lstrip",
        "rstrip",
        "trim",
        "lower",
        "upper",
        "encode",
        "decode",
        "b64decode",
        "unquote",
        "decodeURIComponent",
        "StringIO",
        "BytesIO",
    ];
    arg.match_indices('(').any(|(i, _)| {
        let name = names(&arg[..i]).last().unwrap_or_default();
        arg[..i].ends_with(|c: char| c.is_alphanumeric() || c == '_') && !form.contains(&name)
    })
}

/// Whether an address starts with the name of a computer that the code knows.
fn hosted(arg: &str, whole: &[&str]) -> bool {
    let known = |s: &str| {
        s.split("://").nth(1).is_some_and(|h| {
            h.split(['{', '$', '"', '\'']).next().is_some_and(|h| h.contains('/') || h.contains('?'))
        })
    };
    let name = arg.trim();
    known(arg)
        || whole
            .iter()
            .filter_map(|l| l.split_once(" = "))
            .any(|(to, v)| to.trim().ends_with(name) && known(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn python(body: &str) -> Option<&'static str> {
        let text = format!("def f():\n{body}");
        let all: Vec<&str> = text.lines().collect();
        harms(all[all.len() - 1], &all, "", true)
    }

    #[test]
    fn what_somebody_gives_is_followed() {
        for body in [
            "    a = request.args.get('a')\n    return open(a).read()",
            "    a = request.args['a']\n    b = 'x/' + a\n    os.remove(b)",
            "    a = request.args['a']\n    if not a:\n        return\n    os.remove(a)",
            "    return redirect(request.args['next'])",
            "    a = request.args['a']\n    return make_response(a)",
            "    a = request.args['url']\n    requests.get(a)",
            "    a = request.args['a']\n    re.search(a, text)",
            "    a = input('x')\n    eval(a)",
            "    return send_file('static/%s' % request.args['a'])",
            "    return open(os.path.join(folder, request.args['a']), 'rb').read()",
            "    a = request.args['a']\n    os.remove(os.path.join(folder, 'x', a))",
            "    a = request.args['a']\n    # not sanitized\n    os.remove(a)",
            "    '''\n    validate a\n    '''\n    a = request.args['a']\n    os.remove(a)",
            "    unsafe_a = request.args['a']\n    os.remove(unsafe_a)",
        ] {
            assert!(python(body).is_some(), "{body}");
        }
        let long = [
            "def f():",
            "    a = request.args['a']",
            "    os.remove(",
            "        a)",
            "    if a in b:",
            "        return",
        ];
        assert!(harms(long[2], &long, "", true).is_some());
        let js = ["(req, res) => {", "  const { file } = req.query", "  res.sendFile(file)"];
        assert!(harms(js[2], &js, "", false).is_some());
        let js = ["(req, res) => {", "  db.users.findOne({ name: req.body.name })"];
        assert!(harms(js[1], &js, "", false).is_some());
        let route = ["def f(name):", "    return open(name)"];
        assert!(harms(route[1], &route, "@app.route(\"/a/<path:name>\")", true).is_some());
        assert!(harms(route[1], &route, "", true).is_none());
    }

    #[test]
    fn what_was_looked_at_is_left_alone() {
        for body in [
            "    a = secure_filename(request.args['a'])\n    return open(a).read()",
            "    a = int(request.args['a'])\n    return open(a)",
            "    a = request.args['a']\n    if a not in NAMES:\n        abort(404)\n    return open(a)",
            "    a = request.args['a']\n    db.execute(\"select ?\", (a,))",
            "    a = request.args['a']\n    re.search(r'x', a)",
            "    a = request.args['a']\n    requests.get(f'https://api.example.com/{a}')",
            "    a = request.args['a']\n    return make_response(escape(a))",
            "    return open(name)",
            "    return open(os.path.join(folder, secure_filename(request.args['a'])))",
            "    return open(find_file(folder, request.args['a']))",
            "    return open(name, request.args['mode'])",
            "    return make_response(render_template('a.html', a=request.args['a']))",
            "    a = render_template('a.html', a=request.args['a'])\n    return make_response(a)",
        ] {
            assert!(python(body).is_none(), "{body}");
        }
        let js = ["(req, res) => {", "  const a = list.find((x) => x.id === req.params.id)"];
        assert!(harms(js[1], &js, "", false).is_none());
    }
}
