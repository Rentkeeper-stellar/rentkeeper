# Configuration

Rentkeeper reads `rentkeeper.toml` when you pass `--config`. Without a config file, you can still inspect one contract with `--contract` and `--key` flags. Unknown fields are an error, so a typo such as `netwrok` is caught with its line number.

A full example lives in `config/examples/rentkeeper.toml`.

## Top level

| Field | Type | Default | Meaning |
|---|---|---|---|
| `network` | string | `testnet` | Preset: `testnet`, `futurenet`, `mainnet` or `local` |
| `rpc_url` | string | from preset | Stellar RPC endpoint. Required for `mainnet`, which has no default. |
| `network_passphrase` | string | from preset | Only needed for a custom network |
| `max_fee_per_run_xlm` | number | no cap | The most one run of `extend`, `restore` or `watch --yes` may spend on fees. Must be positive. |

Command-line flags win over the file: `--network`, `--rpc-url`, `--passphrase` and `--max-fee-xlm`. The environment variables `RENTKEEPER_NETWORK`, `RENTKEEPER_RPC_URL` and `RENTKEEPER_NETWORK_PASSPHRASE` work like the flags.

## `[alerts]`

| Field | Type | Default | Meaning |
|---|---|---|---|
| `webhook_url` | string | none | Where `watch` posts alerts. `--webhook-url` or `RENTKEEPER_WEBHOOK_URL` overrides it. |
| `warn_within_ledgers` | integer | each contract's threshold | Alert when an entry has this many ledgers or fewer left |

See [alerts.md](alerts.md) for the payload.

## `[[contract]]`

One section per contract. At least one is required.

| Field | Type | Default | Meaning |
|---|---|---|---|
| `id` | string | required | Contract address, `C...` |
| `name` | string | none | Short name shown in output and alerts |
| `include_instance` | bool | `true` | Watch the contract instance entry |
| `include_wasm` | bool | `true` | Watch the Wasm code the instance runs |
| `threshold_ledgers` or `threshold_days` | integer | 7 days | An entry with this much or less left is `due` |
| `extend_to_ledgers` or `extend_to_days` | integer | 30 days | How far `extend` pushes a due entry |

Set ledgers or days for each value, not both. The threshold must be lower than extend-to, or every run would extend again. A day is 17,280 ledgers at 5 seconds a ledger.

## `[[contract.key]]`

One section per storage key.

| Field | Type | Default | Meaning |
|---|---|---|---|
| `symbol` | string | | A plain symbol key, such as `Admin` (1 to 32 characters of a-z, A-Z, 0-9 and _) |
| `xdr` | string | | Base64 XDR of an `ScVal`, for compound keys such as `Balance(Address)` |
| `durability` | string | `persistent` | `persistent` or `temporary` |
| `label` | string | the symbol | Name shown in output; useful for XDR keys |

Give `symbol` or `xdr`, not both.

### Finding the XDR of a compound key

A key such as `DataKey::Balance(Address)` is an `ScVal` vector holding the symbol `Balance` and the address. The Stellar CLI's `stellar contract read` command lists a contract's entries with their keys; see `stellar contract read --help` for its XDR output option. A helper command that builds the XDR for you is planned.

## Example

```toml
network = "mainnet"
rpc_url = "https://your-rpc.example"
max_fee_per_run_xlm = 2

[alerts]
webhook_url = "https://hooks.example.com/rentkeeper"
warn_within_ledgers = 34560   # two days

[[contract]]
name = "escrow"
id = "C..."
threshold_days = 10
extend_to_days = 60

  [[contract.key]]
  symbol = "Admin"

  [[contract.key]]
  symbol = "Config"

[[contract]]
name = "token"
id = "C..."
include_wasm = false   # a Stellar Asset Contract has no Wasm
```
