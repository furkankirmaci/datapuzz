use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant, SystemTime};

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand};
use datapuzz::piece::Rel;
use datapuzz::puzzle::Puzzle;

/// Objects that AI agents share as Markdown files, and that fit together like a puzzle.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Create a puzzle folder with the guide for agents in it
    Init {
        #[arg(default_value = "puzzle")]
        dir: PathBuf,
    },
    /// Report mistakes, and what is still missing. Fails if there are mistakes
    Check {
        #[arg(default_value = "puzzle")]
        dir: PathBuf,
        /// Folder that quoted file paths start from. By default the current one, then the one DIR is in
        #[arg(long)]
        root: Option<PathBuf>,
        /// Also list claims that no other agent has reviewed
        #[arg(long)]
        review: bool,
        /// First wait up to this many seconds for a file in the folder to change
        #[arg(long, default_value_t = 0)]
        wait: u64,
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

fn main() -> Result<ExitCode> {
    match Cli::parse().command {
        Command::Init { dir } => {
            let guide = dir.join("README.md");
            if guide.exists() {
                bail!("{} already exists", guide.display());
            }
            fs::create_dir_all(&dir)?;
            fs::write(&guide, include_str!("../GUIDE.md"))?;
            println!("Created {}. Tell your agents to read it.", guide.display());
        }
        Command::Check { dir, root, review, wait } => {
            let (before, end) = (snapshot(&dir)?, Instant::now() + Duration::from_secs(wait));
            while Instant::now() < end && snapshot(&dir)? == before {
                std::thread::sleep(Duration::from_millis(500));
            }
            let puzzle = Puzzle::load(&dir, root.as_deref())?;
            for (name, problem) in &puzzle.problems {
                println!("mistake  {name}: {problem}");
            }
            let gaps = puzzle.gaps(review);
            for gap in &gaps {
                println!("missing  {gap}");
            }
            println!("{} quotes found in their files", puzzle.quotes);
            if !puzzle.problems.is_empty() {
                return Ok(ExitCode::FAILURE);
            }
            if gaps.is_empty() {
                println!("complete: {} pieces fit", puzzle.pieces.len());
            }
        }
        Command::List { dir, root } => {
            let puzzle = Puzzle::load(&dir, root.as_deref())?;
            for p in puzzle.live() {
                let about = p.text.lines().chain(p.body.iter().map(|(_, t)| t.as_str())).next().unwrap_or("");
                let links: BTreeSet<_> = p.targets(Rel::Answers).chain(p.targets(Rel::BasedOn)).collect();
                let links: Vec<_> = links.into_iter().collect();
                let confidence = p.confidence.as_deref().map(|c| format!(", {c}")).unwrap_or_default();
                let to = if links.is_empty() { String::new() } else { format!(" -> {}", links.join(", ")) };
                let intent = format!("{:?}", p.intent).to_lowercase();
                println!(
                    "{} ({intent} by {}{confidence}){to}: {}",
                    p.name,
                    p.by,
                    about.lines().next().unwrap_or("")
                );
                for other in puzzle.live().filter(|o| o.targets(Rel::Contradicts).any(|t| t == p.name)) {
                    println!("    WARNING: {} contradicts this", other.name);
                }
            }
            for (name, problem) in &puzzle.problems {
                println!("WARNING {name}: {problem}");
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
