import unittest
from unittest.mock import patch

from paperlane import leancheck


class LayoutTests(unittest.TestCase):
    @patch("paperlane.signals.lean_check")
    def test_detect_root_move_without_crossing_versions(self, tree):
        repo = "x/y"
        head = "b" * 40
        def refresh(roots, path="lean", **kwargs):
            paths = [root + f for root in roots for f in ("lakefile.toml", "lean-toolchain")]
            tree.return_value = dict(lean=True, lean_paths=paths, **kwargs)
            jobs = [dict(repo=repo, path=path)]
            leancheck.refresh_layouts(jobs, {repo: {"commit": "a"*40}}, {repo: head})
            return jobs[0]
        self.assertEqual(refresh([""]), dict(repo=repo, path="", revision=head))
        self.assertEqual(refresh(["paper/lean/"])["path"], "paper/lean")
        self.assertEqual(refresh(["", "sub/"])["path"], "lean")
        self.assertEqual(refresh(["v3/lean/"], "v2/lean")["path"], "v2/lean")
        self.assertEqual(refresh(["examples/lean/"])["path"], "lean")
        self.assertEqual(refresh([""], incomplete_tree=True)["path"], "lean")
        tree.reset_mock()
        leancheck.refresh_layouts([dict(repo=repo, path="lean", revision=head)], {}, {repo: head})
        tree.assert_not_called()


class OverviewTests(unittest.TestCase):
    def test_shared_project_counts_and_lookup(self):
        import json
        import tempfile
        from pathlib import Path
        from paperlane import render
        from tests.test_paperlane import build_result
        r = build_result("sorry", 1)
        paper = {"id": "2610.00001", "version": 1, "title": "A paper", "authors": ["A Name"],
                 "links": {"abs": "https://example.org"}, "signals": {"github": [{"repo": "x/y"}]}}
        entries = [(dict(paper, source=source), {}) for source in ("arxiv", "hexagon")]
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            dataset = root / "lean/v1"
            dataset.mkdir(parents=True)
            render.public_overview(root, entries, {"x/y": r}, {"x/y": [r]}, {}, "https://example.org", r["checked_at"][:10])
            stats = json.loads((dataset / "stats.json").read_text())
            self.assertEqual((stats["checked"], stats["with_gaps"], stats["repositories"]), (2, 2, 1))
            self.assertEqual(sum(stats["repository_checks_by_day"].values()), 1)
            index = json.loads((dataset / "authors.json").read_text())
            self.assertEqual(index["authors"]["A Name"], ["arxiv:2610.00001", "hexagon:2610.00001"])
            for key in index["authors"]["A Name"]:
                info = json.loads((dataset / (key.replace(":", "/") + ".json")).read_text())
                self.assertEqual(info["key"], key)
                self.assertIn("/lean/records/", info["projects"][0]["record_url"])
