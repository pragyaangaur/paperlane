"""Exercise publication races using tiny local repositories and shallow checkouts."""
import os
from pathlib import Path
import subprocess
import tempfile
import unittest


SCRIPT = Path(__file__).resolve().parents[1] / "scripts/publish-ingestion.sh"


def git(folder, *args):
    return subprocess.run(["git", *args], cwd=folder, check=True, capture_output=True, text=True).stdout.strip()


class IngestionPublication(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        base = Path(temp.name)
        self.remote = base / "remote"
        self.writer = base / "writer"
        self.scan = base / "scan"
        git(base, "init", "--bare", "-b", "main", str(self.remote))
        git(base, "clone", self.remote.as_uri(), str(self.writer))
        self.commit(self.writer, "catalogue", "old")
        git(self.writer, "push", "origin", "main")
        git(base, "clone", "--depth=1", self.remote.as_uri(), str(self.scan))
        self.commit(self.scan, "catalogue", "scan")

    def commit(self, folder, filename, data):
        (folder / filename).write_text(data)
        git(folder, "add", filename)
        git(folder, "-c", "user.name=Test", "-c", "user.email=test@example.org",
            "-c", "commit.gpgsign=false", "commit", "-m", data)

    def publish(self):
        return subprocess.run(["bash", str(SCRIPT), "catalogue"], cwd=self.scan,
                              env=dict(os.environ, GITHUB_ACTIONS="true", GIT_COMMITTER_NAME="Test",
                                       GIT_COMMITTER_EMAIL="test@example.org"),
                              text=True, capture_output=True, timeout=30)

    def test_keeps_receipts_published_during_scan(self):
        self.commit(self.writer, "receipt", "first")
        self.commit(self.writer, "receipt", "second")
        git(self.writer, "push", "origin", "main")
        result = self.publish()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(git(self.remote, "show", "main:catalogue"), "scan")
        self.assertEqual(git(self.remote, "show", "main:receipt"), "second")
        self.assertEqual(git(self.remote, "rev-parse", "main^"), git(self.writer, "rev-parse", "HEAD"))

    def test_never_replaces_another_scan(self):
        self.commit(self.writer, "catalogue", "other")
        git(self.writer, "push", "origin", "main")
        result = self.publish()
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("Metadata changed upstream", result.stderr)
        self.assertEqual(git(self.remote, "show", "main:catalogue"), "other")
