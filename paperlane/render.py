"""Render the unified Lean paper catalogue, build reports, receipts and data feeds."""

import hashlib
import html
import json
import os
import re
import shlex
import urllib.parse
import shutil
import xml.etree.ElementTree as ET
from datetime import datetime, timezone
from email.utils import format_datetime, parsedate_to_datetime
from pathlib import Path

from . import artifacts, badge, coverage, hexagon, leancheck, licenses, paper_requests, projects as pinned, signals


ASSETS = Path(__file__).parent / "assets"
ASSET_VERSION = {name: hashlib.sha256((ASSETS / name).read_bytes()).hexdigest()[:12] for name in ("app.js", "style.css")}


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


def structured_data(kind, **fields):
    payload = {"@context": "https://schema.org", "@type": kind, **fields}
    encoded = json.dumps(payload, ensure_ascii=False).replace("<", r"\u003c")
    return f'<script type="application/ld+json">{encoded}</script>'


def alternate(url, media="application/json"):
    return f'<link rel="alternate" type="{media}" href="{esc(url)}">'


def dataset_metadata(base):
    exports = [("json", "application/json"), ("csv", "text/csv"), ("zip", "application/zip")]
    return structured_data("Dataset", name="Paperlane Lean build checks for arXiv and Hexagon papers",
        description="Paper–repository links with commit, toolchain, build outcome, detected proof gaps and immutable evidence receipts. Source archive checks are separate.",
        url=base + "/stats.html", license="https://creativecommons.org/licenses/by/4.0/",
        creator={"@type": "Organization", "name": "Paperlane", "url": base + "/"},
        distribution=[{"@type": "DataDownload", "encodingFormat": fmt,
                       "contentUrl": f"{base}/lean/v1/builds.{ext}"} for ext, fmt in exports]) + alternate(base + "/lean/v1/manifest.json")


def check_directory(out, cards, base, built):
    """Every published paper is reachable via ordinary links, even without JS."""
    paths = []
    for source, label in [("arxiv", "arXiv"), ("hexagon", "Hexagon")]:
        rows = sorted((r for r in cards if r["source"] == source and r["checked_at"]), key=lambda r: r["id"], reverse=True)
        groups = [rows[i:i+75] for i in range(0, len(rows), 75)] or [[]]
        for i, group in enumerate(groups, 1):
            path = f"{source}-checks-{i}.html"
            pager = " ".join(f'<a href="{source}-checks-{j}.html">{j}</a>' if j != i else
                             f'<strong aria-current="page">{j}</strong>' for j in range(1, len(groups)+1))
            title = f"{label} papers with Lean checks · Page {i}"
            body = (f'<div class="wrap"><header class="issue-head"><h1>{title}</h1>'
                    f'<p>By paper ID · <a href="checks.html">Search both sources</a></p></header>'
                    f'<nav class="check-pages" aria-label="Pages">{pager}</nav>'
                    + "".join(r["html"] for r in group) + f'<nav class="check-pages" aria-label="Pages">{pager}</nav></div>')
            desc = f"Browse {label} Lean build results, project evidence and proof gaps. Page {i} of {len(groups)}."
            (out / path).write_text(page(title + " · Paperlane", body, "", built, desc, base, "directory", "checks", path))
            paths.append(path)
    return paths


def page(title, body, prefix, built, description="", base="", kind="page", active="", path="", metadata=""):
    if kind in ("check-page", "missing"):
        metadata += '<meta name="robots" content="noindex,follow">'
    elif kind == "home":
        metadata += structured_data("WebSite", name="Paperlane", url=base + "/", description=description)
        metadata += alternate(base + "/llms.txt", "text/plain")
    if not metadata and path:
        metadata = structured_data("WebPage", name=title, url=f"{base}/{path}", description=description)
    if path == "labs.html":
        metadata += f'<link rel="alternate" type="application/rss+xml" title="Paperlane lab checks" href="{esc(base)}/labs.xml">'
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
{metadata}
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
<link rel="stylesheet" href="{prefix}assets/style.css?v={ASSET_VERSION["style.css"]}">
<link rel="alternate" type="application/rss+xml" title="Paperlane" href="{prefix}feed.xml">
<script defer src="{KATEX}/katex.min.js"></script>
<script defer src="{KATEX}/contrib/auto-render.min.js"></script>
<script defer src="{prefix}assets/app.js?v={ASSET_VERSION["app.js"]}"></script>
{'<meta name="referrer" content="no-referrer">' if kind == "check-page" else analytics_tag()}
</head>
<body class="{kind}" data-prefix="{prefix}" data-base="{esc(base)}" data-request-api="{esc(os.environ.get("PAPERLANE_REQUEST_API", "").rstrip("/"))}">
<header class="site">
  <div class="bar">
    <a class="brand" href="{prefix}index.html" aria-label="Paperlane home">{LOGO}<span>Paperlane</span></a>
    <nav class="mono">
      {nav("index.html", "check", "home")}
      {nav("checks.html", "results", "checks")}
      {nav("labs.html", "labs", "labs")}
      {nav("authors.html", "authors", "authors")}
      {nav("stats.html", "stats", "stats")}
      {nav("about.html", "about", "about")}
    </nav>
    <div class="tools">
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
    <nav><a href="{prefix}checks.html">recent checks</a><a href="{prefix}labs.html">labs</a><a href="{prefix}authors.html">authors</a><a href="{prefix}stats.html">stats</a><a href="{prefix}about.html">about</a><a href="{prefix}feed.xml">RSS</a><a href="{REPO}" target="_blank" rel="noopener">GitHub</a></nav>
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


def report_key(link):
    return link.get("project_key", link["repo"])


def matched_papers(results, days):
    """Only expose repository results associated with the current catalogue links."""
    matches = {repo: [] for repo in results}
    for paper, day in catalogue_papers(days):
        for link in paper["signals"]["github"]:
            if leancheck.linked_result(link, results):
                matches[report_key(link)].append((paper, day))
    return matches


def axioms_html(r):
    """What the axiom check found, for a result that built."""
    axs = r.get("axioms")
    if axs is None:
        why = r.get("axiom_note") or "this result is from before the axiom check was added"
        return f'not checked <span class="mono faint">({esc(why)})</span>'
    thms = r.get("theorems")
    parts = []
    if thms is not None:
        parts.append(f"{thms:,} theorem declarations inspected.")
    if r.get("depends_on_sorry"):
        parts.append("A theorem depends on <code>sorryAx</code>.")
    if axs:
        names = ", ".join(f'<code>{esc(a)}</code>' for a in axs)
        if len(axs) == leancheck.MAX_AXIOMS:
            parts.append(f"Showing the first {len(axs)} additional axioms including {names}.")
        else:
            parts.append(f"Additional axioms include {names}.")
    else:
        parts.append("No other axioms recorded beyond propext, Classical.choice and Quot.sound.")
    if r.get("axiom_note"):
        parts.append(f'<span class="faint">{esc(r["axiom_note"])}</span>')
    return " ".join(parts)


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
            if isinstance(h.get("evidence"), dict):
                date += " " + citation_link(href, h["evidence"], prefix)
        status = h.get("status") or ""
        if h.get("reviewed_at"):
            status += " (reviewed " + h["reviewed_at"][:10] + ")"
        elif status in ("builds", "sorry") and ((h.get("evidence") or h).get("axiom_note") == "no compiled modules were found"
                                                  or (h.get("evidence") or h).get("theorems") == 0):
            status = "superseded (check incomplete)"
        rows.append(f'<tr><td class="mono">{date}</td>'
                    f'<td class="mono">{esc((h.get("commit") or "")[:8])}</td><td>{esc(status)}</td>'
                    f'<td class="fig">{h.get("sorries") or 0}</td><td class="fig">{d.get("theorems", "")}</td>'
                    f'<td class="fig">{lines}</td></tr>')
    return ('<h2>History</h2><p>Up to 30 recent checks of this project, newest first.</p>'
            '<div class="history-scroll" role="region" tabindex="0" aria-label="Recent project checks"><table class="lean-history"><thead><tr><th>checked</th><th>commit</th><th>result</th><th>sorry</th><th>theorems</th><th>lines</th></tr></thead>'
            f'<tbody>{"".join(rows)}</tbody></table></div>')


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
    modules = report.get("separate_modules")
    scope = ""
    if modules:
        scope = ("<p>Lean inspected these modules separately because the combined check failed. "
                 "Counts include each module’s own declarations. The same name can occur in different modules.</p>"
                 + "<p>" + ", ".join(f"<code>{esc(m)}</code>" for m in modules) + "</p>")
    if r.get("status") == "sorry" and not any("sorryAx" in row["axioms"] for row in report["rows"]):
        scope += "<p>The build reported proof gaps. None of the statements shown below lists sorryAx. Other declarations may still depend on it.</p>"
    names = [row["name"] for row in report["rows"]]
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
        name = theorem["name"]
        label = f'{theorem["module"]} · {name}' if modules else name
        anchor = f'{theorem["module"]}:{name}' if names.count(name) > 1 else name
        gap = '<span class="proof-gap">Uses sorryAx</span>' if "sorryAx" in axioms else ""
        rows.append(f'<details id="theorem-{esc(anchor)}"><summary class="mono">{esc(label)}{gap}</summary>'
                    f'<pre class="mono">{statement}</pre>{expanded_html}<p>Axiom dependencies: {deps}</p>{hypothesis_html}</details>')
    return (f'<h2>Theorem details</h2>{scope}<p>Showing {len(rows)} of {report["total"]} source-authored theorems '
            + ('with author-mapped declarations first. ' if report.get("selection") == "author-prioritised" else 'in alphabetical order. ')
            + 'These Lean statements and their individual axiom dependencies were read '
            'from the compiled environment, including any dependency on <code>sorryAx</code>.</p>'
            + ('<div class="theorem-list"><div class="theorem-tools" hidden>'
               '<input type="search" aria-label="Search shown theorems" placeholder="Find a theorem, statement or axiom">'
               '<label><input type="checkbox"> Uses sorryAx</label>'
               '<output aria-live="polite"></output></div>' + "".join(rows) + '</div>' if rows else ""))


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


def build_errors_html(result):
    errors = result.get("build_errors") or []
    if not errors:
        return ""
    return '<details class="check-errors"><summary>Build error details</summary><ul>' + "".join(f'<li><code>{esc(error)}</code></li>' for error in errors) + '</ul></details>'


def next_step(result):
    """Explain the next useful check without inferring that a theorem is false."""
    detail = leancheck.reported_detail(result) or ""
    errors = result.get("build_errors") or []
    status = result["status"]
    if status == "builds":
        return ""
    if status == "timeout":
        text = "The runner reached its time limit. Check the last completed target in the build log before trying a longer run."
    elif status == "sorry":
        text = "Review the theorem dependencies below to see which results may rely on unfinished proofs."
    elif result.get("custom_build") and leancheck.missing_replay_tool(errors):
        text = "The replay tool was unavailable. This check gives no verdict on the compiled proofs."
    elif detail == leancheck.MISSING_BUILD_RESULT:
        text = "Open the workflow log to see how far the build ran and whether its result was uploaded."
    elif "no lakefile" in detail or "no lean-toolchain" in detail:
        text = "Check that the linked directory contains the intended toolchain and Lake configuration. Some projects use a separate verification script."
    elif "compile any project" in detail or "no Lean source" in detail:
        text = "The default check found no compiled proof modules. If the project uses a named target or generates its sources, share the documented command below."
    elif any("no such file or directory" in line.lower() for line in errors):
        text = "A required file was missing. Check the selected directory and whether the checkout needs generated files or submodules."
    elif result.get("reason") == "dependencies":
        text = "Check whether the pinned dependencies are available from a fresh checkout. A local path can work on the author’s machine while being absent on the runner."
    elif result.get("reason") == "lean":
        text = "Start with the first compiler error below and confirm the Lean and Mathlib versions match the intended release."
    else:
        return ""
    return f'<p class="result-note">{esc(text)}</p>'


def report_feedback(correction, status):
    prompt = "Share build instructions" if status in ("fails", "error", "timeout") else "Suggest a correction"
    return f"""<aside class="report-feedback" data-feedback="{esc(status)}" aria-label="Report feedback">
<div data-vote hidden>Was this report useful?
<button type="button" data-answer="yes">Yes</button>
<button type="button" data-answer="no">No</button></div>
<div data-reasons hidden>What could we improve?
<button type="button" data-answer="unclear">Explanation</button>
<button type="button" data-answer="wrong-project">Project match</button>
<button type="button" data-answer="setup">Build steps</button>
<button type="button" data-answer="scope">Proof coverage</button></div>
<span role="status" aria-live="polite"></span>
<a href="{esc(correction)}" data-feedback-link>{prompt} on GitHub ↗</a></aside>"""


def correction_url(subject, report, record=None):
    body = f"Report: {report}\n"
    if record:
        body += f"Checked revision and evidence: {record}\n"
    body += "\nWhat should change? Please include the paper or repository link and any setup steps.\n"
    return REPO + "/issues/new?" + urllib.parse.urlencode({"title": f"Correction for {subject}", "body": body})


def previous_observation(current, history):
    """Only compare dated observations of the same recorded build scope."""
    def scope(r):
        custom = r.get("custom_build") or {}
        return (r.get("path"), r.get("build_targets") or [], custom.get("commands"),
                custom.get("scope"), r.get("custom_build_requirement"))

    if not isinstance(current.get("path"), str):
        return None
    for item in sorted(history or [], key=lambda h: h.get("checked_at", ""), reverse=True):
        prior = item.get("evidence")
        if (not prior or prior.get("repo") != current["repo"] or scope(prior) != scope(current)
                or not prior.get("checked_at") or prior["checked_at"] >= current["checked_at"]
                or prior.get("axiom_note") == "no compiled modules were found" or prior.get("theorems") == 0):
            continue
        return prior
    return None


def changes_html(current, history):
    prior = previous_observation(current, history)
    if prior is None:
        return ""
    receipt, _ = leancheck.evidence_record(current["repo"], prior)
    changes = []

    def change(label, old, new):
        if old is not None and new is not None and old != new:
            changes.append(f'<li>{label} · {esc(str(old))} → {esc(str(new))}</li>')

    change("Result", result_status(prior), result_status(current))
    change("Commit", (prior.get("commit") or "")[:10] or None, (current.get("commit") or "")[:10] or None)
    change("Lean", prior.get("toolchain"), current.get("toolchain"))
    change("Mathlib", (prior.get("mathlib") or "")[:10] or None, (current.get("mathlib") or "")[:10] or None)
    if all(r["status"] in ("builds", "sorry") for r in (prior, current)):
        change("Sorry warnings", prior.get("sorries"), current.get("sorries"))
        if all(isinstance(r.get("axioms"), list) for r in (prior, current)):
            change("Theorem declarations inspected", prior.get("theorems"), current.get("theorems"))
            change("Dependency on sorryAx", prior.get("depends_on_sorry"), current.get("depends_on_sorry"))
            for label, a, b in [("Extra axioms now observed", current, prior), ("Extra axioms no longer observed", prior, current)]:
                names = sorted(set(a["axioms"]) - set(b["axioms"]))
                if names:
                    changes.append(f'<li>{label} · {esc(", ".join(names))}</li>')
    summary = '<ul>' + "".join(changes) + '</ul>' if changes else '<p>No changes in the fields recorded by both checks.</p>'
    return (f'<details class="technical-panel check-delta" data-panel="changes"><summary>Changes since the previous comparable check</summary>'
            f'<p>Compared with <a href="../../{esc(receipt)}">the check on {esc(prior["checked_at"][:10])}</a> '
            'in the same project directory with matching targets. Only fields available in both checks are compared. '
            'The number of inspected declarations can change with inspection coverage.</p>' + summary + '</details>')


def checklist_html(r):
    steps = [
        'Link the paper version to a release or commit. Include the Lean directory if it is inside a larger repository.',
        'Pin Lean in <code>lean-toolchain</code> and record dependencies in <code>lake-manifest.json</code>.',
        'Try a clean checkout. Document any generated files and the exact command that compiles the proof modules.',
    ]
    if r.get("status") == "sorry":
        steps.append('Trace <code>sorry</code> warnings and <code>sorryAx</code> dependencies to the results you claim.')
    if r.get("axioms"):
        steps.append('Explain the extra axioms under Full check details and which statements depend on them.')
    if r.get("paper_mappings"):
        steps.append('Check the paper version, theorem numbers and declaration names in the recorded mapping.')
    else:
        steps.append(f'Connect numbered results to Lean declarations with <a href="{REPO}/blob/main/docs/lean-records.md#author-supplied-mappings">paperlane.json</a>.')
    return ('<details class="technical-panel" data-panel="checklist"><summary>Reproducibility checklist for authors</summary><ol>'
            + "".join(f"<li>{item}</li>" for item in steps) + '</ol></details>')


def lean_repo_html(r, papers, kept, base, built, lic=None, hist=None, report=None):
    repo = r["repo"]
    report = report or repo
    prefix = "../../"
    img = f"{base}/lean/{report}.svg"
    page_url = f"{base}/lean/{report}.html"
    md = f"[![{badge.LEFT}: {badge.value(r)}]({img})]({page_url})"
    html_snip = f'<a href="{page_url}"><img src="{img}" alt="{badge.LEFT}: {badge.value(r)}"></a>'
    detail = (r.get("custom_build_requirement") or {}).get("description") or leancheck.reported_detail(r)
    if r.get("custom_build") and leancheck.missing_replay_tool(r.get("build_errors") or []):
        detail = leancheck.REPLAY_UNAVAILABLE
    comparison = coverage.comparison(r, hist)
    warning = ""
    if comparison:
        previous = comparison["last_clean"]
        heading = "Possible build regression" if comparison["possible_regression"] else "Earlier clean build"
        scope = "" if comparison["comparable"] else " The earlier directory was not recorded."
        compare = (f' <a href="https://github.com/{esc(repo)}/compare/{previous}...{r["commit"]}">Compare revisions ↗</a>'
                   if comparison["changed"] else "")
        warning = (f'<p class="result-note"><strong>{heading}</strong> · {comparison["explanation"]} '
                   f'Last clean on {esc(comparison["checked_at"][:10])} at '
                   f'<a href="https://github.com/{esc(repo)}/commit/{previous}">{previous[:8]}</a>.{scope}{compare}</p>')
    rows = [("result", esc(leancheck.label(r)) + (f' <span class="mono faint">({esc(detail)})</span>' if detail and r["status"] not in ("builds", "sorry") else ""))]
    custom = r.get("custom_build") or {}
    partial_passed = custom.get("scope") == "partial" and custom.get("outcome") == "passed"
    custom_note = ""
    if custom:
        reference = f'https://github.com/{repo}/blob/{r["commit"]}/{urllib.parse.quote(custom["reference"], safe="/#-")}'
        count = len(custom["verified_modules"])
        custom_note = f'<p>{esc(custom["description"])} {count} of {custom["expected_modules"]} documented modules independently replayed. <a href="{esc(reference)}">Build instructions ↗</a></p>'
        rows.extend([("verification scope", esc(custom["description"])),
                     ("commands", "<br>".join(f'<code>{esc(shlex.join(command))}</code>' for command in custom["commands"])),
                     ("replayed modules", ", ".join(f'<code>{esc(name)}</code>' for name in custom["verified_modules"]) or "None recorded")])
    elif r.get("custom_build_requirement"):
        requirement = r["custom_build_requirement"]
        reference = f'https://github.com/{repo}/blob/{r["commit"]}/{urllib.parse.quote(requirement["reference"], safe="/#-")}'
        custom_note = f'<p><a href="{esc(reference)}">Author’s rebuild instructions ↗</a></p>'
    elif r["status"] in ("error", "fails"):
        hint = leancheck.documented_project(repo, r.get("commit")).get("build_note")
        if hint and hint["path"] == r.get("path"):
            reference = f'https://github.com/{repo}/blob/{r["commit"]}/README.md'
            custom_note = f'<p>{esc(hint["description"])} <a href="{esc(reference)}">Project instructions ↗</a></p>'
    staged = r.get("staged_build")
    if staged:
        audit = f'https://github.com/{repo}/blob/{r["commit"]}/{staged["audit"]}'
        custom_note = (f'<p>Two hosted runners shared a <a href="{esc(staged["checkpoint_run"])}">build checkpoint</a>. '
                       'The full project exceeded the module limit for an axiom scan. '
                       f'Paperlane checked <code>{esc(staged["theorem"])}</code> directly and ran the '
                       f'<a href="{esc(audit)}">author’s theorem check</a>.</p>'
                       f'<p>Lean reported <code>{esc(staged["type"])}</code> as the type. '
                       f'This theorem depends on {esc(", ".join(staged["axioms"]) or "no axioms")}.</p>')
        rows.append(("timing scope", "The build time and time limit cover the resumed stage only."))
    if r.get("recursive_submodules"):
        rows.append(("checkout", "Included pinned Git submodules recursively"))
    if r.get("sibling_commits"):
        owner = repo.split("/")[0]
        links = [f'<a href="https://github.com/{esc(owner)}/{esc(name)}/tree/{esc(sha)}">{esc(name)} · {esc(sha[:12])}</a>'
                 for name, sha in sorted(r["sibling_commits"].items())]
        rows.append(("sibling projects", "<br>".join(links)))
    if r.get("build_targets"):
        rows.append(("build command", f'<code>{esc(shlex.join(["lake", "build", *r["build_targets"]]))}</code>'))
    if r.get("reviewed_at"):
        rows.append(("reviewed", esc(r["reviewed_at"][:10]) + " (review of the previous build evidence)"))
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
    if r.get("depends_on_sorry") and r.get("axioms") is None:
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
        rows.append(("build time", esc(duration(r["build_seconds"])) + ' <span class="mono faint">' + ("(custom build and verification)" if custom else "(Lake build commands)") + '</span>'))
    rows.append(("licence", licence_html(lic)))
    rows.append(("checked", esc(r["checked_at"][:10])))
    record_path, _ = leancheck.evidence_record(repo, r)
    rows.append(("record", f'<a href="{prefix}{esc(record_path)}">immutable JSON for this check</a>'))
    if r.get("run"):
        rows.append(("log", f'<a href="{esc(r["run"])}" target="_blank" rel="noopener">the build run on GitHub</a>'))
    facts = "".join(f'<div><dt class="mono">{k}</dt><dd>{v}</dd></div>' for k, v in rows)
    assumed = external_input_html(r)
    scope = "The build passed. The separate axiom and theorem inspection was unavailable." if r["status"] == "builds" and r.get("axioms") is None else ""
    revision = f' · <a href="https://github.com/{esc(repo)}/tree/{esc(r["commit"])}">Commit {esc(r["commit"][:8])}</a>' if r.get("commit") else ""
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
        items.append(f'<li><a href="{esc(href)}">{tex_text(p["title"])}</a> <span class="mono faint">{identifier}:{esc(p["id"])}</span></li>')
    correction = correction_url(repo, page_url, f"{base}/{record_path}")
    error_detail = detail or ""
    if error_detail and r["status"] == "fails":
        error_detail = f'{leancheck.label(r).capitalize()}. {error_detail}'
    project_label = ""
    if report != repo:
        project_label = f'<p class="mono faint project-directory">Checked directory · {esc(r["path"])}</p>'
    body = f"""<div class="wrap prose lean-page simple-report">
<header class="issue-head"><p class="kicker mono">Lean check</p><h1>{esc(result_status(r))}.</h1><p class="repo-name"><a href="https://github.com/{esc(repo)}" target="_blank" rel="noopener">{esc(repo)} ↗</a></p>{project_label}</header>
<section class="simple-result"><p>{esc(r["detail"] if partial_passed else status_sentence(r["status"]))}</p>
{f'<p class="result-error">{esc(error_detail)}</p>' if error_detail and r["status"] not in ("builds", "sorry") and not partial_passed else ""}
{warning}{custom_note}
{build_errors_html(r)}
{next_step(r) if not custom_note else ""}
{f'<p class="result-error">{esc(scope)}</p>' if scope else ""}
<div class="badge-actions"><img src="{prefix}lean/{esc(report)}.svg" alt="{esc(badge.LEFT)}: {esc(badge.value(r))}"><button type="button" class="btn ghost" data-copy-from="#snip-md" data-track="copy-badge-md">Copy README badge</button>{citation_link(record_path, r, prefix)}<button type="button" class="link mono" data-share="lean">Share</button></div><p class="faint mono">Checked {esc(r["checked_at"][:10])}{revision}{f' · <a href="{esc(r["run"])}" target="_blank" rel="noopener">Build log ↗</a>' if r.get("run") else ""}</p><pre id="snip-md" hidden>{esc(md)}</pre></section>
{report_feedback(correction, r["status"])}
{changes_html(r, hist)}
{checklist_html(r)}
<h2>Paper{'' if len(papers) == 1 else 's'}</h2><ul class="lean-papers">{''.join(items) or '<li>Repository listed without an associated paper.</li>'}</ul>
<details class="technical-panel" data-panel="details"><summary>Full check details</summary>
{"".join(mapping_scope_html(r, p) for p, _ in papers)}<dl class="facts">{facts}</dl>
{theorem_count_html(r)}{note}{assumed}{mapping_html(r, papers)}{theorem_report_html(r)}{history_html(hist, repo, prefix)}
<p>A passing build means the project compiles at that revision. The formal statements and their relationship to the paper require their own review.</p></details>
<details class="technical-panel" data-panel="badges"><summary>Badge options</summary><p>The badge updates with the newest check and links to this report.</p><div class="snippet"><div class="md-bar"><span class="mono">HTML</span><button type="button" class="link mono" data-copy-from="#snip-html" data-track="copy-badge-html">copy</button></div><pre id="snip-html">{esc(html_snip)}</pre></div><p><a href="{prefix}lean/{esc(report)}.json">Shields endpoint JSON</a></p></details></div>"""
    # Pinned project pages can share a repository and even a folder across releases.
    identity = repo
    if report != repo:
        revision_id = r.get("commit") or r.get("requested_commit")
        identity = f"{repo} / {r['path']}" + (f" @ {revision_id[:12]}" if revision_id else "")
    desc = f"{identity} · {result_status(r)} on {r['checked_at'][:10]}. Inspect the Lean toolchain, project scope and dated build evidence."
    url = f"{base}/lean/{report}.html"
    record = f"{base}/{record_path}"
    software = {"@type": "SoftwareSourceCode", "name": identity, "codeRepository": f"https://github.com/{repo}",
                "programmingLanguage": "Lean"}
    if r.get("commit"):
        software["version"] = r["commit"]
    metadata = structured_data("WebPage", name=f"Lean build for {identity}", description=desc, url=url,
                               about=software, citation=record) + alternate(record)
    return page(f"{identity} · Lean build · Paperlane", body, prefix, built, desc, base, "lean-repo", "", f"lean/{report}.html", metadata)


def lean_index_html(results, papers_of, kept, base, built):
    order = sorted(results, key=lambda k: (LEAN_ORDER[results[k]["status"]], results[k]["repo"].lower(), k))
    counts = {s: sum(1 for k in order if results[k]["status"] == s) for s in leancheck.STATUSES}
    rows = []
    for key in order:
        r = results[key]
        first = papers_of[key][0][0] if papers_of[key] else None
        title = f'<span class="t">{tex_text(first["title"])}</span>' if first else ""
        rows.append(f'<li><a href="lean/{esc(key)}.html"><img src="lean/{esc(key)}.svg" alt="{esc(badge.value(r))}" loading="lazy">'
                    f'<span class="mono repo">{esc(r["repo"])}</span>{title}'
                    + ('<span class="mono faint assumed-tag">has input documentation</span>' if leancheck.current_assumptions(r.get("assumptions") or []) else "")
                    + (f'<span class="mono faint assumed-tag">{len(r["axioms"])} extra axiom{"s" if len(r["axioms"]) != 1 else ""}</span>' if r.get("axioms") and r["status"] in ("builds", "sorry") else "") + '</a></li>')
    summary = (f'{len(order)} project checks: {counts["builds"]} build with no sorry, {counts["sorry"]} build with sorry, '
               f'{counts["fails"]} fail, {counts["timeout"]} too large to build within the time limit and {counts["error"]} could not be checked.')
    body = f"""<div class="wrap">
  <header class="issue-head"><p class="kicker mono">lean builds</p><h1>Checked <em>projects</em></h1>
  <p class="lede small">{len(order):,} project checks. Open a result to see what happened and copy its badge.</p></header>
  <p class="mono faint"><a href="checks.html">Browse recent papers →</a></p>
  <ul class="lean-list">{''.join(rows)}</ul>
  <details class="prose lean-data technical-panel" id="data">
    <summary>Use the results</summary>
    <p>Every result is published each day in two files that other sites and tools are welcome to read. <a href="lean/papers.json">lean/papers.json</a> lists every paper that links a checked Lean project, keyed by arXiv id. Each entry links the arXiv paper, the code and its evidence page, and gives the build status, the sorry count, extra axioms, the commit, the toolchain, the Mathlib revision and the code licence. <a href="lean/feed.xml">lean/feed.xml</a> is an RSS feed of the newest checks.</p>
    <p>Versioned Source archive results have a separate <a href="lean/source-builds.json">source build JSON index</a>.</p>
    <p>The results themselves are free to reuse under <a href="https://creativecommons.org/licenses/by/4.0/" target="_blank" rel="noopener">CC BY 4.0</a> with a link back to Paperlane. The Lean code belongs to each paper's authors and stays under their own licence, which is why the licence is listed with every result.</p>
  </details>
</div>"""
    return page("Lean builds · Paperlane", body, "", built, summary, base, "lean-index", "repositories", "lean.html")


LEAN_FIELDS = ("status", "sorries", "depends_on_sorry", "theorems", "declarations", "axioms", "axiom_note", "reason", "lean_errors", "detail", "reviewed_at",
               "commit", "source", "requested_commit", "toolchain", "mathlib", "path", "assumptions", "reports", "lean_files", "lean_lines",
               "build_seconds", "checked_at", "run", "theorem_report", "custom_build", "custom_build_requirement", "build_targets", "build_errors", "staged_build")


def lean_by_source(results, days, base, built, licences=None, history=None, source="arxiv"):
    """Every paper that links a checked Lean project, keyed by its source identifier.

    A paper keeps its first listing date. Each repository record is dated by checked_at and
    links to its page on Paperlane, so a site that shows the status can link back to the evidence.
    """
    papers = {}
    # An older, unpinned listing must not override a newer, unmatched release.
    current = {(p["id"], repo) for repo, rows in matched_papers(results, days).items() for p, _ in rows}
    for d in sorted(days, key=lambda d: d["date"]):
        for p in d["papers"]:
            repos = [report_key(g) for g in (p.get("signals") or {}).get("github", []) if g.get("lean") and (p["id"], report_key(g)) in current and leancheck.linked_result(g, results)]
            if not repos:
                continue
            metadata = {source: p["id"], "title": p["title"], "listed": d["date"],
                        "url": f"https://arxiv.org/abs/{p['id']}" if source == "arxiv" else p["links"]["abs"], "repos": {}}
            if source == "hexagon":
                metadata.update(source="hexagon", arxiv_id=p.get("arxiv_id"), contributors=p.get("authors", []),
                                paper_license=p.get("license"), authorship_mode=p.get("authorship_mode"),
                                human_understanding=p.get("human_understanding"))
            e = papers.setdefault(p["id"], metadata)
            if (p.get("version") or 1) >= (e.get("version") or 1):
                e.update(metadata, listed=e["listed"], repos=e["repos"], version=p.get("version"))
            for key in repos:
                repo = results[key].get("repo", key)
                if (e["repos"].get(repo, {}).get("linked_version") or 0) > (p.get("version") or 1):
                    continue
                r = results[key]
                lic = (licences or {}).get(repo)
                e["repos"][repo] = {"repo": repo, "url": f"https://github.com/{repo}", "page": f"{base}/lean/{key}.html",
                                    "badge": f"{base}/lean/{key}.svg", "label": leancheck.label(r),
                                    "linked_version": None if any(((g.get("discovery") or "").startswith("GitHub README") or g.get("discovery") == "linked arXiv paper") for g in (p.get("signals") or {}).get("github", []) if g["repo"] == repo) else p.get("version"),
                                    "discovery": next((g.get("discovery") for g in (p.get("signals") or {}).get("github", []) if g["repo"] == repo), None),
                                    "license": ({k: lic.get(k) for k in ("spdx", "name", "url", "checked_at")} if lic else None),
                                    **{k: r.get(k) for k in LEAN_FIELDS},
                                    **receipt_urls(base, leancheck.evidence_record(repo, r)[0], r),
                                    "assumptions": leancheck.current_assumptions(r.get("assumptions") or []),
                                    "axiom_files": leancheck.current_axiom_files(r),
                                    "external_inputs": leancheck.current_external_inputs(r),
                                    "paper_mapping": leancheck.paper_mapping(r, p.get("source", "arxiv"), p["id"], p.get("version")),
                                    "history": [{**{k: v for k, v in h.items() if k != "evidence"},
                                                 "record_url": f"{base}/{leancheck.history_evidence(repo, h)[0]}"}
                                                for h in (history or {}).get(key, [])]}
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


def citation_path(record, result):
    """Only cite observations with an exact source and usable evidence."""
    if result.get("axiom_note") == "no compiled modules were found":
        return None
    if not re.fullmatch(r"[a-f0-9]{40}|[a-f0-9]{64}", Path(record).parent.name):
        return None
    return f"checks/{Path(record).stem}.html"


def receipt_urls(base, record, result):
    path = citation_path(record, result)
    return {"record_url": f"{base}/{record}", "citation_url": f"{base}/{path}" if path else None}


def citation_link(record, result, prefix):
    path = citation_path(record, result)
    return f'<a class="link mono" data-cite-check href="{prefix}{path}">Cite this check</a>' if path else ""


def write_citation(out, record, result, name, report, base, built):
    path = citation_path(record, result)
    if not path:
        return
    revision = result.get("archive_sha256") or result["commit"]
    source = result.get("source_url") if result.get("archive_sha256") else f"https://github.com/{name}/tree/{revision}"
    checked = result["checked_at"]
    status = result_status(result)
    if result.get("theorems") == 0 and result["status"] in ("builds", "sorry"):
        status = "Historical build, no project theorems observed"
    citation = f"Paperlane Lean check for {name} at {revision[:12]} ({checked[:10]}). {status}. {base}/{path}"
    rows = [("checked", esc(checked)), ("archive SHA-256" if result.get("archive_sha256") else "commit",
            f'<a href="{esc(source)}"><code>{esc(revision)}</code></a>'),
            ("folder", esc(result.get("path") or "root")), ("Lean", esc(result.get("toolchain") or "unknown")),
            ("result", esc(leancheck.label(result)))]
    if result["status"] in ("builds", "sorry"):
        rows.append(("axioms", axioms_html(result)))
    if result.get("run"):
        rows.append(("log", f'<a href="{esc(result["run"])}">Build run</a>'))
    facts = "".join(f'<div><dt class="mono">{k}</dt><dd>{v}</dd></div>' for k, v in rows)
    detail = f'<p>{esc(leancheck.reported_detail(result))}</p>' if result.get("detail") else ""
    body = f"""<div class="wrap prose lean-page simple-report">
<header class="issue-head"><p class="kicker mono">Recorded Lean check · {esc(checked[:10])}</p>
<h1>{esc(status)}.</h1><p class="repo-name">{esc(name)}</p></header>
<section class="simple-result">{detail}
<p>This page shows one check. See the <a href="../{esc(report)}">latest report</a> for later checks and corrections.
A build alone cannot establish that the formal statements match the paper.</p>
<dl class="facts">{facts}</dl>{build_errors_html(result)}{external_input_html(result) if result.get("repo") else ""}
<a href="../{esc(record)}">Original JSON receipt</a></section>
<h2>Cite this check</h2><p id="citation" style="overflow-wrap:anywhere">{esc(citation)}</p>
<button type="button" class="btn ghost" data-copy-from="#citation" data-track="copy-check-citation">Copy citation</button></div>"""
    target = out / path
    target.parent.mkdir(parents=True, exist_ok=True)
    description = f"Lean check of {name} at {revision[:12]} on {checked[:10]} · {status}. Dated build evidence and original JSON receipt."
    metadata = structured_data("WebPage", name=f"Recorded Lean check of {name}", url=f"{base}/{path}",
                               description=description, citation=f"{base}/{record}", relatedLink=f"{base}/{report}")
    target.write_text(page(f"{name} · {checked[:10]} · {revision[:12]} · Paperlane", body, "../", built,
                           description=description, base=base, path=path, metadata=metadata + alternate(f"{base}/{record}")))


def write_evidence(out, repo, r, history, base="", built="", report=None):
    """Publish full observations and preserve legacy summary URLs even after enrichment."""
    records = [leancheck.evidence_record(repo, r)]
    for h in history:
        records.append(leancheck.evidence_record(repo, h, legacy=True))
        if isinstance(h.get("evidence"), dict):
            records.append(leancheck.history_evidence(repo, h))
    for path, content in dict(records).items():
        payload = json.loads(content)
        if payload["kind"] == "build-result":
            write_citation(out, path, payload["result"], repo, f"lean/{report or repo}.html", base, built)
        target = out / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_text(content, encoding="utf-8")


def lean_site(out, results, days, kept, base, built, licences=None, history=None, hex_days=()):
    """lean.html, plus a page and badge for every checked repository and both source indexes."""
    licences, history = licences or {}, history or {}
    (out / "lean").mkdir(exist_ok=True)
    papers_of = matched_papers(results, days + list(hex_days))
    paths = []
    for repo, r in results.items():
        folder = out / "lean" / repo.split("/")[0]
        folder.mkdir(parents=True, exist_ok=True)
        name = repo.split("/")[1]
        write_evidence(out, r["repo"], r, history.get(repo, []), base, built, repo)
        (folder / f"{name}.svg").write_text(badge.svg(r))
        (folder / f"{name}.json").write_text(json.dumps(badge.endpoint(r)) + "\n")
        (folder / f"{name}.html").write_text(lean_repo_html(r, papers_of[repo], kept, base, built, licences.get(r["repo"]), history.get(repo), repo))
        paths.append(f"lean/{repo}.html")
    (out / "lean.html").write_text(lean_index_html(results, papers_of, kept, base, built))
    data = lean_by_arxiv(results, days, base, built, licences, history)
    (out / "lean" / "papers.json").write_text(json.dumps(data, ensure_ascii=False, indent=1) + "\n")
    # One badge per arXiv id, for an author who would rather point at the paper than the repository.
    (out / "lean" / "arxiv").mkdir(exist_ok=True)
    for pid, e in data["papers"].items():
        best = min(e["repos"], key=lambda x: LEAN_ORDER[x["status"]])
        (out / "lean" / "arxiv" / f"{pid.replace('/', '-')}.svg").write_text(badge.svg(best))
    built_dt = datetime.strptime(built, "%Y-%m-%d %H:%M UTC").replace(tzinfo=timezone.utc)
    (out / "lean" / "feed.xml").write_text(lean_feed(data, base, built_dt))
    hdata = lean_by_source(results, hex_days, base, built, licences, history, source="hexagon")
    (out / "lean" / "hexagon-papers.json").write_text(json.dumps(hdata, ensure_ascii=False, indent=1) + "\n")
    (out / "lean" / "hexagon-feed.xml").write_text(lean_feed(hdata, base, built_dt, source="hexagon"))
    (out / "lean" / "hexagon").mkdir(exist_ok=True)
    for pid, entry in hdata["papers"].items():
        best = min(entry["repos"], key=lambda x: LEAN_ORDER[x["status"]])
        (out / "lean" / "hexagon" / f"{pid}.svg").write_text(badge.svg(best))
    combined = {"papers": {**{f"arxiv:{k}": v for k, v in data["papers"].items()}, **{f"hexagon:{k}": v for k, v in hdata["papers"].items()}}}
    (out / "feed.xml").write_text(lean_feed(combined, base, built_dt, source="all"))
    return ["lean.html"] + sorted(paths)


def paper_builds(p):
    return [(g.get("project_key") or g["build"]["repo"], g["build"]) for g in (p.get("signals") or {}).get("github", []) if g.get("build")]


def single_mapping_html(p):
    parts = []
    for report, r in paper_builds(p):
        scope = mapping_scope_html(r, p, current_only=True)
        results = mapping_results_html(r, p, f'../lean/{report}.html', current_only=True)
        if scope or results:
            parts.append(scope + (f'<section class="paper-correspondence"><h2>Numbered results in Lean</h2><p>Author-documented correspondence. Source links open the checked revision; a compiled lookup is reported separately.</p>{results}</section>' if results else ""))
    return "".join(parts)


def single_mapping_md(p, base):
    sections = []
    for report, r in paper_builds(p):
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
                        url = f'{base}/lean/{report}.html#theorem-{urllib.parse.quote(row["declaration"], safe="")}'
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
                if g.get("project_key") and earlier.get("version") != p.get("version"):
                    continue
                linked.setdefault(g["repo"].lower(), {**g, "linked_version": None if ((g.get("discovery") or "").startswith("GitHub README") or g.get("discovery") == "linked arXiv paper") else earlier.get("version")})
        sig = {**p.get("signals", {}), "github": list(linked.values()), "lean_repo": bool(linked)}
        entries.append(({**p, "source": source, "signals": sig, "source_artifact": artifact}, day))
    return sorted(entries, key=lambda row: (row[1]["date"], row[0]["id"]), reverse=True)


def project_status(repo, result, results, link=None):
    if result:
        return result["status"]
    return "unmatched" if repo in results or (link and leancheck.linked_project(link) is None) else "queued"


def catalogue_status(p, results):
    checks = p["signals"]["github"]
    statuses = [project_status(g["repo"], leancheck.linked_result(g, results), results, g) for g in checks]
    if p.get("source_artifact"):
        result = p["source_artifact"].get("result")
        statuses.append(result["status"] if result else "source-only")
    return statuses or ["unlocated"]


def paper_project_cards(p, results, prefix=""):
    items = []
    for g in p["signals"]["github"]:
        repo = g["repo"]
        result = leancheck.linked_result(g, results)
        report = f"{prefix}lean/{report_key(g)}.html" if result else f"https://github.com/{repo}"
        svg = f"{prefix}lean/{report_key(g)}.svg" if result else None
        fallback = project_status(repo, result, results, g)
        items.append((repo, f"https://github.com/{repo}", result, report, svg, fallback))
    if p.get("source_artifact"):
        artifact = p["source_artifact"]
        result = artifact.get("result")
        report = prefix + artifacts.report_path(result["artifact_id"]) if result else artifact["url"]
        svg = report.removesuffix(".html") + ".svg" if result else None
        items.append(("Paper source archive", artifact["url"], result, report, svg, "source-only"))
    if not items:
        return '<p>We have not located a public Lean project for this paper yet.</p>'
    rows = []
    for name, code, result, report, svg, fallback in items:
        status = result["status"] if result else fallback
        actions = f'<a href="{esc(report)}">View build report →</a>' if result else f'<a href="{esc(code)}">View source ↗</a>'
        if result:
            actions += f'<button class="link mono" data-copy-badge="{esc(svg)}" data-report="{esc(report)}">Copy badge</button>'
            record = (artifacts.receipt(result["artifact_id"], result) if result.get("artifact_id")
                      else leancheck.evidence_record(name, result))
            actions += citation_link(record[0], result, prefix)
        date = f'<span class="mono faint">Checked {esc(result["checked_at"][:10])}</span>' if result else ""
        detail = f'<p class="result-error">{esc(leancheck.label(result))}. {esc(leancheck.reported_detail(result) or "")}</p>' if result and status in ("fails", "error", "timeout") else ""
        if status == "unmatched":
            detail = '<p class="result-note">We could not match a check to this paper’s revision and project folder.</p>'
        if result and result_status(result) == "Partial check passed":
            detail = f'<p class="progress-return">{esc(leancheck.reported_detail(result) or "")}</p>'
        if result:
            detail += build_errors_html(result)
            if not result.get("artifact_id") and p.get("id"):
                summary = declaration_summary(leancheck.paper_mapping(result, p.get("source", "arxiv"), p["id"], p.get("version")))
                if summary:
                    detail += f'<p class="result-note">{esc(summary)} See the formalization details below for scope and source links.</p>'
        rows.append(f'<li><div><a href="{esc(code)}" class="project-name">{esc(name)}</a><span class="status-pill {status}">{esc(result_status(result) if result else simple_status(status))}</span></div>{detail}<div class="request-actions">{actions}{date}</div></li>')
    return '<ul class="request-projects paper-projects">' + ''.join(rows) + '</ul>'


def catalogue_links(p, results, prefix="", detailed=True):
    if not detailed:
        return paper_project_cards(p, results, prefix)
    parts = []
    for g in p["signals"]["github"]:
        repo = g["repo"]
        r = leancheck.linked_result(g, results)
        state = project_status(repo, r, results, g)
        status = leancheck.label(r) if r else simple_status(state)
        path = f'{prefix}lean/{report_key(g)}.html' if r else f'https://github.com/{repo}'
        older = f' <span class="faint">linked in v{g["linked_version"]}</span>' if g.get("linked_version") and g["linked_version"] != p.get("version") else ""
        if g.get("discovery_url") and signals.github_repo(g["discovery_url"]):
            provenance = f' <a class="mono faint" href="{esc(g["discovery_url"])}">{esc(g.get("discovery") or "paper link")}</a>'
        else:
            provenance = f' <span class="mono faint">{esc(g["discovery"])}</span>' if g.get("discovery") else ""
        if g.get("linked_revision"):
            provenance += f' <span class="mono faint">cites {esc(g["linked_revision"][:12])}</span>'
        parts.append(f'<li><a href="{esc(path)}" class="catalog-repo mono">{esc(repo)}</a>{older if detailed else ''} <span class="status-pill {state}">{esc(status if detailed else simple_status(state))}</span>{provenance if detailed else ''}</li>')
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


def simple_status(status):
    return {"builds": "Builds", "sorry": "Builds with gaps", "fails": "Does not build",
            "timeout": "Timed out", "error": "Check incomplete", "queued": "Waiting to check", "unmatched": "No matching check",
            "source-only": "Lean files found", "unlocated": "Lean code not found"}.get(status, "Not checked yet")


def result_status(result):
    if result.get("custom_build_requirement"):
        return "Custom setup required"
    custom = result.get("custom_build") or {}
    if custom.get("scope") == "partial" and custom.get("outcome") == "passed":
        return "Partial check passed"
    return simple_status(result["status"])


def status_sentence(status):
    return {"builds": "The Lean project ran successfully on a fresh machine.",
            "sorry": "The code builds, but some proofs still contain unfinished steps.",
            "fails": "The code did not build. The check records what went wrong.",
            "timeout": "The build ran out of time before it could finish.",
            "error": "We could not finish the check."}.get(status, "This project has not been checked yet.")


def check_form(action="check.html"):
    return f"""<form class="paper-check-form" action="{action}" method="get" data-paper-check>
<label class="sr" for="paper-link">arXiv or Hexagon paper link</label>
<div class="paper-check-field"><input id="paper-link" name="paper" type="text" placeholder="Paste a paper link" required autocomplete="off" spellcheck="false"><button type="submit">Check paper <span aria-hidden="true">→</span></button></div>
<p class="check-form-error" aria-live="polite" hidden></p></form>"""


def check_status_badges(statuses, labels=None):
    pairs = list(zip(statuses, labels or [simple_status(status) for status in statuses]))
    return ''.join(f'<span class="status-pill {esc(status)}">{esc(label)}{f" ×{pairs.count((status, label))}" if pairs.count((status, label)) > 1 else ""}</span>' for status, label in dict.fromkeys(pairs))


def catalogue_cards(entries, results):
    rows = []
    for p, day in entries:
        source = p["source"]
        statuses = catalogue_status(p, results)
        label = "arXiv" if source == "arxiv" else "Hexagon"
        search = " ".join([p["title"], p["id"], f'{p["id"]}v{p.get("version", 1)}', *p.get("authors", []), *p.get("categories", []), *(g["repo"] for g in p["signals"]["github"])])
        project_results = [(g, leancheck.linked_result(g, results)) for g in p["signals"]["github"]]
        checked_projects = [(g, result) for g, result in project_results if result]
        statuses[:len(project_results)] = [project_status(g["repo"], r, results, g) for g, r in project_results]
        labels = [result_status(r) if r else simple_status(state) for (_, r), state in zip(project_results, statuses)]
        dates = [result.get("checked_at", "") for _, result in checked_projects]
        if p.get("source_artifact"):
            artifact_result = p["source_artifact"].get("result")
            labels.append(result_status(artifact_result) if artifact_result else simple_status("source-only"))
            if artifact_result:
                dates.append(artifact_result["checked_at"])
        checked_at = max(dates, default="")
        date_label = f"Checked {checked_at[:10]}" if checked_at else f"Found {day['date']}"
        authors = authors_text(p.get("authors", []), 3)
        author_line = f'<p class="card-authors">{esc(authors)}</p>' if authors else ""
        content = f'<article class="catalog-row simple-row"><div class="simple-title"><p class="catalog-meta mono">{label} · {esc(date_label)}</p><h2><a href="p/{catalogue_slug(p)}.html">{tex_text(p["title"])}</a></h2>{author_line}</div><div class="card-status" aria-label="Lean project results">{check_status_badges(statuses, labels)}</div></article>'
        projects = [g["repo"].lower() for g, _ in checked_projects]
        if p.get("source_artifact") and p["source_artifact"].get("result"):
            projects.append(artifacts.paper_id(p))
        rows.append({"page": f"p/{catalogue_slug(p)}.html", "example": len(labels) == 1 and labels[0] == simple_status(statuses[0]), "source": source, "id": p["id"], "version": p.get("version", 1), "status": statuses, "search": search.lower(), "html": content, "checked_at": checked_at, "listed": day["date"], "projects": projects})
    return sorted(rows, key=lambda row: (row["checked_at"], row["listed"]), reverse=True)


def check_examples(checked):
    """Keep examples stable when possible. Never advertise a superseded verdict."""
    links = []
    for state, preferred in [("builds", "hexagon:2612.08245"), ("sorry", "hexagon:2612.06327"),
                             ("fails", "arxiv:2611.09157")]:
        options = [row for row in checked if row.get("example") and row["status"] == [state]]
        if options:
            row = next((r for r in options if f'{r["source"]}:{r["id"]}' == preferred), options[0])
            links.append(f'<a class="status-pill {state}" data-example="{state}" href="{esc(row["page"])}">{simple_status(state)} ↗</a>')
    if not links:
        return ""
    return '<nav class="check-examples" aria-label="Published examples"><span>Open an example</span>' + "".join(links) + '</nav>'


def home_html(cards, base, built):
    checked = [row for row in cards if row["checked_at"]]
    recent_rows, repeated = [], []
    seen = set()
    for row in checked:
        projects = set(row.get("projects", []))
        if projects and projects <= seen:
            repeated.append(row)
            continue
        recent_rows.append(row)
        seen.update(projects)
        if len(recent_rows) == 3:
            break
    recent = ''.join(row["html"] for row in (recent_rows + repeated)[:3])
    body = f"""<div class="wrap check-home"><section class="paper-hero">
<h1>Mathematics,<br><em>put to the test.</em></h1>
<p class="hero-desc">We look for Lean code in maths papers on arXiv and Hexagon and check that it runs.</p>
{check_form()}
<p class="form-hint">Free, no account needed. See a published result instantly or start a new check.</p>
<p id="queue-note" class="form-hint" role="status" hidden></p>
{check_examples(checked)}
<p class="daily-note mono"><span class="live-dot"></span> Checking papers every day <span>·</span> <a href="checks.html">{len(checked):,} papers checked</a></p></section>
<section class="home-recent"><div class="recent-heading"><h2>Recently checked</h2><a class="mono" href="checks.html">See all checks →</a></div>{recent or '<p>Results will appear as checks finish.</p>'}</section></div>"""
    return page("Paperlane · Lean build checks for arXiv and Hexagon", body, "", built, "Find the Lean code behind a mathematics paper. Check whether it builds, inspect proof gaps and cite a dated result for the exact revision.", base, "home", "home", "")


def catalogue_html(entries, results, base, built, cards=None):
    cards = catalogue_cards(entries, results) if cards is None else cards
    checked = [row for row in cards if row["checked_at"]]
    body = f"""<div class="wrap catalog"><header class="issue-head"><h1>Recent <em>checks.</em></h1><p class="lede small">New results from arXiv and Hexagon. <a href="labs.html">OpenAI and Anthropic checks →</a></p></header>
<div class="catalog-controls"><label class="catalog-search"><span class="sr">Search papers</span><input id="catalog-q" type="search" placeholder="Search by title, author, paper ID or repository" autocomplete="off"></label>
<div class="catalog-filters mono"><label><span class="sr">Source</span><select id="catalog-source"><option value="">Both sources</option><option value="arxiv">arXiv</option><option value="hexagon">Hexagon</option></select></label><label><span class="sr">Result</span><select id="catalog-status"><option value="checked">Checked papers</option><option value="">All discovered papers</option><option value="builds">Builds</option><option value="sorry">Builds with gaps</option><option value="fails">Does not build</option><option value="timeout">Timed out</option><option value="error">Check incomplete</option><option value="queued">Waiting to check</option><option value="unmatched">No matching check</option><option value="source-only">Lean source files</option><option value="unlocated">Code not found</option></select></label><label><span class="sr">Sort</span><select id="catalog-sort"><option value="checks">Latest checks</option><option value="papers">Newest papers</option></select></label></div></div>
<div class="catalog-heading mono"><span id="catalog-count" aria-live="polite">{len(checked):,} papers</span><a href="index.html">Check a paper →</a></div>
<div id="catalog-list">{''.join(row["html"] for row in checked[:20])}</div><p id="catalog-empty" hidden>No matching papers. <a href="index.html" id="check-search-link">Look up a paper by its link.</a></p><button class="btn ghost" id="catalog-more"{" hidden" if len(checked) <= 20 else ""}>Show more</button><noscript><p><a href="lean/catalogue.json">Full paper catalogue JSON</a></p></noscript><p class="catalog-end mono"><a href="lean.html">Browse by repository</a> · <a href="arxiv-checks-1.html">arXiv checks</a> · <a href="hexagon-checks-1.html">Hexagon checks</a> · <a href="feed.xml">RSS feed</a></p></div>"""
    return page("Recent checks · Paperlane", body, "", built, "Recent Lean build checks from arXiv and Hexagon.", base, "catalogue", "checks", "checks.html")


def check_html(base, built):
    body = f"""<div class="wrap check-page"><section id="paper-check-result" class="request-result" aria-live="polite" hidden></section><div class="check-entry"><header class="issue-head"><h1>Check a paper.</h1><p class="lede small">Find and check the Lean code behind a paper.</p></header><p class="check-another-label" hidden>Check another paper</p>{check_form()}</div><noscript><p><a href="checks.html">Browse existing checks</a>.</p></noscript></div>"""
    return page("Check a paper · Paperlane", body, "", built, "Request a Lean check for an arXiv or Hexagon paper.", base, "check-page", "home", "check.html")


def public_check_index(entries, results, requested):
    papers = {}
    for p, _ in entries:
        ident = f'{p["source"]}:{p["id"]}'
        projects = []
        for g in p["signals"]["github"]:
            repo = g["repo"]
            r = leancheck.linked_result(g, results)
            mappings = leancheck.paper_mapping(r, p["source"], p["id"], p.get("version")) if r else []
            scope = next((m["scope"] for m in mappings if m["current_version"] and m.get("scope")), None)
            projects.append({"name": repo, "status": project_status(repo, r, results, g), "scope": scope, "report": f"lean/{report_key(g)}.html" if r else f"https://github.com/{repo}", "badge": f"lean/{report_key(g)}.svg" if r else None,
                             "label": result_status(r) if r else None, "detail": leancheck.reported_detail(r) if r else None, "checked_at": r.get("checked_at") if r else None,
                             "custom_build": r.get("custom_build") if r else None, "project_path": r.get("path") if r else None,
                             "build_targets": r.get("build_targets") if r else None, "build_errors": r.get("build_errors") if r else None})
        if p.get("source_artifact"):
            artifact = p["source_artifact"]
            r = artifact.get("result")
            report = artifacts.report_path(r["artifact_id"]) if r else artifact["url"]
            projects.append({"name": "Paper source files", "status": r["status"] if r else "source-only", "report": report,
                             "badge": report.removesuffix(".html") + ".svg" if r else None, "detail": leancheck.reported_detail(r) if r else None, "checked_at": r.get("checked_at") if r else None})
        papers[ident] = {"title": p["title"], "version": p.get("version", 1), "page": f"p/{catalogue_slug(p)}.html", "url": p["links"]["abs"], "projects": projects, "statuses": catalogue_status(p, results)}
    return {"papers": papers, **paper_requests.public_data(requested)}

def paper_check_note(p, ref, statuses):
    if "unlocated" in statuses or "unmatched" in statuses:
        question = "Know where the Lean code is?" if "unlocated" in statuses else "Know which revision and folder to check?"
        body = (f"Paper: {p['links']['abs']}\nVersion: {ref}\n\n"
                "Public repository link:\nCommit or tag, if known:\nLean project folder, if nested:\n"
                "Where the paper and code are linked (e.g. README):\n")
        url = REPO + "/issues/new?" + urllib.parse.urlencode({"title": f"Lean code for {ref}", "body": body})
        return (f'<p id="code" class="result-note">{question} '
                f'<a href="{esc(url)}" data-code-suggestion>Suggest it in a public GitHub issue ↗</a></p>')
    if "builds" in statuses:
        return '<p class="faint result-note">A green badge means the Lean project built successfully. Open the report for proof gaps, assumptions and the exact code checked.</p>'
    return ""


def catalogue_paper_html(p, day, results, base, built):
    source = "Hexagon" if p["source"] == "hexagon" else "arXiv"
    ref = f'{p["source"]}:{p["id"]}v{p.get("version", 1)}'
    correction = correction_url(ref, f"{base}/p/{catalogue_slug(p)}.html")
    check = "../check.html?paper=" + urllib.parse.quote(ref, safe="")
    body = f"""<div class="wrap prose paper-report"><header class="issue-head"><p class="kicker mono">{source} · {esc(p['id'])}v{p.get('version', 1)}</p><h1>{tex_text(p['title'])}</h1><p class="authors">{esc(authors_text(p.get('authors', []), 12))}</p><p class="mono"><a href="{esc(p['links']['abs'])}">Read paper ↗</a> · <button type="button" class="link mono" data-share="paper">share</button> · <a href="{esc(correction)}">Report a correction ↗</a></p></header>
<section class="simple-result"><div class="result-heading"><h2>Lean check</h2></div>{catalogue_links(p, results, '../', detailed=False)}<a class="btn ghost" href="{check}" data-run-paper-check="{esc(ref)}">Run a fresh check</a>{paper_check_note(p, ref, catalogue_status(p, results))}</section>
<details class="technical-panel" data-panel="formalization"><summary>More about the formalization</summary>{catalogue_links(p, results, '../')}{single_mapping_html(p)}<p><a href="{catalogue_slug(p)}.md">Paper and check details as Markdown</a> · <a href="../lean/v1/{p["source"]}/{anchor(p)}.json">Paper JSON</a></p></details></div>"""
    # The landing page describes an external paper. Keep the source as the
    # article identifier so search engines do not mistake us for its publisher.
    article = {"url": f"{base}/p/{catalogue_slug(p)}.html", "name": f"Lean check for {p['title']} ({ref})",
               "about": {"@type": "ScholarlyArticle", "headline": p["title"], "identifier": ref,
                         "url": p["links"]["abs"], "author": [{"@type": "Person", "name": a} for a in p.get("authors", [])]}}
    statuses = catalogue_status(p, results)
    json_url = f'{base}/lean/v1/{p["source"]}/{anchor(p)}.json'
    article["relatedLink"] = json_url
    labels = [result_status(r) if (r := leancheck.linked_result(g, results)) else simple_status(state)
              for g, state in zip(p["signals"]["github"], statuses)]
    archive = (p.get("source_artifact") or {}).get("result")
    if archive:
        labels.append(result_status(archive))
    verdict = ", ".join(dict.fromkeys(labels)) or simple_status(statuses[0])
    desc = f"Lean check for {ref} · {verdict}. {p['title']}"
    article["description"] = desc
    metadata = structured_data("WebPage", **article) + alternate(json_url) + alternate(f"{base}/p/{catalogue_slug(p)}.md", "text/markdown")
    if not any(state in leancheck.STATUSES for state in statuses):
        metadata += '<meta name="robots" content="noindex,follow">'
    return page(f"{p['title']} · {ref} · Lean check · Paperlane", body, "../", built, desc,
                base, "single", "", f"p/{catalogue_slug(p)}.html", metadata)


def catalogue_paper_md(p, day, results, base):
    links = []
    for g in p["signals"]["github"]:
        result = leancheck.linked_result(g, results)
        repo = g["repo"]
        if result:
            receipt = leancheck.evidence_record(repo, result)[0]
            links.append(f'- [{repo}]({base}/lean/{report_key(g)}.html) · {leancheck.label(result)} · '
                         f'{result["checked_at"]} · `{result.get("commit") or "revision unavailable"}` · '
                         f'[Build receipt]({base}/{receipt})')
        else:
            links.append(f'- [{repo}](https://github.com/{repo}) · {simple_status(project_status(repo, result, results, g))}')
    if p.get("source_artifact"):
        artifact = p["source_artifact"]
        result = artifact.get("result")
        report = f'{base}/{artifacts.report_path(result["artifact_id"])}' if result else artifact["url"]
        source = "arXiv" if p.get("source") == "arxiv" else "Hexagon"
        links.append(f'- [{source} source archive]({report}): {artifact["lean_files"]} Lean files, {leancheck.label(result) if result else ("awaiting archive check" if artifacts.project_path(artifact) is not None else "Lake project not located")}.')
        if result:
            receipt = artifacts.receipt(result["artifact_id"], result)[0]
            links.append(f'  - [Archive receipt]({base}/{receipt}) · {result["checked_at"]}')
    return "\n".join([f'# {p["title"]}', '', f'- Paper: {p["links"]["abs"]}', f'- Authors: {", ".join(p.get("authors", []))}',
                      f'- [Public report]({base}/p/{catalogue_slug(p)}.html) · [Paper JSON]({base}/lean/v1/{p["source"]}/{anchor(p)}.json)',
                      '', '## Lean projects', *(links or ['Lean mentioned, repository not yet located.']),
                      '', 'A build records compilation at the checked revision. The correspondence to the paper requires separate review.',
                      single_mapping_md(p, base), '', p.get("abstract") or '', ''])


def catalogue_about(base, built):
    body = f"""<div class="wrap prose about-simple"><header class="issue-head"><h1>Why Paperlane?</h1><p class="lede small">Good mathematics deserves work that readers can actually check.</p></header>
<p>Mathematicians publish hundreds of papers every day. Some share their proofs in Lean, a tool that lets a computer check mathematical reasoning. Finding the code and getting it to run takes time, even when the authors have done the work.</p>
<p>Paperlane does that work every day. We go through arXiv and Hexagon papers, look for the Lean code on GitHub or in the paper's source files, and build it on a fresh machine. If the code runs, we give it a badge. If it doesn't, we share what went wrong.</p>
<h2 id="tags">What the result means</h2><p>A green badge means the project compiled. Checks that cannot confirm compilation of proof modules, including projects requiring a custom build, are marked incomplete. A detailed report also lists unfinished proofs and assumptions when available. Comparing a Lean statement with the claims made in the paper still takes mathematical judgment.</p>
<h2 id="cite">How do I cite a Lean check?</h2>
<p>Open the report and use <strong>Cite this check</strong> for a dated observation. Include the project directory, commit or archive checksum and the outcome. A README badge follows the latest result and can change.</p>
<h2>What if Paperlane finds no code?</h2>
<p>The search may have missed a repository or a nested project. Send the paper link, exact revision and folder through the correction link on the report. Missing code leaves the build question open.</p>
<p><a href="stats.html">Coverage and downloads</a> · <a href="labs.html">Lab releases</a> · <a href="reproducibility.html">December study</a> · <a href="llms.txt">Machine-readable guide</a></p>
<h2 id="feedback">Report feedback</h2>
<p>When analytics is available, you can rate a public build report and choose what needs improvement. GoatCounter counts these actions by outcome. The feedback buttons send no free text. To share details, review the suggested GitHub issue before posting. Issues are public, so leave out credentials and private links.</p>
<h2 id="submit">Have a paper?</h2><p><a href="index.html">Enter its link</a> and follow the check as we find the code, run Lean and prepare your result. No account needed. Bookmark the result to return for up to a day after it finishes. You can also <a href="{REPO}/issues/new?title=Lean%20project%20submission">suggest a paper for the public catalogue or report a correction on GitHub</a>.</p>
<details class="technical-panel" id="data"><summary>Data, technical details and integrations</summary><p>We record the exact source revision, Lean version, build status, theorem details, axioms and permanent receipts. The data is available under CC BY 4.0 and the code is open source.</p><p><a href="lean/catalogue.json">Paper catalogue JSON</a> · <a href="lean/papers.json">arXiv results</a> · <a href="lean/hexagon-papers.json">Hexagon results</a> · <a href="lean/source-builds.json">Source builds</a> · <a href="feed.xml">Lean RSS</a> · <a href="llms.txt">Agent guide</a></p><p>{ARXIV_THANKS} Hexagon metadata comes from its public API. <a href="{REPO}">Source code on GitHub</a>.</p></details></div>"""
    return page("About · Paperlane", body, "", built, "How Paperlane checks Lean code from new maths papers.", base, "about", "about", "about.html")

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
            write_citation(out, path, observation, f"{label} {versioned_id}", report, base, built)
            records.append({**observation, **receipt_urls(base, path, observation)})
        current = records[-1]
        facts = [("result", esc(leancheck.label(result))), ("source", f'<a href="{esc(result["source_url"])}">versioned {label} source archive</a>'),
                 ("SHA-256", f'<code>{esc(result.get("archive_sha256") or "unavailable")}</code>'), ("folder", esc(result.get("path") or "root")),
                 ("Lean", esc(result.get("toolchain") or "unknown")), ("Mathlib", esc(result.get("mathlib") or "unknown")),
                 ("checked", esc(result["checked_at"])), ("record", f'<a href="{current["record_url"]}">immutable JSON</a>')]
        if result.get("run"):
            facts.append(("run", f'<a href="{esc(result["run"])}">build run</a>'))
        if result.get("detail"):
            facts.append(("detail", esc(leancheck.reported_detail(result))))
        if result["status"] in ("builds", "sorry"):
            facts.append(("axioms", axioms_html(result)))
        summary = "".join(f'<div><dt class="mono">{k}</dt><dd>{v}</dd></div>' for k, v in facts)
        history_links = "".join(f'<li>{esc(r["checked_at"])} · {esc(leancheck.label(r))} · <a href="{r["record_url"]}">record</a></li>' for r in reversed(records))
        badge_url = f"{base}/lean/artifacts/{source}/{slug}.svg"
        markdown = f"[![Paperlane Lean: {badge.value(result)}]({badge_url})]({base}/{report})"
        body = f"""<div class="wrap prose lean-page simple-report"><header class="issue-head"><p class="kicker mono">{label} source files · {esc(versioned_id)}</p><h1>{esc(simple_status(result["status"]))}.</h1><p class="lede small">{esc(status_sentence(result["status"]))}</p></header><section class="simple-result">{f'<p class="result-error">{esc(leancheck.reported_detail(result))}</p>' if result.get("detail") else ""}<div class="badge-actions"><img src="{slug}.svg" alt="{esc(badge.value(result))}"><button type="button" class="btn ghost" data-copy-from="#source-snippet">Copy badge</button>{citation_link(path, result, prefix)}<button type="button" class="link mono" data-share="source-build">Share</button></div><pre id="source-snippet" hidden>{esc(markdown)}</pre><p class="faint mono">Checked {esc(result["checked_at"][:10])} · <a href="{esc(result["source_url"])}">Source files ↗</a>{f' · <a href="{esc(result["run"])}">Build log ↗</a>' if result.get("run") else ""}</p></section><details class="technical-panel" data-panel="details"><summary>Full check details</summary><dl class="facts">{summary}</dl>{theorem_count_html(result)}{theorem_report_html(result)}<h2>Check history</h2><ul>{history_links}</ul><p>The recorded SHA-256 identifies the exact archive used for the check.</p></details></div>"""

        page_path.write_text(page(f"{label} source build {versioned_id} · Paperlane", body, prefix, built, description=f"Lean build of {label} {versioned_id} source files · {result_status(result)}. Inspect the archive checksum and build evidence.", base=base, kind="lean-repo", path=report, metadata=structured_data("WebPage", name=f"{label} source build {versioned_id}", url=f"{base}/{report}", citation=records[-1]["record_url"]) + alternate(records[-1]["record_url"])))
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


def reviewed_citations(out, refs, kept, base, built):
    """Keep links usable after a prior-work citation is removed from discovery."""
    for ref in refs:
        source, pid = paper_requests.parse_ref(ref)
        slug = catalogue_slug({"source": source, "id": pid})
        if slug in kept:
            continue
        domain = "arxiv.org" if source == "arxiv" else "hexagonmath.org"
        original = f"https://{domain}/abs/{pid}"
        check = f"{base}/check.html?paper=" + urllib.parse.quote(ref, safe="")
        note = ("The repository we previously linked cited this paper as related work. "
                "We removed the link because its build does not establish a Lean check for this paper.")
        body = (f'<div class="wrap prose"><p class="kicker mono">{esc(ref)}</p>'
                f'<h1>Repository link corrected</h1><p>{note}</p>'
                f'<p><a class="btn ghost" href="{esc(check)}">Check this paper</a></p>'
                f'<p><a href="{esc(original)}">Read the paper ↗</a></p></div>')
        path = f"p/{slug}.html"
        (out / path).write_text(page(f"{ref} · Link corrected · Paperlane", body, "../", built,
                                    note, base, "single", "", path, '<meta name="robots" content="noindex,follow">'))
        (out / "p" / f"{slug}.md").write_text(
            f"# {ref} · Repository link corrected\n\n{note}\n\n[Original paper]({original}) · [Check this paper]({check})\n")


def redirect_html(target):
    """Keep old reader links usable through the new catalogue search."""
    script = ('const target=new URL(' + json.dumps(target) + ',location.href);'
              'const old=new URLSearchParams(location.search);'
              'for(const key of ["q","source","status","sort"]){if(old.get(key))target.searchParams.set(key,old.get(key));}'
              'if(!target.searchParams.has("q")){const query=old.get("id")||old.get("cat")||old.get("a")||old.get("f");if(query)target.searchParams.set("q",query);}'
              'location.replace(target.href);')
    return f'<!doctype html><html lang="en"><meta charset="utf-8"><title>Paperlane Lean catalogue</title><script>{script}</script><noscript><meta http-equiv="refresh" content="0; url={esc(target)}"></noscript><a href="{esc(target)}">Open the Lean catalogue</a></html>'


def write_build_dataset(out, entries, results, licences, base):
    """One row per matched paper and repository, with an immutable evidence pointer."""
    rows = []
    records = {}
    for paper, _ in entries:
        for link in paper["signals"]["github"]:
            result = leancheck.linked_result(link, results)
            if not result:
                continue
            repo = link["repo"]
            key = report_key(link)
            if key not in records:
                records[key] = leancheck.evidence_record(repo, result)[0]
            licence = (licences or {}).get(repo)
            custom = result.get("custom_build") or {}
            rows.append({
                "source": paper["source"], "id": paper["id"], "version": paper.get("version"),
                "paper_url": paper["links"]["abs"], "linked_version": link.get("linked_version"),
                "discovery": link.get("discovery"), "linked_revision": link.get("linked_revision"),
                "repo": repo, "url": f"https://github.com/{repo}", "path": result.get("path"),
                "commit": result.get("commit"), "checked_at": result.get("checked_at"),
                "status": result["status"], "label": leancheck.label(result),
                "toolchain": result.get("toolchain"), "sorries": result.get("sorries"),
                "depends_on_sorry": result.get("depends_on_sorry"), "theorems": result.get("theorems"),
                "reason": result.get("reason"), "seconds": result.get("seconds"),
                "custom_scope": custom.get("scope"), "custom_outcome": custom.get("outcome"),
                "license": {k: licence.get(k) for k in ("spdx", "url", "checked_at")} if licence else None,
                "page": f"{base}/lean/{key}.html", "record_url": f"{base}/{records[key]}",
            })
    rows.sort(key=lambda row: (row["source"], row["id"], row["repo"]))
    data = "".join(json.dumps(row, ensure_ascii=False, separators=(",", ":")) + "\n" for row in rows).encode()
    dataset = out / "lean" / "v1"
    dataset.mkdir(exist_ok=True)
    (dataset / "builds.jsonl").write_bytes(data)
    manifest = {"schema": 1, "file": "builds.jsonl", "sha256": hashlib.sha256(data).hexdigest(),
                "rows": len(rows), "repositories": len({row["repo"] for row in rows}), "bytes": len(data),
                "base_url": base, "revision": os.environ.get("PAPERLANE_DATA_REVISION") or None}
    manifest["bundle"] = "builds.zip"
    manifest["downloads"] = coverage.snapshots(dataset, rows, manifest["revision"])
    snapshots = Path("data/snapshots")
    if snapshots.is_dir():
        shutil.copytree(snapshots, dataset / "snapshots", dirs_exist_ok=True)
        manifest["archives"] = [f"snapshots/{f.name}" for f in sorted(snapshots.glob("*.zip"), reverse=True)]
    (dataset / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
    coverage.write_bundle(dataset)


def declaration_summary(mappings):
    """Count positive name matches for this version only, including sampled reports."""
    rows = [row for m in mappings if m["current_version"] for row in m["results"]]
    if not rows:
        return ""
    found = sum(row["declaration_found"] is True for row in rows)
    if found == 0:
        return "Mapped declarations have not been confirmed in the displayed report."
    noun = "declaration" if len(rows) == 1 else "declarations"
    return f"{found} of {len(rows)} mapped {noun} found in the compiled report."


def incomplete_panel(groups, results):
    """Link each incomplete project to its own evidence, including pinned scopes."""
    if not groups:
        return ""
    sections = []
    for reason, label in coverage.INCOMPLETE_REASONS.items():
        keys = groups.get(reason, [])
        if not keys:
            continue
        links = []
        for key in keys:
            result = results[key]
            name = result["repo"]
            if result.get("path"):
                name += " / " + result["path"]
            if revision := result.get("commit") or result.get("requested_commit"):
                name += " · " + revision[:8]
            links.append(f'<li><a href="lean/{esc(key)}.html">{esc(name)}</a></li>')
        sections.append(f'<details><summary>{esc(label)} · {len(keys):,}</summary>'
                        f'<ul>{"".join(links)}</ul></details>')
    count = sum(map(len, groups.values()))
    title = "Why was one project check incomplete?" if count == 1 else f"Why were {count:,} project checks incomplete?"
    return (f'<details class="technical-panel incomplete-projects" id="incomplete-projects">'
            f'<summary>{title}</summary>{"".join(sections)}</details>')


def comparison_panel(comparisons):
    """Group changed outcomes without treating inconclusive checks as regressions."""
    if not comparisons:
        return ""
    flagged = sum(c["possible_regression"] for c in comparisons.values())
    rows = []
    for repo, item in sorted(comparisons.items(), key=lambda pair: (not pair[1]["possible_regression"], pair[0].lower())):
        label = "Possible regression" if item["possible_regression"] else "Inconclusive"
        rows.append(f'<li><a href="lean/{esc(repo)}.html">{esc(repo)}</a>'
                    f'<br>{label} · {esc(item["explanation"])} Last clean on {esc(item["checked_at"][:10])}.</li>')
    return (f'<details class="technical-panel comparisons" id="comparisons"><summary>'
            f'Changes since a clean build · {flagged} possible {"regression" if flagged == 1 else "regressions"}'
            f' · {len(rows) - flagged} inconclusive</summary>'
            '<p>We flag failures or proof gaps on a different commit in the same project directory. '
            'Open a report to compare the evidence.</p><ul>' + "".join(rows) + '</ul></details>')


def lab_feed(checks, releases, base):
    """Each immutable check gets one item. Inventory changes are separate from build results."""
    from collections import Counter
    from . import labs

    feed = ET.Element("rss", version="2.0")
    channel = ET.SubElement(feed, "channel")
    ET.SubElement(channel, "title").text = "Paperlane · Lab checks"
    ET.SubElement(channel, "link").text = base + "/labs.html"
    ET.SubElement(channel, "description").text = (
        "Checks of selected OpenAI and Anthropic Lean declarations. New names may include renames.")
    observed = {(r["repo"], r["commit"]): r for r in releases}
    # Only the first attempt at a revision can announce its new names.
    first = {}
    for check in checks:
        first.setdefault((check["repo"], check["commit"], check["topic"]), check["id"])
    for check in sorted(reversed(checks), key=lambda c: c["checked_at"], reverse=True)[:60]:
        repo, sha = check["repo"], check["commit"]
        label = "OpenAI" if repo == labs.OPENAI else "Anthropic"
        release = observed.get((repo, sha), {})
        added = set(release.get("additions", {}).get(check["topic"], []))
        selected = {n for names in check["targets"].values() for n in names}
        added &= selected
        if first[repo, sha, check["topic"]] != check["id"]:
            added.clear()
        rows = check["rows"]
        counts = Counter(row["status"] for row in rows)
        if added:
            event = f"{len(added)} newly listed in this topic"
        elif release.get("baseline") and check["baseline"]:
            event = "Baseline"
        else:
            event = "Repeat check" if not check["baseline"] else "First check"
        if check["outcome"] != "inspected":
            event += " · Incomplete"
        text = (f"{sha[:8]} · {len(rows)} of {len(selected)} named declarations inspected. "
                f"{counts['standard']} with standard axioms only, {counts['gap']} using sorryAx, "
                f"{counts['extra_axioms']} with other axioms.")
        if added:
            new_rows = [r for r in rows if r["name"] in added]
            standard = sum(r["status"] == "standard" for r in new_rows)
            text += (f" Of the {len(added)} newly listed names, {len(new_rows)} were inspected "
                     f"and {standard} used only standard axioms. A rename can appear as an addition.")
        item = ET.SubElement(channel, "item")
        ET.SubElement(item, "title").text = f"{label} · {check['title']} · {event}"
        ET.SubElement(item, "link").text = base + "/labs.html#check-" + check["id"]
        ET.SubElement(item, "guid", isPermaLink="true").text = check["receipt"]
        ET.SubElement(item, "pubDate").text = format_datetime(datetime.fromisoformat(check["checked_at"]))
        ET.SubElement(item, "description").text = text
    return ET.tostring(feed, encoding="utf-8", xml_declaration=True)


def lab_reports(out, base, built):
    """List only inspected declarations in theorem counts. Keep earlier receipts linkable."""
    from collections import Counter
    from . import labs, labwatch

    dataset = out / "lean/v1"
    folder = dataset / "labs"
    folder.mkdir(parents=True, exist_ok=True)
    data = labs.load()
    inventory_data = labwatch.load()
    latest, history, known = {}, [], {}
    for check in data["checks"]:
        key = check["repo"], check["topic"]
        previously = known.get(key)
        declarations = [n for group in check["targets"].values() for n in group]
        new = [] if previously is None else [n for n in declarations if n not in previously]
        known.setdefault(key, set()).update(declarations)
        raw = json.dumps(check, ensure_ascii=False, indent=2) + "\n"
        path = f'lean/v1/labs/{check["id"]}.json'
        (out / path).write_text(raw)
        history.append({**check, "baseline": previously is None, "new_names": new,
                        "receipt": base + "/" + path})
        # An older revision may finish after the current one.
        release = inventory_data["current"].get(key[0])
        if release and (key[1] not in release.get("targets", {}) or
                        check["tree"] != release["tracked"].get(check["path"])):
            continue
        latest[key] = history[-1]
    past = [c for c in history if latest.get((c["repo"], c["topic"])) is not c]
    releases = inventory_data["history"]
    pending_targets = {}
    for repo, release in inventory_data["current"].items():
        for topic, size in release.get("targets", {}).items():
            key = (repo, topic)
            if key not in latest:
                pending_targets[topic] = size
    current = sorted(latest.values(), key=lambda c: c["checked_at"], reverse=True)
    (out / "labs.xml").write_bytes(lab_feed(history, releases, base))
    counts = Counter(r["status"] for c in current for r in c["rows"])
    target_count = sum(len(names) for c in current for names in c["targets"].values())
    totals = dict(targeted=target_count + sum(pending_targets.values()), inspected=sum(counts.values()), standard=counts["standard"],
                  extra_axioms=counts["extra_axioms"], gaps=counts["gap"])
    publishers, bars, additions = {}, [], {}
    for repo, label in ((labs.OPENAI, "OpenAI"), (labs.ANTHROPIC, "Anthropic")):
        topics = [c for c in current if c["repo"] == repo]
        expected = inventory_data["current"].get(repo, {}).get("targets", {})
        awaiting = sum(size for topic, size in expected.items() if topic in pending_targets)
        selected = awaiting + sum(len(group) for c in topics for group in c["targets"].values())
        if not selected:
            continue
        inspected = Counter(row["status"] for c in topics for row in c["rows"])
        n = sum(inspected.values())
        publishers[repo] = dict(targeted=selected, inspected=n, pending=awaiting,
                                incomplete=selected - awaiting - n, standard=inspected["standard"],
                                gaps=inspected["gap"], extra_axioms=inspected["extra_axioms"])
        release = inventory_data["current"].get(repo)
        if release:
            delta = additions[repo] = labwatch.report(release, current)
            if delta["targeted"]:
                comparison = f'https://github.com/{repo}/compare/{delta["previous"]}...{delta["commit"]}'
                bars.append(f'<p><a href="{comparison}">{label} · {delta["commit"][:8]}</a>'
                            f' added {delta["targeted"]} named targets to the selected set. '
                            f'{delta["inspected"]} inspected, {delta["standard"]} with standard axioms only, '
                            f'{delta["gap"]} using sorryAx, {delta["extra_axioms"]} with other axioms. '
                            f'{delta["pending"]} pending, {delta["incomplete"]} incomplete.</p>')
        bars.append(f'<div id="{label.lower()}"><strong>{label}</strong>'
                    f'<span>{n} of {selected} inspected · {inspected["standard"]} with standard axioms only</span>'
                    f'<progress aria-label="{label} inspection progress" value="{n}" max="{selected}"></progress></div>')
    (dataset / "labs.json").write_text(json.dumps(dict(schema=1, generated=built, totals=totals,
        publishers=publishers, additions=additions, releases=releases, pending=pending_targets, latest=current, earlier_receipts=[c["receipt"] for c in reversed(past)]), indent=2) + "\n")
    labels = {"standard": "Standard axioms only", "gap": "Uses sorryAx", "extra_axioms": "Additional axioms"}
    outcomes = {"setup": "Setup incomplete", "build_failed": "Module build failed",
                "inspection_failed": "Theorem inspection incomplete", "timeout": "Timed out"}

    def project(c):
        name = "OpenAI" if c["repo"] == labs.OPENAI else "Anthropic"
        revision = c["commit"]
        url = f'https://github.com/{c["repo"]}/tree/{revision}/{c["path"]}'
        by_name = {r["name"]: r for r in c["rows"]}
        total = sum(len(names) for names in c["targets"].values())
        status = outcomes.get(c["outcome"], f"{len(by_name)} of {total} inspected")
        changes = "First observation" if c["baseline"] else f'{len(c["new_names"])} newly listed here'
        details = []
        for module, names in c["targets"].items():
            details.append(f'<p><a href="{url}/{module.replace(".", "/")}.lean">{esc(module)}</a></p>')
            for n in names:
                row = by_name.get(n)
                label = labels[row["status"]] if row else "Not inspected"
                axioms = (" · " + esc(", ".join(row["axioms"]) or "No axioms")) if row else ""
                flag = " · New in this topic" if n in c["new_names"] else ""
                details.append(f'<p><code>{esc(n)}</code><br>{label}{axioms}{flag}</p>')
        return f"""<article id="check-{c['id']}" class="lab-check">
<p class="kicker mono">{name} · {esc(c['checked_at'][:16].replace('T',' '))} UTC</p>
<h2>{esc(c['title'])}</h2>
<p><strong>{status}</strong> · {changes}</p>
<p><a href="{url}">{revision[:8]}</a> · {esc(c.get('toolchain', 'Toolchain unavailable'))} · <a href="{esc(c['run'])}">Build log</a> · <a href="{esc(c['receipt'])}">Receipt</a></p>
<details class="technical-panel"><summary>Target modules and theorem names ({total})</summary>{''.join(details)}</details></article>"""

    inventory = []
    for repo, release in {r["repo"]: r for r in releases}.items():
        sha = release["commit"]
        event = "Baseline" if release["baseline"] else f'{release["added"]} added · {release["removed"]} removed'
        inventory.append(f'<li><a href="https://github.com/{repo}/tree/{sha}">{repo} · {sha[:8]}</a>'
                         f' · {release["total"]} {release["unit"]} · {event}</li>')
    titles = {**labs.AREAS, **labs.FOLDERS}
    waiting = [titles.get(topic, topic.removeprefix("OAI/").replace("/", " · ")) for topic in pending_targets]
    pending = f'<p>Awaiting current results for {esc(", ".join(waiting))}.</p>' if waiting else ""
    earlier = "".join(f'<li id="check-{c["id"]}"><a href="{esc(c["receipt"])}">{esc(c["title"])} · {c["commit"][:8]} · {esc(c["checked_at"][:10])}</a></li>'
                      for c in reversed(past))
    archive = f'<details class="technical-panel"><summary>Earlier receipts</summary><ul>{earlier}</ul></details>' if earlier else ""
    summary = f"""<section class="source-bars">{''.join(bars)}</section>
<dl class="status-counts"><div><dt>Theorems inspected in the latest results</dt><dd>{totals['inspected']} of {totals['targeted']}</dd></div>
<div><dt>Standard axioms only</dt><dd>{counts['standard']}</dd></div>
<div><dt>Depend on sorryAx</dt><dd>{counts['gap']}</dd></div>
<div><dt>Other additional axioms</dt><dd>{counts['extra_axioms']}</dd></div></dl>
<p>A theorem can use any subset of propext, Classical.choice and Quot.sound in the standard group. A build failure leaves the theorem unassessed. These checks do not compare the theorem with the paper or independently replay the kernel.</p>
<p>Counts cover the latest recorded check per topic, separate from the paper catalogue. A new name can reflect a rename. <a href="lean/v1/labs.json">Download the results</a></p>
""" if current or pending_targets else '<p>First checks pending. <a href="lean/v1/labs.json">Results JSON</a></p>'
    body = f"""<div class="wrap insights"><header class="issue-head">
<p class="kicker mono">Independent checks · {esc(built)}</p><h1>Lab <em>releases.</em></h1>
<p class="lede small">Paperlane builds selected Lean modules from <a href="https://github.com/openai/math">OpenAI</a> and <a href="https://github.com/anthropics/formal-math">Anthropic</a> and asks Lean which axioms each named theorem uses.</p>
<p><a href="labs.xml">Follow lab checks by RSS</a></p></header>
{summary}{pending}{''.join(project(c) for c in current)}{archive}
<h2>Release inventory</h2>
<p>The scan counts names in OpenAI’s manifest and top-level project folders at Anthropic. These units differ. Only selected topics enter the build queue automatically.</p>
<ul>{''.join(inventory)}</ul>
<p><a href="https://github.com/pragyaangaur/paperlane/actions/workflows/lab-releases.yml">Follow the builds on GitHub</a></p></div>"""
    (out / "labs.html").write_text(page("Lab releases · Paperlane", body, "", built,
        "Independent checks of named Lean theorems from OpenAI and Anthropic, with pinned commits and axiom lists.",
        base, path="labs.html", active="labs"))


def public_overview(out, entries, results, history, archives, base, built):
    """Generate exact paper lookups, a compact author index and reproducible counts."""
    from collections import Counter
    from datetime import timedelta
    dataset = out / "lean/v1"
    first_checks = Counter()
    counts, sources, names, cards = Counter(), {}, {}, {}
    seen = set()
    checked_ids, receipts = set(), set()
    paper_outcomes = dict.fromkeys(("builds", "sorry", "fails", "timeout", "error"), 0)
    for p, _ in entries:
        key = f'{p["source"]}:{p["id"]}'
        slug = catalogue_slug(p)
        projects = []
        for g in p["signals"]["github"]:
            repo = g["repo"]
            r = leancheck.linked_result(g, results)
            state = project_status(repo, r, results, g)
            item = {"name": repo, "status": state, "label": result_status(r) if r else simple_status(state)}
            if r:
                seen.add(report_key(g))
                item.update(report=f"lean/{report_key(g)}.html", badge=f"lean/{report_key(g)}.svg", commit=r.get("commit"),
                            checked_at=r["checked_at"], path=r.get("path"),
                            **receipt_urls(base, leancheck.evidence_record(repo, r)[0], r),
                            mappings=leancheck.paper_mapping(r, p["source"], p["id"], p["version"]))
                summary = declaration_summary(item["mappings"])
                if summary:
                    item["evidence"] = summary
            projects.append(item)
        if p.get("source_artifact"):
            r = p["source_artifact"].get("result")
            item = {"name": "Source archive", "status": "source-only", "label": "Lean files found"}
            if r:
                report = artifacts.report_path(r["artifact_id"])
                item.update(status=r["status"], label=result_status(r), report=report,
                            badge=report.removesuffix(".html") + ".svg", archive_sha256=r.get("archive_sha256"),
                            checked_at=r["checked_at"], **receipt_urls(base, artifacts.receipt(r["artifact_id"], r)[0], r))
            projects.append(item)
        stage = coverage.backlog(projects, p["signals"]["github"])
        checked = stage == "checked"
        crosslist = p.get("arxiv_id") if p["source"] == "hexagon" else None
        if not hexagon.ARXIV_RE.fullmatch(crosslist or ""):
            crosslist = None
        if checked:
            observed = {pr["status"] for pr in projects if pr.get("record_url")}
            outcome = next(state for state in paper_outcomes if state in observed)
            paper_outcomes[outcome] += 1
            # Merge only explicit identifiers. A shared repo, title or numeric
            # ID across the two namespaces does not identify the same paper.
            checked_ids.add("arxiv:" + re.sub(r"v[0-9]+$", "", crosslist) if crosslist else key)
            receipts.update(pr["record_url"] for pr in projects if pr.get("record_url"))
        clean = any(pr["status"] == "builds" for pr in projects)
        counts[stage + "_records"] += 1
        counts["clean"] += int(clean)
        dates_seen = [pr["checked_at"] for pr in projects if pr.get("checked_at")]
        for pr, link in zip(projects, p["signals"]["github"]):
            if pr.get("commit"):
                dates_seen.extend(h["checked_at"] for h in history.get(report_key(link), [])
                                  if h.get("checked_at") and (h.get("evidence") or h).get("path") == pr["path"]
                                  and (not link.get("linked_revision") or link["linked_revision"] == h.get("commit")))
        if checked and dates_seen:
            first_checks[min(dates_seen)[:10]] += 1
        group = sources.setdefault(p["source"], {"listed": 0, "checked": 0})
        group["clean"] = group.get("clean", 0) + int(clean)
        group["listed"] += 1
        group["checked"] += int(checked)
        counts["checked"] += int(checked)
        counts["gaps"] += int(any(pr["status"] == "sorry" for pr in projects))
        counts["unlocated"] += int(not projects)
        page_url = f"p/{slug}.html"
        record = dict(schema=1, key=key, stage=stage, version=p["version"], title=p["title"], authors=p.get("authors", []),
                      source_url=p["links"]["abs"], page=base + "/" + page_url, projects=projects)
        if crosslist:
            record["arxiv_id"] = crosslist
        # Multi-project badges can reflect another project's status. Offer the
        # paper-level shortcut only for a single checked repository.
        if len(projects) == 1 and "commit" in projects[0]:
            record["paper_badge"] = f'lean/{p["source"]}/{anchor(p)}.svg'
        folder = dataset / p["source"]
        folder.mkdir(exist_ok=True)
        (folder / (anchor(p) + ".json")).write_text(json.dumps(record, ensure_ascii=False, indent=1) + "\n")
        cards[key] = dict(title=p["title"], version=p["version"], page=page_url, paper_badge=record.get("paper_badge"),
                          projects=[{k: pr[k] for k in ("name", "label", "badge", "report", "evidence") if k in pr} for pr in projects])
        for author in dict.fromkeys(p.get("authors", [])):
            if author.strip():
                names.setdefault(author, []).append(key)
    (dataset / "authors.json").write_text(json.dumps(dict(schema=1, authors=names, papers=cards), ensure_ascii=False, separators=(",", ":")))
    today = datetime.strptime(built[:10], "%Y-%m-%d").date()
    dates = [(today - timedelta(days=i)).isoformat() for i in reversed(range(14))]
    daily = Counter()
    for repo, result in results.items():
        times = {h.get("checked_at") for h in history.get(repo, [])} | {result.get("checked_at")}
        daily.update(t[:10] for t in times if t)
    statuses = Counter(results[r]["status"] for r in seen)
    incomplete = {}
    for key in sorted(seen, key=lambda key: (results[key]["repo"].lower(), key)):
        if results[key]["status"] == "error":
            incomplete.setdefault(coverage.incomplete_reason(results[key]), []).append(key)
    latest = {}
    for key in sorted(seen, key=lambda k: (results[k]["checked_at"], k)):
        latest[results[key]["repo"].lower()] = results[key]["status"]
    trend = {day: daily[day] for day in dates}
    comparisons = {repo: c for repo in sorted(seen) if (c := coverage.comparison(results[repo], history.get(repo)))}
    cumulative = {d: sum(n for day, n in first_checks.items() if day <= d) for d in dates}
    stats = dict(schema=1, generated=built, clean=counts["clean"], candidate=counts["candidate_records"],
                 review=counts["review_records"], comparisons=comparisons, current_papers_by_first_check=cumulative, papers=len(entries), checked=counts["checked"], with_gaps=counts["gaps"],
                 checked_after_explicit_links=len(checked_ids), distinct_receipts=len(receipts), paper_outcomes=paper_outcomes,
                 unlocated=counts["unlocated"], sources=sources, repositories=len(latest), projects=len(seen),
                 repository_statuses=Counter(latest.values()), project_statuses=statuses, incomplete_project_reasons={reason: len(keys) for reason, keys in incomplete.items()},
                 archive_versions=sum(bool(rows) for rows in archives.values()), repository_checks_by_day=trend)
    past = leancheck.load("data/coverage-history.json")
    history_rows = {d: past[d] for d in dates[:-1] if d in past}
    history_rows[dates[-1]] = dict(listed=len(entries), checked=counts["checked"], clean=counts["clean"],
                                   revision=os.environ.get("PAPERLANE_DATA_REVISION"))
    stats["coverage_by_day"] = history_rows
    table = "".join(f'<tr><th scope="row">{day[5:]}{" · now" if day == dates[-1] else ""}</th>'
                    f'<td>{row["listed"]:,}</td><td>{row["checked"]:,}</td><td>{row["clean"]:,}</td></tr>'
                    for day, row in reversed(history_rows.items()))
    (dataset / "stats.json").write_text(json.dumps(stats, indent=2) + "\n")
    archive_links = "".join(f'<a download href="lean/v1/snapshots/{esc(f.name)}">{esc(f.stem)} (ZIP)</a>'
                            for f in sorted((dataset / "snapshots").glob("*.zip"), reverse=True))
    peak = max(1, *trend.values())
    columns = "".join(f'<div><b>{n}</b><i style="height:{n*120/peak:.1f}px"></i><time datetime="{day}">{day[-2:]}</time></div>' for day,n in trend.items())
    bars = "".join(f'<div><strong>{esc(label)}</strong><span>{g["listed"]:,} discovered · {g["checked"]:,} checked ({g["checked"]/g["listed"]:.1%}) · {g["clean"]:,} with a clean build</span><progress value="{g["checked"]}" max="{g["listed"]}"></progress></div>'
                   for source,label in (("arxiv","arXiv"),("hexagon","Hexagon")) if (g := sources.get(source)))
    rows = "".join(f'<div><dt>{esc(simple_status(state))}</dt><dd>{statuses[state]:,}</dd></div>' for state in leancheck.STATUSES)
    outcome_labels = ("Clean build", "Build with gaps", "Build failed", "Timed out", "Incomplete")
    outcome_rows = "".join(f"<div><dt>{label}</dt><dd>{n:,}</dd></div>"
                           for label, n in zip(outcome_labels, paper_outcomes.values()))
    body = f"""<div class="wrap insights"><header class="issue-head"><p class="kicker mono">Updated {esc(built)}</p><h1>Build <em>coverage.</em></h1>
<p class="lede small">Of {len(entries):,} paper records discovered by Paperlane, <strong>{counts['checked']:,}</strong> have a check and <strong>{counts['clean']:,}</strong> have at least one clean build.</p></header>
<p>We catalogue papers that mention Lean or have evidence of a Lean project. Each source ID counts once, even when several versions exist.</p>
<section class="source-bars">{bars}</section>
<p>Grouping checked records by explicit arXiv links leaves <strong>{len(checked_ids):,}</strong> records. Other duplicates may remain. The checks refer to <strong>{len(receipts):,}</strong> distinct build receipts. Several papers can share a build, and one paper can have several builds.</p>
<h2>Outcomes for {counts['checked']:,} checked records</h2>
<dl class="status-counts">{outcome_rows}</dl>
<p>Each record counts once, in the first applicable group above. For example, a clean build takes precedence over a timeout on another linked project. A clean build means the project compiled without detected proof gaps. It does not verify the entire paper.</p>
<p>Across all linked projects, {counts['gaps']:,} records have a build with gaps, including records that also have a clean build.</p>
<p><a href="reproducibility.html">What happened when we rebuilt the code? Read the December study →</a></p>
<h2>Awaiting a first check</h2>
<dl class="status-counts"><div><dt>Candidate project located</dt><dd>{counts['candidate_records']:,}</dd></div>
<div><dt>Link or source needs review</dt><dd>{counts['review_records']:,}</dd></div>
<div><dt>Code still to locate</dt><dd>{counts['unlocated']:,}</dd></div></dl>
<h2>Coverage over time</h2>
<p>Each row counts paper records in that day’s catalogue, using the current matching rules. Earlier rows use the last stored revision of each UTC day. The latest row updates with this site.</p>
<table class="coverage-history"><thead><tr><th scope="col">UTC</th><th scope="col">Discovered</th><th scope="col">Checked</th><th scope="col">Clean</th></tr></thead><tbody>{table}</tbody></table>
<h2>Daily repository checks</h2><p class="mono">{dates[0]} to {dates[-1]} · UTC · includes rechecks</p>
<div class="check-trend mono">{columns}</div>
<h2>{len(seen):,} projects in {stats["repositories"]:,} repositories</h2><dl class="status-counts">{rows}</dl>
<p>A shared repository can contain independent projects. Each pinned directory and revision has its own result. The chart includes historical repository checks, including projects no longer linked. We track {stats['archive_versions']:,} source archive versions separately.</p>
{incomplete_panel(incomplete, results)}
{comparison_panel(comparisons)}
<h2>Download the research dataset</h2>
<p>One row per paper and matched repository. Includes toolchains, proof gaps and links to build receipts. Source archives are separate.</p>
<p><a download href="lean/v1/builds.zip">All formats and checksums (ZIP)</a> · <a download href="lean/v1/builds.csv">CSV</a> · <a download href="lean/v1/builds.json">JSON</a> · <a download href="lean/v1/builds.jsonl">JSON Lines</a></p>
{f'<p>Fixed snapshots · {archive_links}</p>' if archive_links else ""}
<p><a href="lean/v1/stats.json">Statistics JSON</a> · <a href="lean/v1/manifest.json">Dataset manifest</a> · <a href="authors.html">Find an author</a></p></div>"""
    (out / "stats.html").write_text(page("Build coverage · Paperlane", body, "", built, description="Explore Lean build coverage on arXiv and Hexagon and download Paperlane’s open build records, toolchains and receipt links.", base=base, path="stats.html", active="stats", metadata=dataset_metadata(base)))
    body = """<div class="wrap insights"><header class="issue-head"><p class="kicker mono">Author dashboard</p>
<h1>Find your <em>papers.</em></h1><p class="lede small">Search by an author's published name to find reports and copy README badges.</p></header>
<label class="catalog-search"><span class="sr">Author name</span><input id="author-q" type="search" placeholder="Search by name" autocomplete="off"></label>
<p id="author-count" role="status" class="mono">Loading names…</p><div id="author-list"></div>
<p class="mono">Names come from paper metadata. Different people may share a name, and spelling variants appear separately.</p>
<noscript><a href="lean/v1/authors.json">Download the author index</a></noscript></div>"""
    (out / "authors.html").write_text(page("Author dashboard · Paperlane", body, "", built, description="Find an author’s Lean projects and paper checks on arXiv and Hexagon. Get reports and README badges.", base=base, path="authors.html", active="authors"))


def build(days, out, base, built_dt=None, goatcounter=None, lean=None, licences=None, history=None, hex_data=None, discovered=(), source_builds=None, requested=None):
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
    requested = requested or {}
    discovered = list(discovered) + paper_requests.days(requested)
    arxiv_days = sorted(days + leancheck.registered() + [d for d in discovered if d["source"] == "arxiv"], key=lambda d: d["date"], reverse=True)
    hex_days = sorted(hexagon.days(hex_data or {}) + [d for d in discovered if d["source"] == "hexagon"], key=lambda d: d["date"], reverse=True)
    leancheck.canonicalize(arxiv_days + hex_days, lean)
    lean, history = dict(lean), dict(history or {})
    pinned.attach(arxiv_days + hex_days, lean, history, leancheck.load("data/project-links.json"),
                  lambda name: leancheck.load(Path("data/scoped") / name))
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
    (out / "index.html").write_text(home_html(cards, base, built))
    (out / "checks.html").write_text(catalogue_html(entries, lean, base, built, cards))
    (out / "check.html").write_text(check_html(base, built))
    (out / "check-index.json").write_text(json.dumps(public_check_index(entries, lean, requested), ensure_ascii=False, separators=(",", ":")) + "\n")
    (out / "catalogue-cards.json").write_text(json.dumps(cards, ensure_ascii=False, separators=(",", ":")) + "\n")
    (out / "about.html").write_text(catalogue_about(base, built))
    kept = {catalogue_slug(p) for p, _ in entries}
    reviewed_citations(out, leancheck.load("data/reviewed-citations.json").get("papers", []), kept, base, built)
    paths = lean_site(out, lean, arxiv_days, kept, base, built, licences, history, hex_days)
    paths += artifact_site(out, source_builds, base, built)
    catalogue = {"schema": 1, "generated": built, "papers": {f'{p["source"]}:{p["id"]}': {"source": p["source"], "id": p["id"], "version": p.get("version"), "title": p["title"], "authors": p.get("authors", []), "url": p["links"]["abs"], "page": f"{base}/p/{catalogue_slug(p)}.html", "repos": [{"repo": g["repo"], "linked_version": g.get("linked_version"), "discovery": g.get("discovery"), "discovery_url": g.get("discovery_url"), "related_paper": g.get("related_paper"), "linked_revision": g.get("linked_revision"), "status": project_status(g["repo"], leancheck.linked_result(g, lean), lean, g), "url": f"https://github.com/{g['repo']}"} for g in p["signals"]["github"]], "status": catalogue_status(p, lean), "source_artifact": p.get("source_artifact"), "listed": day["date"]} for p, day in entries}}
    (out / "lean" / "catalogue.json").write_text(json.dumps(catalogue, ensure_ascii=False, indent=1) + "\n")
    write_build_dataset(out, entries, lean, licences, base)
    public_overview(out, entries, lean, history or {}, source_builds, base, built)
    lab_reports(out, base, built)
    from . import reproduction
    study = reproduction.article(reproduction.load())
    (out / "reproducibility.html").write_text(page("Can we rebuild the Lean code behind a paper? · Paperlane",
        study, "", built, "A dated analysis of Lean checks across arXiv and Hexagon.", base, path="reproducibility.html"))
    paths += check_directory(out, cards, base, built)
    paths += ["stats.html", "authors.html", "reproducibility.html", "labs.html"]
    # Keep a small ingestion freshness endpoint for the scheduled deploy check.
    (out / "latest.json").write_text(json.dumps({"date": days[0]["date"] if days else None, "catalogue": f"{base}/lean/catalogue.json"}) + "\n")
    (out / "llms.txt").write_text(f"# Paperlane\n\nIndependent Lean build checks for arXiv and Hexagon papers. A passing build records compilation at a specific commit or source archive. It cannot establish that every paper claim was formalized.\n\n## Look up a paper\n\nUse the source and unversioned identifier together. Replace a slash in legacy arXiv IDs with a hyphen. Compare the returned version and project directory to the intended source. Cite the public report, checked date, exact commit or archive checksum and record_url. Report gaps, partial results and missing evidence explicitly. Never infer that unlocated code failed to compile.\n\n- [Example paper JSON]({base}/lean/v1/hexagon/2612.08245.json)\n- [Example Markdown]({base}/p/hexagon-2612.08245.md)\n- [arXiv reports]({base}/arxiv-checks-1.html)\n- [Hexagon reports]({base}/hexagon-checks-1.html)\n- [Coverage and denominators]({base}/stats.html)\n- [Fixed December study]({base}/reproducibility.html)\n\n## Data\n\n- [Compact repository builds, v1]({base}/lean/v1/manifest.json)\n- [All tracked papers]({base}/lean/catalogue.json)\n- [arXiv checks]({base}/lean/papers.json)\n- [Hexagon checks]({base}/lean/hexagon-papers.json)\n- [Source archive checks]({base}/lean/source-builds.json)\n- [Latest checks RSS]({base}/feed.xml)\n- [Method and submission]({base}/about.html)\n")
    for name in ("today", "archive"):
        (out / f"{name}.html").write_text(redirect_html("checks.html"))
    (out / "mine.html").write_text(redirect_html("checks.html"))
    for name in ("ask", "email"):
        (out / f"{name}.html").write_text(redirect_html("index.html"))
    (out / "paper.html").write_text(redirect_html("check.html"))
    (out / "hexagon.html").write_text(redirect_html("checks.html?source=hexagon"))
    (out / "404.html").write_text(page("Page not found · Paperlane", '<div class="wrap prose"><h1>Page not found</h1><p><a href="' + esc(base) + '/index.html">Search the Lean catalogue</a> or <a href="' + esc(base) + '/about.html#submit">submit a missing project</a>.</p></div>', base + "/", built, base=base, kind="missing", path="404.html"))
    urls = ["", "checks.html", "about.html", *paths, *(row["page"] for row in cards if row["checked_at"])]
    (out / "sitemap.xml").write_text('<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">' + ''.join(f'<url><loc>{esc(base)}/{url}</loc></url>' for url in urls) + '</urlset>\n')
    print(f"Built {len(entries)} Lean-linked or Lean-mentioning papers into {out}")
