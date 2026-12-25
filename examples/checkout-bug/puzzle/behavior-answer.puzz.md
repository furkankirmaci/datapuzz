---
by: code_reader
intent: finding
confidence: high
answers: empty-cart-behavior.behavior
---

With the change in `fix`, `checkout` on an empty cart returns `{"cart": cart.id, "average": 0}`.
It does not return `None` and raises no error. Assert `result["average"] == 0`.

## Basis
- source puzzle/fix.puzz.md: "return 0 for an empty list."
- assumption: the product accepts an empty checkout as a success
