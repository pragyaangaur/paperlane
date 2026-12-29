import hashlib
import json
from pathlib import Path
import tempfile
import unittest

from scripts.verify_site import verify_site
from paperlane.coverage import write_bundle


class VerifySiteTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.api = self.root / "lean/v1"
        self.api.mkdir(parents=True)
        (self.root / "commit.txt").write_text("revision\n")
        base = "https://example.org/paperlane"
        self.report = self.root / "lean/project.html"
        self.report.write_text("report")
        self.badge = self.report.with_suffix(".svg")
        self.badge.write_text("<svg/>")
        result = dict(repo="author/project", path="lean", commit="a" * 40, status="builds")
        raw = json.dumps(dict(result=result)).encode()
        self.receipt = self.root / "lean" / (hashlib.sha256(raw).hexdigest() + ".json")
        self.receipt.write_bytes(raw)
        self.row = dict(result, page=base + "/lean/project.html",
                        record_url=base + "/lean/" + self.receipt.name)
        self.manifest = dict(revision="revision", base_url=base, rows=2)

    def publish(self):
        def write(name, raw):
            (self.api / name).write_bytes(raw)
            return dict(bytes=len(raw), sha256=hashlib.sha256(raw).hexdigest())

        self.manifest.update(write("builds.jsonl", (json.dumps(self.row) + "\n").encode() * 2))
        self.manifest["downloads"] = {
            "builds.csv": write("builds.csv", b"repo\nauthor/project\nauthor/project\n"),
            "builds.json": write("builds.json", json.dumps({"builds": [self.row] * 2}).encode()),
        }
        (self.api / "manifest.json").write_text(json.dumps(self.manifest))
        write_bundle(self.api)

    def test_rejects_bundle_from_different_deployment(self):
        self.publish()
        before = (self.api / "builds.zip").read_bytes()
        write_bundle(self.api)
        self.assertEqual(before, (self.api / "builds.zip").read_bytes())
        self.manifest["revision"] = "later"
        (self.root / "commit.txt").write_text("later")
        (self.api / "manifest.json").write_text(json.dumps(self.manifest))
        with self.assertRaisesRegex(ValueError, "Stale dataset bundle"):
            verify_site(self.root)

    def test_two_papers_can_share_one_receipt(self):
        self.publish()
        self.assertEqual(verify_site(self.root), (2, 1))

    def test_rejects_wrong_project_directory_even_with_valid_digests(self):
        self.row["path"] = "another"
        self.publish()
        with self.assertRaisesRegex(ValueError, "disagrees on path"):
            verify_site(self.root)

    def test_rejects_misdirected_evidence(self):
        self.row["page"] = self.manifest["base_url"] + "/lean/../commit.txt"
        self.publish()
        with self.assertRaisesRegex(ValueError, "invalid evidence"):
            verify_site(self.root)

    def test_detects_corrupt_receipt_and_export(self):
        self.publish()
        self.receipt.write_text("{}")
        with self.assertRaisesRegex(ValueError, "Receipt digest"):
            verify_site(self.root)
        (self.api / "builds.csv").write_text("repo")
        with self.assertRaisesRegex(ValueError, "Manifest mismatch"):
            verify_site(self.root)

    def test_missing_badge(self):
        self.publish()
        self.badge.unlink()
        with self.assertRaisesRegex(ValueError, "Missing project badge"):
            verify_site(self.root)

    def test_lab_receipt_content_and_totals(self):
        from scripts.verify_site import verify_labs
        from paperlane import labs, render
        from unittest.mock import patch
        self.publish()
        check = dict(repo=labs.OPENAI, commit="a"*40, topic="Example", path="lean",
                     title="Example", checked_at="2026-12-29T12:00:00Z", outcome="timeout",
                     run="https://example.org/run", targets={"Example": ["Example.result"]}, rows=[])
        check["id"] = hashlib.sha256(json.dumps(check, sort_keys=True).encode()).hexdigest()
        with patch("paperlane.labs.load", return_value={"checks": [check]}), patch(
                "paperlane.labwatch.load", return_value={"current": {}, "history": []}):
            render.lab_reports(self.root, self.manifest["base_url"], "2026-12-29")
        path = self.api / "labs.json"
        index = json.loads(path.read_text())
        self.assertEqual(verify_labs(self.root), len(index["latest"]))
        index["totals"]["inspected"] += 1
        path.write_text(json.dumps(index))
        with self.assertRaisesRegex(ValueError, "Lab totals"):
            verify_labs(self.root)
        receipt = self.api / "labs" / (index["latest"][0]["id"] + ".json")
        receipt.write_text("{}")
        with self.assertRaisesRegex(ValueError, "Lab receipt"):
            verify_labs(self.root)
