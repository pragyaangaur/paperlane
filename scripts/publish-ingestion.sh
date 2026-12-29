#!/usr/bin/env bash
# Publish one metadata commit from a disposable Actions checkout. Other
# workflows may have published several build receipts during the scan.
set -euo pipefail
if [[ ${GITHUB_ACTIONS:-} != true || $# == 0 ]]; then
  echo "Expected an Actions checkout and the metadata paths to publish." >&2
  exit 1
fi
base=$(git rev-parse HEAD^)
for attempt in {1..8}; do
  if git push origin HEAD:refs/heads/main; then
    exit 0
  fi
  if [[ $attempt == 8 ]]; then
    echo "Could not publish the ingestion commit after $attempt attempts." >&2
    exit 1
  fi
  # Fetch just the current main snapshot, even in a depth-one checkout.
  # A normal pull can fetch unrelated branches and the full repository history.
  git fetch --no-tags --depth=1 origin refs/heads/main
  tip=$(git rev-parse FETCH_HEAD)
  if [[ $tip == "$(git rev-parse HEAD)" ]]; then
    exit 0
  fi
  if ! git diff --quiet "$base" "$tip" -- "$@"; then
    echo "Metadata changed upstream. Refusing to replace a concurrent ingestion." >&2
    exit 1
  fi
  git rebase --onto "$tip" "$base"
  base=$tip
done
