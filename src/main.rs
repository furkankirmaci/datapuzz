use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, anyhow, bail};
use clap::{Args, Parser, Subcommand};
use datapuzz::audit::{self, Audit, Rules};
use datapuzz::enforce;
use datapuzz::files::printable;
use datapuzz::gate::{self, Outcome};
use datapuzz::hook::{self, Answer};
use datapuzz::piece::Piece;
use datapuzz::piece::Rel;
use datapuzz::puzzle::Puzzle;
use datapuzz::sign::{self, Signers};
use datapuzz::{record, report, seal};
use serde_json::{Value, json};

/// Like the usual one, but what agents write cannot control the terminal.
macro_rules! println {
    ($($text:tt)*) => { std::println!("{}", printable(&format!($($text)*))) };
}
macro_rules! eprintln {
    ($($text:tt)*) => { std::eprintln!("{}", printable(&format!($($text)*))) };
}

/// Objects that AI agents share as Markdown files, and that fit together like a puzzle.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Args)]
struct RuleArgs {
    /// Folder that quoted file paths start from. By default the current one, then the one DIR is in
    #[arg(long)]
    root: Option<PathBuf>,
    /// Run this command if a piece names it as a test. Must match word for word. Can be repeated
    #[arg(long, value_name = "COMMAND")]
    run: Vec<String>,
    /// Run the tests that datapuzz.json allows. Only for projects that you trust
    #[arg(long)]
    tests: bool,
    /// Run every proof of a requirement, and see whether it needs the code it is about. Runs commands that agents
    /// wrote. Only for projects that you trust
    #[arg(long)]
    prove: bool,
    /// Run the proofs in a container of this image, without network, where they cannot change a file. Needs Docker or
    /// Podman. Takes the place of `container` in datapuzz.json
    #[arg(long, value_name = "IMAGE", requires = "prove")]
    container: Option<String>,
    /// Require that a test which passed backs every claim
    #[arg(long)]
    tested: bool,
    /// Do not count tests that also pass in this git revision, because they do not show the change
    #[arg(long, value_name = "REVISION")]
    before: Option<String>,
    /// Require signatures that match this file, which `datapuzz key` makes the lines for
    #[arg(long, value_name = "FILE")]
    signers: Option<PathBuf>,
    /// Also report hidden text, and new or changed files that no piece names. Needs git
    #[arg(long)]
    strict: bool,
    /// With --strict, compare with this git revision
    #[arg(long, value_name = "REVISION", default_value = "HEAD", requires = "strict")]
    since: String,
}

impl RuleArgs {
    fn audit(self, dir: &Path) -> Result<Audit> {
        let signers = match &self.signers {
            None => None,
            Some(file) => {
                let text = fs::read_to_string(file);
                Some(Signers::parse(&text.with_context(|| format!("cannot read {}", file.display()))?)?)
            }
        };
        let since = self.strict.then_some(self.since);
        let Self { run, tests, prove, container, tested, before, .. } = self;
        let agent = agent(self.root.as_deref().unwrap_or(Path::new(".")));
        let rules = Rules { run, tests, prove, container, tested, before, signers, since, agent };
        audit::audit(dir, self.root.as_deref(), &rules)
    }
}

/// The agent that `datapuzz run` started, if `root` is its copy of the project. In any other folder the
/// variables count for nothing.
fn agent(root: &Path) -> Option<String> {
    let copy = fs::canonicalize(std::env::var_os("DATAPUZZ_COPY")?).ok()?;
    (fs::canonicalize(root).ok()? == copy).then(|| std::env::var("DATAPUZZ_AUTHOR").ok()).flatten()
}

#[derive(Subcommand)]
enum Command {
    /// Create a puzzle folder with the guide, and make agents use it: nobody can commit without
    Init {
        #[arg(default_value = "puzzle")]
        dir: PathBuf,
        /// Only create the folder, and force nobody
        #[arg(long)]
        optional: bool,
    },
    /// Report mistakes, and what is still missing. Fails if there are mistakes
    Check {
        #[arg(default_value = "puzzle")]
        dir: PathBuf,
        #[command(flatten)]
        rules: RuleArgs,
        /// Also list claims that no other agent has reviewed
        #[arg(long)]
        review: bool,
        /// Also fail if something is missing or if a test was not run. For a check in CI that ends the work
        #[arg(long, conflicts_with = "hook")]
        complete: bool,
        /// First wait up to this many seconds for a file in the folder to change
        #[arg(long, default_value_t = 0)]
        wait: u64,
        /// Print the outcome as JSON, for other programs
        #[arg(long, conflicts_with = "hook")]
        json: bool,
        /// Also add the report for people to the end of this file
        #[arg(long, value_name = "FILE")]
        report: Option<PathBuf>,
        /// For hooks: say nothing if all is well. Otherwise explain on standard error and exit with 2
        #[arg(long)]
        hook: bool,
    },
    /// For the hooks of Claude Code, which `datapuzz init` sets up. Reads what they send, and exits with 2 if the
    /// agent left something unexplained
    Hook {
        #[arg(default_value = "puzzle")]
        dir: PathBuf,
        #[arg(long, default_value = ".")]
        root: PathBuf,
    },
    /// Print an audit report for people, as Markdown
    Report {
        #[arg(default_value = "puzzle")]
        dir: PathBuf,
        #[command(flatten)]
        rules: RuleArgs,
    },
    /// Put new pieces into the record, so that nobody can change or remove them unnoticed
    Seal {
        #[arg(default_value = "puzzle")]
        dir: PathBuf,
        #[arg(long)]
        root: Option<PathBuf>,
    },
    /// Print all current pieces, short, with what is in doubt and what is missing
    Read {
        #[arg(default_value = "puzzle")]
        dir: PathBuf,
        #[arg(long)]
        root: Option<PathBuf>,
        /// Print the guide of the folder first
        #[arg(long)]
        guide: bool,
    },
    /// Run an agent in a private copy of the project, and take over only what it says in pieces
    Run {
        /// The name that the agent must write in 'by'
        author: String,
        /// The command that starts the agent, as one argument
        command: String,
        #[arg(long, default_value = "puzzle")]
        dir: String,
        /// Sign the pieces of the agent with this key
        #[arg(long)]
        key: Option<PathBuf>,
    },
    /// Make a private key for an author, and print the line for the signers file
    Key {
        /// The name that the author writes in 'by'
        author: String,
        /// Where to write the private key. Keep it away from the other agents
        file: PathBuf,
    },
    /// Sign pieces with a private key
    Sign {
        key: PathBuf,
        #[arg(required = true)]
        pieces: Vec<PathBuf>,
    },
    /// List the pieces that stand, one line each, with a warning on those in doubt
    List {
        #[arg(default_value = "puzzle")]
        dir: PathBuf,
        #[arg(long)]
        root: Option<PathBuf>,
    },
    /// Print the pieces as JSON, for other programs
    Export {
        #[arg(default_value = "puzzle")]
        dir: PathBuf,
        #[arg(long)]
        root: Option<PathBuf>,
    },
}

fn snapshot(dir: &Path) -> Result<BTreeMap<PathBuf, (u64, SystemTime)>> {
    let entries = fs::read_dir(dir).with_context(|| format!("cannot open folder {}", dir.display()))?;
    entries
        .map(|e| {
            let e = e?;
            let meta = e.metadata()?;
            Ok((e.path(), (meta.len(), meta.modified()?)))
        })
        .collect()
}

/// `name (intent by author, confidence) -> targets`
fn headline(p: &Piece) -> String {
    let links: BTreeSet<_> = [Rel::Answers, Rel::BasedOn].into_iter().flat_map(|r| p.targets(r)).collect();
    let links: Vec<_> = links.into_iter().collect();
    let confidence = p.confidence.as_deref().map(|c| format!(", {c}")).unwrap_or_default();
    let to = if links.is_empty() { String::new() } else { format!(" -> {}", links.join(", ")) };
    let intent = format!("{:?}", p.intent).to_lowercase();
    format!("{} ({intent} by {}{confidence}){to}", p.name, p.by)
}

/// Tells an agent on standard error what it still has to do.
fn not_finished(found: impl Iterator<Item = String>, dir: &Path) -> ExitCode {
    found.for_each(|line| eprintln!("{line}"));
    let dir = dir.display();
    eprintln!(
        "Not finished: your work must be on record in {dir}. Read {dir}/README.md, then write a piece \
         that names each file above, or correct your own piece. If the rules do not let you change a file, \
         undo your change."
    );
    ExitCode::from(2)
}

fn main() -> ExitCode {
    start().unwrap_or_else(|e| {
        eprintln!("Error: {e:?}");
        ExitCode::FAILURE
    })
}

fn start() -> Result<ExitCode> {
    match Cli::parse().command {
        Command::Init { dir, optional } => {
            let guide = dir.join("README.md");
            if optional && guide.exists() {
                bail!("{} already exists", guide.display());
            }
            if !optional {
                let help =
                    "agents can only be made to use it in a git repository. Run git init, or use --optional";
                let (done, warning) =
                    enforce::enforce(Path::new("."), &dir.to_string_lossy()).context(help)?;
                println!("Mandatory from now on, through {}.", done.join(", "));
                if let Some(warning) = warning {
                    println!("WARNING {warning}");
                }
            }
            if !guide.exists() {
                fs::create_dir_all(&dir)?;
                fs::write(&guide, include_str!("../GUIDE.md"))?;
                println!("Created {}. Tell your agents to read it.", guide.display());
            }
        }
        Command::Check { dir, rules, review, complete, wait, json, report, hook } => {
            let (before, end) = (snapshot(&dir)?, Instant::now() + Duration::from_secs(wait));
            while Instant::now() < end && snapshot(&dir)? == before {
                std::thread::sleep(Duration::from_millis(500));
            }
            let audit = rules.audit(&dir)?;
            if let Some(path) = report {
                let file = fs::OpenOptions::new().append(true).create(true).open(&path);
                let mut file = file.with_context(|| format!("cannot open {}", path.display()))?;
                file.write_all(report::report(&audit).as_bytes())?;
            }
            let requirements: Vec<Value> = audit
                .proven()
                .into_iter()
                .map(|(p, m, by)| json!({"piece": p.name, "name": m.name, "what": m.what, "proven_by": by}))
                .collect();
            let proven = requirements.iter().filter(|r| !r["proven_by"].is_null()).count();
            // To prove nothing is not enough to call the work complete.
            let aimless = audit.prove && requirements.is_empty();
            let (weak_spots, unnoticed) =
                (audit.weak_spots(), (audit.unnoticed, audit.excused, audit.untried));
            let Audit { puzzle, unseen, skipped, weak, fixed, notes, prove, .. } = audit;
            if hook {
                if puzzle.problems.is_empty() && unseen.is_empty() {
                    return Ok(ExitCode::SUCCESS);
                }
                let mistakes =
                    puzzle.problems.iter().map(|(name, problem)| format!("mistake  {name}: {problem}"));
                return Ok(not_finished(
                    mistakes.chain(unseen.iter().map(|w| format!("unseen   {w}"))),
                    &dir,
                ));
            }
            let gaps = puzzle.gaps(review);
            let wrong = !puzzle.problems.is_empty() || !unseen.is_empty();
            let open = complete && (aimless || !(gaps.is_empty() && skipped.is_empty()));
            let failed = wrong || open;
            if json {
                let pairs = |list: &[(String, String)], key: &str| -> Vec<Value> {
                    list.iter().map(|(name, what)| json!({"piece": name, key: what})).collect()
                };
                let out = json!({
                    "ok": !failed,
                    "complete": !wrong && gaps.is_empty(),
                    "mistakes": pairs(&puzzle.problems, "problem"),
                    "missing": gaps.iter().map(ToString::to_string).collect::<Vec<_>>(),
                    "requirements": requirements,
                    "unseen": unseen,
                    "not_run": pairs(&skipped, "command"),
                    "weak": pairs(&weak, "command"),
                    "fixed": pairs(&fixed, "command"),
                    "dated": pairs(&puzzle.dated, "what"),
                    "unnoticed": unnoticed.0,
                    "excused": unnoticed.1,
                    "untried": unnoticed.2,
                    "notes": notes,
                    "pieces": puzzle.pieces.len(),
                    "quotes": puzzle.quotes,
                });
                println!("{out:#}");
                return Ok(if failed { ExitCode::FAILURE } else { ExitCode::SUCCESS });
            }
            for (name, problem) in &puzzle.problems {
                println!("mistake  {name}: {problem}");
            }
            for gap in &gaps {
                println!("missing  {gap}");
            }
            for what in &unseen {
                println!("unseen   {what}");
            }
            for (name, command) in &skipped {
                println!(
                    "not run  {name}: `{command}`. Read it, then allow it with --run, or all proofs with --prove"
                );
            }
            for (name, command) in &weak {
                println!("weak     {name}: `{command}` also passes without the change");
            }
            for (name, command) in &fixed {
                println!("fixed    {name}: `{command}` no longer succeeds, so the bug is gone");
            }
            for (name, what) in puzzle.dated.iter().collect::<BTreeSet<_>>() {
                println!("dated    {name} {what}");
            }
            for note in &notes {
                println!("note     {note}");
            }
            println!("{} quotes found in their files", puzzle.quotes);
            if aimless {
                println!("nothing to prove: no piece says in '## Must' what the work has to do");
            } else if !requirements.is_empty() {
                let hint = if proven == 0 { ". Run the proofs with --prove" } else { "" };
                let hint = if prove { "" } else { hint };
                println!("{proven} of {} requirements proven{weak_spots}{hint}", requirements.len());
            }
            if open {
                println!("not complete: {} missing, {} not run", gaps.len(), skipped.len());
            }
            if failed {
                return Ok(ExitCode::FAILURE);
            }
            if gaps.is_empty() {
                println!("complete: {} pieces fit", puzzle.pieces.len());
            }
        }
        Command::Hook { dir, root } => {
            let mut input = String::new();
            std::io::stdin().read_to_string(&mut input)?;
            let rules = Rules { since: Some("HEAD".into()), agent: agent(&root), ..Rules::default() };
            match hook::hook(&input, &audit::audit(&dir, Some(&root), &rules)?, &dir, &root)? {
                Answer::Fine => {}
                Answer::Begin => {
                    // Claude Code gives this to the agent.
                    let inside = dir.strip_prefix(&root).unwrap_or(&dir);
                    println!("{}", enforce::rule(&inside.to_string_lossy().replace('\\', "/")));
                }
                Answer::Back(found) => return Ok(not_finished(found.into_iter(), &dir)),
                Answer::GaveUp(found) => {
                    let text = format!(
                        "datapuzz: Claude finished without a record of all its work, although it was asked for it:\n{}\n\
                         Ask Claude to explain this in {}, or undo it. The check before a commit still counts it.",
                        found.join("\n"),
                        dir.display()
                    );
                    // Claude Code shows this to the person.
                    println!("{}", json!({ "systemMessage": text }));
                }
            }
        }
        Command::List { dir, root } => {
            let puzzle = Puzzle::load(&dir, root.as_deref())?;
            for p in puzzle.live() {
                let about = p.text.lines().chain(p.body.iter().map(|(_, t)| t.as_str())).next().unwrap_or("");
                println!("{}: {}", headline(p), about.lines().next().unwrap_or(""));
                for other in puzzle.live().filter(|o| o.targets(Rel::Contradicts).any(|t| t == p.name)) {
                    println!("    WARNING: {} contradicts this", other.name);
                }
            }
            for (name, problem) in &puzzle.problems {
                println!("WARNING {name}: {problem}");
            }
        }
        Command::Report { dir, rules } => print!("{}", report::report(&rules.audit(&dir)?)),
        Command::Seal { dir, root } => {
            for name in seal::seal(&dir, root.as_deref())? {
                println!("recorded {name}");
            }
            println!("head {}", record::Record::load(&dir)?.head);
        }
        Command::Read { dir, root, guide } => {
            if guide {
                let guide = dir.join("README.md");
                let text = fs::read_to_string(&guide);
                println!(
                    "{}\n",
                    text.with_context(|| format!("cannot read {}", guide.display()))?.trim_end()
                );
                println!("# The pieces in {}\n", dir.display());
            }
            let puzzle = Puzzle::load(&dir, root.as_deref())?;
            for (name, problem) in &puzzle.problems {
                println!("mistake  {name}: {problem}");
            }
            for gap in puzzle.gaps(false) {
                println!("missing  {gap}");
            }
            for p in puzzle.live() {
                println!("\n# {}", headline(p));
                for (rel, word) in [(Rel::Agrees, "agrees with"), (Rel::Contradicts, "contradicts")] {
                    for target in p.targets(rel) {
                        println!("{word} {target}");
                    }
                }
                for (key, value) in &p.extra {
                    println!("{key}: {value}");
                }
                if !p.text.is_empty() {
                    println!("{}", p.text);
                }
                for (field, text) in &p.body {
                    println!("{field}: {text}");
                }
                for f in &p.fields {
                    println!("field {}: {}", f.name, f.about);
                }
                for m in &p.must {
                    println!("must {}: {}", m.name, m.what);
                }
                for b in &p.basis {
                    println!("- {b}");
                }
            }
        }
        Command::Run { author, command, dir, key } => {
            let run = gate::run(Path::new("."), &dir, &author, key.as_deref(), &command)?;
            for what in &run.outside {
                println!("warning  {what}: changed in the project itself while {author} ran");
            }
            if !run.outside.is_empty() {
                println!("Either {author} went around its copy, or somebody else worked there. Look at it.");
            }
            match run.outcome {
                Outcome::Accepted(files) => files.iter().for_each(|f| println!("accepted {f}")),
                Outcome::Rejected(problems, copy) => {
                    problems.iter().for_each(|p| println!("rejected {p}"));
                    println!("Nothing was taken over. The work is in {}", copy.display());
                    return Ok(ExitCode::FAILURE);
                }
            }
        }
        Command::Key { author, file } => {
            println!("{}", sign::new_key(&author, &file)?);
            eprintln!("Add this line to your signers file, and keep {} secret.", file.display());
        }
        Command::Sign { key, pieces } => {
            let path = key;
            let key = sign::read_key(&path)?;
            if !key.is_post_quantum() {
                eprintln!("{} is an old key, which a quantum computer could break.", path.display());
            }
            for piece in pieces {
                println!("Created {}", sign::sign(&key, &piece)?.display());
            }
        }
        Command::Export { dir, root } => {
            let puzzle = Puzzle::load(&dir, root.as_deref())?;
            if let Some((name, problem)) = puzzle.problems.first() {
                bail!("fix the mistakes first (datapuzz check), such as {name}: {problem}");
            }
            println!("{:#}", puzzle.export().map_err(|e| anyhow!(e))?);
        }
    }
    Ok(ExitCode::SUCCESS)
}
