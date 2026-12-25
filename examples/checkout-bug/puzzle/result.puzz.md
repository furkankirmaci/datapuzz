---
by: lead
intent: result
confidence: high
based_on: log-pattern, fix, missing-test, behavior-answer
---

**Checkout returns 500 when the cart is empty, because `average_price` divides by zero.**

- Change: return 0 from `average_price` when there are no items, as in `fix`.
- Test: add `test_checkout_empty_cart` from `missing-test`. It has not been run yet.
- Decide: should an empty cart succeed with average 0, or be rejected? The test must follow that choice.
- Not proven: that version 2.4.0 introduced the fault, and how carts become empty.

## Basis
- source app.log: "500 ZeroDivisionError cart=8812 items=0 coupon=SAVE10"
- source app.log: "500 ZeroDivisionError cart=8820 items=0 coupon=none"
- source cart.py: "return total / len(items)"
- inference: the pieces agree with each other and with the four logged checkout requests
