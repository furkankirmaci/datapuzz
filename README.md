<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/logo-dark.svg">
    <img src="assets/logo.svg" alt="datapuzz" width="240">
  </picture>
</p>

**Make the work of AI agents auditable: who said what, based on which evidence.**

When AI agents work on a project, you often end up with a diff and a confident summary. You cannot tell which claims
were checked, and which were guessed.

With datapuzz, agents leave files called *pieces*: short Markdown notes that say what an agent found, what that
rests on and what is still open. The `datapuzz` command checks whether the evidence is real, and can stop agents
whose work is not on record. Pieces can be signed with post-quantum signatures. See it in a [pull request](https://github.com/furkankirmaci/datapuzz-demo/pull/1) that
failed without a piece, and passed with one. Free and open. Experimental, version 0.2.22.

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

- **Proof instead of promises.** An agent lists what its change has to do, and gives each line a command that proves it.
  `datapuzz check --prove` runs them. It rejects a proof that also passes without the code, and changed lines and files
  that no proof looks at.
- **Evidence that is checked.** A quote must be in the file it names. A claim can also name a test, which you can have run.
- **Nothing on the side.** Changed files that no piece names, and text that Markdown hides, are reported.
- **A record that lasts.** Objections stay visible. A chain of hashes shows if a piece was changed or removed.
- **Post-quantum signatures.** A signature shows whose key was used. Each one joins ML-DSA-65 (FIPS 204), made to hold
  against quantum computers, with Ed25519. See [Sign pieces](#sign-pieces).
- **Isolated proofs, if you want.** In a container, the commands of agents have no network and cannot change your project.
- **A report for people.** One page with the result, how it was reached, who objected and what nobody verified.

It works with any agent that can read and write files. The checks never call an AI model.

## Does it make agents better?

We could not show that yet. In three small trials in January 2027, hidden tests that the agents never saw checked their code:

| Trial | Agents | Result |
|---|---|---|
| Four small tasks where security matters, with datapuzz 0.2.20 or 0.2.21 | 8 Claude Sonnet | All passed every test, so the rules for dangerous code in 0.2.21 made no difference. Their only reports were false alarms, which 0.2.22 fixes |
| New features for a website of 460 lines, without datapuzz | 4 Claude Haiku | One real security mistake in four results |
| Two projects, each continued by three agents in turn, without datapuzz | 6 Claude Haiku | All 12 decisions of the first two agents still held after the third, who was not told about them |

The last two looked for mistakes that datapuzz could prevent. There were too few, so we did not go on to compare with datapuzz.
In the third trial, a README and tests that the agents wrote on their own were enough.

The projects were small, the tasks were clear, and there was one run of each. So this says little about large projects,
longer work or other models. If you only want better code in a small project, you may not need datapuzz. Use it if you need a
record of who said what, and based on which evidence.

## Start

### Without installing anything

1. Copy [GUIDE.md](GUIDE.md) into your project as `puzzle/README.md`.
2. Write the goal into `puzzle/goal.puzz.md`, as in [step 2](#2-write-the-goal) below.
3. Tell each agent: *"You are `code_reader`. Read `puzzle/README.md` and work on the goal."*

Agents can work together like this, but nothing is checked yet. For that you need the `datapuzz` command.

### Install the command

Download it for Linux, Windows or macOS (Apple silicon) from the
[releases](https://github.com/furkankirmaci/datapuzz/releases), unpack it, and put `datapuzz` into a folder of your
`PATH`. Or build the newest state with [Rust](https://rustup.rs) 1.89 or later:

```
cargo install --git https://github.com/furkankirmaci/datapuzz
```

`datapuzz --help` lists all commands, and `datapuzz check --help` the options of one.

## Use it, step by step

The example is a small shop. Its checkout sometimes fails, because of this function in `src/cart.py`:

```python
def average_price(items):
    return sum(items) / len(items)
```

### 1. Set up the project

Run this in the top folder of your git repository:

```console
$ datapuzz init
Mandatory from now on, through .claude/settings.json, AGENTS.md, CLAUDE.md, puzzle/setup.puzz.md, the git hook pre-commit.
Created puzzle/README.md. Tell your agents to read it.
```

From now on nobody can commit a changed file that no piece names. To try the format without that, use
`datapuzz init --optional`. Put generated files such as `__pycache__/` into `.gitignore`, or they count as changes.

### 2. Write the goal

A task says what you want. Each line under `Needs` is a question that somebody must answer. Save this as
`puzzle/goal.puzz.md`:

```markdown
---
by: lead
intent: task
---

Checkout sometimes returns HTTP 500. Find out why, and fix it.

## Needs
- cause: what makes it fail?
- fix: what should change?
```

`datapuzz check` now shows what is open:

```console
$ datapuzz check
missing  anyone must answer goal.cause: what makes it fail?
missing  anyone must answer goal.fix: what should change?
missing  lead must write a result for goal
0 quotes found in their files
```

### 3. Start the agents

Give each agent a name and the same instruction. With Claude Code, for example:

```
claude "You are code_reader. Read puzzle/README.md, then find the cause for the goal in puzzle."
claude "You are fixer. Read puzzle/README.md, then work on what is still missing in puzzle."
```

They can run one after the other, at the same time, or as sub-agents of one session. Agents of other vendors work the
same way. Each writes its own files into `puzzle/`. The first one writes `puzzle/empty-cart.puzz.md`:

```markdown
---
by: code_reader
intent: finding
confidence: high
answers: goal.cause
---

`average_price` divides by zero when the cart is empty.

## Basis
- source src/cart.py: "return sum(items) / len(items)"
```

The second changes the code, and says so in `puzzle/guard.puzz.md`:

```markdown
---
by: fixer
intent: finding
confidence: high
answers: goal.fix
based_on: empty-cart
---

I changed `src/cart.py`: `average_price` now returns 0 for an empty cart.

## Basis
- source src/cart.py: "if items else 0"
- test: `python -c "from src.cart import average_price; assert average_price([]) == 0"`
```

### 4. Check the work

Run `datapuzz check` whenever you like. If an agent quotes a line that does not exist, you see it at once:

```console
$ datapuzz check
mistake  empty-cart: 'src/cart.py' does not contain: return total / len(items)
```

| Word | What it means | What to do |
|---|---|---|
| `mistake` | A piece is wrong, such as a quote that is not in its file | Its author corrects it. The exit code is 1 |
| `missing` | An open question, an unsettled objection, or no result yet | Give it to an agent. The exit code stays 0 |
| `not run` | A piece names a test that nobody allowed | Read the command, then allow it with `--run` |
| `unseen` | With `--strict`: hidden text, or a changed file that no piece explains, or only pieces of agents that may not change it | Have it named in a piece, or remove it. The exit code is 1 |
| `fixed` | The test of a bug no longer succeeds, because the bug is gone | |
| `note` | Good to know, such as a changed file with instructions for agents | Look at it |
| `complete` | Nothing is missing | |

Tests are never run by themselves, because agents write them. Repeat a command word for word to allow it:

```
datapuzz check --run 'python -c "from src.cart import average_price; assert average_price([]) == 0"'
```

### 5. Settle objections

An agent that disagrees does not change the piece of another. It writes an objection:

```markdown
---
by: tester
intent: objection
confidence: medium
contradicts: guard
---

An average of 0 looks like a real price. `None` would be clearer.

## Basis
- assumption: a caller shows this value to customers
```

It stays open until one of the two replaces their piece, or somebody who wrote neither of them decides:

```markdown
---
by: lead
intent: decision
confidence: medium
based_on: guard, not-zero
---

We keep 0. The checkout only adds this value up.

## Basis
- assumption: nothing else calls `average_price`
```

### 6. Finish, read the report and commit

Whoever wrote the goal ends the work with a `result`, or with a `review` that agrees with the result of another. Its
links must lead to the goal, here through `empty-cart`. So an old result does not end a new goal:

```markdown
---
by: lead
intent: result
confidence: high
based_on: empty-cart, guard, keep-zero
---

Empty carts caused the error. `average_price` now returns 0 for them.

## Basis
- the test in `guard` covers the empty cart
```

```console
$ datapuzz check --strict
...
2 quotes found in their files
complete: 7 pieces fit
```

`datapuzz report --strict > report.md` writes one page for people. A part of it:

```markdown
## Objections

- not-zero by tester against guard, settled by lead in keep-zero: An average of 0 looks like a real price. `None` would be clearer.

## Not verified

- keep-zero assumes: nothing else calls `average_price`
```

Then commit as usual. If a changed file is explained nowhere, the commit stops:

```console
$ git commit -m "Fix empty carts"
unseen   src/cart.py: no new piece names this new or changed file. To quote it is not enough: say what changed
```

If all is well, the pieces go into `puzzle/record.log`. From then on they are final. To correct one, its author writes a
new piece with `replaces: its-name`.

## The parts of a piece

The file name is the name of the piece: `puzzle/empty-cart.puzz.md` is `empty-cart`.

| `intent` | Use it for |
|---|---|
| `task` | Work to be done, usually with `Needs` |
| `finding` | Something you found out or did |
| `question` | Something you need to know, in `Needs` |
| `review` | You looked at a piece and agree with it (`agrees`) |
| `objection` | You think that a piece is wrong (`contradicts`) |
| `decision` | A choice, also between two pieces that disagree |
| `result` | The final answer |

| Link in the header | Example |
|---|---|
| `answers` | `answers: goal.cause` fills the need `cause` of `goal` |
| `based_on` | `based_on: empty-cart, guard` |
| `agrees`, `contradicts` | `contradicts: guard` |
| `replaces` | `replaces: guard` corrects a piece of your own |

| Line under `## Basis` | What `datapuzz` does with it |
|---|---|
| `source FILE: "exact words"` | Looks for the words in the file |
| ``test: `COMMAND` `` | Runs it, if you allow it. It must succeed only if the claim holds |
| ``bug-test: `COMMAND` `` | The same for a bug: it succeeds while the bug is there, and may fail once it is fixed |
| ``proof NAME: `COMMAND` `` | Proves the line `NAME` under `## Must`. See [Prove that a change is right](#prove-that-a-change-is-right) |
| `tried FILE:LINE: "INPUT"` | Names an input that `--prove` asked for. It has to be in a proof or a test |
| `unproven FILE:LINE: REASON` | Accepts that no proof looks at this line, and shows you the reason. Without `:LINE` it is about the file |
| `assumption: TEXT` | Lists it in the report as not verified |
| Anything else | Counts as reasoning |

## Common tasks

| I want to | Command |
|---|---|
| see all pieces at once | `datapuzz read` |
| see one line for each piece | `datapuzz list` |
| know which claims nobody else has looked at | `datapuzz check --review` |
| find hidden text and changes that nobody explained | `datapuzz check --strict` |
| do the same for all commits of a branch | `datapuzz check --strict --since "$(git merge-base origin/main HEAD)"` |
| wait up to 5 minutes until nothing is missing | `datapuzz check --wait 300` |
| run the proofs of all requirements | `datapuzz check --strict --prove` |
| require a passed test for every claim | `datapuzz check --tested --tests` |
| fail if anything is still missing, or a test was not run | `datapuzz check --strict --complete` |
| use the pieces in a program | `datapuzz export` |

All commands use the folder `puzzle`. For another one, add its name: `datapuzz check notes`.

### Run an agent in a closed copy

```
datapuzz run helper "python my_agent.py"
```

The agent works in a private copy of the project. This one wrote a file but said nothing about it, so your project stays
as it was:

```console
rejected helper wrote no piece
rejected NOTES.md: no new piece names this change
Nothing was taken over. The work is in /tmp/datapuzz-run-dade755ceaca36fd
```

With a piece that names the file, its work is taken over:

```console
accepted NOTES.md
accepted puzzle/notes.puzz.md
```

An agent that is not in a container can still write to the project itself, by its full path. If something changes there
while it runs, you see a warning. Nothing is undone, because somebody else may have worked there:

```console
warning  config.py: changed in the project itself while helper ran
Either helper went around its copy, or somebody else worked there. Look at it.
```

You can run many agents at the same time. What another `datapuzz run` took over in the meantime gives no warning, and
two of them never write to the project at once. If two agents change the same file at the same time, the second one is
rejected.

### Prove that a change is right

List what the changed code has to do under `## Must`, and give each line a proof under `## Basis`:

```markdown
## Must
- empty: an empty cart costs 0
- average: other carts cost the average of their prices

## Basis
- source src/cart.py: "if not items: return 0"
- proof empty: `python -c "from src.cart import average_price as a; assert a([]) == 0"`
- proof average: `python -c "from src.cart import average_price as a; assert a([2, 4]) == 3"`
```

```
datapuzz check --strict --prove --container python:3.13-slim
```

A proof counts only if it fails without the code. datapuzz also removes changed lines, turns conditions around and
changes numbers, in copies of the project. If no proof notices, that is a mistake. Here an agent also cut long carts and changed a setting, and proved
neither:

```console
mistake  fix: src/cart.py:3: no proof notices if `if len(items) > 10:` does the opposite. Prove a case that needs this line, or write `- unproven src/cart.py:3: REASON`
mistake  fix: src/cart.py:4: no proof notices if `items = items[:10]` is gone
mistake  fix: shop.yaml is unproven: no piece with a proof quotes it. Correct that, or write `- unproven shop.yaml: REASON`
2 of 2 requirements proven, 2 possible weak spots
```

- **Where no proof is possible,** the agent writes the reason under `## Basis`. The last line counts these, as in
  `1 excused without proof`. Any reason is accepted, so read them.
- **Every changed file needs a proof,** except tests, lock files and plain text. A page with a changed script needs one too, and so
  does a file that only has the name of a test.
- **Code that is dangerous almost every time is a mistake,** such as a query put together from text, or a file that is opened
  because a web request names it. `--prove` looks for it in changed Python and JavaScript, and the agent corrects it or gives a
  reason. [See what it knows](docs/REFERENCE.md#dangerous-code).
- **For code where a mistake is expensive,** [turn on more](docs/REFERENCE.md#more-checks-with---prove): run ruff or eslint, ask for hard
  inputs such as a name with a quote for an SQL query, or for proofs by a second author. Each costs the agents more work.
- **Keep proofs short.** One that takes longer than 10 seconds, without the time to build, cannot be looked at closely, and
  after 5 minutes it is stopped. Set another limit with `timeout` in the [rules](docs/REFERENCE.md#rules).
- **Without `--container`** the proofs run with your rights.

[More about proofs](docs/REFERENCE.md#prove-that-the-work-is-right)

### Sign pieces

`by` is only a name that somebody typed. A signature shows whose key was used:

```
datapuzz key helper ../helper.key >> signers.txt
datapuzz run helper "python my_agent.py" --key ../helper.key
datapuzz check --signers signers.txt
```

**Signatures are post-quantum.** A large quantum computer could break Ed25519 and so forge old signatures. So each signature
is two in one, and both halves must be right:

| Half | Why |
|---|---|
| ML-DSA-65 (FIPS 204) | Made to hold against quantum computers |
| Ed25519 | In use for much longer, in case somebody finds a weakness in the newer one |

`datapuzz key` makes such keys without any option. Keys from before version 0.2.15 have only Ed25519. They still work, but
`check` tells you to [replace them](docs/REFERENCE.md#replace-old-keys). The implementation of ML-DSA that datapuzz uses,
the crate [ml-dsa](https://crates.io/crates/ml-dsa), has not been audited independently.

Every piece then needs a signature, also yours: `datapuzz sign ../lead.key puzzle/goal.puzz.md`. Keep the keys outside
the project.

### Set rules

Put `datapuzz.json` into the top folder, with only the lines that you need. This lets `fixer` change code,
`code_reader` only write pieces and `lead`, a person, change everything. It also allows one test for `--tests`:

```json
{
  "ignore": ["**/*.lock", "dist/"],
  "agents": { "code_reader": [], "fixer": ["src/", "tests/"], "lead": ["**"] },
  "tests": ["python -m pytest tests/test_cart.py"]
}
```

`agents` counts for `datapuzz run` and for `check --strict`, so also for the hooks and in CI. An author without an entry
may change nothing, so give people one too. If `code_reader` changes a file anyway, the check fails:

```console
unseen   src/cart.py: only code_reader named it, and may not change it by the rules in datapuzz.json
```

[Sign the pieces](#sign-pieces) as well, or an agent can write the name of another in `by`. The
[reference](docs/REFERENCE.md#rules) explains all rules.

## Make it mandatory

From weakest to strongest. You can combine them.

| | How | What it does |
|---|---|---|
| **Hooks** | `datapuzz init` | Claude Code is sent back up to three times, and nobody can commit, while a changed file is named in no new piece, or only by agents that [may not change it](#set-rules). Claude does not answer for what you changed before your prompt. Everybody needs `datapuzz` installed. An agent with full access could go around this |
| **A closed copy** | `datapuzz run AUTHOR COMMAND` | The agent works in a private copy of the project. Its work is taken over only if its pieces name every change and hide nothing, and if your rules allow each file |
| **A required check** | [GitHub Actions](#github-actions) or [another pipeline](docs/CI.md) | A pull request fails without the pieces, or if it breaks the rules for `agents`. The agent cannot remove the check |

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
      - uses: actions/checkout@v7
        with:
          fetch-depth: 2
          persist-credentials: false
      - uses: furkankirmaci/datapuzz@v0.2.22
        with:
          folder: puzzle
```

A pull request then fails if a changed file is named in no new piece, or if a piece has mistakes. The report for people
is on the summary page of the run. Make the check required for the main branch, so that nobody can go around it, and let
a person approve changes in `.github/`. [action.yml](action.yml) lists the other inputs, such as `tests`, or `complete`
to fail also if a goal has no result or an objection is open.

If the repository has a merge queue, add `merge_group` to `on` and set `fetch-depth: 0`. For other events, such as `push`, set
`since` to what the change is compared with. Otherwise only the pieces are checked, not the changed files.

With the tag of a release, as above, the action downloads the program and compares it with the checksum of the release.
With a commit or a branch in its place it builds the program from that source, which takes longer.

### GitLab, Jenkins, Azure, Tekton and OpenShift

There is an image that needs no root, with examples for each. See
[Pipelines, Kubernetes and OpenShift](docs/CI.md).

## More options

- [Rules for your project](docs/REFERENCE.md#rules): who may change what, which tests run, which secrets agents get
- [Tests and signatures](docs/REFERENCE.md#check-evidence-tests-and-signatures) as evidence
- [The record](docs/REFERENCE.md#the-record), and what to do when two branches added to it
- [Python and Rust](docs/REFERENCE.md#use-pieces-in-your-own-program): read pieces in your own program

## Examples

- [examples/checkout-bug](examples/checkout-bug) is a real run: three AI agents found the cause of an error by writing
  pieces, with only the guide and their file tools. Its README says how to go on from there in a copy.
- [datapuzz-demo](https://github.com/furkankirmaci/datapuzz-demo) is a small project with the hooks and the GitHub action.
  In its [pull request](https://github.com/furkankirmaci/datapuzz-demo/pull/1) the check failed for the first commit,
  which changed a file without a piece, and passed when the piece was there.

## Try it, and say where it gets in your way

It takes about 15 minutes, on a project where you use an agent:

1. [Install the command](#install-the-command).
2. Run `datapuzz init` in a git repository. Best take a copy or a test project, because it blocks commits that no piece
   explains.
3. Give your agent a small task, and commit the result.

Then [open an issue](https://github.com/furkankirmaci/datapuzz/issues/new) and tell us:

- Where did you get stuck, and when did it annoy you?
- Did a piece tell you something that you would have missed?
- Would you keep it on? If not, why?

## Limits

- A quote proves that the text exists, and a passing test proves only what it tests. Neither proves that a
  conclusion is right.
- `--prove` shows that the code does what the lines under `## Must` say, in the cases that the proofs try. It cannot show
  that the list is whole. Write the lines of an important task yourself: agents cannot change those of somebody else.
- `--prove` tries changed lines for about half a minute, and says how many were left. For a statement over several lines or a
  `while` it only gives notes. It knows Python, JavaScript, TypeScript and languages with `;` best.
- A note says which checks a change took out of the code, but only a reader can tell if that is right.
- Without signatures, the author is whatever `by` says. A signature proves which key was used. If agents can read each
  other's keys or change the signers file, it proves nothing.
- `datapuzz run` closes the project folder as a hidden channel, not the rest of the computer. An agent that may write
  to other folders or use the network can still talk there, and could read a key. To prevent that, let the command
  start the agent in a container or under another user. `env` keeps secrets out of its environment, not out of
  files. If something changes in the project itself while the agent runs, `run` warns you, but does not undo it. An
  agent that knows how `run` works could hide that.
- The rules for `agents` limit what an agent changes, not what it reads. In `check --strict` they rest on `by`, so
  without signatures an agent can get around them with the name of another.
- A file counts as explained if a new piece other than a `task` names it. Whether the piece says anything useful, only a reader can tell.
- `--strict` only reports. It does not look at files that git ignores, or at commit messages.
- Nothing here notices a message hidden in ordinary words, in the address of a link, in a picture or in the kind and
  number of spaces.
- If a piece tells a lie about a change in plain words, no check knows. With `--strict`, a note names changed code that no
  proof or test backs, and evidence that is as new as the piece. Read those changes yourself.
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
