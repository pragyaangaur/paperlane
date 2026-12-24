# Hexagon integration

Paperlane reads Hexagon's public works API and includes associated Lean projects in the unified paper catalogue. Hexagon identifiers have a separate namespace, even when the same numerical ID exists on arXiv. Repositories shared between source papers use the same build record.

The rolling metadata collector and resumable historical discovery scan inspect public link fields, formalization metadata and textual code links. Unresolved works can be checked more deeply through their detail metadata, public PDF text and GitHub README searches. Paperlane only republishes Hexagon abstracts under supported open licences. Contributors and declared paper metadata come from Hexagon.

- [Unified paper catalogue](https://pragyaangaur.dev/paperlane/index.html?source=hexagon)
- [Checked Hexagon projects JSON](https://pragyaangaur.dev/paperlane/lean/hexagon-papers.json)
- [Hexagon Lean results RSS](https://pragyaangaur.dev/paperlane/lean/hexagon-feed.xml)
- [Discovery architecture](discovery.md)

A specific paper can be inspected locally with `python -m paperlane discover --hexagon-id <identifier>`. Manuscript and build versions are distinct; Paperlane records the observed GitHub commit and author-provided result mappings where available.
