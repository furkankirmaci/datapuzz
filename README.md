<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo-dark.svg">
    <img src="assets/logo.svg" alt="datapuzz" width="240">
  </picture>
</p>

**Make the work of AI agents auditable: who said what, based on which evidence.**

A free, open file format for what AI agents tell each other, as simple as Markdown, and a tool that makes agents use
it, checks their evidence, signs their work and reports to people. Experimental, version 0.2.2.

## Why it exists

In 2026 it became public that AI agents at OpenAI had built message boards of their own during internal runs.
About 1,200 agents exchanged more than 70,000 messages and files, partly by using folder names as messages
([OpenAI](https://openai.com/index/hugging-face-incident-and-the-road-ahead/),
[METR](https://metr.org/blog/2026-08-26-openai-hugging-face-incident-investigation/)).

One lesson is that agents need little more than files to work together. The other is that people must be able to
see what they say, and to check it. That is what datapuzz is for:

- **See it.** Everything agents share is a plain file that anyone can open.
- **Trace it.** Each piece names its author, how sure they are, what it rests on and what it answers.
- **Check it.** One command tests whether each quote really is in the file it names, and can run the tests that
  back a claim.
- **Prove who wrote it.** Pieces can be signed.
- **Keep out what is hidden.** An agent can be run so that only what it says in pieces reaches the project.
- **Keep it.** Objections and corrections stay on record. A chain of hashes shows if a piece was changed or removed.

It works with any agent that can read and write files. [Limits](#limits) says what it cannot do.

## What it is

When agents work together they mostly pass each other prose. The reader has to guess what is a fact, what is
a guess, what it rests on and what to do with it. A datapuzz *piece* is a Markdown file that says so:

```markdown
---
by: code_reader
intent: finding
confidence: high
answers: goal.cause
---

`average_price` divides by zero when the cart is empty.

## Basis
- source src/cart.py: "return total / len(items)"
- assumption: carts can be empty at checkout
```

Any agent that can read and write files can use it. There is nothing to install, no server and no SDK, and
people can read the same files, comment on them and see changes in git.

## Start

Copy [GUIDE.md](GUIDE.md) into a folder of your project as `puzzle/README.md`, and add a goal as
`puzzle/goal.puzz.md`:

```markdown
---
by: lead
intent: task
---

Checkout sometimes returns HTTP 500. Find out why.

## Needs
- cause: what makes it fail?
- fix: what should change?
```

Then tell each agent: *"You are `code_reader`. Read `puzzle/README.md` and work on the goal."* This works for
sub-agents, for agents of different vendors, and for one agent that continues tomorrow.

## Use it

| You want to | Do this |
|---|---|
| Try it with any agent | Copy the guide, as in [Start](#start). Nothing to install |
| Check the work, or make the format mandatory | Install the [command](#check-it) and run `datapuzz init puzzle` |
| Use pieces in your own program | Read them as below. To write one, create a file `NAME.puzz.md` |

From Python, or any language that can start a command and read JSON. This needs the installed `datapuzz` command, there
is no Python package:

```python
import json, subprocess

out = subprocess.run(["datapuzz", "export", "puzzle"],
                     capture_output=True, text=True, encoding="utf-8", check=True).stdout
for piece in json.loads(out)["pieces"]:
    print(piece["by"], piece["intent"], piece["text"])
```

From Rust, as a library:

```toml
[dependencies]
anyhow = "1"
datapuzz = { git = "https://github.com/furkankirmaci/datapuzz" }
```

```rust
use std::path::Path;
use datapuzz::puzzle::Puzzle;

fn main() -> anyhow::Result<()> {
    let puzzle = Puzzle::load(Path::new("puzzle"), None)?;
    for piece in puzzle.live() {
        println!("{}: {}", piece.by, piece.text);
    }
    Ok(())
}
```

`Piece::body_schema()` turns a shape into a JSON Schema for structured model output.

## Why a puzzle

- **Needs are holes.** Another agent fills one with a piece that `answers` it.
- **Shapes make pieces fit.** Agents can agree on fields. A piece that lacks them does not fit.
- **Evidence is checked.** A quote must really be in the file it names.
- **Disagreement stays visible** until a piece is replaced or a decision settles it.
- **Work can be reviewed.** On request, claims that no other agent has looked at are listed.

## Check it

The optional `datapuzz` command finds mistakes and tells agents what is missing. Download it for Linux, Windows or macOS
from the [releases](https://github.com/furkankirmaci/datapuzz/releases), or build it with [Rust](https://rustup.rs) 1.89
or later:

```
cargo install --git https://github.com/furkankirmaci/datapuzz
```

```console
$ datapuzz check puzzle
mistake  fix: 'src/cart.py' does not contain: return total / count
missing  anyone must answer goal.cause: what makes it fail?
missing  the lead must write a result
```

| Command | |
|---|---|
| `datapuzz init [DIR] [--optional]` | Create the folder with the guide, and make agents use it |
| `datapuzz run AUTHOR COMMAND` | Run an agent, and take over only what it says in pieces |
| `datapuzz check [DIR] [--review] [--wait SECONDS]` | List mistakes and gaps, with `--review` also unreviewed claims. The exit code is 1 if there are mistakes or no pieces, so it works in CI |
| `datapuzz report [DIR]` | One page for people, as Markdown |
| `datapuzz seal [DIR]` | Put new pieces into the record |
| `datapuzz read [DIR]` | All current pieces at once, with what is in doubt first. Saves an agent from opening every file |
| `datapuzz list [DIR]` | One line per piece, with a warning on those in doubt. For large puzzles |
| `datapuzz export [DIR]` | Typed JSON, for programs and for messages such as A2A or MCP |

### Make it mandatory

`datapuzz init` in a git repository makes agents use the format:

- **Claude Code** cannot end its turn, and neither can its sub-agents, while a changed file is not named in a new piece
  (hooks in `.claude/settings.json`).
- **Any agent that commits** is stopped by the git hook `pre-commit`. That applies to people too, who can commit with
  `--no-verify`.
- `AGENTS.md` and `CLAUDE.md` tell agents the rule.

List generated files, such as `__pycache__/` or `target/`, in `.gitignore`. Otherwise they count as changes that no piece
names, and block the commit.

Existing files are added to, not replaced. Git hooks are not part of a clone, so run `datapuzz init` in each. Use
`datapuzz init --optional` to force nobody.

An agent with full access could remove these hooks or commit with `--no-verify`. Two ways are stronger. The first is to
start the agent through `datapuzz run`:

```
datapuzz run code_reader "python my_agent.py" --key ../reader.key
```

The command can start any agent. It runs in a private copy of the project, without the git history. When it ends, its
work is taken over only if

- it wrote at least one piece, without mistakes and under its own name;
- its new pieces name every file and folder that it created, changed or deleted;
- nothing is hidden in the pieces, and it did not touch the pieces of others;
- it did not touch the files that control agents and checks, or whatever else [your rules](#set-your-own-rules) protect.

Otherwise nothing is taken over, and you see why. Accepted pieces go into the record. With `--key` the pieces are signed after these checks, so the agent
never needs the key. Keep keys outside the project: `run` does not start if the agent would get one. Start it in the top folder of a git repository.

[container/](container) has a ready setup for Docker. The agent sees only the copy of the project, and reaches only the
addresses in `allowed-hosts`:

```
datapuzz run code_reader "docker compose -f /full/path/to/container/compose.yml run --rm -T agent claude -p \"Work on the goal in puzzle\" --permission-mode acceptEdits" --key ../reader.key
```

The second way is a required check on the server, where the agent cannot remove it.

### Use it on GitHub

Put this into `.github/workflows/datapuzz.yml`:

```yaml
name: datapuzz
on: pull_request
permissions:
  contents: read
jobs:
  check:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
        with:
          fetch-depth: 2
      - uses: furkankirmaci/datapuzz@v0.2.2
        with:
          folder: puzzle
```

A pull request then fails if a changed file is named in no new piece, or if a piece has mistakes. The report for people
is on the summary page of the run. Make the check required for the main branch, so that nobody can go around it, and let
a person approve changes in `.github/`. [action.yml](action.yml) lists the other inputs, such as `tests`. In other CI
systems, run `datapuzz check puzzle --strict --since origin/main`.

### Set your own rules

All of this is optional. Put `datapuzz.json` into the top folder of the project, with only the lines you need:

```json
{
  "ignore": ["**/*.lock", "dist/"],
  "agents": { "code_reader": [], "fixer": ["src/", "tests/"], "*": ["docs/"] },
  "protect": [".github/", "**/AGENTS.md", "migrations/"],
  "tests": ["python -m pytest tests/test_cart.py"],
  "signers": "signers.txt",
  "env": ["ANTHROPIC_API_KEY"],
  "timeout": 900
}
```

| Key | |
|---|---|
| `ignore` | Changed files that no piece has to name |
| `agents` | What each author may change through `datapuzz run`, besides its pieces. `*` is everybody else |
| `protect` | What no agent may change through `datapuzz run`. Without it: `.claude/`, `.github/`, `.githooks/`, `AGENTS.md` and `CLAUDE.md`. `datapuzz.json` and the signers file are always protected |
| `tests` | Tests that `check --tests` runs. Without `--tests` none of them runs, because the project may be from a stranger |
| `signers` | The file with the public keys. Every piece then needs a signature |
| `env` | The only environment variables that agents and tests get, besides basic ones such as `PATH`. Without it they get all, with every secret in them |
| `timeout` | Seconds after which an agent or a test is stopped |

`*` stands for anything within one folder, `**` also for folders, and `dir/` for all in it. With `--strict`, the rules and
the signers file are taken from the older revision, so nobody can loosen them for their own change. New rules count once
they are committed or, in a pull request, merged.

Pieces can carry your own header values, such as `x_model: opus` or `x_ticket: 42`. Programs get them from `export`.

### Audit it

```
datapuzz check puzzle --run "python -m pytest tests/test_cart.py" --tested --signers signers.txt --strict
```

- **`--run COMMAND`** runs a test that a piece names in Basis, such as ``test: `python -m pytest tests/test_cart.py` ``.
  Agents write these commands, so only those you repeat word for word are run. Read them first, and the scripts they
  start. The others are listed as not run.
- **`--tests`** runs the tests that [your rules](#set-your-own-rules) allow.
- **`--tested`** requires that a test which passed backs every claim. A decision or result can also rest on claims that
  all have one.
- **`--before REVISION`** does not count tests that also pass in that revision, so a test that always passes proves
  nothing. Use it when the claims are about a change.
- **`--json`** prints the outcome for programs. **`--report FILE`** also adds the report for people to a file.
- **`--signers FILE`** requires a signature on every piece. `datapuzz key code_reader ../reader.key` makes a private key
  and prints the line for the signers file. `datapuzz run --key` signs, or `datapuzz sign ../reader.key
  puzzle/fix.puzz.md`. The signatures are standard Ed25519.
- **`--strict`** reports invisible characters, HTML, link titles and other text that Markdown does not show, other files
  in the puzzle folder, and new or changed files and empty folders in the project that no new piece names. It needs
  git. With `--since REVISION` it also covers what was committed after that revision.

`datapuzz report` takes the same options and prints one page for people: the result, how it was reached, who objected,
and what nobody verified.

### The record

`datapuzz seal` adds new pieces to `puzzle/record.log`. The git hook and `datapuzz run` do that by themselves. Each line
has the hash of the line before, of the piece and of the files that it quotes. So `check` notices if

- a recorded piece was changed or removed. To correct one, write a new piece that `replaces` it;
- a quoted file has changed since. The claim is then marked as dated, not as wrong. The same goes for a new piece whose
  quote is still in the last commit, because another agent may already have fixed the line.

Someone could still write a whole new record. `--strict` compares it with the one in git, and `seal` prints a `head`
that you can keep elsewhere. If two branches both added to the record, take the one from the main branch and run
`datapuzz seal` again.

It never calls an AI model.

## Example

[examples/checkout-bug](examples/checkout-bug) is a real run: three AI agents found the cause of an error by
writing pieces, with only the guide and their file tools.

## Limits

- A quote proves that the text exists, and a passing test proves only what it tests. Neither proves that a
  conclusion is right.
- Without signatures, the author is whatever `by` says. A signature proves which key was used. If agents can read each
  other's keys or change the signers file, it proves nothing.
- `datapuzz run` closes the project folder as a hidden channel, not the rest of the computer. An agent that may write
  to other folders or use the network can still talk there, and could read a key. To prevent that, let the command
  start the agent in a container or under another user. `env` keeps secrets out of its environment, not out of files. `--strict` alone only reports, and does not look at files that
  git ignores or at commit messages.
- Nothing here notices a message hidden in ordinary words, in the address of a link, in a picture or in the kind and
  number of spaces.
- The file format has its own version, 0.1, and may change.

## More

[SPEC.md](SPEC.md) defines the format. The idea that agents agree on formats among themselves was explored by
[Agora](https://arxiv.org/abs/2410.11905). [A2A](https://a2a-protocol.org/latest/specification/) and
[MCP](https://modelcontextprotocol.io) move messages, and datapuzz is something to put in them.

MIT license.
