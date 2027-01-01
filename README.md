<p align="center"><img src="docs/banner.svg" alt="Paperlane — mathematics, put to the test" width="100%"></p>

# Paperlane

Paperlane looks for Lean code behind mathematics papers on arXiv and Hexagon and checks that it runs. We do this every day. Each result comes with a badge or a report of what went wrong.

[Check a paper](https://pragyaangaur.dev/paperlane/) · [Recent checks](https://pragyaangaur.dev/paperlane/checks.html) · [How it works](https://pragyaangaur.dev/paperlane/about.html)

[Can we rebuild the Lean code behind a paper?](https://pragyaangaur.dev/paperlane/reproducibility.html) · [Reproduce the December analysis](docs/reproduction.md)

Paste an arXiv or Hexagon link to see the published result for that version. Choose **Run a fresh check** to repeat it. If no result is available, submitting the form starts a check automatically. No account is needed. A completed result stays at your request link for 24 hours. One-off checks do not enter the public catalogue. The daily service independently finds and checks Lean projects.

The anonymous queue runs up to 12 active checks, with up to three active links per IP. Simultaneous checks of the same source, identifier and version share one job. Each request has its own temporary link and view key. Anyone with the complete link can see that result. Paper identifiers and logs may appear in public GitHub Actions. The browser never receives a GitHub token. Aggregate slot usage is available from the request service at `GET /api/capacity`.

## What a check records

- The paper identifier and version, discovery provenance, repository and build directory.
- The exact build commit, Lean toolchain, Mathlib revision, build duration and outcome.
- Sorry warnings, statement-only warnings, actual theorem-level `sorryAx` dependencies, and extra axioms.
- Available individual theorem types, axiom dependencies, author-supplied numbered-result mappings and mathematical assumptions.
- Immutable JSON receipts, history, and README badges.

A passing build establishes compilation on a clean runner at its recorded commit. Correspondence between the manuscript and formal declarations requires separate evidence. Public Lean code can also exist in versioned arXiv or Hexagon source archives. Paperlane checks discovered Lake projects there using the exact versioned archive and publishes its SHA-256 and independent build evidence.

## Discovery and rechecks

Paperlane reads arXiv's daily announcements and checks Hexagon for new works every hour. Discovery alternates an hourly Hexagon-only sweep with the general sweep, which searches recent arXiv metadata across all subjects, walks historical arXiv and Hexagon pages and reads public manuscript source or PDF links, including papers with no Lean mention. It also searches GitHub READMEs for matching paper identifiers or titles. The manuscript sweep is incremental and records its coverage as it works through the backlog. A reverse GitHub search finds repository references even when the paper metadata omits Lean. Observed associations carry their provenance and a repository reference does not establish full formalization coverage.

The bounded build queue mixes both source backlogs with changed repositories and older reports that need richer evidence. It periodically revisits default-branch commits, including changed projects that previously failed or timed out. Each `lake build` runs on an isolated runner without repository-write credentials or secrets. See [discovery architecture](docs/discovery.md) and [Lean report records](docs/lean-records.md).

## Lab releases

[Lab releases](https://pragyaangaur.dev/paperlane/labs.html) tracks selected named results in [OpenAI math](https://github.com/openai/math) and [Anthropic formal-math](https://github.com/anthropics/formal-math). The scheduled workflow requests a check every 15 minutes. Site deployments also compare the upstream commits and request a scan if either has changed. GitHub may delay runs, and builds can take hours. A change in a tracked source tree triggers a fresh checkout at the observed commit.

Paperlane uses the OpenAI manifest for plane coloring, Euclidean and spherical Ramsey theory, and perfect matching entropy. It reads Anthropic's comparator declarations for invariant subspaces and zeta zeros. New declarations in these topics enter automatically. Paperlane also picks up new OpenAI declarations in topology, category theory, set theory and measure theory, in the Navier–Stokes, Euler, Newtonian gravity, vacuum collapse and Langlands folders, and in selected new topic folders in both repositories. See [the subject list](src/labs.rs). Other topics require review. Large OpenAI topics are split by shared imports. If a build reaches its time limit, up to three further isolated runners in the same workflow can reuse its partial Lake outputs. The runner still builds every target and inspects its dependencies before reporting a result. The temporary archives expire after one day. The first observation establishes a baseline. A newly observed name may be a rename.

The [lab RSS feed](https://pragyaangaur.dev/paperlane/labs.xml) lists the last 60 checks, including incomplete outcomes. The receipt URL identifies each item. Baseline and repeat checks are labeled separately.

The [results API](https://pragyaangaur.dev/paperlane/lean/v1/labs.json) lists the latest check per topic, earlier receipts and each inspected theorem's transitive axioms. The `additions` field compares selected names at the two latest observed commits per lab. It counts pending and incomplete checks separately, links each available receipt and excludes repeat builds. A change of selection or a rename can add a name. Standard means at most `propext`, `Classical.choice` and `Quot.sound`. A dependency on `sorryAx` takes priority over other additional axioms. These are checks of the named declarations in the compiled Lean environment. They do not run the lab's comparator, establish correspondence with a manuscript, or independently replay the kernel. Lab observations are separate from paper coverage.

## Data and integrations

| Endpoint | Contents |
| --- | --- |
| [Author dashboard](https://pragyaangaur.dev/paperlane/authors.html) | [Name index](https://pragyaangaur.dev/paperlane/lean/v1/authors.json) and [per-paper API](docs/lean-records.md#lookup-by-paper-or-author) |
| [Build coverage](https://pragyaangaur.dev/paperlane/stats.html) | [Statistics JSON](https://pragyaangaur.dev/paperlane/lean/v1/stats.json) |
| [Build dataset v1](https://pragyaangaur.dev/paperlane/lean/v1/manifest.json) | [JSON Lines](https://pragyaangaur.dev/paperlane/lean/v1/builds.jsonl) for both sources with commit, licence, status and receipt. [Import guide](docs/build-dataset.md) |
| [`check-index.json`](https://pragyaangaur.dev/paperlane/check-index.json) | Paper lookup and requested check status |
| [`lean/catalogue.json`](https://pragyaangaur.dev/paperlane/lean/catalogue.json) | Namespaced paper catalogue, including pending and unlocated projects |
| [`lean/papers.json`](https://pragyaangaur.dev/paperlane/lean/papers.json) | Existing arXiv-keyed checked-project API |
| [`lean/hexagon-papers.json`](https://pragyaangaur.dev/paperlane/lean/hexagon-papers.json) | Hexagon-keyed checked-project API |
| [`lean/source-builds.json`](https://pragyaangaur.dev/paperlane/lean/source-builds.json) | Versioned arXiv and Hexagon source archive checks and SHA-256 receipts |
| [`feed.xml`](https://pragyaangaur.dev/paperlane/feed.xml) | Combined Lean check RSS |
| [`lean/feed.xml`](https://pragyaangaur.dev/paperlane/lean/feed.xml) and [`lean/hexagon-feed.xml`](https://pragyaangaur.dev/paperlane/lean/hexagon-feed.xml) | Source-specific Lean check RSS |
| [`llms.txt`](https://pragyaangaur.dev/paperlane/llms.txt) | Agent guide to the evidence files |

Use **Cite this check** to share a [dated result for a specific commit or source archive](docs/lean-records.md#citing-a-check). Use the README badge to follow the latest check.

Repository results remain at `lean/<owner>/<repo>.html` and badge SVGs at `lean/<owner>/<repo>.svg`. Individual paper pages and immutable evidence receipts have stable URLs. The catalogue is free to access and needs no account. Paperlane's own data is licensed CC BY 4.0, and the code is Apache 2.0. Each paper and repository retains its author's licence.

## Run locally

Use a current stable Rust toolchain and Cargo from the repository root. Cargo downloads the locked dependencies on the first build. The tests and static site build work offline once the dependencies are available.

```sh
cargo build --release --locked
cargo test --locked
export PATH="$PWD/target/release:$PATH"
paperlane build --out _site
```

Serve `_site` with a local HTTP server on port 8000. For another address, pass `--base-url` when building. Full PDF discovery uses Poppler's `pdftotext` when available. The GitHub integration uses Git and the GitHub CLI. Run third-party Lean builds only on isolated, disposable workers. Those need elan and, for some author scripts, CPython and the [separate verifier adapter](docs/rust-migration.md).

```sh
# Ingest metadata and discover public Lean artifacts.
paperlane fetch
paperlane hexagon-fetch
paperlane discover
# Check a particular manuscript's links.
paperlane discover --arxiv-id 2612.29353
# Schedule pending and changed projects.
paperlane lean-plan --updates
# Run a one-off check without adding it to the catalogue (maintainer)
gh workflow run paper-check.yml -f paper=https://arxiv.org/abs/2612.02508v2
```

Thank you to arXiv for use of its open access interoperability and to Hexagon for its public works API. Paperlane is independent of both services and is open to integrating its evidence with scholarly repositories and other Lean indexes.
