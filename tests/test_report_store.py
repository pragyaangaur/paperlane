import json
from pathlib import Path
import tempfile
import unittest

from paperlane import leancheck, report_store


class ReportStorageTests(unittest.TestCase):
    def test_history_and_latest_share_bytes_and_keep_receipt_identity(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            path = root / "lean.json"
            history = root / "lean-history.json"
            report = {"total": 1, "rows": [{"type": "∀ x, " * 1200}]}
            latest = {"repo": "x/y", "status": "builds", "theorem_report": report}
            old = dict(latest, status="sorry")
            rows = [{"status": "timeout"}, leancheck.snapshot(old), leancheck.snapshot(latest)]
            report_store.write(path, {"x/y": latest}, create_reports=True)
            report_store.write(history, {"x/y": rows}, create_reports=True, history=True)
            self.assertEqual(report_store.load(path), {"x/y": latest})
            history_rows = report_store.load(history)["x/y"]
            self.assertEqual(rows, history_rows)
            self.assertEqual([leancheck.history_evidence("x/y", r) for r in rows],
                             [leancheck.history_evidence("x/y", r) for r in history_rows])
            history_rows[-1]["evidence"]["theorem_report"]["rows"].clear()
            self.assertEqual(history_rows[1]["evidence"]["theorem_report"], report)
            blobs = list((root / report_store.REPORT_DIRECTORY).rglob("*.json"))
            self.assertEqual(len(blobs), 1)
            self.assertNotIn("theorem_report", json.loads(path.read_bytes())["x/y"])
            # A publisher that does not stage new files may reuse existing blobs.
            fresh = dict(latest, theorem_report={"rows": ["different" * 1000]})
            report_store.write(path, {"x/y": latest, "z/p": fresh})
            self.assertIn(report_store.REFERENCE, json.loads(path.read_bytes())["x/y"])
            self.assertIn("theorem_report", json.loads(path.read_bytes())["z/p"])
            self.assertEqual(report_store.load(path)["z/p"], fresh)
            blobs[0].write_bytes(b"{}")
            with self.assertRaisesRegex(ValueError, "checksum mismatch"):
                report_store.load(history)

    def test_unpacked_and_scoped_stores_remain_inline(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            value = {"repo/demonstration": {"theorem_report": {"rows": ["x" * 6000]}}}
            for name, writing in [("lean.json", False), ("scoped.json", True)]:
                path = root / name
                report_store.write(path, value, create_reports=writing)
                self.assertEqual(json.loads(path.read_bytes()), value)
                self.assertEqual(report_store.load(path), value)
            self.assertFalse((root / report_store.REPORT_DIRECTORY).exists())
