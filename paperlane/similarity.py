"""Rank public Lean repositories for human review. Never modifies catalogue evidence."""
import argparse
import base64
from collections import Counter, defaultdict
import json
import math
from pathlib import Path
import re
import subprocess
import time
import unicodedata
from urllib.parse import urlencode

from . import discovery, leancheck, signals

STOP = set("and for from into over the that this with via using their some new proof proofs lean formal formalized formalization theorem theorems conjecture problem verified".split())


def terms(text):
    normalized = unicodedata.normalize("NFKD", re.sub(r"\blean\s*4\b", "", text.casefold()))
    plain = "".join(c for c in normalized if not unicodedata.combining(c))
    return {s for s in re.findall(r"[^\W_]+", plain) if (len(s) >= 3 or s.isdigit()) and s not in STOP}


def rank(title, candidates, frequencies):
    """Downweight common words. Require distinctive overlap and preserve problem numbers."""
    target = terms(title)
    if not target:
        return []
    weights = {word: 1 / math.log2(2 + frequencies[word]) for word in target}
    rows = []
    for repo, description in candidates.items():
        words = terms(repo.split("/")[-1] + " " + description)
        common = target & words
        numbers = {s for s in target if s.isdigit() and len(s) >= 2}
        if numbers and not numbers.issubset(common):
            continue
        score = sum(weights[w] for w in sorted(common)) / sum(weights[w] for w in sorted(target))
        if score >= 0.42 and (len(common) >= 3 or (len(common) >= 2 and numbers)):
            rows.append({"repo": repo, "coverage": round(score, 3), "terms": sorted(common)})
    return sorted(rows, key=lambda r: (-r["coverage"], r["repo"]))


def github(path):
    return json.loads(subprocess.check_output(["gh", "api", path], timeout=45))


def review(papers, searches=0):
    frequencies = Counter()
    repositories = defaultdict(set)
    for paper in papers.values():
        frequencies.update(terms(paper["title"]))
        for link in paper["repos"]:
            repo = link["repo"]
            for token in terms(repo.split("/")[-1]):
                repositories[token].add(repo)
    for key, paper in papers.items():
        if paper["status"] != ["unlocated"]:
            continue
        title = paper["title"]
        candidates = {repo: "" for word in terms(title) for repo in repositories.get(word, ())}
        if searches and re.search(r"\blean\b", title, re.I):
            words = sorted(terms(title), key=lambda w: (frequencies[w], -len(w), w))
            if len(words) >= 2:
                searches -= 1
                query = " ".join(words[:2]) + " language:Lean in:name,description,readme"
                try:
                    response = github("search/repositories?" + urlencode({"q": query, "per_page": 5}))
                except (subprocess.SubprocessError, ValueError):
                    # Preserve local ranking when the public search quota runs out.
                    response = {"items": []}
                    searches = 0
                for row in response["items"]:
                    repo = row["full_name"]
                    if row.get("private") or not leancheck.REPO_RE.fullmatch(repo) or repo.lower() in signals.SHARED_LEAN_REPOS:
                        continue
                    candidates[repo] = row.get("description") or ""
                    try:
                        doc = github(f"repos/{repo}/readme")
                        text = base64.b64decode(doc["content"]).decode("utf-8", "replace")
                        candidates[repo] += " " + discovery.readme_body(text)[:1800]
                    except (KeyError, ValueError, subprocess.SubprocessError):
                        pass
                time.sleep(3)
        ranked = rank(title, candidates, frequencies)
        if ranked:
            yield {"paper": key, "title": title, "candidates": ranked[:3]}


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--catalogue", type=Path, default=Path("_site/lean/catalogue.json"))
    parser.add_argument("--searches", type=int, default=0, choices=range(21))
    args = parser.parse_args()
    for lead in review(json.loads(args.catalogue.read_text())["papers"], args.searches):
        print(json.dumps(lead, ensure_ascii=False), flush=True)
