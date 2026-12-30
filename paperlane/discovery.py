"""Bounded discovery of public Lean projects beyond daily announcement metadata.

The persisted catalogue contains metadata and observed repository links, never
paper source or README contents. Source namespaces and revisions stay separate.
"""

import base64
import gzip
import hashlib
import io
import json
import re
import subprocess
import tarfile
import time
import urllib.error
import urllib.parse
import urllib.request
import zipfile
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timedelta, timezone
from pathlib import Path

from . import USER_AGENT, arxiv, hexagon, leancheck, signals

STORE = Path(__file__).resolve().parent.parent / "data" / "discovery.json"
MAX_DOWNLOAD = 12 * 1024 * 1024
MAX_TEXT = 3 * 1024 * 1024
ARXIV_QUERY = '(all:"Lean 4" OR all:Mathlib OR all:Mathlib4 OR (all:Lean AND (all:formalization OR all:formalisation OR all:formalized OR all:formalised OR all:"theorem prover" OR all:proof OR all:verification)))'
HISTORY_START = datetime(2013, 1, 1, tzinfo=timezone.utc)
REVISIT = timedelta(days=14)


def key(p):
    return f'{p.get("source", "arxiv")}:{p["id"]}v{p.get("version", 1)}'


def load(path=STORE):
    path = Path(path)
    return json.loads(path.read_text()) if path.exists() else {"schema": 1, "papers": {}}


def days(data):
    result = {}
    for entry in data.get("papers", {}).values():
        p = entry["paper"]
        sig = p.get("signals", {})
        if not (sig.get("mentions_lean") or sig.get("lean_repo")):
            continue
        day = entry["listed"]
        result.setdefault((day, p.get("source", "arxiv")), []).append(p)
    return [{"date": day, "source": source, "papers": papers}
            for (day, source), papers in sorted(result.items(), reverse=True)]


def arxiv_paper(entry):
    return {**arxiv._paper(entry, {}, "replace" if entry.get("version", 1) > 1 else "new"), "source": "arxiv"}


def arxiv_search(start, end, offset=0, get=None, query=ARXIV_QUERY):
    """Search all arXiv subject areas within a bounded submission window."""
    params = {"search_query": f'{query} AND submittedDate:[{start:%Y%m%d%H%M} TO {end:%Y%m%d%H%M}]',
              "start": offset, "max_results": 100, "sortBy": "submittedDate", "sortOrder": "descending"}
    request = get or (lambda url: arxiv.http_get(url, tries=2))
    total, rows = arxiv.parse_api(request(arxiv.API_URL + "?" + urllib.parse.urlencode(params)))
    if offset < total and not rows:
        raise ValueError("arXiv search unexpectedly returned an empty page")
    return [arxiv_paper(row) for row in rows], offset + len(rows) < total


def read_bytes(url, limit=MAX_DOWNLOAD, token=None):
    headers = {"User-Agent": USER_AGENT}
    if token:
        headers["Authorization"] = f"Bearer {token}"
    with urllib.request.urlopen(urllib.request.Request(url, headers=headers), timeout=35) as response:
        body = response.read(limit + 1)
    if len(body) > limit:
        raise ValueError("discovery response exceeded size limit")
    return body


def github_json(path, token=None):
    return json.loads(read_bytes("https://api.github.com/" + path, limit=MAX_TEXT, token=token))


def inspect_source(body):
    """Read bounded tar/ZIP source metadata without extracting or executing it."""
    expanded_limit = 40 * 1024 * 1024
    if body.startswith(b"\x1f\x8b"):
        with gzip.GzipFile(fileobj=io.BytesIO(body)) as stream:
            body = stream.read(expanded_limit + 1)
        if len(body) > expanded_limit:
            raise ValueError("expanded source exceeded size limit")
    chunks, remaining, lean_files, markers = [], MAX_TEXT, 0, []

    def observe(name, size, open_member):
        nonlocal remaining, lean_files
        filename = name.rsplit("/", 1)[-1]
        if filename.endswith(".lean"):
            lean_files += 1
        if filename in signals.LEAN_FILES:
            markers.append(name)
        if name.lower().endswith((".tex", ".md", ".txt", ".rst")) and size <= remaining:
            with open_member() as stream:
                chunks.append(stream.read(size).decode("utf-8", "replace"))
            remaining -= size

    buffer = io.BytesIO(body)
    if zipfile.is_zipfile(buffer):
        with zipfile.ZipFile(buffer) as archive:
            members = archive.infolist()
            if sum(info.file_size for info in members) > expanded_limit or len(members) > 20000:
                raise ValueError("expanded ZIP source exceeded size or member limit")
            for info in members:
                if not info.is_dir():
                    observe(info.filename, info.file_size, lambda: archive.open(info))
    else:
        buffer.seek(0)
        try:
            archive = tarfile.open(fileobj=buffer, mode="r:")
        except tarfile.TarError:
            return body[:MAX_TEXT].decode("utf-8", "replace"), None
        with archive:
            for member in archive:
                if member.isfile():
                    observe(member.name, member.size, lambda: archive.extractfile(member))
    return "\n".join(chunks), ({"lean_files": lean_files, "project_files": markers[:100]} if lean_files else None)


def text_from_source(body):
    return inspect_source(body)[0]


def pdf_text(body):
    """Read bounded PDF text using the system Poppler tool, when available."""
    try:
        result = subprocess.run(["pdftotext", "-raw", "-", "-"], input=body, capture_output=True,
                                timeout=30, env={"PATH": "/usr/local/bin:/opt/homebrew/bin:/usr/bin:/bin"})
    except (OSError, subprocess.TimeoutExpired):
        return ""
    return result.stdout[:MAX_TEXT].decode("utf-8", "replace") if result.returncode == 0 else ""


def read_manuscript(p, read=read_bytes):
    source, pid, version = p.get("source", "arxiv"), p["id"], p.get("version", 1)
    valid = arxiv.ID_RE.fullmatch(pid) if source == "arxiv" else hexagon.ID_RE.fullmatch(pid)
    if not valid or (version is not None and (not isinstance(version, int) or version < 1)):
        return "", None
    ident = f"{pid}v{version}" if version else pid
    domain = "arxiv.org" if source == "arxiv" else "hexagonmath.org"
    try:
        url = f"https://{domain}/src/{ident}"
        body = read(url)
        text, artifact = inspect_source(body)
        if artifact:
            return text, {**artifact, "url": url, "observed_sha256": hashlib.sha256(body).hexdigest()}
        if not text.lstrip().lower().startswith(("<!doctype html", "<html")) and text.strip():
            return text, None
    except (OSError, ValueError, tarfile.TarError, zipfile.BadZipFile) as exc:
        print(f"  source unavailable for {key(p)}: {exc}")
    if source == "arxiv":
        time.sleep(arxiv.API_PAUSE)
    try:
        return pdf_text(read(f"https://{domain}/pdf/{ident}")), None
    except (OSError, ValueError) as exc:
        print(f"  PDF unavailable for {key(p)}: {exc}")
        return "", None


def paper_text(p, read=read_bytes):
    return read_manuscript(p, read)[0]


def manuscript_body(text):
    """Keep the paper and appendices, skipping bibliography-only code links."""
    text = re.sub(r"\\begin\s*\{thebibliography\}.*?\\end\s*\{thebibliography\}", "", text, flags=re.S)
    headings = list(re.finditer(r"(?im)^\s*(?:\d+\.?\s+)?(?:References|Bibliography)\s*$", text))
    if headings:
        start = headings[-1].start()
        appendix = re.search(r"(?im)^\s*(?:Appendix(?:\s+[A-Z])?\b|Supplementary Material\b)", text[headings[-1].end():])
        text = text[:start] + (text[headings[-1].end() + appendix.start():] if appendix else "")
    return text


def source_links(text):
    # TeX escapes underscores in URLs; PDF extracts sometimes break after a slash.
    text = manuscript_body(text)
    text = re.sub(r"(github\.com/[^\s<>]+/)\s*\n\s*", r"\1", text.replace(r"\_", "_"))
    return signals.preferred_repo_links(signals.find_links(text))


def source_repos(text):
    return list(source_links(text))


def comparable(text):
    return " ".join(re.findall(r"[\w]+", text.casefold()))


def table_cells(line):
    """Split Markdown table cells without treating escaped bars as column breaks."""
    line = line.strip().removeprefix("|")
    if line.endswith("|") and not line.endswith(r"\|"):
        line = line[:-1]
    return re.split(r"(?<!\\)\|", line)


def readme_body(text):
    """Ignore reference-only Markdown sections, including their subsections."""
    kept = []
    skip_level = None
    prior_paragraph = False
    fence = None
    lines = text.splitlines()
    ignored_columns = set()
    for index, line in enumerate(lines):
        # Recognise underlined Markdown headings without rewriting fenced examples.
        if not fence and index + 1 < len(lines) and re.fullmatch(r" {0,3}[A-Za-z][^\n]*", line):
            underline = re.fullmatch(r" {0,3}(={3,}|-{3,})\s*", lines[index + 1])
            if underline:
                line = ("# " if underline[1][0] == "=" else "## ") + line.strip()
        if fence:
            if re.fullmatch(r" {0,3}" + fence[0] + "{" + str(len(fence)) + r",}\s*", line):
                fence = None
        elif block := re.match(r" {0,3}(`{3,}|~{3,})", line):
            fence = block.group(1)
        elif heading := re.match(r" {0,3}(#{1,6})\s+(.+)", line):
            level = len(heading.group(1))
            if skip_level is None or level <= skip_level:
                title = comparable(heading.group(2))
                title = re.sub(r"^(?:\d+ )+", "", title)
                skip_level = level if title in {
                    "references", "bibliography", "works cited", "prior work", "related work",
                    "related works", "upstream code and related work", "concurrent and related work",
                    "further reading", "references and related work", "prior work and antecedents",
                    "prior work and background", "prior work and credits", "what was known before",
                } else None
        # Bold run-in labels apply only to this paragraph, unlike section headings.
        if not line.strip() or fence or line.lstrip().startswith("#"):
            prior_paragraph = False
        elif label := re.match(r" {0,3}(\*\*|__)([^*\n_]{1,60})\1", line):
            prior_paragraph = comparable(label[2]) in {"what was known before", "prior work", "related work"}
        if prior_paragraph:
            ignored_columns = set()
            continue
        # Proof catalogues sometimes put the original research and independent
        # solutions side by side. A reference in a credit column is not a match.
        if fence or skip_level is not None or "|" not in line:
            ignored_columns = set()
        elif index + 1 < len(lines) and "|" in lines[index + 1]:
            cells = table_cells(line)
            separator = table_cells(lines[index + 1])
            if len(cells) == len(separator) > 1 and all(
                    re.fullmatch(r"\s*:?-+:?\s*", part) for part in separator):
                ignored_columns = {i for i, cell in enumerate(cells) if comparable(cell) in {
                    "earlier and related work", "prior work", "related work",
                    "related works", "earlier work", "prior and related work",
                }}
        if skip_level is None:
            if ignored_columns:
                line = " | ".join(cell for i, cell in enumerate(table_cells(line)) if i not in ignored_columns)
            kept.append(line)
    return without_method_citations("\n".join(kept))


# Exclude the immediate citation of a borrowed method. Stop at sentence,
# paragraph and heading boundaries so a nearby project link remains visible.
BORROWED_METHOD = re.compile(
    r"\b(?:follows?|following|uses?|using|adapts?|adapting)\s+(?:the\s+)?"
    r"[^.!?;:#\[\]()\n]{0,45}?\b(?:method|approach|technique)\s+of\s+"
    r"[^.!?;:#\[\]()\n]{0,100}?(?:\n(?!\n)[^.!?;:#\[\]()\n]{0,80}?)?"
    r"[ \t(]*(?:\[[^\]\n]{1,240}\]\(https?://(?:www\.)?(?:arxiv\.org|hexagonmath\.org)/[^)\s]+\)"
    r"|(?:https?://(?:www\.)?(?:arxiv\.org|hexagonmath\.org)/(?:abs/|pdf/)?|(?:arxiv|hexagon):\s*)"
    r"\d{4}\.\d{4,5}(?:v\d+)?)", re.I)


def without_method_citations(text):
    return BORROWED_METHOD.sub(" ", text)


HEXAGON_README_URL = r"(?<![\w.-])(?:www\.)?hexagonmath\.org/(?:(?:abs|pdf)/)?"


def matches_paper(p, text):
    """Require the manuscript title or a source-qualified identifier in the README."""
    pid = re.escape(p["id"])
    source = "arxiv" if p.get("source", "arxiv") == "arxiv" else "hexagon"
    url = r"arxiv\.org/(?:abs|pdf)/" if source == "arxiv" else HEXAGON_README_URL
    qualified = rf"(?:{url}|\b{source}\s*:?\s*){pid}(?:v\d+)?(?![\w]|\.\d)"
    title = comparable(p["title"])
    return bool(re.search(qualified, text, re.I)) or (len(title.split()) >= 5 and title in comparable(text))


def github_matches(p, token=None, get=github_json):
    """Search repositories and verify a claimed paper association in public README text."""
    queries = [f'"{p["id"]}" in:readme']
    title = re.sub(r'[^\w\s-]', ' ', p["title"])
    words = title.split()[:10]
    if len(words) >= 4:
        queries.append(f'"{" ".join(words)}" in:readme')
    seen, found = set(), []
    for query in queries:
        answer = get("search/repositories?" + urllib.parse.urlencode({"q": query, "per_page": 8}), token)
        for item in answer.get("items", []):
            repo = item.get("full_name", "")
            if not leancheck.REPO_RE.fullmatch(repo) or repo.lower() in signals.SHARED_LEAN_REPOS or repo.lower() in seen or item.get("private"):
                continue
            seen.add(repo.lower())
            try:
                doc = get(f"repos/{repo}/readme", token)
                if doc.get("encoding") != "base64":
                    continue
                content = base64.b64decode(doc.get("content", "")).decode("utf-8", "replace")
            except (OSError, ValueError):
                continue
            if matches_paper(p, readme_body(content) + "\n" + without_method_citations(str(item.get("description") or ""))):
                found.append(repo)
        if found:
            break
        time.sleep(2)
    return found



def referenced_papers(text, source):
    """Extract explicit source-qualified paper IDs from a public repository README."""
    if source == "arxiv":
        pattern = r"(?:arxiv\.org/(?:abs|pdf)/|\barxiv\s*:\s*)([0-9]{4}\.[0-9]{4,5}|[a-z-]+(?:\.[A-Z]{2})?/\d{7})(?:v[1-9]\d*)?(?![\w]|\.\d)"
    else:
        pattern = "(?:" + HEXAGON_README_URL + r"|\bhexagon\s*:\s*)([0-9]{4}\.[0-9]{5})(?:v[1-9]\d*)?(?![\w]|\.\d)"
    return list(dict.fromkeys(re.findall(pattern, text, re.I)))[:10]


def reverse_github_scan(store, canonical, cache, token, when, get=github_json, recent=False):
    """Find papers linked by Lean-language GitHub repositories, including silent metadata."""
    states = store.setdefault("github_scan", {})
    for source, term in (("arxiv", "arxiv"), ("hexagon", "hexagonmath")):
        state = {"end": leancheck.iso(when), "page": 1} if recent else states.setdefault(source, {"end": leancheck.iso(when), "page": 1})
        end = hexagon.timestamp(state["end"])
        if end <= HISTORY_START:
            end = when
            state.update(end=leancheck.iso(when), page=1)
        start = max(HISTORY_START, end - timedelta(days=3 if recent else 30))
        query = f'{term} in:readme language:Lean pushed:{start:%Y-%m-%d}..{end:%Y-%m-%d}'
        try:
            answer = get("search/repositories?" + urllib.parse.urlencode({"q": query, "per_page": 10, "page": state["page"], "sort": "updated", "order": "desc"}), token)
            rows = answer.get("items", [])
            links = {}
            for item in rows:
                repo = item.get("full_name", "")
                if not leancheck.REPO_RE.fullmatch(repo) or repo.lower() in signals.SHARED_LEAN_REPOS or item.get("private"):
                    continue
                try:
                    doc = get(f"repos/{repo}/readme", token)
                    if doc.get("encoding") != "base64":
                        continue
                    content = base64.b64decode(doc.get("content", "")).decode("utf-8", "replace")
                except (OSError, ValueError):
                    continue
                content = readme_body(content)
                identifiers = referenced_papers(content, source)
                if not identifiers:
                    continue
                actual = canonical.setdefault(repo.lower(), repo)
                checked = signals.lean_check(actual, cache, token)
                if not checked.get("lean"):
                    continue
                for pid in identifiers:
                    links.setdefault(pid, []).append((checked, content))
            if source == "arxiv" and links:
                papers = [arxiv_paper(row) for row in arxiv.api_by_ids(sorted(links)).values()]
            elif source == "hexagon":
                papers = []
                for pid in links:
                    try:
                        papers.append(hexagon.normalise(hexagon.read_work(pid)))
                    except (OSError, ValueError, KeyError):
                        continue
            else:
                papers = []
            for p in papers:
                checks = [{**check, "discovery": "GitHub README references paper"} for check, content in links.get(p["id"], []) if not signals.unrelated(p, check["repo"]) and matches_paper(p, content)]
                if not checks:
                    continue
                sig = signals.compute(p, {}, check_github=False)
                sig.update(github=checks, lean_repo=True)
                add_candidate(store, {**p, "signals": sig})
            total = min(answer.get("total_count", 0), 1000)
            if rows and state["page"] * 10 < total:
                state["page"] += 1
            else:
                state.update(end=leancheck.iso(start - timedelta(days=1)), page=1)
        except (OSError, ValueError, KeyError) as exc:
            print(f"GitHub {source} reverse discovery will retry: {exc}")
        time.sleep(2)

def add_candidate(store, p, listed=None, requested=False):
    p = {**p, "source": p.get("source", "arxiv")}
    sig = p.get("signals") or signals.compute(p, {}, check_github=False)
    if not (requested or sig.get("mentions_lean") or sig.get("code_links") or sig.get("lean_repo") or p.get("formalizations")):
        return False
    ident = key(p)
    candidates = store.setdefault("papers", {})
    old = candidates.get(ident)
    if old:
        previous = old["paper"].get("signals", {})
        if old["paper"].get("source_artifact") and not p.get("source_artifact"):
            p["source_artifact"] = old["paper"]["source_artifact"]
        checks = {g["repo"].lower(): g for g in sig.get("github", [])}
        excluded = set(previous.get("excluded_github", [])) | set(sig.get("excluded_github", []))
        excluded.difference_update(checks)
        for g in previous.get("github", []):
            if g["repo"].lower() in excluded and g.get("discovery") == "paper source or PDF":
                continue
            new = checks.get(g["repo"].lower())
            if new is None or (g.get("lean") and (not new.get("lean") or g.get("discovery_url") or not new.get("discovery"))):
                checks[g["repo"].lower()] = g
        sig = {**sig, "github": list(checks.values()), "lean_repo": any(g.get("lean") for g in checks.values()),
               **({"excluded_github": sorted(excluded)} if excluded or previous.get("excluded_github") or sig.get("excluded_github") else {}),
               "mentions_lean": bool(sig.get("mentions_lean") or previous.get("mentions_lean")),
               "code_links": list(dict.fromkeys([*sig.get("code_links", []), *previous.get("code_links", [])]))}
    row = {**(old or {}), "paper": {**p, "signals": sig}, "listed": (old or {}).get("listed") or listed or (p.get("published") or leancheck.iso(leancheck.now()))[:10]}
    candidates[ident] = row
    return row != old


def discover_one(entry, cache, canonical, token=None, text=read_manuscript, search=github_matches, search_unmentioned=False):
    p = entry["paper"]
    sig = p.get("signals") or {}
    checks = {g["repo"].lower(): g for g in sig.get("github", []) if not signals.unrelated(p, g["repo"])}
    links = {repo: ("paper metadata", link) for repo, link in signals.preferred_repo_links(sig.get("code_links", [])).items()}
    checked_detail = hexagon.timestamp(entry.get("detail_checked_at"))
    if p.get("source") == "hexagon" and (not checked_detail or leancheck.now() - checked_detail >= REVISIT):
        try:
            raw = hexagon.read_work(f'{p["id"]}v{p.get("version", 1)}')
            enriched = hexagon.normalise(raw)
            enriched["abstract"] = hexagon.text(raw.get("abstract"))
            enriched["comments"] = hexagon.text(raw.get("comments"))
            detail = signals.compute(enriched, {}, check_github=False)
            sig["mentions_lean"] = sig.get("mentions_lean") or detail["mentions_lean"]
            p["formalizations"] = enriched["formalizations"]
            entry["detail_checked_at"] = leancheck.iso(leancheck.now())
            for repo, link in signals.preferred_repo_links(detail["code_links"]).items():
                links[repo] = ("Hexagon work metadata", link)
        except (OSError, ValueError, KeyError) as exc:
            print(f"  Hexagon detail lookup failed for {key(p)}: {exc}")
    def observe(repos):
        for repo, (origin, link) in repos.items():
            if signals.unrelated(p, repo) or repo.lower() in signals.SHARED_LEAN_REPOS:
                continue
            actual = canonical.setdefault(repo.lower(), repo)
            old = checks.get(actual.lower())
            def resolve_ref(ref):
                if not ref or len(ref) > 150:
                    return None
                try:
                    return github_json(f"repos/{actual}/commits/{urllib.parse.quote(ref, safe='')}", token).get("sha", "")
                except (OSError, ValueError, KeyError):
                    return None
            detail = signals.github_link_details(link, resolve_ref)
            revision = detail.get("linked_revision")
            hint = detail.get("project_hint")
            if old and old.get("lean") and (not revision or old.get("linked_revision") == revision) and (not hint or old.get("project_hint") == hint):
                checks[actual.lower()] = {**detail, "discovery": origin, **old}
                continue
            check = signals.lean_check(actual, cache, token, revision, hint)
            checks[actual.lower()] = {**check, **detail, "discovery": origin}
    observe(links)
    # Dive into the manuscript when metadata alone has not located a Lean project.
    # A source scan is also useful for papers with a generic code link but no Lean mention.
    if not any(g.get("lean") for g in checks.values()) or not entry.get("source_scanned"):
        manuscript = text(p)
        if isinstance(manuscript, tuple):
            manuscript, artifact = manuscript
            if artifact:
                p["source_artifact"] = artifact
                sig["mentions_lean"] = True
        if manuscript or p.get("source_artifact"):
            entry["source_scanned"] = True
        if signals.LEAN_RE.search(manuscript_body(manuscript)):
            sig["mentions_lean"] = True
        manuscript_links = source_links(manuscript)
        if entry.get("source_scanned"):
            present = {repo.lower() for repo in (*links, *manuscript_links)}
            removed = {repo for repo, g in checks.items() if g.get("discovery") == "paper source or PDF" and repo not in present}
            sig["excluded_github"] = sorted(set(sig.get("excluded_github", [])) | removed)
            checks = {repo: g for repo, g in checks.items() if repo not in removed}
        observe({repo: ("paper source or PDF", link) for repo, link in manuscript_links.items()})
    if search_unmentioned or (sig.get("mentions_lean") and not any(g.get("lean") for g in checks.values())):
        observe({repo: ("GitHub README matches paper", f"https://github.com/{repo}") for repo in search(p, token)})
    sig.update(github=list(checks.values()), lean_repo=any(g.get("lean") for g in checks.values()))
    if sig.get("excluded_github"):
        sig["excluded_github"] = sorted(set(sig["excluded_github"]) - set(checks))
    p["signals"] = sig
    entry["attempted_at"] = leancheck.iso(leancheck.now())





def scan_hexagon_details(store, when, limit=160, read=hexagon.read_work):
    """Inspect version details even when the list metadata is silent about Lean.

    The list API omits formalization fields. Keep only IDs and check dates for
    non-candidates rather than storing their general bibliographic metadata.
    """
    queue = store.setdefault("hexagon_detail_queue", {})
    checked = store.setdefault("hexagon_details", {})
    due = [(identifier, date) for identifier, date in queue.items()
           if identifier not in checked or when - hexagon.timestamp(checked[identifier]) >= timedelta(days=30)]
    due.sort(key=lambda row: row[1])
    older = due[:limit // 2]
    chosen = older + list(reversed(due[len(older):]))[:max(0, limit - len(older))]

    def inspect(identifier):
        try:
            return read(identifier), False
        except urllib.error.HTTPError as exc:
            return None, exc.code not in (404, 410)
        except (OSError, ValueError, KeyError):
            return None, True
    failures, processed = 0, 0
    with ThreadPoolExecutor(max_workers=4) as pool:
        for start in range(0, len(chosen), 12):
            batch = chosen[start:start + 12]
            for (identifier, date), (raw, retry) in zip(batch, pool.map(inspect, [row[0] for row in batch])):
                if retry:
                    failures += 1
                    continue
                if raw and raw.get("status") == "published":
                    try:
                        p = hexagon.normalise(raw)
                        text = {**p, "abstract": hexagon.text(raw.get("abstract")), "comments": hexagon.text(raw.get("comments"))}
                        add_candidate(store, {**p, "signals": signals.compute(text, {}, False)}, date)
                        if key(p) in store.get("papers", {}):
                            store["papers"][key(p)]["detail_checked_at"] = leancheck.iso(when)
                    except (ValueError, KeyError, TypeError):
                        failures += 1
                        continue
                checked[identifier] = leancheck.iso(when)
                processed += 1
            if failures >= 5:
                break
            time.sleep(.5)
    print(f"Hexagon detail sweep: {processed} works inspected, {len(queue) - len(checked)} initial details remaining; {failures} retryable errors", flush=True)

def source_inventory(stored_days, hex_ids, historical=None):
    inventory = {f"hexagon:{ident}": date for ident, date in hex_ids.items()}
    inventory.update({f"arxiv:{ident}": date for ident, date in (historical or {}).items()})
    for day in sorted(stored_days, key=lambda day: day["date"]):
        refs = day.get("announcement_refs", day.get("announcement_ids", []))
        for ident in refs:
            if arxiv.ID_RE.fullmatch(ident):
                inventory[f"arxiv:{ident}"] = day["date"]
    return inventory


def scan_arxiv_math_history(store, stored_days, when, search=arxiv_search):
    """Advance a compact inventory of older mathematics papers, one page at a time."""
    first = min((day["date"] for day in stored_days), default=when.date().isoformat())
    state = store.setdefault("arxiv_math_scan", {"end": first + "T00:00:00Z", "offset": 0})
    end = hexagon.timestamp(state["end"])
    earliest = datetime(1991, 1, 1, tzinfo=timezone.utc)
    if end <= earliest:
        return
    start = max(earliest, end - timedelta(days=30))
    rows, more = search(start, end, state["offset"], query="cat:math.*")
    inventory = store.setdefault("arxiv_math_queue", {})
    for p in rows:
        inventory[f'{p["id"]}v{p.get("version", 1)}'] = (p.get("published") or leancheck.iso(start))[:10]
        add_candidate(store, p)
    if more:
        state["offset"] += len(rows)
    else:
        state.update(end=leancheck.iso(start - timedelta(minutes=1)), offset=0)


def fetch_version(source, ident):
    if source == "hexagon":
        raw = hexagon.read_work(ident)
        if raw.get("status") != "published":
            raise ValueError("This work is not publicly available.")
        paper = hexagon.normalise(raw)
        candidate = {**paper, "abstract": hexagon.text(raw.get("abstract")), "comments": hexagon.text(raw.get("comments"))}
        paper["signals"] = signals.compute(candidate, {}, check_github=False)
        if "v" in ident and f'{paper["id"]}v{paper["version"]}' != ident:
            raise ValueError("The requested version is unavailable.")
        return paper
    params = urllib.parse.urlencode({"id_list": ident, "max_results": 1})
    _, rows = arxiv.parse_api(arxiv.http_get(arxiv.API_URL + "?" + params, tries=2))
    match = arxiv.ID_RE.fullmatch(ident)
    if not rows or rows[0]["id"] != match.group(1) or (match.group(2) and rows[0]["version"] != int(match.group(2))):
        raise ValueError("The requested paper or version is unavailable.")
    paper = arxiv_paper(rows[0])
    paper["signals"] = signals.compute(paper, {}, check_github=False)
    return paper


def source_sweep(store, stored_days, when, cache, canonical, token=None, limit=60,
                 read=read_manuscript, fetch=fetch_version, checkpoint=lambda: None, hexagon_only=False):
    """Scan the actual manuscripts even when the announcement had no Lean signal.

    Keep only coverage dates for silent papers. The reverse GitHub scan separately
    discovers repositories whose papers never link them. Old announcement data
    may only have an unversioned identifier; new issues retain the exact version.
    """
    inventory = source_inventory(stored_days, store.get("hexagon_detail_queue", {}), store.get("arxiv_math_queue"))
    coverage = store.setdefault("source_coverage", {})
    cutoff = leancheck.iso(when - timedelta(hours=24))
    stamp = leancheck.iso(when)
    budgets = (("hexagon", limit),) if hexagon_only else (("arxiv", limit * 2 // 3), ("hexagon", limit - limit * 2 // 3))
    for source, budget in budgets:
        deadline = time.monotonic() + (6 if source == "arxiv" else 4) * 60
        pending = [(ref, date) for ref, date in inventory.items() if ref.startswith(source + ":")
                   and not coverage.get(ref, {}).get("checked")
                   and coverage.get(ref, {}).get("attempted", "") <= cutoff
                   and not store.get("papers", {}).get(ref, {}).get("source_scanned")]
        pending.sort(key=lambda row: (row[1], row[0]), reverse=True)
        recent = min(budget * 3 // 4, len(pending))
        chosen = pending[:recent] + list(reversed(pending[recent:]))[:budget - recent]
        failures = processed = 0
        for count, (ref, date) in enumerate(chosen, 1):
            if time.monotonic() >= deadline:
                break
            match = arxiv.ID_RE.fullmatch(ref.split(":", 1)[1]) if source == "arxiv" else re.fullmatch(r"(\d{4}\.\d{5})(?:v([1-9]\d*))?", ref.split(":", 1)[1])
            if not match:
                continue
            paper = {"id": match.group(1), "version": int(match.group(2)) if match.group(2) else None, "source": source}
            coverage[ref] = {"attempted": stamp}
            try:
                manuscript, artifact = read(paper)
                if not manuscript.strip() and not artifact:
                    failures += 1
                else:
                    if artifact or signals.LEAN_RE.search(manuscript_body(manuscript)) or source_links(manuscript):
                        previous = store.get("papers", {}).get(ref)
                        paper = previous["paper"] if previous else fetch(source, ref.split(":", 1)[1])
                        entry = {**(previous or {}), "paper": paper, "listed": date, "source_scanned": False}
                        if source == "hexagon" and not previous:
                            entry["detail_checked_at"] = stamp
                        # An unversioned legacy scan only identifies candidates. Re-read
                        # the now-resolved version before recording artifact evidence.
                        if match.group(2):
                            discovery_text = lambda _paper: (manuscript, artifact)
                        else:
                            discovery_text = read
                        discover_one(entry, cache, canonical, token, text=discovery_text)
                        if not entry.get("source_scanned"):
                            raise ValueError("versioned manuscript unavailable")
                        add_candidate(store, entry["paper"], date)
                        saved = store.get("papers", {}).get(key(entry["paper"]))
                        if saved:
                            saved.update(source_scanned=True, attempted_at=stamp)
                    coverage[ref]["checked"] = stamp
                    processed += 1
                    failures = 0
            except (OSError, ValueError, KeyError) as exc:
                print(f"  source sweep will retry {ref}: {exc}", flush=True)
                failures += 1
            if count % 5 == 0:
                checkpoint()
            if failures >= 3:
                break
            time.sleep(arxiv.API_PAUSE if source == "arxiv" else .5)
        checkpoint()
        print(f"{source} manuscript sweep: {processed} inspected of {len(pending)} pending", flush=True)


def link_crosslisted(store):
    """Follow an explicit Hexagon-to-arXiv identifier without equating paper versions."""
    by_id = {}
    for entry in store.get("papers", {}).values():
        p = entry["paper"]
        if p.get("source", "arxiv") == "arxiv":
            by_id.setdefault(p["id"], []).append(p)
    for entry in store.get("papers", {}).values():
        p = entry["paper"]
        if p.get("source") != "hexagon" or not p.get("arxiv_id"):
            continue
        match = arxiv.ID_RE.fullmatch(p["arxiv_id"])
        if not match:
            continue
        pid, version = match.group(1), match.group(2)
        rows = by_id.get(pid, [])
        if version:
            rows = [row for row in rows if row.get("version") == int(version)]
        if not rows:
            continue
        ref = max(rows, key=lambda row: row.get("version", 1))
        sig = p.get("signals", {})
        checks = {g["repo"].lower(): g for g in sig.get("github", [])}
        for g in (ref.get("signals") or {}).get("github", []):
            if g.get("lean") and not signals.unrelated(ref, g["repo"]) and g["repo"].lower() not in checks:
                checks[g["repo"].lower()] = {**g, "discovery": "linked arXiv paper", "related_paper": ref["links"]["abs"]}
        sig.update(github=list(checks.values()), lean_repo=any(g.get("lean") for g in checks.values()))
        p["signals"] = sig

def choose_candidates(pending, linked, limit):
    """Give each source both fresh and old slots, plus limited deep scans of known links."""
    if limit <= 0:
        return []
    linked_limit = min(len(linked), limit // 10)
    chosen = []
    for source in ("arxiv", "hexagon"):
        rows = [row for row in pending if row[0].startswith(source + ":")]
        budget = (limit - linked_limit) // 2
        if source == "arxiv":
            budget += (limit - linked_limit) % 2
        rows.sort(key=lambda row: (not row[1]["paper"].get("signals", {}).get("mentions_lean"), row[1].get("attempted_at", ""), row[1]["listed"]))
        # Reserve up to a quarter for untried metadata links. Keep the
        # oldest slots and fill unused capacity from the newest papers.
        older = rows[:(budget + 1) // 2]
        used = {ident for ident, _ in older}
        leads = [row for row in rows if row[0] not in used and not row[1].get("attempted_at")
                 and signals.preferred_repo_links(row[1]["paper"].get("signals", {}).get("code_links", []))]
        older.extend(leads[:budget // 4])
        used = {ident for ident, _ in older}
        newest = sorted((row for row in rows if row[0] not in used), key=lambda row: row[1]["listed"], reverse=True)
        chosen.extend(older + newest[:budget - len(older)])
    used = {ident for ident, _ in chosen}
    remaining = sorted((row for row in pending if row[0] not in used), key=lambda row: row[1]["listed"], reverse=True)
    chosen.extend(remaining[:max(0, limit - linked_limit - len(chosen))])
    linked.sort(key=lambda row: row[1]["listed"], reverse=True)
    chosen.extend(linked[:max(0, limit - len(chosen))])
    return chosen


def save(store, path):
    """Checkpoint the candidate inventory and cursors atomically between scan phases."""
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_name(path.name + ".tmp")
    temporary.write_text(json.dumps(store, ensure_ascii=False, indent=1) + "\n")
    temporary.replace(path)

def refresh(path, stored_days, hex_data, results, token=None, limit=20, arxiv_id=(), hexagon_id=(), scan=True, source_limit=0, hexagon_only=False):
    """Persist resumable metadata scans and rotate through candidates within a run budget."""
    if not 0 <= limit <= 100 or not 0 <= source_limit <= 100:
        raise ValueError("Discovery limits must be between 0 and 100")
    if hexagon_only and arxiv_id:
        raise ValueError("A Hexagon-only sweep cannot target an arXiv paper")
    store, when = load(path), leancheck.now()
    store.setdefault("hexagon_detail_queue", {}).update(hex_data.get("work_ids", {}))
    for day in ([] if hexagon_only else stored_days) + hexagon.days(hex_data):
        for p in day["papers"]:
            add_candidate(store, p, day["date"])
    targeted = set()
    for pid in arxiv_id:
        if not arxiv.ID_RE.fullmatch(pid):
            raise ValueError(f"Invalid arXiv id: {pid}")
        rows = arxiv.api_by_ids([pid])
        for row in rows.values():
            p = arxiv_paper(row)
            add_candidate(store, p, requested=True)
            targeted.add(key(p))
    for pid in hexagon_id:
        raw = hexagon.read_work(pid)
        p = hexagon.normalise(raw)
        candidate = {**p, "abstract": hexagon.text(raw.get("abstract")), "comments": hexagon.text(raw.get("comments"))}
        sig = signals.compute(candidate, {}, False)
        add_candidate(store, {**p, "signals": sig}, requested=True)
        targeted.add(key(p))
        store["papers"][key(p)]["detail_checked_at"] = leancheck.iso(when)
    save(store, path)
    canonical = {repo.lower(): repo for repo in results}
    cache = {}
    if scan and not targeted and source_limit:
        source_sweep(store, stored_days, when, cache, canonical, token, source_limit, checkpoint=lambda: save(store, path), hexagon_only=hexagon_only)
    if scan and not targeted and not hexagon_only:
        # Recent discoveries across all arXiv subjects, plus a resumable historical sweep.
        try:
            recent = store.setdefault("arxiv_recent", {"last_end": None})
            if not recent.get("end"):
                last = hexagon.timestamp(recent.get("last_end"))
                recent.update(start=leancheck.iso(last - timedelta(days=2) if last else when - timedelta(days=7)), end=leancheck.iso(when), offset=0)
            for _ in range(5):
                rows, more = arxiv_search(hexagon.timestamp(recent["start"]), hexagon.timestamp(recent["end"]), recent["offset"])
                for p in rows:
                    add_candidate(store, p)
                time.sleep(arxiv.API_PAUSE)
                if not more:
                    recent.update(last_end=recent["end"], start=None, end=None, offset=0)
                    break
                recent["offset"] += len(rows)
            state = store.setdefault("arxiv_scan", {"end": leancheck.iso(when), "offset": 0})
            end = hexagon.timestamp(state["end"])
            if end > HISTORY_START:
                start = max(HISTORY_START, end - timedelta(days=30))
                rows, more = arxiv_search(start, end, state["offset"])
                for p in rows:
                    add_candidate(store, p)
                if more:
                    state["offset"] += len(rows)
                else:
                    state.update(end=leancheck.iso(start - timedelta(minutes=1)), offset=0)
                time.sleep(arxiv.API_PAUSE)
        except (OSError, ValueError, KeyError) as exc:
            print(f"arXiv discovery scan will retry: {exc}")
        save(store, path)
        if source_limit:
            try:
                scan_arxiv_math_history(store, stored_days, when)
                time.sleep(arxiv.API_PAUSE)
            except (OSError, ValueError, KeyError) as exc:
                print(f"Historical mathematics inventory will retry: {exc}")
            save(store, path)
        # Walk Hexagon's historical pages without relying on the rolling recent feed.
        state = store.setdefault("hexagon_scan", {"cursor": None, "complete": False})
        if not state["complete"]:
            try:
                for _ in range(5):
                    params = {"limit": hexagon.PAGE_SIZE}
                    if state["cursor"]:
                        params["cursor"] = state["cursor"]
                    page = hexagon.get_json(hexagon.API + "?" + urllib.parse.urlencode(params))
                    for raw in page["works"]:
                        if raw.get("status") != "published":
                            continue
                        p = hexagon.normalise(raw)
                        store["hexagon_detail_queue"][f'{p["id"]}v{p["version"]}'] = p["published"][:10]
                        candidate = {**p, "abstract": hexagon.text(raw.get("abstract")), "comments": hexagon.text(raw.get("comments"))}
                        add_candidate(store, {**p, "signals": signals.compute(candidate, {}, False)})
                    next_cursor = page["page"].get("next_cursor")
                    if not page["page"].get("has_more"):
                        state["complete"] = True
                        break
                    if not next_cursor or next_cursor == state["cursor"]:
                        raise ValueError("Hexagon cursor did not advance")
                    state["cursor"] = next_cursor
                    time.sleep(.5)
            except (OSError, ValueError, KeyError) as exc:
                print(f"Hexagon discovery scan will retry: {exc}")
        save(store, path)
    if scan and not targeted:
        scan_hexagon_details(store, when)
        save(store, path)
    if scan and not targeted and not hexagon_only:
        reverse_github_scan(store, canonical, cache, token, when, recent=True)
        save(store, path)
        reverse_github_scan(store, canonical, cache, token, when)
        save(store, path)
    link_crosslisted(store)
    pending, linked = [], []
    for ident, entry in store["papers"].items():
        if hexagon_only and not ident.startswith("hexagon:"):
            continue
        sig = entry["paper"].get("signals", {})
        attempted = hexagon.timestamp(entry.get("attempted_at"))
        if targeted:
            if ident in targeted:
                entry["source_scanned"] = False
                pending.append((ident, entry))
            continue
        if not attempted or when - attempted >= REVISIT:
            if not sig.get("lean_repo"):
                pending.append((ident, entry))
            elif not entry.get("source_scanned"):
                linked.append((ident, entry))
    chosen = choose_candidates(pending, linked, limit)
    for n, (ident, entry) in enumerate(chosen, 1):
        try:
            print(f"Discovering {ident}", flush=True)
            discover_one(entry, cache, canonical, token)
        except (OSError, ValueError, KeyError) as exc:
            print(f"  discovery will retry for {ident}: {exc}")
        if n % 5 == 0:
            save(store, path)
        time.sleep(arxiv.API_PAUSE)
    link_crosslisted(store)
    save(store, path)
    print(f"Discovery catalogue: {len(store['papers'])} candidates, {sum(bool(e['paper'].get('signals', {}).get('lean_repo')) for e in store['papers'].values())} with a Lean repository")
    return store
