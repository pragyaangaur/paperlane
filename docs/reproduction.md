# Rebuilding Lean projects, 28 December 2026

Run `cargo run --locked --release -- reproduction` in the repository root. The [study](https://pragyaangaur.dev/paperlane/reproducibility.html) renders the same calculation. Its inputs remain fixed when the catalogue updates.

## Inputs

Both files in `data/snapshots/2026-12-28-b23183428851.*` come from [revision b23183428851](https://github.com/pragyaangaur/paperlane/tree/b23183428851b53474e3a2db033bbb7df99c76a6). To independently reconstruct the inputs, use a separate clean checkout at that revision. It predates the Rust migration and uses the following Python commands

```sh
PAPERLANE_DATA_REVISION=$(git rev-parse HEAD) python3 -m paperlane build --out _site --base-url https://pragyaangaur.dev/paperlane
git rev-parse HEAD > _site/commit.txt
python3 scripts/verify_site.py _site
python3 scripts/freeze_dataset.py --dataset _site/lean/v1
python3 - <<'PY'
from pathlib import Path
import json
dataset = Path("_site/lean")
catalogue = json.loads((dataset / "catalogue.json").read_text())["papers"]
revision = json.loads((dataset / "v1/builds.json").read_text())["revision"]
payload = {"revision": revision, "papers": {k: v["status"] for k, v in sorted(catalogue.items())}}
Path("data/snapshots/2026-12-28-b23183428851.json").write_text(json.dumps(payload, separators=(",", ":")))
PY
```

The ZIP stores the repository export and its manifest. Compare the SHA-256 of the uncompressed builds.json for a check independent of ZIP compression. The separate JSON preserves catalogue records that have no repository result, including archive-only checks.

## Counting rules

- The chart uses the latest linked evidence at the snapshot, grouped by immutable receipt URL. Multiple linked directories or revisions can contribute separate observations. A shared receipt contributes once. There is no weighting by number of papers. Repository names are counted case-insensitively.
- For failures we use the stored reason. Unclassified evidence stays unclassified. Timeouts, infrastructure interruptions, unavailable tooling and partial replay do not establish a compiler failure. Only complete clean results enter the clean category.
- The table groups by source-qualified identifier, including archives. A record is checked if any status is builds, sorry, fails, timeout or error. One builds result qualifies for the clean column even if another project failed. The source ID can refer to a newer manuscript than the paper version originally linked by the repository.
- Historical discovery is incomplete. Code availability, discoverability and conventions such as using Lake influence which projects are checked. The formalized statement's fidelity, theorem coverage, novelty and correctness of unformalized claims need separate review. Project code runs during builds. This is a reproducibility observation, not adversarial verification.

## Later scope review

The frozen study reproduces the labels in the original export. A later review found that three of its 1,007 clean observations reported zero inspected project theorems. Another 22 had no theorem count available. Requiring a positive inspected count gives 982 clean observations out of 1,167. This stricter count still cannot establish that a theorem matches the paper. Fresh reports now classify an explicit zero as incomplete and distinguish it from an unavailable inspection.
