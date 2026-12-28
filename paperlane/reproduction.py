"""Recompute the dated reproducibility study. Run python3 -m paperlane.reproduction."""
import hashlib
import json
from collections import Counter
from pathlib import Path
from zipfile import ZipFile

STEM = "2026-12-28-b23183428851"
TERMINAL = {"builds", "sorry", "fails", "timeout", "error"}


def summarize(rows, papers):
    # A project can appear on many papers, including on both platforms.
    unique = {}
    for row in rows:
        key = row["record_url"]
        if not key or row["status"] not in TERMINAL:
            raise ValueError("Missing receipt or unknown outcome")
        if key in unique and unique[key]["status"] != row["status"]:
            raise ValueError("Conflicting outcomes for the same receipt")
        unique[key] = row
    receipts = list(unique.values())
    sources = {}
    for source in ("arxiv", "hexagon"):
        records = [set(v) for k, v in papers.items() if k.startswith(source + ":")]
        sources[source] = dict(listed=len(records), checked=sum(bool(v & TERMINAL) for v in records),
                               clean=sum("builds" in v for v in records))
    if sum(s["listed"] for s in sources.values()) != len(papers):
        raise ValueError("Unknown paper source")
    return dict(rows=len(rows), receipts=len(receipts), repositories=len({r["repo"].lower() for r in receipts}),
                outcomes=Counter(r["status"] for r in receipts), sources=sources,
                failures=Counter(r["reason"] or "unspecified" for r in receipts if r["status"] == "fails"),
                incomplete=Counter(r["label"] for r in receipts if r["status"] == "error"),
                zero_theorems=sum(r["status"] == "builds" and r.get("theorems") == 0 for r in receipts),
                unknown_theorems=sum(r["status"] == "builds" and r.get("theorems") is None for r in receipts),
                custom_passes=sum(r["custom_scope"] == "full" and r["status"] == "builds" for r in receipts))


def load(folder=Path("data/snapshots")):
    catalogue = json.loads((folder / (STEM + ".json")).read_text())
    with ZipFile(folder / (STEM + ".zip")) as archive:
        manifest = json.loads(archive.read("manifest.json"))
        raw = archive.read("builds.json")
        if hashlib.sha256(raw).hexdigest() != manifest["downloads"]["builds.json"]["sha256"]:
            raise ValueError("Snapshot checksum mismatch")
        builds = json.loads(raw)
    if not catalogue["revision"] == manifest["revision"] == builds["revision"] or len(builds["builds"]) != manifest["rows"]:
        raise ValueError("Snapshot versions disagree")
    return summarize(builds["builds"], catalogue["papers"])


def article(data):
    n = data["receipts"]
    outcomes = data["outcomes"]
    sources = data["sources"]
    def bar(name, count):
        return (f'<div class="study-bar"><span>{name}</span><strong>{count:,} · {count/n:.1%}</strong>'
                f'<meter aria-label="{name}" value="{count}" max="{n}"></meter></div>')
    bars = "".join(bar(label, outcomes[key]) for key, label in [
        ("builds", "Built without detected gaps"), ("sorry", "Built with gaps"),
        ("fails", "Build failed"), ("timeout", "Timed out"), ("error", "Incomplete check")])
    lines = "".join(f'<tr><th scope="row">{name}</th><td>{s["listed"]:,}</td><td>{s["checked"]:,} ({s["checked"]/s["listed"]:.1%})</td><td>{s["clean"]:,}</td></tr>'
                    for name, s in [("arXiv", sources["arxiv"]), ("Hexagon", sources["hexagon"])])
    fail = data["failures"]
    other = outcomes["fails"] - sum(fail[k] for k in ("setup", "dependencies", "lean"))
    incomplete = data["incomplete"]
    checked = sum(s["checked"] for s in sources.values())
    listed = sum(s["listed"] for s in sources.values())
    return f"""<article class="wrap prose study"><header class="issue-head"><p class="mono kicker">Field notes · 28 December 2026</p>
<h1>Can we rebuild the Lean code behind a paper?</h1>
<p class="lede small">Of {n:,} distinct project checks, <strong>{outcomes['builds']:,} ({outcomes['builds']/n:.1%})</strong> compiled without detected proof gaps. The hard part often came before compilation. We had a check for only {checked:,} of {listed:,} paper records in our catalogue.</p></header>
<h2>What happened on a fresh machine?</h2>
<p>We used a clean runner, the project's Lean toolchain and its build instructions. Some repositories contain several projects. We counted each distinct build receipt once across {data["repositories"]:,} repositories, even when several papers cited the same code.</p>
<figure>{bars}<figcaption>Each bar uses all {n:,} repository checks as its denominator.</figcaption></figure>
<p><strong>Scope review.</strong> Of the {outcomes["builds"]:,} clean labels at capture, {data["zero_theorems"]} recorded zero project theorem declarations and {data["unknown_theorems"]} had no count. The current checker treats an observed zero as incomplete. Requiring a positive inspected count leaves {outcomes["builds"]-data["zero_theorems"]-data["unknown_theorems"]:,} clean observations in this snapshot. The original evidence remains available.</p>
<p>A build can finish while leaving unfinished proofs. For example, Lean accepts <code>sorry</code> as a placeholder. Even a clean build leaves a separate question for the reader. Do the formal statements capture the claims in the paper?</p>
<h2>Where builds stopped</h2>
<p>Among {outcomes["fails"]} failed builds, {fail["setup"]} had a setup problem, {fail["dependencies"]} had dependency problems and {fail["lean"]} reported Lean errors. The other {other} had other or unclassified causes. These categories describe the recorded failure, which may occur before Lean reads a theorem.</p>
<p>We kept {outcomes["timeout"]} timeouts and {outcomes["error"]} incomplete attempts separate. The latter include {incomplete["custom setup required"]} requiring custom setup and {incomplete["partial check passed"]} successful partial replay. A project may need generated inputs, as the <a href="p/2502.10152.html">Thomson example</a> illustrates. We counted {data["custom_passes"]} successful full custom builds in the first bar.</p>
<h2>How much did we reach?</h2>
<p>This table counts each source ID once. A paper can link to several projects, and the same work can appear on both platforms. Here we also include checks of Lean projects inside paper source archives.</p>
<table><thead><tr><th>Source</th><th>Listed</th><th>Checked</th><th>Clean¹</th></tr></thead><tbody>{lines}</tbody></table>
<p>¹ At least one clean result. Checked includes failures, timeouts and incomplete attempts. Listed covers records Paperlane discovered through Lean mentions or project evidence. We cannot extrapolate from this selected sample to all papers or all Lean projects.</p>
<h2>Help a reader repeat your build</h2>
<p>Link a specific release, give the project folder and exact command, and try it on a fresh checkout. Point readers from each claimed result to its Lean declaration. <a href="index.html">Check your paper →</a></p>
<h2>Repeat the analysis</h2>
<p>This snapshot has {data["rows"]:,} paper–project links. Group the <a href="lean/v1/snapshots/{STEM}.zip">downloadable rows</a> by <code>record_url</code> for the chart. Count the <a href="lean/v1/snapshots/{STEM}.json">paper statuses</a> by source for the table. See the <a href="https://github.com/pragyaangaur/paperlane/blob/main/docs/reproduction.md">method and script</a> or <a href="stats.html">current coverage</a>.</p></article>"""


if __name__ == "__main__":
    print(json.dumps(load(), indent=2, sort_keys=True))
