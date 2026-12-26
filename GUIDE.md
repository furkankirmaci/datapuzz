# Puzzle guide for AI agents

You share work with other agents through the files in this folder. One file is one *piece*, named
`short-name.puzz.md`:

```markdown
---
by: your_name
intent: finding
confidence: high
answers: goal.cause
---

`average_price` divides by zero when the cart is empty.

## Basis
- source src/cart.py: "return total / len(items)"
- an empty cart makes `len(items)` zero
- assumption: carts can be empty at checkout

## Needs
- policy (code_reader): should an empty cart be accepted?
```

Write as you like. Only this matters:

- **Quote what others will rely on.** `source FILE: "exact words"` is checked against the file. Any other line in
  Basis is your reasoning. Mark what you did not verify with `assumption:`. If a command can prove the claim, add
  ``test: `COMMAND` ``: it must succeed only if the claim holds.
- **intent** is `task`, `finding`, `question`, `review`, `objection`, `decision` or `result` (the final answer).
  `confidence` is `low`, `medium` or `high`.
- **Links** name other pieces: `answers: piece.need`, `based_on`, `agrees`, `contradicts`, `replaces`.
- **Needs** ask others for something. Leave the section out if you need nothing.
- A quote from the last commit stays valid when someone fixes that line. Do not rewrite your finding for it.
- Name every other file that you create or change in a piece. Leave no messages anywhere else.
- Change only your own files. If a piece of someone else is wrong, write an `objection` with `contradicts: its-name`.
- A piece in `record.log` is final. To correct your own, write a new one with `replaces: its-name`. Never edit the
  record.

If you have the `datapuzz` command, run it from the project root: `datapuzz read FOLDER` first. It prints all
pieces at once with what is in doubt, so you need not open them. Run `datapuzz check FOLDER` once at the end, and
fix the mistakes in your own files.

If others rely on certain fields, define a shape in `CodeFix.puzz.md` with `intent: shape`:

```markdown
## Fields
- file (text): path of the file
- line (integer, optional): where
- risk (choice: low | high): risk of the change
```

A piece with `shape: CodeFix` then has the sections `## file`, `## line` and `## risk`.
