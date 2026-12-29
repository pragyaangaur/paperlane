"""Losslessly share large declaration reports between current and historical checks."""
import hashlib
import json
import os
from pathlib import Path
import re
import tempfile


INDEX_NAMES = {"lean.json", "lean-history.json"}
REPORT_DIRECTORY = "theorem-reports"
REFERENCE = "theorem_report_sha256"
MIN_BYTES = 4096


def _transform(records, history, transform):
    if history:
        return {repo: [dict(row, evidence=transform(row["evidence"])) if isinstance(row.get("evidence"), dict)
                       else row for row in rows] for repo, rows in records.items()}
    return {repo: transform(row) for repo, row in records.items()}


def _report_path(index, digest):
    if not isinstance(digest, str) or not re.fullmatch(r"[a-f0-9]{64}", digest):
        raise ValueError("Invalid theorem report digest")
    return index.parent / REPORT_DIRECTORY / digest[:2] / (digest + ".json")


def load(path):
    index = Path(path)
    if not index.exists():
        return {}
    with index.open(encoding="utf-8") as stream:
        records = json.load(stream)
    if index.name not in INDEX_NAMES:
        return records
    cache = {}

    def expand(row):
        if REFERENCE not in row:
            return row
        digest = row[REFERENCE]
        source = _report_path(index, digest)
        if "theorem_report" in row:
            raise ValueError("Ambiguous inline and external theorem report")
        if digest not in cache:
            contents = source.read_bytes()
            if hashlib.sha256(contents).hexdigest() != digest:
                raise ValueError(f"Theorem report checksum mismatch in {source}")
            cache[digest] = contents
        expanded = row.copy()
        del expanded[REFERENCE]
        # Callers may update a single observation before writing the index.
        expanded["theorem_report"] = json.loads(cache[digest])
        return expanded

    return _transform(records, index.name == "lean-history.json", expand)


def _replace(path, contents):
    """Install a complete file on the destination filesystem."""
    stream = tempfile.NamedTemporaryFile(dir=path.parent, delete=False)
    temporary = Path(stream.name)
    try:
        with stream:
            stream.write(contents)
        if path.exists():
            temporary.chmod(path.stat().st_mode & 0o777)
        os.replace(temporary, path)
    finally:
        temporary.unlink(missing_ok=True)


def write(path, records, *, create_reports=False, history=False):
    index = Path(path)
    existing = index.parent / REPORT_DIRECTORY
    if index.name in INDEX_NAMES and (create_reports or existing.is_dir()):
        saved = set()

        def pack(row):
            report = row.get("theorem_report")
            if not isinstance(report, dict):
                return row
            contents = (json.dumps(report, sort_keys=True, ensure_ascii=False, separators=(",", ":")) + "\n").encode()
            if len(contents) < MIN_BYTES:
                return row
            digest = hashlib.sha256(contents).hexdigest()
            target = _report_path(index, digest)
            if digest not in saved:
                if target.exists():
                    if target.read_bytes() != contents:
                        raise ValueError(f"Theorem report checksum mismatch in {target}")
                elif create_reports:
                    target.parent.mkdir(parents=True, exist_ok=True)
                    _replace(target, contents)
                else:
                    # Older publication jobs only stage the two index files.
                    # They may reuse tracked reports and keep fresh ones inline.
                    return row
                saved.add(digest)
            compact = row.copy()
            del compact["theorem_report"]
            compact[REFERENCE] = digest
            return compact

        records = _transform(records, index.name == "lean-history.json", pack)
    _replace(index, (json.dumps(dict(sorted(records.items())), ensure_ascii=not history, indent=1) + "\n").encode())
