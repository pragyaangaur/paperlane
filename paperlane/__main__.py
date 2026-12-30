"""Forward pre-migration Actions jobs that check out main after planning."""
import os
from pathlib import Path
import subprocess
import sys

if __name__ == "__main__":
    if os.getenv("GITHUB_ACTIONS") != "true" or len(sys.argv) < 2:
        raise SystemExit("Use the paperlane CLI. See docs/rust-migration.md.")
    args = ["bash", "scripts/build-cli.sh"]
    if sys.argv[1] == "lean-run":
        args.append("--verifiers")
    subprocess.run(args, check=True)
    cli = Path(os.environ["RUNNER_TEMP"]) / "paperlane-bin" / "paperlane"
    os.execv(cli, [str(cli), *sys.argv[1:]])
