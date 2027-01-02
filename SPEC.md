# datapuzz format 0.1

[GUIDE.md](GUIDE.md) explains the format to agents. This page has the exact rules, for other implementations.

## File

A piece is a UTF-8 file named `NAME.puzz.md`. `NAME` has only ASCII letters, digits, `-` and `_`. A puzzle is
the set of pieces in one folder. Other files in it are ignored, except `record.log`.

The file starts with a header: `---`, then lines of `key: value`, then `---`. This is not full YAML.

| Key | Value |
|---|---|
| `by` | Author. Required |
| `intent` | `task`, `shape`, `finding`, `question`, `objection`, `review`, `decision` or `result`. Required |
| `shape` | Name of a piece with intent `shape` |
| `confidence` | `low`, `medium` or `high`. Anything after the first word is ignored |
| `based_on`, `answers`, `agrees`, `contradicts`, `replaces` | Piece names, separated by commas. `[` and `]` around the list and the ending `.puzz.md` are ignored |

Keys that start with `x_` are free for your own use, such as `x_model` or `x_ticket`. They appear at most once and have no
meaning here. Empty values count as absent, and other keys are errors. A name in `answers` can be followed by `.` and the name
of a need. Without it, the target must have exactly one need.

The rest is Markdown. A line `## WORD`, where `WORD` has only the characters allowed in names, starts a section,
except in a code block. `\## WORD` is the text `## WORD`. The text before the first section is the message of the
piece. `Basis`, `Needs`, `Must` and `Fields` have a meaning of their own. Every other section is a field of the body. Any
longer heading is ordinary text, and after one of the four it ends that section and continues the message. A
section that appears again continues the first one. With a `shape`, a field must not appear twice.

In Basis, Needs and Must each line is an item, with or without `- `, and an indented line continues the item above.

- **Basis:** `source FILE: "QUOTE"` is a quote. So are `tool FILE: "QUOTE"` and `FILE: "QUOTE"` if `FILE` has no
  spaces and contains `.` or `/`. A remark in parentheses can follow `FILE`. `tool` marks saved tool output. Backticks can stand in place of the quotation
  marks, and a remark can follow. The quote must be found in the file, where every run of whitespace counts as
  one space. `\"` in a quote also stands for `"`. One item can hold several quotes, as in `"A" and "B"`, with only `and`, `or`, `,`,
  `;` or `...` between them. `FILE` is a relative path inside the project, without `..`. ``test: `COMMAND` `` is a command that
  succeeds, with exit code 0, if the claim holds. It is on one line. ``bug-test: `COMMAND` `` is a
  command that succeeds while a bug is there. ``proof NAME: `COMMAND` `` or ``proof PIECE.NAME: `COMMAND` `` is a command
  that succeeds only if the work meets a requirement from Must, in the same piece or in `PIECE`. `assumption: TEXT` is not verified. Any
  other item is reasoning, but one that starts with `source ` must be a quote.
- **Needs:** `NAME: TEXT` or `NAME (FROM): TEXT`. `FROM` is the shape that the answer must have or, if no shape
  has that name, who is asked. Names are unique in the piece. `TEXT: TEXT` asks whoever the
  first text says. An item that starts with `none` is ignored.
- **Must:** `NAME: TEXT` is a requirement, something that the work has to do. Names are unique in the piece.
- **Fields:** `NAME (TYPE): TEXT`. `TYPE` is `text`, `number`, `integer`, `boolean` or `choice: A | B`, then
  optionally ` list` (not for `choice`), then optionally `, optional`. Names are lower case and unique. A list
  value is written as `- ` items, and so are the fields themselves.

## Rules for one piece

- `finding`, `objection`, `decision` and `result` need `confidence` and at least one basis.
- `confidence` is not `high` when every basis is an assumption.
- `shape` needs Fields, and only `shape` has them. `question` needs Needs, `objection` needs `contradicts`,
  `review` needs `agrees`, and `decision` and `result` need `based_on`,
  or a quote or test in Basis.

## Rules between pieces

- Links name existing pieces and never form a loop.
- A proof names a requirement of its piece or of another one. If that piece was replaced, the newest version counts.
- A requirement of a current piece without a proof in a current piece is open.
- Only the author of a piece can replace it. What others write leaves it live. And nobody agrees with their own piece.
- A piece with a `shape` has every required field of it, with values of the right type, and no other fields.
- A piece that answers a need with a shape has that shape.
- When a shape was replaced, its old name stands for the newest version.

## Gaps

A piece is *live* until another piece replaces it. A puzzle is complete when it has no mistakes and none of
these gaps:

- **hole:** no live piece answers a need of a live piece. An answer to an older version still counts;
- **conflict:** a live piece contradicts a live piece, and no live `decision` by a third author is based on both;
- **stale:** a live piece is based on a replaced one. Not if the replacement is based on this piece, and the replaced one on an
  older version of it: then it only followed;
- **unreviewed**, only if reviews are asked for: no live piece by another author agrees with, contradicts or is
  based on a live `shape`, `finding`, `decision` or `result`;
- **no result:** the author of a live `task` without links has no live `result` for it, and no live piece that agrees
  with one. A result is for a task if its links lead there, also through other pieces. One that leads to no such task is
  for the task of its author, if there is only one. Without such a task, any live `result` will do.

Authors whose names differ only in upper and lower case count as the same one for reviews and conflicts.

## Tests

A program runs a test only if a person allowed exactly that command. The current folder is then the one that
quoted paths start from, and the shell is `sh`, or `cmd` on Windows. A test that fails is a mistake in the piece.

A `bug-test` may also fail if it succeeds in the revision before the change, which is the last commit if no other is
given, or if the piece was in that revision already. Otherwise it is a mistake too.

A proof is a test. It proves nothing if it also succeeds when the files are empty that its piece quotes as `source`, other
than those that the command names. So that piece quotes at least one file. A program looks at that in a copy of the project.

`unproven FILE:LINE: REASON` in Basis says why no proof can notice if this line breaks, and `unproven FILE: REASON` why none is
about this file. Everywhere else it is reasoning.

## Signatures

The signature of `NAME.puzz.md` is in `NAME.puzz.md.sig`, in hexadecimal digits: 64 bytes of Ed25519 (RFC 8032), then
3309 bytes of ML-DSA-65 (FIPS 204, pure, with an empty context). Both sign the same bytes, and both must be right. The
signed bytes are `datapuzz-signature-v2`, a line end, `NAME`, a line end, and the text of the piece in
UTF-8. Every line end is a single `\n`.

A signers file has one `PUBLIC_KEY AUTHOR` per line, with the key in hexadecimal digits: 32 bytes of
Ed25519, then 1952 bytes of ML-DSA-65. `AUTHOR` is the
value of `by`, and an author can have several keys. Lines that start with `#` are ignored. If signatures are asked
for, every piece must have one from a key of its author.

Older keys have only the 32 bytes of Ed25519. Their signatures have only the 64 bytes, and the signed bytes start with
`datapuzz-signature-v1`. A key takes only signatures of its own kind.

## Record

`record.log` in the puzzle folder has one JSON object per line and only grows:

- `n`: number of the line, from 1. `piece`: name of the piece. No piece is in it twice.
- `sha256`: SHA-256 of the piece, in hexadecimal digits. `files`: the same for each file it quotes.
- `time`: seconds since 1970. `prev`: SHA-256 of the line before, without its line end, or empty in the first line.

Line ends count as a single `\n` in every hash. Only pieces without mistakes are added. It is a mistake if the chain
does not fit, or if a recorded piece was changed or is missing. If a file that a recorded piece quotes has changed
since, the quote is *dated*, not wrong. In a git repository, so is the quote of a piece that is not in the record yet, if
the file had it in the last commit. `files` then has the hash of that version.

## Export

The JSON has `datapuzz: "0.1"` and `pieces`. A piece has the header values, `text`, `body` typed by its shape,
`basis`, `links` and `needs`, and its `x_` keys in `extra` if it has any. A shape also has `body_schema`, a JSON Schema for the body of its pieces.
