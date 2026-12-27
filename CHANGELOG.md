# Changelog

All notable changes are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.1.0] - 2026-12-28

### Added

- `status` and `check`: read the TTL of a contract's instance, Wasm code and data keys, as a table or JSON. `check` exits with code 2 when anything needs attention.
- `extend`: plan, simulate and submit TTL extensions within a fee cap. Dry run by default; `--yes` submits.
- `restore`: restore archived persistent entries, instances and Wasm, then extend them.
- `watch`: check on an interval, extend within the cap with `--yes`, and post webhook alerts. `--once` for cron.
- `rentkeeper.toml` with validation, network presets for testnet, futurenet, mainnet and local.
- Docs site built with mdBook, and a GitHub Action.
- Live testnet checks in CI: a read check on every push, and a weekly test that sends a real extension.

[Unreleased]: https://github.com/Rentkeeper-stellar/rentkeeper/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/Rentkeeper-stellar/rentkeeper/releases/tag/v0.1.0
