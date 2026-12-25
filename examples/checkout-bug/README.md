# Checkout bug

`app.log`, `cart.py` and `test-run.txt` are made-up inputs. The files in `puzzle` are unedited output of a real
run. A Claude Opus lead wrote `goal` and `result`. Three Claude Sonnet agents wrote the rest at the same time,
with only an early version of the guide and their file tools: they did not have the `datapuzz` command.

Start with [goal](puzzle/goal.puzz.md) and [result](puzzle/result.puzz.md). In
[empty-cart-behavior](puzzle/empty-cart-behavior.puzz.md) the test agent asks the code agent about its fix
instead of guessing.

From this folder, `datapuzz check` reports that the puzzle is complete.
