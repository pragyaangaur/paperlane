"""Derived coverage, historical comparisons and downloadable research tables."""
import csv
import hashlib
import io
import json
import re
from zipfile import ZIP_DEFLATED, ZipFile, ZipInfo

from . import leancheck


INCOMPLETE_REASONS = {
    "runner": "No usable build result received",
    "modules": "No compiled project modules",
    "theorems": "No project theorems found in compiled modules",
    "partial": "Partial check passed, full proof unverified",
    "custom": "Project requires a separate build procedure",
    "sources": "No Lean sources in selected directory",
    "revision": "Checkout revision unavailable",
    "toolchain": "Toolchain missing or unavailable",
    "replay": "Independent replay tool unavailable",
    "other": "Other incomplete checks",
}


def incomplete_reason(result):
    """Group only diagnostics emitted by Paperlane, preserving unfamiliar cases."""
    detail = (leancheck.reported_detail(result) or "").lower()
    if detail == leancheck.MISSING_BUILD_RESULT.lower():
        return "runner"
    if detail == "lake build did not compile any project lean modules":
        return "modules"
    if detail == leancheck.NO_THEOREMS.lower():
        return "theorems"
    custom = result.get("custom_build") or {}
    if custom.get("scope") == "partial" and custom.get("outcome") == "passed":
        return "partial"
    if result.get("custom_build_requirement"):
        return "custom"
    if detail.startswith("no lean source files in the selected lake project"):
        return "sources"
    if detail in ("could not identify the checked-out git commit",
                  "compilation was reported but the checked-out git commit could not be identified"):
        return "revision"
    if detail.startswith("no lean-toolchain in ") or detail == "the lean toolchain could not be installed":
        return "toolchain"
    if detail == leancheck.REPLAY_UNAVAILABLE.lower():
        return "replay"
    return "other"


def comparison(result, history):
    """Compare with the last clean observation, preserving uncertainty about scope."""
    if result["status"] == "builds":
        return None
    current = result.get("commit")
    for item in sorted(history or [], key=lambda h: h.get("checked_at", ""), reverse=True):
        previous = item.get("evidence") or item
        old = previous.get("commit")
        if (previous.get("status") != "builds" or previous.get("theorems") == 0 or not old or not leancheck.COMMIT_RE.fullmatch(old)
                or previous.get("checked_at", "") >= result["checked_at"]
                or previous.get("path", result.get("path")) != result.get("path")):
            continue
        known = "path" in previous
        changed = bool(current and leancheck.COMMIT_RE.fullmatch(current) and current != old)
        status = result["status"]
        reason = {"timeout": "The latest check exceeded its time limit.",
                  "error": "The latest check was incomplete.",
                  "sorry": "The latest build reported proof gaps.",
                  "fails": {"dependencies": "Dependency resolution failed.",
                            "setup": "The build reported a project setup issue.",
                            "lean": "The Lean compiler reported errors."}.get(result.get("reason"), "The build failed.")}[status]
        if status == "error" and (group := incomplete_reason(result)) != "other":
            reason = INCOMPLETE_REASONS[group] + "."
        return dict(last_clean=old, checked_at=previous["checked_at"], current=current,
                    changed=changed, comparable=known, explanation=reason,
                    possible_regression=known and changed and status in ("fails", "sorry"))
    return None


def backlog(projects, links):
    if any("record_url" in p for p in projects):
        return "checked"
    if not projects:
        return "unlocated"
    if any(p["status"] == "queued" and link.get("lean") and leancheck.linked_project(link) is not None
           for p, link in zip(projects, links)):
        return "candidate"
    return "review"


def spreadsheet(value):
    if isinstance(value, (dict, list)):
        value = json.dumps(value, ensure_ascii=False, sort_keys=True)
    if isinstance(value, str) and re.match(r"^\s*[=+@-]|^[\t\r\n]", value):
        return "'" + value
    return value


def snapshots(dataset, rows, revision):
    """Stable v1 downloads and content identifiers for a particular build."""
    stream = io.StringIO(newline="")
    writer = csv.writer(stream)
    fields = list(rows[0]) if rows else ["source", "id", "repo", "status"]
    writer.writerow(fields)
    for row in rows:
        writer.writerow(spreadsheet(row[k]) for k in fields)
    files = {"builds.csv": stream.getvalue().encode(),
             "builds.json": json.dumps(dict(schema=1, revision=revision, builds=rows),
                                       ensure_ascii=False, separators=(",", ":")).encode()}
    entries = {}
    for filename, data in files.items():
        (dataset / filename).write_bytes(data)
        entries[filename] = dict(sha256=hashlib.sha256(data).hexdigest(), bytes=len(data))
    return entries

def write_bundle(dataset):
    """Package one immutable set of bytes per response, even during a rollout."""
    with ZipFile(dataset / "builds.zip", "w") as bundle:
        for name in ("manifest.json", "builds.jsonl", "builds.json", "builds.csv"):
            bundle.writestr(ZipInfo(name), (dataset / name).read_bytes(), compress_type=ZIP_DEFLATED)
