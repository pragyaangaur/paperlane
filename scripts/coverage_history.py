"""Recompute end-of-day catalogue coverage from first-parent Git snapshots.

Run from the repository root with python -m scripts.coverage_history START END.
Only JSON is read from the old tree. All days use the current matching rules.
"""
import argparse
from collections import Counter
from datetime import date, datetime, timedelta, timezone
import io
import os
import json
from pathlib import Path
import subprocess
import tarfile

from paperlane import artifacts, discovery, hexagon, leancheck, paper_requests, render, projects


def snapshot(revision):
    paths = ["lean.json", "registered.json", "hexagon.json", "discovery.json",
             "source-builds.json", "paper-requests.json", "project-links.json", "scoped/"]
    raw = subprocess.check_output(["git", "archive", revision, "data/days"] +
                                  [f":(glob)data/{name}*" for name in paths
                                   if subprocess.run(["git", "cat-file", "-e", f"{revision}:data/{name}"],
                                                     stderr=subprocess.DEVNULL).returncode == 0])
    with tarfile.open(fileobj=io.BytesIO(raw)) as archive:
        files = {m.name[5:]: json.load(archive.extractfile(m)) for m in archive
                 if m.isfile() and m.name.endswith(".json")}
    return files


def stats(files):
    results = files["lean.json"]
    archives = files.get("source-builds.json", {})
    days = [files[k] for k in sorted(files, reverse=True) if k.startswith("days/")]
    if files.get("registered.json", {}).get("papers"):
        days.append(files["registered.json"])
    extra = discovery.days(files.get("discovery.json", {})) + paper_requests.days(files.get("paper-requests.json", {}))
    days += [day for day in extra if day["source"] == "arxiv"]
    days += hexagon.days(files.get("hexagon.json", {}))
    days += [day for day in extra if day["source"] == "hexagon"]
    leancheck.canonicalize(days, results)
    projects.attach(days, results, {}, files.get("project-links.json", {}),
                    lambda name: files.get("scoped/" + name, {}))
    counts = Counter()
    for p, _ in render.catalogue_papers(days):
        outcomes = [leancheck.linked_result(g, results) for g in p["signals"]["github"]]
        if p.get("source_artifact"):
            outcomes += archives.get(artifacts.paper_id(p), [])[-1:]
        counts["listed"] += 1
        counts["checked"] += int(any(outcomes))
        counts["clean"] += int(any(r and r["status"] == "builds" for r in outcomes))
    return dict(counts)


def latest_revision(day):
    until = f"{day}T23:59:59Z"
    shallow = subprocess.check_output(["git", "rev-parse", "--is-shallow-repository"], text=True).strip()
    if shallow == "true":
        project = os.environ["GITHUB_REPOSITORY"]
        revision = subprocess.check_output(["gh", "api", f"repos/{project}/commits?sha=main&until={until}&per_page=1",
                                            "--jq", ".[0].sha"], text=True).strip()
        if len(revision) != 40 or not all(c in "0123456789abcdef" for c in revision):
            raise ValueError("No historical revision")
        subprocess.run(["git", "fetch", "--depth=1", "--no-tags", "origin", revision], check=True)
        return revision
    return subprocess.check_output(["git", "rev-list", "--first-parent", "-1", f"--before={until}", "HEAD"],
                                   text=True).strip()


def collect(start, end, output, missing_only=False):
    records = json.loads(output.read_text()) if output.exists() else {}
    while start <= end:
        if missing_only and start.isoformat() in records:
            start += timedelta(days=1)
            continue
        revision = latest_revision(start)
        row = stats(snapshot(revision))
        records[start.isoformat()] = dict(revision=revision, **row)
        print(start, revision[:10], row, flush=True)
        start += timedelta(days=1)
    output.write_text(json.dumps(records, indent=1, sort_keys=True) + "\n")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("start", type=date.fromisoformat, nargs="?")
    parser.add_argument("end", type=date.fromisoformat, nargs="?")
    args = parser.parse_args()
    yesterday = datetime.now(timezone.utc).date() - timedelta(days=1)
    if args.start is None:
        collect(yesterday - timedelta(days=2), yesterday, Path("data/coverage-history.json"), True)
    elif not args.end or args.start > args.end or args.end > yesterday:
        parser.error("Specify a range of completed UTC days")
    else:
        collect(args.start, args.end, Path("data/coverage-history.json"))
