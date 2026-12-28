"""Command line for source ingestion, Lean discovery, independent builds and publication."""

import argparse
import json
import os
import re
import sys
import time
import urllib.error
import urllib.request
from datetime import datetime, timezone
from pathlib import Path

from . import USER_AGENT, arxiv, artifacts, discovery, hexagon, leancheck, licenses, paper_requests, render, signals


def load_days(data):
    files = sorted(Path(data).glob("*.json"), reverse=True)
    return [json.loads(f.read_text()) for f in files]


def set_output(name, value):
    path = os.environ.get("GITHUB_OUTPUT")
    if path:
        with open(path, "a") as f:
            f.write(f"{name}={value}\n")


WAIT_STEP = 15 * 60


def stored_ids(path):
    if not path.exists():
        return None
    day = json.loads(path.read_text())
    return day.get("announcement_ids", [p["id"] for p in day["papers"]])


def cmd_fetch(args):
    data = Path(args.data)
    if args.api_date:
        day = arxiv.fetch_api_day(args.api_date)
    else:
        # The backup runs read the feed again. When the night is already stored there is
        # no need to ask the arXiv API about every paper a second time.
        when, items = arxiv.read_rss()
        # arXiv sometimes publishes the feed hours late. On a weekday, keep checking until
        # --wait minutes have passed instead of giving up on the day.
        deadline = time.time() + args.wait * 60
        while not items and datetime.now(timezone.utc).weekday() < 5 and time.time() + WAIT_STEP <= deadline:
            print(f"The feed is empty. Checking again in {WAIT_STEP // 60} minutes.", flush=True)
            time.sleep(WAIT_STEP)
            when, items = arxiv.read_rss()
        if items and not args.force and stored_ids(data / f"{when}.json") == [i["id"] for i in items]:
            print(f"{when} is already stored with the same papers.")
            set_output("changed", "false")
            return
        day = arxiv.fetch_rss_day((when, items))
    if day is None:
        print("No announcement tonight. Leaving the previous day up.")
        set_output("changed", "false")
        return
    data.mkdir(parents=True, exist_ok=True)
    path = data / f"{day['date']}.json"
    if not args.force and stored_ids(path) == [p["id"] for p in day["papers"]]:
        print(f"{day['date']} is already stored with the same papers.")
        set_output("changed", "false")
        return
    day["fetched_at"] = datetime.now(timezone.utc).replace(microsecond=0).isoformat().replace("+00:00", "Z")
    signals.add_signals(day, check_github=not args.no_github)
    day = signals.compact_announcement({"schema": 1, **day})
    path.write_text(json.dumps(day, ensure_ascii=False, indent=1) + "\n")
    print(f"Wrote {path} with {len(day['papers'])} Lean discovery candidates from {len(day['announcement_ids'])} announcement entries")
    set_output("changed", "true")
    set_output("date", day["date"])


def cmd_hexagon_fetch(args):
    changed = hexagon.fetch(args.hexagon, initial_days=args.days, ids=args.id, check_github=not args.no_github,
                            token=os.environ.get("GITHUB_TOKEN"), results=leancheck.load(args.lean))
    print(f"Hexagon: {len(hexagon.load(args.hexagon)['papers'])} stored works")
    set_output("changed", "true" if changed else "false")


def cmd_discover(args):
    discovery.refresh(args.discovery, load_days(args.data), hexagon.load(args.hexagon), leancheck.load(args.lean),
                      token=os.environ.get("GITHUB_TOKEN"), limit=args.limit, arxiv_id=args.arxiv_id,
                      hexagon_id=args.hexagon_id, scan=not args.no_scan, source_limit=args.source_limit,
                      hexagon_only=args.hexagon_only)


def cmd_artifact_plan(args):
    catalogue = discovery.load(args.discovery)
    for day in paper_requests.days(paper_requests.load()):
        for p in day["papers"]:
            discovery.add_candidate(catalogue, p, day["date"], requested=True)
    jobs = artifacts.plan(catalogue, leancheck.load(args.artifacts), force=args.id)
    print(f"{len(jobs)} source archive projects to build: " + ", ".join(j["id"] for j in jobs))
    set_output("matrix", json.dumps({"include": jobs}))
    set_output("count", len(jobs))


def cmd_artifact_run(args):
    artifacts.run(args.id, args.path, args.out, args.minutes)


def cmd_artifact_record(args):
    count = artifacts.record(args.folder, args.artifacts, json.loads(args.expect)["include"], args.run_url)
    print(f"Stored {count} source build observations")


def cmd_build(args):
    days = load_days(args.data)
    lean = leancheck.load(args.lean)
    leancheck.annotate(days, lean)
    # GitHub reports a custom domain as http:// until HTTPS is enforced for the project, but the site is served over HTTPS.
    base = re.sub(r"^http://(?!localhost\b|127\.0\.0\.1\b)", "https://", args.base_url)
    render.build(days, args.out, base, goatcounter=args.goatcounter, lean=lean,
                 licences=licenses.load(args.licenses), history=leancheck.load(args.history), hex_data=hexagon.load(args.hexagon), discovered=discovery.days(discovery.load(args.discovery)), source_builds=leancheck.load(args.artifacts), requested=paper_requests.load())


def cmd_lean_plan(args):
    stored = load_days(args.data)
    registered = leancheck.registered()
    discovered = discovery.days(discovery.load(args.discovery)) + paper_requests.days(paper_requests.load())
    all_days = sorted(stored + registered + [d for d in discovered if d["source"] == "arxiv"], key=lambda d: d["date"], reverse=True)
    days = [d for d in all_days if d["date"] == args.date] if args.date else all_days
    hex_days = sorted(hexagon.days(hexagon.load(args.hexagon)) + [d for d in discovered if d["source"] == "hexagon"], key=lambda d: d["date"], reverse=True)
    force = {r for r in (args.force or "").split(",") if r}
    results = leancheck.load(args.lean)
    leancheck.canonicalize(all_days + hex_days, results)
    if args.revision and (len(force) != 1 or not leancheck.COMMIT_RE.fullmatch(args.revision)):
        sys.exit("--revision requires one --force owner/repo and a full 40-character Git SHA")
    if force:
        candidates = {j["repo"]: j for j in leancheck.plan(all_days + hex_days, {}, limit=None)}
        jobs = []
        for repo in sorted(force):
            if repo not in results and repo not in candidates:
                sys.exit(f"The forced repository {repo} is not listed in Paperlane")
            prior = results.get(repo, {})
            path = prior.get("path") or candidates.get(repo, {}).get("path", "")
            # A rediscovered project may have moved to the repository root.
            if repo in candidates and prior.get("detail", "").startswith(("no lean-toolchain", "no lakefile")):
                path = candidates[repo]["path"]
            job = {"repo": repo, "path": path}
            revision = args.revision or candidates.get(repo, {}).get("revision") or prior.get("requested_commit")
            if revision:
                job["revision"] = revision
                job["path"] = leancheck.proof_directory(repo, revision, path)
            jobs.append(job)
        if len(jobs) > leancheck.MAX_PER_RUN:
            sys.exit(f"A forced run supports up to {leancheck.MAX_PER_RUN} repositories")
        repairs = [j for j in jobs if not j.get("revision") and
                   results.get(j["repo"], {}).get("detail", "").startswith(("no lean-toolchain", "no lakefile"))]
        if repairs and args.updates:
            token = os.environ.get("GITHUB_TOKEN")
            leancheck.refresh_layouts(repairs, results, leancheck.heads([j["repo"] for j in repairs], token), token)
    elif args.long:
        jobs = leancheck.plan_long(all_days + hex_days, results)
    else:
        if args.date:
            jobs = leancheck.plan(days, results)
        else:
            # Reserve work for updated repositories and both source backlogs.
            jobs = []
            if args.updates:
                # A paper-specific commit must not be replaced by unrelated branch HEAD.
                pinned = {g["repo"] for day in days + hex_days for p in day["papers"]
                          for g in (p.get("signals") or {}).get("github", []) if g.get("linked_revision")}
                candidates = leancheck.head_candidates(results, skip=pinned)
                head = leancheck.heads(candidates, os.environ.get("GITHUB_TOKEN"))
                jobs += leancheck.plan_updates(results, head)
                jobs += leancheck.plan_evidence(results, skip={j["repo"] for j in jobs})
            room = leancheck.MAX_PER_RUN - len(jobs)
            arxiv_limit = room // 4 if args.hexagon_feed else (room + 1) // 2
            jobs += leancheck.plan_hexagon(days, results, skip={j["repo"] for j in jobs}, limit=arxiv_limit)
            jobs += leancheck.plan_hexagon(hex_days, results, skip={j["repo"] for j in jobs}, limit=leancheck.MAX_PER_RUN - len(jobs))
            jobs += leancheck.plan_hexagon(days, results, skip={j["repo"] for j in jobs}, limit=leancheck.MAX_PER_RUN - len(jobs))
            if args.updates:
                leancheck.refresh_layouts(jobs, results, head, os.environ.get("GITHUB_TOKEN"))
    print(f"{len(jobs)} Lean projects to build: " + ", ".join(j["repo"] for j in jobs))
    set_output("matrix", json.dumps({"include": jobs}))
    set_output("count", len(jobs))


def cmd_lean_run(args):
    leancheck.run(args.repo, args.path, args.out, args.minutes, revision=args.revision)


def cmd_lean_record(args):
    planned = json.loads(args.expect)["include"] if args.expect else None
    expect = {j["repo"] for j in planned} if planned is not None else None
    revisions = {j["repo"]: j.get("revision") for j in planned} if planned is not None else None
    paths = {j["repo"]: j["path"] for j in planned} if planned is not None else None
    n = leancheck.record(args.folder, args.lean, args.run_url, expect, keep_missing=args.keep_missing,
                         history=args.history, expected_revisions=revisions, expected_paths=paths)
    print(f"Stored {n} Lean build results in {args.lean}")
    set_output("changed", "true" if n else "false")


def cmd_licenses(args):
    repos = set(leancheck.load(args.lean))
    n = licenses.refresh(repos, args.licenses, os.environ.get("GITHUB_TOKEN"))
    print(f"Licences: {n} new or changed for {len(repos)} repositories")
    set_output("changed", "true" if n else "false")


def live_date(site):
    """The date of the issue the live site is serving, or None when it cannot be read."""
    url = f"{site.rstrip('/')}/latest.json?t={int(time.time())}"
    try:
        with urllib.request.urlopen(urllib.request.Request(url, headers={"User-Agent": USER_AGENT}), timeout=60) as r:
            return json.load(r).get("date")
    except (urllib.error.URLError, TimeoutError, ValueError) as e:
        print(f"Could not read {url}: {e}")
        return None


def arxiv_published_nothing():
    """True when arXiv's feed is readable and has no entries (a holiday or a stalled announcement).

    A feed that cannot be read counts as "published something", so a real outage on our side still fails.
    """
    try:
        _, items = arxiv.read_rss()
    except (urllib.error.URLError, TimeoutError, ValueError) as e:
        print(f"Could not read the arXiv feed: {e}")
        return False
    return not items


def cmd_check(args):
    """Compare the newest stored day with the live site.

    Sets `stale=true` when the site is behind the stored data, so a backup run can
    deploy again after a failed deploy. With --final it also fails when a weekday
    ends with no issue for that day, which makes GitHub email the repository owner.
    """
    files = sorted(Path(args.data).glob("*.json"))
    newest = files[-1].stem if files else None
    live = live_date(args.site)
    print(f"Newest stored day {newest}, live site shows {live}")
    set_output("stale", "true" if live != newest else "false")
    if not args.final:
        return
    today = datetime.now(timezone.utc).date()
    problems = []
    if today.weekday() < 5:
        if newest != today.isoformat() and arxiv_published_nothing():
            # A holiday or an arXiv outage. There is nothing to store, so this is not a failure.
            print(f"::notice title=No arXiv announcement::arXiv's feed is empty on {today}, so no issue is expected.")
            return
        if newest != today.isoformat():
            problems.append(f"No issue was stored for {today}. arXiv's feed has papers, but every run today failed to fetch them.")
        elif live != newest:
            problems.append(f"The issue for {today} is stored but the live site still shows {live}. The deploy failed.")
    elif live != newest:
        problems.append(f"The live site shows {live} but the newest stored day is {newest}. The deploy failed.")
    summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if not problems:
        print("All good.")
        if summary:
            Path(summary).write_text(f"Paperlane is up to date. The live site shows {live}.\n")
        return
    for msg in problems:
        print(f"::error title=Paperlane missed an issue::{msg}")
    if summary:
        Path(summary).write_text("## Paperlane missed an issue\n\n" + "\n\n".join(problems) +
                                 "\n\nRe-run the Daily feed workflow by hand once arXiv is reachable.\n")
    sys.exit(1)


def main():
    ap = argparse.ArgumentParser(prog="paperlane")
    ap.add_argument("--data", default="data/days", help="folder of stored days (default data/days)")
    sub = ap.add_subparsers(dest="cmd", required=True)
    f = sub.add_parser("fetch", help="fetch tonight's announcement and store it")
    f.add_argument("--api-date", help="backfill YYYY-MM-DD from the API by submission time instead of RSS")
    f.add_argument("--no-github", action="store_true", help="skip the Lean checks on GitHub repositories")
    f.add_argument("--force", action="store_true", help="rewrite the day even if it is already stored")
    f.add_argument("--wait", type=int, default=0, help="on a weekday, keep checking an empty feed for up to this many minutes")
    h = sub.add_parser("hexagon-fetch", help="fetch recent Hexagon works through its public API")
    h.add_argument("--hexagon", default=str(hexagon.STORE), help="stored Hexagon works")
    h.add_argument("--lean", default="data/lean.json", help="existing Lean build results")
    h.add_argument("--days", type=int, help="scan this many days back instead of the incremental window")
    h.add_argument("--id", action="append", default=[], help="fetch and retain a specific Hexagon identifier; repeatable")
    h.add_argument("--no-github", action="store_true", help="skip network repository checks")
    ds = sub.add_parser("discover", help="discover Lean code in paper sources and historical catalogues")
    ds.add_argument("--discovery", default=str(discovery.STORE))
    ds.add_argument("--hexagon", default=str(hexagon.STORE))
    ds.add_argument("--lean", default="data/lean.json")
    ds.add_argument("--limit", type=int, default=20)
    ds.add_argument("--source-limit", type=int, default=0, help="manuscripts to scan for previously unmentioned Lean code")
    ds.add_argument("--hexagon-only", action="store_true", help="run only the additional Hexagon discovery sweep")
    ds.add_argument("--arxiv-id", action="append", default=[])
    ds.add_argument("--hexagon-id", action="append", default=[])
    ds.add_argument("--no-scan", action="store_true", help="skip historical and recent metadata searches")
    b = sub.add_parser("build", help="render the site from stored days")
    b.add_argument("--out", default="_site")
    b.add_argument("--base-url", default=os.environ.get("PAPERLANE_BASE_URL", "http://localhost:8000"))
    b.add_argument("--goatcounter", default=os.environ.get("PAPERLANE_GOATCOUNTER"), help="GoatCounter site code for visitor counts")
    b.add_argument("--lean", default="data/lean.json", help="stored Lean build results")
    b.add_argument("--licenses", default="data/licenses.json", help="stored code licences of the Lean repositories")
    b.add_argument("--history", default="data/lean-history.json", help="every Lean check, oldest first")
    b.add_argument("--discovery", default=str(discovery.STORE))
    b.add_argument("--artifacts", default=str(artifacts.STORE))
    b.add_argument("--hexagon", default=str(hexagon.STORE), help="stored Hexagon works")
    ap_plan = sub.add_parser("artifact-plan", help="plan checks of public Lake source archives")
    ap_plan.add_argument("--discovery", default=str(discovery.STORE))
    ap_plan.add_argument("--artifacts", default=str(artifacts.STORE))
    ap_plan.add_argument("--id", help="force an exact arXiv or Hexagon version")
    ap_run = sub.add_parser("artifact-run", help="build one versioned source archive")
    ap_run.add_argument("--id", required=True)
    ap_run.add_argument("--path", required=True)
    ap_run.add_argument("--out", required=True)
    ap_run.add_argument("--minutes", type=int, default=90)
    ap_record = sub.add_parser("artifact-record", help="publish planned archive build observations")
    ap_record.add_argument("--folder", required=True)
    ap_record.add_argument("--expect", required=True)
    ap_record.add_argument("--run-url")
    ap_record.add_argument("--artifacts", default=str(artifacts.STORE))
    li = sub.add_parser("licenses", help="look up the code licence of every checked Lean repository on GitHub")
    li.add_argument("--lean", default="data/lean.json")
    li.add_argument("--licenses", default="data/licenses.json")
    lp = sub.add_parser("lean-plan", help="list the Lean projects that need a build check")
    lp.add_argument("--date", help="only this day")
    lp.add_argument("--days", type=int, default=1, help="the newest N days (default 1)")
    lp.add_argument("--force", help="comma-separated repositories to check again")
    lp.add_argument("--revision", help="full commit SHA for a single forced repository")
    lp.add_argument("--lean", default="data/lean.json")
    lp.add_argument("--discovery", default=str(discovery.STORE))
    lp.add_argument("--hexagon", default=str(hexagon.STORE), help="stored Hexagon works")
    lp.add_argument("--hexagon-feed", action="store_true", help="reserve a larger Hexagon intake for its own feed run")
    lp.add_argument("--long", action="store_true", help="list the new builds that ran out of time, for the longer second run")
    lp.add_argument("--updates", action="store_true", help="also list checked projects with a new commit (needs the GitHub API)")
    lr = sub.add_parser("lean-run", help="clone and build one Lean project (runs the authors' code)")
    lr.add_argument("--repo", required=True)
    lr.add_argument("--path", default="")
    lr.add_argument("--out", required=True)
    lr.add_argument("--minutes", type=int, default=60)
    lr.add_argument("--revision", help="full commit SHA to check rather than the branch head")
    lc = sub.add_parser("lean-record", help="store the results of lean-run")
    lc.add_argument("--folder", required=True)
    lc.add_argument("--lean", default="data/lean.json")
    lc.add_argument("--run-url")
    lc.add_argument("--history", default="data/lean-history.json", help="every check of every project, oldest first")
    lc.add_argument("--keep-missing", action="store_true", help="keep the stored result when a build left none (the longer second run)")
    lc.add_argument("--expect", help="the plan's matrix JSON; results for other repositories are dropped")
    c = sub.add_parser("check", help="compare the newest stored day with the live site")
    c.add_argument("--site", required=True, help="the live site's base URL")
    c.add_argument("--final", action="store_true", help="fail when today's issue is missing (the last run of the day)")
    args = ap.parse_args()
    {"fetch": cmd_fetch, "hexagon-fetch": cmd_hexagon_fetch, "discover": cmd_discover, "build": cmd_build, "check": cmd_check, "lean-plan": cmd_lean_plan, "lean-run": cmd_lean_run,
     "lean-record": cmd_lean_record, "artifact-plan": cmd_artifact_plan, "artifact-run": cmd_artifact_run, "artifact-record": cmd_artifact_record, "licenses": cmd_licenses}[args.cmd](args)


if __name__ == "__main__":
    main()
