"""Release checks for named Lean declarations, independent of the paper catalogue."""
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import urllib.request

from . import leancheck

OPENAI = "openai/math"
ANTHROPIC = "anthropics/formal-math"
# Review new subject areas before running third-party projects. Never build
# an entire monorepo in response to a single changed theorem.
AREAS = {
    "OAI/Geometry/PlaneColoring": "Plane coloring",
    "OAI/Combinatorics/EuclideanRamsey": "Euclidean Ramsey theory",
    "OAI/Combinatorics/SphericalRamsey": "Spherical Ramsey theory",
    "OAI/Combinatorics/PerfectMatching": "Perfect matching entropy",
}
FOLDERS = {"isp-hilbert-spaces": "Invariant subspaces", "zeta23": "Zeros of the zeta function"}
# New modules in these subjects can enter the queue even when they have no
# predecessor in the initial sample. Unfamiliar subjects stay inventory-only.
NEW_FIELDS = {"Topology", "CategoryTheory", "SetTheory", "MeasureTheory"}
NEW_TOPICS = {
    "coloring", "colouring", "ramsey", "tiling", "tilings", "treewidth",
    "sperner", "kakeya", "kissingnumber", "spherepacking", "poincare",
    "hilbertspaces", "invariantsubspaces", "banachspaces", "ricciflow",
    "minimalsurfaces", "riemannhypothesis", "zetazeros",
    "perfectmatching", "triangulation", "eulercharacteristic", "hadwiger",
}
STORE = Path("data/lab-checks.json")
RELEASES = Path("data/lab-releases.json")
NAME = leancheck.MODULE_RE
SHA = leancheck.COMMIT_RE
SCHEMA = 1


def fetch(url):
    headers = {"User-Agent": "Paperlane-release-checks"}
    if url.startswith("https://api.github.com/") and os.getenv("GH_TOKEN"):
        headers["Authorization"] = "Bearer " + os.environ["GH_TOKEN"]
    with urllib.request.urlopen(urllib.request.Request(url, headers=headers), timeout=30) as r:
        return r.read(2_000_000).decode()


def reviewed_topic(topic):
    slug = re.sub(r"[-_0-9]", "", topic.lower())
    return slug in NEW_TOPICS


def anthropic_folders(root):
    return {**FOLDERS, **{name: name.replace("-", " ").capitalize() for name in root
                          if re.fullmatch("[a-z][a-z0-9-]{1,65}", name) and reviewed_topic(name)}}


def initial_ids():
    if not RELEASES.exists():
        return set()
    inventory = json.loads(RELEASES.read_text())["current"].get(OPENAI, {})
    return set(inventory.get("initial_ids", inventory.get("ids", [])))


def openai_targets(text, baseline=None):
    """Read the bounded declaration/file pairs in OpenAI's v0.4 manifest."""
    body = text.split("\n  main_results:\n", 1)
    if len(body) != 2:
        raise ValueError("OpenAI manifest format changed")
    rows = {}
    for block in re.split(r"(?m)^    - ", body[1])[1:]:
        name = re.search(r"(?m)^      declaration: (\S+)\s*$", block)
        file = re.search(r"(?m)^      file: (\S+)\.lean\s*$", block)
        if not file:
            continue
        area = next((key for key in AREAS if file[1].startswith(key + "/")), None)
        if not area:
            parts = file[1].split("/")
            if (not baseline or not name or len(parts) < 3 or parts[0] != "OAI"
                    or hashlib.sha256(name[1].encode()).hexdigest() in baseline):
                continue
            if parts[1] not in NEW_FIELDS and not (
                    parts[1] in {"Geometry", "Combinatorics", "Analysis"} and reviewed_topic(parts[2])):
                continue
            area = "/".join(parts[:3])
        module = file[1].replace("/", ".")
        if not name or not NAME.fullmatch(module) or not NAME.fullmatch(name[1]):
            raise ValueError("Unrecognized theorem entry in " + area)
        rows.setdefault(area, {}).setdefault(module, []).append(name[1])
    if not set(AREAS).issubset(rows):
        raise ValueError("A reviewed OpenAI topic is missing from the manifest")
    return rows


def anthropic_targets(configs):
    rows = {}
    for config in configs:
        module = config["solution_module"]
        names = config["theorem_names"]
        if (not isinstance(names, list) or not names or not NAME.fullmatch(module)
                or not (module == "Solution" or module.startswith("Solution."))
                or any(not NAME.fullmatch(n) for n in names)):
            raise ValueError("Invalid Anthropic comparator metadata")
        rows.setdefault(module, []).extend(names)
    if not rows:
        raise ValueError("No comparator targets")
    return rows


def load():
    return json.loads(STORE.read_text()) if STORE.exists() else {"schema": SCHEMA, "checks": []}


def discover(repo, get=fetch, commit=None):
    def api(path):
        return json.loads(get(f"https://api.github.com/repos/{repo}/{path}"))
    sha = commit or api("commits/main")["sha"]
    if not SHA.fullmatch(sha):
        raise ValueError("Invalid release commit")
    def tree(ref):
        data = api("git/trees/" + ref)
        if data.get("truncated"):
            raise ValueError("Incomplete repository listing")
        return {x["path"]: x["sha"] for x in data["tree"]}
    root = tree(sha)
    def raw(path):
        return get(f"https://raw.githubusercontent.com/{repo}/{sha}/{path}")
    def job(folder, topic, title, targets):
        names = [name for group in targets.values() for name in group]
        if not 1 <= len(names) <= 200 or len(set(names)) != len(names):
            raise ValueError("Unexpected number of declarations")
        return dict(repo=repo, commit=sha, tree=root[folder], path=folder, topic=topic,
                    title=title, targets=targets, schema=SCHEMA)
    if repo == OPENAI:
        rows = openai_targets(raw("lean/formalization.yaml"), initial_ids())
        return [job("lean", area, AREAS.get(area, area.removeprefix("OAI/").replace("/", " · ")), targets)
                for area, targets in rows.items()]
    if repo != ANTHROPIC:
        raise ValueError("Unknown publisher")
    jobs = []
    for folder, title in anthropic_folders(root).items():
        files = tree(root[folder])
        paths = [name for name in files if re.fullmatch(r"comparator(?:-[\w-]+)?\.json", name)]
        if "comparator" in files:
            paths += ["comparator/" + name for name in tree(files["comparator"])
                      if re.fullmatch(r"config[\w-]*\.json", name)]
        configs = [json.loads(raw(folder + "/" + name)) for name in sorted(paths)]
        jobs.append(job(folder, folder, title, anthropic_targets(configs)))
    return jobs


def publishers(name):
    if name in ("", "both"):
        return (OPENAI, ANTHROPIC)
    if name in (OPENAI, ANTHROPIC):
        return (name,)
    raise ValueError("Unknown lab")


def release_jobs(name, revision):
    repos = publishers(name)
    if revision and (len(repos) != 1 or not SHA.fullmatch(revision)):
        raise ValueError("A revision must identify one lab and a full commit")
    return [job for repo in repos for job in discover(repo, commit=revision or None)]


def plan(jobs, checks, retry=False):
    def identity(c):
        return c["repo"], c["topic"], c["tree"], c["schema"], json.dumps(c["targets"], sort_keys=True)

    latest = {identity(c): c for c in checks}
    pending = []
    for job in jobs:
        previous = latest.get(identity(job))
        if previous and (not retry or previous["outcome"] == "inspected"):
            continue
        pending.append(job)
    return pending


def probe(targets):
    modules = "\n".join("import " + m for m in targets)
    names = [n for group in targets.values() for n in group]
    return f"""import Lean
{modules}
open Lean Elab Command in
#eval show CommandElabM Unit from do
  let env ← getEnv
  for text in ({json.dumps(names)} : List String) do
    let n := text.toName
    let some (.thmInfo _) := env.find? n | throwError "expected a theorem: {{text}}"
    let axs ← collectAxioms n
    let row := Json.mkObj [("name", toJson text), ("axioms", toJson (axs.map Name.toString))]
    IO.println s!"PAPERLANE_LAB {{row.compress}}"
"""


def build(job):
    """Runs only on a hosted runner with no write token or secrets."""
    repo, sha, folder = (job[k] for k in ("repo", "commit", "path"))
    src = Path("checkout")
    project = src / folder
    data = {"outcome": "setup", "rows": []}
    def run(cmd, cwd, timeout=600, capture=False):
        print("+", *cmd, flush=True)
        return subprocess.run(cmd, cwd=cwd, check=True, timeout=timeout, text=True,
                              stdout=subprocess.PIPE if capture else None).stdout
    try:
        run(["git", "init", "-q", str(src)], ".")
        run(["git", "remote", "add", "origin", f"https://github.com/{repo}.git"], src)
        run(["git", "sparse-checkout", "set", "--no-cone", "/" + folder + "/"], src)
        run(["git", "fetch", "--depth=1", "--filter=blob:none", "origin", sha], src)
        run(["git", "checkout", "--detach", sha], src)
        if run(["git", "rev-parse", "HEAD:" + folder], src, capture=True).strip() != job["tree"]:
            raise ValueError("Unexpected release tree")
        if (project / ".lake").exists() or (project / ".lake").is_symlink():
            raise ValueError("Pre-existing build directory")
        toolchain = (project / "lean-toolchain").read_text().strip()
        if not re.fullmatch(r"leanprover/lean4:v[0-9.]+(?:-rc[0-9]+)?", toolchain):
            raise ValueError("Unexpected toolchain")
        data["toolchain"] = toolchain
        run(["elan", "toolchain", "install", toolchain], project, 1200)
        run(["lake", "exe", "cache", "get"], project, 1800)
        data["outcome"] = "build_failed"
        run(["lake", "build", *("+" + m for m in job["targets"])], project, 14400)
        data["outcome"] = "inspection_failed"
        if not set(job["targets"]).issubset(leancheck.project_modules(project)):
            raise ValueError("A target module was not compiled")
        (project / "PaperlaneProbe.lean").write_text(probe(job["targets"]))
        log = run(["lake", "env", "lean", "PaperlaneProbe.lean"], project, 1200, True)
        print(log[-40000:])
        data["rows"] = [json.loads(s.removeprefix("PAPERLANE_LAB ")) for s in log.splitlines()
                        if s.startswith("PAPERLANE_LAB ")]
        data["outcome"] = "inspected"
    except subprocess.TimeoutExpired:
        data["outcome"] = "timeout"
    finally:
        Path("observation.json").write_text(json.dumps(data))


def validate(job, observation):
    """Keep only expected theorem names and small axiom lists from the runner."""
    outcome = observation.get("outcome")
    if outcome not in ("setup", "build_failed", "inspection_failed", "timeout", "inspected"):
        raise ValueError("Unknown check status")
    result = dict(outcome=outcome, rows=[])
    tc = observation.get("toolchain", "")
    if re.fullmatch(r"leanprover/lean4:v[0-9.]+(?:-rc[0-9]+)?", tc):
        result["toolchain"] = tc
    if outcome != "inspected":
        return result
    expected = [n for group in job["targets"].values() for n in group]
    if not expected or "toolchain" not in result or [r.get("name") for r in observation["rows"]] != expected:
        raise ValueError("Incomplete or unexpected theorem list")
    for row in observation["rows"]:
        axioms = row["axioms"]
        if not isinstance(axioms, list) or len(axioms) > 100 or any(not leancheck.AXIOM_NAME_RE.fullmatch(a) for a in axioms):
            raise ValueError("Invalid axiom list")
        label = "gap" if "sorryAx" in axioms else "extra_axioms" if set(axioms) - leancheck.STANDARD_AXIOMS else "standard"
        result["rows"].append(dict(name=row["name"], axioms=sorted(set(axioms)), status=label))
    return result


def record(job, observation, run):
    data = load()
    if any(c["run"] == run and c["topic"] == job["topic"] for c in data["checks"]):
        return
    row = {**job, **validate(job, observation), "run": run,
           "checked_at": datetime.now(timezone.utc).isoformat(timespec="seconds")}
    row["id"] = hashlib.sha256(json.dumps(row, sort_keys=True).encode()).hexdigest()
    data["checks"].append(row)
    STORE.write_text(json.dumps(data, indent=1) + "\n")


if __name__ == "__main__":
    if sys.argv[1] == "plan":
        jobs = release_jobs(os.getenv("LAB_REPO", ""), os.getenv("LAB_REVISION", ""))
        todo = plan(jobs, load()["checks"], os.getenv("RETRY") == "true")
        print("Changed topics:", [j["title"] for j in todo])
        with open(os.environ["GITHUB_OUTPUT"], "a") as out:
            print("matrix=" + json.dumps({"include": todo}), file=out)
            print("count=" + str(len(todo)), file=out)
    elif sys.argv[1] == "build":
        build(json.loads(os.environ["JOB"]))
    elif sys.argv[1] == "record":
        path = Path("observations/observation.json")
        if not path.is_file() or path.is_symlink() or path.stat().st_size > 100000:
            raise ValueError("Missing or oversized runner observation")
        record(json.loads(os.environ["JOB"]), json.loads(path.read_text()), os.environ["RUN"])
