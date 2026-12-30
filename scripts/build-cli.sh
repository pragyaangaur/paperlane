#!/usr/bin/env bash
# Compile only checked-in source and the locked dependencies before any
# third-party project is downloaded. No executable caches cross trust boundaries.
set -euo pipefail
cargo build --locked --profile ci --bin paperlane
echo "$PWD/target/ci" >> "$GITHUB_PATH"
if [[ ${1:-} == --verifiers ]]; then
  # Only the unprivileged runners executing authors' verifiers need CPython.
  PYO3_PYTHON=$(command -v python3)
  export PYO3_PYTHON
  cargo build --locked --manifest-path verifier-adapter/Cargo.toml --target-dir target
  cp target/debug/paperlane-verifier target/ci/
fi
