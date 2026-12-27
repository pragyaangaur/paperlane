import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from paperlane import leancheck, paper_requests, render
from tests.test_paperlane import sample_day, build_result


class PaperRequestTest(unittest.TestCase):
    def test_strict_paper_references(self):
        cases = {
            'https://arxiv.org/abs/2612.37669v1': 'arxiv:2612.37669v1',
            'https://arxiv.org/pdf/math/0601001v2.pdf': 'arxiv:math/0601001v2',
            'https://hexagonmath.org/pdf/2612.07135v1.pdf': 'hexagon:2612.07135v1',
            'https://hexagonmath.org/2612.07135v1?from=pdf': 'hexagon:2612.07135v1',
            'https://www.hexagonmath.org/2612.07135/': 'hexagon:2612.07135',
            'hexagon:2612.07135': 'hexagon:2612.07135',
        }
        for raw, expected in cases.items():
            self.assertEqual(paper_requests.ref_key(raw), expected)
        for invalid in ['https://evil.example/abs/2612.37669', 'https://arxiv.org.evil.example/abs/2612.37669',
                        'https://hexagonmath.org/2612.07135v0', 'https://arxiv.org/2612.07135',
                        'https://hexagonmath.org/path/2612.07135', 'https://hexagonmath.org.evil.example/2612.07135',
                        'arxiv:2612.37669v0', 'https://arxiv.org/abs/2612.37669;ls', 'https://arxiv.org@evil.example/abs/2612.37669']:
            with self.assertRaises(ValueError):
                paper_requests.ref_key(invalid)

    def test_guest_ticket_is_strict_and_keeps_the_paper_reference(self):
        payload = {"id": "a205405f-08c8-4a1c-bece-3b364621e9a0", "claim": "fd94426d-0b2d-45fc-9c8d-4fb882b795c7",
                   "paper_ref": "hexagon:2612.07136v1", "attempts": 1}
        result = paper_requests.web_request(json.dumps(payload))
        self.assertEqual(result["paper_ref"], payload["paper_ref"])
        self.assertEqual(result["ticket"], payload["id"])
        with self.assertRaises(ValueError):
            paper_requests.web_request(json.dumps(dict(payload, claim="not-a-ticket")))

    def test_issue_queue_recovers_and_limits_requests(self):
        now = leancheck.now()
        def issue(number, login='reader', title='Check paper: arxiv:2612.37669'):
            return {'number': number, 'title': title, 'created_at': leancheck.iso(now), 'state': 'open', 'user': {'login': login, 'type': 'User'}}
        data = {'requests': {f'issue-{n}': {'issue': n, 'actor': 'reader', 'state': 'complete', 'started_at': leancheck.iso(now)} for n in (1, 2, 3)}}
        chosen = paper_requests.select_issue([issue(5, 'someone'), issue(4), issue(6, title='not a check')], data, now)
        self.assertEqual(chosen['id'], 'issue-5')

    def test_requested_discovery_and_actual_publication(self):
        paper = {**sample_day()['papers'][0], 'source': 'arxiv'}
        titles = []
        def inspect(entry, cache, canonical, token, **kwargs):
            self.assertTrue(kwargs['search_unmentioned'])
            self.assertEqual(titles, [paper['title']])
            entry['source_scanned'] = True
            entry['paper']['signals']['github'] = [{'repo': 'x/y', 'lean': True, 'lean_paths': ['lean-toolchain', 'lakefile.toml']}]
        request = {'id': 'manual-12', 'paper_ref': 'arxiv:2610.00001', 'run': 'https://github.com/example/repo/actions/runs/12'}
        with patch('paperlane.discovery.load', return_value={'papers': {}}):
            prepared = paper_requests.prepare(request, fetch=lambda ref: paper, inspect=inspect, on_paper=lambda p: titles.append(p['title']))
        self.assertEqual(prepared['state'], 'checking')
        self.assertEqual(prepared['projects'], [{'repo': 'x/y', 'path': ''}])
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp); store = root/'requests.json'; lean = root/'lean.json'; history = root/'history.json'; archives = root/'archives.json'
            repo_folder = root/'repo-results'; repo_folder.mkdir(); (repo_folder/'result.json').write_text(json.dumps(build_result('builds')))
            paper_requests.start(prepared, store)
            self.assertEqual(paper_requests.load(store)['requests']['manual-12']['state'], 'checking')
            result = paper_requests.publish(prepared, repo_folder, root/'archive-results', store, lean, history, archives)
            self.assertEqual(result['state'], 'complete')
            self.assertEqual(result['observations'][0]['status'], 'builds')
            self.assertTrue(result['observations'][0]['receipt'].endswith('.json'))
            data = paper_requests.load(store)
            out = root/'site'
            render.build([], out, 'https://example.org', lean=json.loads(lean.read_text()), history=json.loads(history.read_text()), requested=data)
            index = json.loads((out/'check-index.json').read_text())
            self.assertEqual(index['latest']['arxiv:2610.00001'], 'manual-12')
            self.assertEqual(index['requests']['manual-12']['observations'][0]['status'], 'builds')
            self.assertTrue((out/result['observations'][0]['receipt']).exists())

    def test_one_off_checks_do_not_update_shared_results(self):
        paper = {**sample_day()["papers"][0], "source": "arxiv"}
        request = {"id": "manual-1", "paper_ref": "arxiv:2610.00001", "paper": paper,
                   "state": "checking", "projects": [{"repo": "x/y", "path": ""}], "archives": [],
                   "run": "https://github.com/example/repo/actions/runs/1"}
        before = paper_requests.STORE.read_bytes()
        shared = Path("data/lean.json").read_bytes()
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp); folder = root / "result"; folder.mkdir()
            (folder / "result.json").write_text(json.dumps(build_result("builds")))
            output = root / "check.json"
            result = paper_requests.one_off(request, folder, root / "no-archives", output)
            self.assertEqual(result["state"], "complete")
            self.assertEqual(result["observations"][0]["status"], "builds")
            self.assertEqual(json.loads(output.read_text()), result)
        self.assertEqual(paper_requests.STORE.read_bytes(), before)
        self.assertEqual(Path("data/lean.json").read_bytes(), shared)

    def test_no_code_or_lookup_failure_is_reported(self):
        p = {**sample_day()['papers'][0], 'source': 'arxiv', 'signals': {'github': [], 'code_links': [], 'mentions_lean': False}}
        def inspect(entry, *args, **kwargs):
            entry['source_scanned'] = True
        request = {'id': 'manual-1', 'paper_ref': 'arxiv:2610.00001', 'run': 'https://github.com/example/repo/actions/runs/1'}
        with patch('paperlane.discovery.load', return_value={'papers': {}}), patch('paperlane.paper_requests.load',return_value={'requests': {}}):
            prepared = paper_requests.prepare(request, fetch=lambda ref: p, inspect=inspect)
        self.assertEqual(prepared['state'], 'no-code')
        public = paper_requests.public_data({'requests': {'manual-1': prepared}})
        self.assertEqual(public['requests']['manual-1']['state'], 'no-code')
