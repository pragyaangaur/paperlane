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
