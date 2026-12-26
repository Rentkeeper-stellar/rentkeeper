# Running it on a schedule

Rentkeeper is most useful when it runs by itself. Pick a threshold longer than the gap between runs, with room to spare: with a daily run and a 7-day threshold, Rentkeeper has six chances to catch a run that failed.

## cron

```cron
# Every day at 06:00: extend due entries and alert on anything left over
0 6 * * * RENTKEEPER_SECRET=S... /usr/local/bin/rentkeeper watch --config /etc/rentkeeper.toml --once --yes >> /var/log/rentkeeper.log 2>&1
```

Keep the secret in a file only root can read, and load it in a wrapper script, rather than in the crontab itself.

## A long-running process

```bash
RENTKEEPER_SECRET=S... rentkeeper watch --config rentkeeper.toml --interval 6h --yes
```

Run it under systemd, Docker or any supervisor that restarts it if it exits.

## GitHub Actions

The repo ships an action that installs Rentkeeper and runs one command. A scheduled workflow is often the simplest place to run it:

```yaml
name: Keep contract storage alive
on:
  schedule:
    - cron: "0 6 * * *"
  workflow_dispatch:

jobs:
  rentkeeper:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: Rentkeeper-stellar/rentkeeper/action@main
        with:
          command: watch
          config: rentkeeper.toml
          args: --once --yes
        env:
          RENTKEEPER_SECRET: ${{ secrets.RENTKEEPER_SECRET }}
          RENTKEEPER_WEBHOOK_URL: ${{ secrets.RENTKEEPER_WEBHOOK_URL }}
```

Store the fee account's secret as a repository secret. For a check that only fails the job, without sending anything, use `command: check` and leave out the secret.
