#!/usr/bin/env bash
# Fetch the complete installer before executing it. A failed download piped
# to sh can appear successful and leave the next step without elan.
set -euo pipefail
installer=$(mktemp)
trap 'rm -f "$installer"' EXIT
curl --fail --silent --show-error --location --retry 5 --retry-max-time 150 \
  --connect-timeout 15 --max-time 60 --output "$installer" \
  https://raw.githubusercontent.com/leanprover/elan/master/elan-init.sh
sh "$installer" -y --default-toolchain none
"$HOME/.elan/bin/elan" --version
echo "$HOME/.elan/bin" >> "$GITHUB_PATH"
