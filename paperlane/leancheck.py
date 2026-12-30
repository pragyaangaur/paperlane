"""Temporary import used by the pre-migration long-retry workflow."""
import json
import os
from pathlib import Path
import subprocess
import tempfile


def load(path):
    return json.loads(Path(path).read_bytes())


def long_retry_due(job, result):
    # Rust checks the current index itself. The old caller writes its own output.
    with tempfile.TemporaryDirectory() as folder:
        output = Path(folder) / "retry"
        output.touch()
        env = dict(os.environ, PROJECT=json.dumps(job), GITHUB_OUTPUT=str(output))
        subprocess.run(["cargo", "run", "--locked", "--release", "--quiet", "--",
                        "retry-due"], env=env, check=True)
        return "superseded=true" not in output.read_text().splitlines()
