---
by: code_reader
intent: review
agrees: missing-test
---

The assertion matches `fix`: `checkout` returns `{"cart": cart.id, "average": 0}`. Against the current
`cart.py`, `items=[]` gives `sum` 0 and `len` 0, so it raises `ZeroDivisionError` as stated. Not run.
