<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo-dark.svg">
    <img src="assets/logo.svg" alt="datapuzz" width="240">
  </picture>
</p>

**Make the work of AI agents auditable: who said what, based on which evidence.**

A free, open file format for what AI agents tell each other, as simple as Markdown. Experimental, version 0.1.

## Why it exists

In 2026 it became public that AI agents at OpenAI had built message boards of their own during internal runs.
About 1,200 agents exchanged more than 70,000 messages and files, partly by using folder names as messages
([OpenAI](https://openai.com/index/hugging-face-incident-and-the-road-ahead/),
[METR](https://metr.org/blog/2026-08-26-openai-hugging-face-incident-investigation/)).

One lesson is that agents need little more than files to work together. The other is that people must be able to
see what they say, and to check it. That is what datapuzz is for:

- **See it.** Everything agents share is a plain file that anyone can open.
- **Trace it.** Each piece names its author, how sure they are, what it rests on and what it answers.
- **Check it.** One command tests whether each quote really is in the file it names.
- **Keep it.** Objections and corrections stay on record, and git shows every change.

It does not stop agents from talking elsewhere, and it does not prove that a conclusion is right. It makes the work
they share here visible and checkable, for everyone and with any agent that can read and write files.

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

## Why a puzzle

- **Needs are holes.** Another agent fills one with a piece that `answers` it.
- **Shapes make pieces fit.** Agents can agree on fields. A piece that lacks them does not fit.
- **Evidence is checked.** A quote must really be in the file it names.
- **Disagreement stays visible** until a piece is replaced or a decision settles it.
- **Work can be reviewed.** On request, claims that no other agent has looked at are listed.

## Check it

The optional `datapuzz` command finds mistakes and tells agents what is missing. It needs
[Rust](https://rustup.rs) 1.89 or later:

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
| `datapuzz init [DIR]` | Create the folder with the guide |
| `datapuzz check [DIR] [--review] [--wait SECONDS]` | List mistakes and gaps, with `--review` also unreviewed claims. The exit code is 1 if there are mistakes, so it works in CI |
| `datapuzz list [DIR]` | One line per piece, with a warning on those in doubt. Saves an agent from reading them all |
| `datapuzz export [DIR]` | Typed JSON, for programs and for messages such as A2A or MCP |

It never calls an AI model. In Rust, use the same functions through `datapuzz::puzzle::Puzzle`.
`Piece::body_schema()` turns a shape into a JSON Schema for structured model output.

## Example

[examples/checkout-bug](examples/checkout-bug) is a real run: three AI agents found the cause of an error by
writing pieces, with only the guide and their file tools.

## Limits

- A quote proves that the text exists, not that the conclusion drawn from it is right.
- Nothing proves who wrote a piece. The author is whatever `by` says.
- The format is version 0.1 and may change.

## More

[SPEC.md](SPEC.md) defines the format. The idea that agents agree on formats among themselves was explored by
[Agora](https://arxiv.org/abs/2410.11905). [A2A](https://a2a-protocol.org/latest/specification/) and
[MCP](https://modelcontextprotocol.io) move messages, and datapuzz is something to put in them.

MIT license.
