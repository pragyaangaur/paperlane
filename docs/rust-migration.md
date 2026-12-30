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

## Optimized workflow builds

The Linux jobs use the locked release build. The older Cargo profile named `ci` inherits the same release settings. Use `cargo build --release --locked` for local performance measurements.

A passing push to main or a scheduled run of `tests.yml` provides a CLI for subsequent jobs with the same source and test files. The key includes the Rust code, lockfile, scripts, verifier adapter, tests, assets, request service and test workflow. Data-only commits can reuse that build. The scheduled test runs on the first and fifteenth of each month refresh the 30-day artifact.

Trusted jobs check the source key, repository, branch, trigger, workflow, commit, successful completion and archive checksum. They accept only the named executable. If it is absent, expired or fails a check, the job builds from the locked checkout. An installation from the rewrite branch cannot supply a production job. Deployment always generates and verifies the site against the checked-out data before publishing a changed revision.

The planner passes a short-lived copy to isolated workers in the same run. They check its SHA-256 against the planner’s output and compile locally on a miss. These jobs have no repository permissions. Workers link the optional adapter to their own Python interpreter before downloading any project. Publication jobs never execute a binary from a project worker.

To exercise the provenance checks locally, run `bash tests/cli-restore.sh`. It uses simulated GitHub responses, including a failed run, an unrelated workflow, a pull request and a modified archive. The Linux tests also require a separate worker to install and start the exact executable from the test job.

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
