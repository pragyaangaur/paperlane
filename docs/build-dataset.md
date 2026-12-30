# Paperlane build dataset v1

Use this compact export to show a check beside a paper or join your catalogue to Paperlane. Each line represents one paper and one matching repository result. A repository can occur on several papers. Use the triple `(source, id, repo)` as the key and `record_url` to detect a new observation. Replace your snapshot on each successful import so corrected links disappear.

The [manifest](https://pragyaangaur.dev/paperlane/lean/v1/manifest.json) describes the current [JSON Lines file](https://pragyaangaur.dev/paperlane/lean/v1/builds.jsonl). Save both for reproducibility. The files change on deployment. To regenerate the rows, check out the manifest's Paperlane Git revision and run `paperlane build --base-url <base_url>` with the recorded base URL. Set `PAPERLANE_DATA_REVISION` to the commit hash to include it in the manifest. For historical revisions, use the build command in the README at that revision.

## Import with Python

```python
import hashlib
import json
from urllib.request import urlopen

base = "https://pragyaangaur.dev/paperlane/lean/v1/"
with urlopen(base + "manifest.json", timeout=30) as response:
    manifest = json.load(response)
with urlopen(base + "builds.jsonl", timeout=60) as response:
    data = response.read()
if manifest["schema"] != 1 or hashlib.sha256(data).hexdigest() != manifest["sha256"]:
    raise ValueError("Check the schema and fetch both files again")
rows = [json.loads(line) for line in data.splitlines()]
for row in rows[:3]:
    print(row["source"], row["id"], row["repo"], row["label"], row["record_url"])
```

## Reading a row

- `source` is `arxiv` or `hexagon`. Keep `id` as text. `version` and `paper_url` describe the listed paper. `linked_version` can be older or unknown. `discovery` gives the association's provenance when available. README citations can be related work. [Report corrections](https://github.com/pragyaangaur/paperlane/issues/new) with the paper ID and repository.
- `url` is the GitHub repository. `linked_revision` is the resolved citation when available. `commit`, `path` and `checked_at` describe the observed checkout and build directory. A missing commit means the checkout was unavailable.
- Show `label` and link to `page` for the latest report or `record_url` for the exact observation. Raw `status` is one of `builds`, `sorry`, `fails`, `timeout` or `error`. A successful partial replay has `custom_scope=partial`, `custom_outcome=passed` and `status=error` because the full build remains unchecked. Compilation alone cannot establish correspondence with the paper.
- `license` is GitHub's repository-level observation on the default branch, with SPDX identifier, URL and check time when available. A missing object or identifier gives no basis for assuming permission to reuse code. Individual files can have different terms.
- The dataset omits unmatched and queued links, source archives and private checks. See the [other endpoints](../README.md#data-and-integrations) for the public catalogue, theorem reports and archives. Consumers should tolerate new fields within v1.

Attribute Paperlane's observations to [Paperlane](https://pragyaangaur.dev/paperlane/) under [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).
