"""Detect releases independently of the potentially long Lean worker queue."""
import hashlib
import json
import os
from pathlib import Path
import re
import sys
from datetime import datetime, timezone

from . import labs

STORE = Path("data/lab-releases.json")


def load():
    if not STORE.exists():
        return {"current": {}, "history": []}
    return json.loads(STORE.read_text())


def expected(jobs):
    return {job["topic"]: sum(map(len, job["targets"].values())) for job in jobs}


def selected(jobs):
    return {job["topic"]: sorted(n for group in job["targets"].values() for n in group)
            for job in jobs}


def additions(repo, old, names):
    """Compare like units. Anthropic projects have separate Lean namespaces."""
    if not old or "selected" not in old:
        return {}
    before = old["selected"]
    existing = {name for group in before.values() for name in group}
    added = {}
    for topic, group in names.items():
        previous = existing if repo == labs.OPENAI else set(before.get(topic, []))
        delta = sorted(set(group) - previous)
        if delta:
            added[topic] = delta
    return added


def report(release, current):
    """Join new selected names to this source tree only, including missing results."""
    results = {c["topic"]: c for c in current if c["repo"] == release["repo"]
               and c["tree"] == release["tracked"].get(c["path"])}
    rows = []
    for topic, names in release.get("additions", {}).items():
        result = results.get(topic)
        by_name = {r["name"]: r["status"] for r in result["rows"]} if result else {}
        for name in names:
            rows.append(dict(topic=topic, name=name,
                             status=by_name.get(name, "incomplete" if result else "pending"),
                             receipt=result["receipt"] if result else None))
    counts = {k: sum(r["status"] == k for r in rows)
              for k in ("standard", "gap", "extra_axioms", "incomplete", "pending")}
    return dict(commit=release["commit"], previous=release.get("previous"),
                targeted=len(rows), inspected=len(rows)-counts["incomplete"]-counts["pending"],
                rows=rows, **counts)


def changed_head(data, get=labs.fetch):
    """Two reads on a normal deployment. Never run upstream code here."""
    failure = None
    for repo in (labs.OPENAI, labs.ANTHROPIC):
        try:
            sha = json.loads(get(f"https://api.github.com/repos/{repo}/commits/main"))["sha"]
            if not labs.SHA.fullmatch(sha):
                raise ValueError("Invalid upstream revision")
        except (OSError, ValueError, KeyError, TypeError) as exc:
            failure = exc
            continue
        if data["current"].get(repo, {}).get("commit") != sha:
            return True
    if failure:
        raise failure
    return False


def changes(repo, old, get=labs.fetch):
    def api(path):
        return json.loads(get(f"https://api.github.com/repos/{repo}/{path}"))
    sha = api("commits/main")["sha"]
    if not labs.SHA.fullmatch(sha):
        raise ValueError("Missing upstream commit")
    if sha == old.get("commit"):
        return None
    root = api("git/trees/" + sha)
    if root.get("truncated"):
        raise ValueError("Truncated repository listing")
    dirs = {e["path"]: e["sha"] for e in root["tree"] if e["type"] == "tree" and not e["path"].startswith(".")}
    if repo == labs.OPENAI:
        text = get(f"https://raw.githubusercontent.com/{repo}/{sha}/lean/formalization.yaml")
        names = re.findall(r"(?m)^      declaration: (\S+)[ \t]*$", text)
        if not names or len(names) != len(re.findall(r"(?m)^    - comparator_config:", text)):
            raise ValueError("OpenAI declaration format changed")
        keys = set(names)
        unit = "manifest names"
        tracked = {"lean": dirs["lean"]}
    elif repo == labs.ANTHROPIC:
        keys = set(dirs)
        unit = "project folders"
        tracked = {name: dirs[name] for name in labs.anthropic_folders(dirs) if name in dirs}
    else:
        raise ValueError("Unknown publisher")
    # The discovery ledger measures publisher metadata, not successful builds.
    # Do not label the entire initial inventory as a new release.
    ids = sorted(hashlib.sha256(k.encode()).hexdigest() for k in keys)
    before = set(old.get("ids", []))
    baseline = not old
    needs_check = tracked != old.get("tracked")
    if needs_check or "selected" not in old:
        jobs = labs.discover(repo, get=get, commit=sha)
        names, targets = selected(jobs), expected(jobs)
    else:
        names, targets = old["selected"], old["targets"]
    return dict(repo=repo, commit=sha, tracked=tracked, ids=ids, unit=unit, total=len(ids), targets=targets,
                selected=names, additions=additions(repo, old, names), previous=old.get("commit"),
                baseline=baseline, added=0 if baseline else len(set(ids)-before),
                removed=0 if baseline else len(before-set(ids)),
                needs_check=needs_check,
                observed_at=datetime.now(timezone.utc).isoformat(timespec="seconds"))


def save(data, snapshots):
    for s in snapshots:
        repo = s["repo"]
        if data["current"].get(repo, {}).get("commit") == s["commit"]:
            continue
        previous = data["current"].get(repo, {})
        if repo == labs.OPENAI:
            s["initial_ids"] = previous.get("initial_ids", previous.get("ids", s["ids"]))
        data["current"][repo] = s
        data["history"].append({k: v for k, v in s.items() if k not in ("ids", "initial_ids", "tracked", "selected")})
    STORE.parent.mkdir(exist_ok=True)
    STORE.write_text(json.dumps(data, indent=1) + "\n")


if __name__ == "__main__":
    data = load()
    temp = Path(os.environ["RUNNER_TEMP"]) / "lab-scan.json"
    if sys.argv[1] == "heads":
        changed = changed_head(data)
        with open(os.environ["GITHUB_OUTPUT"], "a") as out:
            print("changed=" + str(changed).lower(), file=out)
    elif sys.argv[1] == "scan":
        snapshots = []
        for repo in labs.publishers(os.getenv("LAB_REPO", "")):
            item = changes(repo, data["current"].get(repo, {}))
            if item:
                snapshots.append(item)
                print(repo, item["unit"], item["total"], "added", item["added"], "removed", item["removed"])
        temp.write_text(json.dumps(snapshots))
        with open(os.environ["GITHUB_OUTPUT"], "a") as out:
            if len(snapshots) == 1:
                print("commit=" + snapshots[0]["commit"], file=out)
            print("changed=" + str(bool(snapshots)).lower(), file=out)
            print("build=" + str(any(s["needs_check"] for s in snapshots)).lower(), file=out)
    elif sys.argv[1] == "save":
        save(data, json.loads(temp.read_text()))
    else:
        sys.exit("Expected heads, scan or save")
