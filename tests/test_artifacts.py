import io
import json
import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path

from paperlane import artifacts, discovery, render
from tests.test_paperlane import sample_day


def archive(files):
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode='w') as tar:
        for name, body in files.items():
            m = tarfile.TarInfo(name)
            m.size = len(body)
            tar.addfile(m, io.BytesIO(body))
    return buf.getvalue()


class ArtifactTest(unittest.TestCase):
    def test_extract_refuses_traversal(self):
        with tempfile.TemporaryDirectory() as tmp:
            with self.assertRaises(ValueError):
                artifacts.extract_archive(archive({'../outside': b'bad'}), Path(tmp))
            artifacts.extract_archive(archive({'anc/lean/Main.lean': b'theorem x : True := trivial'}), Path(tmp))
            self.assertTrue((Path(tmp) / 'anc/lean/Main.lean').is_file())

    def test_hexagon_zip_archive_namespace(self):
        buf = io.BytesIO()
        with zipfile.ZipFile(buf, "w") as zipped:
            zipped.writestr("lean/lean-toolchain", "leanprover/lean4:v4.36.0")
            zipped.writestr("lean/lakefile.toml", 'name = "test"')
            zipped.writestr("lean/Proof.lean", "theorem test : True := trivial")
            zipped.writestr("paper.tex", "Source https://github.com/owner/proof")
        text, artifact = discovery.inspect_source(buf.getvalue())
        self.assertEqual(artifact["lean_files"], 1)
        self.assertEqual(discovery.source_repos(text), ["owner/proof"])
        identifier = "hexagon:2610.00001v1"
        self.assertEqual(artifacts.source_url(identifier), "https://hexagonmath.org/src/2610.00001v1")
        self.assertEqual(artifacts.report_path(identifier), "lean/artifacts/hexagon/2610.00001v1.html")
        p = dict(sample_day()["papers"][0], source="hexagon", source_artifact={**artifact, "url": artifacts.source_url(identifier)})
        self.assertEqual(artifacts.plan({"papers": {identifier: {"paper": p, "listed": "2026-10-23"}}}, {}), [{"id": identifier, "path": "lean"}])
        with tempfile.TemporaryDirectory() as tmp:
            artifacts.extract_archive(buf.getvalue(), tmp)
            self.assertTrue((Path(tmp) / "lean/Proof.lean").exists())
        self.assertNotEqual(artifacts.report_path(identifier), artifacts.report_path("2610.00001v1"))

    def test_plan_and_publish_source_build(self):
        day = sample_day()
        p = day['papers'][0]
        p['signals']['github'] = []
        p['signals']['lean_repo'] = False
        p['source_artifact'] = {'url': 'https://arxiv.org/src/2610.00001v1', 'lean_files': 3,
                                'project_files': ['anc/lean/lakefile.toml', 'anc/lean/lean-toolchain']}
        identifier = '2610.00001v1'
        catalogue = {'papers': {'arxiv:' + identifier: {'paper': p, 'listed': day['date']}}}
        planned = artifacts.plan(catalogue, {})
        self.assertEqual(planned, [{'id': identifier, 'path': 'anc/lean'}])
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            folder = root / 'results'
            folder.mkdir()
            store = root / 'source-builds.json'
            raw = {'repo': 'arxiv-source/' + identifier, 'artifact_id': identifier, 'archive_sha256': 'a' * 64,
                   'path': 'anc/lean', 'commit': None, 'toolchain': 'leanprover/lean4:v4.36.0', 'status': 'builds',
                   'sorries': 0, 'minutes': 90, 'axioms': [], 'theorems': 3, 'seconds': 5}
            (folder / 'result.json').write_text(json.dumps(raw))
            self.assertEqual(artifacts.record(folder, store, planned), 1)
            result = json.loads(store.read_text())
            self.assertNotIn('repo', result[identifier][0])
            self.assertEqual(result[identifier][0]['archive_sha256'], 'a' * 64)
            self.assertEqual(artifacts.plan(catalogue, result), [])
            out = root / 'site'
            render.build([day], out, 'https://example.org', source_builds=result)
            public = json.loads((out / 'lean/source-builds.json').read_text())['builds'][identifier]
            receipt = public['result']['record_url'].removeprefix('https://example.org/')
            self.assertTrue((out / receipt).exists())
            cite = 'checks/' + Path(receipt).stem + '.html'
            self.assertEqual(public['result']['citation_url'], 'https://example.org/' + cite)
            self.assertIn('a' * 64, (out / cite).read_text())
            self.assertIn('../' + cite, (out / 'p/2610.00001.html').read_text())
            self.assertIn('a' * 64, (out / artifacts.report_path(identifier)).read_text())
            self.assertIn('arXiv source build report', (out / 'p/2610.00001.html').read_text())
            self.assertIn('arxiv-source:' + identifier, (out / 'feed.xml').read_text())
            self.assertIn('builds', json.loads((out / 'lean/catalogue.json').read_text())['papers']['arxiv:2610.00001']['status'])
