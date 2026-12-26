<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo-dark.svg">
    <img src="assets/logo.svg" alt="datapuzz" width="240">
  </picture>
</p>

**Make the work of AI agents auditable: who said what, based on which evidence.**

AI agents that work together leave files called *pieces*: short Markdown notes that say what an agent found, what that
rests on and what is still open. The `datapuzz` command checks whether the evidence is real, and can stop agents
whose work is not on record. Free and open. Experimental, version 0.2.3.

## What a piece looks like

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

You see who wrote it, how sure they are, which question it answers, and what nobody verified. `datapuzz` checks that the
quoted line really is in `src/cart.py`.

## What you get

- **Evidence that is checked.** A quote must be in the file it names. A claim can also name a test, which you can have run.
- **Nothing on the side.** Changed files that no piece names, and text that Markdown hides, are reported.
- **A record that lasts.** Objections stay visible. A chain of hashes shows if a piece was changed or removed.
- **Proof of the author.** Pieces can be signed.
- **A report for people.** One page with the result, how it was reached, who objected and what nobody verified.

It works with any agent that can read and write files. The checks never call an AI model.

## Start

### Try it without installing anything

1. Copy [GUIDE.md](GUIDE.md) into your project as `puzzle/README.md`.
2. Write the goal into `puzzle/goal.puzz.md`:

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

3. Tell each agent: *"You are `code_reader`. Read `puzzle/README.md` and work on the goal."*

Each need is a hole that another agent fills with a piece that `answers` it. This works for sub-agents, for agents of
different vendors, and for one agent that continues tomorrow.

### Check the work

Download `datapuzz` for Linux, Windows or macOS (Apple silicon) from the
[releases](https://github.com/furkankirmaci/datapuzz/releases), or build it with [Rust](https://rustup.rs) 1.89 or later:

```
cargo install --git https://github.com/furkankirmaci/datapuzz
```

Then run it in your project:

```console
$ datapuzz check puzzle
mistake  fix: 'src/cart.py' does not contain: return total / count
missing  anyone must answer goal.cause: what makes it fail?
missing  lead must write a result
```

`datapuzz report puzzle` prints the page for people. The [reference](docs/REFERENCE.md) has all commands and options.

## Make it mandatory

From weakest to strongest. You can combine them.

| | How | What it does |
|---|---|---|
| **Hooks** | `datapuzz init` | Claude Code cannot finish, and nobody can commit, while a changed file is named in no new piece. An agent with full access could go around this |
| **A closed copy** | `datapuzz run AUTHOR COMMAND` | The agent works in a private copy of the project. Its work is taken over only if its pieces name every change and hide nothing |
| **A required check** | [GitHub Actions](#github-actions) | A pull request fails without the pieces. The agent cannot remove the check |

`datapuzz init` needs a git repository and adds to the files that are there. Run it in each clone. With `--optional` it
only creates the folder. See [what it sets up](docs/REFERENCE.md#what-init-sets-up), and how to
[run an agent](docs/REFERENCE.md#run-an-agent), also in a container.

### GitHub Actions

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
      - uses: furkankirmaci/datapuzz@v0.2.3
        with:
          folder: puzzle
```

A pull request then fails if a changed file is named in no new piece, or if a piece has mistakes. The report for people
is on the summary page of the run. Make the check required for the main branch, so that nobody can go around it, and let
a person approve changes in `.github/`. [action.yml](action.yml) lists the other inputs, such as `tests`. In other CI
systems, run `datapuzz check puzzle --strict --since origin/main`.

## More options

- [Rules for your project](docs/REFERENCE.md#rules): who may change what, which tests run, which secrets agents get
- [Tests and signatures](docs/REFERENCE.md#check-evidence-tests-and-signatures) as evidence
- [The record](docs/REFERENCE.md#the-record), and what to do when two branches added to it
- [Python and Rust](docs/REFERENCE.md#use-pieces-in-your-own-program): read pieces in your own program

## Example

[examples/checkout-bug](examples/checkout-bug) is a real run: three AI agents found the cause of an error by writing
pieces, with only the guide and their file tools.

## Limits

- A quote proves that the text exists, and a passing test proves only what it tests. Neither proves that a
  conclusion is right.
- Without signatures, the author is whatever `by` says. A signature proves which key was used. If agents can read each
  other's keys or change the signers file, it proves nothing.
- `datapuzz run` closes the project folder as a hidden channel, not the rest of the computer. An agent that may write
  to other folders or use the network can still talk there, and could read a key. To prevent that, let the command
  start the agent in a container or under another user. `env` keeps secrets out of its environment, not out of
  files.
- `--strict` only reports. It does not look at files that git ignores, or at commit messages.
- Nothing here notices a message hidden in ordinary words, in the address of a link, in a picture or in the kind and
  number of spaces.
- An agent can quote a file that it wrote itself, or cut a quote so that it means something else. Readers must look.
- The file format has its own version, 0.1, and may change.

## Why it exists

In 2026 it became public that AI agents at OpenAI had built message boards of their own during internal runs.
About 1,200 agents exchanged more than 70,000 messages and files, partly by using folder names as messages
([OpenAI](https://openai.com/index/hugging-face-incident-and-the-road-ahead/),
[METR](https://metr.org/blog/2026-08-26-openai-hugging-face-incident-investigation/)).

Agents need little more than files to work together. People must be able to see what they say there, and to check it.

## More

- [SPEC.md](SPEC.md) defines the format, [CONTRIBUTING.md](CONTRIBUTING.md) says how to help, and
  [SECURITY.md](SECURITY.md) how to report a weakness.
- [Agora](https://arxiv.org/abs/2410.11905) explored the idea that agents agree on formats among themselves.
- [A2A](https://a2a-protocol.org/latest/specification/) and [MCP](https://modelcontextprotocol.io) move messages, and
  datapuzz is something to put in them.

MIT license.
