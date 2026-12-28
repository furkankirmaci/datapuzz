# Contributing

Issues and pull requests are welcome. For a new feature, open an issue first. Before you send a change, run what CI runs:

```
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo run -- check examples/checkout-bug/puzzle --root examples/checkout-bug
```

Without Rust on your computer, run them in the container that CI uses for Linux. In PowerShell or a Unix shell:

```
docker run --rm -v "${PWD}:/src:ro" -w /src -e CARGO_TARGET_DIR=/tmp/target rust:1 sh -ec "rustup component add clippy rustfmt; cargo fmt --check; cargo clippy --locked --all-targets -- -D warnings; cargo test --locked; cargo run --locked -- check examples/checkout-bug/puzzle --root examples/checkout-bug"
```

A change of the format belongs in `SPEC.md` too, and in `GUIDE.md` if agents must know it. Keep the guide short, because
every agent reads all of it.
