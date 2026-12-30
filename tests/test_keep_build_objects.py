import subprocess
import sys
import tempfile
import unittest
from pathlib import Path


class ScratchObjectsTests(unittest.TestCase):
    def test_only_successful_selected_verifier_objects_survive(self):
        helper = Path(__file__).resolve().parents[1] / "scripts/keep-build-objects.py"
        for layout, prefix in ((".", "proof-"), ("objects", "proof-"), (".", "@default")):
            options = "" if prefix == "@default" else "prefix='proof-'"
            for fail in (False, True):
                with self.subTest(layout=layout, fail=fail), tempfile.TemporaryDirectory() as temp:
                    root = Path(temp)
                    script = root / "author.py"
                    script.write_text(
                        "import sys, tempfile\nfrom pathlib import Path\n"
                        "with tempfile.TemporaryDirectory(prefix='other-') as directory:\n"
                        "    (Path(directory) / 'unrelated').touch()\n"
                        f"with tempfile.TemporaryDirectory({options}) as directory:\n"
                        "    assert not Path(directory).resolve().is_relative_to(Path.cwd())\n"
                        "    out = Path(directory) / sys.argv[1]\n"
                        "    out.mkdir(exist_ok=True)\n"
                        "    (out / 'Main.olean').write_bytes(b'fresh')\n"
                        "    if sys.argv[2] == 'fail': raise SystemExit(7)\n"
                    )
                    result = subprocess.run([sys.executable, str(helper), prefix, layout, "kept",
                                             "author.py", layout, "fail" if fail else "pass"], cwd=root)
                    self.assertEqual(result.returncode, 7 if fail else 0)
                    if fail:
                        self.assertFalse((root / "kept").exists())
                    else:
                        self.assertEqual(list((root / "kept").iterdir()), [root / "kept/Main.olean"])
                        self.assertEqual((root / "kept/Main.olean").read_bytes(), b"fresh")
