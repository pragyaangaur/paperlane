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


def verify_search(site):
    """Prevent missing metadata, duplicate canonicals and indexed request URLs."""
    import html
    import re
    import xml.etree.ElementTree as ET
    from urllib.parse import unquote

    base = json.loads((site / "lean/v1/manifest.json").read_bytes())["base_url"].rstrip("/") + "/"
    urls = [node.text for node in ET.parse(site / "sitemap.xml").iterfind(".//{*}loc")]
    if len(set(urls)) != len(urls) or base not in urls:
        raise ValueError("Duplicate URLs or missing homepage")
    if 'name="robots" content="noindex' not in (site / "check.html").read_text():
        raise ValueError("Temporary checks must be excluded from indexing")
    titles = {}
    for url in urls:
        if not url.startswith(base) or "?" in url or "#" in url:
            raise ValueError(f"Unexpected URL in sitemap: {url}")
        page = site / (unquote(url[len(base):]) or "index.html")
        head = page.read_text().split("</head>", 1)[0]
        title = re.search(r"<title>(.*?)</title>", head, re.S)
        name = " ".join(html.unescape(title[1]).split()) if title else ""
        if not name or name in titles:
            raise ValueError(f"Missing or duplicate page title at {url} (prior page {titles.get(name)})")
        titles[name] = url
        canonicals = re.findall(r'<link rel="canonical" href="([^"]+)"', head)
        if list(map(html.unescape, canonicals)) != [url] or 'content="noindex' in head:
            raise ValueError(f"Invalid index entry: {url}")
        if not re.search(r'<meta name="description" content="[^"]+"', head):
            raise ValueError(f"Missing description: {url}")
        schemas = re.findall(r'<script type="application/ld\+json">(.*?)</script>', head, re.S)
        if not schemas or any(json.loads(item).get("url") != url for item in schemas):
            raise ValueError(f"Invalid structured data: {url}")
        for href in re.findall(r'<link rel="alternate" type="(?:application/json|text/markdown|text/plain)" href="([^"]+)"', head):
            if not href.startswith(base) or not (site / unquote(html.unescape(href[len(base):]))).is_file():
                raise ValueError(f"Missing alternate for {url}: {href}")
    return len(urls)


def verify_papers(site):
    """Check the published lookup, Markdown, badges and receipts as one release."""
    from urllib.parse import unquote
    import xml.etree.ElementTree as ET
    import re

    api = site / "lean/v1"
    base = json.loads((api / "manifest.json").read_bytes())["base_url"].rstrip("/") + "/"
    sitemap = {node.text for node in ET.parse(site / "sitemap.xml").iterfind(".//{*}loc")}
    catalogue = json.loads((site / "lean/catalogue.json").read_bytes())["papers"]
    lookup = json.loads((site / "check-index.json").read_bytes())["papers"]
    if catalogue.keys() != lookup.keys():
        raise ValueError("Catalogue and check lookup list different papers")

    def file_at(url):
        path = (site / unquote(url.removeprefix(base))).resolve()
        if not path.is_relative_to(site.resolve()) or not path.is_file():
            raise ValueError(f"Missing local evidence file for {url}")
        return path

    records, receipts = set(), set()
    outcomes = dict.fromkeys(("builds", "sorry", "fails", "timeout", "error"), 0)
    for key, paper in catalogue.items():
        slug = paper["id"].replace("/", "-")
        entry = json.loads((api / paper["source"] / f"{slug}.json").read_bytes())
        page = file_at(entry["page"])
        md = page.with_suffix(".md").read_text()
        if (entry["version"] != lookup[key]["version"] or entry["key"] != key or entry["title"] != paper["title"]
                or entry["page"] != base + lookup[key]["page"] or entry["source_url"] not in md or entry["page"] not in md):
            raise ValueError(f"Paper identity mismatch for {key}")
        checked = any(project.get("record_url") for project in entry["projects"])
        if checked != (entry["stage"] == "checked") or checked != (entry["page"] in sitemap):
            raise ValueError(f"Paper evidence and indexing disagree for {key}")
        if checked:
            cross = entry.get("arxiv_id") if paper["source"] == "hexagon" else None
            records.add("arxiv:" + re.sub(r"v[0-9]+$", "", cross) if cross else key)
            statuses = {pr["status"] for pr in entry["projects"] if pr.get("record_url")}
            for status in outcomes:
                if status in statuses:
                    outcomes[status] += 1
                    break
            else:
                raise ValueError(f"Unknown paper outcome for {key}")
        for project in entry["projects"]:
            url = project.get("record_url")
            if not url:
                continue
            receipts.add(url)
            receipt = file_at(url)
            raw = receipt.read_bytes()
            result = json.loads(raw)["result"]
            if hashlib.sha256(raw).hexdigest() != receipt.stem or result["status"] != project["status"] or url not in md:
                raise ValueError(f"Receipt mismatch for {key}")
            if project.get("citation_url") and url not in file_at(project["citation_url"]).read_text():
                raise ValueError(f"Citation points at the wrong receipt for {key}")
            if project.get("commit") and (project["commit"] != result["commit"] or project["path"] != result.get("path")):
                raise ValueError(f"Repository scope mismatch for {key}")
            file_at(project["report"])
            file_at(project["badge"])
    stats = json.loads((api / "stats.json").read_bytes())
    if (stats["paper_outcomes"] != outcomes or stats["checked"] != sum(outcomes.values())
            or stats["clean"] != outcomes["builds"] or stats["distinct_receipts"] != len(receipts)
            or stats["checked_after_explicit_links"] != len(records)):
        raise ValueError("Coverage totals disagree with the published paper records")
    return len(catalogue)


def verify_labs(site):
    """Recompute receipt identifiers and headline counts before deployment."""
    from collections import Counter
    api = site / "lean/v1"
    base = json.loads((api / "manifest.json").read_bytes())["base_url"].rstrip("/")
    index = json.loads((api / "labs.json").read_bytes())
    counts = Counter()
    targeted = sum(index["pending"].values())
    topics = set()
    for check in index["latest"]:
        key = check["repo"], check["topic"]
        if key in topics:
            raise ValueError("Duplicate current lab topic")
        topics.add(key)
        identifier = check["id"]
        evidence = {k: v for k, v in check.items() if k not in ("receipt", "baseline", "new_names")}
        payload = {k: v for k, v in evidence.items() if k != "id"}
        if (hashlib.sha256(json.dumps(payload, sort_keys=True).encode()).hexdigest() != identifier
                or check["receipt"] != f"{base}/lean/v1/labs/{identifier}.json"
                or json.loads((api / "labs" / f"{identifier}.json").read_bytes()) != evidence):
            raise ValueError("Lab receipt mismatch")
        targeted += sum(map(len, check["targets"].values()))
        counts.update(row["status"] for row in check["rows"])
    totals = dict(targeted=targeted, inspected=sum(counts.values()), standard=counts["standard"],
                  gaps=counts["gap"], extra_axioms=counts["extra_axioms"])
    if totals != index["totals"]:
        raise ValueError("Lab totals disagree with receipts")
    return len(topics)


if __name__ == "__main__":
    print("Verified", verify_labs(Path(sys.argv[1])), "current lab receipts")
    print("Verified", verify_papers(Path(sys.argv[1])), "paper records")
    print("Verified", verify_search(Path(sys.argv[1])), "canonical sitemap URLs")
    count, records = verify_site(Path(sys.argv[1]))
    print(f"Verified {count} build rows against {records} receipts")
