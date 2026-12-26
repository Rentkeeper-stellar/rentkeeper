#!/usr/bin/env bash
# Create Rentkeeper's labels and starter issues in one run.
#
# Usage:
#   scripts/create-issues.sh          # print what would be created
#   scripts/create-issues.sh --yes    # create them with the gh CLI
#
# Needs the GitHub CLI (gh), signed in with access to the repository.
# Running it twice creates the issues twice, so run --yes once.

set -euo pipefail

REPO="${REPO:-Rentkeeper-stellar/rentkeeper}"
APPLY=false
[[ "${1:-}" == "--yes" ]] && APPLY=true

run() {
  if $APPLY; then "$@"; else printf 'would run:'; printf ' %q' "$@"; printf '\n'; fi
}

label() { run gh label create "$1" --repo "$REPO" --color "$2" --description "$3" --force; }

label "complexity: trivial" "c2e0c6" "Small and self-contained"
label "complexity: medium"  "fbca04" "A standard feature or an involved fix"
label "complexity: high"    "d93f0b" "A complex feature, refactor or new integration"
label "type: feature"       "a2eeef" "New behavior"
label "type: docs"          "0075ca" "Documentation"
label "type: test"          "bfd4f2" "Tests and CI"
label "type: bug"           "d73a4a" "Something isn't working"
label "area: core"          "5319e7" "rentkeeper-core library"
label "area: cli"           "1d76db" "rentkeeper command line"
label "area: alerts"        "e99695" "Alerts and watch mode"
label "good first issue"    "7057ff" "Good for newcomers"

issue() {
  local title="$1" labels="$2" body="$3"
  run gh issue create --repo "$REPO" --title "$title" --label "$labels" --body "$body"
}

issue "feat(discover): find a contract's storage keys from transaction footprints" \
  "complexity: high,type: feature,area: core,area: cli" \
"## Summary
Stellar RPC can't list a contract's storage, so today users must type every key into rentkeeper.toml. Add a \`rentkeeper discover\` command that reads the footprints of a contract's recent transactions with \`getTransactions\` and collects every contract data key that belongs to it.

## Acceptance criteria
- [ ] \`rentkeeper discover --contract C... --ledgers N\` scans the last N ledgers
- [ ] Keys are deduplicated and keep their durability
- [ ] Keys that belong to other contracts, the instance key and Wasm keys are left out
- [ ] \`--output toml\` prints a valid \`[[contract]]\` section that \`Config::parse\` accepts
- [ ] \`getTransactions\` is added to the \`Rpc\` trait, \`HttpRpc\` and \`MockRpc\`, with paging
- [ ] Tests use recorded transaction fixtures, not the network

## Tech stack
Rust, \`stellar-xdr\` (TransactionEnvelope, SorobanTransactionData, LedgerFootprint), Stellar RPC \`getTransactions\`"

issue "feat(extend): size transactions to the network's resource limits" \
  "complexity: medium,type: feature,area: core" \
"## Summary
\`extend::plan\` puts at most 20 keys in one transaction (\`MAX_KEYS_PER_TX\`). That's safe but wasteful for small entries and can still be too much for large Wasm. Use simulation results to pack as many keys as fit, and split a transaction that goes over.

## Acceptance criteria
- [ ] A transaction whose simulation exceeds read bytes or footprint size limits is split in two and simulated again
- [ ] Small entries are packed into fewer transactions than today
- [ ] The fixed 20-key cap stays as an upper bound that can be set in config
- [ ] Unit tests with \`MockRpc\` cover splitting and packing

## Tech stack
Rust, \`rentkeeper-core/src/extend.rs\`, Soroban resource limits"

issue "test: run integration tests against a stellar/quickstart network in CI" \
  "complexity: medium,type: test" \
"## Summary
All tests use \`MockRpc\`. Add an integration suite that starts \`stellar/quickstart\` in local mode, deploys a small test contract, and runs status, extend and restore against it.

## Acceptance criteria
- [ ] A CI job starts the quickstart container and waits for RPC to be healthy
- [ ] The suite deploys a contract with a short TTL and a fee account funded by friendbot
- [ ] \`status\` shows the entry, \`extend --yes\` raises its TTL, \`restore --yes\` brings it back after it is archived
- [ ] The job is separate from the unit test job so it can't slow down every pull request

## Tech stack
GitHub Actions, Docker, \`stellar/quickstart\`, Stellar CLI, Rust integration tests"

issue "feat(keys): add a key encode helper for compound storage keys" \
  "complexity: medium,type: feature,area: cli" \
"## Summary
Keys such as \`Balance(G...)\` must be written as base64 XDR in rentkeeper.toml today. Add \`rentkeeper key encode\` that turns a readable form into ScVal XDR.

## Acceptance criteria
- [ ] Supports symbols, addresses (G and C), u32, i128, strings and vectors of these, such as \`[Balance, G...]\`
- [ ] Prints the base64 XDR, and with \`--toml\` a ready \`[[contract.key]]\` block
- [ ] \`rentkeeper key decode <xdr>\` prints the readable form
- [ ] Round-trip tests for every supported type

## Tech stack
Rust, \`stellar-xdr\` ScVal, \`stellar-strkey\`, clap"

issue "feat(alerts): add Slack and Discord message formats" \
  "complexity: trivial,type: feature,area: alerts,good first issue" \
"## Summary
Alerts are plain JSON with a \`text\` field. Add \`alerts.format = \"slack\" | \"discord\" | \"json\"\` so Slack gets Block Kit sections and Discord gets an embed.

## Acceptance criteria
- [ ] New \`format\` field in \`[alerts]\`, default \`json\`
- [ ] Slack payload uses blocks with one line per entry
- [ ] Discord payload uses an embed with a color per alert kind
- [ ] Tests check the JSON shape of each format
- [ ] docs/alerts.md shows an example of each

## Tech stack
Rust, serde_json, \`rentkeeper-core/src/alerts.rs\`"

issue "docs: publish a JSON schema for rentkeeper.toml" \
  "complexity: trivial,type: docs,good first issue" \
"## Summary
Editors such as VS Code (with Even Better TOML) can validate and complete TOML files from a JSON schema. Write one for rentkeeper.toml.

## Acceptance criteria
- [ ] \`schema/rentkeeper.schema.json\` covers every field in docs/configuration.md, with descriptions
- [ ] The example config validates against it in CI
- [ ] docs/configuration.md explains how to point an editor at it

## Tech stack
JSON Schema, TOML, GitHub Actions"

issue "feat(watch): expose Prometheus metrics" \
  "complexity: medium,type: feature,area: alerts" \
"## Summary
Operators running \`watch\` as a service want dashboards. Add \`--metrics-addr 127.0.0.1:9184\` that serves Prometheus metrics.

## Acceptance criteria
- [ ] Gauge of ledgers left per entry, labeled by contract and entry
- [ ] Counters for extensions, restores, fees spent in stroops, alerts sent and cycle errors
- [ ] Metrics are only served when the flag is given
- [ ] A test scrapes the endpoint after a mock cycle

## Tech stack
Rust, a small HTTP server (tiny_http or similar), Prometheus text format"

issue "feat(cli): generate shell completions" \
  "complexity: trivial,type: feature,area: cli,good first issue" \
"## Summary
Add \`rentkeeper completions <shell>\` for bash, zsh, fish and PowerShell.

## Acceptance criteria
- [ ] Uses \`clap_complete\`
- [ ] The README says how to install completions for each shell
- [ ] A test checks that each shell's output is not empty

## Tech stack
Rust, clap, clap_complete"

issue "docs: guide to choosing a mainnet RPC provider" \
  "complexity: trivial,type: docs,good first issue" \
"## Summary
Mainnet has no single public RPC, so \`--rpc-url\` is required there. Write a docs page on how to pick and configure one.

## Acceptance criteria
- [ ] New page in docs/ linked from SUMMARY.md and the configuration page
- [ ] Explains what Rentkeeper needs from an RPC (getLedgerEntries, simulateTransaction, sendTransaction, getTransaction)
- [ ] Covers running your own RPC and using a hosted one, without endorsing a provider
- [ ] Shows how to keep an API key out of rentkeeper.toml with RENTKEEPER_RPC_URL

## Tech stack
Markdown, mdBook"

issue "feat(config): allow per-key threshold and extend-to overrides" \
  "complexity: medium,type: feature,area: core" \
"## Summary
Policy is set per contract. Some keys, such as an admin key, deserve a longer extend-to than short-lived balances. Let \`[[contract.key]]\` override \`threshold_*\` and \`extend_to_*\`.

## Acceptance criteria
- [ ] \`threshold_ledgers\`, \`threshold_days\`, \`extend_to_ledgers\` and \`extend_to_days\` are accepted on a key
- [ ] The key's values win over the contract's; validation still requires threshold below extend-to
- [ ] \`inspect\` and \`extend::plan\` use the key's policy, and keys with different extend-to values land in separate transactions
- [ ] Tests for parsing, validation and planning

## Tech stack
Rust, serde, toml, \`config.rs\`, \`inspect.rs\`, \`extend.rs\`"

if ! $APPLY; then
  echo
  echo "Dry run: nothing was created. Run again with --yes to create these in $REPO."
fi
