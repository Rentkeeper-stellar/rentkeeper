# Getting started

## Install

The quickest way is a prebuilt binary. The [releases page](https://github.com/Rentkeeper-stellar/rentkeeper/releases) has one for Linux (x86_64) and macOS (Apple Silicon and Intel), each with a `.sha256` checksum file. Unpack it and put `rentkeeper` on your `PATH`.

To build from source instead, you need Rust 1.87 or newer:

```bash
cargo install --git https://github.com/Rentkeeper-stellar/rentkeeper --tag v0.1.0 rentkeeper --locked
rentkeeper --version
```

## Look at a contract

No config file is needed for a first look. Testnet is the default network.

```bash
rentkeeper status --contract C... --key Admin
```

You see the contract's instance, its Wasm code and the `Admin` key, each with its expiry ledger, how long it has left and a state: `ok`, `due`, `archived` or `missing`.

## Write a config

```bash
cp config/examples/rentkeeper.toml rentkeeper.toml
```

Set your contract's `id`, list the keys that matter, and pick a threshold and extend-to value. [Configuration](configuration.md) has every field.

```bash
rentkeeper status --config rentkeeper.toml
```

## Make a fee account

Extending costs a small fee in XLM. Make a separate account just for this, so a leaked secret can only spend what that account holds.

On testnet, create and fund one with the Stellar CLI:

```bash
stellar keys generate rentkeeper-fees --network testnet --fund
stellar keys address rentkeeper-fees
```

## Plan, then extend

```bash
# Plan and see fees; nothing is sent
rentkeeper extend --config rentkeeper.toml --fee-account G...

# Send it
export RENTKEEPER_SECRET=S...
rentkeeper extend --config rentkeeper.toml --yes
```

Set `max_fee_per_run_xlm` in the config so a run never spends more than you expect.

## Next

- Run it on a schedule: [Running it on a schedule](scheduling.md)
- Get alerts: [Alerts](alerts.md)
