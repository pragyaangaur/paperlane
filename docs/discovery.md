# Lean discovery and scheduling

Paperlane publishes a combined paper catalogue from arXiv and Hexagon, and a separate immutable record for each observed GitHub build. Paper IDs are namespaced by source; repository names are canonicalized case-insensitively against known results.

## Inputs

- `data/days/` holds Lean discovery candidates from arXiv announcements and the complete announcement ID lists used for freshness checks. The daily math feed is consumed internally for fresh papers and replacements. It is no longer published as a general reader feed.
- `data/hexagon.json` holds Hexagon Lean discovery candidates and targeted works from the public works API, plus the complete observed version identifiers for a detail-only sweep.
- `data/registered.json` and `data/author_links.json` support explicit public author submissions.
- `data/discovery.json` stores supplemental candidates, source-version metadata, observed repository links and resumable scan cursors. It does not redistribute downloaded paper source or README contents.

`python -m paperlane discover` consumes known metadata, searches all arXiv categories for Lean-related terms, advances resumable recent and historical windows through the arXiv API and walks older Hexagon works using its public cursor. Since the Hexagon list response omits explicit formalization fields, a bounded detail sweep checks all observed version identifiers, including works with silent list metadata. Recent and resumable historical reverse scans search Lean-language GitHub repositories for public README references to either source. Repository references and exact paper titles provide discovery evidence, not theorem correspondence.

For unresolved candidates the discovery job reads the Hexagon work details when applicable, checks explicit public links, scans public arXiv and Hexagon source archives or PDF text, and searches GitHub READMEs for a qualified identifier or exact manuscript title. Source archives are inspected in memory with bounded downloads and decompression; no source from them is executed during discovery. When source archive Lean files exist, the catalogue can report their presence even without a GitHub link. Buildable Lake projects in either source archive enter a separate clean-runner queue. Every observation records the versioned source URL, SHA-256 of the downloaded archive, project directory and the same Lean theorem-level evidence available for repository builds. Archives are extracted with strict file, size and path checks.

Repository trees are searched recursively, and complete nested Lean projects are preferred over directories that only contain toolchain markers. A source-specific association carries its provenance. Shared Lean libraries commonly cited as dependencies are excluded from automatic discovery. The public repository-level report currently checks one selected Lake project per repository; an author can request a specific revision or provide more detailed mappings.

## Operational behavior

The scheduled `Lean discovery` workflow runs four times daily. Its persistent cursors and bounded candidate batches let it expand coverage gradually. Discovery checkpoints atomically between phases and saves completed observations even if the scan reaches its step time budget. API failures and unavailable sources are retried through subsequent runs. `--arxiv-id` and `--hexagon-id` support immediate targeted metadata lookup. Historical coverage is incomplete until the scans finish and cannot include inaccessible or unpublished artifacts.

The `Lean builds` workflow receives ingestion and discovery triggers. It allocates finite build slots across both backlogs, changed existing repositories, and enrichment of older reports. Check timestamps and commit changes determine recheck eligibility; previous errors and timeouts use a longer cooldown. Long builds are handled by the separate long-build workflow. The `Lean source builds` workflow checks versioned arXiv and Hexagon source projects and can be manually rerun for an exact paper version. Its data lives in `data/source-builds.json`, with receipts and a separate public source-build API. Build jobs receive no write token or repository secrets.

`lean/catalogue.json` includes tracked papers, their discovery provenance and statuses (`queued`, `unlocated`, `source-only`, or observed build result). The two existing source-keyed checked-project JSON APIs and immutable receipt URLs remain available. The catalogue does not publish general paper metadata that has no observed Lean signal. The combined RSS contains only Lean check results. The old daily general issue newsletter automation is retired.

## Requested checks

The homepage accepts an arXiv or Hexagon link, including a specific version. A GitHub issue titled `Check paper: <source>:<identifier>` is the queue item. Opening it triggers `Paper check requests`; a twice-hourly scheduled run recovers missed or waiting requests. The worker looks up that paper, repeats discovery including GitHub search when the metadata is silent, then checks up to six located projects in jobs without repository permissions. The public queue starts at most 12 new checks per UTC day and three per GitHub account. An interrupted request can be retried once.

`data/paper-requests.json` holds the request, discovered paper and final observations; `check-index.json` exposes the current status and links to reports and badges. Results enter the usual build stores and paper catalogue. The workflow comments on and closes the request issue when the result is saved. Manual workflow dispatch also accepts a paper link.
