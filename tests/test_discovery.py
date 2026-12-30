import base64
import gzip
import io
import json
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from paperlane import discovery, leancheck, signals
from tests.test_paperlane import sample_day


class DiscoveryTest(unittest.TestCase):
    def test_reviewed_citations_stay_unlinked(self):
        repo = "AlejandroZarco/kissing-number-5"
        for pid in ("2412.00937", "2404.18794"):
            p = {"id": pid, "version": 4, "signals": {"github": [{"repo": repo, "lean": True}]}}
            leancheck.canonicalize([{"papers": [p]}], {})
            self.assertFalse(p["signals"]["lean_repo"])
            discovery.discover_one({"paper": p}, {}, {}, text=lambda p: "",
                                   search=lambda p, token: [repo], search_unmentioned=True)
            self.assertEqual(p["signals"]["github"], [])
            self.assertFalse(signals.unrelated({**p, "source": "hexagon"}, repo))
            self.assertFalse(signals.unrelated(p, "other/project"))
        self.assertFalse(signals.unrelated({"id": "2601.12345"}, repo))


    def test_reviewed_related_work_never_enters_the_build_queue(self):
        corrections = [(pid, repo) for (source, pid), repos in signals.UNRELATED_REPOS.items()
                       if source == "arxiv" for repo in repos]
        self.assertIn(("2609.39952", "sourabhsoni0104/4321"), corrections)
        for pid, repo in corrections:
            repo = repo.upper()
            link = {"repo": repo, "lean": True, "lean_paths": ["lean-toolchain", "lakefile.toml"]}
            paper = {"id": pid, "signals": {"github": [link, {**link, "repo": "author/proof"}]}}
            days = [{"date": "2026-12-29", "papers": [paper]}]
            leancheck.canonicalize(days, {})
            self.assertEqual([j["repo"] for j in leancheck.plan(days, {})], ["author/proof"])
            self.assertFalse(signals.unrelated({"id": pid, "source": "hexagon"}, repo))

    def test_compact_ingestion_preserves_announcement_ids(self):
        day = sample_day()
        compact = signals.compact_announcement(day)
        self.assertEqual(compact["announcement_ids"], [p["id"] for p in day["papers"]])
        self.assertEqual(len(compact["papers"]), 1)
        self.assertEqual(compact["announcement_refs"], [f'{p["id"]}v{p["version"]}' for p in day["papers"]])
        self.assertEqual(signals.compact_announcement(compact), compact)

    def test_source_sweep_finds_code_in_silent_announcements(self):
        day = {"date": "2026-12-24", "announcement_refs": ["2612.00001v2", "2612.00002v1"], "papers": []}
        store = {"hexagon_detail_queue": {"2612.00003v1": day["date"]}}
        fetched = []

        def read(paper):
            if paper["id"] == "2612.00001":
                self.assertEqual(paper["version"], 2)
                return "Code: https://github.com/owner/proof", None
            return "A mathematical result", None

        def fetch(source, ident):
            fetched.append((source, ident))
            return {**sample_day()["papers"][0], "source": source, "id": "2612.00001", "version": 2,
                    "signals": {"mentions_lean": False, "github": [], "code_links": []}}

        verified = {"repo": "owner/proof", "status": "ok", "lean": True, "lean_paths": ["lean-toolchain", "lakefile.toml"]}
        with patch("paperlane.discovery.time.sleep"), patch("paperlane.signals.lean_check", return_value=verified):
            discovery.source_sweep(store, [day], leancheck.now(), {}, {}, limit=6, read=read, fetch=fetch)
        self.assertEqual(fetched, [("arxiv", "2612.00001v2")])
        self.assertEqual(set(store["papers"]), {"arxiv:2612.00001v2"})
        self.assertEqual(len(store["source_coverage"]), 3)
        self.assertTrue(all(row.get("checked") for row in store["source_coverage"].values()))
        self.assertEqual(discovery.days(store)[0]["papers"][0]["signals"]["github"][0]["repo"], "owner/proof")

    def test_hexagon_only_sweep_leaves_arxiv_discovery_untouched(self):
        day = {"date": "2026-12-24", "announcement_refs": ["2612.00001v2"], "papers": []}
        store = {"schema": 1, "papers": {}, "hexagon_detail_queue": {"2612.00003v1": day["date"]}}
        visited = []

        def read(paper):
            visited.append((paper["source"], paper["id"]))
            return "A mathematical result", None

        with patch("paperlane.discovery.time.sleep"):
            discovery.source_sweep(store, [day], leancheck.now(), {}, {}, limit=1, read=read, hexagon_only=True)
        self.assertEqual(visited, [("hexagon", "2612.00003")])
        self.assertEqual(set(store["source_coverage"]), {"hexagon:2612.00003v1"})

        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "discovery.json"
            discovery.save(store, path)
            with patch("paperlane.discovery.arxiv_search") as arxiv_search, \
                 patch("paperlane.discovery.reverse_github_scan") as reverse_search, \
                 patch("paperlane.discovery.scan_hexagon_details") as details:
                discovery.refresh(path, [day], {}, {}, limit=0, hexagon_only=True)
            arxiv_search.assert_not_called()
            reverse_search.assert_not_called()
            details.assert_called_once()

    def test_historical_math_inventory_keeps_silent_ids_and_cursor(self):
        paper = {**sample_day()["papers"][0], "signals": {"mentions_lean": False, "github": [], "code_links": []}}
        store = {}
        def search(start, end, offset, query):
            self.assertEqual(query, "cat:math.*")
            self.assertEqual(offset, 0)
            return [paper], True
        discovery.scan_arxiv_math_history(store, [], leancheck.now(), search=search)
        self.assertIn(f'{paper["id"]}v{paper["version"]}', store["arxiv_math_queue"])
        self.assertEqual(store["arxiv_math_scan"]["offset"], 1)
        self.assertFalse(store.get("papers"))

    def test_both_sources_get_discovery_slots(self):
        def row(source, number):
            return f"{source}:{number}", {"paper": {"signals": {"mentions_lean": True}}, "listed": f"2026-12-{number:02}"}
        pending = [row(source, n) for source in ("arxiv", "hexagon") for n in range(1, 11)]
        chosen = discovery.choose_candidates(pending, [], 8)
        self.assertEqual(sum(key.startswith("arxiv:") for key, _ in chosen), 4)
        self.assertEqual(sum(key.startswith("hexagon:") for key, _ in chosen), 4)
        self.assertIn("arxiv:10", [key for key, _ in chosen])
        self.assertIn("hexagon:1", [key for key, _ in chosen])

    def test_untried_repository_link_gets_a_slot_between_old_and_new(self):
        pending = [(f"arxiv:{i}", {"listed": str(i), "paper": {"signals": {}}}) for i in range(1, 8)]
        pending[3][1]["paper"]["signals"]["code_links"] = ["https://github.com/owner/proof"]
        ids = [key for key, _ in discovery.choose_candidates(pending, [], 7)]
        self.assertEqual(ids[:4], ["arxiv:1", "arxiv:2", "arxiv:4", "arxiv:7"])
        self.assertEqual(len(set(ids)), 7)

    def test_silent_hexagon_metadata_gets_detail_lookup(self):
        from tests.test_hexagon import work, NOW
        raw = work(pid="2612.00009")
        raw.update(abstract="A mathematical result", comments="", formalizations=[{"platform": "GitHub", "url": "https://github.com/author/new-lean"}])
        store = {"hexagon_detail_queue": {"2612.00009v1": "2026-12-24"}}
        with patch("paperlane.discovery.time.sleep"):
            discovery.scan_hexagon_details(store, NOW, limit=1, read=lambda identifier: raw)
        paper = store["papers"]["hexagon:2612.00009v1"]["paper"]
        self.assertEqual(paper["signals"]["code_links"], ["https://github.com/author/new-lean"])
        self.assertIn("2612.00009v1", store["hexagon_details"])

    def test_explicit_crosslisted_paper_retains_distinct_source(self):
        arxiv_p = sample_day()["papers"][0]
        arxiv_p["source"] = "arxiv"
        hex_p = {"source": "hexagon", "id": "2612.00009", "version": 2, "arxiv_id": "2610.00001v1", "signals": {"github": []}}
        store = {"papers": {"arxiv:2610.00001v1": {"paper": arxiv_p}, "hexagon:2612.00009v2": {"paper": hex_p}}}
        discovery.link_crosslisted(store)
        self.assertEqual(hex_p["signals"]["github"][0]["repo"], "x/y")
        self.assertEqual(hex_p["signals"]["github"][0]["discovery"], "linked arXiv paper")
        self.assertEqual(hex_p["version"], 2)

    def test_source_links_and_archive(self):
        tex = b'Code: \\url{https://github.com/author/deep_project/tree/main/formal/lean}'
        archive = io.BytesIO()
        with tarfile.open(fileobj=archive, mode='w') as tar:
            member = tarfile.TarInfo('../paper.tex')
            member.size = len(tex)
            tar.addfile(member, io.BytesIO(tex))
        text = discovery.text_from_source(gzip.compress(archive.getvalue()))
        self.assertEqual(discovery.source_repos(text), ['author/deep_project'])
        self.assertEqual(discovery.source_repos(r'https://github.com/author/deep\_project'), ['author/deep_project'])

    def test_bibliography_links_are_not_treated_as_the_papers_code(self):
        text = r"""Our code: \url{https://github.com/author/actual-proof}
\begin{thebibliography}{1}
\bibitem{related} https://github.com/other/unrelated-formalization
\end{thebibliography}
\appendix
https://github.com/author/appendix-code
"""
        self.assertEqual(discovery.source_repos(text), ["author/actual-proof", "author/appendix-code"])
        pdf = "Code: https://github.com/author/actual-proof\nReferences\nhttps://github.com/other/unrelated-formalization\nAppendix A\nhttps://github.com/author/appendix-code"
        self.assertEqual(discovery.source_repos(pdf), ["author/actual-proof", "author/appendix-code"])

    def test_retracted_manuscript_link_cannot_reappear_from_older_metadata(self):
        previous = sample_day()["papers"][0]
        previous["signals"]["github"] = [{"repo": "other/bibliography", "lean": True, "discovery": "paper source or PDF"}]
        fresh = {**previous, "signals": {"mentions_lean": True, "github": [], "excluded_github": ["other/bibliography"]}}
        store = {"papers": {discovery.key(previous): {"paper": previous, "listed": "2026-10-23"}}}
        discovery.add_candidate(store, fresh)
        self.assertEqual(store["papers"][discovery.key(previous)]["paper"]["signals"]["github"], [])
        days = [{"date": "2026-10-23", "papers": [previous]}, {"date": "2026-10-24", "papers": [fresh]}]
        leancheck.canonicalize(days, {})
        self.assertEqual(previous["signals"]["github"], [])

    def test_archive_artifact_and_cited_revision(self):
        archive = io.BytesIO()
        with tarfile.open(fileobj=archive, mode="w") as tar:
            for name in ("anc/lean/Main.lean", "anc/lean/lean-toolchain", "anc/lean/lakefile.toml"):
                body = b"content"
                member = tarfile.TarInfo(name)
                member.size = len(body)
                tar.addfile(member, io.BytesIO(body))
        _, artifact = discovery.inspect_source(gzip.compress(archive.getvalue()))
        self.assertEqual(artifact["lean_files"], 1)
        self.assertEqual(len(artifact["project_files"]), 2)
        sha = "b" * 40
        url = f"https://github.com/owner/proof/tree/{sha}/formal/lean"
        link = signals.github_link_details(url)
        self.assertEqual(link["linked_revision"], sha)
        self.assertEqual(link["project_hint"], "formal/lean")
        paper = sample_day()["papers"][0]
        paper["signals"]["github"] = [{"repo": "owner/proof", "lean": True, "lean_paths": ["lean-toolchain", "lakefile.toml", "formal/lean/lean-toolchain", "formal/lean/lakefile.toml"], **link}]
        self.assertEqual(leancheck.plan([{"date": "2026-10-23", "papers": [paper]}], {}), [{"repo": "owner/proof", "path": "formal/lean", "revision": sha}])

    def test_named_tree_revision_and_nested_project_are_used(self):
        paper = sample_day()["papers"][0]
        paper["signals"] = {"mentions_lean": True, "github": [], "code_links": ["https://github.com/owner/proof"]}
        entry = {"paper": paper, "listed": "2026-10-23"}
        sha = "c" * 40
        link = "https://github.com/owner/proof/tree/paper-v1/results/paper"
        paths = ["results/abc/lean/lean-toolchain", "results/abc/lean/lakefile.toml", "results/paper/lean/lean-toolchain", "results/paper/lean/lakefile.toml"]
        verified = {"repo": "owner/proof", "status": "ok", "lean": True, "lean_paths": paths}
        with patch("paperlane.discovery.github_json", return_value={"sha": sha}) as api, patch("paperlane.signals.lean_check", return_value=verified):
            discovery.discover_one(entry, {}, {}, text=lambda p: link, search=lambda p, token: [])
        api.assert_called_with("repos/owner/proof/commits/paper-v1", None)
        check = paper["signals"]["github"][0]
        self.assertEqual(check["project_hint"], "results/paper")
        self.assertEqual(check["linked_revision"], sha)
        self.assertEqual(leancheck.plan([{"date": "2026-10-23", "papers": [paper]}], {}), [{"repo": "owner/proof", "path": "results/paper/lean", "revision": sha}])
        wrong = {"owner/proof": {"status": "builds", "path": "results/abc/lean", "commit": sha}}
        self.assertIsNone(leancheck.linked_result(check, wrong))
        wrong["owner/proof"]["path"] = "results/paper/lean"
        self.assertEqual(leancheck.linked_result(check, wrong), wrong["owner/proof"])
        unresolved = {**verified, **signals.github_link_details(link)}
        self.assertIsNone(leancheck.linked_project(unresolved))
        self.assertEqual(signals.preferred_repo_links(["https://github.com/owner/proof", link]), {"owner/proof": link})

    def test_explicit_hexagon_formalizations(self):
        paper = {'source': 'hexagon', 'id': '2612.00001', 'title': 'A math paper', 'formalizations': [
            {'platform': 'Lean 4', 'url': 'https://github.com/owner/proofs/tree/main/lean'}]}
        found = signals.compute(paper, {}, check_github=False, extra={})
        self.assertTrue(found['mentions_lean'])
        self.assertEqual(found['code_links'], ['https://github.com/owner/proofs/tree/main/lean'])

    def test_source_only_repository_enters_build_queue(self):
        paper = sample_day()['papers'][0]
        paper['signals'] = {'mentions_lean': True, 'github': [], 'code_links': []}
        entry = {'paper': paper, 'listed': '2026-10-23'}
        verified = {'repo': 'owner/proof', 'status': 'ok', 'lean': True,
                    'lean_paths': ['src/formal/lean-toolchain', 'src/formal/lakefile.toml']}
        with patch('paperlane.signals.lean_check', return_value=verified):
            discovery.discover_one(entry, {}, {}, text=lambda p: 'https://github.com/owner/proof', search=lambda p, token: [])
        self.assertEqual(paper['signals']['github'][0]['discovery'], 'paper source or PDF')
        store = {'papers': {discovery.key(paper): entry}}
        self.assertEqual(leancheck.plan(discovery.days(store), {}), [{'repo': 'owner/proof', 'path': 'src/formal'}])

    def test_readme_related_work_is_not_project_evidence(self):
        doc = ("# Project\narXiv:2501.00001\n## Upstream code and related work\n"
               "arXiv:2404.18794\n### Nested\nhexagon:2612.00001\n"
               "## Reproduce\nhexagon:2612.00002\n## 4. References\n"
               "### Works cited\narXiv:2412.00937\n")
        for title in ("Prior work and antecedents", "Prior work and background", "3. Prior work and credits"):
            self.assertEqual(discovery.readme_body(f"# Proof\n## {title}\narXiv:2601.12345\n## Build"), "# Proof\n## Build")
        body = discovery.readme_body(doc)
        self.assertEqual(discovery.referenced_papers(body, "arxiv"), ["2501.00001"])
        self.assertEqual(discovery.referenced_papers(body, "hexagon"), ["2612.00002"])
        self.assertIn("arXiv:2501", discovery.readme_body("~~~\n# References\n~~~\narXiv:2501.00001"))
        paper = {"id": "2412.00937", "title": "An unrelated work cited in passing"}
        def get(path, token):
            if path.startswith("search/"):
                return {"items": [{"full_name": "owner/repo"}]}
            return {"encoding": "base64", "content": base64.b64encode(doc.encode()).decode()}
        with patch("paperlane.discovery.time.sleep"):
            self.assertEqual(discovery.github_matches(paper, get=get), [])

    def test_method_citation_does_not_attach_a_second_paper(self):
        doc = ("We formalize arXiv:2502.10152. The proof follows the\n"
               "$N = 8$ method of Kryvonos, Liehr and Taylor "
               "([arXiv:2609.22077](https://arxiv.org/abs/2609.22077)).\n"
               "We also formalize the method of Smith (arXiv:2501.00001).")
        body = discovery.readme_body(doc)
        self.assertEqual(discovery.referenced_papers(body, "arxiv"), ["2502.10152", "2501.00001"])
        self.assertFalse(discovery.matches_paper({"id": "2609.22077", "title": "Other"}, body))
        self.assertNotIn("2612.12345", discovery.readme_body("Using the approach of Smith (hexagon:2612.12345)"))
        self.assertIn("2612.12345", discovery.readme_body("Using the approach of Smith. Our paper is hexagon:2612.12345"))

    def test_pdf_and_sentence_end_identifiers_outside_underlined_references(self):
        doc = ("https://arxiv.org/pdf/2601.12345v3.pdf and hexagon:2612.11111.\n"
               "References\n----------\narXiv:2501.99999\n"
               "Build\n=====\narXiv:2501.1234.\n")
        body = discovery.readme_body(doc)
        self.assertEqual(discovery.referenced_papers(body, "arxiv"), ["2601.12345", "2501.1234"])
        self.assertEqual(discovery.referenced_papers(body, "hexagon"), ["2612.11111"])
        p = {"id": "2601.12345", "title": "Example"}
        self.assertTrue(discovery.matches_paper(p, body))
        for suffix in ("6", ".2", "xyz"):
            self.assertFalse(discovery.matches_paper(p, "arXiv:2601.12345" + suffix))

    def test_prior_work_column_is_not_an_implementation_claim(self):
        doc = ("| Problem | Proof | Earlier and related work |\n"
               "|---|:---:|---:|\n"
               "| size \\|G\\| | arXiv:2611.11111 | arXiv:2611.22222 |\n"
               "| B | hexagon:2611.33333 | Previous paper on finite group actions |\n"
               "\nRelated work | Our project\n--- | ---\n"
               "arXiv:2611.44444 | arXiv:2611.55555\n"
               "\nPaper | Reference\n--- | ---\narXiv:2611.66666 | arXiv:2611.77777\n")
        body = discovery.readme_body(doc)
        self.assertEqual(discovery.referenced_papers(body, "arxiv"),
                         ["2611.11111", "2611.55555", "2611.66666", "2611.77777"])
        self.assertEqual(discovery.referenced_papers(body, "hexagon"), ["2611.33333"])
        self.assertNotIn("Previous paper", body)

    def test_prior_paragraph_ends_at_next_label_or_blank_line(self):
        doc = ("**What was known before.** Smith (arXiv:2001.00001)\n"
               "and Jones (arXiv:2102.00002) proved earlier bounds.\n"
               "**Our result.** arXiv:2503.00003\n"
               "__Related work:__ arXiv:2204.00004\n\n"
               "We formalize arXiv:2605.00005.")
        body = discovery.readme_body(doc)
        self.assertEqual(discovery.referenced_papers(body, "arxiv"), ["2503.00003", "2605.00005"])

    def test_short_hexagon_urls_work_in_both_readme_searches(self):
        paper = dict(source="hexagon", id="2612.08235", title="Test")
        for url in ("https://hexagonmath.org/2612.08235", "https://www.hexagonmath.org/2612.08235v2",
                    "https://hexagonmath.org/pdf/2612.08235v1.pdf"):
            self.assertTrue(discovery.matches_paper(paper, url))
            self.assertEqual(discovery.referenced_papers(url, "hexagon"), [paper["id"]])
        for url in ("https://otherhexagonmath.org/2612.08235", "https://hexagonmath.org/2612.082350"):
            self.assertFalse(discovery.matches_paper(paper, url))
            self.assertEqual(discovery.referenced_papers(url, "hexagon"), [])

    def test_readme_match_and_source_namespaces(self):
        p = {'source': 'hexagon', 'id': '2612.12345', 'title': 'A long enough title to match'}
        self.assertFalse(discovery.matches_paper(p, 'arXiv:2612.12345'))
        self.assertTrue(discovery.matches_paper(p, 'https://hexagonmath.org/abs/2612.12345v2'))
        self.assertTrue(discovery.matches_paper(p, 'A LONG ENOUGH TITLE TO MATCH.'))
        items = {'items': [{'full_name': 'owner/proof'}, {'full_name': 'other/repo'}]}
        def get(path, token):
            if path.startswith('search/'):
                return items
            body = 'https://hexagonmath.org/abs/2612.12345v2' if 'owner/proof' in path else 'arxiv:2612.12345'
            return {'encoding': 'base64', 'content': base64.b64encode(body.encode()).decode()}
        self.assertEqual(discovery.github_matches(p, get=get), ['owner/proof'])

    def test_discovery_metadata_persists_without_network(self):
        day = sample_day()
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / 'discovery.json'
            discovery.refresh(path, [day], {}, {}, limit=0, scan=False)
            data = json.loads(path.read_text())
            self.assertEqual(len(data['papers']), 1)
            self.assertEqual(discovery.days(data)[0]['papers'][0]['id'], '2610.00001')
