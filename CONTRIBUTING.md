# Contributing to Mirante4D

Contributions, bug reports, and feature suggestions are welcome!

## Prerequisites

- **Rust 1.96+** (installed via [rustup](https://rustup.rs/))
- A GPU driver supporting **Vulkan**, **Metal**, or **DirectX 12** (or Mesa Lavapipe on Linux for headless software rendering)
- **Node.js** (required to run the Rust ↔ JS VR wire-protocol boundary test)

## Building & Running

```sh
cargo run --release -p m4d-app --bin m4d-app
```

You can also pass a dataset directly:

```sh
cargo run --release -p m4d-app --bin m4d-app -- /path/to/dataset.m4d
```

## Verification Checks

Before opening a pull request, please make sure formatting, linting, and the full test suite pass:

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

See [docs/testing.md](docs/testing.md) for details on the test tiers, golden fixtures, and `m4d-bench` release profiling.

## Code Guidelines

- Follow the one-way crate dependency architecture documented in [docs/architecture.md](docs/architecture.md).
- Keep modules small, focused, and easy to read (see [AGENTS.md](AGENTS.md) for project conventions, including the no-comments rule in first-party `.rs`/`.wgsl` files and the real-code testing policy).
- Update `docs/architecture.md`, `docs/format.md`, `docs/vr.md`, `docs/testing.md`, `docs/state-machines.md`, or `docs/issues.md` whenever your change alters behavior or schemas.
