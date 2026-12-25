---
by: test_engineer
intent: finding
confidence: high
answers: goal.test
based_on: fix
---

**Why the tests passed:** the saved run has three tests, and by their names none checks out an empty cart
(three items, one item, coupon). So the division by `len(items)` never saw zero.

**Missing test** (for `tests/test_cart.py`; expects the behavior in `fix`):

```python
from types import SimpleNamespace

from cart import checkout


def test_checkout_empty_cart():
    cart = SimpleNamespace(id=1, items=[])
    assert checkout(cart) == {"cart": 1, "average": 0}
```

It should raise `ZeroDivisionError` on the current `cart.py` and pass with the fix (not run).
Worth adding too: add one item, `remove_item` it, then `checkout`. That is one possible way a cart
becomes empty, though the evidence does not show it is what happened.

## Basis
- tool test-run.txt: "test_checkout_three_items PASSED"
- tool test-run.txt: "test_checkout_one_item PASSED"
- tool test-run.txt: "test_checkout_with_coupon PASSED"
- tool test-run.txt: "3 passed in 0.12s"
- source cart.py: "cart.items.remove(item)"
- inference: none of the three test names suggests an empty cart
- assumption: the test bodies match their names; the test file is not in the evidence
- assumption: a cart needs only `id` and `items` for `checkout`, and `cart` is importable from the tests
