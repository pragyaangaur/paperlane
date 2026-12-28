"""Read Hexagon's public, cursor-paginated works API.

Hexagon identifiers have their own namespace. The arXiv daily issue and its JSON
contract stay separate; repositories can be shared between both sources.
"""

import json
import re
import time
import urllib.error
import urllib.parse
import urllib.request
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timedelta, timezone
from pathlib import Path

from . import USER_AGENT, categories, leancheck, signals

API = "https://hexagonmath.org/api/v1/works"
STORE = Path(__file__).resolve().parent.parent / "data" / "hexagon.json"
ID_RE = re.compile(r"\d{4}\.\d{5}")
VERSIONED_RE = re.compile(r"\d{4}\.\d{5}(?:v[1-9]\d*)?")
ARXIV_RE = re.compile(r"(?:\d{4}\.\d{4,5}|[A-Za-z.-]+/\d{7})(?:v[1-9]\d*)?")
PAGE_SIZE = 100
INITIAL_DAYS = 7
ABSTRACT_DAYS = 7
MAX_PAGES = 200
GITHUB_CONCURRENCY = 6
ABSTRACT_LICENSES = {"CC BY 4.0": "https://creativecommons.org/licenses/by/4.0/",
                     "CC BY-SA 4.0": "https://creativecommons.org/licenses/by-sa/4.0/",
                     "CC0 1.0": "https://creativecommons.org/publicdomain/zero/1.0/"}


def timestamp(value):
    if not isinstance(value, str):
        return None
    try:
        dt = datetime.fromisoformat(value.replace("Z", "+00:00"))
        return dt.replace(tzinfo=timezone.utc) if dt.tzinfo is None else dt.astimezone(timezone.utc)
    except ValueError:
        return None


def get_json(url):
    for attempt in range(3):
        try:
            headers = {"User-Agent": USER_AGENT, "Accept": "application/json"}
            with urllib.request.urlopen(urllib.request.Request(url, headers=headers), timeout=60) as response:
                return json.load(response)
        except urllib.error.HTTPError as exc:
            if exc.code not in (429, 500, 502, 503, 504) or attempt == 2:
                raise
        except (urllib.error.URLError, TimeoutError):
            if attempt == 2:
                raise
        time.sleep(3 * (attempt + 1))


def read_works(since, get=get_json, pause=time.sleep):
    """Read all published works back to the cutoff, or fail rather than silently omit a page."""
    cursor, seen = None, set()
    result = []
    for _ in range(MAX_PAGES):
        query = {"limit": PAGE_SIZE}
        if cursor:
            query["cursor"] = cursor
        data = get(API + "?" + urllib.parse.urlencode(query))
        works, page = data["works"], data["page"]
        if not isinstance(works, list) or not isinstance(page, dict):
            raise ValueError("Unexpected Hexagon response")
        reached_cutoff = False
        for work in works:
            at = timestamp(work.get("publishedAt"))
            if at is None:
                raise ValueError("Hexagon work has no valid publication timestamp")
            if at < since:
                reached_cutoff = True
                continue
            result.append(work)
        if reached_cutoff or not page.get("has_more"):
            return result
        if len(seen) % 10 == 9:
            print(f"Hexagon: read {len(result)} works so far", flush=True)
        cursor = page.get("next_cursor")
        if not isinstance(cursor, str) or not cursor or cursor in seen:
            raise ValueError("Hexagon pagination did not advance")
        seen.add(cursor)
        pause(0.5)
    raise ValueError("Hexagon pagination limit reached; no partial fetch was stored")


def read_work(identifier, get=get_json):
    if not VERSIONED_RE.fullmatch(identifier):
        raise ValueError(f"Invalid Hexagon identifier: {identifier}")
    return get(f"{API}/{identifier}")["work"]


def text(value):
    return value if isinstance(value, str) else ""


def normalise(work):
    pid, version = work.get("identifier"), work.get("versionNumber")
    if (not isinstance(pid, str) or not ID_RE.fullmatch(pid) or not isinstance(version, int)
            or isinstance(version, bool) or version < 1 or not text(work.get("title"))):
        raise ValueError("Malformed Hexagon work identifier or title")
    published = timestamp(work.get("publishedAt"))
    if published is None:
        raise ValueError(f"Missing publishedAt for Hexagon {pid}")
    categories_list = [c for c in [work.get("subject"), *(work.get("crossListSubjects") or [])] if isinstance(c, str) and c]
    categories_list = list(dict.fromkeys(categories_list))
    contributors = [a["name"] for a in (work.get("authors") or []) if isinstance(a, dict) and text(a.get("name"))]
    if not contributors and text(work.get("sponsorName")):
        contributors = [work["sponsorName"]]
    license_name = text(work.get("license"))
    license_details = work.get("licenseDetails") or {}
    license_url = text(license_details.get("url")) if isinstance(license_details, dict) else ""
    if not license_url.startswith("https://creativecommons.org/"):
        license_url = ABSTRACT_LICENSES.get(license_name)
    arxiv_id = text(work.get("arxivId")).removeprefix("arXiv:").removeprefix("arxiv:")
    formalizations = []
    for link in work.get("formalizations") or []:
        if isinstance(link, dict) and text(link.get("platform")) and text(link.get("url")).startswith("https://"):
            formalizations.append({"platform": link["platform"], "url": link["url"]})
    ident = f"{pid}v{version}"
    return {"source": "hexagon", "id": pid, "version": version, "title": work["title"],
            "authors": contributors, "published": leancheck.iso(published), "updated": work.get("versionCreatedAt"),
            "primary_category": categories_list[0] if categories_list else "", "categories": categories_list,
            "math_categories": categories.math_categories(categories_list),
            "license": license_name or None, "license_url": license_url,
            "abstract": text(work.get("abstract")) if license_name in ABSTRACT_LICENSES else None,
            "authorship_mode": text(work.get("authorshipMode")) or None,
            "human_understanding": text(work.get("humanUnderstanding")) or None,
            "arxiv_id": arxiv_id if ARXIV_RE.fullmatch(arxiv_id) else None,
            "formalizations": formalizations, "links": {"abs": f"https://hexagonmath.org/abs/{ident}",
                                                            "pdf": f"https://hexagonmath.org/pdf/{ident}"},
            "announce_type": "replace" if version > 1 else "new"}


def load(path=STORE):
    path = Path(path)
    return json.loads(path.read_text()) if path.exists() else {"schema": 1, "papers": []}


def days(data):
    """Pseudo-days for the shared Lean planner, separate from arXiv issues."""
    grouped = {}
    for paper in data.get("papers", []):
        day = paper["published"][:10]
        grouped.setdefault(day, []).append(paper)
    return [{"date": d, "source": "hexagon", "papers": grouped[d]} for d in sorted(grouped, reverse=True)]


def checked_link(repo, url, token):
    """Inspect the tree cited by the paper, even if the default branch moved."""
    from .discovery import github_json

    def resolve(ref):
        if not ref or len(ref) > 150:
            return None
        try:
            info = github_json(f"repos/{repo}/commits/{urllib.parse.quote(ref, safe='')}", token)
            return info.get("sha") if isinstance(info, dict) else None
        except (OSError, ValueError, KeyError):
            return None

    detail = signals.github_link_details(url, resolve)
    revision = detail.get("linked_revision")
    hint = detail.get("project_hint")
    tree = signals.lean_check(repo, {}, token, revision, hint)
    return {**tree, **detail, "discovery": "explicit paper link"}


def merge(old, raw, when, results=None, check_github=True, token=None, pin=False):
    """Keep Lean discovery candidates and targeted works, preserving their evidence links."""
    papers = {p["id"]: p for p in old.get("papers", [])}
    work_ids = dict(old.get("work_ids", {}))
    for p in papers.values():
        work_ids.setdefault(f'{p["id"]}v{p["version"]}', p["published"][:10])
    canonical = {repo.lower(): repo for repo in (results or {})}
    for p in papers.values():
        for g in p.get("signals", {}).get("github", []):
            canonical.setdefault(g["repo"].lower(), g["repo"])
    pending, staged = set(), {}
    for work in raw:
        if work.get("status") != "published":
            continue
        paper = normalise(work)
        work_ids[f'{paper["id"]}v{paper["version"]}'] = paper["published"][:10]
        old_paper = papers.get(paper["id"])
        if pin or (old_paper or {}).get("pinned"):
            paper["pinned"] = True
        if old_paper and old_paper["version"] > paper["version"]:
            continue
        if paper["id"] in staged and staged[paper["id"]][0]["version"] > paper["version"]:
            continue
        if old_paper and "formalizations" not in work:
            paper["formalizations"] = old_paper.get("formalizations", [])
        # Use the original metadata to discover code links, even when its abstract
        # is not available under a redistribution licence.
        candidate = {**paper, "abstract": text(work.get("abstract")), "comments": text(work.get("comments"))}
        found = signals.compute(candidate, {}, check_github=False)
        repo_links = signals.preferred_repo_links(found["code_links"])
        repos = [repo for repo in repo_links if leancheck.REPO_RE.fullmatch(repo)]
        old_checks = {g["repo"].lower(): g for g in (old_paper or {}).get("signals", {}).get("github", [])}
        checks = {}
        for repo in repos:
            key = repo.lower()
            actual = canonical.setdefault(key, repo)
            prior = old_checks.get(key)
            url = repo_links[repo]
            if (prior and prior.get("status") == "ok" and prior.get("lean") is not None
                    and old_paper["version"] == paper["version"] and prior.get("discovery_url") == url
                    and (not check_github or not prior.get("revision_unresolved"))):
                checks[actual] = {**prior, "repo": actual}
            elif check_github:
                checks[actual] = None
                pending.add((actual, url))
        staged[paper["id"]] = (paper, found, checks, {repo.lower(): url for repo, url in repo_links.items()})
    observed = {}
    if pending:
        print(f"Hexagon: checking {len(pending)} public GitHub repository trees", flush=True)
        def check(pair):
            return checked_link(*pair, token)
        with ThreadPoolExecutor(max_workers=GITHUB_CONCURRENCY) as workers:
            pairs = sorted(pending)
            for pair, result in zip(pairs, workers.map(check, pairs)):
                observed[pair] = result
                if len(observed) % 25 == 0:
                    print(f"Hexagon: checked {len(observed)}/{len(pending)} repositories", flush=True)
    for pid, (paper, found, checks, links) in staged.items():
        checked = [prior or observed[repo, links[repo.lower()]] for repo, prior in checks.items()]
        found.update(github=checked, lean_repo=any(g.get("lean") for g in checked))
        paper["signals"] = found
        papers[pid] = paper
    cutoff = (when - timedelta(days=ABSTRACT_DAYS)).date().isoformat()
    kept = [p for p in papers.values() if signals.relevant_candidate(p) or p.get("pinned")
            or any(repo.get("status") == "error" for repo in p.get("signals", {}).get("github", []))]
    kept = [{**p, "abstract": None} if p["published"][:10] < cutoff and not p.get("pinned") else p for p in kept]
    kept.sort(key=lambda p: (p["published"], p["id"]), reverse=True)
    if kept == old.get("papers", []) and work_ids == old.get("work_ids", {}):
        return old
    return {"schema": 1, "source": "hexagon", "fetched_at": leancheck.iso(when), "work_ids": work_ids, "papers": kept}


def fetch(path=STORE, initial_days=None, ids=(), check_github=True, token=None, results=None, when=None):
    when = when or leancheck.now()
    if initial_days is not None and initial_days < 1:
        raise ValueError("--days must be positive")
    old = load(path)
    previous = timestamp(old.get("fetched_at"))
    since = (when - timedelta(days=initial_days)) if initial_days is not None else (
        min(when, previous) - timedelta(days=2) if previous else when - timedelta(days=INITIAL_DAYS))
    raw = [read_work(pid) for pid in ids] if ids else read_works(since)
    print(f"Hexagon: read {len(raw)} published metadata records", flush=True)
    new = merge(old, raw, when, results, check_github, token, pin=bool(ids))
    if new == old:
        return False
    if ids:
        # A targeted lookup does not advance the incremental scan watermark.
        new["fetched_at"] = old.get("fetched_at")
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(new, ensure_ascii=False, indent=1) + "\n")
    return True
