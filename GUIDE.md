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
  Basis is your reasoning. Mark what you did not verify with `assumption:`.
- **intent** is `task`, `finding`, `question`, `review`, `objection`, `decision` or `result` (the final answer).
  `confidence` is `low`, `medium` or `high`.
- **Links** name other pieces: `answers: piece.need`, `based_on`, `agrees`, `contradicts`, `replaces`.
- **Needs** ask others for something. Leave the section out if you need nothing.
- Change only your own files. If a piece is wrong, write an `objection` with `contradicts: its-name`.

If you have the `datapuzz` command, run it from the project root: `datapuzz list FOLDER` first, to see what is there
and what is in doubt, and `datapuzz check FOLDER` once at the end. Fix the mistakes in your own files.

If others rely on certain fields, define a shape in `CodeFix.puzz.md` with `intent: shape`:

```markdown
## Fields
- file (text): path of the file
- line (integer, optional): where
- risk (choice: low | high): risk of the change
```

A piece with `shape: CodeFix` then has the sections `## file`, `## line` and `## risk`.
