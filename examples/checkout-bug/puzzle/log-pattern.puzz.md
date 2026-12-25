---
by: log_analyst
intent: finding
confidence: high
answers: goal.pattern
---

In `app.log`, checkout fails exactly when the cart is empty. Both 500s are `ZeroDivisionError` with `items=0`
(carts 8812 and 8820). Both successful checkouts (8813, 8815) have items (3 and 1).

- The coupon is not the cause: one failure has SAVE10, the other none, and a SAVE10 checkout succeeded.
- The slow `orders` queries are probably unrelated: neither failure line mentions the database.

Limits: the log holds only four checkouts, all after the 2.4.0 deploy. It cannot show that empty carts
worked before 2.4.0, or how a cart became empty.

## Basis
- source app.log: "10:02:14 ERROR checkout: 500 ZeroDivisionError cart=8812 items=0 coupon=SAVE10"
- source app.log: "10:03:02 ERROR checkout: 500 ZeroDivisionError cart=8820 items=0 coupon=none"
- source app.log: "10:02:44 INFO  checkout: 200 cart=8815 items=1 coupon=SAVE10"
- source app.log: "10:02:19 INFO  checkout: 200 cart=8813 items=3 coupon=none"
- source cart.py: "return total / len(items)"
- inference: `items=0` makes `len(items)` zero, which raises the logged error
