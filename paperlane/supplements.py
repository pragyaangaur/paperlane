"""Private discovery leads only. No new associations without manuscript review."""
import argparse
from collections import defaultdict
import contextlib
import json
from pathlib import Path
import re
import subprocess
import sys
import time

from . import discovery, leancheck, signals, similarity


def references(text):
    body = discovery.manuscript_body(text).replace(r"\_", "_")
    # Supplement footnotes often split a URL across a TeX line break.
    body = re.sub(r"(?i)(github\.com/)\s+", r"\1", body)
    deposits = set(re.findall(r"(?i)\bzenodo(?:\.org/records?/|\.)([0-9]{4,12})\b", body))
    profiles = set(re.findall(r"(?i)github\.com/([a-z0-9-]{1,39})/?(?=[}\s>#?]|$)", body))
    return set(discovery.source_links(body)), deposits, profiles


def leads(paper, owners, cache):
    with contextlib.redirect_stdout(sys.stderr):
        body = discovery.paper_text(paper)
    direct, deposits, profiles = references(body)
    for deposit in sorted(deposits)[:3]:
        try:
            meta = json.loads(discovery.read_bytes("https://zenodo.org/api/records/" + deposit,
                                                    limit=discovery.MAX_TEXT))["metadata"]
            for ref in meta.get("related_identifiers", []):
                direct.update(discovery.source_links(ref.get("identifier", "")))
            direct.update(discovery.source_links(meta.get("description", "")))
        except (OSError, ValueError, KeyError):
            print("Unavailable Zenodo record", deposit, file=sys.stderr)
    # Published names can collide. These are hints, never identity claims.
    for author in paper["authors"]:
        if len(owners.get(author, ())) == 1:
            profiles.update(owners[author])
    candidates = {}
    for user in sorted(profiles)[:3]:
        if not re.fullmatch(r"[A-Za-z0-9-]{1,39}", user):
            continue
        if user not in cache:
            try:
                cache[user] = similarity.github(f"users/{user}/repos?type=owner&sort=updated&per_page=100")
            except (subprocess.SubprocessError, ValueError):
                cache[user] = []
        for row in cache[user]:
            if not row.get("private") and not row.get("fork") and row.get("language") == "Lean":
                candidates[row["full_name"]] = row.get("description") or ""
    ranked = similarity.rank(paper["title"], candidates, defaultdict(int))
    return dict(id=discovery.key(paper), manuscript=bool(body), deposits=sorted(deposits),
                repositories=sorted(r for r in direct if leancheck.REPO_RE.fullmatch(r)
                                    and r.lower() not in signals.SHARED_LEAN_REPOS),
                profile_matches=ranked[:4])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--offset", type=int, default=0)
    parser.add_argument("--limit", type=int, default=20)
    args = parser.parse_args()
    papers = json.loads(Path("_site/lean/catalogue.json").read_text())["papers"].values()
    owners, cache = defaultdict(set), {}
    for p in papers:
        if len(p["authors"]) == 1:
            owners[p["authors"][0]].update(link["repo"].split("/")[0] for link in p["repos"])
    pending = [p for p in papers if p["status"] == ["unlocated"]]
    pending.sort(key=lambda p: (not any(owners.get(a) for a in p["authors"]),
                                not re.search(r"\bLean\b", p["title"], re.I)))
    for p in pending[args.offset:args.offset + args.limit]:
        print(json.dumps(leads(p, owners, cache)), flush=True)
        time.sleep(3)
