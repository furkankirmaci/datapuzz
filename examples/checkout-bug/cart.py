def average_price(items):
    total = sum(i.price for i in items)
    return total / len(items)


def checkout(cart):
    average = average_price(cart.items)
    return {"cart": cart.id, "average": average}


def remove_item(cart, item):
    cart.items.remove(item)
