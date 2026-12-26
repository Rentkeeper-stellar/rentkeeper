# Rentkeeper

Rentkeeper keeps a Soroban contract's state from expiring.

Every persistent entry, contract instance and Wasm blob on Soroban has a time to live counted in ledgers. A ledger closes about every 5 seconds, so a 30-day TTL is 518,400 ledgers. When the TTL runs out, the entry is archived and the contract can't read it until someone pays to restore it. Temporary entries are deleted outright.

Nothing warns you before that happens. A balance, an admin key or the contract's code can quietly drop out of reach, and the first sign is a failing transaction.

Rentkeeper fixes that from outside the contract:

- **It looks.** `status` and `check` read the TTL of every entry you care about and say how long each one has left.
- **It extends.** `extend` renews due entries within a fee cap you set. Anyone can pay to extend an entry, so it needs only a fee account, never an admin key.
- **It restores.** `restore` brings archived entries back and extends them right away.
- **It keeps watch.** `watch` does all of that on a schedule and posts an alert to a webhook when something needs a person.

Rentkeeper is a single Rust binary. It talks to any Stellar RPC server and needs no database or hosted service.

## Who it is for

- **Contract teams** who want their deployed contracts to keep working without a calendar reminder.
- **Operators** running many contracts who want one config file and one cron job.
- **Auditors and reviewers** who want to see, at a glance, which entries of a contract are close to archival.

## Where to start

- New to TTL? Read [How Soroban TTL works](ttl-explained.md).
- Ready to try it? Go to [Getting started](getting-started.md).
