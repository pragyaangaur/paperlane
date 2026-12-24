# Lean records and paper correspondence

Paperlane publishes the current build result for each repository and an immutable, content-addressed JSON record for each observation. The result page links to that record. The path contains the repository, the built commit and a SHA-256 digest of the JSON. Historical summaries that predate the full records are marked `historical-summary`; absent fields are unknown. Results with no available commit use an `unavailable` path segment.

The theorem report reads up to 50 source-authored theorem types and their transitive axiom dependencies from Lean's compiled environment. It includes `sorryAx` and all standard axioms actually used. When a project provides no mapping, the selection is alphabetical. A report can be partial; its `total` and `complete` fields describe the coverage.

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

The manifest is optional and limited to 128 KiB and 50 mapped results per project. The repository and evidence pages are linked from the existing arXiv-keyed `lean/papers.json`; the new fields are additive.
