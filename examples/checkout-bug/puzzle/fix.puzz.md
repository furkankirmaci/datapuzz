---
by: code_reader
intent: finding
confidence: high
answers: goal.fix
---

**Faulty code:** `average_price` in `cart.py` divides by `len(items)`. `checkout` passes
`cart.items` to it unchecked, so an empty cart raises `ZeroDivisionError` (HTTP 500).

**Change:** return 0 for an empty list.

```python
def average_price(items):
    if not items:
        return 0
    total = sum(i.price for i in items)
    return total / len(items)
```

So `checkout` on an empty cart returns `{"cart": cart.id, "average": 0}` and does not raise.
Rejecting an empty cart with a 4xx would be the alternative. That is a product decision, and nothing
in the evidence settles it.

**Limit:** this fixes the crash. It does not explain why this started in 2.4.0, or how carts become
empty. The 2.4.0 diff and the callers of `checkout` are not in the evidence.

## Basis
- source cart.py: "return total / len(items)"
- source cart.py: "average = average_price(cart.items)"
- source app.log: "500 ZeroDivisionError cart=8820 items=0 coupon=none"
- inference: `len(items)` is 0 for an empty cart, so the division raises; this failure has no coupon, so a coupon is not required to trigger it
- assumption: an empty cart may return 200 with average 0
