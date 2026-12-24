"""Check Lake projects bundled in versioned public arXiv source archives.

The source SHA-256 identifies the actual downloaded archive. These observations
are stored independently of GitHub repository results and never invent a Git
commit. Build runners execute only after safe archive extraction.
"""

import gzip
import hashlib
import io
import json
import re
import shutil
import tarfile
import time
from datetime import timedelta
from pathlib import Path, PurePosixPath

from . import arxiv, discovery, leancheck

STORE = Path(__file__).resolve().parent.parent / "data" / "source-builds.json"
MAX_EXPANDED = 80 * 1024 * 1024
MAX_MEMBERS = 20000
SHA256_RE = re.compile(r"[0-9a-f]{64}")


def parse_id(identifier):
    match = arxiv.ID_RE.fullmatch(identifier)
    if not match or not match.group(2) or int(match.group(2)) < 1:
        raise ValueError("An arXiv source build requires an exact versioned identifier")
    return match.group(1), int(match.group(2))


def slug(identifier):
    parse_id(identifier)
    return identifier.replace("/", "-")


def source_url(identifier):
    parse_id(identifier)
    return f"https://arxiv.org/src/{identifier}"


def plan(catalogue, previous, force=None, limit=2, when=None):
    when = when or leancheck.now()
    if force:
        parse_id(force)
    jobs = []
    for entry in catalogue.get("papers", {}).values():
        p = entry["paper"]
        artifact = p.get("source_artifact")
        if p.get("source", "arxiv") != "arxiv" or not artifact:
            continue
        identifier = f'{p["id"]}v{p.get("version", 1)}'
        if force and identifier != force:
            continue
        paths = [str(PurePosixPath(path)) for path in artifact.get("project_files", [])]
        path = leancheck.project_dir(paths)
        prefix = f"{path}/" if path else ""
        if prefix + "lean-toolchain" not in paths or not any(prefix + name in paths for name in ("lakefile.lean", "lakefile.toml")):
            continue
        history = previous.get(identifier, [])
        old = history[-1] if history else None
        due = old is None or bool(force)
        if old and old["status"] == "error" and not due:
            checked = leancheck.datetime.fromisoformat(old["checked_at"].replace("Z", "+00:00"))
            due = when - checked >= timedelta(days=7)
        if due:
            jobs.append((entry["listed"], {"id": identifier, "path": path}))
    if force and not jobs:
        raise ValueError("The requested arXiv version has no discovered Lake source project")
    jobs.sort(key=lambda job: job[0])
    return [job for _, job in jobs[:limit]]


def extract_archive(body, target):
    """Extract only bounded regular files/directories; reject links and path traversal."""
    if body.startswith(b"\x1f\x8b"):
        with gzip.GzipFile(fileobj=io.BytesIO(body)) as stream:
            body = stream.read(MAX_EXPANDED + 1)
    if len(body) > MAX_EXPANDED:
        raise ValueError("Source archive exceeds expanded size limit")
    target = Path(target)
    with tarfile.open(fileobj=io.BytesIO(body), mode="r:") as archive:
        members = archive.getmembers()
        if len(members) > MAX_MEMBERS:
            raise ValueError("Source archive exceeds member limit")
        seen = set()
        for member in members:
            path = PurePosixPath(member.name)
            if path.is_absolute() or ".." in path.parts or "\\" in member.name or (not member.isfile() and not member.isdir()):
                raise ValueError("Source archive contains an unsupported member")
            if not path.parts:
                continue
            if path in seen and member.isfile():
                raise ValueError("Source archive contains duplicate files")
            seen.add(path)
            output = target.joinpath(*path.parts)
            if member.isdir():
                output.mkdir(parents=True, exist_ok=True)
            else:
                output.parent.mkdir(parents=True, exist_ok=True)
                with archive.extractfile(member) as source, output.open("wb") as dest:
                    shutil.copyfileobj(source, dest)


def run(identifier, path, out, minutes=90, read=discovery.read_bytes):
    parse_id(identifier)
    if not leancheck.PATH_RE.fullmatch(path) or ".." in path.split("/") or not 1 <= minutes <= 300:
        raise ValueError("Invalid archive build path or time limit")
    out = Path(out)
    out.mkdir(parents=True, exist_ok=True)
    src = out / "src"
    shutil.rmtree(src, ignore_errors=True)
    src.mkdir()
    result = {"repo": "arxiv-source/" + slug(identifier), "artifact_id": identifier, "archive_sha256": None,
              "path": path, "commit": None, "toolchain": None, "status": "error", "sorries": 0, "seconds": 0,
              "minutes": minutes, "source": "arXiv source archive", "checked_at": leancheck.iso(leancheck.now())}
    started = time.time()

    def finish(status, detail=""):
        result.update(status=status, detail=detail, seconds=int(time.time() - started))
        (out / "result.json").write_text(json.dumps(result, indent=1) + "\n")
        print(f"{identifier}: {status} {detail}")
        return result

    try:
        body = read(source_url(identifier), limit=MAX_EXPANDED)
        result["archive_sha256"] = hashlib.sha256(body).hexdigest()
        extract_archive(body, src)
    except (OSError, ValueError, tarfile.TarError) as exc:
        return finish("error", f"Source archive unavailable: {exc}")
    return leancheck.build_project(src, path, result, out / "build.log", minutes, finish)


def clean(raw, identifier, path):
    if not isinstance(raw, dict) or raw.get("artifact_id") != identifier or raw.get("repo") != "arxiv-source/" + slug(identifier) or raw.get("path") != path:
        return None
    digest = raw.get("archive_sha256")
    if (digest is not None and (not isinstance(digest, str) or not SHA256_RE.fullmatch(digest))) or (raw.get("status") != "error" and digest is None):
        return None
    clean_result = leancheck.clean(raw)
    if clean_result is None:
        return None
    for field in ("repo", "commit", "requested_commit"):
        clean_result.pop(field, None)
    clean_result.update(artifact_id=identifier, source="arXiv source archive", archive_sha256=digest,
                        source_url=source_url(identifier))
    return clean_result


def record(folder, store, planned, run_url=None):
    """Publish only well-formed observations for source versions in the planned matrix."""
    expected = {job["id"]: job["path"] for job in planned}
    results = leancheck.load(store)
    observed = {}
    for path in sorted(Path(folder).glob("**/result.json")):
        try:
            raw = json.loads(path.read_text())
            identifier = raw.get("artifact_id")
            if identifier not in expected or identifier in observed:
                continue
            result = clean(raw, identifier, expected[identifier])
        except (ValueError, TypeError, AttributeError):
            continue
        if result:
            observed[identifier] = result
    for identifier, path in expected.items():
        result = observed.get(identifier) or {"artifact_id": identifier, "source": "arXiv source archive",
            "source_url": source_url(identifier), "archive_sha256": None, "path": path, "status": "error", "sorries": 0,
            "detail": "The build machine stopped before the build finished", "checked_at": leancheck.iso(leancheck.now())}
        if run_url:
            result["run"] = run_url
        results.setdefault(identifier, []).append(result)
    Path(store).write_text(json.dumps(results, ensure_ascii=False, indent=1) + "\n")
    return len(expected)


def receipt(identifier, result):
    payload = {"schema": 1, "kind": "arxiv-source-build", "arxiv": identifier, "result": result}
    text = json.dumps(payload, sort_keys=True, ensure_ascii=False, indent=1) + "\n"
    digest = hashlib.sha256(text.encode()).hexdigest()
    source_digest = result.get("archive_sha256") or "unavailable"
    return f"lean/artifacts/arxiv/{slug(identifier)}/records/{source_digest}/{digest}.json", text


def report_path(identifier):
    return f"lean/artifacts/arxiv/{slug(identifier)}.html"
