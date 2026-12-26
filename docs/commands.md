# Commands

Every command takes either `--config rentkeeper.toml` or `--contract C...` with optional `--key`, `--key-xdr`, `--durability`, `--no-instance`, `--no-wasm` and `--threshold-days`. Network flags are the same everywhere: `--network`, `--rpc-url` and `--passphrase`.

Commands that can send transactions (`extend`, `restore`, `watch --yes`) also take:

| Flag | Meaning |
|---|---|
| `--yes` | Sign and submit. Without it, nothing is sent. |
| `--secret-env NAME` | Environment variable holding the fee account's `S...` secret. Default `RENTKEEPER_SECRET`. |
| `--fee-account G...` | Fee account address, to simulate fees in a dry run without a secret |
| `--max-fee-xlm N` | Fee cap for this run. Overrides `max_fee_per_run_xlm`. |
| `--json` | JSON output |

The secret is never read from a flag or the config file, so it stays out of shell history and version control.

## `status`

Prints every watched entry with its expiry ledger, ledgers left, rough time left and state (`ok`, `due`, `archived` or `missing`), then a one-line summary. `--json` prints the same as JSON, including each entry's ledger key as base64 XDR.

## `check`

Same as `status`, but exits with code 2 when anything is due, archived or missing. Use it in CI or cron to find out before your users do.

## `extend`

Plans, simulates and (with `--yes`) submits TTL extensions for due entries.

1. Due entries are grouped by their extend-to value, up to 20 keys per transaction.
2. Each transaction is simulated to get its resources and fee.
3. If the total is over the cap, nothing is sent and the exit code is 3.
4. With `--yes`, transactions are signed, sent and confirmed one at a time. The first failure stops the run.
5. Entries are read again and a summary is printed.

Archived and missing entries are listed as skipped, with the reason.

## `restore`

Restores archived persistent entries, archived instances and archived Wasm, then extends them right away within what is left of the cap. Temporary entries can't be restored. `--include-missing` also tries persistent entries that the RPC returned nothing for; if one never existed, simulation fails and nothing is sent.

## `watch`

Runs a cycle every `--interval` (default `1h`, at least `1m`):

1. Read every entry.
2. With `--yes`, extend due entries within the cap.
3. Post an alert for anything still close to expiry, archived or missing.

Errors, failed transactions and over-cap plans are sent as alerts too, and never stop the loop. `--once` runs one cycle and exits with code 1 if it hit an error, for cron.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | Done, or nothing to do |
| 1 | Error |
| 2 | `check` found entries that need attention |
| 3 | `extend` or `restore` plan is over the fee cap |
