"""Checkable signals for each paper, computed by plain code only.

Nothing here uses a language model, so a signal is either read straight from arXiv's
metadata or from a public repository. A bad summary can never create a Lean claim.
"""

import html
import json
from pathlib import Path
import os
import re
import urllib.error
import urllib.parse
import urllib.request

from . import USER_AGENT

CODE_HOSTS = {"github.com", "gitlab.com", "codeberg.org", "bitbucket.org", "git.sr.ht", "huggingface.co"}
LEAN_FILES = {"lean-toolchain", "lakefile.lean", "lakefile.toml"}
# Reviewed corrections across versions. A README citation alone can be related work.
# https://github.com/pragyaangaur/paperlane/issues/1
UNRELATED_REPOS = {
    # The sunflower project explicitly excludes the cited orthogoval theorem.
    ("arxiv", "2210.11961"): {"sproutseeds/sunflower-lean"},
    # Both READMEs cite the bounded-torsion result as prior work.
    ("arxiv", "2404.02244"): {"fwb1997/charp-sumproduct-fourier", "cozuya/coldharvest-lean-proofs"},
    # The flow proof borrows a discrete-time argument for a different result.
    ("arxiv", "2407.00314"): {"giorgiomb/lly-flow-lean"},
    # The frame experiments compare their result to Faulhuber and Petersen.
    ("arxiv", "2609.02610"): {"josiahpark/set-of-frames-experiments"},
    # The Chern-band README credits earlier work by Rupflin and Woodward.
    ("arxiv", "2603.25361"): {"canerganis/chern-band-ideality"},
    # The modular addition proof cites a special case of a splitting theorem.
    ("arxiv", "2103.15633"): {"ae-hackathons/mais-o62-width"},
    # The rainbow sunflower proof answers conjectures from the earlier paper.
    ("arxiv", "1908.08483"): {"edisonymy/rainbow-sunflowers-lean"},
    # The squares proof specializes a strategy from Section 3.2.
    ("arxiv", "2104.14766"): {"palomararchive/haoruilee--jsp-000699-lean--5951898ebdf1"},
    # The new result addresses a restricted case of the earlier entropy conjecture.
    ("arxiv", "2008.01138"): {"shrishpremkrishna/entropy-log-concave-sums"},
    # The frame energy project lists these papers under prior work.
    ("arxiv", "1902.09443"): {"shrishpremkrishna/frame-energy-transition"},
    ("arxiv", "1901.06096"): {"shrishpremkrishna/frame-energy-transition"},
    ("arxiv", "1907.10861"): {"shrishpremkrishna/frame-energy-transition"},
    ("arxiv", "1904.11159"): {"shrishpremkrishna/frame-energy-transition"},
    ("arxiv", "1101.0140"): {"shrishpremkrishna/frame-energy-transition"},
    # The project answers Question 8.17 in the cited paper.
    ("arxiv", "2609.39952"): {"sourabhsoni0104/4321"},
    # A later counterexample addresses the equal-length question.
    ("arxiv", "1611.06724"): {"sourabhsoni0104/equal-length-gamma"},
    # A later proof answers Conjecture 8.1.
    ("arxiv", "1509.06077"): {"sourabhsoni0104/semigroup-partition-density"},
    # The feedback code credits a prior bound and an earlier recursion.
    ("arxiv", "2607.29681"): {"voidsolana/c11-shannon-capacity"},
    ("arxiv", "2607.27869"): {"voidsolana/c11-shannon-capacity"},
    # Method citation only, confirmed by the maintainer in issue #2.
    ("arxiv", "2609.22077"): {"alejandrozarco/thomson-n7-log"},
    # Earlier Hexagon metadata included the registry checker or the problem
    # library alongside the authors' actual proof repositories.
    ("hexagon", "2612.05828"): {"palomarregistry/palomarsubmission"},
    ("hexagon", "2612.05448"): {"palomarregistry/palomarsubmission"},
    ("hexagon", "2612.05375"): {"google-deepmind/formal-conjectures"},
    ("hexagon", "2612.05374"): {"google-deepmind/formal-conjectures"},
    # The singular SQG repository refers readers to Silvestre for a different endpoint.
    ("hexagon", "2612.02082"): {"x-jn/gsqg-singular"},
    ("arxiv", "2412.00937"): {"alejandrozarco/kissing-number-5"},
    ("arxiv", "2404.18794"): {"alejandrozarco/kissing-number-5"},
}


def unrelated(paper, repo, source="arxiv"):
    return repo.lower() in UNRELATED_REPOS.get((paper.get("source", source), paper["id"]), ())


# Common libraries and tools, frequently cited as dependencies in manuscripts.
SHARED_LEAN_REPOS = {"leanprover/lean", "leanprover/lean4", "leanprover/elan", "leanprover/cslib",
                     "leanprover-community/mathlib", "leanprover-community/mathlib4",
                     "leanprover/std4", "leanprover-community/batteries", "leanprover-community/aesop",
                     "cslib-community/cslib-frontier", "google-deepmind/formal-conjectures",
                     "google-deepmind/formal-papers", "palomarregistry/palomarsubmission"}
REPO_RE = re.compile(r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+")
GITHUB_NOT_USERS = {"orgs", "topics", "sponsors", "features", "about", "marketplace", "settings", "search"}

URL_RE = re.compile(
    r"https?://[^\s<>\"'{}|\\^`]+"
    r"|(?<![\w/.@-])(?:www\.)?(?:github\.com|gitlab\.com|codeberg\.org|bitbucket\.org)/[^\s<>\"'{}|\\^`]+",
    re.I,
)
# "Lean" is capitalised in every use that names the prover, so this is case-sensitive.
LEAN_RE = re.compile(
    r"\bLean[ ~]?4\b|\b[Mm]athlib(?:4)?\b|\b(?:in|using|with|into) Lean\b|\bLean (?:proof|formali[sz]ation|theorem prover|code|project|library|formaliz|formalis)",
)


def _trim(url):
    url = url.rstrip(".,;:!?'\"")
    for open_, close in ("()", "[]", "{}"):
        while url.endswith(close) and url.count(close) > url.count(open_):
            url = url[:-1].rstrip(".,;:!?")
    return url


def find_links(text):
    """Every URL in a piece of text, normalised to https, without duplicates."""
    seen = []
    for m in URL_RE.finditer(html.unescape(text or "")):
        url = _trim(m.group(0))
        if not url.lower().startswith("http"):
            url = "https://" + url
        url = re.sub(r"^http://", "https://", url, flags=re.I)
        if url not in seen:
            seen.append(url)
    return seen


def host(url):
    h = urllib.parse.urlsplit(url).netloc.lower()
    return h[4:] if h.startswith("www.") else h


def github_repo(url):
    """'owner/repo' for a GitHub repository URL, or None."""
    if host(url) != "github.com":
        return None
    parts = [p for p in urllib.parse.urlsplit(url).path.split("/") if p]
    if len(parts) < 2 or parts[0].lower() in GITHUB_NOT_USERS:
        return None
    repo = parts[1][:-4] if parts[1].endswith(".git") else parts[1]
    name = f"{parts[0]}/{repo}"
    return name if REPO_RE.fullmatch(name) and all(p not in (".", "..") for p in name.split("/")) else None



def github_link_details(url, resolve_ref=None):
    """Keep a link's explicit Git revision and project path hint when present."""
    if not github_repo(url):
        return {}
    parts = urllib.parse.urlsplit(url).path.strip("/").split("/")
    details = {"discovery_url": url}
    if len(parts) >= 5 and parts[2:4] == ["releases", "tag"]:
        ref = urllib.parse.unquote("/".join(parts[4:]))
        revision = resolve_ref(ref) if resolve_ref else None
        if revision and re.fullmatch(r"[0-9a-f]{40}", revision):
            details["linked_revision"] = revision
        else:
            details["revision_unresolved"] = True
        return details
    if len(parts) >= 4 and parts[2] in ("tree", "blob", "commit"):
        ref = urllib.parse.unquote(parts[3])
        path_start = 4
        if re.fullmatch(r"[0-9a-f]{40}", ref):
            details["linked_revision"] = ref
        elif ref not in ("main", "master", "HEAD"):
            # A tree URL can name a release tag or a branch with slashes. Resolve
            # the ref before treating its remaining components as a file path.
            if resolve_ref:
                end = len(parts) - (parts[2] == "blob")
                for stop in range(4, min(end, 7) + 1):
                    candidate = urllib.parse.unquote("/".join(parts[3:stop]))
                    revision = resolve_ref(candidate)
                    if revision and re.fullmatch(r"[0-9a-f]{40}", revision):
                        details["linked_revision"] = revision
                        path_start = stop
                        break
            if not details.get("linked_revision"):
                details["revision_unresolved"] = True
        if parts[2] in ("tree", "blob") and (details.get("linked_revision") or ref in ("main", "master", "HEAD")):
            path = [urllib.parse.unquote(part) for part in (parts[path_start:] if parts[2] == "tree" else parts[path_start:-1])]
            if path and all(re.fullmatch(r"[A-Za-z0-9_.-]+", part) and part not in (".", "..") for part in path):
                details["project_hint"] = "/".join(path)
    return details


def preferred_repo_links(links):
    """Prefer commit or release links over an unversioned repository URL."""
    found = {}
    for link in links:
        repo = github_repo(link)
        if not repo or repo.lower() in SHARED_LEAN_REPOS:
            continue
        details = github_link_details(link)
        score = 3 if details.get("linked_revision") else 2 if details.get("revision_unresolved") else 1 if details.get("project_hint") else 0
        old = found.get(repo.lower())
        if old is None or score > old[0]:
            found[repo.lower()] = (score, repo, link)
    return {repo: link for _, repo, link in found.values()}

def lean_check(repo, cache, token=None, revision=None, hint=None):
    """Look for a Lean project file anywhere in a GitHub repo's default branch.

    Returns {"repo", "status", "lean", "lean_paths"} where status is "ok", "missing"
    (no such public repo) or "error", and lean is True, False or None when unknown.
    """
    def selected(result):
        paths = result["lean_paths"]
        if hint:
            def unrelated(path):
                directory = path.rpartition("/")[0]
                return not (directory == hint or directory.startswith(hint + "/") or (directory and hint.startswith(directory + "/")))
            paths = sorted(paths, key=unrelated)
        return {**result, "lean_paths": paths[:200]}
    cache_key = (repo, revision) if revision else repo
    if cache_key in cache:
        return selected(cache[cache_key])
    ref = revision if revision and re.fullmatch(r"[0-9a-f]{40}", revision) else "HEAD"
    url = f"https://api.github.com/repos/{repo}/git/trees/{ref}?recursive=1"
    headers = {"User-Agent": USER_AGENT, "Accept": "application/vnd.github+json"}
    if token:
        headers["Authorization"] = f"Bearer {token}"
    result = {"repo": repo, "status": "ok", "lean": None, "lean_paths": []}
    try:
        with urllib.request.urlopen(urllib.request.Request(url, headers=headers), timeout=60) as r:
            tree = json.load(r)
        paths = [t["path"] for t in tree.get("tree", []) if t.get("type") == "blob"]
        hits = sorted(p for p in paths if p.rsplit("/", 1)[-1] in LEAN_FILES and not any(part in (".lake", "node_modules", "vendor", ".git") for part in p.split("/")[:-1]))
        if tree.get("truncated") or len(hits) > 200:
            result["incomplete_tree"] = True
        result["lean_paths"] = hits
        result["lean"] = bool(hits) or (None if tree.get("truncated") else False)
    except urllib.error.HTTPError as e:
        # 404 is a missing or private repo, 409 an empty one.
        result["status"] = "missing" if e.code in (404, 409, 451) else "error"
        if e.code in (409,):
            result["lean"] = False
        if e.code in (403, 429):
            print(f"  GitHub rate limit hit at {repo}")
    except (urllib.error.URLError, TimeoutError, ValueError) as e:
        result["status"] = "error"
        print(f"  GitHub check failed for {repo}: {e}")
    cache[cache_key] = result
    return selected(result)


AUTHOR_LINKS = Path(__file__).resolve().parent.parent / "data" / "author_links.json"


def author_links(path=AUTHOR_LINKS):
    """Code links that authors sent us for papers whose abstract and comments name none, keyed by arXiv id."""
    path = Path(path)
    return json.loads(path.read_text()) if path.exists() else {}


def compute(paper, cache, check_github=True, token=None, extra=None):
    text = " ".join(filter(None, [paper.get("abstract"), paper.get("comments")]))
    links = find_links(text)
    for f in paper.get("formalizations", []):
        if isinstance(f, dict) and isinstance(f.get("url"), str) and f["url"].startswith("https://") and f["url"] not in links:
            links.append(f["url"])
    source_key = paper.get("id", "") if paper.get("source", "arxiv") == "arxiv" else f'hexagon:{paper.get("id", "")}'
    documented = extra if extra is not None else author_links()
    version_key = f'{source_key}v{paper.get("version", 1)}'
    for u in [*documented.get(version_key, []), *documented.get(source_key, [])]:
        if u not in links:
            links.append(u)
    code = [u for u in links if host(u) in CODE_HOSTS]
    repos = preferred_repo_links(code)
    checks = []
    if check_github:
        for repo, link in repos.items():
            detail = github_link_details(link)
            revision = detail.get("linked_revision")
            checked = lean_check(repo, cache, token, revision, detail.get("project_hint"))
            checks.append({**checked, **detail, "discovery": "explicit paper link"})
    return {
        "code_links": code,
        "other_links": [u for u in links if u not in code],
        "github": checks,
        "lean_repo": any(c["lean"] for c in checks),
        "mentions_lean": bool(LEAN_RE.search(text) or LEAN_RE.search(paper.get("title") or "") or any("lean" in str(f.get("platform", "")).lower() for f in paper.get("formalizations", []) if isinstance(f, dict))),
        "new_version": paper.get("announce_type", "").startswith("replace") or (paper.get("version") or 1) > 1,
        "journal_ref": bool(paper.get("journal_ref")),
    }



def relevant_candidate(paper):
    """Metadata worth retaining for Lean discovery, including unresolved code links."""
    sig = paper.get("signals") or {}
    return bool(sig.get("lean_repo") or sig.get("mentions_lean") or sig.get("code_links") or paper.get("formalizations") or paper.get("source_artifact"))


def compact_announcement(day):
    """Keep a Lean candidate shortlist and all announcement IDs for freshness checks."""
    ids = day.get("announcement_ids")
    if ids is None:
        ids = [p["id"] for p in day["papers"]]
    refs = day.get("announcement_refs")
    if refs is None and len(ids) == len(day["papers"]):
        refs = [f'{p["id"]}v{p.get("version", 1)}' for p in day["papers"]]
    return {**day, "announcement_ids": ids, **({"announcement_refs": refs} if refs is not None else {}),
            "papers": [p for p in day["papers"] if relevant_candidate(p)]}

def add_signals(day, check_github=True):
    token = os.environ.get("GITHUB_TOKEN")
    cache = {}
    extra = author_links()
    for p in day["papers"]:
        p["signals"] = compute(p, cache, check_github, token, extra)
    if cache:
        found = sum(1 for c in cache.values() if c["lean"])
        print(f"GitHub: checked {len(cache)} repos, {found} Lean projects")
    return day
