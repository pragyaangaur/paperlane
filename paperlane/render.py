"""Render the unified Lean paper catalogue, build reports, receipts and data feeds."""

import html
import json
import re
import urllib.parse
import shutil
import xml.etree.ElementTree as ET
from datetime import datetime, timezone
from email.utils import format_datetime, parsedate_to_datetime
from pathlib import Path

from . import artifacts, badge, hexagon, leancheck, licenses, signals


ASSETS = Path(__file__).parent / "assets"


KATEX = "https://cdn.jsdelivr.net/npm/katex@0.16.11/dist"


ARXIV_THANKS = "Thank you to arXiv for use of its open access interoperability."


esc = html.escape


def tex_text(text):
    """Escape a title or abstract and set TeX dashes (-- and ---) between words as real dashes, as LaTeX would."""
    text = re.sub(r"(?<=\w)---(?=\w)", "\u2014", text)
    return esc(re.sub(r"(?<=\w)--(?=\w)", "\u2013", text))


def anchor(p):
    return p["id"].replace("/", "-")


def lean_notes():
    path = Path("data/lean_notes.json")
    return json.loads(path.read_text(encoding="utf-8")) if path.exists() else {}


REPO = "https://github.com/pragyaangaur/paperlane"


FONTS = (
    '<link rel="preload" href="{prefix}assets/fonts/geist-latin.woff2" as="font" type="font/woff2" crossorigin>'
    '<link rel="preload" href="{prefix}assets/fonts/LM-regular.woff2" as="font" type="font/woff2" crossorigin>'
)


LOGO = (
    '<svg class="mark" viewBox="0 0 48 48" aria-hidden="true">'
    '<g class="wind"><path d="M2.6 16.8c2.6.5 4.9.1 7.4-.9"/>'
    '<path d="M.6 27.2c2.8.3 5.2-.4 6.9-2.1 1.8-1.8 1.4-4.6-.7-4.7-2.3-.1-2.9 3-1 4.9 2.1 2.1 5.6 2.1 8.6.6"/>'
    '<path d="M3.4 34.6c2.7.5 5-.2 7.4-1.2"/></g>'
    '<g transform="rotate(-14 29 24)">'
    '<path class="sheet" d="M16.5 8.6c5.3-1.2 10.6 1.1 16.4-.5l5 4.9c-1.6 9.4 1.4 17.9-.6 27.6-6.2 1.6-12.6-1.6-18.6.6-1.8-.2-3.2-1.6-3.1-3.6 1.4-9.4-1.6-19.3.9-29z"/>'
    '<path class="fold" d="M32.9 8.1l.3 5.1 4.7-.2"/><path class="ink" d="M18.7 41.2c.9-1.5 2.4-2 3.9-1.4"/>'
    '<path class="hl" d="M19.6 22.4c4.2-.6 8.6-.4 13.6-.5"/>'
    '<g class="ink"><path d="M20.5 16.6c2.3-1.2 4 .9 6.1-.2 1.9-1 3.3.4 4.9-.3"/><path d="M20.6 22.5c2.8-.9 5 .8 7.6-.1 1.6-.5 2.8 0 4.1-.3"/>'
    '<path d="M20.7 28.5c2.2-.8 4.1.6 6.1-.2"/></g><rect class="qed" x="29.4" y="26.9" width="2.6" height="2.6"/></g></svg>'
)


ICON_GITHUB = '<svg class="i" viewBox="0 0 16 16" aria-hidden="true"><path fill="currentColor" d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38v-1.33c-2.23.48-2.7-1.07-2.7-1.07-.36-.92-.89-1.17-.89-1.17-.73-.5.06-.49.06-.49.8.06 1.23.83 1.23.83.72 1.23 1.88.87 2.34.67.07-.52.28-.87.5-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82a7.6 7.6 0 0 1 4 0c1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48v2.2c0 .21.15.46.55.38A8 8 0 0 0 16 8c0-4.42-3.58-8-8-8z"/></svg>'


THEME_BOOT = (
    "<script>try{if(localStorage.getItem('paperlane-theme')==='dark')document.documentElement.dataset.theme='dark'}catch(e){}</script>"
)


ANALYTICS = {"goatcounter": None}


def analytics_tag():
    """GoatCounter's script when the build has a site code. It sets no cookies."""
    code = ANALYTICS["goatcounter"]
    if not code:
        return ""
    return f'<script data-goatcounter="https://{code}.goatcounter.com/count" async src="https://gc.zgo.at/count.js"></script>'


def page(title, body, prefix, built, description="", base="", kind="page", active="", path=""):
    def nav(href, label, key):
        cur = ' aria-current="page"' if key == active else ""
        return f'<a href="{prefix}{href}"{cur}>{label}</a>'

    return f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{esc(title)}</title>
<meta name="description" content="{esc(description)}">
<meta name="color-scheme" content="light">
<meta name="theme-color" content="#fdfdfc">
<link rel="canonical" href="{esc(base)}/{esc(path)}">
<meta property="og:site_name" content="Paperlane">
<meta property="og:type" content="{'article' if kind in ('single', 'lean-repo') else 'website'}">
<meta property="og:url" content="{esc(base)}/{esc(path)}">
<meta property="og:title" content="{esc(title)}">
<meta property="og:description" content="{esc(description)}">
<meta property="og:image" content="{esc(base)}/assets/og.png">
<meta property="og:image:width" content="1200">
<meta property="og:image:height" content="630">
<meta property="og:image:alt" content="Paperlane: independent Lean build checks for arXiv and Hexagon papers.">
<meta name="twitter:card" content="summary_large_image">
<meta name="twitter:image" content="{esc(base)}/assets/og.png">
{THEME_BOOT}
<link rel="icon" href="{prefix}assets/favicon.svg" type="image/svg+xml">
<link rel="apple-touch-icon" href="{prefix}assets/icon-180.png">
{FONTS.format(prefix=prefix)}
<link rel="stylesheet" href="{KATEX}/katex.min.css">
<link rel="stylesheet" href="{prefix}assets/style.css">
<link rel="alternate" type="application/rss+xml" title="Paperlane" href="{prefix}feed.xml">
<script defer src="{KATEX}/katex.min.js"></script>
<script defer src="{KATEX}/contrib/auto-render.min.js"></script>
<script defer src="{prefix}assets/app.js"></script>
{analytics_tag()}
</head>
<body class="{kind}" data-prefix="{prefix}" data-base="{esc(base)}">
<header class="site">
  <div class="bar">
    <a class="brand" href="{prefix}index.html" aria-label="Paperlane home">{LOGO}<span>Paperlane</span></a>
    <nav class="mono">
      {nav("index.html", "papers", "papers")}
      {nav("lean.html", "repositories", "repositories")}
      {nav("about.html", "about", "about")}
    </nav>
    <div class="tools">
      <form class="lookup mono" action="{prefix}index.html" method="get" role="search">
        <span aria-hidden="true">&gt;</span><input name="q" type="search" placeholder="find paper or repository" aria-label="Open a paper by arXiv or Hexagon link or id" autocomplete="off" spellcheck="false">
      </form>
      <button type="button" class="icon-btn mono" data-theme-toggle title="Dark mode" aria-label="Switch to dark mode">◐</button>
      <a class="icon-btn" href="{REPO}" target="_blank" rel="noopener" title="Source on GitHub" aria-label="Source on GitHub">{ICON_GITHUB}</a>
    </div>
  </div>
</header>
<main>
{body}
</main>
<footer class="site">
  <div class="foot mono">
    <a class="brand small" href="{prefix}index.html">{LOGO}<span>Paperlane</span></a>
    <nav><a href="{prefix}index.html">papers</a><a href="{prefix}lean.html">repositories</a><a href="{prefix}about.html">about</a><a href="{prefix}feed.xml">Lean RSS</a><a href="{REPO}" target="_blank" rel="noopener">source</a></nav>
    <span class="built">updated {esc(built)}</span>
  </div>
</footer>
</body>
</html>
"""


def authors_text(authors, limit=6):
    if len(authors) <= 2:
        return " and ".join(authors)
    shown = authors[:limit]
    rest = len(authors) - len(shown)
    if rest:
        return ", ".join(shown) + f" and {rest} more"
    return ", ".join(shown[:-1]) + " and " + shown[-1]


LEAN_ORDER = {s: i for i, s in enumerate(leancheck.STATUSES)}


def lean_papers(repo, days):
    """Every listed paper that links this repository, newest first, one entry per arXiv id."""
    seen, out = set(), []
    for d in days:
        for p in d["papers"]:
            key = (p.get("source", "arxiv"), p["id"])
            if key in seen:
                continue
            if any(g["repo"] == repo for g in (p.get("signals") or {}).get("github", [])):
                seen.add(key)
                out.append((p, d))
    return out


def axioms_html(r):
    """What the axiom check found, for a result that built."""
    axs = r.get("axioms")
    if axs is None:
        why = r.get("axiom_note") or "this result is from before the axiom check was added"
        return f'not checked <span class="mono faint">({esc(why)})</span>'
    thms = r.get("theorems")
    of = f" across {thms:,} theorem declarations inspected" if thms is not None else ""
    if not axs:
        return f"only the standard three (propext, Classical.choice, Quot.sound){esc(of)}"
    names = ", ".join(f'<code>{esc(a)}</code>' for a in axs)
    return f"{len(axs)} beyond the standard three{esc(of)}: {names}"


def duration(sec):
    if sec is None:
        return ""
    if sec < 90:
        return f"{sec} seconds"
    m = round(sec / 60)
    return f"{m} minute{'s' if m != 1 else ''}"


def size_html(r):
    parts = []
    if r.get("lean_files") is not None:
        parts.append(f"{r['lean_files']:,} Lean file{'s' if r['lean_files'] != 1 else ''}, {r.get('lean_lines') or 0:,} lines")
    d = r.get("declarations")
    if d:
        parts.append(f"{d['theorems']:,} source-authored theorems, {d['definitions']:,} definitions, {d['types']:,} types"
                     + (f", {d['axioms']:,} declared axiom{'s' if d['axioms'] != 1 else ''}" if d["axioms"] else ""))
    return "; ".join(parts)


def history_html(hist, repo=None, prefix="../../"):
    """A table of every check of the project, newest first."""
    if not hist:
        return ""
    rows = []
    for h in reversed(hist[-30:]):
        d = h.get("declarations") or {}
        lines = "" if h.get("lean_lines") is None else f"{h['lean_lines']:,}"
        date = esc((h.get("checked_at") or "")[:10])
        if repo:
            href, _ = leancheck.history_evidence(repo, h)
            date = f'<a href="{prefix}{esc(href)}">{date}</a>'
        rows.append(f'<tr><td class="mono">{date}</td>'
                    f'<td class="mono">{esc((h.get("commit") or "")[:8])}</td><td>{esc(h.get("status") or "")}</td>'
                    f'<td class="fig">{h.get("sorries") or 0}</td><td class="fig">{d.get("theorems", "")}</td>'
                    f'<td class="fig">{lines}</td></tr>')
    return ('<h2>History</h2><p>Every check of this project, newest first. A new commit on the default branch is built again within a few days.</p>'
            '<table class="lean-history"><thead><tr><th>checked</th><th>commit</th><th>result</th><th>sorry</th><th>theorems</th><th>lines</th></tr></thead>'
            f'<tbody>{"".join(rows)}</tbody></table>')


def licence_html(lic):
    text = esc(licenses.label(lic))
    if lic and lic.get("url"):
        text = f'<a href="{esc(lic["url"])}" target="_blank" rel="noopener">{text}</a>'
    return text + ' <span class="mono faint">(the authors\' licence, on the default branch)</span>'


def theorem_report_html(r):
    report = r.get("theorem_report")
    if report is None:
        return '<h2>Theorem details</h2><p>The individual theorem statements and dependencies have not been collected yet.</p>'
    rows = []
    for theorem in report["rows"]:
        axioms = theorem["axioms"]
        deps = ", ".join(esc(a) for a in axioms) or "none"
        if theorem.get("axioms_truncated"):
            deps += " (list truncated)"
        statement = esc(theorem["statement"]) + (" …" if theorem.get("statement_truncated") else "")
        expanded_html = ""
        if theorem.get("expanded_statement"):
            expanded = esc(theorem["expanded_statement"]) + (" …" if theorem.get("expanded_statement_truncated") else "")
            expanded_html = f'<p>Unfolded theorem type:</p><pre class="mono">{expanded}</pre>'
        hypothesis_html = ""
        if theorem.get("hypotheses") is not None:
            binders = [f'<li><code>{esc("_" if "._@._internal._hyg." in h["name"] else h["name"])} : {esc(h["type"])}</code>{" …" if h.get("type_truncated") else ""}</li>' for h in theorem["hypotheses"]]
            hypothesis_html = '<p>Propositional hypotheses in the theorem type:</p>' + (f'<ul>{"".join(binders)}</ul>' if binders else '<p>None</p>')
            if theorem.get("hypotheses_truncated"):
                hypothesis_html += '<p>Hypothesis list truncated.</p>'
        rows.append(f'<details id="theorem-{esc(theorem["name"])}"><summary class="mono">{esc(theorem["name"])}</summary>'
                    f'<pre class="mono">{statement}</pre>{expanded_html}<p>Axiom dependencies: {deps}</p>{hypothesis_html}</details>')
    return (f'<h2>Theorem details</h2><p>Showing {len(rows)} of {report["total"]} source-authored theorems '
            + ('with author-mapped declarations first. ' if report.get("selection") == "author-prioritised" else 'in alphabetical order. ')
            + 'These Lean statements and their individual axiom dependencies were read '
            'from the compiled environment, including any dependency on <code>sorryAx</code>.</p>'
            + "".join(rows))


def mapping_provenance(r, m):
    if m.get("origin") == "repository-documentation" and m.get("reference"):
        return "Author documentation: " + source_file_links(r, [m["reference"]])
    return "Author manifest"


def mapping_scope_html(r, p, current_only=False):
    sections = []
    for m in leancheck.paper_mapping(r, p.get("source", "arxiv"), p["id"], p.get("version")):
        if not m.get("scope") or (current_only and not m["current_version"]):
            continue
        identifier = f'{m["source"]}:{m["id"]}v{m["version"]}'
        sections.append(f'<section class="formalization-scope"><h2>Author’s formalization scope</h2>'
                        f'<p class="mono faint">{esc(identifier)} · {mapping_provenance(r, m)}</p>'
                        f'<p>{esc(m["scope"])}</p></section>')
    return "".join(sections)


def mapping_results_html(r, p, repo_page="", current_only=False):
    sections = []
    for m in leancheck.paper_mapping(r, p.get("source", "arxiv"), p["id"], p.get("version")):
        if not m["results"] or (current_only and not m["current_version"]):
            continue
        rows = []
        for result in m["results"]:
            declaration = result["declaration"]
            name = esc(declaration)
            found = result["declaration_found"]
            if found:
                name = f'<a href="{esc(repo_page)}#theorem-{esc(urllib.parse.quote(declaration, safe=""))}">{name}</a>'
            status = "declaration found" if found else ("declaration not observed in report" if found is False else "compiled declaration lookup pending")
            source = f' · <a href="{esc(result["source_url"])}" target="_blank" rel="noopener">Lean source</a>' if result.get("source_url") else ""
            note = f' · {esc(result["note"])}' if result.get("note") else ""
            rows.append(f'<li><strong>{esc(result["label"])}</strong> · <code>{name}</code>{source} · {status}{note}</li>')
        version = "matches the linked paper version" if m["current_version"] else "different paper version"
        sections.append(f'<h3>{tex_text(p["title"])} ({esc(m["source"])}:{esc(m["id"])}v{m["version"]})</h3>'
                        f'<p>{version} · {mapping_provenance(r, m)}</p><ul>{"".join(rows)}</ul>')
    return "".join(sections)


def mapping_html(r, papers):
    sections = "".join(mapping_results_html(r, p) for p, _ in papers)
    if not sections:
        return f'<h2>Paper correspondence</h2><p>No author-supplied result mapping has been recorded. Authors can <a href="{REPO}/blob/main/docs/lean-records.md">add <code>paperlane.json</code></a> to their project.</p>'
    return ('<h2>Paper correspondence</h2><p>The following mapping comes from author-supplied manifests or the project’s documented correspondence. '
            'Paperlane checks whether named declarations were observed in the compiled environment. '
            'The mathematical correspondence itself is an author claim.</p>' + sections)


def theorem_count_html(r):
    inspected = r.get("theorems")
    authored = (r.get("declarations") or {}).get("theorems")
    if inspected is None or authored is None:
        return ""
    return (f'<p class="count-explanation"><strong>How the theorem counts work.</strong> '
            f'The source-declaration count is {authored:,}; it identifies theorems with their own source locations '
            'and excludes internal names, auxiliary recursors and no-confusion declarations. '
            f'The axiom check inspects {inspected:,} theorem constants in the project’s compiled modules, including generated auxiliaries '
            'and declarations without their own source range. Neither count measures the number of results in the mathematical paper.</p>')


def source_file_links(r, paths):
    ref = r.get("commit") or "HEAD"
    repo = r["repo"]
    return ", ".join(f'<a class="mono" href="https://github.com/{esc(repo)}/blob/{esc(ref)}/{esc(a)}" target="_blank" rel="noopener">{esc(a)}</a>' for a in paths)


def external_input_html(r):
    docs = leancheck.current_assumptions(r.get("assumptions") or [])
    axioms = leancheck.current_axiom_files(r)
    inputs = leancheck.current_external_inputs(r) or []
    parts = []
    if axioms:
        parts.append(f'<h2>Author axiom documentation</h2><p>{source_file_links(r, axioms)}. These files may contain axiom-check output or an axiom catalogue. Paperlane’s observed axiom results are listed above.</p>')
    if docs or inputs:
        parts.append('<h2>External mathematical inputs</h2><p>Explicit hypotheses in a theorem can express results the project assumes. '
                     'They differ from axioms in Lean’s environment. The statuses here come from the authors’ documentation.</p>')
        if docs:
            parts.append(f'<p>Input documentation: {source_file_links(r, docs)}.</p>')
        if inputs:
            parts.append('<ul>')
            for status in ("assumed", "proved", "derived", "retired", "unknown"):
                for entry in inputs:
                    if entry["status"] != status:
                        continue
                    detail = " · ".join(esc(v) for v in (entry.get("declaration"), entry.get("reference"), entry.get("note")) if v)
                    catalogue = f' · {source_file_links(r, [entry["catalogue"]])}' if entry.get("catalogue") else ""
                    parts.append(f'<li><strong>{esc(entry["label"])}</strong> · {status} <span class="mono faint">({esc(entry["author_status"])})</span>'
                                 + (f' · {detail}' if detail else "") + catalogue + '</li>')
            parts.append('</ul>')
    return "".join(parts)


def lean_repo_html(r, papers, kept, base, built, lic=None, hist=None):
    repo = r["repo"]
    prefix = "../../"
    img = f"{base}/lean/{repo}.svg"
    page_url = f"{base}/lean/{repo}.html"
    md = f"[![{badge.LEFT}: {badge.value(r)}]({img})]({page_url})"
    html_snip = f'<a href="{page_url}"><img src="{img}" alt="{badge.LEFT}: {badge.value(r)}"></a>'
    rows = [("result", esc(leancheck.label(r)) + (f' <span class="mono faint">({esc(r["detail"])})</span>' if r.get("detail") and r["status"] not in ("builds", "sorry") else ""))]
    if r.get("commit"):
        rows.append(("commit", f'<a class="mono" href="https://github.com/{esc(repo)}/tree/{esc(r["commit"])}" target="_blank" rel="noopener">{esc(r["commit"][:12])}</a>'))
    if r.get("source"):
        rows.append(("built", "the requested pinned revision" if r["source"] == "pinned revision" else "the newest commit on the default branch"))
    if r.get("requested_commit"):
        rows.append(("requested commit", f'<code>{esc(r["requested_commit"])}</code>'))
    if r.get("toolchain"):
        rows.append(("lean", f'<span class="mono">{esc(r["toolchain"])}</span>'))
    if r.get("mathlib"):
        rows.append(("mathlib", f'<a class="mono" href="https://github.com/leanprover-community/mathlib4/tree/{esc(r["mathlib"])}" target="_blank" rel="noopener">{esc(r["mathlib"][:12])}</a>'))
    if r.get("challenge_sorries"):
        n = r["challenge_sorries"]
        rows.append(("challenge", f'{n} sorry warning{"s" if n != 1 else ""} in a statements-only file (the Palomar challenge named in <span class="mono">comparator.json</span>, or a file called Challenge or Statements), which states theorems with <code>sorry</code> on purpose. They are not counted, because other modules hold the proofs.'))
    if r["status"] in ("builds", "sorry"):
        rows.append(("axioms", axioms_html(r)))
    if r.get("depends_on_sorry"):
        rows.append(("sorry dependency", "A theorem in the inspected proof modules depends on <code>sorryAx</code>."))
    if r.get("reports"):
        ref = r.get("commit") or "HEAD"
        kind = lambda a: "blob" if "." in a.rsplit("/", 1)[-1] else "tree"
        links = ", ".join(f'<a class="mono" href="https://github.com/{esc(repo)}/{kind(a)}/{esc(ref)}/{esc(a)}" target="_blank" rel="noopener">{esc(a)}</a>' for a in r["reports"])
        rows.append(("report", f'{links} <span class="mono faint">(the authors\' own verification report, not read by Paperlane)</span>'))
    if r.get("path"):
        rows.append(("folder", f'<span class="mono">{esc(r["path"])}</span>'))
    if size_html(r):
        rows.append(("size", esc(size_html(r))))
    if r.get("build_seconds") is not None:
        rows.append(("build time", esc(duration(r["build_seconds"])) + ' <span class="mono faint">(lake build only)</span>'))
    rows.append(("licence", licence_html(lic)))
    rows.append(("checked", esc(r["checked_at"][:10])))
    record_path, _ = leancheck.evidence_record(repo, r)
    rows.append(("record", f'<a href="{prefix}{esc(record_path)}">immutable JSON for this check</a>'))
    if r.get("run"):
        rows.append(("log", f'<a href="{esc(r["run"])}" target="_blank" rel="noopener">the build run on GitHub</a>'))
    facts = "".join(f'<div><dt class="mono">{k}</dt><dd>{v}</dd></div>' for k, v in rows)
    assumed = external_input_html(r)
    note = ""
    n = lean_notes().get(repo)
    if n:
        extra = " ".join(f'<a href="{esc(u)}" target="_blank" rel="noopener">{esc(t)}</a>.' for t, u in n.get("links", []))
        note = f'<h2>Note from the author</h2><p class="assumed">{esc(n["text"])} {extra}</p>'
    items = []
    for p, d in papers:
        source = p.get("source", "arxiv")
        href = f"{prefix}p/{catalogue_slug(p)}.html" if catalogue_slug(p) in kept else p["links"]["abs"]
        identifier = "arXiv" if source == "arxiv" else "hexagon"
        origin = next((g.get("discovery") for g in (p.get("signals") or {}).get("github", []) if g["repo"] == repo), None)
        detail = f" · {esc(origin)}" if origin else ""
        items.append(f'<li><a href="{esc(href)}">{tex_text(p["title"])}</a> <span class="mono faint">{identifier}:{esc(p["id"])} · {esc(d["date"])}{detail}</span></li>')
    body = f"""<div class="wrap prose lean-page">
  <header class="issue-head"><p class="kicker mono"><a href="{prefix}lean.html">lean builds</a></p>
  <h1 class="mono repo"><a href="https://github.com/{esc(repo)}" target="_blank" rel="noopener">{esc(repo)}</a></h1>
  <p class="badge-img"><img src="{prefix}lean/{esc(repo)}.svg" alt="{esc(badge.LEFT)}: {esc(badge.value(r))}"> <button type="button" class="link mono share-btn" data-share="lean">share this result</button></p></header>
  {"".join(mapping_scope_html(r, p) for p, _ in papers)}
  <dl class="facts">{facts}</dl>
  {theorem_count_html(r)}
  {note}
  {assumed}
  {mapping_html(r, papers)}
  {theorem_report_html(r)}
  {history_html(hist, repo, prefix)}
  <h2>Associated papers</h2>
  <ul class="lean-papers">{''.join(items) or '<li>None in the stored issues.</li>'}</ul>
  <h2>What this checks</h2>
  <p>Paperlane cloned the repository, installed the Lean version named in <code>lean-toolchain</code>, downloaded Mathlib's cache when the project uses Mathlib and ran <code>lake build</code> on a clean machine. It counted the <code>declaration uses sorry</code> warnings. After a passing build it listed every axiom that the project's theorems rest on, as <code>#print axioms</code> would, and reports any beyond <code>propext</code>, <code>Classical.choice</code> and <code>Quot.sound</code>. An extra axiom can be a declared <code>axiom</code> or a use of <code>native_decide</code>. A passing build shows the project compiles at that commit. It does not show that the Lean statements match the theorems in the paper.</p>
  <p>The check runs again when a new version of a paper links the repository. To ask for a check sooner or to report a wrong result, <a href="{REPO}/issues" target="_blank" rel="noopener">open an issue</a>.</p>
  <h2>Add the badge to your README</h2>
  <p>The badge shows the newest result and links back to this page.</p>
  <div class="snippet"><div class="md-bar"><span class="mono">markdown</span><button type="button" class="link mono" data-copy-from="#snip-md" data-track="copy-badge-md">copy</button></div><pre id="snip-md">{esc(md)}</pre></div>
  <div class="snippet"><div class="md-bar"><span class="mono">html</span><button type="button" class="link mono" data-copy-from="#snip-html" data-track="copy-badge-html">copy</button></div><pre id="snip-html">{esc(html_snip)}</pre></div>
  <p>To restyle it, the same result is available as shields.io endpoint JSON: <code>https://img.shields.io/endpoint?url={esc(urllib.parse.quote(f"{base}/lean/{repo}.json", safe=""))}</code>. For a paper with several Lean projects, <code>{esc(base)}/lean/arxiv/&lt;arXiv id&gt;.svg</code> shows the best result among them.</p>
</div>"""
    desc = f"Paperlane's Lean build check for {repo}: {leancheck.label(r)}."
    return page(f"{repo} · Lean build · Paperlane", body, prefix, built, desc, base, "lean-repo", "", f"lean/{repo}.html")


def lean_index_html(results, papers_of, kept, base, built):
    order = sorted(results.values(), key=lambda r: (LEAN_ORDER[r["status"]], r["repo"].lower()))
    counts = {s: sum(1 for r in order if r["status"] == s) for s in leancheck.STATUSES}
    rows = []
    for r in order:
        first = papers_of[r["repo"]][0][0] if papers_of[r["repo"]] else None
        title = f'<span class="t">{tex_text(first["title"])}</span>' if first else ""
        rows.append(f'<li><a href="lean/{esc(r["repo"])}.html"><img src="lean/{esc(r["repo"])}.svg" alt="{esc(badge.value(r))}" loading="lazy">'
                    f'<span class="mono repo">{esc(r["repo"])}</span>{title}'
                    + ('<span class="mono faint assumed-tag">has input documentation</span>' if leancheck.current_assumptions(r.get("assumptions") or []) else "")
                    + (f'<span class="mono faint assumed-tag">{len(r["axioms"])} extra axiom{"s" if len(r["axioms"]) != 1 else ""}</span>' if r.get("axioms") and r["status"] in ("builds", "sorry") else "") + '</a></li>')
    summary = (f'{len(order)} repositories checked: {counts["builds"]} build with no sorry, {counts["sorry"]} build with sorry, '
               f'{counts["fails"]} fail, {counts["timeout"]} too large to build within the time limit and {counts["error"]} could not be checked.')
    body = f"""<div class="wrap">
  <header class="issue-head"><p class="kicker mono">lean builds</p><h1>Checked <em>repositories</em></h1>
  <p class="lede small">Paperlane checks discovered Lean projects from arXiv and Hexagon on a clean machine with <code>lake build</code>. {esc(summary)} <a href="about.html#tags">What the results mean</a>.</p>
  <p class="lede small">Wrote one of these papers? Open your project's page and copy its badge into your README. It always shows the newest result and links back to the evidence.</p></header>
  <p class="mono faint">Browse the <a href="index.html">paper catalogue</a> or <a href="lean/hexagon-papers.json">Hexagon Lean records</a>.</p>
  <ul class="lean-list">{''.join(rows)}</ul>
  <section class="prose lean-data" id="data">
    <h2>Use the results</h2>
    <p>Every result is published each day in two files that other sites and tools are welcome to read. <a href="lean/papers.json">lean/papers.json</a> lists every paper that links a checked Lean project, keyed by arXiv id. Each entry links the arXiv paper, the code and its evidence page, and gives the build status, the sorry count, extra axioms, the commit, the toolchain, the Mathlib revision and the code licence. <a href="lean/feed.xml">lean/feed.xml</a> is an RSS feed of the newest checks.</p>
    <p>Versioned Source archive results have a separate <a href="lean/source-builds.json">source build JSON index</a>.</p>
    <p>The results themselves are free to reuse under <a href="https://creativecommons.org/licenses/by/4.0/" target="_blank" rel="noopener">CC BY 4.0</a> with a link back to Paperlane. The Lean code belongs to each paper's authors and stays under their own licence, which is why the licence is listed with every result.</p>
  </section>
</div>"""
    return page("Lean builds · Paperlane", body, "", built, summary, base, "lean-index", "repositories", "lean.html")


LEAN_FIELDS = ("status", "sorries", "depends_on_sorry", "theorems", "declarations", "axioms", "axiom_note", "reason", "lean_errors", "detail",
               "commit", "source", "requested_commit", "toolchain", "mathlib", "path", "assumptions", "reports", "lean_files", "lean_lines",
               "build_seconds", "checked_at", "run", "theorem_report")


def lean_by_source(results, days, base, built, licences=None, history=None, source="arxiv"):
    """Every paper that links a checked Lean project, keyed by its source identifier.

    A paper keeps its first listing date. Each repository record is dated by checked_at and
    links to its page on Paperlane, so a site that shows the status can link back to the evidence.
    """
    papers = {}
    for d in sorted(days, key=lambda d: d["date"]):
        for p in d["papers"]:
            repos = [g["repo"] for g in (p.get("signals") or {}).get("github", []) if g.get("lean") and g["repo"] in results]
            if not repos:
                continue
            metadata = {source: p["id"], "title": p["title"], "listed": d["date"],
                        "url": f"https://arxiv.org/abs/{p['id']}" if source == "arxiv" else p["links"]["abs"], "repos": {}}
            if source == "hexagon":
                metadata.update(source="hexagon", arxiv_id=p.get("arxiv_id"), contributors=p.get("authors", []),
                                paper_license=p.get("license"), authorship_mode=p.get("authorship_mode"),
                                human_understanding=p.get("human_understanding"))
            e = papers.setdefault(p["id"], metadata)
            e["title"], e["version"] = p["title"], p.get("version")
            for repo in repos:
                r = results[repo]
                lic = (licences or {}).get(repo)
                e["repos"][repo] = {"repo": repo, "url": f"https://github.com/{repo}", "page": f"{base}/lean/{repo}.html",
                                    "badge": f"{base}/lean/{repo}.svg", "label": leancheck.label(r),
                                    "linked_version": None if any(((g.get("discovery") or "").startswith("GitHub README") or g.get("discovery") == "linked arXiv paper") for g in (p.get("signals") or {}).get("github", []) if g["repo"] == repo) else p.get("version"),
                                    "discovery": next((g.get("discovery") for g in (p.get("signals") or {}).get("github", []) if g["repo"] == repo), None),
                                    "license": ({k: lic.get(k) for k in ("spdx", "name", "url", "checked_at")} if lic else None),
                                    **{k: r.get(k) for k in LEAN_FIELDS},
                                    "record_url": f"{base}/{leancheck.evidence_record(repo, r)[0]}",
                                    "assumptions": leancheck.current_assumptions(r.get("assumptions") or []),
                                    "axiom_files": leancheck.current_axiom_files(r),
                                    "external_inputs": leancheck.current_external_inputs(r),
                                    "paper_mapping": leancheck.paper_mapping(r, p.get("source", "arxiv"), p["id"], p.get("version")),
                                    "history": [{**{k: v for k, v in h.items() if k != "evidence"},
                                                 "record_url": f"{base}/{leancheck.history_evidence(repo, h)[0]}"}
                                                for h in (history or {}).get(repo, [])]}
    for e in papers.values():
        e["repos"] = list(e["repos"].values())
        for r in e["repos"]:
            for mapping in r["paper_mapping"]:
                mapping["matches_linked_version"] = mapping["current_version"]
                mapping["current_version"] = mapping["version"] == e.get("version")
    return {"schema": 1, "generated": built,
            "about": f"Paperlane's Lean build checks for papers associated with public Lean projects, keyed by {source} id. "
                     "'builds' means the project compiled with no sorry on a clean machine. It does not mean the Lean "
                     "statements match the theorems in the paper. Axioms beyond propext, Classical.choice and Quot.sound "
                     "are listed under axioms (null when not checked). Each Lean project belongs to its authors: license gives "
                     "the code licence GitHub detects on the repository's default branch (spdx null means no licence file, "
                     "so the code is not licensed for reuse; license null means not looked up yet). declarations counts what the "
                     "authors declared (generated names left out); theorems counts all theorem constants inspected by the axiom audit, including generated helpers. paper_mapping contains author scope and commit-pinned source links when supplied. build_seconds times lake build alone, and history lists every "
                     "check, oldest first. Fields added later are null on older checks.",
            "papers": dict(sorted(papers.items()))}


def lean_by_arxiv(results, days, base, built, licences=None, history=None):
    return lean_by_source(results, days, base, built, licences, history, source="arxiv")


def lean_feed(data, base, built_dt, limit=60, source="arxiv"):
    """RSS of the Lean results, one item per paper and repository, newest check first."""
    rows = [(r["checked_at"] or "", e, r) for e in data["papers"].values() for r in e["repos"]]
    rows.sort(key=lambda x: x[0], reverse=True)
    items = []
    for when, e, r in rows[:limit]:
        try:
            pub = format_datetime(datetime.fromisoformat(when.replace("Z", "+00:00")))
        except ValueError:
            continue
        item_source = e.get("source", "arxiv") if source == "all" else source
        source_name = "arXiv" if item_source == "arxiv" else "Hexagon"
        desc = (f"<p>{esc(e['title'])} ({source_name}:{esc(e[item_source])})</p><p>{esc(r['repo'])}: {esc(r['label'])}</p>"
                f"<p>Code licence: {esc(licenses.label(r.get('license')))}</p>"
                f"<p><a href=\"{esc(e['url'])}\">{source_name}</a> · <a href=\"{esc(r['url'])}\">code</a> · <a href=\"{esc(r['page'])}\">evidence</a></p>")
        items.append(f"<item><title>{esc(r['label'] + ': ' + e['title'])}</title><link>{esc(r['page'])}</link>"
                     f"<guid isPermaLink=\"false\">lean:{"" if item_source == "arxiv" else item_source + ":"}{esc(e[item_source])}:{esc(r['repo'])}:{esc(when)}</guid>"
                     f"<pubDate>{pub}</pubDate><description>{esc(desc)}</description></item>")
    feed_path = {"arxiv": "lean/feed.xml", "hexagon": "lean/hexagon-feed.xml", "all": "feed.xml"}[source]
    return f"""<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:atom="http://www.w3.org/2005/Atom">
<channel>
<title>Paperlane: {"Hexagon " if source == "hexagon" else ""}Lean build results</title>
<link>{esc(base)}/lean.html</link>
<atom:link href="{esc(base)}/{feed_path}" rel="self" type="application/rss+xml"/>
<description>Build results for Lean projects linked from {"arXiv and Hexagon" if source == "all" else source} papers, newest check first.</description>
<language>en</language>
<lastBuildDate>{format_datetime(built_dt)}</lastBuildDate>
{chr(10).join(items)}
</channel>
</rss>
"""


def write_evidence(out, repo, r, history):
    """Publish full observations and preserve legacy summary URLs even after enrichment."""
    records = [leancheck.evidence_record(repo, r)]
    for h in history:
        records.append(leancheck.evidence_record(repo, h, legacy=True))
        if isinstance(h.get("evidence"), dict):
            records.append(leancheck.history_evidence(repo, h))
    for path, content in records:
        target = out / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(content, encoding="utf-8")


def lean_site(out, results, days, kept, base, built, licences=None, history=None, hex_days=()):
    """lean.html, plus a page and badge for every checked repository and both source indexes."""
    licences, history = licences or {}, history or {}
    (out / "lean").mkdir(exist_ok=True)
    papers_of = {repo: lean_papers(repo, days + list(hex_days)) for repo in results}
    paths = []
    for repo, r in results.items():
        folder = out / "lean" / repo.split("/")[0]
        folder.mkdir(parents=True, exist_ok=True)
        name = repo.split("/")[1]
        write_evidence(out, repo, r, history.get(repo, []))
        (folder / f"{name}.svg").write_text(badge.svg(r))
        (folder / f"{name}.json").write_text(json.dumps(badge.endpoint(r)) + "\n")
        (folder / f"{name}.html").write_text(lean_repo_html(r, papers_of[repo], kept, base, built, licences.get(repo), history.get(repo)))
        paths.append(f"lean/{repo}.html")
    (out / "lean.html").write_text(lean_index_html(results, papers_of, kept, base, built))
    data = lean_by_arxiv(results, days, base, built, licences, history)
    (out / "lean" / "papers.json").write_text(json.dumps(data, ensure_ascii=False, indent=1) + "\n")
    # One badge per arXiv id, for an author who would rather point at the paper than the repository.
    (out / "lean" / "arxiv").mkdir(exist_ok=True)
    for pid, e in data["papers"].items():
        best = min(e["repos"], key=lambda x: LEAN_ORDER[x["status"]])
        (out / "lean" / "arxiv" / f"{pid.replace('/', '-')}.svg").write_text(badge.svg(results[best["repo"]]))
    built_dt = datetime.strptime(built, "%Y-%m-%d %H:%M UTC").replace(tzinfo=timezone.utc)
    (out / "lean" / "feed.xml").write_text(lean_feed(data, base, built_dt))
    hdata = lean_by_source(results, hex_days, base, built, licences, history, source="hexagon")
    (out / "lean" / "hexagon-papers.json").write_text(json.dumps(hdata, ensure_ascii=False, indent=1) + "\n")
    (out / "lean" / "hexagon-feed.xml").write_text(lean_feed(hdata, base, built_dt, source="hexagon"))
    (out / "lean" / "hexagon").mkdir(exist_ok=True)
    for pid, entry in hdata["papers"].items():
        best = min(entry["repos"], key=lambda x: LEAN_ORDER[x["status"]])
        (out / "lean" / "hexagon" / f"{pid}.svg").write_text(badge.svg(results[best["repo"]]))
    combined = {"papers": {**{f"arxiv:{k}": v for k, v in data["papers"].items()}, **{f"hexagon:{k}": v for k, v in hdata["papers"].items()}}}
    (out / "feed.xml").write_text(lean_feed(combined, base, built_dt, source="all"))
    return ["lean.html"] + sorted(paths)


def paper_builds(p):
    return [g["build"] for g in (p.get("signals") or {}).get("github", []) if g.get("build")]


def single_mapping_html(p):
    parts = []
    for r in paper_builds(p):
        scope = mapping_scope_html(r, p, current_only=True)
        results = mapping_results_html(r, p, f'../lean/{r["repo"]}.html', current_only=True)
        if scope or results:
            parts.append(scope + (f'<section class="paper-correspondence"><h2>Numbered results in Lean</h2><p>Author-documented correspondence. Source links open the checked revision; a compiled lookup is reported separately.</p>{results}</section>' if results else ""))
    return "".join(parts)


def single_mapping_md(p, base):
    sections = []
    for r in paper_builds(p):
        for m in leancheck.paper_mapping(r, p.get("source", "arxiv"), p["id"], p.get("version")):
            if not m["current_version"]:
                continue
            if m.get("scope"):
                sections.extend(["", "## Author’s formalization scope", m["scope"]])
            if m["results"]:
                sections.extend(["", "## Author-documented Lean correspondence", ""])
                for row in m["results"]:
                    url = row.get("source_url")
                    if not url and row.get("declaration_found"):
                        url = f'{base}/lean/{r["repo"]}.html#theorem-{urllib.parse.quote(row["declaration"], safe="")}'
                    link = f'[{row["declaration"]}]({url})' if url else f'`{row["declaration"]}`'
                    sections.append(f'- {row["label"]}: {link}' + (f' ({row["note"]})' if row.get("note") else ""))
            if m.get("reference") and r.get("commit"):
                sections.append(f'- Source documentation: https://github.com/{r["repo"]}/blob/{r["commit"]}/{m["reference"]}')
    return "\n".join(sections)


def catalogue_slug(p):
    return ("hexagon-" if p.get("source") == "hexagon" else "") + anchor(p)


def catalogue_papers(days):
    """One latest paper per source/id, retaining historically discovered repository links."""
    grouped = {}
    for day in days:
        for p in day["papers"]:
            sig = p.get("signals") or {}
            checks = [g for g in sig.get("github", []) if g.get("lean")]
            if not checks and not sig.get("mentions_lean"):
                continue
            key = (p.get("source", "arxiv"), p["id"])
            grouped.setdefault(key, []).append((p, day, checks))
    entries = []
    for (source, _), rows in grouped.items():
        rows.sort(key=lambda row: (row[0].get("version") or 1, row[1]["date"]), reverse=True)
        p, day, _ = rows[0]
        artifact = next((row[0].get("source_artifact") for row in rows if row[0].get("version") == p.get("version") and row[0].get("source_artifact")), None)
        linked = {}
        for earlier, _, checks in rows:
            for g in checks:
                linked.setdefault(g["repo"].lower(), {**g, "linked_version": None if ((g.get("discovery") or "").startswith("GitHub README") or g.get("discovery") == "linked arXiv paper") else earlier.get("version")})
        sig = {**p.get("signals", {}), "github": list(linked.values()), "lean_repo": bool(linked)}
        entries.append(({**p, "source": source, "signals": sig, "source_artifact": artifact}, day))
    return sorted(entries, key=lambda row: (row[1]["date"], row[0]["id"]), reverse=True)


def catalogue_status(p, results):
    checks = p["signals"]["github"]
    statuses = [results[g["repo"]]["status"] if g["repo"] in results else "queued" for g in checks]
    if p.get("source_artifact"):
        result = p["source_artifact"].get("result")
        statuses.append(result["status"] if result else "source-only")
    return statuses or ["unlocated"]


def catalogue_links(p, results, prefix=""):
    parts = []
    for g in p["signals"]["github"]:
        repo = g["repo"]
        r = results.get(repo)
        status = leancheck.label(r) if r else "awaiting check"
        path = f'{prefix}lean/{repo}.html' if r else f'https://github.com/{repo}'
        state = r["status"] if r else "queued"
        older = f' <span class="faint">linked in v{g["linked_version"]}</span>' if g.get("linked_version") and g["linked_version"] != p.get("version") else ""
        if g.get("discovery_url") and signals.github_repo(g["discovery_url"]):
            provenance = f' <a class="mono faint" href="{esc(g["discovery_url"])}">{esc(g.get("discovery") or "paper link")}</a>'
        else:
            provenance = f' <span class="mono faint">{esc(g["discovery"])}</span>' if g.get("discovery") else ""
        if g.get("linked_revision"):
            provenance += f' <span class="mono faint">cites {esc(g["linked_revision"][:12])}</span>'
        parts.append(f'<li><a href="{esc(path)}" class="catalog-repo mono">{esc(repo)}</a>{older} <span class="status-pill {state}">{esc(status)}</span>{provenance}</li>')
    artifact = p.get("source_artifact")
    note = ""
    if artifact:
        result = artifact.get("result")
        source = "arXiv" if p.get("source") == "arxiv" else "Hexagon"
        link = f'<a href="{prefix}{artifacts.report_path(result["artifact_id"])}">{source} source build report</a>' if result else f'<a href="{esc(artifact["url"])}">{source} source archive</a>'
        status = leancheck.label(result) if result else ("awaiting archive check" if artifacts.project_path(artifact) is not None else "Lake project not located")
        note = f'<p class="mono faint">{link} · {artifact["lean_files"]:,} Lean files · <span class="status-pill {result["status"] if result else "queued"}">{esc(status)}</span></p>'
    if parts:
        return '<ul class="catalog-repos">' + ''.join(parts) + '</ul>' + note
    return note or '<p class="mono faint">Lean mentioned · repository not yet located</p>'


def catalogue_cards(entries, results):
    rows = []
    for p, day in entries:
        source = p["source"]
        statuses = catalogue_status(p, results)
        label = "arXiv" if source == "arxiv" else "Hexagon"
        search = " ".join([p["title"], p["id"], f'{p["id"]}v{p.get("version", 1)}', *p.get("authors", []), *p.get("categories", []), *(g["repo"] for g in p["signals"]["github"])])
        dates = [results[g["repo"]].get("checked_at", "") for g in p["signals"]["github"] if g["repo"] in results]
        if p.get("source_artifact") and p["source_artifact"].get("result"):
            dates.append(p["source_artifact"]["result"]["checked_at"])
        checked_at = max(dates, default="")
        date_label = f"checked {checked_at[:10]}" if checked_at else day["date"]
        content = f'<article class="catalog-row"><div class="catalog-meta mono"><span>{label}:{esc(p["id"])}v{p.get("version", 1)}</span><span>{esc(date_label)}</span></div><h2><a href="p/{catalogue_slug(p)}.html">{tex_text(p["title"])}</a></h2><p class="authors">{esc(authors_text(p.get("authors", [])))}</p>{catalogue_links(p, results)}</article>'
        rows.append({"source": source, "status": statuses, "search": search.lower(), "html": content, "checked_at": checked_at, "listed": day["date"]})
    return sorted(rows, key=lambda row: (row["checked_at"], row["listed"]), reverse=True)


def catalogue_html(entries, results, base, built, cards=None):
    cards = catalogue_cards(entries, results) if cards is None else cards
    counts = {source: sum(row["source"] == source for row in cards) for source in ("arxiv", "hexagon")}
    checked = sum(any(status in leancheck.STATUSES for status in row["status"]) for row in cards)
    body = f"""<div class="wrap catalog">
<header class="issue-head catalog-hero"><p class="kicker mono">arXiv + Hexagon</p><h1>Mathematics, <em>checked in Lean.</em></h1>
<p class="lede">Independent clean-machine builds, theorem-level evidence and exact repository revisions for formalized research.</p>
<div class="catalog-stats"><div><strong>{len(entries):,}</strong><span>papers tracked</span></div><div><strong>{checked:,}</strong><span>papers with checks</span></div><div><strong>{len(results):,}</strong><span>repositories checked</span></div></div></header>
<div class="catalog-controls" id="catalog-controls"><label class="catalog-search"><span class="sr">Search papers</span><input id="catalog-q" type="search" placeholder="Search papers, authors, IDs or GitHub repositories" autocomplete="off"></label>
<div class="catalog-filters mono"><label>Source <select id="catalog-source"><option value="">Both sources</option><option value="arxiv">arXiv ({counts['arxiv']:,})</option><option value="hexagon">Hexagon ({counts['hexagon']:,})</option></select></label><label>Result <select id="catalog-status"><option value="">All results</option><option value="builds">Builds</option><option value="sorry">Builds with sorry</option><option value="fails">Fails</option><option value="timeout">Time limit</option><option value="error">Check error</option><option value="queued">Awaiting check</option><option value="source-only">Lean source archive</option><option value="unlocated">Repository not located</option></select></label><label>Sort <select id="catalog-sort"><option value="checks">Latest checks</option><option value="papers">Latest papers</option></select></label></div></div>
<div class="catalog-heading mono"><span id="catalog-count" aria-live="polite">{len(entries):,} papers</span><a href="about.html#submit">Submit a project ↗</a></div>
<div id="catalog-list">{''.join(row["html"] for row in cards[:50])}</div><p id="catalog-empty" hidden>No matching papers. <a href="about.html#submit">Suggest a missing project.</a></p><button class="btn ghost" id="catalog-more"{" hidden" if len(cards) <= 50 else ""}>Show more</button><noscript><p><a href="lean/catalogue.json">Open the full paper catalogue JSON.</a></p></noscript>
<section class="prose catalog-end"><h2>Use the evidence</h2><p>Build results record the exact commit, toolchain, axioms and theorem details when available. A passing build establishes compilation at that revision. Paper-to-Lean correspondence relies on documented result mappings.</p><p><a href="lean/catalogue.json">Paper catalogue JSON</a> · <a href="lean/papers.json">arXiv reports</a> · <a href="lean/hexagon-papers.json">Hexagon reports</a> · <a href="lean/source-builds.json">Source builds</a> · <a href="feed.xml">Lean checks RSS</a></p></section></div>"""
    return page("Paperlane · Independent Lean checks", body, "", built, "Independent build checks for Lean formalizations linked to arXiv and Hexagon research.", base, "catalogue", "papers", "index.html")


def catalogue_paper_html(p, day, results, base, built):
    source = "Hexagon" if p["source"] == "hexagon" else "arXiv"
    abstract = f'<h2>Abstract</h2><p class="abstract">{tex_text(p["abstract"])}</p>' if p.get("abstract") else ""
    body = f"""<div class="wrap prose lean-page"><header class="issue-head"><p class="kicker mono"><a href="../index.html">papers</a> · {source}:{esc(p['id'])}v{p.get('version', 1)}</p><h1>{tex_text(p['title'])}</h1><p class="authors">{esc(authors_text(p.get('authors', []), 12))}</p><p class="mono"><a href="{esc(p['links']['abs'])}">Open on {source} ↗</a> · <a href="{esc(p['links']['pdf'])}">PDF</a> · <a href="{catalogue_slug(p)}.md">Markdown</a> · <button type="button" class="link mono" data-share="paper">share</button></p></header><h2>Lean projects</h2>{catalogue_links(p, results, '../')}{single_mapping_html(p)}{abstract}<p class="mono faint">Paperlane checks compilation at the reported commit. <a href="../about.html">How the checks work</a>.</p></div>"""
    return page(f"{p['title']} · Paperlane", body, "../", built, f"Lean build evidence for {p['title']}", base, "single", "", f"p/{catalogue_slug(p)}.html")


def catalogue_paper_md(p, day, results, base):
    links = [f'- [{g["repo"]}]({base}/lean/{g["repo"]}.html): {leancheck.label(results[g["repo"]])}' if g["repo"] in results else f'- [{g["repo"]}](https://github.com/{g["repo"]}): awaiting check' for g in p["signals"]["github"]]
    if p.get("source_artifact"):
        artifact = p["source_artifact"]
        result = artifact.get("result")
        report = f'{base}/{artifacts.report_path(result["artifact_id"])}' if result else artifact["url"]
        source = "arXiv" if p.get("source") == "arxiv" else "Hexagon"
        links.append(f'- [{source} source archive]({report}): {artifact["lean_files"]} Lean files, {leancheck.label(result) if result else ("awaiting archive check" if artifacts.project_path(artifact) is not None else "Lake project not located")}.')
    return "\n".join([f'# {p["title"]}', '', f'- Paper: {p["links"]["abs"]}', f'- Authors: {", ".join(p.get("authors", []))}', '', '## Lean projects', *(links or ['Lean mentioned; repository not yet located.']), single_mapping_md(p, base), '', p.get("abstract") or '', ''])


def catalogue_about(base, built):
    body = f"""<div class="wrap prose"><header class="issue-head"><h1>About Paperlane</h1><p class="lede small">Independent Lean build checks for papers on arXiv and Hexagon.</p></header>
<h2>Discovery</h2><p>Paperlane reads public scholarly metadata and code links, searches historical records across arXiv subject areas and Hexagon, reads manuscript source or PDF links when available, and searches public GitHub README files for matching paper identifiers or titles. It checks repository trees for Lean project files and queues discovered projects for independent builds. Papers mentioning Lean without a located repository are listed separately. Coverage depends on public links, available metadata and build capacity.</p>
<h2 id="tags">What a check means</h2><p>Each check clones public repositories or safely extracts a versioned public Lean source archive from arXiv or Hexagon on a fresh runner, installs the named Lean toolchain, and runs <code>lake build</code>. The report publishes the commit, dates, build status, sorry warnings, axioms and available theorem-level evidence. Projects with no successful check yet show as awaiting check; failures and timeouts appear with their available diagnostics. Author-supplied mappings and scope notes help readers compare statements to the manuscript.</p>
<p>Compilation cannot establish that Lean declarations express the claims in a paper. Formalization coverage and independent mathematical review require their own evidence.</p>
<h2 id="submit">Submit or correct a project</h2><p><a href="{REPO}/issues/new?title=Lean%20project%20submission">Open an issue</a> with the arXiv or Hexagon identifier, public GitHub URL, optional commit SHA and project directory. Include theorem mappings or notes on mathematical assumptions if available. Existing checks are revisited when repository commits change or a paper is revised.</p>
<h2 id="data">Data and integrations</h2><p><a href="lean/catalogue.json">Combined paper catalogue</a> · <a href="lean/papers.json">arXiv results JSON</a> · <a href="lean/hexagon-papers.json">Hexagon results JSON</a> · <a href="lean/source-builds.json">Source builds</a> · <a href="feed.xml">Combined Lean RSS</a> · <a href="llms.txt">Agent guide</a>. Report pages include immutable JSON receipts and embeddable README badges.</p><p>Paperlane's own data is available under CC BY 4.0. Code and paper rights remain with their authors. {ARXIV_THANKS} Hexagon metadata is provided by the Hexagon public API. Paperlane is an independent open-source project.</p><p><a href="{REPO}">Source code on GitHub ↗</a></p></div>"""
    return page("About · Paperlane", body, "", built, "How Paperlane discovers and checks Lean projects.", base, "about", "about", "about.html")


def artifact_site(out, source_builds, base, built):
    """Publish separate source archive build receipts, reports and badges."""
    paths, index = [], {}
    for identifier, observations in source_builds.items():
        if not observations:
            continue
        result = observations[-1]
        report = artifacts.report_path(identifier)
        slug = artifacts.slug(identifier)
        source, versioned_id = artifacts.parse_id(identifier)
        label = artifacts.source_name(identifier)
        prefix = "../../../"
        page_path = out / report
        page_path.parent.mkdir(parents=True, exist_ok=True)
        records = []
        for observation in observations:
            path, content = artifacts.receipt(identifier, observation)
            receipt = out / path
            receipt.parent.mkdir(parents=True, exist_ok=True)
            receipt.write_text(content)
            records.append({**observation, "record_url": f"{base}/{path}"})
        current = records[-1]
        facts = [("result", esc(leancheck.label(result))), ("source", f'<a href="{esc(result["source_url"])}">versioned {label} source archive</a>'),
                 ("SHA-256", f'<code>{esc(result.get("archive_sha256") or "unavailable")}</code>'), ("folder", esc(result.get("path") or "root")),
                 ("Lean", esc(result.get("toolchain") or "unknown")), ("Mathlib", esc(result.get("mathlib") or "unknown")),
                 ("checked", esc(result["checked_at"])), ("record", f'<a href="{current["record_url"]}">immutable JSON</a>')]
        if result.get("run"):
            facts.append(("run", f'<a href="{esc(result["run"])}">build run</a>'))
        if result.get("detail"):
            facts.append(("detail", esc(result["detail"])))
        if result["status"] in ("builds", "sorry"):
            facts.append(("axioms", axioms_html(result)))
        summary = "".join(f'<div><dt class="mono">{k}</dt><dd>{v}</dd></div>' for k, v in facts)
        history_links = "".join(f'<li>{esc(r["checked_at"])} · {esc(leancheck.label(r))} · <a href="{r["record_url"]}">record</a></li>' for r in reversed(records))
        badge_url = f"{base}/lean/artifacts/{source}/{slug}.svg"
        markdown = f"[![Paperlane Lean: {badge.value(result)}]({badge_url})]({base}/{report})"
        body = f'<div class="wrap prose lean-page"><header class="issue-head"><p class="kicker mono">{label} source archive</p><h1>Lean build: <em>{esc(versioned_id)}</em></h1><p><img src="{slug}.svg" alt="{esc(badge.value(result))}"> <button type="button" class="link mono" data-share="source-build">share this result</button></p></header><dl class="facts">{summary}</dl>{theorem_count_html(result)}{theorem_report_html(result)}<h2>Check history</h2><ul>{history_links}</ul><p>The exact downloaded archive is identified by its SHA-256. Each check compiles the chosen Lake project on a clean runner.</p><h2>Add the badge to your README</h2><div class="snippet"><div class="md-bar"><span class="mono">markdown</span><button type="button" class="link mono" data-copy-from="#source-snippet">copy</button></div><pre id="source-snippet">{esc(markdown)}</pre></div></div>'
        page_path.write_text(page(f"{label} source build {versioned_id} · Paperlane", body, prefix, built, base=base, kind="lean-repo", path=report))
        (page_path.parent / f"{slug}.svg").write_text(badge.svg(result))
        paths.append(report)
        index[identifier] = {source: versioned_id, "source": source, "page": f"{base}/{report}", "badge": f"{base}/lean/artifacts/{source}/{slug}.svg", "result": current, "history": records}
    (out / "lean" / "source-builds.json").write_text(json.dumps({"schema": 1, "builds": index}, ensure_ascii=False, indent=1) + "\n")
    if index:
        append_artifact_feed(out / "feed.xml", index)
    return paths


def append_artifact_feed(path, index):
    ET.register_namespace("atom", "http://www.w3.org/2005/Atom")
    root = ET.fromstring(path.read_text())
    channel = root.find("channel")
    for identifier, entry in index.items():
        r = entry["result"]
        when = datetime.fromisoformat(r["checked_at"].replace("Z", "+00:00"))
        node = ET.SubElement(channel, "item")
        source, versioned_id = artifacts.parse_id(identifier)
        ET.SubElement(node, "title").text = f'{leancheck.label(r)}: {artifacts.source_name(identifier)} source {versioned_id}'
        ET.SubElement(node, "link").text = entry["page"]
        ET.SubElement(node, "guid", isPermaLink="false").text = f'lean:{source}-source:{versioned_id}:{r["checked_at"]}'
        ET.SubElement(node, "pubDate").text = format_datetime(when)
        ET.SubElement(node, "description").text = f'Independent Lean archive build; SHA-256: {r.get("archive_sha256") or "unavailable"}.'
    items = channel.findall("item")
    for node in items:
        channel.remove(node)
    channel.extend(sorted(items, key=lambda node: parsedate_to_datetime(node.findtext("pubDate")), reverse=True)[:60])
    path.write_text(ET.tostring(root, encoding="unicode", xml_declaration=True) + "\n")


def redirect_html(target):
    """Keep old reader links usable through the new catalogue search."""
    script = ('const target=new URL(' + json.dumps(target) + ',location.href);'
              'const old=new URLSearchParams(location.search);'
              'for(const key of ["q","source","status","sort"]){if(old.get(key))target.searchParams.set(key,old.get(key));}'
              'if(!target.searchParams.has("q")){const query=old.get("id")||old.get("cat");if(query)target.searchParams.set("q",query);}'
              'location.replace(target.href);')
    return f'<!doctype html><html lang="en"><meta charset="utf-8"><title>Paperlane Lean catalogue</title><script>{script}</script><noscript><meta http-equiv="refresh" content="0; url={esc(target)}"></noscript><a href="{esc(target)}">Open the Lean catalogue</a></html>'


def build(days, out, base, built_dt=None, goatcounter=None, lean=None, licences=None, history=None, hex_data=None, discovered=(), source_builds=None):
    """Publish a Lean-only catalogue, permanent paper pages, and repository evidence."""
    code = (goatcounter or "").strip().lower()
    ANALYTICS["goatcounter"] = code if re.fullmatch(r"[a-z0-9-]{2,50}", code) else None
    built_dt = built_dt or datetime.now(timezone.utc).replace(microsecond=0)
    built = built_dt.strftime("%Y-%m-%d %H:%M UTC")
    base, out, lean = base.rstrip("/"), Path(out), lean or {}
    if out.exists():
        shutil.rmtree(out)
    (out / "p").mkdir(parents=True)
    shutil.copytree(ASSETS, out / "assets")
    (out / ".nojekyll").write_text("")
    arxiv_days = sorted(days + leancheck.registered() + [d for d in discovered if d["source"] == "arxiv"], key=lambda d: d["date"], reverse=True)
    hex_days = sorted(hexagon.days(hex_data or {}) + [d for d in discovered if d["source"] == "hexagon"], key=lambda d: d["date"], reverse=True)
    leancheck.canonicalize(arxiv_days + hex_days, lean)
    entries = catalogue_papers(arxiv_days + hex_days)
    source_builds = source_builds or {}
    for p, day in entries:
        if p.get("source_artifact"):
            identifier = artifacts.paper_id(p)
            observations = source_builds.get(identifier, [])
            if observations:
                p["source_artifact"] = {**p["source_artifact"], "result": observations[-1]}
        leancheck.annotate([{"papers": [p]}], lean)
        slug = catalogue_slug(p)
        (out / "p" / f"{slug}.html").write_text(catalogue_paper_html(p, day, lean, base, built))
        (out / "p" / f"{slug}.md").write_text(catalogue_paper_md(p, day, lean, base))
    cards = catalogue_cards(entries, lean)
    (out / "index.html").write_text(catalogue_html(entries, lean, base, built, cards))
    (out / "catalogue-cards.json").write_text(json.dumps(cards, ensure_ascii=False, separators=(",", ":")) + "\n")
    (out / "about.html").write_text(catalogue_about(base, built))
    kept = {catalogue_slug(p) for p, _ in entries}
    paths = lean_site(out, lean, arxiv_days, kept, base, built, licences, history, hex_days)
    paths += artifact_site(out, source_builds, base, built)
    catalogue = {"schema": 1, "generated": built, "papers": {f'{p["source"]}:{p["id"]}': {"source": p["source"], "id": p["id"], "version": p.get("version"), "title": p["title"], "authors": p.get("authors", []), "url": p["links"]["abs"], "page": f"{base}/p/{catalogue_slug(p)}.html", "repos": [{"repo": g["repo"], "linked_version": g.get("linked_version"), "discovery": g.get("discovery"), "discovery_url": g.get("discovery_url"), "related_paper": g.get("related_paper"), "linked_revision": g.get("linked_revision"), "status": lean.get(g["repo"], {}).get("status", "queued"), "url": f"https://github.com/{g['repo']}"} for g in p["signals"]["github"]], "status": catalogue_status(p, lean), "source_artifact": p.get("source_artifact"), "listed": day["date"]} for p, day in entries}}
    (out / "lean" / "catalogue.json").write_text(json.dumps(catalogue, ensure_ascii=False, indent=1) + "\n")
    # Keep a small ingestion freshness endpoint for the scheduled deploy check.
    (out / "latest.json").write_text(json.dumps({"date": days[0]["date"] if days else None, "catalogue": f"{base}/lean/catalogue.json"}) + "\n")
    (out / "llms.txt").write_text(f"# Paperlane\n\nIndependent Lean build checks for arXiv and Hexagon papers. A passing build records compilation at a specific commit.\n\n- [All tracked papers]({base}/lean/catalogue.json)\n- [arXiv checks]({base}/lean/papers.json)\n- [Hexagon checks]({base}/lean/hexagon-papers.json)\n- [Source archive checks]({base}/lean/source-builds.json)\n- [Latest checks RSS]({base}/feed.xml)\n- [Method and submission]({base}/about.html)\n")
    for name in ("today", "archive", "mine", "ask", "email"):
        (out / f"{name}.html").write_text(redirect_html("index.html"))
    (out / "paper.html").write_text(redirect_html("index.html"))
    (out / "hexagon.html").write_text(redirect_html("index.html?source=hexagon"))
    (out / "404.html").write_text(page("Page not found · Paperlane", '<div class="wrap prose"><h1>Page not found</h1><p><a href="' + esc(base) + '/index.html">Search the Lean catalogue</a> or <a href="' + esc(base) + '/about.html#submit">submit a missing project</a>.</p></div>', base + "/", built, base=base, kind="missing", path="404.html"))
    urls = ["", "about.html", *paths, *(f"p/{slug}.html" for slug in sorted(kept))]
    (out / "sitemap.xml").write_text('<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">' + ''.join(f'<url><loc>{esc(base)}/{url}</loc></url>' for url in urls) + '</urlset>\n')
    print(f"Built {len(entries)} Lean-linked or Lean-mentioning papers into {out}")
