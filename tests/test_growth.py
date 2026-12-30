import unittest
from unittest.mock import patch

from paperlane import leancheck, render


class LayoutTests(unittest.TestCase):
    def test_partial_checks_require_a_recorded_pass(self):
        from paperlane import coverage

        check = {"scope": "partial", "outcome": "passed"}
        self.assertEqual(coverage.incomplete_reason({"custom_build": check}), "partial")
        self.assertEqual(coverage.incomplete_reason({"custom_build": dict(check, outcome="failed")}), "other")
        self.assertEqual(coverage.incomplete_reason({"detail": leancheck.REPLAY_UNAVAILABLE,
                                                    "custom_build": dict(check, outcome="incomplete")}), "replay")
        self.assertEqual(coverage.incomplete_reason({"detail": leancheck.NO_THEOREMS}), "theorems")
        self.assertEqual(coverage.incomplete_reason({"custom_build_requirement": {"reference": "README.md"}}), "custom")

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
            self.assertEqual(stats["paper_outcomes"], dict(builds=0, sorry=2, fails=0, timeout=0, error=0))
            self.assertEqual(stats["checked_after_explicit_links"], 2)
            self.assertEqual(stats["distinct_receipts"], 1)
            self.assertEqual(sum(stats["repository_checks_by_day"].values()), 1)
            index = json.loads((dataset / "authors.json").read_text())
            self.assertEqual(index["authors"]["A Name"], ["arxiv:2610.00001", "hexagon:2610.00001"])
            for key in index["authors"]["A Name"]:
                info = json.loads((dataset / (key.replace(":", "/") + ".json")).read_text())
                self.assertEqual(info["key"], key)
                self.assertIn("/lean/records/", info["projects"][0]["record_url"])

            stopped = dict(r, status="error", detail="the build machine stopped before the build finished")
            render.public_overview(root, entries, {"x/y": stopped}, {}, {}, "https://example.org", r["checked_at"][:10])
            incomplete = json.loads((dataset / "stats.json").read_text())
            self.assertEqual(incomplete["incomplete_project_reasons"], {"runner": 1})
            self.assertEqual(incomplete["paper_outcomes"]["error"], 2)
            page = (root / "stats.html").read_text()
            self.assertEqual(leancheck.reported_detail(stopped), leancheck.MISSING_BUILD_RESULT)
            self.assertEqual(stopped["detail"], "the build machine stopped before the build finished")
            self.assertIn("No usable build result received · 1", page)
            self.assertIn('href="lean/x/y.html"', page.split('id="incomplete-projects"', 1)[1].split("</ul>", 1)[0])

            entries[1][0]["arxiv_id"] = "2610.00001v3"
            entries.append((dict(entries[1][0], id="2610.00002", arxiv_id="2610.00001"), {}))
            entries.append((dict(entries[1][0], id="2610.00003", arxiv_id="bad-id"), {}))
            entries.append((dict(entries[1][0], id="2610.00004", signals={"github": []}), {}))
            render.public_overview(root, entries, {"x/y": r}, {"x/y": [r]}, {}, "https://example.org", r["checked_at"][:10])
            stats = json.loads((dataset / "stats.json").read_text())
            self.assertEqual((stats["checked"], stats["checked_after_explicit_links"], stats["distinct_receipts"]), (4, 2, 1))
            linked = json.loads((dataset / "hexagon/2610.00001.json").read_text())
            self.assertEqual(linked["arxiv_id"], "2610.00001v3")
            both = dict(paper, source="arxiv", signals={"github": [{"repo": "x/y"}, {"repo": "x/z"}]})
            for status in ("builds", "fails", "timeout", "error"):
                other = dict(build_result(status), repo="x/z")
                single = dict(both, id="2610.00005", signals={"github": [{"repo": "x/z"}]})
                render.public_overview(root, [(both, {}), (single, {})], {"x/y": r, "x/z": other},
                                       {}, {}, "https://example.org", r["checked_at"][:10])
                stats = json.loads((dataset / "stats.json").read_text())
                self.assertEqual(sum(stats["paper_outcomes"].values()), stats["checked"])
                self.assertEqual(stats["paper_outcomes"][status], 2 if status=="builds" else 1)
                self.assertEqual(stats["with_gaps"], 1)
            self.assertNotIn("arxiv_id", json.loads((dataset / "hexagon/2610.00003.json").read_text()))


class SimilarityTests(unittest.TestCase):
    def test_review_ranking_does_not_publish_or_confuse_numbers(self):
        from paperlane import similarity
        import copy
        papers = {
            "arxiv:1": dict(title="Earlier work", status=["builds"], repos=[{"repo": "x/erdos-216"}, {"repo": "x/erdos-2160"}]),
            "hexagon:2": dict(title="Erdős problem 216 in Lean 4", status=["unlocated"], repos=[])}
        before = copy.deepcopy(papers)
        lead, = similarity.review(papers)
        self.assertEqual([c["repo"] for c in lead["candidates"]], ["x/erdos-216"])
        self.assertEqual(papers, before)
        self.assertEqual(similarity.terms("Lužar–Soták in Lean 4"), {"luzar", "sotak"})

    def test_review_filters_private_repositories(self):
        from paperlane import similarity
        papers = {"arxiv:1": dict(title="Some graph coloring bounds in Lean", status=["unlocated"], repos=[])}
        with patch.object(similarity, "github", return_value={"items": [{"full_name":"x/graph-coloring-bounds","private":True}]}), patch.object(similarity.time,"sleep"):
            self.assertFalse(list(similarity.review(papers, 1)))


class DeclarationSummaryTests(unittest.TestCase):
    def test_only_count_current_positive_matches(self):
        from paperlane.render import declaration_summary
        old = dict(current_version=False, results=[dict(declaration_found=True)])
        self.assertEqual(declaration_summary([old]), "")
        current = dict(current_version=True, results=[dict(declaration_found=v) for v in (True, False, None)])
        self.assertIn("1 of 3 mapped declarations", declaration_summary([old, current]))

class BacklogTests(unittest.TestCase):
    def test_shared_projects_preserve_recent_and_oldest(self):
        papers = [dict(id=i, signals={"github": [dict(repo="a/"+k, lean=True)]})
                  for i,k in enumerate("abcdefgffh")]
        jobs = leancheck.plan_hexagon([{"papers": papers}], {}, limit=5)
        self.assertEqual([j["repo"] for j in jobs], ["a/a","a/b","a/c","a/f","a/h"])
        papers[-2]["signals"]["github"][0]["linked_revision"] = "a"*40
        jobs = leancheck.plan_hexagon([{"papers": papers}], {}, limit=5)
        self.assertEqual(jobs[3]["repo"], "a/d")

class EvidenceTests(unittest.TestCase):
    def test_compare_only_known_like_for_like_failures(self):
        from paperlane.coverage import comparison
        old = dict(status="builds", checked_at="2025-10-01", commit="a"*40, path="foo")
        new = dict(status="fails", checked_at="2025-11-01", commit="b"*40, path="foo")
        self.assertTrue(comparison(new, [old])["possible_regression"])
        self.assertIsNone(comparison(new, [dict(old, path="other")]))
        self.assertIsNone(comparison(dict(new, status="builds"), [old]))
        for change in ({"status":"timeout"}, {"status":"error"}, {"commit":"a"*40}):
            self.assertFalse(comparison(dict(new, **change), [old])["possible_regression"])
        old.pop("path")
        self.assertFalse(comparison(new, [old])["possible_regression"])

    def test_downloads(self):
        from paperlane.coverage import snapshots
        from pathlib import Path
        import tempfile, json, csv, hashlib
        rows = [dict(source="hexagon", id="2612.01000", repo="a/b", status="sorry",
                     toolchain=" =danger", sorries=2, license={"spdx": "MIT"})]
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            manifest = snapshots(root, rows, "rev")
            raw = (root / "builds.json").read_bytes()
            self.assertEqual(manifest["builds.json"]["sha256"], hashlib.sha256(raw).hexdigest())
            self.assertEqual(json.loads(raw)["builds"], rows)
            self.assertEqual(next(csv.DictReader((root / "builds.csv").read_text().splitlines()))["toolchain"], "' =danger")

    def test_comparison_panel_prioritizes_actual_flags(self):
        comparison = dict(possible_regression=False, explanation="Timeout", checked_at="2026-12-19")
        html = render.comparison_panel({"a/b":comparison, "c/d":dict(comparison, possible_regression=True)})
        self.assertIn("1 possible regression · 1 inconclusive", html)
        self.assertLess(html.index("lean/c/d.html"), html.index("lean/a/b.html"))
        self.assertEqual(render.comparison_panel({}), "")

    def test_unresolved_revisions_are_not_queued(self):
        from paperlane import coverage, render
        link = dict(repo="a/b", lean=True, revision_unresolved=True)
        self.assertEqual(render.project_status("a/b", None, {}, link), "unmatched")
        self.assertEqual(coverage.backlog([{"status":"queued"}], [link]), "review")
        self.assertEqual(coverage.backlog([], []), "unlocated")

    def test_footnotes_and_supplements_skip_bibliography(self):
        from paperlane.supplements import references
        direct, deposits, profiles = references(
            "\\footnote{https://github.com/\na/b} https://github.com/person\n"
            "References\nhttps://github.com/other/work\nSupplementary Material\n"
            "https://doi.org/10.5281/zenodo.123456")
        self.assertEqual(direct, {"a/b"})
        self.assertEqual(deposits, {"123456"})
        self.assertIn("person", profiles)

    def test_missing_code_prompt_links_only_public_paper_metadata(self):
        from paperlane import render
        from urllib.parse import parse_qs, urlsplit
        import html, re
        paper = dict(links={"abs": "https://hexagonmath.org/abs/2612.01000v2"})
        for status in ("unmatched", "unlocated"):
            note = render.paper_check_note(paper, "hexagon:2612.01000v2", [status])
            self.assertIn("public GitHub issue", note)
            query = parse_qs(urlsplit(html.unescape(re.search('href="([^"]+)"', note)[1])).query)
            self.assertIn("hexagon:2612.01000v2", query["title"][0])
            self.assertIn(paper["links"]["abs"], query["body"][0])
            self.assertIn("project folder", query["body"][0])
            self.assertNotIn("green badge", note)
        for status in ("queued", "source-only", "error", "fails", "timeout", "sorry"):
            self.assertEqual(render.paper_check_note(paper, "hexagon:2612.01000v2", [status]), "")
        self.assertIn("green badge", render.paper_check_note(paper, "hexagon:2612.01000v2", ["builds"]))

    def test_scholarly_metadata_does_not_end_script(self):
        from paperlane import render
        import re, json
        paper = dict(source="hexagon", id="2612.01000", title="A </script> B", version=2,
                     links={"abs":"https://example.org/article"}, authors=["Author"], signals={"github":[]})
        html = render.catalogue_paper_html(paper, {}, {}, "https://example.org", "2026-12-27")
        data = json.loads(re.search(r'<script type="application/ld\+json">(.*?)</script>', html)[1])
        self.assertIn("hexagon:2612.01000v2", re.search(r"<title>(.*?)</title>", html)[1])
        self.assertIn("hexagon:2612.01000v2", data["name"])
        self.assertEqual(data["about"]["headline"], paper["title"])
        self.assertEqual(data["about"]["identifier"], "hexagon:2612.01000v2")

    def test_standalone_replay_is_bound_to_commit_and_every_module(self):
        repo = "catgpp/triple-balance-18"
        sha = "85630e12470a33ffaf928d741999828f8547111d"
        recipe = leancheck.custom_build_recipe(repo, sha, "")
        self.assertTrue(recipe["standalone"])
        self.assertIsNone(leancheck.custom_build_recipe(repo, "a"*40, ""))
        result = dict(repo=repo, commit=sha, status="builds", path="")
        self.assertIsNone(leancheck.clean(result))
        result["custom_build"] = dict(outcome="passed", verified_modules=recipe["modules"][:-1])
        self.assertEqual(leancheck.clean(result)["status"], "error")
        result["custom_build"]["verified_modules"] = recipe["modules"]
        self.assertEqual(leancheck.clean(result)["status"], "builds")

    def test_resolved_pin_wins_over_same_revision_bare_link(self):
        def paper(version, **details):
            return dict(id="2612.00001", version=version,
                        signals={"github":[dict(repo="a/b", lean=True, **details)]})
        sha = "d"*40
        papers = [paper(2), paper(2, linked_revision=sha, lean_paths=["sub/lean-toolchain"]), paper(1)]
        days = [{"source":"rss","papers":papers[:1]}, {"source":"arxiv","papers":papers[1:]}]
        leancheck.canonicalize(days, {})
        self.assertEqual(leancheck.plan(days, {}), [dict(repo="a/b", path="sub", revision=sha)])
        self.assertNotIn("linked_revision", papers[2]["signals"]["github"][0])

    def test_historical_counts_only_use_links_in_the_snapshot(self):
        from scripts.coverage_history import stats
        paper = dict(id="2612.00005", version=1, title="Test", authors=[],
                     signals=dict(mentions_lean=True, github=[]))
        files = {"days/2026-12-27.json": dict(date="2026-12-27", papers=[paper]),
                 "lean.json":{"x/y":dict(status="builds", repo="x/y")}}
        self.assertEqual(stats(files), dict(listed=1,checked=0,clean=0))
        paper["signals"]["github"] = [dict(repo="x/y", lean=True)]
        self.assertEqual(stats(files), dict(listed=1,checked=1,clean=1))

    def test_lake_error_prefix_and_dependency_diagnostics(self):
        self.assertEqual(leancheck.failure_reason("error: Solution.lean:1:0: cannot import module"), ("lean", 1))
        self.assertEqual(leancheck.failure_reason("error: mathlib: package directory not found: xyz"), ("dependencies", 0))
        self.assertEqual(leancheck.failure_reason("error: no such file or directory (error code: 2) file: A.lean"), ("setup", 0))

    def test_do_not_guess_sibling_projects_or_lose_literal_pin(self):
        paths = [f"{name}/{file}" for name in ("foo", "bar") for file in ("lean-toolchain", "lakefile.toml")]
        link = dict(repo="a/b", lean=True, lean_paths=paths)
        self.assertIsNone(leancheck.linked_project(link))
        results = {"a/b": dict(status="builds", path="bar", commit="c"*40)}
        self.assertIsNone(leancheck.linked_result(link, results))
        self.assertIsNone(leancheck.linked_result(dict(link, project_hint="foo"), results))
        self.assertEqual(leancheck.linked_result(dict(link, project_hint="bar"), results), results["a/b"])
        self.assertEqual(leancheck.linked_project(dict(link, project_hint="bar")), "bar")
        self.assertEqual(leancheck.linked_project(dict(link, lean_paths=paths+["lean-toolchain","lakefile.toml"])), "")
        link["discovery_url"] = "https://github.com/a/b/tree/" + "c"*40 + "/bar"
        jobs = leancheck.plan([{"papers":[{"signals":{"github":[link]}}]}], {})
        self.assertEqual(jobs, [dict(repo="a/b", path="bar", revision="c"*40)])

    def test_resolution_reconciles_only_identical_unresolved_release_links(self):
        url = "https://github.com/a/b/tree/v1/paper"
        unpinned = dict(repo="a/b", lean=True, discovery_url=url, revision_unresolved=True)
        pinned = dict(repo="a/b", lean=True, discovery_url=url, linked_revision="f"*40, project_hint="paper")
        other = dict(unpinned, discovery_url=url.replace("/v1/", "/v2/"))
        papers = [dict(id="2601.12345", version=1, signals={"github":[g]}) for g in (unpinned, pinned, other)]
        leancheck.canonicalize([dict(papers=papers)], {})
        self.assertEqual(papers[0]["signals"]["github"][0], pinned)
        self.assertEqual(papers[2]["signals"]["github"][0], other)

    def test_earlier_bare_link_cannot_leak_into_source_export_or_report(self):
        old = dict(repo="a/b", lean=True)
        new = dict(old, linked_revision="c"*40)
        results = {"a/b": dict(status="builds", path="", commit="d"*40)}
        days = [dict(date=f"2026-12-0{n}", papers=[dict(id="2612.12345", version=n,
                     title="Example", signals={"github":[g]})]) for n, g in enumerate((old, new), 1)]
        self.assertEqual(render.matched_papers(results, days), {"a/b":[]})
        self.assertEqual(render.lean_by_arxiv(results, days, "https://example.org", "")["papers"], {})

    def test_skip_repeating_empty_build_until_something_changes(self):
        days = [dict(papers=[dict(signals={"github":[dict(repo="x/y", lean=True)]})])]
        results = {"x/y":dict(status="error", commit="a"*40, path="", tries=1,
                              detail="no Lean source files in the selected Lake project")}
        self.assertFalse(leancheck.plan(days, results))
        self.assertEqual(len(leancheck.plan(days, results, force={"x/y"})), 1)

    def test_submodules_only_for_reviewed_revision(self):
        from pathlib import Path
        from tempfile import TemporaryDirectory
        from unittest.mock import Mock
        repo = "EvSorensen/kpz-fixed-point-shocks"
        commit = "0499eae6ebf3ac20b3d21e6938559f66090fd5f2"
        with TemporaryDirectory() as tmp, patch.object(leancheck, "sh_retry", return_value=0) as run, \
                patch.object(leancheck.subprocess, "run", return_value=Mock(stdout=commit)), \
                patch.object(leancheck, "build_project", return_value=None):
            leancheck.run(repo, "", Path(tmp))
            command = run.call_args.args[0]
            self.assertIn("--recursive", command)
            self.assertIn("--checkout", command)
            self.assertNotIn("--remote", command)
            self.assertIn("protocol.allow=never", command)
        row = dict(repo=repo, path="", status="builds", commit=commit, recursive_submodules=True)
        self.assertTrue(leancheck.clean(row)["recursive_submodules"])
        self.assertNotIn("recursive_submodules", leancheck.clean(dict(row, commit="a"*40)))

    def test_prior_registry_tool_links_do_not_generate_build_jobs(self):
        paper = dict(id="2612.05828", source="hexagon", signals={"github":[
            dict(repo="PalomarRegistry/PalomarSubmission", lean=True),
            dict(repo="ad-he-nx/ordinal-sums-lean", lean=True)]})
        days = leancheck.canonicalize([dict(source="hexagon", papers=[paper])], {})
        self.assertEqual(leancheck.plan(days, {}), [dict(repo="ad-he-nx/ordinal-sums-lean", path="")])


class ExampleTests(unittest.TestCase):
    def test_published_examples_follow_current_verdict(self):
        row = dict(example=True, source="hexagon", id="2612.06327", page="p/test.html", status=["sorry"])
        self.assertIn('href="p/test.html"', render.check_examples([row]))
        self.assertNotIn("Builds with gaps", render.check_examples([dict(row, status=["builds"])]))
        self.assertEqual("", render.check_examples([dict(row, example=False), dict(row, status=["sorry", "fails"])]))


class ChangeTests(unittest.TestCase):
    def test_scope_and_missing_counts(self):
        earlier = dict(repo="a/b", status="sorry", path="", checked_at="2026-12-01", sorries=3,
                       depends_on_sorry=True, axioms=["Custom.<Assumption>"], theorems=12)
        current = dict(earlier, status="builds", checked_at="2026-12-02", sorries=0,
                       depends_on_sorry=False, axioms=[], theorems=15)
        history = [leancheck.snapshot(earlier), leancheck.snapshot(current)]
        html = render.changes_html(current, history)
        for text in ["12 → 15", "True → False", "3 → 0", "Custom.&lt;Assumption&gt;", "2026-12-01"]:
            self.assertIn(text, html)
        for change in [dict(path=None), dict(path="lean"), dict(build_targets=["Main"]),
                       dict(custom_build={"commands": [["bash", "check"]]}), dict(repo="b/c")]:
            self.assertEqual("", render.changes_html(dict(current, **change), history))
        self.assertNotIn("12 →", render.changes_html(dict(current, axioms=None), history))
        self.assertNotIn("3 →", render.changes_html(dict(current, status="fails"), history))
        self.assertEqual("", render.changes_html(current, [earlier]))


class StudyTests(unittest.TestCase):
    def test_fixed_denominators_and_consistency(self):
        from paperlane import reproduction
        data = reproduction.load()
        self.assertEqual(sum(data["outcomes"].values()), data["receipts"])
        self.assertEqual(data["receipts"], 1167)
        self.assertEqual(data["outcomes"]["builds"], 1007)
        self.assertEqual(sum(s["checked"] for s in data["sources"].values()), 1583)
        self.assertEqual(sum(data["failures"].values()), data["outcomes"]["fails"])
        self.assertEqual(sum(data["incomplete"].values()), data["outcomes"]["error"])
        self.assertIn("86.3%", reproduction.article(data))
        with self.assertRaises(ValueError):
            reproduction.summarize([dict(record_url="a", status="builds"), dict(record_url="a", status="sorry")], {})


class DiscoveryMetadataTests(unittest.TestCase):
    def test_search_metadata_handles_untrusted_titles(self):
        import json
        title = 'A </script><b>title</b>'
        markup = render.structured_data("WebPage", name=title)
        self.assertEqual(markup.count("</script>"), 1)
        self.assertEqual(json.loads(markup.split(">", 1)[1].split("</script>")[0])["name"], title)
        self.assertIn('noindex,follow', render.check_html("https://example.org", "2026-12-28"))
        self.assertIn('application/zip', render.dataset_metadata("https://example.org"))

    def test_source_directory_links_only_checked_records(self):
        from pathlib import Path
        from tempfile import TemporaryDirectory
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            rows = [dict(id=str(i), html=f"<p>paper-{i}</p>", source="arxiv", checked_at="2026-12-28") for i in range(76)]
            rows.append(dict(id="0", source="hexagon", html="pending", checked_at=""))
            render.check_directory(root, rows, "https://example.org", "2026-12-28")
            self.assertIn("arxiv-checks-2.html", (root / "arxiv-checks-1.html").read_text())
            self.assertNotIn("pending", (root / "hexagon-checks-1.html").read_text())


class ProofModuleTests(unittest.TestCase):
    def test_named_statements_can_contain_the_actual_proof(self):
        import tempfile
        from pathlib import Path
        with tempfile.TemporaryDirectory() as folder:
            file = Path(folder) / "Statements.lean"
            file.write_text("theorem t : True := by trivial\n")
            self.assertEqual(leancheck.statement_files(folder), {})
            file.write_text("theorem t : True := by sorry\ntheorem u : True := by trivial\n")
            self.assertEqual(leancheck.statement_files(folder), {})
            file.write_text("theorem t : True := by sorry\n@[simp] theorem u : True := by\n  sorry\n")
            self.assertEqual(leancheck.statement_files(folder), {"Statements.lean": 2})
            file.write_text("theorem t : True := by\n  have u : True := by sorry\n  exact u\n")
            self.assertEqual(leancheck.statement_files(folder), {})

    def test_documented_targets_are_pinned(self):
        repo = "sascha2718/lean-brownian-images"
        sha = leancheck.load(leancheck.CURATED_DOCUMENTATION)[repo]["commit"]
        self.assertEqual(leancheck.documented_targets(repo, sha, ""), ["BrownianImages", "Solution"])
        self.assertEqual(leancheck.documented_targets(repo, sha, "nested"), [])
        self.assertEqual(leancheck.documented_targets(repo, "a"*40, ""), [])


class ScopeReviewTests(unittest.TestCase):
    def test_zero_observed_theorems_is_distinct_from_unknown(self):
        from tests.test_paperlane import build_result
        raw = build_result("builds")
        self.assertEqual(leancheck.clean(dict(raw, theorems=0))["status"], "error")
        self.assertEqual(leancheck.clean(dict(raw, theorems=None))["status"], "builds")

    def test_template_override_is_revision_specific(self):
        k = "aguevara22/gluon-knot-lean"
        sha = leancheck.load(leancheck.CURATED_DOCUMENTATION)[k]["commit"]
        folder = "CORNER_LAWS_FOCUSED_20260912/lean"
        self.assertEqual(leancheck.proof_directory(k, sha, folder), "CORNER_LAWS_FOCUSED_20260912/work/lean")
        self.assertEqual(leancheck.proof_directory(k, "0"*40, folder), folder)
        self.assertEqual(leancheck.proof_directory(k, sha, "other"), "other")


class InspectionScriptTests(unittest.TestCase):
    def test_large_module_sets_do_not_generate_deep_lean_lists(self):
        modules = [f"Paper.Chapter{i}" for i in range(3000)]
        script = leancheck.axiom_script(modules)
        self.assertIn('splitOn " "', script)
        self.assertIn('import Paper.Chapter2999\n', script)
        self.assertNotIn('`Paper.Chapter2999', script)
        self.assertIn("PAPERLANE_ROW_UNAVAILABLE", script)

    def test_older_lean_totals_need_a_successful_fresh_run(self):
        import tempfile
        from pathlib import Path
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            log = root / "build.log"
            def run(command, cwd, timeout, log):
                script = (cwd / command[-1]).read_text()
                if "collectAxioms" in script:
                    log.write_text("error: unknown identifier 'collectAxioms'\nPAPERLANE_THEOREMS 42\n")
                    return 1
                self.assertNotIn("PAPERLANE_THEOREM_TOTAL", script)
                log.write_text("PAPERLANE_THEOREMS 3\nPAPERLANE_AXIOM sorryAx\n")
                return exit_code
            for exit_code in (0, 1):
                with patch.object(leancheck, "sh", side_effect=run) as shell:
                    count, _, note = leancheck.check_axioms(root, log, modules=["Proof"])
                    self.assertEqual(shell.call_count, 2)
                    self.assertLessEqual(shell.call_args_list[1].kwargs["timeout"], shell.call_args_list[0].kwargs["timeout"])
                    self.assertEqual(count, None if exit_code else 3)
                    self.assertEqual(leancheck.sorry_dependency_from(log), None if exit_code else True)
                    self.assertIsNone(leancheck.theorem_report_from(log))
                    self.assertIn("totals", note)

    def test_large_projects_never_silently_drop_modules(self):
        import tempfile
        from pathlib import Path
        with tempfile.TemporaryDirectory() as tmp, patch.object(leancheck, "MAX_MODULES", 1):
            root = Path(tmp)
            lib = root / ".lake/build/lib/lean"
            lib.mkdir(parents=True)
            for name in ("A", "B"):
                (lib / (name + ".olean")).touch()
            with patch.object(leancheck, "sh") as shell:
                count, axs, note = leancheck.check_axioms(root, root / "build.log")
                shell.assert_not_called()
                self.assertEqual((count, axs), (None, None))
                self.assertIn("2 modules", note)

    def test_omitted_row_keeps_report_incomplete(self):
        text = "PAPERLANE_THEOREM_TOTAL 2\nPAPERLANE_ROW_UNAVAILABLE\n"
        text += 'PAPERLANE_THEOREM_ROW {"name":"one","statement":"True","axioms":[]}\nPAPERLANE_THEOREM_DONE\n'
        report = leancheck.parse_theorem_report(text)
        self.assertEqual([r["name"] for r in report["rows"]], ["one"])
        self.assertFalse(report["complete"])


class PublicEvidenceTests(unittest.TestCase):
    def test_citation_correction_preserves_links_and_yields_to_real_results(self):
        from pathlib import Path
        from tempfile import TemporaryDirectory
        with TemporaryDirectory() as tmp:
            out = Path(tmp)
            (out / "p").mkdir()
            active = out / "p/2601.12345.html"
            active.write_text("current evidence")
            render.reviewed_citations(out, ["arxiv:2601.12345", "arxiv:2601.99999"],
                                      {"2601.12345"}, "https://example.org", "2026-12-28")
            self.assertEqual(active.read_text(), "current evidence")
            corrected = (out / "p/2601.99999.html").read_text()
            self.assertIn('content="noindex,follow"', corrected)
            self.assertIn('check.html?paper=arxiv%3A2601.99999', corrected)
            self.assertNotIn('run=1', corrected)
            self.assertIn('https://arxiv.org/abs/2601.99999', (out / "p/2601.99999.md").read_text())

    def test_duplicate_search_titles_are_compared_as_readable_text(self):
        from pathlib import Path
        from tempfile import TemporaryDirectory
        from scripts.verify_site import verify_search
        with TemporaryDirectory() as tmp:
            site = Path(tmp)
            (site / "lean/v1").mkdir(parents=True)
            base = "https://example.org/"
            (site / "lean/v1/manifest.json").write_text('{"base_url": "https://example.org/"}')
            (site / "check.html").write_text('<meta name="robots" content="noindex">')
            (site / "sitemap.xml").write_text(f'<urlset><loc>{base}</loc><loc>{base}other.html</loc></urlset>')
            for path, url, title in [("index.html", base, "A &amp; B"), ("other.html", base+"other.html", "A  &#38; B")]:
                (site / path).write_text(f'<title>{title}</title><link rel="canonical" href="{url}">'
                    '<meta name="description" content="Report">'
                    f'<script type="application/ld+json">{{"url":"{url}"}}</script>')
            with self.assertRaisesRegex(ValueError, "duplicate page title"):
                verify_search(site)

    def test_receipt_reports_sorry_and_inspection_scope(self):
        html = render.axioms_html(dict(theorems=2, axioms=[], depends_on_sorry=True,
                                       axiom_note="Project totals only. <test>"))
        self.assertIn("sorryAx", html)
        self.assertIn("Project totals only. &lt;test&gt;", html)
        self.assertNotIn("only the standard three", html)
        self.assertIn("not checked", render.axioms_html(dict(axioms=None)))
        self.assertIn("sorryAx", render.axioms_html(dict(axioms=["Extra"], depends_on_sorry=True)))

    def test_misdirected_citation_is_rejected(self):
        import hashlib
        import json
        from pathlib import Path
        import tempfile
        from scripts.verify_site import verify_papers

        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            api = root / "lean/v1"
            (api / "arxiv").mkdir(parents=True)
            base = "https://example.org/paperlane/"
            key = "arxiv:2612.00001"
            record = b'{"result":{"status":"builds"}}'
            name = hashlib.sha256(record).hexdigest() + ".json"
            (root / name).write_bytes(record)
            (api / "manifest.json").write_text(json.dumps({"base_url": base}))
            (root / "sitemap.xml").write_text(f'<urlset><url><loc>{base}paper.html</loc></url></urlset>')
            (root / "paper.html").write_text("Report")
            (root / "badge.svg").write_text("<svg/>")
            (root / "paper.md").write_text(f"{base}paper.html {base}{name} https://arxiv.org/abs/2612.00001")
            (root / "citation.html").write_text(base + name)
            project = dict(status="builds", record_url=base+name, citation_url=base+"citation.html",
                           report="paper.html", badge="badge.svg")
            paper = dict(key=key, id="2612.00001", source="arxiv", page=base+"paper.html", title="Title",
                         version=1, stage="checked", source_url="https://arxiv.org/abs/2612.00001", projects=[project])
            (api / "arxiv/2612.00001.json").write_text(json.dumps(paper))
            (root / "lean/catalogue.json").write_text(json.dumps({"papers": {key: paper}}))
            (root / "check-index.json").write_text(json.dumps({"papers": {key: dict(paper, page="paper.html")}}))
            stats = dict(checked=1, clean=1, distinct_receipts=1, checked_after_explicit_links=1,
                         paper_outcomes=dict(builds=1, sorry=0, fails=0, timeout=0, error=0))
            (api / "stats.json").write_text(json.dumps(dict(stats, checked=2)))
            with self.assertRaisesRegex(ValueError, "Coverage totals"):
                verify_papers(root)
            (api / "stats.json").write_text(json.dumps(stats))
            self.assertEqual(verify_papers(root), 1)
            (root / "citation.html").write_text(base + "other.json")
            with self.assertRaisesRegex(ValueError, "wrong receipt"):
                verify_papers(root)


class NestedComparatorTests(unittest.TestCase):
    def test_match_source_folder_and_compiled_solution(self):
        import json
        from pathlib import Path
        import tempfile
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            src = root / "palomar/Entry"
            src.mkdir(parents=True)
            (root / "lakefile.toml").write_text('[[lean_lib]]\nname="Pkg"\nsrcDir="palomar"\n')
            (src / "comparator.json").write_text(json.dumps(dict(challenge_module="Entry.Challenge",
                solution_module="Entry.Solution", theorem_names=["Entry.answer"])))
            (src / "Challenge.lean").write_text("theorem answer : True := by sorry\n")
            (src / "Solution.lean").write_text("theorem answer : True := by trivial\n")
            self.assertEqual(leancheck.mapped_declarations([], root), ["Entry.answer"])
            warning = "warning: palomar/Entry/Challenge.lean:1:0: declaration uses `sorry`"
            self.assertEqual(leancheck.challenge_sorries(root, warning), 1)
            def inspect(command, cwd, timeout, log):
                log.write_text("PAPERLANE_THEOREMS 1\n")
                return 0
            with patch.object(leancheck, "sh", side_effect=inspect):
                for modules in [["Entry.Solution", "Entry.Challenge"], ["Entry.Challenge"]]:
                    leancheck.check_axioms(root, root / "build.log", modules=modules)
                    script = (root / ".paperlane_axioms.lean").read_text()
                    self.assertEqual("import Entry.Challenge" in script, "Entry.Solution" not in modules)
            (src / "Solution.lean").unlink()
            self.assertEqual(list(leancheck.nested_challenges(root)), [])


class CheckpointReportTests(unittest.TestCase):
    def test_staged_report_separates_named_check_and_build_scope(self):
        from tests.test_paperlane import build_result
        result = dict(build_result("builds"), staged_build={
            "checkpoint_run": "https://example.org/run", "audit": "lean/Audit.lean",
            "theorem": "Example.main", "type": "Example.Claim", "axioms": ["propext"]})
        page = render.lean_repo_html(result, [], [], "https://example.org", "2026-12-29")
        self.assertIn("resumed stage only", page)
        self.assertIn("Example.main", page)
        self.assertIn("Example.Claim", page)
        self.assertIn("exceeded the module limit", page)
        self.assertNotIn("staged_build", leancheck.clean(result))


class LongRetryTests(unittest.TestCase):
    def test_recheck_pinned_timeout_after_waiting_for_manual_build(self):
        job = dict(repo="x/y", path="lean", revision="a"*40)
        old = dict(status="timeout", path="lean", requested_commit=job["revision"], minutes=90)
        self.assertTrue(leancheck.long_retry_due(job, old))
        for change in (dict(status="builds"), dict(minutes=300), dict(long_tried=True),
                       dict(requested_commit="b"*40), dict(path="other")):
            self.assertFalse(leancheck.long_retry_due(job, dict(old, **change)))
        self.assertTrue(leancheck.long_retry_due({"repo": "x/y"}, {"status": "timeout"}))
        self.assertFalse(leancheck.long_retry_due(job, None))
