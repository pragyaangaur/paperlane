"""Versioned paper links to independent Lake projects in shared repositories."""
import hashlib
import json
import os
from pathlib import Path
import re

from . import leancheck, signals


def key(spec):
    identity = [spec["repo"].lower(), spec["revision"], spec["path"]]
    return hashlib.sha256(json.dumps(identity, separators=(",", ":")).encode()).hexdigest()


def validate(spec):
    path = spec["path"]
    if (not leancheck.REPO_RE.fullmatch(spec["repo"]) or not leancheck.COMMIT_RE.fullmatch(spec["revision"])
            or not leancheck.PATH_RE.fullmatch(path) or any(p in ("", ".", "..") for p in path.split("/"))
            or spec["lake"] not in ("lakefile.toml", "lakefile.lean")
            or signals.github_repo(spec["url"]) != spec["repo"]):
        raise ValueError("Invalid reviewed project link")
    details = signals.github_link_details(spec["url"])
    if details.get("linked_revision", spec["revision"]) != spec["revision"]:
        raise ValueError("Revision differs from source link")
    hint = details.get("project_hint")
    if hint and path != hint and not path.startswith(hint + "/"):
        raise ValueError("Project outside cited directory")


def plan(links, folder, limit=12):
    jobs = {}
    for spec in links.values():
        validate(spec)
        token = key(spec)
        if not (folder / (token + ".json")).exists():
            jobs[token] = dict(repo=spec["repo"], revision=spec["revision"], path=spec["path"], scope=token)
    return list(jobs.values())[:limit]


if __name__ == "__main__":
    jobs = plan(leancheck.load("data/project-links.json"), Path("data/scoped"))
    print(len(jobs), "reviewed projects")
    with open(os.environ["GITHUB_OUTPUT"], "a") as out:
        print("matrix=" + json.dumps({"include": jobs}), file=out)
        print("count=" + str(len(jobs)), file=out)
