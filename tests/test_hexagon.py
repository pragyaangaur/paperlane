"""Offline tests for the public Hexagon API adapter."""
import hashlib
import json
import tempfile
import unittest
from pathlib import Path
from datetime import datetime, timedelta, timezone
from unittest.mock import patch

from paperlane import hexagon, leancheck, render
from tests.test_paperlane import sample_day, build_result


NOW = datetime(2026, 12, 24, 12, tzinfo=timezone.utc)


def work(pid="2612.00420", version=1, published="2026-12-24T10:00:00Z", **kw):
    return {"identifier": pid, "versionNumber": version, "title": "A Lean result", "abstract": "Lean 4 proof.",
            "comments": "Code: https://github.com/Example/Theorem", "subject": "math.CO",
            "crossListSubjects": ["math.NT"], "authors": [{"name": "A. Contributor"}],
            "authorshipMode": "no-human-author-claimed", "humanUnderstanding": "some", "publishedAt": published,
            "status": "published", "license": "CC BY 4.0", "arxivId": "2612.00420v2", **kw}


class HexagonTest(unittest.TestCase):
    def test_api_cursor_and_cutoff(self):
        pages = iter([
            {"works": [work()], "page": {"has_more": True, "next_cursor": "cursor+A"}},
            {"works": [work("2612.00001", published="2026-12-20T10:00:00Z")], "page": {"has_more": True}},
        ])
        urls = []
        def get(url):
            urls.append(url)
            return next(pages)
        self.assertEqual(len(hexagon.read_works(NOW - timedelta(days=1), get, lambda _: None)), 1)
        self.assertIn("cursor=cursor%2BA", urls[1])

    def test_normalise(self):
        p = hexagon.normalise(work())
        self.assertEqual((p["source"], p["id"], p["arxiv_id"]), ("hexagon", "2612.00420", "2612.00420v2"))
        self.assertEqual(p["links"]["abs"], "https://hexagonmath.org/abs/2612.00420v1")
        self.assertEqual(p["math_categories"], ["math.CO", "math.NT"])
        self.assertEqual(p["authors"], ["A. Contributor"])
        self.assertEqual(p["abstract"], "Lean 4 proof.")
        restricted = work(); restricted["license"] = "All rights reserved"
        self.assertIsNone(hexagon.normalise(restricted)["abstract"])

    def test_tags_keep_separate_trees_and_retry_unresolved_links(self):
        def tagged(i):
            return dict(work(pid=f"2612.0000{i}"),
                        comments=f"https://github.com/Example/Theorem/releases/tag/v{i}")
        def tree(repo, cache, token, revision, hint):
            return dict(repo=repo, status="ok", lean=True, lean_paths=[(revision or "HEAD") + "/lakefile.toml"])
        def refs(path, token):
            return {"sha": path[-1] * 40}
        raw = [tagged(1), tagged(2)]
        with patch("paperlane.signals.lean_check", side_effect=tree) as check:
            with patch("paperlane.discovery.github_json", side_effect=OSError):
                failed = hexagon.merge({}, raw, NOW)
                self.assertTrue(all(p["signals"]["github"][0]["revision_unresolved"] for p in failed["papers"]))
            with patch("paperlane.discovery.github_json", side_effect=refs):
                fixed = hexagon.merge(failed, raw, NOW)
                for paper in fixed["papers"]:
                    row = paper["signals"]["github"][0]
                    self.assertNotIn("revision_unresolved", row)
                    self.assertEqual(row["linked_revision"], paper["id"][-1] * 40)
                    self.assertEqual(row["lean_paths"], [row["linked_revision"] + "/lakefile.toml"])
                self.assertEqual(hexagon.merge(fixed, raw, NOW), fixed)
                self.assertEqual(check.call_count, 4)
                moved = hexagon.merge(fixed, [dict(tagged(2), identifier=tagged(1)["identifier"])], NOW)
                self.assertTrue(all(p["signals"]["github"][0]["linked_revision"] == "2"*40 for p in moved["papers"]))

    def test_merge_keeps_lean_works_and_canonical_repositories(self):
        result = {"repo": "example/theorem", "status": "ok", "lean": True, "lean_paths": ["lean-toolchain"]}
        with patch("paperlane.signals.lean_check", return_value=result) as check:
            data = hexagon.merge({}, [work()], NOW, {"example/theorem": {}})
            self.assertEqual(check.call_args.args[0], "example/theorem")
            same = hexagon.merge(data, [work()], NOW + timedelta(hours=1), {"example/theorem": {}})
            self.assertEqual(same, data)
            self.assertEqual(check.call_count, 1)
        aged = hexagon.merge(data, [], NOW + timedelta(days=30))
        self.assertIsNone(aged["papers"][0]["abstract"])
        self.assertTrue(aged["papers"][0]["signals"]["lean_repo"])
        self.assertEqual(hexagon.days(data)[0]["papers"][0]["signals"]["github"][0]["repo"], "example/theorem")

    def test_old_pinned_record_and_namespace(self):
        old = work(published="2026-11-01T00:00:00Z")
        data = hexagon.merge({}, [old], NOW, check_github=False, pin=True)
        self.assertTrue(data["papers"][0]["pinned"])
        self.assertEqual(hexagon.days(data)[0]["date"], "2026-11-01")
        self.assertEqual(hexagon.merge(data, [], NOW + timedelta(days=30)), data)

    def test_hexagon_planning_and_evidence_backfill(self):
        data = hexagon.merge({}, [work()], NOW, check_github=False)
        data["papers"][0]["signals"]["github"] = [{"repo": "x/y", "lean": True, "lean_paths": ["lean/lean-toolchain"]}]
        self.assertEqual(leancheck.plan_hexagon(hexagon.days(data), {}), [{"repo": "x/y", "path": "lean"}])
        self.assertEqual(leancheck.plan_hexagon(hexagon.days(data), {}, skip={"x/y"}), [])
        old = {"repo": "x/y", "status": "builds", "checked_at": "2026-11-01T00:00:00Z", "path": "lean"}
        self.assertEqual(leancheck.plan_evidence({"x/y": old}), [{"repo": "x/y", "path": "lean"}])
        self.assertEqual(leancheck.plan_evidence({"x/y": dict(old, theorem_report=None, external_inputs=None)}), [])

    def test_hexagon_url_follows_highest_matched_version(self):
        paper = hexagon.normalise(work(pid="2610.00001"))
        paper["signals"] = {"github": [{"repo": "x/y", "lean": True}]}
        revised = dict(paper, version=2, links={"abs": "https://hexagonmath.org/abs/2610.00001v2"})
        for pair in ([paper, revised], [revised, paper]):
            days = [{"date": "2026-12-27", "papers": pair}]
            entry = render.lean_by_source({"x/y": build_result("builds")}, days, "https://example.org", "", source="hexagon")["papers"]["2610.00001"]
            self.assertEqual(entry["url"], revised["links"]["abs"])
            self.assertEqual(entry["repos"][0]["linked_version"], 2)

    def test_render_source_namespaces_and_shared_repo(self):
        data = hexagon.merge({}, [work(pid="2610.00001")], NOW, check_github=False)
        hp = data["papers"][0]
        hp["signals"].update(github=[{"repo": "x/y", "lean": True}], lean_repo=True)
        result = {"x/y": build_result("builds")}
        with tempfile.TemporaryDirectory() as tmp:
            render.build([sample_day()], tmp, "https://example.org/paperlane", built_dt=NOW, lean=result, hex_data=data)
            out = Path(tmp)
            manifest = json.loads((out / "lean/v1/manifest.json").read_text())
            raw = (out / "lean/v1/builds.jsonl").read_bytes()
            self.assertEqual(manifest["sha256"], hashlib.sha256(raw).hexdigest())
            self.assertEqual((manifest["rows"], manifest["repositories"]), (2, 1))
            rows = [json.loads(line) for line in raw.splitlines()]
            self.assertEqual([r["source"] for r in rows], ["arxiv", "hexagon"])
            self.assertEqual(rows[0]["record_url"], rows[1]["record_url"])
            self.assertTrue((out / rows[0]["record_url"].split("/paperlane/")[1]).exists())
            self.assertIsNone(rows[0]["license"])
            arxiv = json.loads((out / "lean/papers.json").read_text())["papers"]
            hex_data = json.loads((out / "lean/hexagon-papers.json").read_text())["papers"]
            self.assertEqual(arxiv["2610.00001"]["arxiv"], "2610.00001")
            self.assertEqual(hex_data["2610.00001"]["hexagon"], "2610.00001")
            self.assertNotIn("arxiv", hex_data["2610.00001"])
            self.assertTrue((out / "lean/arxiv/2610.00001.svg").is_file())
            self.assertTrue((out / "lean/hexagon/2610.00001.svg").is_file())
            page = (out / "lean/x/y.html").read_text()
            self.assertIn("title=Correction+for+x%2Fy", page)
            self.assertIn("lean%2Frecords%2Fx%2Fy", page)
            self.assertIn("title=Correction+for+hexagon%3A2610.00001v1", (out / "p/hexagon-2610.00001.html").read_text())
            self.assertIn("arXiv:2610.00001", page)
            self.assertIn("hexagon:2610.00001", page)
            self.assertIn("p/hexagon-2610.00001.html", page)
            self.assertIn("https://hexagonmath.org/abs/2610.00001v1", (out / "p/hexagon-2610.00001.html").read_text())
            self.assertIn("p/hexagon-2610.00001.html", (out / "checks.html").read_text())
            self.assertIn("lean:hexagon:2610.00001", (out / "feed.xml").read_text())
            self.assertIn("lean:hexagon:2610.00001", (out / "lean/hexagon-feed.xml").read_text())
            self.assertNotIn("hexagon:2610.00001", (out / "latest.json").read_text())

    def test_catalogue_initial_html_is_bounded(self):
        papers = [hexagon.normalise(work(pid=f"2612.{i:05d}")) for i in range(1, 106)]
        for p in papers:
            p["signals"] = {"mentions_lean": True, "github": [{"repo": "x/y", "lean": True}]}
        entries = render.catalogue_papers(hexagon.days({"papers": papers}))
        results = {"x/y": build_result("builds")}
        cards = render.catalogue_cards(entries, results)
        page = render.catalogue_html(entries, results, "https://example.org", "2026-12-24 12:00 UTC", cards)
        self.assertEqual(len(cards), 105)
        self.assertEqual(page.count('class="catalog-row simple-row"'), 20)
        self.assertEqual(render.home_html(cards, "https://example.org", "2026-12-24 12:00 UTC").count('class="catalog-row simple-row"'), 3)
        self.assertIn("105 papers", page)
        self.assertTrue(any("2612.00105" in card["search"] for card in cards))
