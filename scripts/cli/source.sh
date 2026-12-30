#!/usr/bin/env bash
# Hash committed trees, including the test suite. Sparse lab checkouts have
# the same Git tree IDs as a full checkout. Data-only updates can reuse a CLI.
set -euo pipefail
git ls-tree HEAD -- Cargo.toml Cargo.lock src scripts tests verifier-adapter paperlane \
  request-service .github/workflows/tests.yml | sha256sum | cut -d' ' -f1
