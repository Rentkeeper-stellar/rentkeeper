# Rentkeeper

Keep your Soroban contract's state alive.

Rentkeeper watches the storage of your Soroban contracts, tells you which entries are close to being archived, and (soon) extends them for you before they expire. You say which contracts and keys matter and how much you are willing to spend; Rentkeeper does the rest.

> **Status:** early. `status` and `check` work today. `extend`, `restore`, fee budgets and alerts are being built now; see the [roadmap](#roadmap).

## Why

On Soroban, every persistent and instance storage entry has a time to live (TTL) counted in ledgers. When it runs out, the entry is archived and the contract can no longer read it until someone restores it. Temporary entries are deleted outright. Contract code (Wasm) has a TTL too.

Most teams handle this with a calendar reminder and a manual `stellar contract extend`, which breaks the first time someone forgets, or a key they didn't know about runs out.

Anyone can pay to extend an entry's TTL from outside the contract, so a keeper needs no special permission from the contract. It only needs to know which keys to watch and a funded account to pay fees.

## What it does

| Command | What it does | State |
|---|---|---|
| `status` | Shows each entry's expiry ledger, ledgers left, rough time left and state | works |
| `check` | Same as `status`, exits with code 2 if anything needs attention | works |
| `extend` | Plans, simulates and submits TTL extensions, dry run by default | in progress |
| `restore` | Restores archived persistent entries and instances | planned |
| `discover` | Finds the keys a contract uses from its recent transactions | planned |
| `watch` | Runs on a schedule and sends webhook alerts | planned |

Rentkeeper watches three kinds of entry for each contract:

- **instance**: the contract instance, which also holds instance storage
- **wasm**: the uploaded code the instance runs (Stellar Asset Contracts have none)
- **data**: any persistent or temporary keys you list

Each entry is reported as `ok`, `due` (at or under your threshold), `archived` (past its TTL) or `missing` (not found).

## Install

From source, with Rust 1.87 or newer:

```bash
git clone https://github.com/rentkeeper-stellar/rentkeeper
cd rentkeeper
cargo install --path crates/rentkeeper-cli
```

## Quick start

Inspect one contract on testnet with no config file:

```bash
rentkeeper status --contract C... --key Admin --key Counter
```

```
Network testnet, latest ledger 1203345

CONTRACT   ENTRY            DURABILITY  LIVE UNTIL  LEFT               STATE
CDLZ…TQX4  instance         persistent  1720625     517280 (~29d 22h)  ok
CDLZ…TQX4  wasm:5a1f02c4..  persistent  1290000     86655 (~5d 0h)     due
CDLZ…TQX4  Admin            persistent  1720625     517280 (~29d 22h)  ok
CDLZ…TQX4  Counter          persistent  -           -                  missing

2 of 4 entries need attention: 1 due for extension, 1 missing.
```

(The numbers above are illustrative.)

For anything more than a quick look, use a config file. Start from [`config/examples/rentkeeper.toml`](config/examples/rentkeeper.toml):

```toml
network = "testnet"

[[contract]]
name = "my-contract"
id = "C..."
threshold_days = 7    # flag entries with 7 days or fewer left
extend_to_days = 30   # extend them to about 30 days

  [[contract.key]]
  symbol = "Admin"

  # Compound keys such as Balance(Address) go in as base64 XDR of an ScVal.
  [[contract.key]]
  xdr = "AAAAEAAAAAEAAAACAAAADwAAAAdCYWxhbmNlAA..."
  label = "balance:alice"
```

```bash
rentkeeper status --config rentkeeper.toml
rentkeeper status --config rentkeeper.toml --json   # for scripts
rentkeeper check  --config rentkeeper.toml          # exit 2 if anything needs attention
```

### Networks

`--network` takes `testnet` (the default), `futurenet`, `mainnet` or `local` (the `stellar/quickstart` image). Mainnet has no single public RPC, so pass `--rpc-url` for it. Every flag can also be set with an environment variable: `RENTKEEPER_NETWORK`, `RENTKEEPER_RPC_URL` and `RENTKEEPER_NETWORK_PASSPHRASE`.

### Using `check` in CI

```yaml
- name: Contract storage TTL
  run: rentkeeper check --config rentkeeper.toml
```

The job fails when anything is due, archived or missing, so you hear about it before your users do.

## How it works

1. Rentkeeper reads `rentkeeper.toml` (or your flags) to learn the network, contracts, keys and policy.
2. It asks Stellar RPC for each instance and data key with `getLedgerEntries`, which returns the last ledger each entry is live in.
3. It reads the Wasm hash from each instance and fetches that code entry in a second round.
4. Each entry is compared with the current ledger and your threshold.

`extend` will add the next steps: group due entries into as few transactions as resource limits allow, simulate them to get the fee, stop if the total is over your budget, and only submit with `--yes`.

Learn more in [docs/ttl-explained.md](docs/ttl-explained.md).

## Security

Rentkeeper only ever needs a fee-paying account, never a contract admin key. When `extend` lands, use a dedicated account with a small balance, and pass its secret through an environment variable. Never put a secret in `rentkeeper.toml`. See [SECURITY.md](SECURITY.md).

## Roadmap

- [x] Network presets, TTL math, ledger keys
- [x] `rentkeeper.toml` with validation
- [x] Stellar RPC client
- [x] `status` and `check`, table and JSON output
- [ ] `extend`: build, simulate and submit TTL extensions, dry run by default
- [ ] Fee budget per run
- [ ] `restore` for archived entries and instances
- [ ] Webhook alerts and `watch` mode
- [ ] GitHub Action
- [ ] `discover` keys from transaction footprints

## Project layout

```
crates/
  rentkeeper-core/   library: network presets, TTL math, keys, config, RPC client, inspection
  rentkeeper-cli/    the rentkeeper binary
config/examples/     example rentkeeper.toml
docs/                guides
```

## Contributing

Contributions are welcome, including through the Stellar Wave on Drips. Read [CONTRIBUTING.md](CONTRIBUTING.md) first: comment on an issue to ask for it, wait to be assigned, and open one pull request per issue.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option. This is the usual choice for Rust tools, and it lets teams embed Rentkeeper whichever license their own project uses.

Unless you explicitly state otherwise, any contribution you intentionally submit for inclusion in this project, as defined in the Apache-2.0 license, is dual licensed as above, without any additional terms or conditions.
