//! Code that is wrong almost every time, such as a query that is put together from text. Nobody has to turn this on, so it
//! must seldom meet right code.

use crate::ask::{Kind, inside, varies};
use crate::given::harms;
use crate::mutate::{bare, is_script};

/// The last name in `a.b.name`, in small letters.
fn last_name(s: &str) -> String {
    let s = s.trim_end();
    s.rsplit(|c: char| !c.is_alphanumeric() && c != '_').next().unwrap_or_default().to_ascii_lowercase()
}

pub(crate) fn has(text: &str, words: &[&str]) -> bool {
    words.iter().any(|w| text.contains(w))
}

/// Where a call of `word` starts that is no part of a longer name.
pub(crate) fn calls<'a>(code: &'a str, word: &'a str) -> impl Iterator<Item = usize> + 'a {
    let free = |before: &str| !before.ends_with(|c: char| c.is_alphanumeric() || "_.$".contains(c));
    code.match_indices(word)
        .map(|(i, _)| i)
        .filter(move |i| free(&code[..*i]) && !code[..*i].ends_with("def "))
}

/// The values that are put into text on this line: in `f"{a}"`, `${a}`, `"..." + a` and `"..." % a`. Each with what is before.
fn put_in<'a>(line: &'a str, code: &str, python: bool, in_text: bool) -> Vec<(&'a str, &'a str)> {
    let mut out = Vec::new();
    let formats = in_text || has(line, &["f\"", "f'", "F\"", "rf\"", "rf'"]) || line.contains(".format(");
    let open = if python { "{" } else { "${" };
    if !python || formats {
        for (i, _) in line.match_indices(open) {
            let rest = &line[i + open.len()..];
            let Some(end) = rest.find('}') else { continue };
            if !line[..i].ends_with('{') && !rest.starts_with('{') {
                out.push((&line[..i], rest[..end].split(['!', ':']).next().unwrap_or_default()));
            }
        }
    }
    // In `code`, text is `\0`, so this is a value next to text.
    for (i, sign) in code.match_indices(" + ").chain(code.match_indices(" % ")) {
        let after = &line[i + sign.len()..];
        if code[..i].ends_with(['\0', '`']) && varies(&code[i + sign.len()..]) {
            let mut depth = 0;
            let end = after.find(|c: char| {
                depth += i32::from(c == '(') - i32::from(c == ')');
                depth < 0 || depth == 0 && " ,;".contains(c)
            });
            out.push((&line[..i], &after[..end.unwrap_or(after.len())]));
        }
    }
    out
}

/// Whether a value is put in as it is: a name, and no call that could make it safe, no number and no constant.
fn raw(value: &str) -> bool {
    let value = value.trim();
    let name = value.chars().all(|c| c.is_alphanumeric() || "_.[]'\"$".contains(c));
    let constant = !value.chars().any(char::is_lowercase);
    let number = ["id_", "count", "total", "length", "size", "width", "height", "index", "number"];
    name && !constant && varies(value) && !number.iter().any(|w| last_name(value).ends_with(w))
}

fn query(line: &str, values: &[(&str, &str)], in_text: bool) -> bool {
    let low = line.to_ascii_lowercase();
    let words = ["select ", "insert into ", "update ", "delete from ", " where ", " values "];
    let sql = words.iter().any(|w| low.contains(w)) && has(&low, &["=", "values", " like ", " in "]);
    sql && !low.contains("sql`")
        && values.iter().any(|(before, value)| {
            let low = before.to_ascii_lowercase();
            let low = if in_text { &low } else { low.find(['"', '\'', '`']).map_or("", |i| &low[i..]) };
            let here = words.iter().any(|w| low.contains(w));
            let quoted = before.ends_with('\'') || before.ends_with("'\"") || before.ends_with("'%");
            let end = low.trim_end_matches(['"', '\'', '`', '%', '(', ' ']);
            let compared =
                end.ends_with(['=', '<', '>']) || end.ends_with(" like") || end.ends_with("values");
            here && raw(value) && (quoted || compared)
        })
}

/// Whether a name got its value in the lines before from something that was made safe there, such as `escape(a)`, or from a text
/// with tags, where each value in it was looked at on its own line. `before` ends with the line that uses the name.
fn made_safe(name: &str, before: &[&str], python: bool) -> bool {
    let safe = |v: &str| {
        let low = v.to_ascii_lowercase().replace("unescape", "");
        has(&low, &["escape", "sanitize", "bleach.", "quote("]) && low.contains('(')
    };
    let tags = |v: &str| {
        let text = v.trim_start_matches(['(', 'f']);
        let starts = text.starts_with(['"', '\'', '`']);
        let empty = ["\"\"", "''", "``"].contains(&text.trim_end_matches(';'));
        let parts = put_in(v, &bare(v, python), python, false);
        let looked = parts.iter().all(|(_, part)| safe(part) || !part.contains('('));
        starts && (empty || text[1..].starts_with('<') && looked && !has(v, &[".join(", ".format("]))
    };
    let deep = |l: &str| l.len() - l.trim_start().len();
    let Some((line, before)) = before.split_last() else { return false };
    let gets = |l: &&&str| {
        let start = ["const ", "let ", "var "].iter().fold(l.trim_start(), |l, w| l.trim_start_matches(w));
        let rest = start.strip_prefix(name)?;
        let value = rest.strip_prefix(" = ").or_else(|| rest.strip_prefix(" += "))?.trim();
        Some((deep(l), rest.starts_with(" += "), safe(value) || tags(value)))
    };
    let all: Vec<(usize, bool, bool)> = before.iter().filter_map(|l| gets(&l)).collect();
    // What comes before the last value that it gets in any case does not matter.
    let from = all.iter().rposition(|(d, more, _)| *d <= deep(line) && !more);
    from.is_some_and(|from| all[from..].iter().all(|(_, _, good)| *good))
}

fn page(line: &str, values: &[(&str, &str)], whole: &str) -> bool {
    let tag = |s: &str| {
        s.match_indices('<').any(|(i, _)| {
            let next = s[i + 1..].trim_start_matches('/');
            next.starts_with(|c: char| c.is_ascii_lowercase())
                && s[..i].contains(['"', '\'', '`'])
                && next.contains(['>', '='])
        })
    };
    // Already made before, by its name.
    let made = [
        "html", "body", "content", "rows", "items", "inner", "children", "markup", "class", "style", "safe",
        "escaped",
    ];
    let plain = |v: &str| raw(v) && !made.iter().any(|w| last_name(v).contains(w));
    let shown = ["innerHTML = ", "innerHTML += ", "outerHTML = "].iter().find_map(|w| line.split_once(w));
    !has(whole, &["html`", "svg`"])
        && (values.iter().any(|(before, v)| tag(before) && plain(v))
            || shown.is_some_and(|(_, v)| plain(v.trim_end_matches(';'))))
}

/// What runs text as code or as a command.
fn runs(line: &str, code: &str, values: &[(&str, &str)], python: bool, text: &str) -> bool {
    let given = |word: &str| {
        calls(code, word).any(|i| {
            let arg = inside(&code[i..], word).unwrap_or_default();
            varies(arg) || values.iter().any(|(before, v)| before.len() > i && raw(v))
        })
    };
    if python {
        let loads = [
            "pickle.loads(",
            "pickle.load(",
            "cPickle.loads(",
            "cPickle.load(",
            "yaml.unsafe_load(",
            "marshal.loads(",
            "dill.loads(",
            "jsonpickle.decode(",
        ];
        let yaml = calls(code, "yaml.load(").next().is_some() && !code.contains("Safe");
        let shell =
            code.contains("shell=True") && !has(line, &["run(\"", "run('", "call(\"", "call('", "output(\""]);
        let half = line.contains("shlex.quote(") && values.iter().any(|(_, v)| raw(v));
        return ["eval(", "exec(", "os.system(", "os.popen("].into_iter().any(given)
            || loads.iter().any(|w| calls(code, w).next().is_some())
            || yaml
            || shell
            || half;
    }
    let child = text.contains("child_process");
    ["eval(", "new Function("].into_iter().any(given)
        || child && ["exec(", "execSync("].into_iter().any(given)
}

/// A number that somebody can guess where nobody may.
fn guess(code: &str, python: bool, whole: &str) -> bool {
    let low = whole.to_ascii_lowercase();
    let secret = [
        "token",
        "secret",
        "password",
        "passwd",
        "session_id",
        "sessionid",
        "otp",
        "nonce",
        "api_key",
        "apikey",
        "csrf",
    ];
    let drawn = if python {
        [
            "random.choice(",
            "random.choices(",
            "random.randint(",
            "random.random(",
            "random.sample(",
            "random.randrange(",
            "random.getrandbits(",
        ]
        .iter()
        .any(|w| calls(code, w).next().is_some())
    } else {
        code.contains("Math.random(")
    };
    let letters = python && drawn && code.contains("string.ascii");
    letters
        || drawn
            && names(&low).any(|n| {
                secret
                    .iter()
                    .any(|w| n == *w || n.ends_with(&format!("_{w}")) || w.len() > 4 && n.ends_with(w))
            })
}

pub(crate) fn names(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric() && c != '_')
}

/// A secret that is compared letter by letter, so that the time tells how much of it is right.
fn compares(code: &str) -> bool {
    let secret = ["secret", "signature", "hmac", "password", "api_key", "apikey", "password_hash"];
    let tokens = ["access", "refresh", "csrf", "xsrf", "auth", "api", "reset", "session", "bearer", "user"];
    let stored = ["expected", "stored", "saved", "secret", "env", "session", "valid", "known", "real"];
    [" === ", " !== ", " == ", " != "].iter().any(|sign| {
        code.split_once(sign).is_some_and(|(left, right)| {
            let end = right.find(|c: char| !c.is_alphanumeric() && !"_.$".contains(c)).unwrap_or(right.len());
            let (a, b) = (last_name(left), last_name(&right[..end]));
            let token = |n: &str, other: &str| {
                let before = n.strip_suffix("token").map(|b| b.trim_end_matches('_'));
                before.is_some_and(|b| {
                    tokens.contains(&b) || b.is_empty() && stored.iter().any(|w| other.contains(w))
                })
            };
            let known = |n: &str, other: &str| secret.iter().any(|w| n.ends_with(w)) || token(n, other);
            let other = ["none", "null", "undefined", "true", "false", "length", "type", ""];
            let free =
                |n: &String| !other.contains(&n.as_str()) && !n.starts_with(|c: char| c.is_ascii_digit());
            (known(&a, &b) || known(&b, &a)) && free(&a) && free(&b) && !has(left, &["typeof ", "type("])
        })
    })
}

/// A name of a computer that only ends like, or only contains, one that is trusted.
fn host(code: &str) -> bool {
    let words = ["host", "hostname", "domain", "origin", "netloc", "referer", "referrer"];
    let about = |s: &str| names(&s.to_ascii_lowercase()).any(|n| words.iter().any(|w| n.ends_with(w)));
    [".endswith(", ".endsWith("].iter().any(|w| {
        code.split_once(w).is_some_and(|(before, _)| {
            let arg = inside(code, w).unwrap_or_default();
            varies(arg) && !arg.contains(['+', '(']) && about(before)
        })
    }) || code.split_once(".includes(").is_some_and(|(before, _)| {
        let last = last_name(before);
        words.contains(&last.as_str()) && varies(inside(code, ".includes(").unwrap_or_default())
    })
}

/// The plain text that this line gives to a name or an argument, as (name, text).
fn texts(line: &str) -> Vec<(String, &str, bool)> {
    let mut out = Vec::new();
    for (i, sign) in line.match_indices(['=', ':']) {
        let before = line[..i].trim_end().trim_end_matches(['"', '\'']);
        let rest = line[i + 1..].trim_start().trim_start_matches(['b', 'r']);
        let Some(mark) = rest.chars().next().filter(|c| "\"'".contains(*c)) else { continue };
        if let Some(end) = rest[1..].find(mark) {
            out.push((last_name(before), &rest[1..=end], sign == "="));
        }
    }
    out
}

/// A password or key in the code itself.
fn written(line: &str) -> bool {
    let words = [
        "password",
        "passwd",
        "secret",
        "api_key",
        "apikey",
        "secret_key",
        "access_key",
        "auth_token",
        "private_key",
    ];
    let connects = line.contains("connect(");
    texts(line).into_iter().any(|(name, text, _)| {
        let known = words.iter().any(|w| name.ends_with(w)) || name == "pwd";
        let plain = !text.is_empty() && !text.contains([' ', '{', '<', '$', '%', '*']);
        let mixed = text.len() >= 8
            && text.chars().any(|c| c.is_ascii_digit())
            && text.chars().any(char::is_alphabetic);
        let long = text.len() >= 32 && text.chars().all(|c| c.is_ascii_alphanumeric()) && mixed;
        plain && (known && (connects || mixed) || long && ["key", "token"].iter().any(|w| name.ends_with(w)))
    })
}

/// A cipher that is broken, or one that starts the same each time.
fn cipher(line: &str, code: &str) -> bool {
    let broken = [
        "DES.new(",
        "DES3.new(",
        "ARC4.new(",
        "ARC2.new(",
        "Blowfish.new(",
        "MODE_ECB",
        "modes.ECB(",
        "RSA.generate(1024",
        "RSA.generate(512",
        "DSA.generate(1024",
        "key_size=1024",
        "key_size=512",
        "modulusLength: 1024",
        "PROTOCOL_SSLv2)",
        "PROTOCOL_SSLv3",
        "PROTOCOL_TLSv1)",
        "TLSVersion.TLSv1)",
        "TLSVersion.SSLv3",
        "algorithms.ARC4(",
        "algorithms.TripleDES(",
        "createCipher(",
        "-ecb'",
        "-ecb\"",
        "'des-",
        "\"des-",
        "'rc4'",
        "\"rc4\"",
    ];
    let first = ["iv", "nonce", "salt", "vector"];
    let fixed = texts(line).iter().any(|(n, t, sets)| {
        *sets
            && first.iter().any(|w| n == w || n.ends_with(&format!("_{w}")))
            && !t.is_empty()
            && !t.contains('{')
    });
    let salt =
        code.contains("pbkdf2_hmac(") && line.matches(", b'").count() + line.matches(", b\"").count() > 0;
    has(line, &broken) || fixed || salt
}

/// What is almost always wrong on this line. `whole` is the function around it, `above` its decorators, `text` the file, `code`
/// the line without its text, and `in_text` tells that the line is inside a long text with values in it.
pub fn dangers(
    file: &str,
    line: &str,
    code: &str,
    whole: &[&str],
    above: &str,
    text: &str,
    in_text: bool,
) -> Vec<Kind> {
    let python = file.ends_with(".py");
    if !python && !is_script(file) {
        return Vec::new();
    }
    let values = put_in(line, code, python, in_text);
    let mut out = Vec::new();
    if query(line, &values, in_text) {
        out.push(Kind::Built);
    }
    let at = whole.iter().position(|l| std::ptr::eq(*l, line)).map_or(whole.len(), |i| i + 1);
    let shown: Vec<_> =
        values.iter().copied().filter(|(_, v)| !made_safe(v.trim(), &whole[..at], python)).collect();
    if page(line, &shown, text) {
        out.push(Kind::Page);
    }
    if in_text {
        return out;
    }
    if host(code) {
        out.push(Kind::Host);
    }
    let off = [
        "verify=False",
        "rejectUnauthorized: false",
        "ssl.CERT_NONE",
        "_create_unverified_context",
        "check_hostname = False",
        "\"verify_signature\": False",
        "'verify_signature': False",
        "AutoAddPolicy",
        ".process_jwt(",
    ];
    let all = whole.join("\n");
    let low = all.to_ascii_lowercase();
    let hashed = has(code, &["md5(", "sha1("])
        || has(
            line,
            &["createHash('md5')", "createHash('sha1')", "createHash(\"md5\")", "createHash(\"sha1\")"],
        );
    let web = has(text, &["flask", "django", "fastapi", "starlette", "aiohttp"]);
    let cookie = ["set_cookie(", ".cookie("].iter().filter_map(|w| inside(line, w)).any(|a| {
        let a = a.to_ascii_lowercase();
        has(a.split(',').next().unwrap_or_default(), &["sess", "token", "auth"])
            && !a.contains("httponly")
            && a.contains(',')
    });
    let wrong = [
        (
            runs(line, code, &values, python, text),
            "runs what somebody else may have written as code or as a command. Use what only reads data, or a list of arguments",
        ),
        (
            guess(code, python, &all),
            "makes a secret from numbers that can be guessed. Use `secrets` or `crypto`",
        ),
        (
            hashed && has(&low, &["password", "passwd", "pwd", "certificate", "signature"]),
            "trusts a hash that is quick to forge or to try out. Use SHA-256, and scrypt for passwords",
        ),
        (
            has(line, &off)
                && !code.trim_start().starts_with("def ")
                && !has(code, &[" != ", " == ", " is "]),
            "does not check who answers, or who signed",
        ),
        (
            compares(code),
            "compares a secret letter by letter, so the time tells how much is right. Use `hmac.compare_digest` or `timingSafeEqual`",
        ),
        (
            python && code.contains(".extractall(") && text.contains("tarfile") && !all.contains("filter"),
            "unpacks files to where their names say, also with `..`. Use `filter=\"data\"`",
        ),
        (
            !python && code.contains(".forEach(async "),
            "does not wait for what it starts, and loses its errors. Use `for ... of` with `await`, or `Promise.all`",
        ),
        (
            written(line),
            "has a password or key in the code, where everybody can read it. Take it from the environment",
        ),
        (
            cipher(line, code),
            "uses a cipher, key or start value that is too weak or always the same. Use AES-GCM with `os.urandom`",
        ),
        (
            python && code.contains(".run(") && code.contains("debug=True"),
            "lets everybody run code through the debugger. Turn it on only at home",
        ),
        (
            python && calls(code, "mktemp(").chain(calls(code, "tempfile.mktemp(")).next().is_some(),
            "only names a file, so somebody else can make it first. Use `mkstemp`",
        ),
        (
            code.contains("chmod(") && has(code, &[", 0o777)", ", 0o666)"]),
            "lets everybody on this computer change the file",
        ),
        (
            python && has(code, &["resolve_entities=True", "feature_external_ges, True"]),
            "reads files that the XML names. Turn that off",
        ),
        (
            python && web && calls(code, "Environment(").next().is_some() && !all.contains("autoescape"),
            "makes pages without escaping. Use `autoescape=True`",
        ),
        (cookie, "lets scripts read a cookie that lets people in. Add `httponly` and `secure`"),
        (
            python && line.contains("re.sub(") && line.contains("<script"),
            "misses scripts that are written in another way. Escape the text, or use a library",
        ),
    ];
    let first = wrong.into_iter().find(|(yes, _)| *yes).map(|(_, what)| what);
    out.extend(
        first.or_else(|| harms(line, whole, above, python).filter(|_| out.is_empty())).map(Kind::Wrong),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mutate::bare;

    fn find(file: &str, line: &str) -> Vec<Kind> {
        dangers(file, line, &bare(line, file.ends_with(".py")), &[line], "", line, false)
    }

    #[test]
    fn what_is_always_wrong_is_found() {
        for (file, line, kind) in [
            ("a.py", "db.execute(f\"select a from b where c = '{c}'\")", Kind::Built),
            ("a.py", "db.execute(\"select a from b where c = '\" + c + \"'\")", Kind::Built),
            ("a.py", "db.execute(\"delete from b where c = '%s'\" % c)", Kind::Built),
            ("a.js", "db.query(`update a set b = ${b} where c = 1`)", Kind::Built),
            ("a.py", "return f\"<p>Hello {name}</p>\"", Kind::Page),
            ("a.js", "return '<b>' + user.name + '</b>'", Kind::Page),
            ("a.js", "box.innerHTML = message;", Kind::Page),
            ("a.py", "return eval(text)", Kind::Wrong("")),
            ("a.py", "return pickle.loads(data)", Kind::Wrong("")),
            ("a.py", "return yaml.load(data)", Kind::Wrong("")),
            ("a.py", "os.system(f\"rm {name}\")", Kind::Wrong("")),
            ("a.py", "subprocess.run(command, shell=True)", Kind::Wrong("")),
            ("a.py", "return \"tar \" + shlex.quote(a) + \" \" + b", Kind::Wrong("")),
            ("a.py", "reset_token = random.randint(0, 9)", Kind::Wrong("")),
            ("a.js", "const sessionId = Math.random()", Kind::Wrong("")),
            ("a.py", "token = str(random.getrandbits(128))", Kind::Wrong("")),
            ("a.py", "return hashlib.md5(password.encode())", Kind::Wrong("")),
            ("a.py", "requests.get(url, verify=False)", Kind::Wrong("")),
            ("a.py", "return signature == expected", Kind::Wrong("")),
            ("a.js", "if (token !== expectedToken) return", Kind::Wrong("")),
            ("a.py", "return host.endswith(domain)", Kind::Host),
            ("a.py", "db = connect(user='a', password='b')", Kind::Wrong("")),
            ("a.js", "const apiKey = 'a8f3k2m9x1'", Kind::Wrong("")),
            ("a.py", "cipher = DES.new(key)", Kind::Wrong("")),
            ("a.py", "iv = b'0000000000000000'", Kind::Wrong("")),
            ("a.py", "app.run(debug=True)", Kind::Wrong("")),
            ("a.py", "answer.set_cookie('session', value)", Kind::Wrong("")),
            ("a.py", "os.chmod(name, 0o777)", Kind::Wrong("")),
            ("a.py", "return open(request.args['a'])", Kind::Wrong("")),
            ("a.js", "list.forEach(async (a) => {", Kind::Wrong("")),
        ] {
            let found = find(file, line);
            let same = matches!(found[..], [k] if k == kind || matches!((k, kind), (Kind::Wrong(_), Kind::Wrong(_))));
            assert!(same, "{line}: {found:?}");
        }
    }

    #[test]
    fn what_was_escaped_before_is_safe() {
        let pages = |body: &str| {
            let text = format!("def f(a, b):\n{body}");
            let all: Vec<&str> = text.lines().collect();
            let line = all[all.len() - 1];
            !dangers("a.py", line, &bare(line, true), &all, "", &text, false).is_empty()
        };
        for body in [
            "    n = escape(a)\n    return f\"<p>{n}</p>\"",
            "    n = \"<i>\" + escape(a) + \"</i>\"\n    if b:\n        n = f\"<b>{n}</b>\"\n    return \"<p>\" + n + \"</p>\"",
            "    n = a\n    n = html.escape(n)\n    return f\"<p>{n}</p>\"",
            "    n = \"<br>\".join(escape(c) for c in a)\n    return f\"<p>{n}</p>\"",
            "    n = \"\"\n    for c in a:\n        n += f\"<li>{escape(c)}</li>\"\n    return f\"<ul>{n}</ul>\"",
        ] {
            assert!(!pages(body), "{body}");
        }
        for body in [
            "    n = a\n    return f\"<p>{n}</p>\"",
            "    n = a\n    if b:\n        n = escape(n)\n    return f\"<p>{n}</p>\"",
            "    n = escape(a)\n    n = a\n    return f\"<p>{n}</p>\"",
            "    n = escape(a)\n    n += b\n    return f\"<p>{n}</p>\"",
            "    n = unescape(a)\n    return f\"<p>{n}</p>\"",
            "    n = a.replace(\"x\", \"<br>\")\n    return f\"<p>{n}</p>\"",
            "    n = \"<br>\".join(a)\n    return f\"<p>{n}</p>\"",
            "    return f\"<p>{n}</p>\"\n    n = escape(a)\n    return f\"<p>{a}</p>\"",
        ] {
            assert!(pages(body), "{body}");
        }
    }

    #[test]
    fn right_code_is_left_alone() {
        for (file, line) in [
            ("a.py", "db.execute(\"select a from b where c = ?\", (c,))"),
            ("a.py", "db.execute(f\"select a from {TABLE} where c = ?\", (c,))"),
            ("a.py", "db.execute(f\"select a from b where c in ({marks})\", c)"),
            ("a.js", "db.query(sql`select a from b where c = ${c}`)"),
            ("a.py", "return f\"<p>Hello {escape(name)}</p>\""),
            ("a.py", "return f\"{a} < {b}\""),
            ("a.js", "return `<ul>${rowsHtml}</ul>`"),
            ("a.js", "if (a < b) return 'x' + name"),
            ("a.py", "return ast.literal_eval(text)"),
            ("a.py", "model.eval()"),
            ("a.js", "const m = pattern.exec(text)"),
            ("a.py", "return yaml.load(data, Loader=yaml.SafeLoader)"),
            ("a.py", "subprocess.run(\"ls | wc\", shell=True)"),
            ("a.py", "card = random.choice(cards)"),
            ("a.py", "token = random.SystemRandom().getrandbits(128)"),
            ("a.py", "if token == other:"),
            ("a.js", "if (lastToken === token) return"),
            ("a.py", "if digest != expected:"),
            ("a.py", "if context.verify_mode != ssl.CERT_NONE:"),
            ("a.js", "where += 'in \"' + mark.name + '\" '"),
            ("a.py", "if password == None:"),
            ("a.py", "if password == \"\":"),
            ("a.py", "return host.endswith(\".\" + domain)"),
            ("a.py", "return hashlib.md5(data)"),
            ("a.js", "list.forEach((a) => {"),
            ("a.py", "password = os.environ['DB_PASSWORD']"),
            ("a.py", "labels = {\"password\": \"Password\"}"),
            ("a.py", "iv = os.urandom(16)"),
            ("a.py", "return f'nonce=\"{nonce}\"'"),
            ("a.py", "def get(url, verify=False):"),
            ("a.py", "print('Ürün’ = \"ş\" + ad: “x”')"),
            ("a.js", "// ’ = 'ğ'; ü’: \"ı\" === token’"),
            ("a.py", "answer.set_cookie('session', value, httponly=True)"),
            ("a.py", "answer.set_cookie('color', value)"),
        ] {
            assert!(find(file, line).is_empty(), "{line}: {:?}", find(file, line));
        }
    }
}
