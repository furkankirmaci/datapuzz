# Reference

All commands and options of `datapuzz`. The [README](../README.md) explains what it is and how to start, and
[SPEC.md](../SPEC.md) defines the file format. `datapuzz COMMAND --help` lists the options of a command.

- [Commands](#commands)
- [What init sets up](#what-init-sets-up)
- [Run an agent](#run-an-agent)
- [Check evidence, tests and signatures](#check-evidence-tests-and-signatures)
- [Rules](#rules)
- [The record](#the-record)
- [Use pieces in your own program](#use-pieces-in-your-own-program)

## Commands

| Command | |
|---|---|
| `datapuzz init [DIR] [--optional]` | Create the folder with the guide, and make agents use it |
| `datapuzz run AUTHOR COMMAND` | Run an agent, and take over only what it says in pieces |
| `datapuzz check [DIR] [--review] [--wait SECONDS]` | List mistakes and gaps, with `--review` also unreviewed claims. The exit code is 1 if there are mistakes or no pieces, so it works in CI. With `--complete` it is also 1 if something is missing or a test was not run |
| `datapuzz report [DIR]` | One page for people, as Markdown |
| `datapuzz seal [DIR]` | Put new pieces into the record |
| `datapuzz read [DIR]` | All current pieces at once, with what is in doubt first. Saves an agent from opening every file |
| `datapuzz list [DIR]` | One line per piece, with a warning on those in doubt. For large puzzles |
| `datapuzz export [DIR]` | Typed JSON, for programs and for messages such as A2A or MCP |
| `datapuzz key AUTHOR FILE` | Make a private key, and print the line for the signers file |
| `datapuzz sign KEY PIECE...` | Sign pieces with a private key |
| `datapuzz hook [DIR]` | For the hooks of Claude Code, which `init` sets up |

`DIR` is `puzzle` if you leave it out.

## What init sets up

`datapuzz init` in a git repository makes agents use the format:

- **Claude Code** is sent back when it wants to end its turn while a changed file is not named in a new piece
  (hooks in `.claude/settings.json`). After three times without progress it may finish, and you see a warning with
  what is missing. So this is a strong reminder, and the git hook and CI are what stops the change. It answers only for what changed since your prompt, not for what you changed
  before. Until it has explained its own changes, they still count in later turns, and so does what you change meanwhile.
  A sub-agent is sent back once, since some cannot write. After that the main agent answers for its changes.
- **Any agent that commits** is stopped by the git hook `pre-commit`. That applies to people too, who can commit with
  `--no-verify`.
- `AGENTS.md` tells agents the rule. Claude Code gets it from the hook at the start of a session, so `CLAUDE.md` only
  points to it.

List generated files, such as `__pycache__/` or `target/`, in `.gitignore`. Otherwise they count as changes that no piece
names, and block the commit.

Existing files are added to, not replaced. Git hooks are not part of a clone, so run `datapuzz init` in each. Use
`datapuzz init --optional` to force nobody.

Whoever works in the project needs the `datapuzz` command. Without it the git hook stops the commit and says where to get
it. The hooks for Claude Code then check nothing, and tell you so. Only a [check in CI](CI.md) does not depend on this.

After an update from 0.2.10 or older, run `datapuzz init` again to get the new hooks, and name the changed
`.claude/settings.json` in a piece. Everybody in the project then needs 0.2.11 or later.

## Run an agent

```
datapuzz run code_reader "python my_agent.py" --key ../reader.key
```

The command can start any agent. It runs in a private copy of the project, without the git history. When it ends, its
work is taken over only if

- it wrote at least one piece, without mistakes and under its own name;
- its new pieces name every file and folder that it created, changed or deleted. To quote a file that was there before
  is not enough: the piece must say what changed. Nor is a `task`, which only asks for it;
- they also name files that only became executable, or no longer are. Windows does not have this;
- nothing is hidden in the pieces, and it did not touch the pieces of others;
- it did not touch the files that control agents and checks, or whatever else [your rules](#rules) protect.

Otherwise nothing is taken over, and you see why. `check --strict` in the copy, and so the hook for Claude Code, already
tells the agent of a protected file that it changed, so that it can undo this. Accepted pieces go into the record. Start the command in the top folder of a git
repository.

An agent that is not in a container can still write to the project itself, by its full path. So `run` compares the project
before and after, and prints a `warning` for each file that changed there, also for the last commit and for the hooks,
the settings and the ignore list of git. Work that other `run`s took over in the meantime does not count: they list it in
`.git/datapuzz-taken.log`. An agent that goes around its copy could write to that list too. `run` cannot tell the agent
from people who worked at the same time, so it only warns: the exit code stays the same, and nothing is undone. It does not see files that git ignores,
other folders, or what a program that the agent left behind does later.

With `--key` the pieces are signed after these checks, so the agent never needs the key. If signatures are required,
`check` in the copy only notes that the new pieces of the agent are not signed yet. A key that cannot be read stops
`run` before the agent starts. Keep keys outside the project: `run` does not start either if the agent would get one.

[container/](../container) has a ready setup for Docker. The agent sees only the copy of the project, and reaches only the
addresses in `allowed-hosts`:

```
datapuzz run code_reader "docker compose -f /full/path/to/container/compose.yml run --rm -T agent claude -p \"Work on the goal in puzzle\" --permission-mode acceptEdits" --key ../reader.key
```

The container has `datapuzz` too, for the hook that `datapuzz init` sets up. After an update of datapuzz, change its
version in `container/Dockerfile`, and start the agent once with `run --build --rm` in place of `run --rm`.

## Check evidence, tests and signatures

```
datapuzz check puzzle --run "python -m pytest tests/test_cart.py" --tested --signers signers.txt --strict
```

- **`--run COMMAND`** runs a test that a piece names in Basis, such as ``test: `python -m pytest tests/test_cart.py` ``.
  Agents write these commands, so only those you repeat word for word are run. Read them first, and the scripts they
  start. The others are listed as not run.
- **`--tests`** runs the tests that [your rules](#rules) allow.
- **`--prove`** runs every proof. See [below](#prove-that-the-work-is-right).
- **`--tested`** requires that a test which passed backs every claim. A decision or result can also rest on claims that
  all have one.
- **`--before REVISION`** does not count tests that also pass in that revision, so a test that always passes proves
  nothing. Use it when the claims are about a change. With `--strict`, this is done without being asked for new pieces that
  say that they changed code, in the revision of `--since`.
- **`--complete`** fails also if something is missing, such as a result or the end of an objection, or if a test was not
  run. Use it where the work must be finished, such as before a merge. Every test that a current piece names must then be
  allowed, with `--run` or by the rules with `--tests`. With `--strict`, those are the rules from before the change, so
  allow a new command in an earlier change, or let agents name one that stays the same, such as `python -m pytest`.
- **`--json`** prints the outcome for programs. **`--report FILE`** also adds the report for people to a file.
- **`--signers FILE`** requires a signature on every piece. `datapuzz key code_reader ../reader.key` makes a private key
  and prints the line for the signers file. `datapuzz run --key` signs, or `datapuzz sign ../reader.key
  puzzle/fix.puzz.md`. Each signature has two halves, and both must be right: ML-DSA-65
  (FIPS 204), which also holds against quantum computers, and Ed25519. See how to [replace old keys](#replace-old-keys).
- **`--strict`** reports invisible characters, HTML, link titles, YAML comments and other text that a page does not show,
  a puzzle folder that is a link, other files in it, and new or changed files and empty folders in the project that no new piece names. A `task` does not
  count, because it only asks for a change. Before the first commit of a repository there is nothing to compare, so files
  are not checked then. It needs
  git. With `--since REVISION` it also covers what was committed after that revision. For a branch,
  that is `$(git merge-base origin/main HEAD)`: with `origin/main` alone, what others did there would count too.
  Notes name what no program can decide, for readers to look at: changed code that no proof or test shows to be right, and
  text files that a piece quotes as evidence although they are as new as the piece itself.

A ``bug-test: `COMMAND` `` shows a bug, so it succeeds while the bug is there. If it no longer does, `check` runs it in
the revision of `--before`, or else of `--since`, or else in the last commit. If it succeeds there, it is listed as
`fixed` and backs its claim. If not, it is a mistake, unless the piece was in that revision already. Older pieces can have
a `test:` in its place, which fails once the bug is fixed. Their author replaces them with a new piece that has a
`bug-test:`.

`datapuzz report` takes the same options and prints one page for people: the result, how it was reached, who objected,
and what nobody verified.

### Prove that the work is right

A piece can say what the work has to do, one line each, and prove it:

```markdown
## Must
- empty: an empty cart costs 0
- input: a price below 0 raises ValueError

## Basis
- source src/cart.py: "if not items: return 0"
- proof empty: `python -c "from src.cart import average_price as a; assert a([]) == 0"`
```

A line without a proof is open, here `input`. `check` lists it as missing, and with `--complete` it fails. Put the lines
into the task if you want to set them yourself. Agents then write ``proof goal.empty: `COMMAND` ``, and cannot change the
task of somebody else.

`datapuzz check --prove` runs all proofs, and prints how many lines are proven. A proof is a mistake

- if it fails,
- if it also passes when the files are empty that its piece quotes, because then it says nothing about that code. Files
  that the command itself names, such as the test, stay as they are. datapuzz looks at this in a copy of the files that git
  knows or does not ignore. If a proof cannot run there, a note says so,
- if its piece quotes no such file,
- if it fails once a comment is added to the code. Then it reads the text instead of running it, or cannot run twice,
- if it is the only one about a file, and takes longer than 10 seconds or fails in that copy. Nobody can see then whether it
  needs the code. If it has to build something first, only the time after that counts. The copy has links to ignored folders of packages: `node_modules`,
  `bower_components`, `.venv`, `venv` and `vendor`. A proof that needs other ignored files, such as a build, fails there,
- if no proof notices a break of a changed line, in a file that a new piece quotes: the line is gone, its condition is the
  opposite, only one side of `a ? b : c` is ever taken, the number in `LIMIT = 10` is another, a decorator such as
  `@login_required` is gone, or an error that the code swallows is thrown,
- or if all proofs of its piece also pass when the code is broken. datapuzz breaks up to 256 changed lines in copies, for
  about half a minute, and some of them in small ways, such as `<` instead of `<=`.
  Lines of tests are left out, also if a piece quotes them.

git tells which lines changed. So a new line counts even if the same text stands elsewhere in the file, and so does a line that
moved. Other spaces alone are no change.

If a line, such as a log message, cannot be proven, the piece says so in Basis: `- unproven src/cart.py:12: REASON`. The
reason is shown as a note, so that a person can judge it, and the last lines count it, as in `2 excused without proof`.

With `--strict` or `--since`, every changed file with code or settings needs a proof too, in a piece that quotes it. If there
can be none, write `- unproven conf.yaml: REASON`. Tests, lock files, plain text and the files under `ignore` in the
[rules](#rules) need none. A file is a test if it is in a folder such as `tests`, or has the name of one and tests something.
A page with a changed script counts as code. If there was no time for all lines, the last line says so, as in
`90 changed lines not tried`, and `--json` has the number as `untried`.

#### Dangerous code

`--prove` also looks at changed lines of Python and JavaScript for code that is wrong almost every time. This is a mistake, and
needs no setting:

| Code | Examples |
|---|---|
| Text that becomes code, a query or a page | `eval(text)`, `pickle.loads`, `shell=True`, ``f"select ... '{name}'"``, `f"<p>{name}</p>"` |
| A value from a request or from `input()` that nobody looked at | It names a file to open, an address to fetch or to send people to, a pattern, or a part of a query |
| Secrets | A password in the code, a token from `random`, MD5 for a password, `==` for a signature |
| Protection that is off or weak | `verify=False`, DES or ECB, a fixed start value, `debug=True`, a session cookie without `httponly` |
| Others | `host.endswith(domain)`, `mktemp`, `forEach(async ...)`, `tarfile` without `filter` |

It follows a value only inside of one function, and goes by names and words. So it misses a lot, and a scanner under `scan` finds
more kinds. A value that went through `escape` earlier in the function is fine in a page. If the code is right all the same, write
`- unproven src/users.py:12: REASON`. For a query, a page and the name of a computer you can also prove it, as in
`- tried src/users.py:12: "x' or '1'='1"`. A reason for the whole file does not count here.

A note lists conditions, errors and assertions that the change took out of a file. No proof can tell if that is right.

If only some breaks of a line go unnoticed, a note names them, as in ``src/cart.py:3: no proof notices if `return 0` becomes
`return 1` ``. Such a case is missing in the proofs, or makes no difference. Notes are not mistakes, but with
`"questions": true` these are.
The last lines count the lines with unnoticed breaks, as in `2 of 2 requirements proven, 4 possible weak spots`, and `--json` has the numbers as `unnoticed` and `excused`.

A proof that takes longer than 5 minutes is stopped and counts as failed. Set another limit with `timeout` in the
[rules](#rules).

With `--complete`, work without any line under `## Must` fails too. The report lists first what is not proven, and says
if only the author of a line proved it.

**Agents write these commands, and `--prove` runs all of them without asking.** They get no environment variables with names
like `TOKEN`, `SECRET` or `API_KEY`. But they run with your rights, and can read and change your files. To prevent that, use a
container with Docker or Podman:

```
datapuzz check puzzle --prove --container python:3.13-slim
```

The proofs then have no network, see only the project without `.git`, and cannot change it. They can still read all files in the project
folder, also those that git ignores, and print what they read. The image needs the programs that the proofs use. Projects set it
once with `container` in their [rules](#rules). Commands that you allow with `--run` or `--tests` run outside, as before. In a check of
somebody else's change use `--strict --since`, as the GitHub action does. Then the rules from before the change count, and the
change cannot take the container away.

A proof covers only the lines that are listed, and only the cases that it tries. Add `--before REVISION` to hear also which
pieces have only proofs that passed before the change. With `--tested` that is a mistake.

### Replace old keys

Keys that datapuzz made before it had ML-DSA have only Ed25519, which a large quantum computer could break. They still
work, and `check` names their authors in a note. To replace one:

1. Make a new key with `datapuzz key code_reader ../reader-new.key`, and add the line to the signers file. Leave the old
   line there. The new one counts once it is committed or, in a pull request, merged.
2. Sign the pieces of this author again, also those in the record: `datapuzz sign ../reader-new.key puzzle/fix.puzz.md`.
   Only the `.sig` files change. Do not sign the pieces of others, or their signatures are lost.
3. Remove the old line from the signers file, and delete the old key. From then on nobody can use it.

Everybody who checks the project, also CI, first needs a version of datapuzz that knows the new keys. Older ones say that
the line in the signers file is wrong. A public key is a line of about 4,000 characters, and a signature has about 7 KB.

The implementation of ML-DSA, the crate [ml-dsa](https://crates.io/crates/ml-dsa), has not been audited independently.
That is one reason for the second half: if one of the two is broken, the other still holds.

## Rules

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
| `agents` | What each author may change, besides its pieces. `*` is everybody else. Counts for `datapuzz run` and [`check --strict`](#agents-in-check---strict) |
| `protect` | What no agent may change through `datapuzz run`. Without it: `.claude/`, `.github/`, `.githooks/`, `AGENTS.md` and `CLAUDE.md`. `datapuzz.json` and the signers file are always protected |
| `tests` | Tests that `check --tests` runs. Without `--tests` none of them runs, because the project may be from a stranger |
| `signers` | The file with the public keys. Every piece then needs a signature |
| `env` | The only environment variables that agents and tests get, besides basic ones such as `PATH`. Without it they get all, with every secret in them |
| `scan` | Commands that look for mistakes, such as ruff or eslint. See [below](#more-checks-with---prove) |
| `independent` | Files that need proofs by two authors. See [below](#more-checks-with---prove) |
| `examples` | `true` if every line under `## Must` needs an example. See [below](#more-checks-with---prove) |
| `questions` | `true` if `--prove` asks for [inputs that often show a mistake](#inputs-that-often-show-a-mistake) |
| `timeout` | Seconds after which an agent or a test is stopped. Without it, only proofs that `--prove` runs have a limit, of 300 seconds |

`*` stands for anything within one folder, `**` also for folders, and `dir/` for all in it. With `--strict`, the rules and
the signers file are taken from the older revision, so nobody can loosen them for their own change. New rules count once
they are committed or, in a pull request, merged.

### More checks with --prove

```json
{
  "scan": ["ruff check --output-format concise --select S,B,BLE src"],
  "independent": ["src/payment/"],
  "examples": true,
  "questions": true
}
```

- **`scan`** runs other tools with `check --prove`, and what they say about a changed line is a mistake. They must be installed, and
  say `FILE:LINE: TEXT`, or a file and then lines such as `3:5 error TEXT`, as ruff and eslint do. If a tool does not
  work, that is a mistake too. A reason settles it: `- unproven FILE:LINE: REASON`. These commands run outside of the
  container, without secrets.
- **`independent`** is for code where a mistake is expensive. Two different authors must each have a proof about the file, because who wrote the
  code seldom tests what they did not think of. Let the second agent write its proofs from the lines under `## Must`,
  without a look at the code. datapuzz cannot see whether it looked. This costs the work of a second agent.
- **`examples`** wants an example in backticks for every line of new pieces under `## Must`, such as
  ``- empty: an empty cart costs 0, `average([])` is `0` ``.
- **`questions`** asks for hard inputs, as described next.

All of them are off unless you set them, because they give agents more to do.

#### Inputs that often show a mistake

A proof can look at every line and still never try the one input that goes wrong. With `"questions": true` in the
[rules](#rules), `--prove` also asks for an input for new Python and JavaScript code, once for each kind in a file. That
is more work for the agent:

| Code | What a proof has to try |
|---|---|
| An SQL query | A value with a quote in it, such as `x' or '1'='1` |
| A path from a name | A name with `..` in it |
| `startswith` with a variable | A value that only starts the same |
| `except`, `catch`, `async` or `await` | A call that fails, also with an error that the code does not expect |
| `.sort()` in JavaScript | Numbers of different length, such as 9 and 10 |
| `/ len(a)`, `a[0]`, `max(a)`, `reduce` without a start | Something empty |
| `re.match`, `re.search` or `.test()` that decides | Text with more before and after, and a line break at its end |
| `parseInt`, `parseFloat`, `Number` | Text such as `3x`, `1.5` or `-1` |
| A function for a user that reads, changes or deletes something | What belongs to somebody else |
| Leaving out a field such as `password` | A field that nobody thought of |
| A header | A value with a line break in it |
| Replacing `<` by `&lt;` | Each of `&`, `<`, `>`, `"` and `'` |
| The ending of a file name | `a.png.exe`, and a name without an ending |
| Dates that are counted or read | 29 February, the last day of a month, another time zone |
| Taking from one place and adding to another | A call that fails after the first half |
| `next.startsWith('/')` | `//example.com` |
| `def f(a=[])` | Two calls one after the other |
| A function that computes with a loop, or calls itself | Many inputs, compared with a second, simpler way to the answer |

Add the input to a proof, and name it in Basis as it stands there: `- tried src/users.py:12: "x' or '1'='1"`. datapuzz looks
whether the text is in the proof or in a test and fits the question, but not whether the proof does the right thing with it. If a
test already loops over many inputs, or tries something empty, nothing has to be written. Where the question makes no sense, write
`- unproven src/users.py:12: REASON`.

### Agents in check --strict

`run` knows who made a change, `check` does not. It goes by the pieces: at least one new piece in the puzzle folder that
names the changed file must be by an author who may change it. Others may name the file too, for example in a review.

- Set `signers` as well. Without signatures an agent can write the name of another in `by`, and `check` says so in a note.
- An author who may change a file vouches for it by naming it, whoever made the change.
- People need an entry too, such as `"lead": ["**"]`. An author without one, and without `*`, may change nothing.
- `datapuzz.json` itself stays a note, so that somebody can be added to the rules. Let a person approve changes to it.
- Files in `ignore` are not checked here, but they are in `run`.

Pieces can carry your own header values, such as `x_model: opus` or `x_ticket: 42`. Programs get them from `export`.

## The record

`datapuzz seal` adds new pieces to `puzzle/record.log`. The git hook and `datapuzz run` do that by themselves. Each line
has the hash of the line before, of the piece and of the files that it quotes. So `check` notices if

- a recorded piece was changed or removed. To correct one, write a new piece that `replaces` it;
- a quoted file has changed since. The claim is then marked as dated, not as wrong. The same goes for a new piece whose
  quote is still in the last commit, because another agent may already have fixed the line. But with `--prove`, a piece with
  proofs that is new in the change must fit its end: a quote that is neither there nor in the state before is a mistake.

Someone could still write a whole new record. `--strict` compares it with the one in git, and `seal` prints a `head`
that you can keep elsewhere.

If two branches both added to the record, git reports a conflict when you merge them. Take the record of the main branch,
and add your pieces to it again:

```
git checkout main -- puzzle/record.log
datapuzz seal
git add puzzle
git commit
```

This works in both directions. `check` accepts the other record only during a merge, and only if no piece from your
branch is missing in it or changed.

## Use pieces in your own program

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
