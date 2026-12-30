#!/usr/bin/env bash
# Read-only comparison against the last Python implementation. Run from
# the repository root with full Git history and a local data revision.
set -euo pipefail
reference=75163b276c98075dee038cea7d21972c687d857b
revision=$(git rev-parse --verify "${1:-HEAD}^{commit}")
root=$(mktemp -d)
trap 'rm -rf "$root"' EXIT
mkdir "$root/original" "$root/candidate"
git archive "$reference" paperlane scripts tests | tar -x -C "$root/original"
git archive "$revision" data | tar -x -C "$root/original"
cp -R "$root/original/data" "$root/candidate/data"
mkdir -p "$root/candidate/paperlane"
cp -R paperlane/assets "$root/candidate/paperlane/"
export PAPERLANE_DATA_REVISION="$revision"
export PAPERLANE_REFERENCE_SITE="$root/reference-site"
export PAPERLANE_CANDIDATE_SITE="$root/rust-site"
base=https://pragyaangaur.dev/paperlane/
cargo build --release --locked --bin paperlane
binary="$PWD/target/release/paperlane"
(
    cd "$root/original"
    python3 -m unittest
    python3 -m paperlane build --base-url "$base" --out "$PAPERLANE_REFERENCE_SITE"
    echo "$revision" > "$PAPERLANE_REFERENCE_SITE/commit.txt"
    python3 scripts/verify_site.py "$PAPERLANE_REFERENCE_SITE"
)
minute=$(jq -er '.generated' "$PAPERLANE_REFERENCE_SITE/lean/v1/stats.json")
minute=${minute% UTC}
export PAPERLANE_BUILT_AT="${minute/ /T}:00Z"
(
    cd "$root/candidate"
    "$binary" build --base-url "$base" --out "$PAPERLANE_CANDIDATE_SITE"
    echo "$revision" > "$PAPERLANE_CANDIDATE_SITE/commit.txt"
    python3 "$root/original/scripts/verify_site.py" "$PAPERLANE_CANDIDATE_SITE"
)
cargo test --release --locked --test release full_release -- --ignored --nocapture
