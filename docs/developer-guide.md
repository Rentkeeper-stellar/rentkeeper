# Developer guide

## Layout

```
crates/
  rentkeeper-core/   the library
    network.rs       network presets
    ttl.rs           TTL arithmetic and states
    keys.rs          ledger keys for instances, Wasm and data
    config.rs        rentkeeper.toml
    rpc.rs           Stellar RPC client and the Rpc trait
    mock.rs          in-memory Rpc for tests
    inspect.rs       reading and classifying entries
    extend.rs        planning, simulating and submitting extend and restore
    signer.rs        fee account keys and signing
    alerts.rs        webhook alerts
    watch.rs         one watch cycle
  rentkeeper-cli/    argument parsing and output
docs/                this book (mdBook)
action/              GitHub Action
```

The CLI holds no logic that needs a network. Everything that talks to RPC goes through the `Rpc` trait, so tests use `MockRpc` and never touch the network.

## Build and test

```bash
cargo build
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

## Adding an RPC call

1. Add the method to the `Rpc` trait in `rpc.rs`.
2. Implement it for `HttpRpc`, decoding the result in a small `Raw...` struct.
3. Implement it for `MockRpc` in `mock.rs`, so tests can drive it.
4. Add a decode test with a sample JSON response.

## How a transaction is built

`extend.rs` builds one Soroban operation per transaction, which is all the network allows:

- **Extend:** `ExtendFootprintTtlOp` with the keys in the read-only footprint.
- **Restore:** `RestoreFootprintOp` with the keys in the read-write footprint.

The transaction is simulated first. Simulation returns the resources and resource fee, which are attached before signing. The inclusion fee is 100 stroops on top. `signer.rs` signs the transaction hash for the network's passphrase.

## Docs

The docs are an [mdBook](https://rust-lang.github.io/mdBook/). Preview them with:

```bash
cargo install mdbook
mdbook serve
```

A workflow publishes them to GitHub Pages on every push to `main`.
