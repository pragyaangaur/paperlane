"""Separate reports and badges for shared repositories."""
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from paperlane import badge, hexagon, leancheck, projects, render
from tests.test_hexagon import work, NOW
from tests.test_paperlane import sample_day, build_result


class ProjectTests(unittest.TestCase):
    def setUp(self):
        self.sha = "c" * 40
        self.spec = dict(repo="x/y", path="second/lean", revision=self.sha,
                         url=f"https://github.com/x/y/tree/{self.sha}/second", lake="lakefile.toml")
        self.tag = "hexagon:2610.00001v1"
        self.token = projects.key(self.spec)
        self.result = dict(build_result("fails"), commit=self.sha, path="second/lean")

    def test_full_site_keeps_sibling_outcomes_independent(self):
        data = hexagon.merge({}, [work(pid="2610.00001")], NOW, check_github=False)
        data["papers"][0]["signals"].update(github=[dict(repo="x/y", lean=True, discovery_url=self.spec["url"])], lean_repo=True)
        main = build_result("builds")
        real = leancheck.load

        def load(file):
            if str(file) == "data/project-links.json":
                return {self.tag: self.spec}
            if str(file) == f"data/scoped/{self.token}.json":
                return {"x/y": self.result}
            return real(file)

        with tempfile.TemporaryDirectory() as tmp, patch.object(leancheck, "load", side_effect=load):
            render.build([sample_day()], tmp, "https://example.org/paperlane", built_dt=NOW, lean={"x/y": main}, hex_data=data)
            folder = Path(tmp) / "lean"
            reports = [json.loads((folder / name).read_text())["papers"]["2610.00001"]["repos"][0]
                       for name in ("papers.json", "hexagon-papers.json")]
            self.assertEqual([r["status"] for r in reports], ["builds", "fails"])
            self.assertNotEqual(reports[0]["record_url"], reports[1]["record_url"])
            for r, expected, source in zip(reports, (main, self.result), ("arxiv", "hexagon")):
                self.assertEqual(r["repo"], "x/y")
                self.assertEqual((folder / source / "2610.00001.svg").read_text(), badge.svg(expected))
                for field in ("record_url", "badge", "page"):
                    self.assertTrue((Path(tmp) / r[field].split("/paperlane/")[1]).exists())
            stats = json.loads((folder / "v1/stats.json").read_text())
            self.assertEqual((stats["repositories"], stats["projects"]), (1, 2))
            rows = json.loads((folder / "v1/builds.json").read_text())["builds"]
            self.assertEqual([r["record_url"] for r in rows], [r["record_url"] for r in reports])

    def test_wrong_directory_revision_or_paper_version_cannot_match(self):
        for version, patch_result in [(2, {}), (1, dict(commit="a"*40)), (1, dict(path="other"))]:
            paper = dict(id="2610.00001", source="hexagon", version=version,
                         signals={"github": [dict(repo="x/y", lean=True)]})
            results = {}
            projects.attach([dict(papers=[paper])], results, {}, {self.tag:self.spec},
                            lambda name: {"x/y": dict(self.result, **patch_result)})
            self.assertFalse(results)

    def test_matrix_deduplicates_and_skips_existing_check(self):
        with tempfile.TemporaryDirectory() as tmp:
            links = {self.tag:self.spec, "other":self.spec}
            self.assertEqual(len(projects.plan(links, Path(tmp))), 1)
            (Path(tmp) / (self.token + ".json")).touch()
            self.assertEqual(projects.plan(links, Path(tmp)), [])
            for path in ("../unsafe", "unrelated", "/absolute"):
                with self.assertRaises(ValueError):
                    projects.validate(dict(self.spec, path=path))


class FeedbackTests(unittest.TestCase):
    def test_feedback_controls_hidden_without_analytics_and_public_fallback(self):
        html = render.report_feedback("https://example.org/?a=1&b=2", "fails")
        self.assertIn("data-vote hidden", html)
        self.assertIn("data-reasons hidden", html)
        self.assertIn("Share build instructions on GitHub", html)
        self.assertIn("a=1&amp;b=2", html)

    def test_diagnosis_is_specific_to_observed_failure(self):
        self.assertEqual(render.next_step(dict(status="builds")), "")
        self.assertIn("time limit", render.next_step(dict(status="timeout")))
        self.assertIn("local path", render.next_step(dict(status="fails", reason="dependencies")))
        self.assertIn("missing", render.next_step(dict(status="fails", build_errors=["error: no such file or directory"])))
        self.assertIn("named target", render.next_step(dict(status="error", detail="lake build did not compile any project Lean modules")))
