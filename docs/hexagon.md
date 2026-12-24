# Hexagon ingestion

Paperlane reads the public [Hexagon works API](https://hexagonmath.org/api/v1), following its pagination cursor. The first fetch covers seven days; later fetches start two days before the previous successful snapshot so an interrupted announcement does not silently omit papers. The scheduled Hexagon workflow runs three times daily. Its work catalogue is independent of the arXiv issue and email.

The site publishes:

- `hexagon.html` — searchable titles, authors/contributors, fields, public code links, available abstracts, contributor declarations and Lean build results.
- `hexagon.json` — the latest metadata and signals for recent works and retained Lean-linked or explicitly registered works.
- `lean/hexagon-papers.json` — checked projects keyed by Hexagon identifier, with immutable evidence links and the contributor-declared arXiv identifier when supplied.
- `lean/hexagon-feed.xml` — the newest checks for Hexagon-linked works, as RSS.
- `lean/hexagon/<identifier>.svg` — a paper-level badge.

Hexagon and arXiv identifiers have separate namespaces; even equal-looking numeric identifiers refer to different records. A shared GitHub repository is checked once and both source records link to its evidence page. The arXiv-keyed `lean/papers.json` and existing arXiv daily files keep their existing schema and scope.

The source paper licence and contributor declarations are retained. Abstracts are displayed only when the API reports CC BY 4.0, CC BY-SA 4.0 or CC0 1.0. Readers can follow the versioned source link for any abstract and PDF. Code-host signals are derived from the public abstract and comments, and GitHub trees are checked with bounded concurrency. Contributor-declared correspondence and formalization links are identified as such.

The ordinary reader window is seven days. Older Lean-linked metadata and explicitly pinned records are retained, with older non-pinned abstracts discarded to bound storage growth. The shared Lean planner allows six Hexagon repositories on regular arXiv runs and up to sixteen on Hexagon-triggered runs, with a reserved portion for older pending projects. The combined queue remains bounded and prioritises arXiv issue builds. Other existing projects continue to be rebuilt as their repositories change, with gradual enrichment of earlier build records.

## Manual fetch

```sh
python -m paperlane hexagon-fetch --days 7
python -m paperlane hexagon-fetch --id 2612.03183v1
```

Use a `GITHUB_TOKEN` in the environment to authenticate public GitHub tree requests. The GitHub Actions workflow named **Hexagon feed** accepts `days` or `identifier` as optional manual inputs. The standard Lean and deploy workflows pick up the stored records when the fetch completes. `--no-github` is useful for metadata-only experiments; it leaves repository discovery for a later authenticated fetch.

As the shared repository catalogue grows, default-branch HEAD checks rotate across up to 200 due repositories per planning run. Projects checked during the previous day and timed-out projects are skipped. This leaves capacity for the other workflows within [GitHub's Actions API request limit](https://docs.github.com/en/rest/using-the-rest-api/rate-limits-for-the-rest-api).
