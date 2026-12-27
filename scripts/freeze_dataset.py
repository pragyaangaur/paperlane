"""Freeze a verified builds export under its date and source revision."""
import argparse
import hashlib
import json
from pathlib import Path
import re
from zipfile import ZipFile, ZipInfo, ZIP_DEFLATED


def freeze(dataset, destination):
    manifest = json.loads((dataset / "manifest.json").read_text())
    rev = manifest["revision"]
    if not isinstance(rev, str) or not re.fullmatch("[0-9a-f]{40}", rev):
        raise ValueError("Build with PAPERLANE_DATA_REVISION set to the source commit")
    downloads = manifest["downloads"]
    contents = {}
    for name in ("builds.csv", "builds.json"):
        contents[name] = (dataset / name).read_bytes()
        if hashlib.sha256(contents[name]).hexdigest() != downloads[name]["sha256"]:
            raise ValueError(f"Checksum mismatch for {name}")
    records = json.loads(contents["builds.json"])
    if records["revision"] != rev or len(records["builds"]) != manifest["rows"]:
        raise ValueError("Inconsistent dataset revision or row count")
    day = max(row["checked_at"][:10] for row in records["builds"])
    if not re.fullmatch(r"\d{4}-\d{2}-\d{2}", day):
        raise ValueError("Missing check date")
    meta = {key: manifest[key] for key in ("schema", "revision", "rows", "repositories", "base_url", "downloads")}
    meta["latest_check_date"] = day
    contents["manifest.json"] = json.dumps(meta, indent=2).encode()
    destination.mkdir(parents=True, exist_ok=True)
    target = destination / f"{day}-{rev[:12]}.zip"
    with ZipFile(target, "x") as archive:
        for name, data in contents.items():
            archive.writestr(ZipInfo(name), data, compress_type=ZIP_DEFLATED)
    return target


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--dataset", type=Path, default=Path("_site/lean/v1"))
    print(freeze(parser.parse_args().dataset, Path("data/snapshots")))
