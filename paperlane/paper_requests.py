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
import tempfile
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
TICKET_RE = re.compile(r"[0-9a-f-]{36}")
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
        if not match and source == "hexagon":
            # Authors also share the short URL without an /abs/ prefix.
            match = re.fullmatch(r"/([^/]+)/?", urllib.parse.unquote(url.path))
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
    return discovery.fetch_version(source, ident)


def prepare(request, token=None, fetch=fetch_paper, inspect=discovery.discover_one, on_paper=None):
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
    if on_paper:
        on_paper(paper)
    known = discovery.load().get("papers", {}).get(request["resolved_ref"], {})
    old_paper = known.get("paper", {})
    if not old_paper:
        old_paper = next((r["paper"] for r in reversed(list(load()["requests"].values())) if r.get("resolved_ref") == request["resolved_ref"] and r.get("paper")), {})
    # A previously located repository is useful even if a revised metadata response
    # temporarily omits its link. Inspect the repository tree again for this check.
    original_repos = {repo.lower() for repo in signals.preferred_repo_links(paper["signals"].get("code_links", []))}
    old_checks = {g["repo"].lower(): g for g in (old_paper.get("signals") or {}).get("github", []) if g.get("lean")}
    old_links = [g.get("discovery_url") or f'https://github.com/{g["repo"]}'
                 for g in (old_paper.get("signals") or {}).get("github", []) if g.get("lean") and g.get("discovery") != "paper source or PDF"]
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
    if entry.get("source_scanned"):
        found = {g["repo"].lower() for g in checks}
        rejected = {repo for repo, g in old_checks.items() if g.get("discovery") == "paper source or PDF" and repo not in found}
        rejected.update((old_paper.get("signals") or {}).get("excluded_github", []))
        if rejected:
            paper["signals"]["excluded_github"] = sorted(rejected - found)
    for g in checks:
        previous = old_checks.get(g["repo"].lower())
        if previous and g["repo"].lower() not in original_repos and g.get("discovery") == "paper metadata":
            g["discovery"] = previous.get("discovery", "previous paper check")
    if any(g.get("status") == "error" or g.get("lean") is None for g in checks):
        warning.append("Some repositories could not be inspected.")
    if any(g.get("lean") and leancheck.linked_project(g) is None for g in checks):
        warning.append("A cited GitHub revision or project directory could not be verified.")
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
                         history=history_path, expected_revisions={j["repo"]: j.get("revision") for j in projects},
                         expected_paths={j["repo"]: j["path"] for j in projects})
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


def one_off(request, repo_folder, archive_folder, output):
    """Produce a temporary result without modifying the shared catalogue or build history."""
    with tempfile.TemporaryDirectory() as temp:
        directory = Path(temp)
        result = publish(dict(request), repo_folder, archive_folder, directory / "requests.json",
                         directory / "lean.json", directory / "history.json", directory / "archives.json")
        repos = leancheck.load(directory / "lean.json")
        archives = leancheck.load(directory / "archives.json")
        paper = result.get("paper") or {}
        observations = []
        for job in result["projects"]:
            name = job["repo"]
            record = repos[name]
            directory = job["path"]
            revision = record.get("commit") or job.get("revision")
            code_url = f"https://github.com/{name}"
            if revision:
                code_url += f"/tree/{revision}" + ("/" + urllib.parse.quote(directory, safe="/") if directory else "")
            observations.append({"name": name, "code_url": code_url, "project_path": directory,
                                 "status": record["status"], "label": leancheck.label(record),
                                 "detail": record.get("detail"), "checked_at": record.get("checked_at"),
                                 "commit": record.get("commit"), "toolchain": record.get("toolchain"),
                                 "sorries": record.get("sorries"), "theorems": record.get("theorems"),
                                 "custom_build": record.get("custom_build"), "build_targets": record.get("build_targets"), "build_errors": record.get("build_errors")})
        for job in result["archives"]:
            record = archives[job["id"]][-1]
            observations.append({"name": f"{artifacts.source_name(job['id'])} source files", "code_url": record.get("source_url"),
                                 "status": record["status"], "label": leancheck.label(record),
                                 "detail": record.get("detail"), "checked_at": record.get("checked_at"),
                                 "toolchain": record.get("toolchain"), "sorries": record.get("sorries"),
                                 "theorems": record.get("theorems"), "sha256": record.get("archive_sha256"), "build_errors": record.get("build_errors")})
        response = {"id": result["id"], "paper_ref": result["paper_ref"], "title": paper.get("title"),
                    "paper_url": paper.get("links", {}).get("abs") or paper_url(result["paper_ref"]),
                    "state": result["state"], "message": result.get("message"), "warnings": result.get("warnings", []),
                    "finished_at": result["finished_at"], "run": result.get("run"), "observations": observations}
        Path(output).write_text(json.dumps(response, ensure_ascii=False, indent=1) + "\n")
    return response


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


def web_request(value):
    payload = json.loads(value)
    ticket, claim = payload.get("id"), payload.get("claim")
    if not isinstance(ticket, str) or not isinstance(claim, str) or not TICKET_RE.fullmatch(ticket) or not TICKET_RE.fullmatch(claim):
        raise ValueError("Invalid one-off check ticket")
    return {"id": f"web-{ticket}", "ticket": ticket, "claim": claim,
            "paper_ref": ref_key(payload["paper_ref"]), "attempts": payload.get("attempts", 1)}


def post_web(request, action, fields):
    endpoint = os.environ.get("PAPERLANE_REQUEST_API", "").rstrip("/")
    secret = os.environ.get("PAPERLANE_REQUEST_WORKER_SECRET")
    if not endpoint.startswith("https://") or not secret:
        raise ValueError("One-off request service is not configured")
    payload = {"id": request["ticket"], "claim": request["claim"], **fields}
    # The hosted service accepts normal HTTPS clients. Use curl as in the
    # queue poller; keep the authorization header off the process arguments.
    with tempfile.NamedTemporaryFile(mode="w", encoding="utf-8", suffix=".json") as body:
        json.dump(payload, body, ensure_ascii=False)
        body.flush()
        config = 'header = "Authorization: Bearer ' + secret + '"\nheader = "Content-Type: application/json"\n'
        reply = subprocess.run(["curl", "--fail-with-body", "--silent", "--show-error", "--max-time", "30",
                                "--config", "-", "--data-binary", "@" + body.name, endpoint + "/api/worker/" + action],
                               input=config, capture_output=True, text=True, timeout=40)
    if reply.returncode or not json.loads(reply.stdout).get("ok"):
        raise ValueError(f"Could not update the one-off check (curl exit {reply.returncode})")


def finish_web(request, result):
    post_web(request, "finish", {"result": result})


def paper_metadata_web(request, paper):
    title = paper.get("title")
    if not isinstance(title, str) or not title.strip():
        return
    try:
        post_web(request, "metadata", {"title": title[:1200]})
    except (OSError, ValueError, subprocess.TimeoutExpired):
        print("The live paper title could not be delivered; continuing the check.", flush=True)



def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    plan = sub.add_parser("plan")
    plan.add_argument("--paper", default="")
    plan.add_argument("--web-request", default="")
    plan.add_argument("--mode", choices=("public", "one-off"), default="public")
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
    private = sub.add_parser("one-off")
    private.add_argument("--plan", required=True)
    private.add_argument("--repo-results", required=True)
    private.add_argument("--archive-results", required=True)
    private.add_argument("--out", default="check-result.json")
    finish = sub.add_parser("finish-web")
    finish.add_argument("--plan", required=True)
    finish.add_argument("--result", required=True)
    notify = sub.add_parser("notify")
    notify.add_argument("--plan", required=True)
    args = parser.parse_args()
    if args.command == "plan":
        if args.web_request:
            request = web_request(args.web_request)
        elif args.paper:
            request = {"id": f"manual-{args.run_id}", "paper_ref": ref_key(args.paper), "attempts": 1}
        else:
            request = select_issue(github_issues(args.repository), load(), leancheck.now())
        from .__main__ import set_output
        set_output("active", "true" if request else "false")
        set_output("web_request", "true" if args.web_request else "false")
        set_output("one_off", "true" if args.web_request or args.mode == "one-off" else "false")
        if not request:
            return
        request["run"] = args.run_url
        prepared = prepare(request, os.environ.get("GITHUB_TOKEN"), on_paper=(lambda paper: paper_metadata_web(request, paper)) if args.web_request else None)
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
    elif args.command == "one-off":
        one_off(request, args.repo_results, args.archive_results, args.out)
    elif args.command == "finish-web":
        finish_web(request, json.loads(Path(args.result).read_text()))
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
