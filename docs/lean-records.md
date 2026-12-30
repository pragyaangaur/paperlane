# Lean records and paper correspondence

Paperlane publishes the current build result for each repository and an immutable, content-addressed JSON record for each observation. The result page links to that record. The path contains the repository, the built commit and a SHA-256 digest of the JSON. Historical summaries that predate the full records are marked `historical-summary`; absent fields are unknown. Results with no available commit use an `unavailable` path segment.

## Citing a check

Choose **Cite this check** on a paper or build report, then **Copy citation**. The text includes the result, date, abbreviated revision or archive hash, and a link to the observation. Use it in a paper comment or release note. The README badge continues to follow the latest result.

The URL at `checks/<digest>.html` uses the SHA-256 of the original JSON receipt. The page shows the full source identifier and links to the receipt and current report for corrections. The layout can change. The linked observation stays fixed. The current repository entries in `lean/papers.json` and `lean/hexagon-papers.json` and archive observations in `lean/source-builds.json` expose `citation_url`. It is null for missing source identifiers and checks that found no compiled modules. Legacy summaries retain their JSON links only.

The theorem report reads up to 50 source-authored theorem types and their transitive axiom dependencies from Lean's compiled environment. When the declared type is a reducible proposition alias, the report also gives its unfolded type. It includes `sorryAx` and all standard axioms actually used. Author-mapped declarations and named Comparator challenge results take priority; the remaining selection is alphabetical. A report can be partial; its `total` and `complete` fields describe the coverage.

If Lean lacks `collectAxioms`, Paperlane retries the project-wide dependency walk within the same time limit. A successful retry reports project totals and leaves individual theorem rows unavailable. For projects with more than 3,000 eligible modules, Paperlane skips inspection and records the reason in `axiom_note`. Missing counts are unknown. They do not mean zero theorems or zero dependencies.

## Standalone modules

Some projects compile several independent solutions that reuse declaration names. When a joint inspection fails, Paperlane tries each module separately for projects with 2 to 32 compiled modules, sharing the original 20-minute inspection budget. Every module must finish before Paperlane publishes a combined summary. Each inspection counts only declarations owned by its target module. The overall axiom list combines dependencies across the targets.

For this fallback, `theorem_report.separate_modules` lists the modules and each row carries a `module` field. Use the pair `(module, name)` to distinguish declarations. A name-only paper mapping remains unresolved when more than one module declares it or the separate report is truncated.

## Author-supplied mappings

Add a file named `paperlane.json` to the root of the Lean project (or the repository root). Use the following format, substituting the actual identifiers and declarations.

```json
{
  "schema": 1,
  "papers": [
    {
      "source": "arxiv",
      "id": "2610.00001",
      "version": 1,
      "results": [
        {"label": "Theorem 1.2", "declaration": "MyProject.main", "note": "Under the hypotheses stated in Section 1."},
        {"label": "Lemma 3.4", "declaration": "MyProject.auxiliary"}
      ]
    }
  ]
}
```

Use the fully qualified Lean declaration name, the paper's identifier without a version suffix, and the actual version number. For a Hexagon paper use `"source": "hexagon"`. The optional note can explain differences in hypotheses, scope or coverage.

Paperlane gives priority to the named declarations when collecting detailed theorem reports. It records whether each declaration was observed in the compiled environment and whether the mapping refers to the current listed paper version. The mapping itself is explicitly attributed to the author. A successful build and an observed declaration are evidence about the formal artifact; correspondence with the informal mathematical statement requires mathematical review.

The manifest is optional and limited to 128 KiB and 200 mapped results per project. The repository and evidence pages are linked from the existing arXiv-keyed `lean/papers.json`; the new fields are additive.

## External inputs and hypotheses

The same manifest can include an optional `external_inputs` array. Each entry is an author-reported status, for example:

```json
{
  "label": "Prime number theorem",
  "status": "assumed",
  "declaration": "MyProject.PrimeNumberTheoremInput",
  "reference": "Section 2 of the paper",
  "note": "The source theorem and its translation remain external."
}
```

Use `assumed`, `proved`, `derived`, `retired` or `unknown`. `declaration`, `reference` and `note` are optional. Paperlane also reads structured `EXTERNAL_INPUTS.json` catalogues that provide `id` and `status`, preserving the original status as reported by the author. Unrecognised statuses are displayed as unknown and retain their original label. Documentation files are linked at the built commit.

A proof theorem that depends on `sorryAx` is reported as a sorry dependency even if the warning arose in a designated statement-only module. The theorem report separately lists propositional parameters in each elaborated theorem type, when collected, as well as dependencies reported by Lean's axiom collector. A proposition supplied as a theorem argument does not enter the axiom set merely because it is a premise. `AXIOMS` documents are linked under author axiom documentation so recorded axiom output does not appear as assumed mathematical input.

## Check a specific revision

The build normally checks the current default branch. To request a cited commit, run the manual **Lean builds and email** GitHub Action with `force` set to the repository (`owner/name`) and `revision` set to its full 40- or 64-character Git SHA. The long-build workflow accepts the same inputs. A contributor can also request the pinned check through a Paperlane issue. The result reports the actual checked-out SHA and identifies it as a pinned revision; a fetch failure is recorded as an error. The immutable record remains available after later checks.

Some repositories already document their manuscript-to-Lean correspondence without a Paperlane manifest. Paperlane can record these public, explicitly documented mappings in `data/lean-documentation.json`, with a source file and the exact repository commit. They are applied only to that commit and credited to the repository documentation. The same file can contain commit-pinned external input catalogues from publicly documented sources. A manifest in the checked project takes precedence.

For a project with stable declaration names, a repository entry can set `report_priority` with a project `path` and a reviewed `from_revision`. When a new commit has no mapping of its own, the inspector looks for those names in the newly compiled modules before filling the 50 available rows alphabetically. Only names guide selection. Statements and dependencies come from the new build. Labels, source lines and correspondence with the paper stay tied to the reviewed commit.

## Source-linked result numbers and scope notes

A result mapping can specify `"source_path": "MyProject/Main.lean"` (relative to the repository root) and `"source_line": 42`. Paperlane links directly to that line at the checked commit, independently of whether the compiled declaration report has collected the name. Numbered-result links appear on the repository report and the linked paper's own HTML and Markdown pages. The source URL is included in the Lean JSON API. Paper versions may have different numbering; supply one mapping for each applicable version. Up to 200 mapped results are retained, while the compiled theorem detail collection remains bounded to 50 declarations.

A paper entry can also include a `"scope"` text field, with `"results": []` when there is no declaration map. This is a paper-version-specific author note describing the parts covered by the formalization, explicit assumptions, external computational certificates, or differences from the manuscript. It appears on the paper and repository pages.

The theorem counts distinguish source-authored declarations (those with their own source ranges, excluding generated/internal declarations by the counting rule) from all theorem constants inspected by the axiom collector in compiled project modules. Neither count is a count of numbered manuscript results.

## Versioned source archives

A paper can supply a Lake project in its public arXiv or Hexagon source archive. These builds use the same Lean collector, and record the downloaded archive SHA-256 in place of a Git commit, along with the source identifier, exact version, project directory and result. The checked-source API is `lean/source-builds.json`. Archive receipts are published under `lean/artifacts/<source>/<versioned-id>/records/<archive-sha256>/<receipt-sha256>.json`. An arXiv and a Hexagon paper with the same numeric identifier have distinct archive records. The combined Lean RSS includes archive builds.

## Lookup by paper or author

Start at [the author dashboard](https://pragyaangaur.dev/paperlane/authors.html) or [coverage](https://pragyaangaur.dev/paperlane/stats.html). The following files are public JSON under `https://pragyaangaur.dev/paperlane/lean/v1/`.

| File | What it contains |
| --- | --- |
| `hexagon/2612.03560.json` | Latest catalogued Hexagon version, source URL, authors and projects |
| `arxiv/2611.17373.json` | Corresponding arXiv lookup. Replace the slash in a legacy identifier with a hyphen. |
| `authors.json` | Exact published names mapped to source-qualified keys, plus compact paper summaries |
| `stats.json` | Coverage by source, linked repository statuses, archive count and 14 days of activity in UTC |

Use the unversioned identifier in the filename and compare the returned version to the revision you need. A missing file means the ID is absent from this snapshot. Resolve relative `report`, `page` and `badge` paths against the site root above `lean/`. Only checked projects include a receipt. A project marked `unmatched` has a repository report whose revision or folder could not be matched. A shared repository may occur in many records. Use the receipt URL to deduplicate observations.

For example, to list the declarations actually observed for the current paper version, run

```sh
curl -fsSL https://pragyaangaur.dev/paperlane/lean/v1/hexagon/2612.03560.json |
  jq '.projects[].mappings[]? | select(.current_version) | .results[] | select(.declaration_found == true) | .declaration'
```

A name match only confirms that the compiled report included that declaration. Read the author's scope and the Lean statement to assess correspondence. Missing rows in a sampled report cannot establish absence from the library. Names can be shared or spelled differently across records. Historical activity counts unique repository and observation-time pairs including retries, while coverage counts each source ID once.

When a paper has a single matched repository, `paper_badge` gives its source-specific SVG path. Pair that image with the paper's `page`. For multiple projects use each project's own badge and report to avoid presenting a single status for the entire paper.

## Coverage and snapshots

[Coverage](https://pragyaangaur.dev/paperlane/stats.html) counts source-qualified paper IDs. Multiple revisions count once. An arXiv and a Hexagon record can describe the same work. Inclusion requires a Lean mention or a detected Lean repository. Neither denominator is the platform's total output.

A paper with at least one matching repository or source archive receipt is checked, including failed and incomplete attempts. A clean paper count requires at least one result marked `builds`. A second project on that paper can still have proof gaps. Each paper lookup has a stage of `checked`, `candidate` (a selectable repository), `review` (a link or source that needs resolution), or `unlocated`. Candidates are potential work, not a count of running jobs. The history in `current_papers_by_first_check` projects today's links onto the earliest available project evidence with matching directory and, where specified, revision. It cannot reconstruct when a link first appeared.

Repository reports compare an unsuccessful observation with the last recorded clean build. Only a changed commit with a known matching directory and new failures or proof gaps triggers a possible regression. Timeouts, incomplete observations and missing historical directory data remain inconclusive. A comparison link identifies a range of changes, without attributing the cause to a particular commit.

Use the [current dataset ZIP](https://pragyaangaur.dev/paperlane/lean/v1/builds.zip) when comparing formats or verifying checksums. It contains CSV, JSON, JSON Lines and the matching manifest from one deployment. Verify against the manifest inside the ZIP. Separate requests during publication can see different revisions. Save the bundle with its revision for reproducibility. The URL follows the latest deployment.

The [CSV](https://pragyaangaur.dev/paperlane/lean/v1/builds.csv), [JSON](https://pragyaangaur.dev/paperlane/lean/v1/builds.json) and JSON Lines formats share one row per matched paper and repository. Source archive records are separate. The CSV quotes formula-like text with a leading apostrophe. Read IDs as strings to preserve trailing zeros. Use JSON for native types and exact values. Missing measurements must not be interpreted as zero. A count of warnings is not a count of missing mathematical proofs.

The v1 manifest includes the source revision and download digests. Fixed ZIP snapshots include both formats and a checksum manifest. Cite the full revision and the receipt links. Paperlane's own data is CC BY 4.0. Original works and repository content retain their respective rights.

To freeze a release, run a site build from a clean checkout with `PAPERLANE_DATA_REVISION=$(git rev-parse HEAD)` and the production base URL, then run `paperlane freeze-dataset`. The filename contains the latest observed check date and the abbreviated revision. A subsequent site build publishes the archived file alongside the rolling downloads.

The public table uses `coverage_by_day` instead. It reconstructs counts from each day's own Git tree using the current matching rules. Revisions are included with the counts. A library added later does not increase a previous day's total. The last row is a live partial day. Discovery fills missing recent days on its normal schedule. To backfill a gap, run `paperlane coverage-history YYYY-MM-DD YYYY-MM-DD` in a full checkout with inclusive UTC dates.

### Papers sharing a repository

Use the report and badge URLs supplied by the paper API. A repository can host several independent Lake projects. The general repository URL still describes the repository check. A reviewed paper can instead point to a dedicated report under `lean/_projects/`. Its identifier hashes the lowercased repository name, full Git revision and exact directory. Two papers citing the same checkout and directory can share one result. A different directory or revision gets a separate check.

The reviewed links in `data/project-links.json` specify a source ID, paper version, citation URL, commit, directory and Lake configuration. The manual **Pinned paper projects** workflow checks up to 12 missing targets per run. Each result and its history are published independently under `data/scoped/`. The renderer checks the project identity and paper version before displaying a badge. A checkout without the requested commit cannot establish a match. A green badge covers the project at that revision. Assessing which statements correspond to the paper requires separate evidence.

In `lean/v1/stats.json`, `projects` and `project_statuses` count linked project reports. The counts in `incomplete_project_reasons` divide linked project reports with status `error` by the recorded diagnostic. The coverage page links each group to its project reports. A `partial` result requires a successful replay of the reviewed subset. It stays incomplete for the full project. A `custom` result identifies a separate build procedure, and `theorems` records a completed inspection with zero project theorem declarations. The repository totals group by repository name and use its most recent linked check. Downloadable build rows retain the real repository name, project directory, commit and immutable receipt.

## Statement files and additional targets

A module named Statements can contain actual proofs. For new checks Paperlane only sets aside a conventional statement file when the recognised theorem bodies are explicit placeholders, or a comparator explicitly designates a challenge module. Ambiguous files stay in scope. Older receipts retain the observation made at the time.

A reviewed entry in `data/lean-documentation.json` can name a project directory and explicit Lake targets for one commit. For example the Brownian images checkout puts its manuscript correspondence in the separate Solution library. Paperlane builds both BrownianImages and Solution at that revision. The receipt preserves the target list.

A completed inspection reporting zero project theorems now gives an incomplete check. The default target may only import dependencies or build a starter file. A missing count instead means that inspection data is unavailable. Paperlane can still report compilation in that case. Where the repository documents the intended targets or a populated directory, the revision-specific check records that scope.

## Cross-listed papers and build receipts

The coverage API counts each checked source ID once in `checked`. To reproduce
`checked_after_explicit_links`, take each checked record's source-qualified key.
For a Hexagon record with an explicit `arxiv_id`, substitute `arxiv:` followed
by that identifier without its version suffix. Count the distinct keys. Unlinked
duplicates can remain. This grouping never transfers a check to another version.
`distinct_receipts` counts the different `record_url` values across those paper
records, including source archives. A receipt can support multiple records.

### Reading the source checkout

The current results in `data/lean.json` and historical evidence in `data/lean-history.json` can share a declaration report. A result with `theorem_report_sha256` stores its full `theorem_report` object in `data/theorem-reports/<first two hex digits>/<digest>.json`. The digest covers the exact UTF-8 bytes, including the final newline. Smaller reports and older checkouts can store the object inline. Historical summary records can lack a declaration report.

Use the loader to read either layout and verify referenced files. Public API responses and immutable receipt JSON include their available evidence inline.

```rust
use paperlane::leancheck::load;
use std::path::Path;

fn main() -> anyhow::Result<()> {
    let current = load(Path::new("data/lean.json"))?;
    let history = load(Path::new("data/lean-history.json"))?;
    println!("{} current repositories", current.as_object().unwrap().len());
    println!("{} histories", history.as_object().unwrap().len());
    Ok(())
}
```
