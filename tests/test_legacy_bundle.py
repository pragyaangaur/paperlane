from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from zipfile import ZipFile

from scripts.legacy_bundle import bundle


class LegacyBundleTest(TestCase):
    def test_only_html_redirects(self):
        with TemporaryDirectory() as folder:
            site = Path(folder) / "site"
            (site / "lean").mkdir(parents=True)
            files = ["index.html", "lean/X & Y.html", "lean/b.svg", "lean/papers.json", "feed.xml"]
            for name in files:
                (site / name).write_bytes(b"original")
            output = Path(folder) / "legacy.zip"
            bundle(site, output)
            with ZipFile(output) as archive:
                self.assertCountEqual(archive.namelist(), files)
                self.assertIn(b'"/paperlane/"+location.search+location.hash', archive.read(files[0]))
                self.assertIn(b'/paperlane/lean/X%20%26%20Y.html', archive.read(files[1]))
                for name in files[2:]:
                    self.assertEqual(archive.read(name), b"original")
