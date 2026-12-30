#!/usr/bin/env bash
# Always run optimized code. Build locally on a fresh runner or after a miss.
set -euo pipefail
bin="${RUNNER_TEMP:?}/paperlane-bin"
mkdir -p "$bin"
if [[ -n ${CLI_FILE:-} && -s $CLI_FILE ]]; then
  install -m 755 "$CLI_FILE" "$bin/paperlane"
  echo "reused=true" >> "$GITHUB_OUTPUT"
else
  cargo build --locked --release --bin paperlane
  install -m 755 target/release/paperlane "$bin/paperlane"
  echo "reused=false" >> "$GITHUB_OUTPUT"
fi
if [[ ${1:-} == --verifiers ]]; then
  # Link the small adapter to this runner's interpreter. Never share it.
  PYO3_PYTHON=$(command -v python3)
  export PYO3_PYTHON
  cargo build --locked --manifest-path verifier-adapter/Cargo.toml --target-dir target
  install -m 755 target/debug/paperlane-verifier "$bin/paperlane-verifier"
  # The release integration test runs Cargo's sibling binary directly.
  mkdir -p target/release
  cp "$bin/paperlane-verifier" target/release/
fi
echo "$bin" >> "$GITHUB_PATH"
echo "sha=$(sha256sum "$bin/paperlane" | cut -d' ' -f1)" >> "$GITHUB_OUTPUT"
