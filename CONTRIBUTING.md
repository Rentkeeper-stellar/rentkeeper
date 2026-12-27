# Contributing to Rentkeeper

Thanks for helping keep Soroban state alive. This guide covers how to pick up work, set up your machine and get a pull request merged.

## Picking an issue

1. Look for issues labeled `good first issue` or `Stellar Wave`.
2. Comment on the issue to ask for it, and say briefly how you plan to approach it.
3. Wait until a maintainer assigns you before you start. Unassigned pull requests may be closed so that two people don't do the same work.
4. If you go quiet for several days, the issue may be reassigned.

One issue, one pull request. If you spot something else along the way, open a new issue for it.

## Setting up

You need Rust 1.87 or newer. `rust-toolchain.toml` pins the stable channel with rustfmt and clippy.

```bash
cargo build
cargo test --workspace
```

Unit tests never touch the network. They use `MockRpc` from `rentkeeper_core::mock`, which keeps a fake ledger in memory. If your change needs a new RPC call, add it to the `Rpc` trait and to `MockRpc`.

To try the CLI against a real network:

```bash
cargo run -p rentkeeper -- status --network testnet --contract C...
```

For a local network, run the `stellar/quickstart` Docker image in local mode and use `--network local`.

## How changes reach main

`main` is protected. Nobody pushes to it directly: every change comes in through a pull request that

- passes CI (format, clippy and tests),
- is up to date with `main`,
- has every review conversation resolved, and
- is approved by a maintainer listed in `.github/CODEOWNERS`.

A new push after approval needs a fresh approval. Pull requests are squash-merged, so one pull request becomes one commit on `main`. Force pushes and deleting `main` are blocked.

## Before you open a pull request

CI runs these, so run them first:

```bash
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

- Add tests for new behavior. A bug fix needs a test that fails without the fix.
- Keep pull requests small and focused on the issue.
- Update the README or docs when you change what a command does.
- Write commit messages that say what changed and why.

## Code layout

- `crates/rentkeeper-core`: everything that isn't the terminal. `network` (presets), `ttl` (TTL math), `keys` (ledger keys), `config` (rentkeeper.toml), `rpc` (Stellar RPC client), `inspect` (reading and classifying entries), `mock` (test RPC).
- `crates/rentkeeper-cli`: argument parsing and output.

## Code of conduct

Be kind and assume good intent. Harassment or abuse of any kind isn't tolerated and leads to removal from the project.

## License

Rentkeeper is dual licensed under MIT or Apache-2.0. Unless you explicitly state otherwise, any contribution you intentionally submit for inclusion in this project, as defined in the Apache-2.0 license, is dual licensed the same way, without any additional terms or conditions.
