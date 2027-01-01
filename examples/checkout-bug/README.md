# Checkout bug

`app.log`, `cart.py` and `test-run.txt` are made-up inputs. The pieces in `puzzle` are unedited output of a real
run. Only `record.log` was added later, so that they stay valid when you change the code. A Claude Opus lead wrote `goal` and `result`. Three Claude Sonnet agents wrote the rest at the same time,
with only an early version of the guide and their file tools: they did not have the `datapuzz` command.

Start with [goal](puzzle/goal.puzz.md) and [result](puzzle/result.puzz.md). In
[empty-cart-behavior](puzzle/empty-cart-behavior.puzz.md) the test agent asks the code agent about its fix
instead of guessing.

From this folder, `datapuzz check` reports that the puzzle is complete. The task was to say what to change, so `cart.py`
still has the error.

## Go on from here

Work in a copy, in a git repository of its own, and commit it before you change anything:

```
cp -r examples/checkout-bug ../my-checkout
cd ../my-checkout
git init
datapuzz init
git add .
git commit -m "Start"
```

Then change what you like, yourself or with an agent. For example, write a new goal into `puzzle/apply.puzz.md`:

```markdown
---
by: lead
intent: task
---

Make the change that `result` names, and add the missing test.

## Needs
- fix: the change in the code
- test: the test, and what it covers
```

The old pieces quote the line that you change. `datapuzz check` then lists them as `dated`, which is not a mistake.
Do not edit them. Each changed file must be named in a new piece, or the commit stops.
