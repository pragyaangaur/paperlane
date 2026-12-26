"""Check Lake projects bundled in versioned public arXiv and Hexagon source archives.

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
import stat
import zipfile
import tarfile
import time
from datetime import timedelta
from pathlib import Path, PurePosixPath

from . import arxiv, discovery, hexagon, leancheck

STORE = Path(__file__).resolve().parent.parent / "data" / "source-builds.json"
MAX_EXPANDED = 80 * 1024 * 1024
MAX_MEMBERS = 20000
SHA256_RE = re.compile(r"[0-9a-f]{64}")


def parse_id(identifier):
    source, sep, value = identifier.partition(":")
    if not sep:
        source, value = "arxiv", identifier
    if source == "arxiv":
        match = arxiv.ID_RE.fullmatch(value)
        if match and match.group(2) and int(match.group(2)) > 0:
            return source, value
    if source == "hexagon" and hexagon.VERSIONED_RE.fullmatch(value) and re.search(r"v[1-9]\d*$", value):
        return source, value
    raise ValueError("A source build requires an exact arXiv or Hexagon version")


def normalized_id(identifier):
    source, value = parse_id(identifier)
    return value if source == "arxiv" else f"hexagon:{value}"


def paper_id(p):
    return normalized_id(f'{p.get("source", "arxiv")}:{p["id"]}v{p.get("version", 1)}')


def slug(identifier):
    return parse_id(identifier)[1].replace("/", "-")


def source_name(identifier):
    return "arXiv" if parse_id(identifier)[0] == "arxiv" else "Hexagon"


def source_url(identifier):
    source, value = parse_id(identifier)
    domain = "arxiv.org" if source == "arxiv" else "hexagonmath.org"
    return f"https://{domain}/src/{value}"


def internal_repo(identifier):
    return f'{parse_id(identifier)[0]}-source/{slug(identifier)}'



def project_path(artifact):
    paths = [str(PurePosixPath(path)) for path in artifact.get("project_files", [])]
    path = leancheck.project_dir(paths)
    prefix = f"{path}/" if path else ""
    if prefix + "lean-toolchain" in paths and any(prefix + name in paths for name in ("lakefile.lean", "lakefile.toml")):
        return path
    return None

def plan(catalogue, previous, force=None, limit=2, when=None):
    when = when or leancheck.now()
    if force:
        force = normalized_id(force)
    jobs = []
    for entry in catalogue.get("papers", {}).values():
        p = entry["paper"]
        artifact = p.get("source_artifact")
        if not artifact:
            continue
        identifier = paper_id(p)
        if force and identifier != force:
            continue
        path = project_path(artifact)
        if path is None:
            continue
        history = previous.get(identifier, [])
        old = history[-1] if history else None
        due = old is None or bool(force)
        if old and old["status"] == "error" and not due:
            checked = leancheck.datetime.fromisoformat(old["checked_at"].replace("Z", "+00:00"))
            due = when - checked >= timedelta(days=7)
        job = {"id": identifier, "path": path}
        if old and old["status"] == "timeout" and (old.get("minutes") or 90) < 300 and not force:
            due = True
            job["minutes"] = 300
        if due:
            jobs.append((entry["listed"], job))
    if force and not jobs:
        raise ValueError("The requested version has no discovered Lake source project")
    jobs.sort(key=lambda job: job[0])
    if not force and limit >= 2:
        first = []
        for source in ("arxiv", "hexagon"):
            row = next((job for _, job in jobs if parse_id(job["id"])[0] == source), None)
            if row:
                first.append(row)
        used = {job["id"] for job in first}
        return (first + [job for _, job in jobs if job["id"] not in used])[:limit]
    return [job for _, job in jobs[:limit]]


def extract_archive(body, target):
    """Extract only bounded regular files/directories; reject links and path traversal."""
    if body.startswith(b"\x1f\x8b"):
        with gzip.GzipFile(fileobj=io.BytesIO(body)) as stream:
            body = stream.read(MAX_EXPANDED + 1)
    if len(body) > MAX_EXPANDED:
        raise ValueError("Source archive exceeds expanded size limit")
    target = Path(target)
    seen = set()

    def write_member(name, directory, open_member):
        path = PurePosixPath(name)
        if path.is_absolute() or ".." in path.parts or "\\" in name:
            raise ValueError("Source archive contains an unsafe path")
        if not path.parts:
            return
        if path in seen and not directory:
            raise ValueError("Source archive contains duplicate files")
        seen.add(path)
        output = target.joinpath(*path.parts)
        if directory:
            output.mkdir(parents=True, exist_ok=True)
        else:
            output.parent.mkdir(parents=True, exist_ok=True)
            with open_member() as source, output.open("wb") as dest:
                shutil.copyfileobj(source, dest)

    buffer = io.BytesIO(body)
    if zipfile.is_zipfile(buffer):
        with zipfile.ZipFile(buffer) as archive:
            members = archive.infolist()
            if len(members) > MAX_MEMBERS or sum(info.file_size for info in members) > MAX_EXPANDED:
                raise ValueError("ZIP source archive exceeds size or member limit")
            for info in members:
                mode = stat.S_IFMT(info.external_attr >> 16)
                if mode not in (0, stat.S_IFREG, stat.S_IFDIR):
                    raise ValueError("Source ZIP contains an unsupported member")
                write_member(info.filename, info.is_dir(), lambda: archive.open(info))
    else:
        buffer.seek(0)
        with tarfile.open(fileobj=buffer, mode="r:") as archive:
            members = archive.getmembers()
            if len(members) > MAX_MEMBERS:
                raise ValueError("Source archive exceeds member limit")
            for member in members:
                if not member.isfile() and not member.isdir():
                    raise ValueError("Source archive contains an unsupported member")
                write_member(member.name, member.isdir(), lambda: archive.extractfile(member))


def run(identifier, path, out, minutes=90, read=discovery.read_bytes):
    identifier = normalized_id(identifier)
    if not leancheck.PATH_RE.fullmatch(path) or ".." in path.split("/") or not 1 <= minutes <= 300:
        raise ValueError("Invalid archive build path or time limit")
    out = Path(out)
    out.mkdir(parents=True, exist_ok=True)
    src = out / "src"
    shutil.rmtree(src, ignore_errors=True)
    src.mkdir()
    result = {"repo": internal_repo(identifier), "artifact_id": identifier, "archive_sha256": None,
              "path": path, "commit": None, "toolchain": None, "status": "error", "sorries": 0, "seconds": 0,
              "minutes": minutes, "source": f"{source_name(identifier)} source archive", "checked_at": leancheck.iso(leancheck.now())}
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
    except (OSError, ValueError, tarfile.TarError, zipfile.BadZipFile) as exc:
        return finish("error", f"Source archive unavailable: {exc}")
    return leancheck.build_project(src, path, result, out / "build.log", minutes, finish)


def clean(raw, identifier, path):
    if not isinstance(raw, dict) or raw.get("artifact_id") != identifier or raw.get("repo") != internal_repo(identifier) or raw.get("path") != path:
        return None
    digest = raw.get("archive_sha256")
    if (digest is not None and (not isinstance(digest, str) or not SHA256_RE.fullmatch(digest))) or (raw.get("status") != "error" and digest is None):
        return None
    clean_result = leancheck.clean(raw, source_archive=True)
    if clean_result is None:
        return None
    for field in ("repo", "commit", "requested_commit"):
        clean_result.pop(field, None)
    clean_result.update(artifact_id=identifier, source=f"{source_name(identifier)} source archive", archive_sha256=digest,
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
        result = observed.get(identifier) or {"artifact_id": identifier, "source": f"{source_name(identifier)} source archive",
            "source_url": source_url(identifier), "archive_sha256": None, "path": path, "status": "error", "sorries": 0,
            "detail": "The build machine stopped before the build finished", "checked_at": leancheck.iso(leancheck.now())}
        if run_url:
            result["run"] = run_url
        results.setdefault(identifier, []).append(result)
    Path(store).write_text(json.dumps(results, ensure_ascii=False, indent=1) + "\n")
    return len(expected)


def receipt(identifier, result):
    source, value = parse_id(identifier)
    payload = {"schema": 1, "kind": f"{source}-source-build", source: value, "result": result}
    text = json.dumps(payload, sort_keys=True, ensure_ascii=False, indent=1) + "\n"
    digest = hashlib.sha256(text.encode()).hexdigest()
    source_digest = result.get("archive_sha256") or "unavailable"
    return f"lean/artifacts/{source}/{slug(identifier)}/records/{source_digest}/{digest}.json", text


def report_path(identifier):
    return f"lean/artifacts/{parse_id(identifier)[0]}/{slug(identifier)}.html"
