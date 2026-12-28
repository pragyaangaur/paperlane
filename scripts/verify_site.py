"""Check generated build evidence before publishing the Pages artifact."""
import csv
import hashlib
import io
import json
from pathlib import Path
import sys
from zipfile import ZipFile


def verify_site(site):
    site = site.resolve()
    api = site / "lean/v1"
    manifest = json.loads((api / "manifest.json").read_bytes())
    if manifest["revision"] != (site / "commit.txt").read_text().strip():
        raise ValueError("Build manifest and deployed revision differ")
    prefix = manifest["base_url"].rstrip("/") + "/lean/"

    def local(url):
        if not url.startswith(prefix):
            raise ValueError(f"Report URL outside this site: {url}")
        path = (site / "lean" / url[len(prefix):]).resolve()
        if not path.is_relative_to(site / "lean") or not path.is_file():
            raise ValueError(f"Missing or invalid evidence path: {url}")
        return path

    def download(name, entry):
        raw = (api / name).read_bytes()
        if len(raw) != entry["bytes"] or hashlib.sha256(raw).hexdigest() != entry["sha256"]:
            raise ValueError(f"Manifest mismatch for {name}")
        return raw

    lines = download("builds.jsonl", manifest)
    rows = json.loads(download("builds.json", manifest["downloads"]["builds.json"]))["builds"]
    table = download("builds.csv", manifest["downloads"]["builds.csv"])
    if len(rows) != manifest["rows"] or rows != [json.loads(line) for line in lines.splitlines()]:
        raise ValueError("Build rows differ between manifest, JSON and JSONL")
    if sum(1 for _ in csv.DictReader(io.StringIO(table.decode()))) != len(rows):
        raise ValueError("Wrong number of CSV rows")

    with ZipFile(api / "builds.zip") as bundle:
        names = ["manifest.json", "builds.jsonl", "builds.json", "builds.csv"]
        if sorted(bundle.namelist()) != sorted(names):
            raise ValueError("Unexpected dataset bundle contents")
        for name in names:
            if bundle.read(name) != (api / name).read_bytes():
                raise ValueError(f"Stale dataset bundle member: {name}")

    receipts = {}
    for row in rows:
        page = local(row["page"])
        if page.suffix != ".html" or not page.with_suffix(".svg").is_file():
            raise ValueError(f"Missing project badge for {page}")
        path = local(row["record_url"])
        if path not in receipts:
            raw = path.read_bytes()
            if hashlib.sha256(raw).hexdigest() != path.stem:
                raise ValueError(f"Receipt digest mismatch: {path}")
            receipts[path] = json.loads(raw)["result"]
        result = receipts[path]
        for field in ("repo", "commit", "path", "status"):
            if (result.get(field) or "") != (row.get(field) or ""):
                raise ValueError(f"Receipt disagrees on {field}: {path}")
    return len(rows), len(receipts)


if __name__ == "__main__":
    count, records = verify_site(Path(sys.argv[1]))
    print(f"Verified {count} build rows against {records} receipts")
