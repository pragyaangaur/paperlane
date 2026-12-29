#!/usr/bin/env bash
# Run only in the reviewed companion/formal/project checkout on the build runner.
set -euo pipefail
prior=$(mktemp -d)
trap 'rm -rf "$prior"' EXIT
revision=d7b1e4e9ad15b458329f9076645d9889060a3a7e
folder=D5/S3/Combinatorics
mkdir -p "$prior/$folder"
for module in ArrowWilfCharacterization ArrowWilfDefs ArrowWilfFixedInsertion; do
  file="$folder/$module.lean"
  curl -fsSL --retry 3 --max-time 45 \
    "https://raw.githubusercontent.com/the-omega-institute/trureturing/$revision/$file" \
    -o "$prior/$file"
done
# The pinned importer checks all three SHA-256 digests before copying anything.
python3 ../../bring_prior.py "$prior"
python3 ../../prepare_dependencies.py
