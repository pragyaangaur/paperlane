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


def attach(days, results, history, links, read):
    """Bind only reviewed links to the matching version, path and pinned checkout."""
    for day in days:
        for paper in day["papers"]:
            source = paper.get("source", "hexagon" if day.get("source") == "hexagon" else "arxiv")
            name = f'{source}:{paper["id"]}v{paper.get("version", 1)}'
            spec = links.get(name)
            if not spec:
                continue
            validate(spec)
            repo, path, revision = spec["repo"], spec["path"], spec["revision"]
            token = key(spec)
            report = "_projects/" + token
            for link in (paper.get("signals") or {}).get("github", []):
                if link["repo"].lower() != repo.lower() or not link.get("lean"):
                    continue
                if link.get("discovery_url") not in (None, "", spec["url"]) or link.get("linked_revision") not in (None, revision):
                    continue
                result = read(token + ".json").get(repo)
                if not result or result.get("commit") != revision or result.get("path") != path or result.get("repo") != repo:
                    continue
                link.update(project_key=report, project_hint=path, linked_revision=revision,
                            discovery_url=spec["url"], lean_paths=[path + "/lean-toolchain", path + "/" + spec["lake"]])
                link.pop("revision_unresolved", None)
                results[report] = result
                history[report] = read(token + "-history.json").get(repo, [])
