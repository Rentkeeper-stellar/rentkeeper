# Alerts

`rentkeeper watch` posts an alert to a webhook when something needs attention. Set the webhook in `rentkeeper.toml`:

```toml
[alerts]
webhook_url = "https://hooks.example.com/rentkeeper"
warn_within_ledgers = 17280   # about one day
```

or with `--webhook-url`, or the `RENTKEEPER_WEBHOOK_URL` environment variable.

## When an alert is sent

| Kind | When |
|---|---|
| `attention` | An entry has `warn_within_ledgers` or fewer left, or is archived or missing. Without `warn_within_ledgers`, entries at or under their contract's threshold count. |
| `over_budget` | `--yes` was given, but the plan cost more than the fee cap. Nothing was sent. |
| `run_failed` | Reading entries, simulating or submitting failed. |

With `--yes`, `watch` extends due entries first and reads them again, so the `attention` alert only lists what is still a problem afterwards.

## Payload

```json
{
  "source": "rentkeeper",
  "kind": "attention",
  "network": "testnet",
  "text": "Rentkeeper on testnet: 2 entries need attention: vault/Admin (4120 ledgers left), vault/Old (archived)",
  "entries": [
    { "contract": "vault", "label": "Admin", "state": "due", "ledgers_left": 4120 },
    { "contract": "vault", "label": "Old", "state": "archived", "ledgers_left": 0 }
  ]
}
```

`text` lists the first five entries and says how many more there are. `entries` always lists all of them. `contract` is the name from the config, or the contract address when there is no name.

## Delivery

Rentkeeper waits up to 10 seconds for an answer. It retries a server error (5xx) or a network failure up to three times, waiting 1, 2 and then 4 seconds. It does not retry a client error (4xx), because the same request will fail again. An alert that can't be delivered is logged and never stops `watch`.
