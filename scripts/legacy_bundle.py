"""Package the published files for the domain's case-sensitive /Paperlane/ alias."""

from pathlib import Path
import sys
from urllib.parse import quote
from zipfile import ZIP_DEFLATED, ZipFile


def redirect(relative):
    target = "/paperlane/" + ("" if relative == "index.html" else quote(relative))
    return f"""<!doctype html>
<html lang="en"><meta charset="utf-8"><title>Paperlane</title>
<link rel="canonical" href="https://pragyaangaur.dev{target}">
<script>location.replace("{target}"+location.search+location.hash)</script>
<meta http-equiv="refresh" content="0;url={target}">
<a href="{target}">Continue to Paperlane</a></html>
"""


def bundle(site, destination):
    with ZipFile(destination, "w", compression=ZIP_DEFLATED) as archive:
        for file in sorted(site.rglob("*")):
            if not file.is_file() or file.name == ".nojekyll":
                continue
            name = file.relative_to(site).as_posix()
            if file.suffix == ".html":
                archive.writestr(name, redirect(name))
            else:
                archive.write(file, name)


if __name__ == "__main__":
    bundle(Path(sys.argv[1]), Path(sys.argv[2]))
