//! The audit report for people, as Markdown.

use std::fmt::Write;

use crate::audit::Audit;
use crate::files::printable;
use crate::piece::{Basis, Intent, Piece, Rel};

/// Text of an agent, so that it cannot pass for text of the report or hide in it.
fn safe(text: &str) -> String {
    // `](` and `]:` would make a link or a picture, which a piece must not show as if it were from this report.
    let text =
        printable(text).replace('<', "&lt;").replace('|', "\\|").replace("](", "] (").replace("]:", "] :");
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn first_line(p: &Piece) -> String {
    let text = p.text.lines().chain(p.body.iter().flat_map(|(_, t)| t.lines()));
    let line = safe(text.map(str::trim).find(|l| !l.is_empty()).unwrap_or("(no text)"));
    if line.chars().count() > 160 { line.chars().take(157).collect::<String>() + "..." } else { line }
}

/// `2026-12-26 11:04 UTC` from seconds since 1970.
pub fn date(time: u64) -> String {
    let (days, minutes) = (time / 86400, time / 60 % 1440);
    // Counts from March of the year 0, so that the leap day is the last day of a year.
    let z = days + 719_468;
    let (era, day) = (z / 146_097, z % 146_097);
    let year = (day - day / 1460 + day / 36524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let (day, month) = (day - (153 * month + 2) / 5 + 1, if month < 10 { month + 3 } else { month - 9 });
    let year = year + era * 400 + u64::from(month < 3);
    format!("{year}-{month:02}-{day:02} {:02}:{:02} UTC", minutes / 60, minutes % 60)
}

fn list(out: &mut String, title: &str, lines: &[String]) {
    if !lines.is_empty() {
        let _ = write!(out, "\n## {title}\n\n");
        *out += &lines.iter().map(|l| format!("- {l}\n")).collect::<String>();
    }
}

fn evidence(p: &Piece, audit: &Audit) -> String {
    let count = |f: &dyn Fn(&Basis) -> bool| p.basis.iter().filter(|b| f(b)).count();
    let wrong = audit.puzzle.problems.iter().any(|(n, _)| *n == p.name);
    let dated = audit.puzzle.dated.iter().filter(|(n, _)| *n == p.name).count();
    let quotes = count(&|b| matches!(b, Basis::Quote { .. })) - dated;
    let fixed = |c: &String| audit.fixed.iter().any(|(n, f)| *n == p.name && f == c);
    let gone = count(&|b| matches!(b, Basis::BugTest(c) if fixed(c)));
    let passed = count(&|b| b.command().is_some_and(|c| audit.passed.contains(c)));
    let tests = count(&|b| b.command().is_some());
    let parts = [
        (quotes, if wrong { "quoted" } else { "quotes found" }),
        (dated, "quotes from older files"),
        (passed, "tests passed"),
        (gone, "tests of bugs that are gone"),
        (tests - passed - gone, "tests without a pass"),
        (count(&|b| matches!(b, Basis::Inference(_))), "reasoning"),
        (count(&|b| matches!(b, Basis::Assumption(_))), "assumed"),
    ];
    let mut parts: Vec<_> = parts.iter().filter(|(n, _)| *n > 0).map(|(n, t)| format!("{t}: {n}")).collect();
    let on: Vec<_> = p.targets(Rel::BasedOn).collect();
    if !on.is_empty() {
        parts.push(format!("based on {}", on.join(", ")));
    }
    if wrong {
        parts.push("**has mistakes**".into());
    }
    parts.join("; ")
}

/// One page: the result, how it was reached, who objected and what nobody verified.
pub fn report(audit: &Audit) -> String {
    let puzzle = &audit.puzzle;
    let mut out = String::from("# Audit report\n\n");
    let faults = puzzle.problems.len() + audit.unseen.len();
    let gaps = puzzle.gaps(true);
    let _ = match (faults, gaps.len()) {
        (0, 0) => writeln!(out, "**No problems found.**"),
        (0, n) => writeln!(out, "**No mistakes found, open points: {n}.**"),
        (n, _) => writeln!(out, "**Problems found: {n}.** They are listed at the end."),
    };
    let requirements = audit.proven();
    let proven = requirements.iter().filter(|(.., by)| by.is_some()).count();
    let authors: std::collections::BTreeSet<_> = puzzle.pieces.values().map(|p| p.by.as_str()).collect();
    let yes = |on: bool, what: &str| if on { what.to_string() } else { "not checked".into() };
    let _ = write!(
        out,
        "\n| | |\n|---|---|\n| Requirements | {} |\n| Pieces | {} by {} |\n| Quotes found in their files | {} |\n\
         | Tests | {} passed, {} not run |\n| Signatures | {} |\n| Hidden text and unnamed changes | {} |\n",
        match requirements.len() {
            0 => "**none listed, so nothing shows that the work is right**".into(),
            n if audit.prove => format!("**{proven} of {n} proven{}**", audit.weak_spots()),
            n => format!("{n}, proofs not checked"),
        },
        puzzle.pieces.len(),
        safe(&authors.into_iter().collect::<Vec<_>>().join(", ")),
        puzzle.quotes,
        audit.passed.len(),
        audit.skipped.len(),
        yes(audit.signatures, "checked"),
        yes(audit.strict, "checked"),
    );
    let _ = match puzzle.record.entries.last() {
        Some(e) => writeln!(
            out,
            "| Record | {} pieces, last on {}, head `{}` |",
            puzzle.record.entries.len(),
            date(e.time),
            puzzle.record.head
        ),
        None => writeln!(out, "| Record | none |"),
    };

    out += "\n## Result\n";
    let mut results = puzzle.live().filter(|p| p.intent == Intent::Result).peekable();
    if results.peek().is_none() {
        out += "\nThere is no result yet.\n";
    }
    for p in results {
        let _ = writeln!(out, "\n**{}** by {}, {} confidence:\n", p.name, safe(&p.by), confidence(p));
        let body = p.body.iter().map(|(k, v)| format!("{k}: {v}"));
        for line in p.text.lines().map(Into::into).chain(body.collect::<Vec<_>>()) {
            let _ = writeln!(out, "> {}", safe(&line));
        }
    }

    if !requirements.is_empty() {
        out += "\n## What the work has to do\n\n| Requirement | | |\n|---|---|---|\n";
        // What is open comes first, because that is where to look.
        for open in [true, false] {
            for (p, m, by) in requirements.iter().filter(|(.., by)| by.is_none() == open) {
                let state = match by {
                    Some(by) if by.eq_ignore_ascii_case(&p.by) => {
                        format!("proven, only by {} itself", safe(by))
                    }
                    Some(by) => format!("proven by {}", safe(by)),
                    None if audit.prove => "**not proven**".into(),
                    None => "not checked".into(),
                };
                let _ = writeln!(out, "| {} | {}.{} | {state} |", safe(&m.what), p.name, m.name);
            }
        }
    }

    let claims: Vec<_> = puzzle.live().filter(|p| p.intent.is_claim()).collect();
    if !claims.is_empty() {
        out += "\n## How it was reached\n\n| Piece | By | Confidence | Claim | Evidence |\n|---|---|---|---|---|\n";
        for p in &claims {
            let (by, text) = (safe(&p.by), first_line(p));
            let _ =
                writeln!(out, "| {} | {by} | {} | {text} | {} |", p.name, confidence(p), evidence(p, audit));
        }
    }

    let mut objections = Vec::new();
    for p in puzzle.pieces.values() {
        for t in p.targets(Rel::Contradicts) {
            let open = gaps.iter().any(|g| {
                matches!(g, crate::puzzle::Gap::Conflict { piece, target }
                if piece.name == p.name && target.name == t)
            });
            let by = puzzle.pieces.get(t).and_then(|t| puzzle.settled(p, t));
            let state = match by {
                _ if open => "**open**".to_string(),
                Some(d) => format!("settled by {} in {}", safe(&d.by), d.name),
                None => "settled".to_string(),
            };
            objections.push(format!("{} by {} against {t}, {state}: {}", p.name, safe(&p.by), first_line(p)));
        }
    }
    list(&mut out, "Objections", &objections);

    let mut unsure = Vec::new();
    for p in &claims {
        for b in &p.basis {
            if let Basis::Assumption(text) = b {
                unsure.push(format!("{} assumes: {}", p.name, safe(text)));
            }
        }
        let bare = p.basis.iter().all(|b| matches!(b, Basis::Inference(_)));
        if bare && p.targets(Rel::BasedOn).next().is_none() {
            unsure.push(format!("{} rests on reasoning alone", p.name));
        }
    }
    let note = |(n, c): &(String, String), what: &str| format!("{n} {what} `{}`", safe(c));
    unsure.extend(audit.skipped.iter().map(|s| note(s, "names a test that was not run:")));
    unsure.extend(audit.weak.iter().map(|s| note(s, "names a test that also passes without the change:")));
    let dated: std::collections::BTreeSet<_> = puzzle.dated.iter().collect();
    unsure.extend(dated.into_iter().map(|(n, t)| format!("{n} {t}")));
    list(&mut out, "Not verified", &unsure);

    let mut faults: Vec<_> =
        puzzle.problems.iter().map(|(n, t)| format!("mistake in {n}: {}", safe(t))).collect();
    faults.extend(audit.unseen.iter().map(|u| format!("unseen: {}", safe(u))));
    faults.extend(gaps.iter().map(|g| format!("open: {}", safe(&g.to_string()))));
    list(&mut out, "Problems and open points", &faults);
    let notes: Vec<_> = audit.notes.iter().map(|n| safe(n)).collect();
    list(&mut out, "Good to know", &notes);
    out += "\nA quote shows that a text exists, and a test shows what it tests. Neither shows that a conclusion is right.\n\
            A proof covers only the requirements that are listed, and only the cases that its command tries.\n";
    out
}

fn confidence(p: &Piece) -> &str {
    p.confidence.as_deref().unwrap_or("no stated")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::puzzle::Puzzle;

    #[test]
    fn dates_are_right() {
        assert_eq!(date(0), "1970-01-01 00:00 UTC");
        assert_eq!(date(951_782_400), "2000-02-29 00:00 UTC");
        assert_eq!(date(1_798_283_099), "2026-12-26 11:04 UTC");
    }

    #[test]
    fn the_report_says_what_matters() {
        let claim = |intent: &str, head: &str, text: &str, basis: &str| {
            format!(
                "---\nby: ann\nintent: {intent}\nconfidence: low\n{head}\n---\n{text}\n## Basis\n- {basis}\n"
            )
        };
        let files = [
            ("a", claim("finding", "", "x is 1 | <!-- psst -->", "assumption: y")),
            ("no", claim("objection", "contradicts: a", "x is 2", "because")),
            ("end", claim("result", "based_on: a", "Done\n# Fake heading", "test: `t`")),
        ];
        let files = files.into_iter().map(|(n, t)| (n.to_string(), t)).collect();
        let mut audit = Audit { puzzle: Puzzle::from_files(files, |_| None), ..Audit::default() };
        audit.skipped.push(("end".into(), "t".into()));
        let text = report(&audit);
        for part in [
            "> # Fake heading",
            "x is 1 \\| &lt;!-- psst -->",
            "no by ann against a, **open**: x is 2",
            "a assumes: y",
            "no rests on reasoning alone",
            "end names a test that was not run: `t`",
            "| Signatures | not checked |",
        ] {
            assert!(text.contains(part), "{part}\n{text}");
        }
    }
}
