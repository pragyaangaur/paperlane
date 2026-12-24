"""Render the stored days as a static site: HTML, Markdown, JSON, RSS and llms.txt."""

import html
import json
import re
import urllib.parse
import shutil
import xml.etree.ElementTree as ET
from email.utils import parsedate_to_datetime
from datetime import date, datetime, timedelta, timezone
from email.utils import format_datetime
from pathlib import Path

from . import artifacts, badge, categories, digest, hexagon, leancheck, licenses, signals

ASSETS = Path(__file__).parent / "assets"
SECTIONS = [
    ("new", "New papers"),
    ("cross", "Cross-lists from other fields"),
    ("replace", "New versions"),
]
KATEX = "https://cdn.jsdelivr.net/npm/katex@0.16.11/dist"
ARXIV_THANKS = "Thank you to arXiv for use of its open access interoperability."

esc = html.escape


def tex_text(text):
    """Escape a title or abstract and set TeX dashes (-- and ---) between words as real dashes, as LaTeX would."""
    text = re.sub(r"(?<=\w)---(?=\w)", "\u2014", text)
    return esc(re.sub(r"(?<=\w)--(?=\w)", "\u2013", text))


def section_of(p):
    t = p.get("announce_type", "new")
    return "replace" if t.startswith("replace") else ("cross" if t == "cross" else "new")


def anchor(p):
    return p["id"].replace("/", "-")


def long_date(d):
    d = date.fromisoformat(d)
    return f"{d:%A} {d.day} {d:%B %Y}"


def lead_cat(p):
    cats = p.get("math_categories") or []
    return cats[0] if cats else p.get("primary_category") or ""


def sort_key(p):
    return (categories.name(lead_cat(p)), p["id"])


def grouped(day):
    groups = {k: [] for k, _ in SECTIONS}
    for p in day["papers"]:
        groups[section_of(p)].append(p)
    return {k: sorted(v, key=sort_key) for k, v in groups.items()}


def paper_url(base, day, p):
    return f"{base}/p/{anchor(p)}.html"


def paper_md_url(base, p):
    return f"{base}/p/{anchor(p)}.md"


def short_link(url):
    return url.split("://", 1)[-1].rstrip("/")


def counts_line(day):
    g = grouped(day)
    return f"{len(g['new'])} new papers, {len(g['cross'])} cross-lists and {len(g['replace'])} new versions"


# Markdown, for agents first


def lean_notes():
    path = Path("data/lean_notes.json")
    return json.loads(path.read_text(encoding="utf-8")) if path.exists() else {}


def signal_notes(p):
    s = p.get("signals") or {}
    notes = []
    checks = {c["repo"]: c for c in s.get("github", [])}
    for url in s.get("code_links", []):
        note = f"code {url}"
        repo = next((r for r in checks if f"github.com/{r}".lower() in url.lower()), None)
        if repo:
            c = checks[repo]
            if c["lean"]:
                note += f" (Lean project: {', '.join(c['lean_paths'])}"
                b = c.get("build")
                if b:
                    note += f"; build: {leancheck.label(b)}"
                    if b.get("commit"):
                        note += f" at commit {b['commit'][:7]}"
                    if b.get("toolchain"):
                        note += f" with {b['toolchain']}"
                    note += f", checked {b['checked_at'][:10]}"
                note += ")"
            elif c["status"] == "missing":
                note += " (repository not found)"
            elif c["lean"] is False:
                note += " (no Lean project)"
        notes.append(note)
    if s.get("mentions_lean") and not s.get("lean_repo"):
        notes.append("abstract mentions Lean")
    if s.get("new_version"):
        notes.append(f"new version v{p.get('version')}")
    return notes


def paper_md(p, base, day, full=True):
    cats = ", ".join(c + (" (primary)" if c == p.get("primary_category") else "") for c in p["categories"])
    lines = [f"### {p['title']}", ""]
    lines.append(f"- arXiv: {p['id']} · {p['links']['abs']} · PDF {p['links']['pdf']}")
    lines.append(f"- Authors: {', '.join(p['authors'])}")
    lines.append(f"- Categories: {cats}")
    notes = signal_notes(p)
    if notes:
        lines.append(f"- Signals: {'; '.join(notes)}")
    if p.get("comments"):
        lines.append(f"- Comments: {p['comments']}")
    if p.get("journal_ref"):
        lines.append(f"- Journal reference: {p['journal_ref']}")
    lines.append(f"- Paperlane: {paper_url(base, day, p)} · Markdown {paper_md_url(base, p)}")
    if full:
        lines += ["", p["abstract"]]
    return "\n".join(lines)


def day_md(day, base, built, papers=None, heading=None):
    g = grouped(day)
    out = [
        f"# {heading or 'Paperlane: new maths papers'}, {long_date(day['date'])}",
        "",
        f"Announced by arXiv on {day['date']}. {counts_line(day)}. Fetched {day['fetched_at']}, built {built}.",
        "",
        "Titles, authors and abstracts come from arXiv. Read the full text on arXiv. Signals are checked by code: "
        "code links found in the abstract or comments, whether a linked GitHub repository contains a Lean project "
        "(a lakefile or lean-toolchain file) and whether `lake build` passes on it, and whether the entry is a new version of an older paper. "
        "Paperlane does not rank papers or authors.",
    ]
    if day.get("source") == "api-window":
        out += ["", "This day was backfilled from submission times, so it approximates the announcement and has no new versions."]
    for key, title in SECTIONS:
        items = [p for p in g[key] if papers is None or p in papers]
        if not items:
            continue
        out += ["", f"## {title} ({len(items)})"]
        for p in items:
            out += ["", paper_md(p, base, day)]
    out.append("")
    return "\n".join(out)


def titles_md(day, base, built):
    out = [
        f"# Paperlane titles index, {long_date(day['date'])}",
        "",
        f"One line per paper announced by arXiv on {day['date']} ({counts_line(day)}). Built {built}.",
        f"Abstracts for one subfield are at {base}/latest/<category>.md, for example {base}/latest/math.CO.md, "
        f"the whole day with abstracts is at {base}/latest.md, and one paper is at {base}/p/<id>.md, "
        f"for example {base}/p/{day['papers'][0]['id'].replace('/', '-')}.md (old ids such as math/0601001 use a hyphen).",
        "",
        "Format: arXiv id | categories, primary first | signals | title | authors",
    ]
    g = grouped(day)
    for key, title in SECTIONS:
        if not g[key]:
            continue
        out += ["", f"## {title} ({len(g[key])})", ""]
        for p in g[key]:
            authors = ", ".join(p["authors"][:4]) + (" et al." if len(p["authors"]) > 4 else "")
            cats = " ".join([p["primary_category"]] + [c for c in p["categories"] if c != p["primary_category"]])
            notes = "; ".join(signal_notes(p)) or "-"
            out.append(f"- {p['id']} | {cats} | {notes} | {p['title']} | {authors}")
    out.append("")
    return "\n".join(out)


# HTML

REPO = "https://github.com/pragyaangaur/paperlane"
# The fonts live in assets/fonts. The two that every page needs first are preloaded.
FONTS = (
    '<link rel="preload" href="{prefix}assets/fonts/geist-latin.woff2" as="font" type="font/woff2" crossorigin>'
    '<link rel="preload" href="{prefix}assets/fonts/LM-regular.woff2" as="font" type="font/woff2" crossorigin>'
)

# The mark: a written sheet caught in a gust, one line highlighted, the last closed with a tombstone.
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

# Light is the default for everyone. Dark only applies when the reader switched to it, and this runs before paint so it never flashes.
THEME_BOOT = (
    "<script>try{if(localStorage.getItem('paperlane-theme')==='dark')document.documentElement.dataset.theme='dark'}catch(e){}</script>"
)
PAGES_RE = re.compile(r"(\d{1,4})\s*(?:pages|pp\b|page)", re.I)


def pages_of(p):
    m = PAGES_RE.search(p.get("comments") or "")
    return int(m.group(1)) if m else None


def short_date(d):
    d = date.fromisoformat(d)
    return f"{d:%a} {d.day} {d:%b}"


def day_stats(day):
    sig = [p.get("signals") or {} for p in day["papers"]]
    return {
        "papers": len(day["papers"]),
        # Cross-lists are new to maths too. Replacements are new versions of older papers.
        "updated": sum(1 for p in day["papers"] if section_of(p) == "replace"),
        "code": sum(1 for s in sig if s.get("code_links")),
        "lean": sum(1 for s in sig if s.get("lean_repo")),
        "fields": len({c for p in day["papers"] for c in p.get("math_categories") or []}),
    }


def field_counts(day):
    counts = {}
    for p in day["papers"]:
        for c in p.get("math_categories") or []:
            counts[c] = counts.get(c, 0) + 1
    return sorted(counts.items(), key=lambda kv: (-kv[1], kv[0]))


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
{signup_band(kind)}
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


def ask_html(base, built):
    body = f"""<div class="wrap">
  <header class="issue-head"><p class="kicker mono">ask AI</p>
  <h1>Hand the latest papers to <em>your</em> assistant.</h1>
  <p class="lede small">Pick what you want, copy the prompt, and paste it into any assistant that can open web pages.</p></header>
  <section class="ask-builder" id="ask">
    <div class="modes mono" role="tablist">
      <button type="button" role="tab" data-mode="work" aria-selected="true">for my work</button>
      <button type="button" role="tab" data-mode="curious" aria-selected="false">just curious</button>
      <button type="button" role="tab" data-mode="routine" aria-selected="false">every morning</button>
    </div>
    <div id="ask-time" class="time-row" hidden>
      <label for="routine-time" class="mono">run every weekday at</label>
      <div class="time-line"><input id="routine-time" type="time" value="07:30" step="300" aria-label="Time">
      <div class="tz" id="tz"><input type="hidden" id="routine-tz">
        <button type="button" class="tz-btn" aria-haspopup="listbox" aria-expanded="false" aria-label="Timezone"><span class="tz-name"></span><span class="tz-off mono"></span><span class="tz-caret" aria-hidden="true">▾</span></button>
        <div class="tz-pop" hidden>
          <input type="search" class="tz-q" placeholder="Search a city or country" autocomplete="off" spellcheck="false" aria-label="Search timezones">
          <ul class="tz-list" role="listbox" aria-label="Timezones"></ul>
        </div>
      </div></div>
      <p class="hint mono" id="time-hint"></p>
    </div>
    <div id="ask-work"><label for="interests" class="mono">what do you work on?</label>
    <input id="interests" class="interest-input" type="text" placeholder="extremal graph theory, polyominoes" autocomplete="off" data-interests></div>
    <pre class="terminal" id="prompt" data-base="{esc(base)}"></pre>
    <div class="ask-actions">
      <button id="copy-prompt" type="button" class="btn primary">Copy prompt</button>
      <p class="mono hint" id="ask-note">Nothing you type here leaves your browser.</p>
    </div>
  </section>
</div>"""
    return page("Ask your AI · Paperlane", body, "", built, "Hand today's new maths papers to your own AI assistant with one prompt.", base, "ask-page", "ask", "ask.html")


SIGNUP = {"kit": None}


def signup_form(where):
    """A plain HTML form that subscribes to a Kit form, or nothing when the build has no Kit form id."""
    form = SIGNUP["kit"]
    if not form:
        return ""
    return f"""<form class="signup" action="https://app.kit.com/forms/{form}/subscriptions" method="post" data-signup="{where}">
    <label class="finder-box"><span class="sr">Your email address</span><input type="email" name="email_address" required placeholder="you@university.edu" autocomplete="email"></label>
    <button type="submit" class="btn primary">Get it by email</button>
  </form>"""


def signup_band(kind):
    """A small sign-up strip above the footer of every page except the email page, which has its own form."""
    if not SIGNUP["kit"] or kind in ("email-page", "notfound"):
        return ""
    return f"""<aside class="signup-band" aria-label="Get Paperlane by email">
  <div class="wrap">
    <p class="kicker mono">every weekday morning</p>
    <p class="band-line">New maths papers and the Lean results, in one short email.</p>
    {signup_form("band-" + kind)}
  </div>
</aside>"""


def email_link(prefix, text="get it by email"):
    return f'<a href="{prefix}email.html">{text}</a>' if SIGNUP["kit"] else ""


def email_html(day, number, base, built):
    subject, body = digest.markdown(day, number, base)
    form = signup_form("email-page") or '<p class="mono hint">Email sign-up opens soon.</p>'
    page_body = f"""<div class="wrap">
  <header class="issue-head"><p class="kicker mono">by email</p>
  <h1>Every issue in your inbox, <em>one short email</em>.</h1>
  <p class="lede small">One email each weekday morning after arXiv's announcement. It gives the night's numbers, the papers whose Lean proofs compile and the busiest fields, with a link into the issue. It has no abstracts and takes ten seconds to read. You can leave with one click at the bottom of any email.</p></header>
  {form}
  <section class="mail-sample" aria-label="Sample email">
    <p class="kicker mono">today's email</p>
    <div class="mail">
      <p class="mail-subject"><span class="mono">Subject</span> {esc(subject)}</p>
      <div class="mail-body mail-html">{digest.html_email(day, number, base)}</div>
    </div>
  </section>
</div>"""
    return page("Paperlane by email", page_body, "", built, "Get each Paperlane issue as one short email every weekday morning.", base, "email-page", "email", "email.html")


def linkify(text):
    """Escape text and turn the URLs in it into links."""
    out, last = [], 0
    for m in signals.URL_RE.finditer(text):
        url = signals._trim(m.group(0))
        href = url if url.lower().startswith("http") else "https://" + url
        out += [esc(text[last : m.start()]), f'<a href="{esc(href)}" target="_blank" rel="nofollow noopener">{esc(url)}</a>']
        last = m.start() + len(url)
    return "".join(out) + esc(text[last:])


def authors_text(authors, limit=6):
    if len(authors) <= 2:
        return " and ".join(authors)
    shown = authors[:limit]
    rest = len(authors) - len(shown)
    if rest:
        return ", ".join(shown) + f" and {rest} more"
    return ", ".join(shown[:-1]) + " and " + shown[-1]


def tags(p):
    """One quiet line of metadata: main field, origin, signals, length."""
    s = p.get("signals") or {}
    out = [f'<span class="t-field" title="{esc(categories.name(c))}">{esc(c)}</span>' for c in (p.get("math_categories") or [])[:1]]
    if section_of(p) == "cross":
        out.append(f'<span title="Cross-listed from another field">via {esc(p["primary_category"])}</span>')
    if s.get("new_version"):
        out.append(f'<span class="t-rev" title="A revised version of an older paper">v{p.get("version")}</span>')
    if s.get("code_links"):
        out.append('<span class="t-code" title="Links to code">code</span>')
    b = leancheck.build_of(p)
    if b and b["status"] in ("builds", "sorry"):
        title = "The linked Lean project " + leancheck.label(b)
        out.append(f'<span class="t-lean" title="{esc(title)}">∎ lean {esc(leancheck.label(b, short=True))}</span>')
    elif b and b["status"] in ("fails", "timeout"):
        out.append(f'<span class="t-lean soft" title="A linked repository contains a Lean project, but it {esc(leancheck.label(b))}">∎ lean {esc(leancheck.label(b, short=True))}</span>')
    elif s.get("lean_repo"):
        out.append('<span class="t-lean" title="A linked repository contains a Lean project">∎ lean</span>')
    elif s.get("mentions_lean"):
        out.append('<span class="t-lean soft" title="Mentions a Lean formalisation, no repository found">□ lean</span>')
    n = pages_of(p)
    if n:
        out.append(f'<span class="t-pp">{n} pp</span>')
    return '<span class="sep"> · </span>'.join(out)


def details_html(p, prefix=""):
    s = p.get("signals") or {}
    rows = []
    checks = {c["repo"].lower(): c for c in s.get("github", [])}
    for url in s.get("code_links", []):
        note = ""
        for repo, c in checks.items():
            if f"github.com/{repo}" in url.lower():
                if c["lean"]:
                    note = f' <span class="ok">∎ Lean project ({esc(", ".join(c["lean_paths"][:2]))})</span>'
                    b = c.get("build")
                    if b:
                        at = f" at {b['commit'][:7]}" if b.get("commit") else ""
                        cls = "ok" if b["status"] in ("builds", "sorry") else "warn"
                        note += f' <span class="{cls}">{esc(leancheck.label(b))}{esc(at)}, checked {esc(b["checked_at"][:10])}</span>'
                        note += f' <a class="mono build-link" href="{prefix}lean/{esc(c["repo"])}.html">build details</a>'
                elif c["status"] == "missing":
                    note = ' <span class="warn">repository not found</span>'
        rows.append(("code", f'<a href="{esc(url)}" target="_blank" rel="nofollow noopener">{esc(short_link(url))}</a>{note}'))
    if p.get("comments"):
        rows.append(("comments", linkify(p["comments"])))
    if p.get("journal_ref"):
        rows.append(("journal", esc(p["journal_ref"])))
    fields = ", ".join(f"{categories.name(c)}" for c in p.get("math_categories") or [])
    if fields:
        rows.append(("fields", esc(fields)))
    return "".join(f'<div><dt class="mono">{k}</dt><dd>{v}</dd></div>' for k, v in rows)


def actions_html(p, prefix, pid):
    return f"""<div class="actions mono">
      <button type="button" class="act" data-act="md" data-md="{prefix}p/{pid}.md" aria-expanded="false">markdown</button>
      <a class="act" href="{p['links']['pdf']}" target="_blank" rel="noopener">pdf ↗</a>
      <a class="act" href="{prefix}p/{pid}.html">page</a>
      <button type="button" class="act" data-act="share" data-share="paper" data-url="{prefix}p/{pid}.html" data-title="{esc(p['title'])}">share</button>
      <a class="pid" href="{p['links']['abs']}" target="_blank" rel="noopener" title="Open on arXiv">arXiv:{esc(p['id'])} ↗</a>
    </div>
    <div class="md-panel" hidden></div>"""


def paper_html(p, day, prefix="", order=0):
    s = p.get("signals") or {}
    pid = anchor(p)
    attrs = [
        f'id="{pid}"',
        f'data-cats="{" ".join(p.get("math_categories") or [])}"',
        f'data-kind="{section_of(p)}"',
        f'data-order="{order}"',
    ]
    if s.get("code_links"):
        attrs.append('data-code="1"')
    if s.get("lean_repo") or s.get("mentions_lean"):
        attrs.append('data-lean="1"')
    n = pages_of(p)
    if n:
        attrs.append(f'data-pages="{n}"')
    return f"""<article class="paper" {' '.join(attrs)}>
  <button type="button" class="head" aria-expanded="false">
    <span class="num mono" aria-hidden="true"></span>
    <span class="title">{tex_text(p['title'])}</span>
    <span class="authors">{esc(authors_text(p['authors']))}</span>
    <span class="tags mono" data-fields="{esc(' '.join(categories.name(c) for c in p.get('math_categories') or []))}">{tags(p)}</span>
    <span class="why mono" hidden></span>
  </button>
  <div class="body">
    <p class="abstract">{tex_text(p['abstract'])}</p>
    <dl class="facts">{details_html(p, prefix)}</dl>
    {actions_html(p, prefix, pid)}
  </div>
</article>"""


def toolbar_html(day):
    g = grouped(day)
    st = day_stats(day)
    lean_any = sum(1 for p in day["papers"] if (p.get("signals") or {}).get("lean_repo") or (p.get("signals") or {}).get("mentions_lean"))
    subs = "".join(
        f'<label class="opt"><input type="checkbox" name="cat" value="{c}"><span>{esc(categories.name(c))}</span><i class="leader"></i><em class="mono">{n}</em></label>'
        for c, n in field_counts(day)
    )
    kinds = "".join(
        f'<label class="opt"><input type="checkbox" name="kind" value="{k}" checked><span>{t}</span><i class="leader"></i><em class="mono">{len(g[k])}</em></label>'
        for k, t in [("cross", "Cross-lists from other subjects"), ("replace", "Revised papers")]
        if g[k]
    )
    return f"""<div class="toolbar" id="filters">
  <div class="row1">
    <label class="search"><span class="mono prompt" aria-hidden="true">/</span><span class="sr">Search these papers</span><input type="search" id="f-q" placeholder="Search, or describe what you work on" autocomplete="off"></label>
    <div class="pop">
      <button type="button" class="chip" id="f-fields" aria-expanded="false" aria-controls="f-panel">Fields<span id="f-fields-n" class="mono"></span></button>
      <div class="panel" id="f-panel" hidden>
        <input type="search" id="f-sub" class="mini" placeholder="Find a field" autocomplete="off">
        <div class="sub-list">{subs}</div>
        {f'<p class="panel-label mono">also show</p>{kinds}' if kinds else ''}
        <div class="panel-foot"><button type="button" class="link mono" id="f-none">clear fields</button><button type="button" class="btn small primary" id="f-done">Done</button></div>
      </div>
    </div>
    <button type="button" class="chip" id="f-code" aria-pressed="false">Code <em class="mono">{st['code']}</em></button>
    <button type="button" class="chip lean" id="f-lean" aria-pressed="false">Lean <em class="mono">{lean_any}</em></button>
  </div>
</div>
<div class="results mono"><span id="f-count" aria-live="polite"></span><span id="f-pills"></span><button type="button" class="link" data-clear hidden>clear</button>
  <label class="sort"><span class="sr">Order</span><select id="f-sort"><option value="field">by field</option><option value="newest">newest</option><option value="short">shortest</option></select></label></div>"""


def day_html(day, base, built, prefix, number, newer=None, older=None, is_latest=False):
    st = day_stats(day)
    groups, order = {}, 0
    revised = []
    for p in sorted(day["papers"], key=lambda p: p["id"]):
        if section_of(p) == "replace":
            revised.append(p)
        else:
            groups.setdefault(lead_cat(p) or "other", []).append(p)
    sections = []
    for cat, _ in sorted(groups.items(), key=lambda kv: (-len(kv[1]), categories.name(kv[0]))):
        rows = []
        for p in groups[cat]:
            rows.append(paper_html(p, day, prefix, order))
            order += 1
        sections.append(
            f'<section class="group" id="g-{cat}" data-field="{cat}"><h2><span>{esc(categories.name(cat))}</span><i class="leader"></i><span class="n mono">{len(groups[cat])}</span></h2>\n'
            + "\n".join(rows) + '\n<button type="button" class="more mono" hidden></button>\n</section>'
        )
    if revised:
        rows = []
        for p in revised:
            rows.append(paper_html(p, day, prefix, order))
            order += 1
        sections.append(
            f'<section class="group" id="g-revised" data-field="_rev"><h2><span>Revised papers</span><i class="leader"></i><span class="n mono">{len(revised)}</span></h2>\n'
            + "\n".join(rows) + '\n<button type="button" class="more mono" hidden></button>\n</section>'
        )
    rebuilt = ""
    if day.get("source") == "api-window":
        rebuilt = ' · <span class="rebuilt" title="Rebuilt from submission times, so it may differ slightly from the announcement and has no revised papers.">rebuilt</span>'
    nav = []
    if older:
        nav.append(f'<a href="{prefix}days/{older}.html">← {short_date(older)}</a>')
    nav.append(f'<a href="{prefix}archive.html">archive</a>')
    if newer:
        nav.append(f'<a href="{prefix}days/{newer}.html">{short_date(newer)} →</a>')
    d = date.fromisoformat(day["date"])
    body = f"""<div class="wrap">
  <header class="issue-head">
    <p class="kicker mono">no. {number} · {'latest issue' if is_latest else 'from the archive'}{rebuilt}<span class="day-nav">{' '.join(nav)}</span></p>
    <h1>{d:%A}, <em>{d.day} {d:%B %Y}</em></h1>
    <p class="stats mono">{st['papers']} papers in {st['fields']} fields <button type="button" class="link mono share-btn" data-share="issue" data-url="{prefix}days/{day['date']}.html" data-title="New maths papers on arXiv, {d.day} {d:%B %Y} · Paperlane">share this issue</button></p>
  </header>
  {toolbar_html(day)}
  <p class="empty" id="f-empty" hidden>Nothing matches. <button type="button" class="link" data-clear>Clear the filters</button></p>
  <p class="empty" id="f-lookup" hidden></p>
  <div id="list">
  {''.join(sections)}
  </div>
  <section class="group flat" id="flat" hidden></section>
  <button type="button" class="more mono" id="flat-more" hidden></button>
  {f'<p class="issue-mail mono">{email_link(prefix, "Get each issue by email →")}</p>' if SIGNUP["kit"] else ""}
</div>"""
    title = f"{d:%A} {d.day} {d:%B %Y} · Paperlane"
    return page(title, body, prefix, built, f"{st['papers'] - st['updated']} new and {st['updated']} updated maths papers from {long_date(day['date'])}, with code and Lean tags.", base, "day", "today" if is_latest else "archive", "today.html" if is_latest else f"days/{day['date']}.html")


CURIOUS_PROMPT = (
    "Read {base}/latest-titles.md, the list of new maths papers from the latest Paperlane issue. "
    "Pick the two results a curious person with no maths degree would find most surprising, read their abstracts in "
    "{base}/latest.md, and explain each one in plain words with an everyday example."
)


# Things a newcomer might type. The home page offers the ones that match something in the issue.
TRY_WORDS = [
    ("prime numbers", r"\bprimes?\b"), ("knots", r"\bknots?\b"), ("black holes", r"\bblack holes?\b"),
    ("random walks", r"\brandom walks?\b"), ("games", r"\bgames?\b"), ("infinity", r"\binfinit"),
    ("symmetry", r"\bsymmetr"), ("chaos", r"\bchao"), ("fluids", r"\bfluids?\b"), ("neural networks", r"\bneural network"),
    ("quantum", r"\bquantum\b"), ("shapes", r"\bshapes?\b"), ("graphs", r"\bgraphs?\b"),
]


def try_words(day, limit=6):
    text = [(p["title"] + " " + p["abstract"]).lower() for p in day["papers"]]
    found = [w for w, pat in TRY_WORDS if sum(1 for t in text if re.search(pat, t)) >= 2]
    return found[:limit]


def home_html(day, number, base, built, age):
    st = day_stats(day)
    d = date.fromisoformat(day["date"])
    # Same wording as freshWording in app.js, by the number of days since the issue came out.
    when = "last night" if age <= 0 else "yesterday" if age == 1 else f"on {d:%A}"
    # The page is built once per issue, so the browser rechecks the wording against the reader's own date.
    when_html = f'<span data-when="{day["date"]}">{when}</span>'
    fresh = st["papers"] - st["updated"]
    plus = f", plus {st['updated']} updated" if st["updated"] else ""
    words = try_words(day)
    chips = "".join(f'<button type="button" data-try="{esc(w)}">{esc(w)}</button>' for w in words)
    curious = esc(CURIOUS_PROMPT.format(base=base))
    body = f"""<section class="hero wrap">
  <a class="live" href="today.html"><span class="pulse" aria-hidden="true"></span><span class="mono">issue no. {number} · {d:%a} {d.day} {d:%b}</span></a>
  <h1>{fresh} new maths papers came out {when_html}{plus}.<br><em>What are you curious about?</em></h1>
  <div class="finder" id="finder">
    <label class="finder-box"><span class="sr">Find papers in this issue</span>
      <input id="finder-q" type="search" placeholder="Type a topic or a word" autocomplete="off" spellcheck="false" enterkeyhint="search"></label>
    {f'<p class="tries mono"><span>try</span>{chips}</p>' if chips else ''}
    <ol class="finds" id="finds" aria-live="polite"></ol>
    <p class="finds-foot mono" id="finds-foot" hidden><a id="finds-all" href="today.html"></a><a id="finds-ai" href="ask.html"></a></p>
  </div>
  <p class="browse mono"><a href="today.html">or browse all {st['papers']} papers →</a>{email_link("", "or get it by email →")}</p>
</section>

<section class="hook wrap">
  <p class="kicker mono">no maths degree needed</p>
  <h2>Let your AI <em>explain them</em>.</h2>
  <p>The assistant you already use can read the whole issue in seconds. Paste this in and hear what mathematicians found {when_html}, in plain words.</p>
  <pre class="terminal prompt-box" id="curious-prompt">{curious}</pre>
  <p class="hook-actions"><button type="button" class="btn primary" data-copy-from="#curious-prompt">Copy prompt</button><a class="mono" href="ask.html">more prompts →</a></p>
</section>"""
    return page("Paperlane · New maths papers, every morning", body, "", built,
                "Every night's new mathematics papers in one short issue that you can search in seconds and your AI assistant can read for you.", base, "home", "home")


def archive_html(days, numbers, built, base):
    rows = []
    for d in days:
        st = day_stats(d)
        dd = date.fromisoformat(d["date"])
        rows.append(
            f'<li><a href="days/{d["date"]}.html"><span class="mono no">no. {numbers[d["date"]]}</span>'
            f'<span class="d">{dd:%A}, <em>{dd.day} {dd:%B %Y}</em></span><i class="leader"></i>'
            f'<span class="mono c">{st["papers"]} papers{f" · {st['lean']} with Lean" if st["lean"] else ""}</span></a></li>'
        )
    body = f"""<div class="wrap">
  <header class="issue-head"><p class="kicker mono">archive</p><h1>Three weeks of <em>issues</em></h1>
  <p class="lede small">Only the last three weeks of issues stay online, so older issues and their paper pages are removed. To open any paper, including an older one, paste its arXiv link or id into the box at the top.</p></header>
  <ol class="toc archive-toc">{''.join(rows)}</ol>
</div>"""
    return page("Archive · Paperlane", body, "", built, "The last three weeks of Paperlane, one issue per weekday.", base, "archive", "archive", "archive.html")


def mine_html(base, built):
    boxes = "".join(f'<label class="mine-cat"><input type="checkbox" name="mine-cat" value="{c}"><span>{esc(n)}</span> <span class="mono faint">{c}</span></label>'
                    for c, n in sorted(categories.MATH.items(), key=lambda x: x[1]))
    body = f"""<div class="wrap">
  <header class="issue-head"><p class="kicker mono">your digest</p>
  <h1>Only the papers <em>you</em> care about.</h1>
  <p class="lede small">Pick your fields, and add authors or topics if you like. Paperlane keeps your choice on this device and shows the matching papers from the newest issue each time you come back.</p></header>
  <section class="mine-form">
    <details class="mine-fields" open><summary class="mono">fields <span id="mine-count"></span></summary><div class="mine-cats">{boxes}</div></details>
    <label for="mine-authors" class="mono">authors (optional, comma separated)</label>
    <input id="mine-authors" class="interest-input" type="text" placeholder="Tao, Green" autocomplete="off" spellcheck="false">
    <label for="mine-topics" class="mono">topics (optional, comma separated)</label>
    <input id="mine-topics" class="interest-input" type="text" placeholder="random graphs, polyominoes" autocomplete="off" data-interests>
  </section>
  <p class="stats mono" id="mine-stats"></p>
  <ol class="mine-list" id="mine-list"></ol>
  <section class="mine-keep prose">
    <h2>Keep it</h2>
    <p>Bookmark <a id="mine-link" href="mine.html">this link</a>, which holds your choices, or <button type="button" class="link" id="mine-copy">copy it</button> to use on another device. For a feed reader, each field has its own RSS feed: <span id="mine-feeds" class="mono">pick a field first</span>.</p>
  </section>
</div>"""
    return page("Your digest · Paperlane", body, "", built, "Only the new arXiv maths papers in your fields, by your authors or on your topics.", base, "mine-page", "mine", "mine.html")


def lookup_html(built, base):
    body = """<div class="wrap">
  <article class="first-page" id="lk-page">
    <p class="kicker mono" id="lk-eyebrow">open a paper</p>
    <h1 id="lk-title">Open any paper</h1>
    <p class="lede small" id="lk-status">Paste an arXiv link or id into the box at the top, for example 2610.30655.</p>
    <div id="lk-result"></div>
  </article>
</div>"""
    return page("Open a paper · Paperlane", body, "", built, "Open any arXiv paper on Paperlane by its link or id.", base, "lookup-page", "", "paper.html")


def notfound_html(base, built):
    # GitHub Pages serves this file for any missing path, so every link in it is absolute.
    body = """<div class="wrap lost">
  <section class="lost-copy">
    <p class="lost-code" aria-hidden="true">404</p>
    <h1>This page is <em>still under review</em>.</h1>
    <p class="lede">We sent it to a journal in 2019. Reviewer 2 asked for three more experiments and a citation to their own thesis, and nobody has seen the page since.</p>
    <p class="hook-actions"><a class="btn primary" href="{0}/today.html" data-fly>Read today's issue</a><a class="mono" href="{0}/archive.html">open the archive →</a></p>
  </section>
  <div class="lost-side">
    <svg class="lost-art" viewBox="0 22 360 270" role="img" aria-label="A stack of manuscripts stamped rejected, locked behind a paywall">
      <g class="la-wind"><path d="M8 118c18 4 34 1 52-6"/><path d="M2 160c20 2 37-3 49-15 13-13 10-32-5-33-16-1-20 21-7 34 15 15 40 15 61 4"/><path d="M14 206c19 4 35-1 52-8"/></g>
      <g class="la-float">
        <g transform="rotate(-9 230 150)"><path class="la-back" d="M128 46h178l34 34v196H128z"/></g>
        <g transform="rotate(4 230 150)"><path class="la-back" d="M124 40h178l34 34v196H124z"/></g>
        <g transform="rotate(-2 230 150)">
          <path class="la-sheet" d="M120 32h180l36 36v200H120z"/><path class="la-fold" d="M300 32v36h36"/>
          <path class="la-hl" d="M144 96h120"/>
          <g class="la-ink"><path d="M144 66h96"/><path d="M144 96h132"/><path d="M144 120h160"/><path d="M144 140h150"/><path d="M144 160h164"/><path d="M144 180h120"/><path d="M144 210h158"/><path d="M144 230h96"/></g>
          <rect class="la-qed" x="246" y="224" width="9" height="9"/>
          <g class="la-stamp" transform="rotate(-16 230 150)">
            <rect x="148" y="122" width="164" height="54" rx="6"/><rect x="154" y="128" width="152" height="42" rx="4"/>
            <text x="230" y="158" text-anchor="middle">REJECTED</text>
            <text class="la-small" x="230" y="190" text-anchor="middle">REVIEWER 2</text>
          </g>
        </g>
        <g class="la-lock" transform="translate(300 214) rotate(10)">
          <path class="la-shackle" d="M14 18v-8a12 12 0 0 1 24 0v8"/><rect x="6" y="18" width="40" height="32" rx="5"/>
          <text x="26" y="40" text-anchor="middle">PAY</text>
        </g>
      </g>
    </svg>
  <aside class="verdict mono" aria-label="A rejection letter">
    <p class="v-head">Decision on manuscript PL-404</p>
    <p>Dear author,</p>
    <p>Thank you for submitting this page. After fourteen months, two reviewers recommend rejection. Reviewer 1 could not find it. Reviewer 2 found it but felt it should have been a different page.</p>
    <p>Your article processing charge of USD 4,000 is not refundable. The page will now sit behind a paywall at USD 39.95 for 24 hours of access.</p>
    <p class="v-sign">The Editors</p>
  </aside>
  </div>
  <p class="lost-note">Paperlane works the other way. Every new maths paper is here the morning after it appears on arXiv, free to read, with nobody standing in between.</p>
</div>""".format(esc(base))
    return page("Under review · Paperlane", body, base + "/", built, "This page is still under review. Every new maths paper is on Paperlane the morning after it appears.", base, "notfound", "", "404.html")


def sitemap(days, base, extra=()):
    urls = ["", "today.html", "archive.html", "about.html", "ask.html", "mine.html"] + (["email.html"] if SIGNUP["kit"] else []) + list(extra)
    urls += [f"days/{d['date']}.html" for d in days]
    urls += sorted({f"p/{anchor(p)}.html" for d in days for p in d["papers"]})
    rows = "".join(f"<url><loc>{esc(base)}/{u}</loc></url>" for u in urls)
    return f'<?xml version="1.0" encoding="UTF-8"?>\n<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">{rows}</urlset>\n'


def about_html(days, base, built):
    files = [
        ("llms.txt", "A guide to every file, written for language models"),
        ("latest-titles.md", "One line per paper: id, fields, tags, title, authors"),
        ("latest.md", "The whole day with abstracts"),
        ("latest.json", "The whole day with every field"),
        ("latest/math.CO.md", "One field of the day (swap in any field code)"),
        (f"p/{anchor(days[0]['papers'][0])}.md", "One paper (swap in any arXiv id)"),
        ("feed.xml", "RSS for your feed reader"),
        ("feed/math.CO.xml", "RSS for one field (any field code works, such as math.NT)"),
        ("lean/papers.json", "Every Lean build result, keyed by arXiv id, with the code licence"),
        ("lean/feed.xml", "RSS of the newest Lean build results"),
    ]
    rows = "".join(f'<tr><td class="mono"><a href="{f}">{esc(f)}</a></td><td>{esc(t)}</td></tr>' for f, t in files)
    body = f"""<div class="wrap prose">
  <header class="issue-head"><p class="kicker mono">about</p><h1>Keep up with mathematics <em>in a few minutes</em></h1></header>
  <p class="lede small">Paperlane collects the new mathematics papers every weekday and sets them in one list that you can make your own in seconds. It is free and needs no account.</p>

  <h2>How search works</h2>
  <p>Type a topic or an author's name, and Paperlane ranks the papers with BM25, the standard formula behind most search engines. It reads titles, abstracts and author names, and it counts words in a title twice. A phrase that appears word for word gets a bonus, and British and American spellings match each other. Only papers that match are shown, best first, with the words that matched under each one. This runs in your browser and nothing you type is sent anywhere.</p>
  <p>With no search, papers sit under their main field, largest field first, and the fields you picked move to the top. You can also list them newest first or shortest first. Paperlane never ranks a paper by who wrote it.</p>

  <h2>What Paperlane does for <em>your AI</em></h2>
  <p>One night of mathematics is about 57,000 words of abstracts, the length of a short novel. Paperlane reads it once and hands your assistant an index of about 7,500 words, so the answer is fast and cheap. Some answers also need real work, such as checking every linked repository for a Lean project, and Paperlane does that once for everyone. Only the last three weeks of issues stay online, so you can look back a little and see when a paper was revised. Older issues and their paper pages are removed, and the box on the lookup page still opens any arXiv paper.</p>

  <h2 id="tags">What the tags mean</h2>
  <dl class="glossary">
    <div><dt class="mono t-lean">∎ lean</dt><dd>A linked GitHub repository contains a Lean project file (<code>lean-toolchain</code> or a <code>lakefile</code>). It has not been built yet.</dd></div>
    <div><dt class="mono t-lean">∎ lean builds</dt><dd>Paperlane cloned the repository, installed the Lean version it asks for and ran <code>lake build</code> on a clean machine, and the build passed with no <code>sorry</code>. The paper's page names the commit and the Lean version. This shows the project compiles. The project's page also lists any axioms its theorems use beyond the standard three. It does not show that the Lean statements match the theorems in the paper.</dd></div>
    <div><dt class="mono t-lean">∎ lean 3 sorry</dt><dd>The build passed, but Lean reported declarations proved with <code>sorry</code>, which means some proofs are missing.</dd></div>
    <div><dt class="mono t-lean soft">∎ lean fails</dt><dd>The repository has a Lean project, but <code>lake build</code> failed or ran for more than an hour.</dd></div>
    <div><dt class="mono t-lean soft">□ lean</dt><dd>The paper says it is formalised in Lean, but no Lean repository was found.</dd></div>
    <div><dt class="mono t-code">code</dt><dd>The abstract or comments link to a code host such as GitHub or GitLab.</dd></div>
    <div><dt class="mono t-rev">v2</dt><dd>A revised version of an older paper.</dd></div>
    <div><dt class="mono">via cs.CC</dt><dd>A paper from another subject that its authors also listed under mathematics.</dd></div>
  </dl>
  <p>Every tag comes from a simple check that anyone can repeat, and no language model decides any tag. Paperlane never scores authors.</p>
  <p>Every checked Lean project has its own page with the commit, the Lean version and the papers that link it, and <a href="lean.html">lean builds</a> lists them all. Each page also has a badge that authors can put in their README.</p>

  <h2>When it updates</h2>
  <p>New papers are announced from Sunday to Thursday evening, US Eastern time. Paperlane picks them up at 06:28 UTC the next morning, so a new issue appears from Monday to Friday.</p>

  <h2 id="agents">For agents and tools</h2>
  <p>Everything on Paperlane is also published as plain files. Point your assistant at any of these.</p>
  <div class="table-wrap"><table class="files"><tbody>{rows}</tbody></table></div>

  <h2>Privacy</h2>
  <p>Paperlane counts visits with GoatCounter, which sets no cookies and stores no personal data. It also counts a few anonymous events, such as a prompt being copied or a Markdown file being opened, to learn which features people use. Your fields and interests are kept in your own browser and are never sent anywhere.</p>
  <p>If you sign up for the email, your address is kept by <a href="https://kit.com" target="_blank" rel="noopener">Kit</a>, which sends it. Kit counts opens and clicks, as most email services do. Paperlane never shares your address.</p>

  <h2>Where the data comes from</h2>
  <p>Titles, authors, abstracts and categories come from <a href="https://arxiv.org" target="_blank" rel="noopener">arXiv</a>, and every paper links to arXiv for the full text. Papers that Paperlane has not listed are looked up through Semantic Scholar or OpenAlex. {ARXIV_THANKS}</p>
  <p><a href="hexagon.html">Hexagon works</a> uses Hexagon’s <a href="https://hexagonmath.org/api/v1" target="_blank" rel="noopener">public API</a> for titles, contributor names, dates, categories, paper licences and contributor declarations. The index displays abstracts under reuse-permitting licences and links to Hexagon for the full text. It includes a dedicated Lean results feed.</p>
  <p>Paperlane is open source on <a href="{REPO}" target="_blank" rel="noopener">GitHub</a>, where you can report a problem or ask for a feature.</p>
</div>"""
    return page("About · Paperlane", body, "", built, "How Paperlane search works, what its tags mean and the files it publishes for agents.", base, "about", "about", "about.html")


# Lean build pages and badges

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


HEXAGON_PAGE_SIZE = 100


def hexagon_cards(data, results):
    cards = []
    for p in data.get("papers", []):
        ident = f'{p["id"]}v{p["version"]}'
        checks = [g for g in p.get("signals", {}).get("github", []) if g.get("lean")]
        links = []
        for g in checks:
            repo = g["repo"]
            if repo in results:
                r = results[repo]
                links.append(f'<a href="lean/{esc(repo)}.html">{esc(repo)} · {esc(leancheck.label(r))}</a>')
            else:
                links.append(f'<a href="https://github.com/{esc(repo)}" target="_blank" rel="noopener">{esc(repo)} · Lean check pending</a>')
        if p.get("signals", {}).get("mentions_lean") and not checks:
            links.append("Mentions Lean; no linked Lean project found")
        if p.get("arxiv_id"):
            links.append(f'<a href="https://arxiv.org/abs/{esc(p["arxiv_id"])}" target="_blank" rel="noopener">arXiv link supplied by contributor</a>')
        disclosure = []
        if p.get("authorship_mode"):
            disclosure.append("authorship: " + esc(p["authorship_mode"].replace("-", " ")))
        if p.get("human_understanding"):
            disclosure.append("human understanding: " + esc(p["human_understanding"]))
        for m in p.get("formalizations", []):
            links.append(f'<a href="{esc(m["url"])}" target="_blank" rel="noopener">{esc(m["platform"])} (contributor link)</a>')
        abstract = (f'<details><summary class="mono">Abstract</summary><p class="abstract">{tex_text(p["abstract"])}</p></details>'
                    if p.get("abstract") else "")
        licence = esc(p.get("license") or "licence unavailable")
        if p.get("license_url"):
            licence = f'<a href="{esc(p["license_url"])}" target="_blank" rel="noopener">{licence}</a>'
        cats = " ".join(p.get("categories", []))
        search = " ".join([p["title"], ident, *p.get("authors", []), cats, *[g["repo"] for g in checks], p.get("abstract") or ""])
        content = (f'<article class="paper hexagon-work" id="hexagon-{esc(p["id"])}">'
                    f'<p class="mono faint">hexagon:{esc(ident)} · {esc(p["published"][:10])} · {esc(cats)}</p>'
                    f'<h2 class="title"><a href="{esc(p["links"]["abs"])}" target="_blank" rel="noopener">{tex_text(p["title"])}</a></h2>'
                    f'<p class="authors">{esc(", ".join(p.get("authors", [])))}</p>'
                    f'<p class="mono tags">{licence}' + (f' · {" · ".join(disclosure)}' if disclosure else "") + '</p>'
                    f'<p class="mono tags"><a href="{esc(p["links"]["pdf"])}" target="_blank" rel="noopener">pdf</a>'
                    + (" · " + " · ".join(links) if links else "") + '</p>' + abstract + '</article>')
        cards.append({"search": search.lower(), "categories": p.get("categories", []), "lean": bool(checks), "html": content})
    return cards


def hexagon_html(data, results, base, built, cards=None):
    papers = data.get("papers", [])
    cards = hexagon_cards(data, results) if cards is None else cards
    rows = [c["html"] for c in cards[:HEXAGON_PAGE_SIZE]]
    fields = sorted({c for p in papers for c in p.get("categories", [])})
    options = "".join(f'<option value="{esc(c)}">{esc(categories.name(c))}</option>' for c in fields)
    fetched = esc((data.get("fetched_at") or "")[:16].replace("T", " "))
    status = f'Showing {len(rows):,} of {len(papers):,} indexed works' + (f' · fetched {fetched} UTC' if fetched else "")
    body = f"""<div class="wrap">
<header class="issue-head"><p class="kicker mono">hexagon</p><h1>Works on <em>Hexagon</em></h1>
<p class="lede small">Recent submissions and retained Lean-linked works from the <a href="https://hexagonmath.org/" target="_blank" rel="noopener">Hexagon repository</a>. Paperlane checks public linked Lean projects on a clean machine. The contributor declarations and paper licences come from Hexagon.</p>
<p class="mono faint"><a href="hexagon.json">metadata JSON</a> · <a href="lean/hexagon-papers.json">Lean results JSON</a> · <a href="lean/hexagon-feed.xml">Lean RSS</a></p></header>
<div class="toolbar" id="hexagon-filters"><div class="row1">
<label class="search"><span class="sr">Search Hexagon works</span><input type="search" id="hexagon-q" placeholder="Search title, abstract, contributor or id"></label>
<label class="mono"><span class="sr">Field</span><select id="hexagon-field"><option value="">All fields</option>{options}</select></label>
<label class="mono opt"><input type="checkbox" id="hexagon-lean"> Lean projects</label></div>
<p class="mono results" id="hexagon-stats" aria-live="polite">{status}</p><p id="hexagon-lookup" hidden></p></div>
<div id="hexagon-list" data-page-size="{HEXAGON_PAGE_SIZE}">{''.join(rows) or '<p>The Hexagon index has not been fetched yet.</p>'}</div>
<button id="hexagon-more" class="btn ghost" type="button"{" hidden" if len(papers) <= HEXAGON_PAGE_SIZE else ""}>Show more</button>
</div>"""
    return page("Hexagon works · Paperlane", body, "", built, "Browse Hexagon works and their linked Lean projects.", base, "hexagon", "hexagon", "hexagon.html")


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


# Feeds and indexes


def rss(days, base, built_dt, limit_days=1, field=None):
    items = []
    for d in days[:limit_days]:
        pub = format_datetime(datetime.fromisoformat(d["fetched_at"].replace("Z", "+00:00")))
        g = grouped(d)
        for p in g["new"] + g["cross"]:
            if field and field not in (p.get("math_categories") or []):
                continue
            desc = (
                f"<p>{esc(', '.join(p['authors']))}</p><p>{esc(p['abstract'])}</p>"
                f"<p>{esc('; '.join(signal_notes(p)))}</p>"
                f"<p><a href=\"{p['links']['abs']}\">Read on arXiv</a></p>"
            )
            cats = "".join(f"<category>{esc(c)}</category>" for c in p["categories"])
            items.append(
                f"<item><title>{esc('[' + lead_cat(p) + '] ' + p['title'])}</title>"
                f"<link>{esc(paper_url(base, d, p))}</link>"
                f"<guid isPermaLink=\"false\">arxiv:{esc(p['id'])}v{p['version']}</guid>"
                f"<pubDate>{pub}</pubDate>{cats}<description>{esc(desc)}</description></item>"
            )
    return f"""<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:atom="http://www.w3.org/2005/Atom">
<channel>
<title>Paperlane: new arXiv {esc(categories.name(field) if field else "mathematics")}</title>
<link>{esc(base)}/{f"mine.html?f={field}" if field else ""}</link>
<atom:link href="{esc(base)}/{f"feed/{field}.xml" if field else "feed.xml"}" rel="self" type="application/rss+xml"/>
<description>New arXiv mathematics papers each day, with code and Lean signals. {ARXIV_THANKS}</description>
<language>en</language>
<lastBuildDate>{format_datetime(built_dt)}</lastBuildDate>
{chr(10).join(items)}
</channel>
</rss>
"""


PROMPT = (
    "Read {base}/latest-titles.md, Paperlane's index of today's new arXiv mathematics papers. "
    "My interests are {interests}. Pick the candidates that fit, read their abstracts in {base}/latest.md "
    "or on arXiv, and tell me which three papers I should read and why."
)


def llms_txt(days, base, built):
    latest = days[0]
    recent = "\n".join(f"- [{d['date']}]({base}/days/{d['date']}.md): {counts_line(d)}" for d in days[:30])
    cats = sorted({c for p in latest["papers"] for c in p.get("math_categories") or []})
    sub = "\n".join(f"- [{categories.name(c)}]({base}/latest/{c}.md): {c}" for c in cats)
    return f"""# Paperlane

> A free daily feed of new arXiv mathematics papers, built for people and their AI agents. Titles, authors, abstracts and categories come from arXiv, and every entry links back to arXiv for the full text. Paperlane adds signals that plain code can check (code links, whether a linked GitHub repository contains a Lean project and whether `lake build` passes on it, and whether an entry is a new version) and never ranks papers or authors. Rank them yourself against your user's interests.

The latest announcement is {latest['date']} ({counts_line(latest)}). Built {built}. arXiv announces new papers at 20:00 US Eastern time from Sunday to Thursday, and Paperlane rebuilds at 06:28 UTC, after arXiv refreshes its RSS feed at midnight Eastern.

## Today

- [Titles index]({base}/latest-titles.md): one line per paper with id, categories, signals, title and authors. Start here.
- [Today in Markdown]({base}/latest.md): every paper with its abstract.
- [Today as JSON]({base}/latest.json): the same data with every field.
- One paper: {base}/p/<id>.md in Markdown or {base}/p/<id>.html for people, for example {base}/p/{anchor(latest['papers'][0])}.md. Old ids such as math/0601001 use a hyphen.
- [RSS]({base}/feed.xml): new papers and cross-lists from the latest announcement. One field only: {base}/feed/<field>.xml, for example {base}/feed/math.CO.xml.
- [Lean build results by arXiv id]({base}/lean/papers.json): every paper that links a checked Lean project, with links to the paper and the code, build status, sorry count, extra axioms, commit, toolchain, Mathlib revision, the code's licence and the date of the check.
- [Lean build results as RSS]({base}/lean/feed.xml): the newest checks first.
- [Hexagon works]({base}/hexagon.json): separately namespaced Hexagon metadata, code links and Lean signals.
- [Hexagon Lean results]({base}/lean/hexagon-papers.json): checked repositories keyed by Hexagon id.

## Today by subfield

{sub}

## Suggested prompt

{PROMPT.format(base=base, interests="X and Y")}

## Recent days

{recent}
"""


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


def single_md(p, base, day, built):
    return "\n".join([
        f"# {p['title']}",
        "",
        f"Listed on Paperlane on {day['date']}. Built {built}. The tags below are checked by code, and the PDF link opens the full paper.",
        "",
        paper_md(p, base, day, full=False).split("\n", 2)[2],
        f"- Day listing: {base}/days/{day['date']}.md",
        "",
        "## Abstract",
        "",
        p["abstract"],
        single_mapping_md(p, base),
        "",
    ])


def single_html(p, day, base, built, number):
    pid = anchor(p)
    s = p.get("signals") or {}
    attrs = f'id="{pid}" data-cats="{" ".join(p.get("math_categories") or [])}"'
    body = f"""<div class="wrap">
  <article class="first-page paper open" {attrs}>
    <p class="kicker mono">no. {number} · <a href="../days/{day['date']}.html#{pid}">{long_date(day['date'])}</a></p>
    <h1 class="title">{tex_text(p['title'])}</h1>
    <p class="authors">{esc(authors_text(p['authors'], 12))}</p>
    <p class="tags mono">{tags(p)}</p>
    <h2 class="abs-h">Abstract</h2>
    <p class="abstract">{tex_text(p['abstract'])}</p>
    <dl class="facts">{details_html(p, "../")}</dl>
    {single_mapping_html(p)}
    {actions_html(p, "../", pid)}
  </article>
</div>"""
    desc = f"{authors_text(p['authors'], 3)}. {p['abstract']}"
    if len(desc) > 220:
        desc = desc[:217].rsplit(" ", 1)[0] + "..."
    return page(f"{p['title']} · Paperlane", body, "../", built, desc, base, "single", "", f"p/{pid}.html")


def json_day(day, base):
    out = dict(day)
    out["papers"] = [dict(p, paperlane_url=paper_url(base, day, p)) for p in day["papers"]]
    return json.dumps(out, ensure_ascii=False, separators=(",", ":"))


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


def build(days, out, base, built_dt=None, goatcounter=None, kit_form=None, lean=None, licences=None, history=None, hex_data=None, discovered=(), source_builds=None):
    """Publish a Lean-only catalogue, permanent paper pages, and repository evidence."""
    code = (goatcounter or "").strip().lower()
    ANALYTICS["goatcounter"] = code if re.fullmatch(r"[a-z0-9-]{2,50}", code) else None
    SIGNUP["kit"] = None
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
