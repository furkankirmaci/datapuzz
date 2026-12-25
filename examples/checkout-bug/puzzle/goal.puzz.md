---
by: lead
intent: task
---

Checkout sometimes returns HTTP 500 since version 2.4.0. Find the root cause, and say what to change and
what to test. Evidence: `app.log`, `cart.py`, `test-run.txt` (saved test output).

- log_analyst fills `pattern`
- code_reader fills `fix`
- test_engineer fills `test`

## Needs
- pattern: when does checkout fail, and what do the failures have in common?
- fix: the faulty code and the change that fixes it
- test: why the tests passed anyway, and the test that is missing
