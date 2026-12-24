"""The user-requested paper check queue.

Requests are public GitHub issues with a strict paper identifier in the title.
Planning discovers one paper, and isolated build jobs run only its Lean projects.
The results and request status are published together with the normal checks.
"""

import argparse
import json
import os
import re
import subprocess
import urllib.parse
from datetime import timedelta
from pathlib import Path

from . import arxiv, artifacts, discovery, hexagon, leancheck, signals

STORE = Path("data/paper-requests.json")
PREFIX = "Check paper: "
MAX_PUBLIC_PER_DAY = 12
MAX_PER_PERSON = 3
MAX_PROJECTS = 6
TERMINAL = {"complete", "lookup-error", "no-code", "incomplete"}
SITE = "https://pragyaangaur.dev/paperlane/"


def parse_ref(value):
    """Accept only public paper IDs and links, including exact versions."""
    value = str(value).strip()
    if len(value) > 250:
        raise ValueError("Enter an arXiv or Hexagon paper link.")
    if value.lower().startswith(("https://", "http://")):
        url = urllib.parse.urlsplit(value)
        domains = {"arxiv.org": "arxiv", "www.arxiv.org": "arxiv", "export.arxiv.org": "arxiv",
                   "hexagonmath.org": "hexagon", "www.hexagonmath.org": "hexagon"}
        source = domains.get(url.netloc.lower())
        match = re.fullmatch(r"/(?:abs|pdf|src|html)/(.+?)(?:\.pdf)?/?", urllib.parse.unquote(url.path))
        if not source or not match:
            raise ValueError("Enter an arXiv or Hexagon paper link.")
        ident = match.group(1)
    else:
        source, sep, ident = value.partition(":")
        if not sep:
            source, ident = "arxiv", value
        source = source.lower()
    if source == "arxiv":
        match = arxiv.ID_RE.fullmatch(ident)
        valid = match and (not match.group(2) or int(match.group(2)) > 0)
    elif source == "hexagon":
        valid = hexagon.VERSIONED_RE.fullmatch(ident)
    else:
        valid = False
    if not valid:
        raise ValueError("Enter an arXiv or Hexagon paper link.")
    return source, ident


def ref_key(value):
    source, ident = parse_ref(value)
    return f"{source}:{ident}"


def paper_url(value):
    source, ident = parse_ref(value)
    domain = "arxiv.org" if source == "arxiv" else "hexagonmath.org"
    return f"https://{domain}/abs/{ident}"


def check_url(value, request_id=None):
    params = {"paper": ref_key(value)}
    if request_id:
        params["request"] = request_id
    return SITE + "check.html?" + urllib.parse.urlencode(params)


def load(path=STORE):
    path = Path(path)
    return json.loads(path.read_text()) if path.exists() else {"schema": 1, "requests": {}}


def save(data, path=STORE):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    tmp = path.with_name(path.name + ".tmp")
    tmp.write_text(json.dumps(data, ensure_ascii=False, indent=1) + "\n")
    tmp.replace(path)


def days(data):
    """Make discovered request papers available to the usual catalogue and checks."""
    rows = {}
    for r in data.get("requests", {}).values():
        p = r.get("paper")
        if not p:
            continue
        key = discovery.key(p)
        old = rows.get(key)
        if old is None or r.get("started_at", "") >= old.get("started_at", ""):
            rows[key] = r
    return [{"date": r["started_at"][:10], "source": r["paper"]["source"], "papers": [r["paper"]]} for r in rows.values()]


def select_issue(issues, data, when):
    """The issue itself is a durable queue item; a scheduled worker recovers missed triggers."""
    records = data.get("requests", {})
    today = when.date().isoformat()
    accepted = [r for r in records.values() if r.get("issue") and r.get("started_at", "")[:10] == today]
    if len(accepted) >= MAX_PUBLIC_PER_DAY:
        return None
    for i in sorted(issues, key=lambda i: (i.get("created_at", ""), i.get("number", 0))):
        title = i.get("title", "")
        if not title.startswith(PREFIX) or i.get("pull_request") or i.get("state") != "open":
            continue
        actor = i.get("user") or {}
        if actor.get("type") == "Bot" or not actor.get("login"):
            continue
        try:
            paper = ref_key(title[len(PREFIX):])
        except ValueError:
            continue
        issue = i.get("number")
        if not isinstance(issue, int) or issue <= 0:
            continue
        request_id = f"issue-{issue}"
        old = records.get(request_id, {})
        if old.get("state") in TERMINAL:
            continue
        if old.get("attempts", 0) >= 2:
            # A crashed worker can be recovered once; a repeated crash gets a visible result.
            return {"id": request_id, "paper_ref": paper, "issue": issue,
                    "actor": actor["login"], "attempts": old["attempts"], "exhausted": True}
        if not old and sum(r.get("actor") == actor["login"] for r in accepted) >= MAX_PER_PERSON:
            continue
        return {"id": request_id, "paper_ref": paper, "issue": issue,
                "actor": actor["login"], "attempts": old.get("attempts", 0) + 1}
    return None


def github_issues(repository):
    # No user-controlled text is used as a command or a query expression.
    result = subprocess.run(["gh", "api", "--paginate", "--slurp",
                             f"repos/{repository}/issues?state=open&sort=created&direction=asc&per_page=100"],
                            check=True, capture_output=True, text=True, timeout=90)
    return [i for page in json.loads(result.stdout) for i in page]



def cached_paper(ref):
    source, ident = parse_ref(ref)
    match = arxiv.ID_RE.fullmatch(ident) if source == "arxiv" else re.fullmatch(r"(\d{4}\.\d{5})(?:v([1-9]\d*))?", ident)
    pid, version = match.group(1), match.group(2)
    known = [entry["paper"] for entry in discovery.load().get("papers", {}).values()]
    known.extend(p for day in days(load()) for p in day["papers"])
    if source == "arxiv":
        for path in Path("data/days").glob("*.json"):
            known.extend({**p, "source": "arxiv"} for p in json.loads(path.read_text())["papers"] if p["id"] == pid)
    else:
        known.extend(hexagon.load().get("papers", []))
    matches = [p for p in known if p.get("source", "arxiv") == source and p["id"] == pid
               and (not version or p.get("version", 1) == int(version))]
    if not matches:
        return None
    paper = max(matches, key=lambda p: p.get("version", 1)).copy()
    paper["source"] = source
    paper["signals"] = signals.compute(paper, {}, check_github=False)
    return paper

def fetch_paper(ref):
    source, ident = parse_ref(ref)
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
    paper = discovery.arxiv_paper(rows[0])
    paper["signals"] = signals.compute(paper, {}, check_github=False)
    return paper


def prepare(request, token=None, fetch=fetch_paper, inspect=discovery.discover_one):
    """Use the same deep discovery as the daily service, even for silent abstracts."""
    request = {**request, "started_at": leancheck.iso(leancheck.now()), "state": "checking",
               "run": request.get("run"), "projects": [], "archives": []}
    if request.get("exhausted"):
        request.update(state="lookup-error", message="The earlier check could not finish. Please request a new check.")
        return request
    try:
        paper = fetch(request["paper_ref"])
    except (OSError, ValueError, KeyError) as exc:
        print(f"Paper lookup did not finish: {exc}", flush=True)
        paper = cached_paper(request["paper_ref"])
        if not paper:
            request.update(state="lookup-error", message="We could not open this paper. Check the link and try again.")
            return request
        print("Using previously stored metadata for the requested paper version.", flush=True)
    request["paper"] = paper
    request["resolved_ref"] = discovery.key(paper)
    known = discovery.load().get("papers", {}).get(request["resolved_ref"], {})
    old_paper = known.get("paper", {})
    if not old_paper:
        old_paper = next((r["paper"] for r in reversed(list(load()["requests"].values())) if r.get("resolved_ref") == request["resolved_ref"] and r.get("paper")), {})
    # A previously located repository is useful even if a revised metadata response
    # temporarily omits its link. Inspect the repository tree again for this check.
    original_repos = {repo.lower() for repo in signals.preferred_repo_links(paper["signals"].get("code_links", []))}
    old_checks = {g["repo"].lower(): g for g in (old_paper.get("signals") or {}).get("github", []) if g.get("lean")}
    old_links = [g.get("discovery_url") or f'https://github.com/{g["repo"]}'
                 for g in (old_paper.get("signals") or {}).get("github", []) if g.get("lean")]
    paper["signals"]["code_links"] = list(dict.fromkeys([*paper["signals"].get("code_links", []), *old_links]))
    entry = {"paper": paper}
    if paper["source"] == "hexagon":
        entry["detail_checked_at"] = leancheck.iso(leancheck.now())
    warning = []

    def search(p, auth):
        try:
            return discovery.github_matches(p, auth)
        except (OSError, ValueError, KeyError) as exc:
            print(f"Repository search unavailable: {exc}", flush=True)
            warning.append("GitHub search was unavailable.")
            return []
    try:
        inspect(entry, {}, {r.lower(): r for r in leancheck.load("data/lean.json")}, token,
                search=search, search_unmentioned=True)
    except (OSError, ValueError, KeyError) as exc:
        print(f"Discovery interrupted: {exc}", flush=True)
        warning.append("Part of the discovery step was unavailable.")
    if not entry.get("source_scanned"):
        warning.append("The paper source or PDF could not be inspected.")
    checks = paper["signals"].get("github", [])
    for g in checks:
        previous = old_checks.get(g["repo"].lower())
        if previous and g["repo"].lower() not in original_repos and g.get("discovery") == "paper metadata":
            g["discovery"] = previous.get("discovery", "previous paper check")
    if any(g.get("status") == "error" or g.get("lean") is None for g in checks):
        warning.append("Some repositories could not be inspected.")
    all_jobs = leancheck.plan([{"date": request["started_at"][:10], "papers": [paper]}], {}, limit=None)
    request["projects"] = all_jobs[:MAX_PROJECTS]
    artifact = paper.get("source_artifact")
    if artifact and artifacts.project_path(artifact) is not None:
        request["archives"] = [{"id": artifacts.paper_id(paper), "path": artifacts.project_path(artifact)}]
    if len(all_jobs) > MAX_PROJECTS:
        warning.append("More projects were found and will be checked by the daily queue.")
    request["warnings"] = list(dict.fromkeys(warning))
    if not request["projects"] and not request["archives"]:
        if warning:
            request.update(state="incomplete", message="We could not finish looking for Lean code. You can try again.")
        elif artifact:
            request.update(state="no-code", message="We found Lean files, but no buildable project in the source archive.")
        else:
            request.update(state="no-code", message="We looked for public Lean code and could not find a buildable project.")
    return request


def start(request, path=STORE):
    data = load(path)
    # In a publish retry, replay the same planned request rather than duplicating it.
    old = data["requests"].get(request["id"])
    if not old or old.get("run") != request.get("run") or old.get("state") not in TERMINAL:
        data["requests"][request["id"]] = request
        save(data, path)


def publish(request, repo_folder, archive_folder, path=STORE, lean_path="data/lean.json", history_path="data/lean-history.json", archive_path="data/source-builds.json"):
    """Publish only results for planned projects, with links to exact observations."""
    projects = request["projects"]
    if projects:
        leancheck.record(repo_folder, lean_path, request["run"], {j["repo"] for j in projects},
                         history=history_path, expected_revisions={j["repo"]: j.get("revision") for j in projects})
    if request["archives"]:
        artifacts.record(archive_folder, archive_path, request["archives"], request["run"])
    observations = []
    updated = leancheck.load(lean_path)
    for job in projects:
        repo = job["repo"]
        result = updated[repo]
        receipt, _ = leancheck.evidence_record(repo, result)
        observations.append({"name": repo, "status": result["status"], "label": leancheck.label(result),
                             "detail": result.get("detail"), "report": f"lean/{repo}.html", "badge": f"lean/{repo}.svg", "receipt": receipt})
    archive_results = leancheck.load(archive_path)
    for job in request["archives"]:
        ident = job["id"]
        result = archive_results[ident][-1]
        receipt, _ = artifacts.receipt(ident, result)
        report = artifacts.report_path(ident)
        observations.append({"name": f"{artifacts.source_name(ident)} source files", "status": result["status"],
                             "label": leancheck.label(result), "detail": result.get("detail"), "report": report,
                             "badge": report.removesuffix(".html") + ".svg", "receipt": receipt})
    if observations:
        request.update(state="complete", observations=observations, message="Your checks are finished.")
    request["finished_at"] = leancheck.iso(leancheck.now())
    data = load(path)
    data["requests"][request["id"]] = request
    save(data, path)
    return request


def public_data(data):
    """Expose the check lifecycle without exposing requester details."""
    records, latest = {}, {}
    for r in sorted(data.get("requests", {}).values(), key=lambda r: r.get("started_at", "")):
        p = r.get("paper") or {}
        public = {k: r[k] for k in ("id", "paper_ref", "resolved_ref", "state", "started_at", "finished_at", "message", "warnings", "observations", "run", "issue") if k in r}
        public.update(title=p.get("title"), paper_url=p.get("links", {}).get("abs") or paper_url(r["paper_ref"]),
                      project_count=len(r.get("projects", [])) + len(r.get("archives", [])))
        records[r["id"]] = public
        latest[r["paper_ref"]] = r["id"]
        if r.get("resolved_ref"):
            latest[r["resolved_ref"]] = r["id"]
    return {"latest": latest, "requests": records}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    plan = sub.add_parser("plan")
    plan.add_argument("--paper", default="")
    plan.add_argument("--out", default="request-plan.json")
    plan.add_argument("--repository", required=True)
    plan.add_argument("--run-id", required=True)
    plan.add_argument("--run-url", required=True)
    st = sub.add_parser("start")
    st.add_argument("--plan", required=True)
    pub = sub.add_parser("publish")
    pub.add_argument("--plan", required=True)
    pub.add_argument("--repo-results", required=True)
    pub.add_argument("--archive-results", required=True)
    notify = sub.add_parser("notify")
    notify.add_argument("--plan", required=True)
    args = parser.parse_args()
    if args.command == "plan":
        if args.paper:
            request = {"id": f"manual-{args.run_id}", "paper_ref": ref_key(args.paper), "attempts": 1}
        else:
            request = select_issue(github_issues(args.repository), load(), leancheck.now())
        from .__main__ import set_output
        set_output("active", "true" if request else "false")
        if not request:
            return
        request["run"] = args.run_url
        prepared = prepare(request, os.environ.get("GITHUB_TOKEN"))
        Path(args.out).write_text(json.dumps(prepared, ensure_ascii=False, indent=1) + "\n")
        set_output("repo_matrix", json.dumps({"include": prepared["projects"]}))
        set_output("repo_count", len(prepared["projects"]))
        set_output("archive_matrix", json.dumps({"include": prepared["archives"]}))
        set_output("archive_count", len(prepared["archives"]))
        return
    request = json.loads(Path(args.plan).read_text())
    if args.command == "start":
        start(request)
    elif args.command == "publish":
        publish(request, args.repo_results, args.archive_results)
    elif request.get("issue"):
        current = load()["requests"].get(request["id"], request)
        issue = str(request["issue"])
        url = check_url(request["paper_ref"], request["id"])
        lines = [current.get("message", "Your check is ready."), "", f"[View your Paperlane check]({url})", ""]
        lines.extend(f'- {r["name"]}: {r["label"]}' for r in current.get("observations", []))
        subprocess.run(["gh", "issue", "comment", issue, "--body", "\n".join(lines)], check=True)
        subprocess.run(["gh", "issue", "close", issue], check=True)


if __name__ == "__main__":
    main()
