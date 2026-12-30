# Verifying the Rust migration

The application and release tools live in `src/`. The static browser assets remain in `paperlane/assets/` and the temporary check service remains in `request-service/`. Neither needs a browser-side Rust runtime. The public site paths, API schemas, badges and immutable receipts retain their existing formats.

## Using the CLI

Build with `cargo build --release --locked`. From the repository root, run `export PATH="$PWD/target/release:$PATH"` for the examples below. Use `paperlane --help` for all commands.

| Previous invocation | Current invocation |
| --- | --- |
| `python -m paperlane build` | `paperlane build` |
| `python -m paperlane lean-plan` | `paperlane lean-plan` |
| `python -m paperlane.paper_requests plan` | `paperlane paper-requests plan` |
| `python -m paperlane.projects` | `paperlane projects` |
| `python -m paperlane.labs plan` | `paperlane labs plan` |
| `python -m paperlane.labwatch heads` | `paperlane labwatch heads` |
| `python -m scripts.coverage_history` | `paperlane coverage-history` |
| `python scripts/verify_site.py _site` | `paperlane verify-site _site` |
| `python scripts/freeze_dataset.py` | `paperlane freeze-dataset` |
| `python scripts/legacy_bundle.py _site legacy.zip` | `paperlane legacy-bundle _site legacy.zip` |

Custom scripts that import the old Python package need updating. Public integrations can keep using the published JSON. The [Rust loader](lean-records.md) verifies local report blobs and reads inline evidence too.

## Reproducing the comparison

Run the following from a full Git clone. The comparison uses a temporary directory, the Python code from commit `75163b276c98075dee038cea7d21972c687d857b`, the current Rust source, and identical data from the requested Git revision. The historical tests and reference build require Python 3.12 or newer. The comparison also uses Git, tar, Bash and jq.

```sh
cargo test --locked
node --check paperlane/assets/app.js
node --test request-service/test.mjs
bash scripts/compare-release.sh HEAD
```

To check newly published data before a proposed cutover, fetch the latest main branch and pass `origin/main` in place of `HEAD`. The script fixes the Rust build time to the reference minute and verifies the site under both implementations. Every path must exist in both trees. All files must have identical bytes except for two generated containers. The statistics JSON must parse to the same value. The ZIP must contain the same files and identical decompressed bytes. Receipt files are always compared byte for byte.

## Author verification workers

Ordinary ingestion, rendering, planning and evidence publication use the Rust executable. A few reviewed upstream projects supply Python verification scripts. The isolated worker builds a separate Rust host linked to CPython so these scripts can still run unmodified. The host directs matching temporary output to a fresh directory for independent replay. It needs a matching interpreter and Python development libraries on that runner.

```sh
PYO3_PYTHON="$(command -v python3)" cargo build --locked --manifest-path verifier-adapter/Cargo.toml --target-dir target
cargo test --locked --test workers verifier_keeps -- --ignored
```

For release binaries, add `--release` to both commands. The two binaries need to be in the same directory. The adapter test uses a synthetic script. To run local Lean smoke tests with Lean 4.36 on PATH, use `cargo test --locked --lib -- --ignored`. Production build workers run in separate jobs with no write credentials. Keep third-party projects out of publication and deployment jobs.

## Cutover and recovery

1. Check the branch tests and the full comparison on the newest data. Review the workflow diff and any upstream changes since the reference snapshot.
2. After approval, coordinate cutover between publication jobs. Previous workflows can check out a newer main during a run. Let jobs that still invoke Python complete before switching them over. Preserve newer catalogue data.
3. Confirm the deployed commit marker, request flow, catalogue, a badge, its receipt and the next scheduled ingestion. Keep private requests out of the public history.
4. If a regression appears, revert the migration changes as a separate commit while retaining all subsequent observations. Verify the rebuilt release before republishing. Do not reset the live branch to the historical snapshot.
