# Contributing

Issues and pull requests are welcome. For a new feature, open an issue first. Before you send a change, run what CI runs:

```
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo run -- check examples/checkout-bug/puzzle --root examples/checkout-bug
```

A change of the format belongs in `SPEC.md` too, and in `GUIDE.md` if agents must know it. Keep the guide short, because
every agent reads all of it.
