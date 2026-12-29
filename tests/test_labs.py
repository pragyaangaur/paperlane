import unittest
from unittest.mock import patch

from paperlane import labs


class ReleaseChecks(unittest.TestCase):
    def setUp(self):
        self.job = dict(repo=labs.OPENAI, topic="A", tree="1"*40, commit="2"*40, schema=1,
                        targets={"OAI.Geometry.A": ["OAI.a"]})

    @patch.dict(labs.AREAS, {"OAI/Geometry/A": "A"}, clear=True)
    def test_only_reviewed_modules_and_named_declarations(self):
        text = """
  main_results:
    - comparator_config: ComparatorChallenges/A.json
      declaration: OAI.a
      file: OAI/Geometry/A/Main.lean

    - comparator_config: ComparatorChallenges/Other.json
      declaration: OAI.b
      file: OAI/Other/Main.lean
"""
        self.assertEqual(labs.openai_targets(text), {"OAI/Geometry/A": {"OAI.Geometry.A.Main": ["OAI.a"]}})
        with self.assertRaises(ValueError):
            labs.openai_targets(text.replace("OAI.a", "OAI.a;bad"))

    def test_anthropic_configs_and_safe_names(self):
        config = dict(solution_module="Solution", theorem_names=["Solution.a"])
        self.assertEqual(labs.anthropic_targets([config]), {"Solution": ["Solution.a"]})
        for name in ("x\n#eval", "x;exit", "", "../x"):
            with self.assertRaises(ValueError):
                labs.anthropic_targets([{**config, "theorem_names": [name]}])

    def test_skip_unchanged_tree_and_retry_only_incomplete(self):
        prior = {**self.job, "outcome": "inspected"}
        docs = {**self.job, "commit": "4"*40}
        self.assertEqual(labs.plan([docs], [prior], True), [])
        updated = {**docs, "tree": "5"*40}
        self.assertEqual(labs.plan([updated], [prior]), [updated])
        self.assertEqual(labs.plan([docs], [prior, dict(updated, outcome="timeout")], True), [])
        failed = {**prior, "outcome": "timeout"}
        self.assertEqual(labs.plan([docs], [failed]), [])
        self.assertEqual(labs.plan([docs], [failed], True), [docs])

    def test_runner_cannot_supply_a_status_or_swap_declarations(self):
        data = {"outcome": "inspected", "toolchain": "leanprover/lean4:v4.34.1"}
        for axioms, expected in [([], "standard"), (["Classical.choice"], "standard"),
                                 (["sorryAx"], "gap"), (["OAI.assumption"], "extra_axioms")]:
            row = dict(name="OAI.a", axioms=axioms, status="standard")
            result = labs.validate(self.job, dict(data, rows=[row]))
            self.assertEqual(result["rows"][0]["status"], expected)
        for rows in [[], [row, row], [dict(row, name="OAI.other")], [dict(row, axioms=["<b>"])]]:
            with self.assertRaises(ValueError):
                labs.validate(self.job, dict(data, rows=rows))
        self.assertEqual(labs.validate(self.job, dict(data, outcome="timeout", rows=[row]))["rows"], [])

    @patch("paperlane.labwatch.load", return_value={"current": {}, "history": []})
    def test_page_counts_theorems_once_and_preserves_failed_history(self, inventory):
        from pathlib import Path
        from tempfile import TemporaryDirectory
        import json
        from paperlane import render

        job = dict(self.job, title="Topic", path="lean", checked_at="2026-12-29T10:00:00+00:00",
                   run="https://github.com/pragyaangaur/paperlane/actions/runs/123/attempts/1",
                   outcome="timeout", rows=[], id="a"*64)
        second = dict(job, id="b"*64, outcome="inspected", targets={"OAI.Geometry.A": ["OAI.a", "OAI.b"]},
                      rows=[dict(name="OAI.a", status="standard", axioms=[]),
                            dict(name="OAI.b", status="gap", axioms=["sorryAx"])])
        with TemporaryDirectory() as tmp, patch.object(labs, "load", return_value={"checks": [job, second]}):
            root = Path(tmp)
            render.lab_reports(root, "https://example.org", "2026-12-29")
            data = json.loads((root / "lean/v1/labs.json").read_text())
            self.assertEqual(data["totals"], dict(targeted=2, inspected=2, standard=1, extra_axioms=0, gaps=1))
            self.assertEqual(data["latest"][0]["new_names"], ["OAI.b"])
            self.assertTrue((root / "lean/v1/labs" / (job["id"] + ".json")).is_file())
            page = (root / "labs.html").read_text()
            self.assertIn("Uses sorryAx", page)
            header = page.split("</header>", 1)[0]
            self.assertIn('<a href="labs.html" aria-current="page">labs</a>', header)
            self.assertEqual(header.count('aria-current="page"'), 1)
            nested = render.page("Check", "", "../../", "test", active="checks")
            self.assertEqual(nested.count('<a href="../../labs.html">labs</a>'), 2)
            inventory.return_value["current"] = {
                labs.OPENAI: {"repo": labs.OPENAI, "commit": "e"*40, "targets": {"A": 3}, "tracked": {"lean": "f"*40}}}
            render.lab_reports(root, "https://example.org", "2026-12-30")
            updated = json.loads((root / "lean/v1/labs.json").read_text())
            self.assertEqual(updated["latest"], [])
            self.assertEqual(updated["pending"], {"A": 3})
            self.assertEqual(updated["publishers"][labs.OPENAI]["pending"], 3)
            self.assertEqual(updated["publishers"][labs.OPENAI]["incomplete"], 0)
            self.assertEqual(data["publishers"][labs.OPENAI]["gaps"], 1)
            self.assertEqual((updated["totals"]["inspected"], updated["totals"]["targeted"]), (0, 3))
            self.assertEqual(len(updated["earlier_receipts"]), 2)
            inventory.return_value["current"][labs.OPENAI].update(targets={"A": 2}, tracked={"lean": second["tree"]})
            late = dict(job, tree="f"*40, id="c"*64)
            with patch.object(labs, "load", return_value={"checks": [job, second, late]}):
                render.lab_reports(root, "https://example.org", "2026-12-30")
            result = json.loads((root / "lean/v1/labs.json").read_text())
            self.assertEqual(result["latest"][0]["id"], second["id"])
            self.assertEqual(result["pending"], {})
            self.assertEqual(len(result["earlier_receipts"]), 2)

    @patch("paperlane.labs.discover", return_value=[])
    def test_watch_does_not_announce_the_baseline_or_rebuild_docs(self, discover):
        from paperlane import labwatch
        import json
        commit = "a" * 40
        names = ["One", "Two"]

        def get(url):
            if url.endswith("commits/main"):
                return json.dumps({"sha": commit})
            if "git/trees" in url:
                return json.dumps({"tree": [{"type": "tree", "path": "lean", "sha": "b"*40}]})
            return "".join(f"    - comparator_config: test.json\n      declaration: {n}\n" for n in names)

        baseline = labwatch.changes(labs.OPENAI, {}, get)
        self.assertEqual((baseline["total"], baseline["added"]), (2, 0))
        self.assertIsNone(labwatch.changes(labs.OPENAI, baseline, get))
        commit = "c" * 40
        self.assertFalse(labwatch.changes(labs.OPENAI, baseline, get)["needs_check"])
        names[:] = ["One", "Three"]
        delta = labwatch.changes(labs.OPENAI, baseline, get)
        self.assertEqual((delta["added"], delta["removed"]), (1, 1))

    @patch.dict(labs.AREAS, {}, clear=True)
    def test_new_topic_detection_excludes_the_old_inventory(self):
        import hashlib
        entries = [
            ("OAI.Previous", "OAI/Topology/Previous/Main"),
            ("OAI.New", "OAI/Topology/New/Main"),
            ("OAI.Tiling", "OAI/Geometry/Tiling/Main"),
            ("OAI.Unknown", "OAI/Unreviewed/Other"),
        ]
        body = "\n  main_results:\n" + "".join(
            f"    - comparator_config: X.json\n      declaration: {name}\n      file: {file}.lean\n"
            for name, file in entries)
        targets = labs.openai_targets(body, {hashlib.sha256(b"OAI.Previous").hexdigest()})
        self.assertEqual(set(targets), {"OAI/Topology/New", "OAI/Geometry/Tiling"})
        folders = labs.anthropic_folders({"ricci-flow", "unreviewed", "../tiling"})
        self.assertIn("ricci-flow", folders)
        self.assertNotIn("unreviewed", folders)
        self.assertNotIn("../tiling", folders)

    def test_deployment_only_requests_a_scan_for_changed_heads(self):
        import json
        from paperlane import labwatch
        current = {repo: dict(commit="a"*40) for repo in (labs.OPENAI, labs.ANTHROPIC)}
        data = {"current": current}
        def read(url):
            self.assertTrue(url.endswith("/commits/main"))
            return json.dumps(dict(sha="a"*40))
        self.assertFalse(labwatch.changed_head(data, read))
        current[labs.ANTHROPIC]["commit"] = "b"*40
        self.assertTrue(labwatch.changed_head(data, read))
        with self.assertRaises(ValueError):
            labwatch.changed_head(data, lambda url: '{"sha":"invalid"}')

    def test_release_summary_excludes_rechecks_and_stale_trees(self):
        from paperlane import labwatch
        before = {"selected": {"A": ["old"], "B": ["moved"]}}
        after = {"A": ["old", "moved", "new"], "C": ["fresh"], "D": ["other"]}
        self.assertEqual(labwatch.additions(labs.OPENAI, {}, after), {})
        delta = labwatch.additions(labs.OPENAI, before, after)
        self.assertEqual(delta, {"A": ["new"], "C": ["fresh"], "D": ["other"]})
        self.assertEqual(labwatch.additions(labs.ANTHROPIC, before, after)["A"], ["moved", "new"])
        release = dict(repo=labs.OPENAI, commit="3"*40, tracked={"lean": self.job["tree"]},
                       additions=delta, previous="2"*40)
        a = dict(self.job, path="lean", receipt="receipt",
                 rows=[dict(name="old", status="standard"), dict(name="new", status="gap")])
        c = dict(a, topic="C", rows=[])
        d = dict(a, topic="D", tree="0"*40, rows=[dict(name="other", status="standard")])
        result = labwatch.report(release, [a, c, d])
        self.assertEqual([result[k] for k in ("targeted", "inspected", "standard", "gap", "incomplete", "pending")],
                         [3, 1, 0, 1, 1, 1])
        self.assertIsNone(result["rows"][-1]["receipt"])

    @patch("paperlane.labs.discover")
    def test_scan_pins_one_publisher(self, discover):
        discover.return_value = [self.job]
        self.assertEqual(labs.release_jobs(labs.OPENAI, "1"*40), [self.job])
        discover.assert_called_once_with(labs.OPENAI, commit="1"*40)
        for repo, rev in [("both", "1"*40), ("unknown", ""), (labs.ANTHROPIC, "main")]:
            with self.assertRaises(ValueError):
                labs.release_jobs(repo, rev)

    def test_failed_head_does_not_hide_other_lab(self):
        from paperlane import labwatch
        def read(url):
            if labs.OPENAI in url:
                raise OSError("unavailable")
            return '{"sha":"' + "a"*40 + '"}'
        self.assertTrue(labwatch.changed_head({"current": {}}, read))

    def test_rss_separates_repeat_checks_from_new_names(self):
        import xml.etree.ElementTree as ET
        from paperlane import render
        a = dict(self.job, title="A & B", checked_at="2026-12-29T07:40:00+00:00",
                 baseline=True, outcome="timeout", rows=[], id="a"*64, receipt="https://example.org/a")
        b = dict(a, commit="3"*40, baseline=False, checked_at="2026-12-29T08:00:00+00:00",
                 targets={"Example": ["old", "new"]}, outcome="inspected", id="b"*64,
                 rows=[dict(name="old", status="standard"), dict(name="new", status="gap")],
                 receipt="https://example.org/b")
        c = dict(b, commit="4"*40, checked_at="2026-12-29T09:00:00+00:00",
                 id="c"*64, receipt="https://example.org/c")
        releases = [dict(repo=labs.OPENAI, commit=a["commit"], baseline=True),
                    dict(repo=labs.OPENAI, commit=b["commit"], additions={"A": ["new"]})]
        rss = ET.fromstring(render.lab_feed([a, b, c], releases, "https://example.org"))
        latest, changed, initial = rss.findall("channel/item")
        self.assertIn("Repeat check", latest.findtext("title"))
        self.assertIn("A & B", changed.findtext("title"))
        self.assertEqual(changed.findtext("guid"), b["receipt"])
        self.assertIn("1 newly listed", changed.findtext("title"))
        self.assertIn("0 used only standard axioms", changed.findtext("description"))
        self.assertIn("Baseline · Incomplete", initial.findtext("title"))
        retry = dict(c, commit=b["commit"])
        rss = ET.fromstring(render.lab_feed([a, b, retry], releases, "https://example.org"))
        titles = [item.findtext("title") for item in rss.findall("channel/item")]
        self.assertIn("Repeat check", titles[0])
        self.assertEqual(sum("newly listed" in title for title in titles), 1)
