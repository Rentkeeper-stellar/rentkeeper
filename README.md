# Rentkeeper

[![CI](https://github.com/Rentkeeper-stellar/rentkeeper/actions/workflows/ci.yml/badge.svg)](https://github.com/Rentkeeper-stellar/rentkeeper/actions/workflows/ci.yml)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![Built for Soroban](https://img.shields.io/badge/Stellar-Soroban-7d00ff.svg)](https://developers.stellar.org/docs/build/smart-contracts/overview)
[![Docs](https://img.shields.io/badge/docs-mdBook-informational.svg)](https://rentkeeper-stellar.github.io/rentkeeper/)

Keep your Soroban contract's state alive.

Rentkeeper watches the storage of your Soroban contracts, tells you which entries are close to being archived, extends them for you before they expire, and restores the ones that already were. You say which contracts and keys matter and how much you are willing to spend; Rentkeeper does the rest.

> **Status:** early. [v0.1.0](https://github.com/Rentkeeper-stellar/rentkeeper/releases/tag/v0.1.0) is out. Every command below is covered by unit tests against a mock RPC, and CI also runs `status` and a real `extend` against Stellar testnet. See the [roadmap](#roadmap).

## Why

On Soroban, every persistent and instance storage entry has a time to live (TTL) counted in ledgers. When it runs out, the entry is archived and the contract can no longer read it until someone restores it. Temporary entries are deleted outright. Contract code (Wasm) has a TTL too.

Most teams handle this with a calendar reminder and a manual `stellar contract extend`, which breaks the first time someone forgets, or a key they didn't know about runs out.

Anyone can pay to extend an entry's TTL from outside the contract, so a keeper needs no special permission from the contract. It only needs to know which keys to watch and a funded account to pay fees.

## What it does

| Command | What it does | State |
|---|---|---|
| `status` | Shows each entry's expiry ledger, ledgers left, rough time left and state | works |
| `check` | Same as `status`, exits with code 2 if anything needs attention | works |
| `extend` | Plans, simulates and submits TTL extensions within a fee cap, dry run by default | works |
| `restore` | Restores archived persistent entries, instances and Wasm, then extends them | works |
| `watch` | Checks on an interval, extends within the cap with `--yes`, sends webhook alerts | works |
| `discover` | Finds the keys a contract uses from its recent transactions | planned |

Rentkeeper watches three kinds of entry for each contract:

- **instance**: the contract instance, which also holds instance storage
- **wasm**: the uploaded code the instance runs (Stellar Asset Contracts have none)
- **data**: any persistent or temporary keys you list

Each entry is reported as `ok`, `due` (at or under your threshold), `archived` (past its TTL) or `missing` (not found).

## Install

Download a prebuilt binary for Linux (x86_64) or macOS (Apple Silicon or Intel) from the [releases page](https://github.com/Rentkeeper-stellar/rentkeeper/releases), check it against its `.sha256` file, and put `rentkeeper` on your `PATH`:

```bash
sha256sum -c rentkeeper-v0.1.0-x86_64-unknown-linux-gnu.tar.gz.sha256
tar -xzf rentkeeper-v0.1.0-x86_64-unknown-linux-gnu.tar.gz
sudo mv rentkeeper-v0.1.0-x86_64-unknown-linux-gnu/rentkeeper /usr/local/bin/
```

Or build from source, with Rust 1.87 or newer:

```bash
cargo install --git https://github.com/Rentkeeper-stellar/rentkeeper --tag v0.1.0 rentkeeper --locked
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

### Extending

`extend` is a dry run unless you pass `--yes`. It lists the due entries, groups them into transactions, and, once it knows your fee account, simulates each one to show the fee.

```bash
# See the plan and fees without sending anything
rentkeeper extend --config rentkeeper.toml --fee-account G...

# Send it. The secret comes from an environment variable, never a flag.
export RENTKEEPER_SECRET=S...
rentkeeper extend --config rentkeeper.toml --yes
```

```
Plan: 1 transaction extending 2 entries (1 healthy, 1 skipped)

  1. extend to 518400 ledgers (~30d 0h): my-contract/wasm:5a1f02c4.., my-contract/Admin
     fee 0.0061234 XLM

Skipped:
  CDLZ…TQX4 Counter: not found; check the key and durability

Total fee: 0.0061234 XLM (cap 5 XLM)

Dry run: nothing was sent. Run again with --yes to submit.
```

(The numbers above are illustrative.)

Set `max_fee_per_run_xlm` in the config, or pass `--max-fee-xlm`, to cap what one run may spend. A plan over the cap sends nothing and exits with code 3. Archived entries are skipped, because extending can't bring them back; they need a restore.

| Exit code | Meaning |
|---|---|
| 0 | Done, or nothing to do |
| 1 | Error |
| 2 | `check` found entries that need attention |
| 3 | `extend` plan is over the fee cap |

### Restoring

An archived persistent entry can't be extended, only restored. `restore` finds archived entries (including an archived instance or Wasm), restores them, and then extends them right away so they don't lapse again, all within the same fee cap.

```bash
rentkeeper restore --config rentkeeper.toml --fee-account G...   # dry run
rentkeeper restore --config rentkeeper.toml --yes
```

Temporary entries are deleted when they expire, so they can't be restored. Some RPC servers leave archived entries out of their answers, so they show up as `missing`; pass `--include-missing` to try restoring those too. If an entry never existed, simulation fails and nothing is sent.

### Watching and alerts

```bash
# Check every hour, alert by webhook, change nothing
rentkeeper watch --config rentkeeper.toml --webhook-url https://hooks.example.com/...

# Check every 6 hours and extend due entries within the cap
RENTKEEPER_SECRET=S... rentkeeper watch --config rentkeeper.toml --interval 6h --yes

# One cycle, for cron
rentkeeper watch --config rentkeeper.toml --once
```

Alerts are JSON with a `text` field, so a Slack incoming webhook shows them as they are. See [docs/alerts.md](docs/alerts.md) for the format.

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

5. `extend` groups due entries by their extend-to value into `ExtendFootprintTTL` transactions of up to 20 keys, simulates each one for its resources and fee, stops if the total is over your cap, and only with `--yes` signs, submits and waits for each one in turn.

Learn more in [docs/ttl-explained.md](docs/ttl-explained.md), or read the full [documentation](https://rentkeeper-stellar.github.io/rentkeeper/): [configuration](docs/configuration.md), [commands](docs/commands.md), [alerts](docs/alerts.md) and [scheduling](docs/scheduling.md).

## Security

Rentkeeper only ever needs a fee-paying account, never a contract admin key. Use a dedicated account with a small balance, and pass its secret through the `RENTKEEPER_SECRET` environment variable (or another one named with `--secret-env`). Never put a secret in `rentkeeper.toml`. See [SECURITY.md](SECURITY.md).

## Roadmap

- [x] Network presets, TTL math, ledger keys
- [x] `rentkeeper.toml` with validation
- [x] Stellar RPC client
- [x] `status` and `check`, table and JSON output
- [x] `extend`: build, simulate and submit TTL extensions, dry run by default
- [x] Fee cap per run
- [x] `restore` for archived entries, instances and Wasm
- [x] Webhook alerts and `watch` mode
- [x] GitHub Action (`action/`)
- [x] Docs site
- [ ] `discover` keys from transaction footprints

## Project layout

```
crates/
  rentkeeper-core/   library: presets, TTL math, keys, config, RPC client, extend, restore, alerts, watch
  rentkeeper-cli/    the rentkeeper binary
config/examples/     example rentkeeper.toml
docs/                the documentation book (mdBook)
action/              GitHub Action
scripts/             maintainer scripts
```

## Maintainers

| Maintainer | GitHub |
|---|---|
| Fayyo | [@Fayyo](https://github.com/Fayyo) |

Questions and ideas are welcome in [GitHub issues](https://github.com/Rentkeeper-stellar/rentkeeper/issues). Mention @Fayyo if you need a maintainer.

## Contributing

Contributions are welcome, including through the Stellar Wave on Drips. Read [CONTRIBUTING.md](CONTRIBUTING.md) first: comment on an issue to ask for it, wait to be assigned, and open one pull request per issue.

## Contributors

Thanks to everyone who has helped build Rentkeeper.

<a href="https://github.com/Rentkeeper-stellar/rentkeeper/graphs/contributors">
  <img src="https://contrib.rocks/image?repo=Rentkeeper-stellar/rentkeeper" alt="Contributors" />
</a>

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option. This is the usual choice for Rust tools, and it lets teams embed Rentkeeper whichever license their own project uses.

Unless you explicitly state otherwise, any contribution you intentionally submit for inclusion in this project, as defined in the Apache-2.0 license, is dual licensed as above, without any additional terms or conditions.
