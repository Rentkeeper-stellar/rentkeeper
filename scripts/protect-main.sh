#!/usr/bin/env bash
# Apply the "Protect main" ruleset from .github/rulesets/protect-main.json.
#
# Usage:
#   scripts/protect-main.sh          # show what would be sent
#   scripts/protect-main.sh --yes    # create the ruleset with the gh CLI
#
# Rulesets on a private repo need a paid GitHub plan, so run this after the
# repo is public. Needs gh signed in as a repository admin.

set -euo pipefail

REPO="${REPO:-Rentkeeper-stellar/rentkeeper}"
FILE="$(dirname "$0")/../.github/rulesets/protect-main.json"

if [[ "${1:-}" != "--yes" ]]; then
  echo "would POST to repos/$REPO/rulesets:"
  cat "$FILE"
  echo
  echo "Dry run: nothing was changed. Run again with --yes to apply it."
  exit 0
fi

gh api --method POST "repos/$REPO/rulesets" --input "$FILE" --jq '"created ruleset \(.id): \(.name)"'
