#!/usr/bin/env bash
# Compile only checked-in source and the locked dependencies before any
# third-party project is downloaded. No executable caches cross trust boundaries.
set -euo pipefail
cargo build --locked --profile ci --bin paperlane
echo "$PWD/target/ci" >> "$GITHUB_PATH"
