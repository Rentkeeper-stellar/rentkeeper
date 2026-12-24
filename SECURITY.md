# Security

## Keys

Rentkeeper never needs a contract admin key. Extending or restoring an entry can be paid for by any account, so use a dedicated fee account with a small balance. Read its secret from an environment variable, never from a config file or the command line, where it ends up in shell history.

## Reporting a vulnerability

Please don't open a public issue for security problems. Use GitHub's private vulnerability reporting on this repository instead. We aim to reply within a few days.
