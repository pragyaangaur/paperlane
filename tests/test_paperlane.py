"""Offline tests. Run with `python -m unittest` from the project folder."""

import json
import tempfile
import unittest
from datetime import date
from pathlib import Path
from unittest.mock import patch, Mock

from paperlane import arxiv, badge, leancheck, licenses, render, signals
from paperlane.categories import math_categories

FIXTURES = Path(__file__).parent / "fixtures"


class RssTest(unittest.TestCase):
    def setUp(self):
        self.day, self.items = arxiv.parse_rss((FIXTURES / "math.rss").read_bytes())

    def test_date_and_types(self):
        self.assertEqual(self.day, date(2026, 10, 23))
        self.assertEqual([i["announce_type"] for i in self.items], ["new", "cross", "replace"])

    def test_ids_and_versions(self):
        self.assertEqual([(i["id"], i["version"]) for i in self.items], [("2610.31212", 1), ("2610.31638", 1), ("math/0601001", 3)])

    def test_fields(self):
        first = self.items[0]
        self.assertEqual(first["authors"], ["Ada Lovelace", "Emmy Noether"])
        self.assertTrue(first["abstract"].startswith("We prove a theorem."))
        self.assertEqual(self.items[1]["categories"], ["cs.CC", "math.CO"])

    def test_empty_feed(self):
        empty = b"<rss version='2.0'><channel><pubDate>Sat, 24 Oct 2026 00:00:00 -0400</pubDate></channel></rss>"
        self.assertEqual(arxiv.parse_rss(empty)[1], [])


class SignalTest(unittest.TestCase):
    def test_exact_author_link_only_applies_to_the_named_revision(self):
        paper = {"id": "2612.00001", "version": 2, "source": "hexagon"}
        url = "https://github.com/a/b/tree/" + "b" * 40 + "/lean"
        def links(p):
            return signals.compute(p, {}, check_github=False, extra={"hexagon:2612.00001v2": [url]})["code_links"]
        self.assertEqual(links(paper), [url])
        self.assertFalse(links(dict(paper, version=1)))
        self.assertFalse(links(dict(paper, source="arxiv")))

    def test_links_trimmed(self):
        text = "Code at https://github.com/foo/bar). See (github.com/a/b.git), and http://example.org/x."
        self.assertEqual(signals.find_links(text), ["https://github.com/foo/bar", "https://github.com/a/b.git", "https://example.org/x"])

    def test_github_repo(self):
        self.assertEqual(signals.github_repo("https://github.com/a/b.git"), "a/b")
        self.assertEqual(signals.github_repo("https://github.com/a/b/tree/main/lean"), "a/b")
        self.assertIsNone(signals.github_repo("https://github.com/a"))
        self.assertIsNone(signals.github_repo("https://github.com/orgs/x"))
        self.assertIsNone(signals.github_repo("https://gitlab.com/a/b"))

    def test_lean_mentions(self):
        yes = ["machine-verified in Lean~4.", "A Lean 4 formalization", "uses Mathlib", "formalized in Lean."]
        no = ["a lean proof", "Leanne Smith", "lean manufacturing"]
        for t in yes:
            self.assertTrue(signals.LEAN_RE.search(t), t)
        for t in no:
            self.assertFalse(signals.LEAN_RE.search(t), t)

    def test_compute_without_network(self):
        paper = {"abstract": "See https://github.com/x/y.", "comments": None, "announce_type": "replace", "version": 2}
        s = signals.compute(paper, {}, check_github=False)
        self.assertEqual(s["code_links"], ["https://github.com/x/y"])
        self.assertTrue(s["new_version"])
        self.assertFalse(s["lean_repo"])

    def test_math_categories(self):
        self.assertEqual(math_categories(["cs.IT", "math-ph", "math.CO", "cs.CC", "math.CO"]), ["math.IT", "math.MP", "math.CO"])


def sample_day():
    def paper(aid, kind, cats, links=None, lean=False):
        p = {
            "id": aid, "version": 1, "announce_type": kind, "title": f"Title {aid} with $x^2$",
            "authors": ["A. Author", "B. Author"], "abstract": "An abstract & more.", "comments": None,
            "journal_ref": None, "doi": None, "primary_category": cats[0], "categories": cats,
            "license": None, "published": None, "updated": None,
        }
        p["math_categories"] = math_categories(cats)
        p["links"] = {"abs": f"https://arxiv.org/abs/{aid}v1", "pdf": f"https://arxiv.org/pdf/{aid}v1"}
        p["signals"] = {
            "code_links": links or [], "other_links": [], "mentions_lean": lean, "new_version": kind == "replace",
            "github": [{"repo": "x/y", "status": "ok", "lean": True, "lean_paths": ["lean-toolchain"]}] if lean else [],
            "lean_repo": lean, "journal_ref": False,
        }
        return p

    return {
        "schema": 1, "date": "2026-10-23", "source": "rss", "fetched_at": "2026-10-23T02:05:00Z",
        "papers": [
            paper("2610.00001", "new", ["math.CO"], ["https://github.com/x/y"], lean=True),
            paper("2610.00002", "cross", ["cs.CC", "math.CO"]),
            paper("2610.00003", "replace", ["math.NT"]),
        ],
    }


class RenderTest(unittest.TestCase):
    def test_old_lean_papers_remain_available(self):
        old = dict(sample_day(), date="2026-07-01", papers=[sample_day()["papers"][0] | {"id": "2607.00001"}])
        with tempfile.TemporaryDirectory() as tmp:
            render.build([sample_day(), old], tmp, "https://example.org/paperlane/")
            out = Path(tmp)
            self.assertFalse((out / "days/2026-07-01.html").exists())
            self.assertTrue((out / "p/2607.00001.html").exists())
            self.assertIn("arxiv:2607.00001", (out / "lean/catalogue.json").read_text())

    def test_build(self):
        with tempfile.TemporaryDirectory() as tmp:
            render.build([sample_day()], tmp, "https://example.org/paperlane/")
            out = Path(tmp)
            for name in ["index.html", "checks.html", "check.html", "check-index.json", "about.html", "latest.json", "feed.xml", "llms.txt", "lean/catalogue.json",
                         "assets/app.js", "p/2610.00001.md", "p/2610.00001.html", "404.html", "sitemap.xml"]:
                self.assertTrue((out / name).exists(), name)
            self.assertFalse((out / "p/2610.00003.md").exists())
            self.assertFalse((out / "latest-titles.md").exists())
            self.assertFalse((out / "hexagon.json").exists())
            home = (out / "index.html").read_text()
            self.assertIn('id="paper-link"', home)
            self.assertNotIn('id="catalog-q"', home)
            self.assertIn('id="catalog-q"', (out / "checks.html").read_text())
            self.assertIn("Waiting to check", (out / "p/2610.00001.html").read_text())
            self.assertNotIn("Title 2610.00003", home)
            data = json.loads((out / "lean/catalogue.json").read_text())
            self.assertEqual(data["papers"]["arxiv:2610.00001"]["page"], "https://example.org/paperlane/p/2610.00001.html")
            self.assertEqual(data["papers"]["arxiv:2610.00001"]["status"], ["queued"])
            self.assertTrue((out / "p/2610.00001.md").read_text().startswith("# Title 2610.00001"))
            self.assertEqual((out / "feed.xml").read_text().count("<item>"), 0)
            self.assertIn("https://example.org/paperlane/lean/catalogue.json", (out / "llms.txt").read_text())

    def test_tex_text(self):
        self.assertEqual(render.tex_text("Lax--Wendroff and A---B <i>"), "Lax\u2013Wendroff and A\u2014B &lt;i&gt;")
        self.assertEqual(render.tex_text("x -- y"), "x -- y")


if __name__ == "__main__":
    unittest.main()


def build_result(status, sorries=0):
    return {"repo": "x/y", "path": "", "commit": "a" * 40, "toolchain": "leanprover/lean4:v4.35.0", "status": status,
            "sorries": sorries, "seconds": 90, "detail": "", "checked_at": "2026-10-23T08:00:00Z"}


class LeanCheckTest(unittest.TestCase):
    def test_successful_command_without_compiled_proof_modules_is_incomplete(self):
        result = leancheck.clean(dict(build_result("builds"), axiom_note="no compiled modules were found"))
        self.assertEqual(result["status"], "error")
        self.assertIn("no compiled proof modules", result["detail"])

    def test_project_dir(self):
        self.assertEqual(leancheck.project_dir(["lean-toolchain", "lakefile.toml"]), "")
        self.assertEqual(leancheck.project_dir(["a/b/lean/lakefile.toml", "a/b/lean/lean-toolchain", "a/lean-toolchain"]), "a/b/lean")
        self.assertEqual(leancheck.project_dir(["lean/lakefile.lean"]), "lean")
        paths = ["lean/demo/lean-toolchain", "lean/demo/lakefile.toml", "lean/environment/lean-toolchain", "lean/environment/lakefile.toml"]
        self.assertEqual(leancheck.project_dir(paths), "lean/environment")
        self.assertEqual(leancheck.project_dir(paths, "lean/demo/Target.lean"), "lean/demo")

    def test_plan(self):
        day = sample_day()
        self.assertEqual(leancheck.plan([day], {}), [{"repo": "x/y", "path": ""}])
        self.assertEqual(leancheck.plan([day], {"x/y": build_result("builds")}), [])
        self.assertEqual(len(leancheck.plan([day], {"x/y": build_result("builds")}, force={"x/y"})), 1)
        # A check that could not run is tried again, up to MAX_TRIES times in all.
        self.assertEqual(len(leancheck.plan([day], {"x/y": dict(build_result("error"), tries=1)})), 1)
        self.assertEqual(leancheck.plan([day], {"x/y": dict(build_result("error"), tries=3)}), [])

    def test_scoped_results_do_not_spend_retry_slots(self):
        day = sample_day()
        for fields in ({"custom_build_requirement": {"description": "setup"}},
                       {"custom_build": {"scope": "partial", "outcome": "passed"}}):
            result = {"x/y": dict(build_result("error"), tries=1, **fields)}
            self.assertEqual(leancheck.plan([day], result), [])
            self.assertEqual(len(leancheck.plan([day], result, force={"x/y"})), 1)
        failed = dict(build_result("error"), custom_build={"scope": "partial", "outcome": "incomplete"})
        self.assertEqual(len(leancheck.plan([day], {"x/y": failed})), 1)

    def test_compilation_needs_a_repository_revision(self):
        for status in ("builds", "sorry"):
            for commit in (None, "bad", "a" * 39):
                result = leancheck.clean(dict(build_result(status), commit=commit))
                self.assertEqual(result["status"], "error")
                self.assertIn("Git commit", result["detail"])

    def test_clean_rejects_bad_results(self):
        self.assertIsNone(leancheck.clean({"repo": "x/y", "status": "proved"}))
        self.assertIsNone(leancheck.clean({"repo": "../etc", "status": "builds"}))
        r = leancheck.clean(dict(build_result("sorry", 3), commit="nope", detail="<script>x</script>"))
        self.assertIsNone(r["commit"])
        self.assertNotIn("<", r["detail"])

    def test_axioms(self):
        out = "PAPERLANE_THEOREMS 4\nPAPERLANE_AXIOM propext\nPAPERLANE_AXIOM sorryAx\nPAPERLANE_AXIOM myAx\nPAPERLANE_AXIOM t3._native.native_decide.ax_1_1\n"
        self.assertEqual(leancheck.parse_axioms(out), (4, ["myAx", "t3._native.native_decide.ax_1_1"]))
        self.assertEqual(leancheck.parse_axioms("error"), (None, None))
        script = leancheck.axiom_script(["Demo", "Demo.A"])
        self.assertIn("import Demo.A", script)
        self.assertIn("`Demo.A", script)
        r = leancheck.clean(dict(build_result("builds"), theorems=4, axioms=["myAx", "propext", "bad name;"], axiom_note="x<y"))
        self.assertEqual((r["theorems"], r["axioms"]), (4, ["myAx"]))
        self.assertNotIn("<", r["axiom_note"])
        self.assertIsNone(leancheck.clean(build_result("builds"))["axioms"])

    def test_standalone_modules_keep_duplicate_names_and_sorry_dependency(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            log = root / "build.log"
            def run(command, cwd, timeout, log):
                script = (cwd / ".paperlane_axioms.lean").read_text()
                if "import First" in script and "import Second" in script:
                    log.write_text("conflicting declarations")
                    return 1
                first = "import First" in script
                ax = "propext" if first else "sorryAx"
                row = {"name": "same", "statement": "True" if first else "False", "axioms": [ax]}
                log.write_text(f"PAPERLANE_THEOREMS 3\nPAPERLANE_DECLS 1 2 0 0\nPAPERLANE_AXIOM {ax}\n"
                               f"PAPERLANE_THEOREM_TOTAL 1\nPAPERLANE_THEOREM_ROW {json.dumps(row)}\nPAPERLANE_THEOREM_DONE\n")
                return 0
            with patch.object(leancheck, "sh", side_effect=run):
                summary = leancheck.check_axioms(root, log, modules=["First", "Second"])
            self.assertEqual(summary, (6, [], "Inspected 2 modules separately"))
            self.assertTrue(leancheck.sorry_dependency_from(log))
            self.assertEqual(leancheck.declarations_from(log)["definitions"], 4)
            report = leancheck.theorem_report_from(log)
            self.assertTrue(report["complete"])
            self.assertEqual([r["module"] for r in report["rows"]], ["First", "Second"])
            self.assertEqual(leancheck.clean_theorem_report(report), report)
            html = render.theorem_report_html({"theorem_report": report})
            self.assertIn("First · same", html)
            self.assertIn("Second · same", html)
            limit = leancheck.MAX_SEPARATE_MODULES
            names = ["First", "Second"] + [f"Standalone{i}" for i in range(limit - 2)]
            with patch.object(leancheck, "sh", side_effect=run) as commands:
                result = leancheck.check_axioms(root, log, modules=names)
                self.assertEqual(result, (3 * limit, [], f"Inspected {limit} modules separately"))
                self.assertEqual(commands.call_count, limit + 1)
                self.assertEqual(leancheck.theorem_report_from(log)["separate_modules"], names)
                commands.reset_mock()
                result = leancheck.check_axioms(root, log, modules=names + ["Extra"])
                self.assertIsNone(result[0])
                self.assertEqual(commands.call_count, 1)
            self.assertIn("theorem-Second:same", html)

    def test_failed_module_does_not_publish_partial_summary(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            log = root / "build.log"
            def fail(command, cwd, timeout, log):
                log.write_text("PAPERLANE_THEOREMS 3\nPAPERLANE_DECLS 1 2 0 0\nPAPERLANE_THEOREM_TOTAL 1\n")
                return 1
            with patch.object(leancheck, "sh", side_effect=fail) as run:
                self.assertEqual(leancheck.check_axioms(root, log, modules=["A", "B"])[:2], (None, None))
                self.assertEqual(run.call_count, 2)
            self.assertIsNone(leancheck.sorry_dependency_from(log))
            self.assertIsNone(leancheck.theorem_report_from(log))
            self.assertIsNone(leancheck.declarations_from(log))

    def test_paper_card_distinguishes_unmatched_revision_from_waiting(self):
        paper = {"signals": {"github": [{"repo": "x/y", "linked_revision": "b" * 40}]}}
        self.assertIn("Waiting to check", render.paper_project_cards(paper, {}))
        html = render.paper_project_cards(paper, {"x/y": build_result("builds")})
        self.assertIn("No matching check", html)
        self.assertIn("No matching check", render.catalogue_links(paper, {"x/y": build_result("builds")}))
        self.assertNotIn("Copy badge", html)

    def test_theorem_report(self):
        text = ('PAPERLANE_THEOREM_TOTAL 2\n'
                'PAPERLANE_THEOREM_ROW {"name":"Demo.a","statement":"True","axioms":[]}\n'
                'PAPERLANE_THEOREM_ROW {"name":"Demo.b","statement":"False","axioms":["sorryAx","custom"]}\n'
                'PAPERLANE_THEOREM_DONE\n')
        report = leancheck.parse_theorem_report(text)
        self.assertTrue(report["complete"])
        self.assertEqual(report["rows"][1]["axioms"], ["custom", "sorryAx"])
        self.assertFalse(leancheck.parse_theorem_report(text.split("PAPERLANE_THEOREM_DONE")[0])["complete"])
        result = leancheck.clean(dict(build_result("builds"), theorem_report=report))
        self.assertEqual(result["theorem_report"], report)
        rendered = render.theorem_report_html(result)
        self.assertIn('id="theorem-Demo.b"', rendered)
        self.assertIn('class="theorem-tools" hidden', rendered)
        self.assertEqual(rendered.count('class="proof-gap"'), 1)
        self.assertIn("Axiom dependencies: custom, sorryAx", rendered)
        self.assertIsNone(leancheck.parse_theorem_report("no report"))
        alias = leancheck.clean_theorem_report({"total": 1, "complete": True, "rows": [
            {"name": "Demo.main", "statement": "Demo.Statement", "expanded_statement": "∀ (P : Prop), P → P", "axioms": []}]})
        self.assertEqual(alias["rows"][0]["expanded_statement"], "∀ (P : Prop), P → P")
        self.assertTrue(alias["expanded_types_collected"])
        self.assertFalse(report["expanded_types_collected"])
        self.assertEqual(leancheck.clean_theorem_report(alias), alias)
        self.assertIn("Unfolded theorem type", render.theorem_report_html({"theorem_report": alias}))

    def test_author_mapping(self):
        mapping = [{"source": "arxiv", "id": "2610.00001", "version": 1,
                    "results": [{"label": "Theorem 1", "declaration": "Demo.main"},
                                {"label": "Lemma 2", "declaration": "Demo.missing"}]}]
        report = {"total": 1, "selection": "author-prioritised", "complete": True,
                  "rows": [{"name": "Demo.main", "statement": "True", "axioms": []}]}
        r = leancheck.clean(dict(build_result("builds"), paper_mappings=mapping, theorem_report=report))
        m, = leancheck.paper_mapping(r, "arxiv", "2610.00001", 2)
        self.assertFalse(m["current_version"])
        self.assertEqual([row["declaration_found"] for row in m["results"]], [True, False])
        self.assertEqual(leancheck.paper_mapping(r, "hexagon", "2610.00001", 1), [])
        self.assertIn('"Demo.main"', leancheck.axiom_script(["Demo"], leancheck.mapped_declarations(r["paper_mappings"])))
        self.assertEqual(leancheck.clean_mappings([{"source": "arxiv", "id": "../evil", "version": 1, "results": []}]), [])

    def test_numbered_source_links_scope_and_counts(self):
        version = 1
        p = sample_day()["papers"][0]
        mapping = [{"source": "arxiv", "id": p["id"], "version": version,
                    "scope": "The main theorem is assumed; certificates are external.",
                    "results": [{"label": "Theorem 1", "declaration": "Demo.main", "source_path": "Demo/Main.lean", "source_line": 42},
                                {"label": "Theorem 2", "declaration": "Demo.other", "source_path": "../bad.lean", "source_line": 3}]}]
        r = leancheck.clean(dict(build_result("builds"), commit="a" * 40, paper_mappings=mapping,
                                 theorems=251, declarations={"theorems": 90, "definitions": 94, "types": 5, "axioms": 0}))
        m, = leancheck.paper_mapping(r, "arxiv", p["id"], version)
        self.assertEqual(m["results"][0]["source_url"], "https://github.com/x/y/blob/" + "a" * 40 + "/Demo/Main.lean#L42")
        self.assertIsNone(m["results"][1]["source_url"])
        self.assertIsNone(m["results"][0]["declaration_found"])
        p["version"] = version
        p["signals"]["github"][0]["build"] = r
        self.assertIn("#L42", render.single_mapping_html(p))
        self.assertIn("#L42", render.single_mapping_md(p, "https://example.org"))
        self.assertIn("certificates are external", render.single_mapping_html(p))
        self.assertIn("90", render.theorem_count_html(r))
        self.assertIn("251", render.theorem_count_html(r))
        p["version"] = 2
        self.assertEqual(render.single_mapping_html(p), "")

    def test_documented_mapping_is_commit_scoped(self):
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "doc.json"
            mapping = {"source": "arxiv", "id": "2610.00001", "version": 1,
                       "origin": "repository-documentation", "reference": "docs/ASSUMPTIONS.md",
                       "results": [{"label": "Theorem 1", "declaration": "Demo.main"}]}
            inputs = [{"label": "Premise", "status": "assumed", "catalogue": "docs/ASSUMPTIONS.md"}]
            path.write_text(json.dumps({"x/y": {"commit": "a" * 40, "papers": [mapping], "external_inputs": inputs}}))
            found = leancheck.documented_mappings("x/y", "a" * 40, path)
            self.assertEqual(found[0]["origin"], "repository-documentation")
            self.assertIsNone(leancheck.documented_mappings("x/y", "b" * 40, path))
            self.assertEqual(leancheck.documented_inputs("x/y", "a" * 40, path)[0]["status"], "assumed")
            self.assertIsNone(leancheck.documented_inputs("x/y", None, path))

    def test_mathlib_rev(self):
        with tempfile.TemporaryDirectory() as tmp:
            m = Path(tmp) / "lake-manifest.json"
            m.write_text(json.dumps({"packages": [{"name": "batteries", "rev": "b" * 40}, {"name": "mathlib", "rev": "c" * 40}]}))
            self.assertEqual(leancheck.mathlib_rev(m), "c" * 40)
            m.write_text(json.dumps({"packages": [{"name": "batteries", "rev": "b" * 40}]}))
            self.assertIsNone(leancheck.mathlib_rev(m))
        self.assertIsNone(leancheck.mathlib_rev(Path("/nonexistent")))
        r = leancheck.clean(dict(build_result("builds"), mathlib="d" * 40))
        self.assertEqual((r["mathlib"], r["source"]), ("d" * 40, "default branch"))
        self.assertIsNone(leancheck.clean(dict(build_result("builds"), mathlib="main; rm"))["mathlib"])

    def test_unavailable_mathlib_tree_retries_only_the_manifest_pin(self):
        from unittest.mock import patch
        import tempfile
        from pathlib import Path
        sha = "a"*40
        text = f"fatal: unable to read tree ({sha})\nerror: external command 'git' exited with code 128"
        with tempfile.TemporaryDirectory() as temp, patch.object(leancheck, "sh", return_value=0) as run:
            root = Path(temp)
            log = root / "log"
            log.write_text(text)
            self.assertFalse(leancheck.recover_mathlib_tree(root, sha, log))
            (root / ".lake/packages/mathlib/.git").mkdir(parents=True)
            self.assertFalse(leancheck.recover_mathlib_tree(root, "b"*40, log))
            self.assertFalse(leancheck.recover_mathlib_tree(root, None, log))
            run.assert_not_called()
            self.assertTrue(leancheck.recover_mathlib_tree(root, sha, log))
            self.assertEqual(run.call_args.args[0][-1], sha)
            self.assertEqual(leancheck.failure_reason(text), ("dependencies", 0))
            self.assertIn(sha, leancheck.build_error_lines(text)[0])

    def test_failure_reason(self):
        self.assertEqual(leancheck.failure_reason("error: no configuration file with a supported extension"), ("setup", 0))
        self.assertEqual(leancheck.failure_reason("error: mathlib: failed to clone repository"), ("dependencies", 0))
        self.assertEqual(leancheck.failure_reason("A/B.lean:3:4: error: unknown identifier\nA/C.lean:9:1: error: x"), ("lean", 2))
        self.assertEqual(leancheck.failure_reason("Segmentation fault"), ("other", 0))
        b = leancheck.clean(dict(build_result("fails"), reason="lean", lean_errors=2))
        self.assertEqual(leancheck.label(b), "does not build: Lean reported 2 errors in the project's own files")
        self.assertEqual(leancheck.label(dict(b, reason="setup")), "does not build: the project is not set up to build")
        self.assertEqual(leancheck.label(build_result("fails")), "does not build")
        self.assertIsNone(leancheck.clean(dict(build_result("builds"), reason="lean"))["reason"])

    def test_lean_by_arxiv(self):
        day = leancheck.annotate([sample_day()], {"x/y": build_result("builds")})[0]
        res = {"x/y": dict(build_result("builds"), axioms=["myAx"], theorems=3)}
        data = render.lean_by_arxiv(res, [day], "https://b", "2026-11-18")
        (pid, e), = data["papers"].items()
        r = e["repos"][0]
        self.assertEqual((r["repo"], r["status"], r["axioms"], r["page"]), ("x/y", "builds", ["myAx"], "https://b/lean/x/y.html"))
        self.assertEqual(e["listed"], day["date"])
        self.assertEqual(render.lean_by_arxiv({}, [day], "https://b", "x")["papers"], {})
        self.assertEqual((e["url"], r["url"], r["license"]), (f"https://arxiv.org/abs/{pid}", "https://github.com/x/y", None))
        lic = {"x/y": {"spdx": "MIT", "name": "MIT License", "url": "https://github.com/x/y/blob/main/LICENSE", "checked_at": "2026-11-19T00:00:00Z"}}
        self.assertEqual(render.lean_by_arxiv(res, [day], "https://b", "x", lic)["papers"][pid]["repos"][0]["license"]["spdx"], "MIT")

    def test_declarations_and_size(self):
        self.assertEqual(leancheck.parse_declarations("PAPERLANE_DECLS 1 2 3 4\nPAPERLANE_DECLS 3 3 2 1"),
                         {"theorems": 3, "definitions": 3, "types": 2, "axioms": 1})
        self.assertIsNone(leancheck.parse_declarations("nothing"))
        r = leancheck.clean(dict(build_result("builds"), declarations={"theorems": 3, "definitions": 1, "types": 0, "axioms": 0},
                                 lean_files=2, lean_lines=14, build_seconds=30))
        self.assertEqual((r["declarations"]["theorems"], r["lean_lines"], r["build_seconds"]), (3, 14, 30))
        bad = leancheck.clean(dict(build_result("builds"), declarations={"theorems": "x"}, lean_lines=True))
        self.assertEqual((bad["declarations"], bad["lean_lines"]), (None, None))
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / "A.lean").write_text("a\nb\n")
            (Path(tmp) / ".lake").mkdir()
            (Path(tmp) / ".lake" / "B.lean").write_text("x\n")
            (Path(tmp) / "lakefile.lean").write_text("import Lake\n")
            self.assertEqual(leancheck.code_size(Path(tmp)), (1, 2))

    def test_empty_lake_project_is_not_awarded_a_build_badge(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "lean-toolchain").write_text("leanprover/lean4:v4.35.0")
            (root / "lakefile.lean").write_text("import Lake\n")
            result = {"repo": "x/y", "commit": "a" * 40}
            status, detail = leancheck.build_project(root, "", result, root / "build.log", 1,
                                                    lambda status, detail: (status, detail))
            self.assertEqual(status, "error")
            self.assertIn("no Lean source files", detail)

    def test_non_default_declared_library_is_built_after_a_noop(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "lean-toolchain").write_text("leanprover/lean4:v4.35.0")
            (root / "lakefile.toml").write_text('name = "proof"\n[[lean_lib]]\nname = "Proof"\n')
            (root / "Proof.lean").write_text("theorem t : True := trivial\n")
            lib = root / ".lake/build/lib/lean"
            lib.mkdir(parents=True)
            (lib / "Old.olean").write_bytes(b"preexisting")
            calls = []
            def build(command, **kwargs):
                calls.append(command)
                if command == ["lake", "build", "Proof"]:
                    self.assertFalse((lib / "Old.olean").exists())
                    lib.mkdir(parents=True)
                    (lib / "Proof.olean").write_bytes(b"compiled")
                return 0
            result = {"repo": "x/y", "commit": "a" * 40}
            with patch.object(leancheck, "sh_retry", return_value=0), patch.object(leancheck, "sh", side_effect=build), patch.object(leancheck, "check_axioms", return_value=(1, [], "")):
                status, _ = leancheck.build_project(root, "", result, root / "build.log", 1, lambda status, detail="": (status, detail))
            self.assertEqual(calls, [["lake", "build"], ["lake", "build", "Proof"]])
            self.assertEqual(result["build_targets"], ["Proof"])
            self.assertEqual(status, "builds")

    def test_project_with_sources_and_output_in_sibling_directory(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            project = root / "integration"
            source = root / "proof"
            project.mkdir()
            source.mkdir()
            (project / "lean-toolchain").write_text("leanprover/lean4:v4.35.0")
            (project / "lakefile.toml").write_text('name="proof"\nbuildDir="../proof/.lake/build"\n[[lean_lib]]\nname="Proof"\nsrcDir="../proof"\n')
            (source / "Proof.lean").write_text("theorem t : True := trivial")
            lib = source / ".lake/build/lib/lean"
            def build(command, **kwargs):
                if command == ["lake", "build", "Proof"]:
                    lib.mkdir(parents=True)
                    (lib / "Proof.olean").write_bytes(b"compiled")
                return 0
            result = {"repo": "x/y", "commit": "a" * 40}
            with patch.object(leancheck, "sh_retry", return_value=0), patch.object(leancheck, "sh", side_effect=build), patch.object(leancheck, "check_axioms", return_value=(1, [], "")):
                status, _ = leancheck.build_project(root, "integration", result, root / "build.log", 1, lambda status, detail="": (status, detail))
            self.assertEqual(status, "builds")
            self.assertEqual(result["lean_files"], 1)

    def test_missing_declared_library_reports_setup_error_and_excerpt(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            output = f"error: no such file or directory (error code: 2)\n  file: {root}/lean/Proof.lean\nerror: build failed\n"
            self.assertEqual(leancheck.failure_reason(output)[0], "setup")
            errors = leancheck.build_error_lines(output,root)
            self.assertIn("file: lean/Proof.lean",errors[0])
            self.assertNotIn(str(root),errors[0])

    def test_preparation_is_bound_to_reviewed_directory_and_revision(self):
        repo = "huebner21/cubic-ising-correlations"
        sha = "befdad6c30fdcced069f3ae20e60d38dc87bf104"
        self.assertEqual(leancheck.reviewed_setup(repo, sha, "Lean"), (["python3", "fetch_vitali.py"], []))
        self.assertEqual(leancheck.reviewed_setup(repo, sha, ""), (None, []))
        self.assertEqual(leancheck.reviewed_setup(repo, "a" * 40, "Lean"), (None, []))
        self.assertEqual(leancheck.reviewed_setup("weartem13/lean-pep", "c155e3c6ee6d950fe1125fe8b682f958e389bf6d", ""),
                         (None, ["env", "LEAN_NUM_THREADS=1"]))

    def test_companion_dependency_setup_is_scoped(self):
        folder = "companion/formal/project"
        for repo, sha, script in [
            ("eiwoqu/arrow-wilf-bijection", "c2e580b969ac61767fb09eb0526bb6d1db815ba9", "prepare-arrow-wilf.sh"),
            ("eiwoqu/schett-polynomials", "97557e422bb9210a8f7d562da721ec82a7b0d58e", "prepare_dependencies.py"),
        ]:
            command, prefix = leancheck.reviewed_setup(repo, sha, folder)
            self.assertTrue(command[-1].endswith(script))
            self.assertEqual(prefix, [])
            self.assertEqual(leancheck.reviewed_setup(repo, sha, ""), (None, []))
            self.assertEqual(leancheck.reviewed_setup(repo, "a" * 40, folder), (None, []))

    def test_documented_setup_is_revision_specific(self):
        repo = "alejandrozarco/kissing-number-5"
        commit = "022f0441db273266fd15e4ec5d6ee3464c8e3a23"
        recipe = leancheck.custom_build_recipe(repo, commit, "lean")
        self.assertEqual(recipe["scope"], "partial")
        self.assertEqual(recipe["commands"][0], ["./regen.sh"])
        self.assertEqual(recipe["commands"][-1][-1], "Kissing5.Statement Kissing5.Solution Kissing5.Axioms")
        self.assertIsNone(leancheck.custom_build_recipe(repo, "b" * 40, "lean"))
        repo = "alejandrozarco/thomson-n7-log"
        commit = "cb74f5496d34b3168ef6c047240dab1596259606"
        self.assertTrue(signals.unrelated({"id": "2609.22077"}, repo))
        self.assertFalse(signals.unrelated({"id": "2502.10152"}, repo))
        note = leancheck.custom_build_requirement(repo, commit, "lean")
        cleaned = leancheck.clean(dict(build_result("fails"), repo=repo, path="lean", commit=commit))
        self.assertIn("./regen.sh", cleaned["detail"])
        self.assertEqual(cleaned["detail"], note["description"])
        self.assertIsNone(leancheck.custom_build_requirement(repo, "b" * 40, "lean"))
        result = {"status": "error", "custom_build_requirement": note}
        self.assertEqual(render.result_status(result), "Custom setup required")
        self.assertEqual(badge.value(result), "setup required")

    def test_sibling_editions_match_author_manifest_and_reviewed_commits(self):
        import hashlib

        repo = "Mathematics-of-Relational-Organisation/native-dynamics-and-reachability"
        entry = leancheck.load(leancheck.CURATED_DOCUMENTATION)[repo]
        pins = entry["sibling_commits"]
        result = dict(build_result("builds"), repo=repo, path="lean", commit=entry["commit"], sibling_commits=pins)
        self.assertEqual(leancheck.clean(result)["sibling_commits"], pins)
        self.assertIsNone(leancheck.clean(dict(result, commit="f"*40)))
        self.assertIsNone(leancheck.clean(dict(result, sibling_commits={"other": "a"*40})))
        for digest in (hashlib.sha256(b"edition").hexdigest(), "0"*64):
            with tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp) / "src"
                root.mkdir()
                editions = {name: {"manifest_sha256": digest} for name in pins}
                (root / "DEPENDENCIES.json").write_text(json.dumps(editions))

                def git(command, cwd, **kwargs):
                    if command[1] == "checkout":
                        self.assertEqual(command[-1], pins[cwd.name])
                        (cwd / "SHA256SUMS").write_bytes(b"edition")
                    return 0

                with patch.object(leancheck, "sh", side_effect=git), patch.object(leancheck, "sh_retry", return_value=0):
                    prepared = leancheck.prepare_siblings(root, repo.split("/")[0], pins, root / "log")
                self.assertEqual(prepared, digest != "0"*64)

    def test_standalone_toolchain_without_checker_is_incomplete(self):
        recipe = leancheck.custom_build_recipe("macklpgr/regular-prescribed-girth",
                                               "8504fc6f55cb7095ba3ed653cddcdc6792c963d6", "")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            log = root / "build.log"
            log.touch()
            result = {}

            def compile_module(command, **kwargs):
                if "-o" in command:
                    Path(command[-2]).write_bytes(b"object")
                return 0

            with patch.object(leancheck, "sh", side_effect=compile_module), \
                    patch.object(leancheck.subprocess, "run", return_value=Mock(returncode=0, stdout=tmp)):
                outcome = leancheck.custom_verification(root, result, recipe, log, 1, lambda *args: args)
            self.assertEqual(outcome, ("error", leancheck.REPLAY_UNAVAILABLE))
            self.assertEqual(result["custom_build"]["outcome"], "incomplete")

    def test_lake_driver_requires_every_fresh_object_and_kernel_replay(self):
        repo = "joshnunley/gaussian-k-means-products"
        commit = "49c91ecd2675e832ec9c6e08b9bd8cf98bbb815c"
        recipe = leancheck.custom_build_recipe(repo, commit, "lean")
        self.assertIsNone(leancheck.custom_build_recipe(repo, "a"*40, "lean"))
        self.assertIsNone(leancheck.custom_build_recipe(repo, commit, ""))
        self.assertEqual(len(recipe["modules"]), 15)
        for mode in ("complete", "missing", "bad replay", "no checker", "source directory"):
            recipe = dict(recipe, source_root="lean" if mode == "source directory" else "",
                          fresh_replay=mode == "complete")
            with self.subTest(mode=mode), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                log = root / "build.log"
                log.touch()
                result = dict(repo=repo, commit=commit, path="lean", paper_mappings=[])
                calls = []

                def run(command, **kwargs):
                    calls.append(command)
                    if command[:3] == ["lake", "env", "lean"]:
                        if mode != "missing" or command[-1] != "FiveCells.lean":
                            Path(command[-2]).write_bytes(b"object")
                    if mode == "no checker" and "leanchecker" in command:
                        with log.open("a") as output:
                            output.write("error: toolchain does not have the binary `bin/leanchecker`")
                        return 1
                    return int(mode == "bad replay" and "leanchecker" in command and command[-1] == "FiveCells")

                with patch.object(leancheck, "sh", side_effect=run), \
                        patch.object(leancheck.subprocess, "run", return_value=Mock(returncode=0, stdout="/dep")), \
                        patch.object(leancheck, "check_axioms", return_value=(1, [], "")):
                    status = leancheck.custom_verification(root, result, recipe, log, 1, lambda status, *args: status)
                self.assertEqual(calls[0], ["python3", "../verify.py"])
                for command in calls:
                    if "leanchecker" in command:
                        self.assertEqual("--fresh" in command, mode == "complete")
                self.assertEqual(status, "builds" if mode in ("complete", "source directory") else "error")
                if mode in ("no checker", "bad replay"):
                    self.assertEqual(result["custom_build"]["outcome"],
                                     "incomplete" if mode == "no checker" else "failed")
                if mode == "source directory":
                    self.assertEqual(calls[1][4:6], ["-R", "lean"])
                    self.assertEqual(calls[1][-1], "lean/FiveBase.lean")
                if mode == "complete":
                    self.assertEqual(result["custom_build"]["verified_modules"], recipe["modules"])

    def test_custom_partial_recipe_replays_outputs_and_cannot_get_full_badge(self):
        repo, commit = "weishuyue/Goldbach-H1-Lean", "fdeb6ca657cee04b7afbb1312c1e853122c91630"
        recipe = leancheck.custom_build_recipe(repo, commit, "lean")
        for revision in ("c3b42ef70c6f1f913a284eca7aff81704585e475", "a29d1bb30acf1fa550b2623e1518e93db1bc745d"):
            self.assertEqual(leancheck.custom_build_recipe(repo, revision, "lean"), recipe)
            self.assertEqual(leancheck.documented_project(repo, revision), {})
        self.assertIsNone(leancheck.custom_build_recipe(repo, "a" * 40, "lean"))
        self.assertIsNone(leancheck.custom_build_recipe(repo, commit, ""))
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            log = root / "build.log"
            log.touch()
            calls = []
            def run(command, **kwargs):
                calls.append(command)
                if command == recipe["commands"][-1]:
                    for module in recipe["modules"]:
                        path = root / ".h1/abc/objects" / (module.replace(".", "/") + ".olean")
                        path.parent.mkdir(parents=True, exist_ok=True)
                        path.write_bytes(b"compiled")
                return 0
            result = {"repo": repo, "commit": commit, "path": "lean", "paper_mappings": []}
            with patch.object(leancheck, "sh", side_effect=run), patch.object(leancheck.subprocess, "run", return_value=Mock(returncode=0, stdout="/dependency/lib")), patch.object(leancheck, "check_axioms", return_value=(1, [], "")):
                status, _ = leancheck.custom_verification(root, result, recipe, log, 1, lambda status, detail="": (status, detail))
            self.assertEqual(status, "error")
            self.assertEqual(result["custom_build"]["outcome"], "passed")
            self.assertEqual(result["custom_build"]["verified_modules"], recipe["modules"])
            self.assertEqual([cmd[-1] for cmd in calls if "leanchecker" in cmd], recipe["modules"])
            cleaned = leancheck.clean({**result, "status": "builds"})
            self.assertEqual(cleaned["status"], "error")
            self.assertEqual(badge.value(cleaned), "partial check")
            self.assertIn("Partial check passed", render.check_status_badges(["error"], [render.result_status(cleaned)]))

    def test_documented_unsupported_build_is_incomplete(self):
        result = leancheck.clean(dict(build_result("fails"), repo="ElVec1o/rifford-n5-lean", path="lean", commit="481a2df6792b51b4612e9f3433f51a36608ca37f"))
        self.assertEqual(result["status"], "error")
        self.assertIn("multi-stage rebuild", result["detail"])
        self.assertEqual(badge.value(result), "setup required")

    def test_head_check_rotation(self):
        when = leancheck.datetime(2026, 12, 24, tzinfo=leancheck.timezone.utc)
        old = dict(build_result("builds"), commit="a" * 40, checked_at="2026-12-01T00:00:00Z")
        repo_results = {f"x/r{i:03d}": dict(old, repo=f"x/r{i:03d}") for i in range(450)}
        repo_results["x/timeout"] = dict(old, status="timeout")
        repo_results["x/fresh"] = dict(old, checked_at="2026-12-23T23:00:00Z")
        groups = [set(leancheck.head_candidates(repo_results, when=when + leancheck.timedelta(hours=h), limit=200)) for h in range(3)]
        self.assertTrue(all(len(g) <= 200 for g in groups))
        self.assertEqual(len(set.union(*groups)), 451)
        self.assertIn("x/timeout", set.union(*groups))
        self.assertNotIn("x/fresh", set.union(*groups))

    def test_retries_and_enrichment_keep_the_pinned_revision(self):
        sha = "b" * 40
        link = {"repo": "x/y", "lean": True, "lean_paths": ["lean/lean-toolchain"]}
        days = [{"papers": [{"signals": {"github": [link]}}]}]
        prior = dict(build_result("error"), requested_commit=sha, path="lean")
        expected = [{"repo": "x/y", "revision": sha, "path": "lean"}]
        self.assertEqual(leancheck.plan(days, {"x/y": prior}), expected)
        link["linked_revision"] = "d" * 40
        self.assertEqual(leancheck.plan(days, {"x/y": prior})[0]["revision"], "d" * 40)
        prior["status"] = "builds"
        self.assertEqual(leancheck.plan_evidence({"x/y": prior}, limit=1), expected)

    def test_plan_updates(self):
        when = leancheck.datetime(2026, 11, 20, tzinfo=leancheck.timezone.utc)
        old = dict(build_result("builds"), commit="a" * 40, checked_at="2026-11-10T00:00:00Z", path="lean")
        res = {"x/y": old, "x/z": dict(old, repo="x/z"), "x/t": dict(old, repo="x/t", status="timeout")}
        head = {"x/y": "b" * 40, "x/z": "a" * 40, "x/t": "c" * 40}
        self.assertEqual(leancheck.plan_updates(res, head, when=when), [{"repo": "x/y", "path": "lean"}, {"repo": "x/t", "path": "lean"}])
        self.assertEqual(leancheck.plan_updates(res, head, when=when, skip={"x/y"}), [{"repo": "x/t", "path": "lean"}])
        fresh = {"x/y": dict(old, checked_at="2026-11-19T12:00:00Z")}
        self.assertEqual(leancheck.plan_updates(fresh, head, when=when), [])

    def test_history(self):
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / "a").mkdir()
            (Path(tmp) / "a" / "result.json").write_text(json.dumps(dict(build_result("builds"), axioms=["ax"])))
            store, hist = Path(tmp) / "lean.json", Path(tmp) / "h.json"
            leancheck.record(tmp, store, history=hist)
            leancheck.record(tmp, store, history=hist)
            h = json.loads(hist.read_text())["x/y"]
            self.assertEqual((len(h), h[0]["status"], h[0]["axiom_count"]), (2, "builds", 1))

    def test_sorry_dependency_cannot_yield_green_badge(self):
        result = leancheck.clean(dict(build_result("builds"), depends_on_sorry=True))
        self.assertEqual(result["status"], "sorry")
        self.assertEqual(result["sorries"], 0)
        self.assertIn("sorryAx", leancheck.label(result))
        self.assertIn("sorryAx", badge.value(result))
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "axioms.log").write_text("PAPERLANE_AXIOM sorryAx\nPAPERLANE_THEOREM_TOTAL 1\n")
            self.assertTrue(leancheck.sorry_dependency_from(root / "build.log"))

    def test_pinned_revision_validation_and_history(self):
        revision = "a" * 40
        valid = leancheck.clean(dict(build_result("builds"), commit=revision, requested_commit=revision))
        self.assertEqual(valid["source"], "pinned revision")
        self.assertEqual(valid["requested_commit"], revision)
        self.assertIsNone(leancheck.clean(dict(valid, commit="b" * 40)))
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "job").mkdir()
            (root / "job" / "result.json").write_text(json.dumps(valid))
            store = root / "lean.json"
            leancheck.record(root, store, expect={"x/y"}, expected_revisions={"x/y": "b" * 40})
            r = leancheck.load(store)["x/y"]
            self.assertEqual((r["status"], r["requested_commit"]), ("error", "b" * 40))
            leancheck.record(root, store, expect={"x/y"}, expected_revisions={"x/y": revision})
            self.assertEqual(leancheck.load(store)["x/y"]["commit"], revision)
        page = render.lean_repo_html(valid, [], set(), "https://x", "2026-12-24 11:00 UTC")
        self.assertIn("requested pinned revision", page)

    def test_citations_preserve_scope_and_require_a_source(self):
        for change in (dict(commit=None), dict(axiom_note="no compiled modules were found")):
            result = dict(build_result("builds"), **change)
            path, _ = leancheck.evidence_record("x/y", result)
            self.assertIsNone(render.receipt_urls("https://x", path, result)["citation_url"])
            self.assertFalse(render.citation_link(path, result, "../"))
        result = dict(build_result("builds"), custom_build={"scope": "partial", "outcome": "passed"},
                      detail="Only <one> target")
        with tempfile.TemporaryDirectory() as tmp:
            render.write_evidence(Path(tmp), "x/y", result, [], "https://x")
            page = next((Path(tmp) / "checks").glob("*.html")).read_text()
            self.assertIn("Partial check passed", page)
            self.assertIn("Only &lt;one&gt; target", page)
            self.assertIn("not checked", page)
            self.assertNotIn("x/y.svg", page)

    def test_immutable_records_preserve_previous_result(self):
        old = dict(build_result("builds"), commit="a" * 40, checked_at="2026-11-01T00:00:00Z", axioms=["a"])
        latest = dict(old, commit="b" * 40, axioms=["b"])
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            history = root / "history.json"
            summary = {k: old.get(k) for k in leancheck.HISTORY_FIELDS}
            history.write_text(json.dumps({"x/y": [summary]}))
            prior_path, prior_content = leancheck.evidence_record("x/y", old)
            legacy_path, legacy_content = leancheck.evidence_record("x/y", summary, legacy=True)
            leancheck.add_history(history, {"x/y": latest}, {"x/y"}, {"x/y": old})
            rows = json.loads(history.read_text())["x/y"]
            render.write_evidence(root, "x/y", latest, rows)
            snapshot = (root / "checks" / (Path(prior_path).stem + ".html")).read_text()
            self.assertIn(old["commit"], snapshot)
            self.assertNotIn(latest["commit"], snapshot)
            self.assertIn("../" + prior_path, snapshot)
            self.assertEqual(len(list((root / "checks").glob("*.html"))), 2)
            self.assertEqual((root / prior_path).read_text(), prior_content)
            self.assertEqual((root / legacy_path).read_text(), legacy_content)
            self.assertEqual(leancheck.history_evidence("x/y", rows[0])[0], prior_path)
            self.assertNotEqual(leancheck.history_evidence("x/y", rows[1])[0], prior_path)

    def test_licence_labels(self):
        self.assertIn("not licensed for reuse", licenses.label({"spdx": None}))
        self.assertEqual(licenses.label({"spdx": "MIT", "name": "MIT License"}), "MIT License")
        self.assertEqual(licenses.label(None), "not looked up yet")
        with tempfile.TemporaryDirectory() as tmp:
            store = Path(tmp) / "l.json"
            store.write_text(json.dumps({"x/y": {"spdx": "MIT", "name": "MIT", "url": None, "checked_at": "2026-11-18T00:00:00Z"}}))
            # A fresh entry is not looked up again, so this makes no network call.
            when = licenses.datetime(2026, 11, 19, tzinfo=licenses.timezone.utc)
            self.assertEqual(licenses.refresh({"x/y"}, store, when=when), 0)

    def test_record(self):
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / "a").mkdir()
            (Path(tmp) / "a" / "result.json").write_text(json.dumps(build_result("builds")))
            (Path(tmp) / "b").mkdir()
            (Path(tmp) / "b" / "result.json").write_text("not json")
            store = Path(tmp) / "lean.json"
            self.assertEqual(leancheck.record(tmp, store, "https://run"), 1)
            self.assertEqual(json.loads(store.read_text())["x/y"]["run"], "https://run")
            self.assertEqual(leancheck.record(tmp, store, expect={"x/y", "died/job"}), 2)
            self.assertEqual(json.loads(store.read_text())["died/job"]["status"], "error")
            leancheck.record(tmp, store, expect={"x/y", "died/job"})
            self.assertEqual(json.loads(store.read_text())["died/job"]["tries"], 2)

    def test_plan_long(self):
        day = sample_day()
        when = leancheck.datetime(2026, 10, 24, tzinfo=leancheck.timezone.utc)
        slow = dict(build_result("timeout"), minutes=90)
        self.assertEqual(leancheck.plan_long([day], {"x/y": slow}, when=when), [{"repo": "x/y", "path": ""}])
        # Old results, results from the long run itself and tried ones are not planned again.
        later = when + leancheck.timedelta(days=5)
        self.assertEqual(leancheck.plan_long([day], {"x/y": slow}, when=later), [])
        self.assertEqual(leancheck.plan_long([day], {"x/y": dict(slow, minutes=300)}, when=when), [])
        self.assertEqual(leancheck.plan_long([day], {"x/y": dict(slow, long_tried=True)}, when=when), [])
        self.assertEqual(leancheck.plan_long([day], {"x/y": build_result("builds")}, when=when), [])
        self.assertEqual(len(leancheck.plan_long([day], {"x/y": slow}, when=later, force={"x/y"})), 1)

    def test_long_run_keeps_the_first_result(self):
        with tempfile.TemporaryDirectory() as tmp:
            store = Path(tmp) / "lean.json"
            store.write_text(json.dumps({"x/y": dict(build_result("timeout"), minutes=90)}))
            (Path(tmp) / "a").mkdir()
            self.assertEqual(leancheck.record(Path(tmp) / "a", store, expect={"x/y"}, keep_missing=True), 0)
            kept = json.loads(store.read_text())["x/y"]
            self.assertEqual(kept["status"], "timeout")
            self.assertTrue(kept["long_tried"])

    def test_assumption_files(self):
        with tempfile.TemporaryDirectory() as tmp:
            for f in ["docs/ASSUMPTIONS.md", "docs/EXTERNAL_INPUTS.json", "Main.lean", ".lake/x/axioms.md", "src/assumptions_old.md"]:
                (Path(tmp) / f).parent.mkdir(parents=True, exist_ok=True)
                (Path(tmp) / f).write_text("x")
            self.assertEqual(leancheck.assumption_files(tmp), ["docs/ASSUMPTIONS.md", "docs/EXTERNAL_INPUTS.json"])
        r = leancheck.clean(dict(build_result("builds"), assumptions=["docs/ASSUMPTIONS.md", "../x", 5]))
        self.assertEqual(r["assumptions"], ["docs/ASSUMPTIONS.md"])
        page = render.lean_repo_html(dict(r), [], set(), "https://x", "2026-10-24")
        self.assertIn("External mathematical inputs", page)
        self.assertIn("https://github.com/x/y/blob/" + "a" * 40 + "/docs/ASSUMPTIONS.md", page)

    def test_external_inputs_and_axiom_documents(self):
        r = dict(build_result("builds"), assumptions=["lean/AXIOMS.txt", "docs/ASSUMPTIONS.md"])
        self.assertEqual(leancheck.current_assumptions(r["assumptions"]), ["docs/ASSUMPTIONS.md"])
        self.assertEqual(leancheck.current_axiom_files(r), ["lean/AXIOMS.txt"])
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "AXIOMS.txt").write_text("#print axioms output")
            (root / "EXTERNAL_INPUTS.json").write_text(json.dumps([
                {"id": "PNT", "status": "consumed_explicit_hypothesis"},
                {"id": "Old", "status": "retired_unconsumed_planning_placeholder"},
                {"id": "Lemma", "status": "proved_in_project_not_an_external_assumption"},
            ]))
            paths = leancheck.assumption_files(root)
            self.assertEqual(paths, ["EXTERNAL_INPUTS.json"])
            self.assertEqual(leancheck.assumption_files(root, leancheck.AXIOM_FILE_RE), ["AXIOMS.txt"])
            entries = leancheck.external_inputs(root, {}, paths)
            self.assertEqual([e["status"] for e in entries], ["assumed", "retired", "proved"])
            self.assertEqual(entries[0]["catalogue"], "EXTERNAL_INPUTS.json")
            self.assertEqual(leancheck.clean_external_inputs(entries), entries)
        html = render.external_input_html(dict(r, external_inputs=entries))
        self.assertIn("Author axiom documentation", html)
        self.assertIn("External mathematical inputs", html)
        self.assertIn("retired", html)
        self.assertNotIn("External mathematical inputs", render.external_input_html(dict(r, assumptions=["lean/AXIOMS.txt"])))

    def test_labels_on_pages(self):
        p = sample_day()["papers"][0]
        for status, sorries, expected in [("builds", 0, "builds, no sorry"), ("sorry", 2, "builds with 2 sorry warnings"), ("fails", 0, "does not build")]:
            html = render.catalogue_links(p, {"x/y": build_result(status, sorries)})
            self.assertIn(expected, html)
            self.assertIn(f'status-pill {status}', html)


class BadgeTest(unittest.TestCase):
    def test_badge_says_the_result(self):
        r = {"repo": "a/b", "status": "sorry", "sorries": 3}
        svg = badge.svg(r)
        self.assertIn("builds, 3 sorry", svg)
        self.assertTrue(svg.startswith("<svg"))
        self.assertEqual(badge.value({"status": "error"}), "not checked")
        self.assertEqual(badge.endpoint({"status": "builds"}), {"schemaVersion": 1, "label": "Paperlane Lean", "message": "builds", "color": "c8f53c"})
        self.assertGreater(badge.text_width("builds, 20 sorry"), badge.text_width("builds"))



def test_old_copies_of_assumptions_are_skipped():
    from paperlane import leancheck
    paths = ["docs/ASSUMPTIONS.md", "history/pre-revision/docs/ASSUMPTIONS.md", "Archive/AXIOMS.md", "PSPrimes/ExternalInputs.lean"]
    assert leancheck.current_assumptions(paths) == ["docs/ASSUMPTIONS.md", "PSPrimes/ExternalInputs.lean"]


def test_author_links_add_a_repo():
    from paperlane import signals
    paper = {"id": "2611.25630", "abstract": "Verified in Lean 4.", "comments": ""}
    extra = {"2611.25630": ["https://github.com/wangjie212/homogeneous-nilpotent-Jacobian-maps-in-dimension-four"]}
    s = signals.compute(paper, {}, check_github=False, extra=extra)
    assert s["code_links"] == extra["2611.25630"]
    assert signals.compute(paper, {}, check_github=False, extra={})["code_links"] == []


def test_palomar_challenge_sorries_are_set_aside(tmp_path=None):
    import tempfile, json as _json
    from pathlib import Path as _P
    from paperlane import leancheck as lc
    proj = _P(tempfile.mkdtemp())
    (proj / "comparator.json").write_text(_json.dumps({"challenge_module": "Challenge", "theorem_names": ["a", "b"]}))
    log = ("warning: ././././Challenge.lean:72:8: declaration uses `sorry`\n"
           "warning: Challenge.lean:77:8: declaration uses `sorry`\n"
           "warning: Main/Gap.lean:3:0: declaration uses `sorry`\n")
    assert lc.challenge_sorries(proj, log) == 2
    # More challenge sorries than listed theorems: nothing is set aside.
    (proj / "comparator.json").write_text(_json.dumps({"challenge_module": "Challenge", "theorem_names": ["a"]}))
    assert lc.challenge_sorries(proj, log) == 0
    # No comparator.json: nothing is set aside.
    assert lc.challenge_sorries(_P(tempfile.mkdtemp()), log) == 0


def test_challenge_module_is_read_from_comparator():
    import tempfile, json as _json
    from pathlib import Path as _P
    from paperlane import leancheck as lc
    proj = _P(tempfile.mkdtemp())
    assert lc.challenge_module(proj) == (None, [])
    (proj / "comparator.json").write_text(_json.dumps({"challenge_module": "Challenge", "theorem_names": ["a"]}))
    assert lc.challenge_module(proj) == ("Challenge", ["a"])
    (proj / "comparator.json").write_text(_json.dumps({"challenge_module": "../evil"}))
    assert lc.challenge_module(proj) == (None, [])


def test_statement_files_without_comparator_are_set_aside():
    import tempfile
    from pathlib import Path as _P
    from paperlane import leancheck as lc
    proj = _P(tempfile.mkdtemp())
    (proj / "Kaplansky").mkdir()
    (proj / "Kaplansky" / "Challenge.lean").write_text(
        "theorem a : True := by sorry\n@[simp] theorem b : True := by sorry\nlemma c : True := by sorry\n")
    (proj / "Main.lean").write_text("theorem gap : True := by sorry\n")
    log = ("warning: Kaplansky/Challenge.lean:1:8: declaration uses `sorry`\n"
           "warning: Kaplansky/Challenge.lean:2:8: declaration uses `sorry`\n"
           "warning: Kaplansky/Challenge.lean:3:6: declaration uses `sorry`\n"
           "warning: Main.lean:1:8: declaration uses `sorry`\n")
    assert lc.challenge_sorries(proj, log) == 3
    # A statements file with more sorries than theorem statements hides nothing.
    log += "warning: Kaplansky/Challenge.lean:9:8: declaration uses `sorry`\n"
    assert lc.challenge_sorries(proj, log) == 0
    assert "Kaplansky/Challenge.lean" in lc.statement_files(proj)
    assert "Main.lean" not in lc.statement_files(proj)


class FinalCheckTest(unittest.TestCase):
    """`check --final` must stay quiet on a day when arXiv publishes nothing, and fail on a real miss."""

    def run_check(self, weekday_date, stored, feed_items, live=None):
        import argparse
        from unittest import mock
        from paperlane import __main__ as cli
        import io
        import os
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        folder = Path(temporary.name)
        self.captured = io.StringIO()
        for d in stored:
            (folder / f"{d}.json").write_text("{}")
        args = argparse.Namespace(data=str(folder), site="https://example.test", final=True)

        class FakeNow:
            @staticmethod
            def now(tz=None):
                from datetime import datetime
                return datetime(weekday_date.year, weekday_date.month, weekday_date.day, 10, tzinfo=tz)

        with mock.patch.object(cli, "live_date", return_value=live or (stored[-1] if stored else None)), \
             mock.patch.object(cli.arxiv, "read_rss", return_value=(weekday_date, feed_items)), \
             mock.patch.object(cli, "datetime", FakeNow), \
             mock.patch.dict(os.environ, {"GITHUB_STEP_SUMMARY": str(folder / "test-summary.md")}), \
             mock.patch("sys.stdout", self.captured):
            try:
                cli.cmd_check(args)
                return 0
            except SystemExit as e:
                return e.code

    def test_empty_feed_on_a_weekday_is_not_a_failure(self):
        # Tuesday 8 December 2026, nothing stored for it, arXiv's feed is empty.
        self.assertEqual(self.run_check(date(2026, 12, 8), ["2026-12-07"], []), 0)

    def test_feed_with_papers_but_no_stored_issue_fails(self):
        self.assertEqual(self.run_check(date(2026, 12, 8), ["2026-12-07"], [{"id": "2612.00001"}]), 1)

        self.assertIn("::error title=Paperlane missed an issue::", self.captured.getvalue())

    def test_stored_issue_passes(self):
        self.assertEqual(self.run_check(date(2026, 12, 8), ["2026-12-08"], [{"id": "2612.00001"}]), 0)


class ReportPathsTest(unittest.TestCase):
    def test_finds_verification_folder_and_file(self):
        import tempfile, os
        from paperlane import leancheck
        with tempfile.TemporaryDirectory() as t:
            for f in ("verification/README.md", "lean/ComparatorChallenges/X.json", "lean/A.lean", "VERIFICATION.md", "history/verification/old.md"):
                os.makedirs(os.path.dirname(os.path.join(t, f)), exist_ok=True)
                open(os.path.join(t, f), "w").close()
            self.assertEqual(leancheck.report_paths(t), ["VERIFICATION.md", "verification"])
