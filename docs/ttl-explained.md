# How Soroban TTL works

Soroban charges rent for storage by giving every entry a time to live (TTL), counted in ledgers. A ledger closes about every 5 seconds, so 17,280 ledgers is about a day.

## Three kinds of storage

| Durability | Used for | What happens when TTL runs out |
|---|---|---|
| Persistent | Balances, admin, anything that must not vanish | Archived. The contract can't read it until it is restored. |
| Instance | Contract-wide settings, stored with the contract instance | The whole instance is archived, together with its instance storage. |
| Temporary | Nonces, short-lived caches | Deleted for good. It can't be restored. |

The contract's Wasm code is a separate entry with its own TTL. If the code is archived, the contract can't run, even if its instance is live.

## Live until ledger

Each entry has a `live until` ledger: the last ledger in which it can be read. Stellar RPC returns it as `liveUntilLedgerSeq` from `getLedgerEntries`. Rentkeeper compares it with the latest ledger:

```
ledgers left = live until - latest ledger
```

An entry is still live on its `live until` ledger, and archived from the next one.

## Threshold and extend-to

Extending works with two numbers, both counted from the current ledger:

- **threshold**: extend only when the entry has this many ledgers or fewer left
- **extend to**: after extending, the entry lives at least this many ledgers from now

Rentkeeper flags an entry as `due` when `ledgers left <= threshold`. The threshold has to be lower than extend-to, or every run would extend again and pay again.

## Worked example

Your contract's `Admin` entry is live until ledger 1,300,000. The latest ledger is 1,250,000.

- Ledgers left: 1,300,000 - 1,250,000 = 50,000, about 2 days and 21 hours.
- With `threshold_days = 7` (120,960 ledgers), 50,000 is under the threshold, so `Admin` is `due`.
- With `extend_to_days = 30` (518,400 ledgers), extending sets its live until ledger to about 1,250,000 + 518,400 = 1,768,400.

## Picking values

- Pick a threshold longer than the longest gap between your runs, with room to spare. If Rentkeeper runs daily, a week gives you six chances to catch a failed run.
- Longer extend-to values mean fewer transactions but more rent paid up front. Thirty days is a reasonable start.
- The network caps how far ahead an entry can be extended. Persistent and instance entries are capped silently; temporary entries fail if you ask for more than the cap.
- Remember the Wasm entry. Several contracts can share one Wasm, and if it is archived, they all stop.
