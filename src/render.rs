//! Render the public catalogue, evidence, feeds and research downloads.
//! Input fields are optional where older observations predate a schema change.
use crate::{
    artifacts, badge, coverage, hexagon, leancheck as lc, licenses, paper_requests, pretty,
    projects, reproduction, signals, spaced,
};
use anyhow::{Result, ensure};
use chrono::{DateTime, Utc};
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};
use std::fmt::Write;
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    env, fs,
    path::Path,
};

trait Fields {
    fn s(&self, k: &str) -> &str;
    fn has(&self, k: &str) -> bool;
    fn list(&self) -> &[V];
    fn n(&self, k: &str) -> usize;
    fn strings(&self) -> Vec<&str>;
    fn pairs(&self) -> impl Iterator<Item = (&String, &V)>;
    fn extend_fields(&mut self, other: V);
}
impl Fields for V {
    fn s(&self, k: &str) -> &str {
        self[k].as_str().unwrap_or_default()
    }
    fn has(&self, k: &str) -> bool {
        match &self[k] {
            V::Null => false,
            V::Bool(b) => *b,
            V::Number(n) => n.as_f64() != Some(0.0),
            V::String(s) => !s.is_empty(),
            V::Object(m) => !m.is_empty(),
            V::Array(a) => !a.is_empty(),
        }
    }
    fn list(&self) -> &[V] {
        self.as_array().map(Vec::as_slice).unwrap_or_default()
    }
    fn n(&self, k: &str) -> usize {
        self[k].as_u64().unwrap_or(0) as usize
    }
    fn strings(&self) -> Vec<&str> {
        self.list().iter().filter_map(V::as_str).collect()
    }
    fn pairs(&self) -> impl Iterator<Item = (&String, &V)> {
        self.as_object().into_iter().flat_map(|x| x.iter())
    }
    fn extend_fields(&mut self, mut other: V) {
        self.as_object_mut()
            .unwrap()
            .extend(std::mem::take(other.as_object_mut().unwrap()));
    }
}
fn fallback<'a>(s: &'a str, default: &'a str) -> &'a str {
    if s.is_empty() { default } else { s }
}
fn short(s: &str, len: usize) -> &str {
    &s[..s.floor_char_boundary(len.min(s.len()))]
}
fn esc(text: impl AsRef<str>) -> String {
    text.as_ref()
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}
fn quote(text: &str) -> String {
    use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
    const SAFE: &percent_encoding::AsciiSet = &NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'.')
        .remove(b'_')
        .remove(b'~');
    utf8_percent_encode(text, SAFE).to_string()
}
fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}
fn count(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',')
        }
        out.push(c)
    }
    out
}
fn date(v: &V) -> &str {
    short(v.s("checked_at"), 10)
}
fn value(v: &V) -> String {
    match v {
        V::Null => String::new(),
        V::Bool(x) => if *x { "True" } else { "False" }.to_string(),
        V::String(s) => s.clone(),
        _ => v.to_string(),
    }
}
fn tex_text(text: &str) -> String {
    let mut out = String::new();
    let mut prev = false;
    let mut dashes = 0;
    for c in text.chars() {
        if c == '-' {
            dashes += 1;
            continue;
        }
        let word = c.is_alphanumeric() || c == '_';
        match (prev && word, dashes) {
            (true, 3) => out.push('—'),
            (true, 2) => out.push('–'),
            _ => out.extend(std::iter::repeat_n('-', dashes)),
        }
        out.push(c);
        dashes = 0;
        prev = word;
    }
    out.extend(std::iter::repeat_n('-', dashes));
    esc(out)
}
fn authors_text(p: &V, limit: usize) -> String {
    let authors = p["authors"].strings();
    match authors.len() {
        0..=2 => authors.join(" and "),
        n if n > limit => format!("{} and {} more", authors[..limit].join(", "), n - limit),
        n => format!("{} and {}", authors[..n - 1].join(", "), authors[n - 1]),
    }
}
fn structured_data(kind: &str, fields: V) -> String {
    let mut obj = json!({"@context":"https://schema.org","@type":kind});
    obj.extend_fields(fields);
    format!(
        r#"<script type="application/ld+json">{}</script>"#,
        spaced(&obj).replace('<', r"\u003c")
    )
}
fn alternate(url: &str, media: &str) -> String {
    format!(
        r#"<link rel="alternate" type="{media}" href="{}">"#,
        esc(url)
    )
}
fn json_link(url: &str) -> String {
    alternate(url, "application/json")
}
fn dataset_metadata(base: &str) -> String {
    let downloads=[("json","application/json"),("csv","text/csv"),("zip","application/zip")].map(|(ext,fmt)|json!({"@type":"DataDownload","encodingFormat":fmt,"contentUrl":format!("{base}/lean/v1/builds.{ext}")}));
    structured_data(
        "Dataset",
        json!({"name":"Paperlane Lean build checks for arXiv and Hexagon papers",
        "description":"Paper–repository links with commit, toolchain, build outcome, detected proof gaps and immutable evidence receipts. Source archive checks are separate.",
        "url":format!("{base}/stats.html"),"license":"https://creativecommons.org/licenses/by/4.0/",
        "creator":{"@type":"Organization","name":"Paperlane","url":format!("{base}/")},"distribution":downloads}),
    ) + &json_link(&format!("{base}/lean/v1/manifest.json"))
}
const NOINDEX: &str = r#"<meta name="robots" content="noindex,follow">"#;
struct Site<'a> {
    out: &'a Path,
    base: &'a str,
    built: String,
    css: String,
    js: String,
    analytics: String,
    api: String,
    notes: V,
}
impl Site<'_> {
    fn write(&self, path: impl AsRef<Path>, content: impl AsRef<[u8]>) -> Result<()> {
        let path = path.as_ref();
        ensure!(
            path.components()
                .all(|p| matches!(p, std::path::Component::Normal(_))),
            "Invalid site path {}",
            path.display()
        );
        let full = self.out.join(path);
        fs::create_dir_all(full.parent().unwrap())?;
        fs::write(full, content)?;
        Ok(())
    }
    #[allow(clippy::too_many_arguments)]
    fn page(
        &self,
        title: &str,
        body: &str,
        prefix: &str,
        description: &str,
        kind: &str,
        active: &str,
        path: &str,
        mut metadata: String,
    ) -> String {
        let base = self.base;
        match kind {
            "check-page" | "missing" => metadata += NOINDEX,
            "home" => {
                metadata += &structured_data(
                    "WebSite",
                    json!({"name":"Paperlane","url":format!("{base}/"),"description":description}),
                );
                metadata += &alternate(&format!("{base}/llms.txt"), "text/plain")
            }
            _ => (),
        }
        if metadata.is_empty() && !path.is_empty() {
            metadata = structured_data(
                "WebPage",
                json!({"name":title,"url":format!("{base}/{path}"),"description":description}),
            )
        }
        if path == "labs.html" {
            metadata += &format!(
                r###"<link rel="alternate" type="application/rss+xml" title="Paperlane lab checks" href="{}/labs.xml">"###,
                esc(base)
            )
        }
        let nav = |href: &str, label: &str, key: &str| {
            let cur = if key == active {
                r#" aria-current="page""#
            } else {
                ""
            };
            format!(r###"<a href="{prefix}{href}"{cur}>{label}</a>"###)
        };
        let article = if matches!(kind, "single" | "lean-repo") {
            "article"
        } else {
            "website"
        };
        let tracker = if kind == "check-page" {
            r#"<meta name="referrer" content="no-referrer">"#
        } else {
            &self.analytics
        };
        format!(
            r###"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{}</title>
<meta name="description" content="{}">
{metadata}
<meta name="color-scheme" content="light">
<meta name="theme-color" content="#fdfdfc">
<link rel="canonical" href="{}/{}">
<meta property="og:site_name" content="Paperlane">
<meta property="og:type" content="{}">
<meta property="og:url" content="{}/{}">
<meta property="og:title" content="{}">
<meta property="og:description" content="{}">
<meta property="og:image" content="{}/assets/og.png">
<meta property="og:image:width" content="1200">
<meta property="og:image:height" content="630">
<meta property="og:image:alt" content="Paperlane: independent Lean build checks for arXiv and Hexagon papers.">
<meta name="twitter:card" content="summary_large_image">
<meta name="twitter:image" content="{}/assets/og.png">
{THEME_BOOT}
<link rel="icon" href="{prefix}assets/favicon.svg" type="image/svg+xml">
<link rel="apple-touch-icon" href="{prefix}assets/icon-180.png">
{}
<link rel="stylesheet" href="{KATEX}/katex.min.css">
<link rel="stylesheet" href="{prefix}assets/style.css?v={}">
<link rel="alternate" type="application/rss+xml" title="Paperlane" href="{prefix}feed.xml">
<script defer src="{KATEX}/katex.min.js"></script>
<script defer src="{KATEX}/contrib/auto-render.min.js"></script>
<script defer src="{prefix}assets/app.js?v={}"></script>
{}
</head>
<body class="{kind}" data-prefix="{prefix}" data-base="{}" data-request-api="{}">
<header class="site">
  <div class="bar">
    <a class="brand" href="{prefix}index.html" aria-label="Paperlane home">{LOGO}<span>Paperlane</span></a>
    <nav class="mono">
      {}
      {}
      {}
      {}
      {}
      {}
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
    <span class="built">updated {}</span>
  </div>
</footer>
</body>
</html>
"###,
            esc(title),
            esc(description),
            esc(base),
            esc(path),
            article,
            esc(base),
            esc(path),
            esc(title),
            esc(description),
            esc(base),
            esc(base),
            FONTS.replace("{prefix}", prefix),
            self.css,
            self.js,
            tracker,
            esc(base),
            esc(&self.api),
            nav("index.html", "check", "home"),
            nav("checks.html", "results", "checks"),
            nav("labs.html", "labs", "labs"),
            nav("authors.html", "authors", "authors"),
            nav("stats.html", "stats", "stats"),
            nav("about.html", "about", "about"),
            esc(&self.built)
        )
    }
}
fn github_issue(title: &str, body: &str) -> String {
    let encode = |s: &str| quote(s).replace("%20", "+");
    format!(
        "{REPO}/issues/new?title={}&body={}",
        encode(title),
        encode(body)
    )
}
fn correction_url(subject: &str, report: &str, record: &str) -> String {
    let mut body = format!("Report: {report}\n");
    if !record.is_empty() {
        body += &format!("Checked revision and evidence: {record}\n")
    }
    body +=
        "\nWhat should change? Please include the paper or repository link and any setup steps.\n";
    github_issue(&format!("Correction for {subject}"), &body)
}
fn simple_status(status: &str) -> &'static str {
    match status {
        "builds" => "Builds",
        "sorry" => "Builds with gaps",
        "fails" => "Does not build",
        "timeout" => "Timed out",
        "error" => "Check incomplete",
        "queued" => "Waiting to check",
        "unmatched" => "No matching check",
        "source-only" => "Lean files found",
        "unlocated" => "Lean code not found",
        _ => "Not checked yet",
    }
}
fn partial(r: &V) -> bool {
    r["custom_build"]["scope"] == "partial" && r["custom_build"]["outcome"] == "passed"
}
fn result_status(r: &V) -> &'static str {
    if r.has("custom_build_requirement") {
        "Custom setup required"
    } else if partial(r) {
        "Partial check passed"
    } else {
        simple_status(r.s("status"))
    }
}
fn compiled(r: &V) -> bool {
    matches!(r.s("status"), "builds" | "sorry")
}
fn status_sentence(status: &str) -> &'static str {
    match status {
        "builds" => "The Lean project ran successfully on a fresh machine.",
        "sorry" => "The code builds, but some proofs still contain unfinished steps.",
        "fails" => "The code did not build. The check records what went wrong.",
        "timeout" => "The build ran out of time before it could finish.",
        "error" => "We could not finish the check.",
        _ => "This project has not been checked yet.",
    }
}
fn label(r: &V) -> String {
    lc::label(r, false)
}
fn report_key(g: &V) -> &str {
    fallback(g.s("project_key"), g.s("repo"))
}
fn source(p: &V) -> &str {
    fallback(p.s("source"), "arxiv")
}
fn source_name(p: &V) -> &str {
    if source(p) == "arxiv" {
        "arXiv"
    } else {
        "Hexagon"
    }
}
fn anchor(p: &V) -> String {
    p.s("id").replace('/', "-")
}
fn slug(p: &V) -> String {
    if source(p) == "hexagon" {
        format!("hexagon-{}", anchor(p))
    } else {
        anchor(p)
    }
}
fn ident(p: &V) -> String {
    format!("{}:{}", source(p), p.s("id"))
}
fn version(p: &V) -> usize {
    p.n("version").max(1)
}
fn github(p: &V) -> &[V] {
    p["signals"]["github"].list()
}
fn mapping(r: &V, p: &V) -> V {
    lc::paper_mapping(r, source(p), p.s("id"), &p["version"])
}
fn unversioned(g: &V) -> bool {
    g.s("discovery").starts_with("GitHub README") || g["discovery"] == "linked arXiv paper"
}
fn project_status<'a>(g: &V, results: &'a V) -> &'a str {
    if let Some(r) = lc::linked_result(g, results) {
        r.s("status")
    } else if results.get(g.s("repo")).is_some() || lc::linked_project(g).is_none() {
        "unmatched"
    } else {
        "queued"
    }
}
fn statuses<'a>(p: &'a V, results: &'a V) -> Vec<&'a str> {
    let mut states: Vec<_> = github(p)
        .iter()
        .map(|g| project_status(g, results))
        .collect();
    if p.has("source_artifact") {
        states.push(fallback(
            p["source_artifact"]["result"].s("status"),
            "source-only",
        ))
    }
    if states.is_empty() {
        states.push("unlocated")
    }
    states
}
pub type Entry = (V, String);
/// Resolve the newest version while retaining older links, except for edition-specific projects.
pub fn catalogue_papers(days: &[V]) -> Vec<Entry> {
    let mut grouped = HashMap::new();
    let mut groups = Vec::<Vec<(&V, &str)>>::new();
    for day in days {
        for p in day["papers"].list() {
            if !p["signals"].has("mentions_lean") && !github(p).iter().any(|g| g.has("lean")) {
                continue;
            }
            let i = *grouped.entry(ident(p)).or_insert_with(|| {
                groups.push(vec![]);
                groups.len() - 1
            });
            groups[i].push((p, day.s("date")));
        }
    }
    let mut entries = vec![];
    for mut rows in groups {
        rows.sort_by_key(|(p, d)| std::cmp::Reverse((version(p), *d)));
        let (p, day) = rows[0];
        let artifact = rows
            .iter()
            .find(|(q, _)| q["version"] == p["version"] && q.has("source_artifact"))
            .map(|(q, _)| &q["source_artifact"]);
        let mut seen = HashSet::new();
        let mut links = vec![];
        for (earlier, _) in rows.iter().copied() {
            for g in github(earlier) {
                if !g.has("lean")
                    || (g.has("project_key") && earlier["version"] != p["version"])
                    || !seen.insert(g.s("repo").to_lowercase())
                {
                    continue;
                }
                let mut link = g.clone();
                link["linked_version"] = if unversioned(g) {
                    V::Null
                } else {
                    earlier["version"].clone()
                };
                links.push(link)
            }
        }
        let mut current = p.clone();
        current["source"] = json!(source(p));
        current["signals"]["lean_repo"] = json!(!links.is_empty());
        current["signals"]["github"] = V::Array(links);
        current["source_artifact"] = json!(artifact);
        entries.push((current, day.to_owned()));
    }
    entries.sort_by(|(p, d), (q, e)| (e, q.s("id")).cmp(&(d, p.s("id"))));
    entries
}
fn citation_path(record: &str, r: &V) -> Option<String> {
    let path = Path::new(record);
    let revision = path.parent()?.file_name()?.to_str()?;
    if r["axiom_note"] == "no compiled modules were found"
        || !matches!(revision.len(), 40 | 64)
        || !revision
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    {
        return None;
    }
    Some(format!("checks/{}.html", path.file_stem()?.to_str()?))
}
fn receipt_urls(base: &str, record: &str, r: &V) -> V {
    json!({"record_url":format!("{base}/{record}"),"citation_url":citation_path(record,r).map(|p|format!("{base}/{p}"))})
}
fn citation_link(record: &str, r: &V, prefix: &str) -> String {
    citation_path(record,r).map(|path|format!(r###"<a class="link mono" data-cite-check href="{prefix}{path}">Cite this check</a>"###)).unwrap_or_default()
}
fn axioms_html(r: &V) -> String {
    let Some(axs) = r["axioms"].as_array() else {
        return format!(
            r###"not checked <span class="mono faint">({})</span>"###,
            esc(fallback(
                r.s("axiom_note"),
                "this result is from before the axiom check was added"
            ))
        );
    };
    let mut parts = vec![];
    if !r["theorems"].is_null() {
        let thms = count(r.n("theorems"));
        parts.push(format!("{thms} theorem declarations inspected."))
    }
    if r.has("depends_on_sorry") {
        parts.push("A theorem depends on <code>sorryAx</code>.".into())
    }
    if !axs.is_empty() {
        let names = code_list(&r["axioms"]);
        parts.push(if axs.len() == lc::MAX_AXIOMS {
            format!(
                "Showing the first {} additional axioms including {names}.",
                axs.len()
            )
        } else {
            format!("Additional axioms include {names}.")
        });
    } else {
        parts.push(
            "No other axioms recorded beyond propext, Classical.choice and Quot.sound.".into(),
        )
    }
    if r.has("axiom_note") {
        parts.push(format!(
            r###"<span class="faint">{}</span>"###,
            esc(r.s("axiom_note"))
        ))
    }
    parts.join(" ")
}
fn code_list(v: &V) -> String {
    v.strings()
        .into_iter()
        .map(|a| format!("<code>{}</code>", esc(a)))
        .collect::<Vec<_>>()
        .join(", ")
}
fn duration(sec: usize) -> String {
    if sec < 90 {
        format!("{sec} seconds")
    } else {
        let m = (sec as f64 / 60.).round_ties_even() as usize;
        format!("{m} minute{}", plural(m))
    }
}
fn size_html(r: &V) -> String {
    let mut parts = vec![];
    if !r["lean_files"].is_null() {
        parts.push(format!(
            "{} Lean file{}, {} lines",
            count(r.n("lean_files")),
            plural(r.n("lean_files")),
            count(r.n("lean_lines"))
        ))
    }
    let d = &r["declarations"];
    if r.has("declarations") {
        let mut size = format!(
            "{} source-authored theorems, {} definitions, {} types",
            count(d.n("theorems")),
            count(d.n("definitions")),
            count(d.n("types"))
        );
        if d.has("axioms") {
            size += &format!(
                ", {} declared axiom{}",
                count(d.n("axioms")),
                plural(d.n("axioms"))
            )
        }
        parts.push(size)
    }
    parts.join("; ")
}
fn history_html(hist: &V, repo: &str, prefix: &str) -> String {
    if hist.list().is_empty() {
        return String::new();
    }
    let mut rows = String::new();
    for h in hist.list().iter().rev().take(30) {
        let lines = if h["lean_lines"].is_null() {
            String::new()
        } else {
            count(h.n("lean_lines"))
        };
        let href = lc::history_evidence(repo, h).0;
        let mut date = esc(date(h));
        date = format!(r###"<a href="{prefix}{}">{date}</a>"###, esc(href.as_str()));
        if h["evidence"].is_object() {
            date.push(' ');
            date += &citation_link(&href, &h["evidence"], prefix)
        }
        let mut status = h.s("status").to_owned();
        let evidence = h.get("evidence").filter(|v| v.is_object()).unwrap_or(h);
        if h.has("reviewed_at") {
            status += &format!(" (reviewed {})", short(h.s("reviewed_at"), 10))
        } else if compiled(h)
            && (evidence["axiom_note"] == "no compiled modules were found"
                || evidence["theorems"] == 0)
        {
            status = "superseded (check incomplete)".into()
        }
        rows += &format!(
            r###"<tr><td class="mono">{date}</td><td class="mono">{}</td><td>{}</td><td class="fig">{}</td><td class="fig">{}</td><td class="fig">{lines}</td></tr>"###,
            esc(short(h.s("commit"), 8)),
            esc(status),
            h.n("sorries"),
            value(&h["declarations"]["theorems"])
        )
    }
    format!(
        r###"<h2>History</h2><p>Up to 30 recent checks of this project, newest first.</p><div class="history-scroll" role="region" tabindex="0" aria-label="Recent project checks"><table class="lean-history"><thead><tr><th>checked</th><th>commit</th><th>result</th><th>sorry</th><th>theorems</th><th>lines</th></tr></thead><tbody>{}</tbody></table></div>"###,
        rows
    )
}
fn licence_html(lic: &V) -> String {
    let mut text = esc(licenses::label(lic));
    if lic.has("url") {
        text = format!(
            r###"<a href="{}" target="_blank" rel="noopener">{text}</a>"###,
            esc(lic.s("url"))
        )
    }
    text + r#" <span class="mono faint">(the authors' licence, on the default branch)</span>"#
}
fn theorem_report_html(r: &V) -> String {
    let report = &r["theorem_report"];
    if report.is_null() {
        return "<h2>Theorem details</h2><p>The individual theorem statements and dependencies have not been collected yet.</p>".into();
    }
    let modules = report.has("separate_modules");
    let mut scope = String::new();
    if modules {
        scope = format!(
            "<p>Lean inspected these modules separately because the combined check failed. Counts include each module’s own declarations. The same name can occur in different modules.</p><p>{}</p>",
            code_list(&report["separate_modules"])
        )
    }
    let theorems = report["rows"].list();
    let mut names = HashMap::new();
    for t in theorems {
        *names.entry(t.s("name")).or_insert(0) += 1;
    }
    if r["status"] == "sorry"
        && !theorems
            .iter()
            .any(|t| t["axioms"].strings().contains(&"sorryAx"))
    {
        scope += "<p>The build reported proof gaps. None of the statements shown below lists sorryAx. Other declarations may still depend on it.</p>"
    }
    let mut rows = String::new();
    for t in theorems {
        let axioms = t["axioms"].strings();
        let mut deps = if axioms.is_empty() {
            "none".into()
        } else {
            axioms.iter().map(esc).collect::<Vec<_>>().join(", ")
        };
        if t.has("axioms_truncated") {
            deps += " (list truncated)"
        }
        let truncated = |v: &V, k: &str| if v.has(k) { " …" } else { "" };
        let statement = esc(t.s("statement")) + truncated(t, "statement_truncated");
        let mut expanded_html = String::new();
        if t.has("expanded_statement") {
            let expanded =
                esc(t.s("expanded_statement")) + truncated(t, "expanded_statement_truncated");
            expanded_html =
                format!(r###"<p>Unfolded theorem type:</p><pre class="mono">{expanded}</pre>"###)
        }
        let mut hypothesis_html = String::new();
        if !t["hypotheses"].is_null() {
            let mut binders = String::new();
            for h in t["hypotheses"].list() {
                let name = h.s("name");
                binders += &format!(
                    "<li><code>{} : {}</code>{}</li>",
                    esc(if name.contains("._@._internal._hyg.") {
                        "_"
                    } else {
                        name
                    }),
                    esc(h.s("type")),
                    truncated(h, "type_truncated")
                )
            }
            hypothesis_html += "<p>Propositional hypotheses in the theorem type:</p>";
            if binders.is_empty() {
                hypothesis_html += "<p>None</p>"
            } else {
                hypothesis_html += &format!("<ul>{}</ul>", binders)
            }
            if t.has("hypotheses_truncated") {
                hypothesis_html += "<p>Hypothesis list truncated.</p>"
            }
        }
        let name = t.s("name");
        let label = if modules {
            format!("{} · {name}", t.s("module"))
        } else {
            name.to_owned()
        };
        let anchor = if names[name] > 1 {
            format!("{}:{name}", t.s("module"))
        } else {
            name.to_owned()
        };
        let gap = if axioms.contains(&"sorryAx") {
            r#"<span class="proof-gap">Uses sorryAx</span>"#
        } else {
            ""
        };
        rows += &format!(
            r###"<details id="theorem-{}"><summary class="mono">{}{gap}</summary><pre class="mono">{statement}</pre>{expanded_html}<p>Axiom dependencies: {deps}</p>{hypothesis_html}</details>"###,
            esc(anchor),
            esc(label)
        )
    }
    let mut out = format!(
        "<h2>Theorem details</h2>{scope}<p>Showing {} of {} source-authored theorems ",
        theorems.len(),
        report["total"]
    );
    out += if report["selection"] == "author-prioritised" {
        "with author-mapped declarations first. "
    } else {
        "in alphabetical order. "
    };
    out += "These Lean statements and their individual axiom dependencies were read from the compiled environment, including any dependency on <code>sorryAx</code>.</p>";
    if !rows.is_empty() {
        out += r#"<div class="theorem-list"><div class="theorem-tools" hidden><input type="search" aria-label="Search shown theorems" placeholder="Find a theorem, statement or axiom"><label><input type="checkbox"> Uses sorryAx</label><output aria-live="polite"></output></div>"#;
        out += &rows;
        out += "</div>"
    }
    out
}
fn source_file_links(r: &V, paths: &[&str]) -> String {
    paths.iter().map(|a|format!(r###"<a class="mono" href="https://github.com/{}/blob/{}/{}" target="_blank" rel="noopener">{}</a>"###,esc(r.s("repo")),esc(fallback(r.s("commit"),"HEAD")),esc(a),esc(a))).collect::<Vec<_>>().join(", ")
}
fn provenance(r: &V, m: &V) -> String {
    if m["origin"] == "repository-documentation" && m.has("reference") {
        format!(
            "Author documentation: {}",
            source_file_links(r, &[m.s("reference")])
        )
    } else {
        "Author manifest".into()
    }
}
fn mapping_sections(r: &V, p: &V, repo_page: &str, current: bool) -> (String, String) {
    let mut scope = String::new();
    let mut results = String::new();
    for m in mapping(r, p).list() {
        if current && !m.has("current_version") {
            continue;
        }
        if m.has("scope") {
            let identifier = format!("{}:{}v{}", m.s("source"), m.s("id"), m["version"]);
            scope += &format!(
                r###"<section class="formalization-scope"><h2>Author’s formalization scope</h2><p class="mono faint">{} · {}</p><p>{}</p></section>"###,
                esc(identifier),
                provenance(r, m),
                esc(m.s("scope"))
            );
        }
        if !m.has("results") {
            continue;
        }
        let mut rows = String::new();
        for row in m["results"].list() {
            let mut name = esc(row.s("declaration"));
            let status = match row["declaration_found"].as_bool() {
                Some(true) => {
                    name = format!(
                        r###"<a href="{}#theorem-{}">{name}</a>"###,
                        esc(repo_page),
                        quote(row.s("declaration"))
                    );
                    "declaration found"
                }
                Some(false) => "declaration not observed in report",
                None => "compiled declaration lookup pending",
            };
            let source = if row.has("source_url") {
                format!(
                    r###" · <a href="{}" target="_blank" rel="noopener">Lean source</a>"###,
                    esc(row.s("source_url"))
                )
            } else {
                String::new()
            };
            let note = if row.has("note") {
                format!(" · {}", esc(row.s("note")))
            } else {
                String::new()
            };
            rows += &format!(
                "<li><strong>{}</strong> · <code>{name}</code>{source} · {status}{note}</li>",
                esc(row.s("label"))
            )
        }
        let version = if m.has("current_version") {
            "matches the linked paper version"
        } else {
            "different paper version"
        };
        results += &format!(
            "<h3>{} ({}:{}v{})</h3><p>{version} · {}</p><ul>{}</ul>",
            tex_text(p.s("title")),
            esc(m.s("source")),
            esc(m.s("id")),
            m["version"],
            provenance(r, m),
            rows
        )
    }
    (scope, results)
}
fn mapping_html(sections: &str) -> String {
    if sections.is_empty() {
        format!(
            r###"<h2>Paper correspondence</h2><p>No author-supplied result mapping has been recorded. Authors can <a href="{REPO}/blob/main/docs/lean-records.md">add <code>paperlane.json</code></a> to their project.</p>"###
        )
    } else {
        format!(
            "<h2>Paper correspondence</h2><p>The following mapping comes from author-supplied manifests or the project’s documented correspondence. Paperlane checks whether named declarations were observed in the compiled environment. The mathematical correspondence itself is an author claim.</p>{sections}"
        )
    }
}
fn theorem_count_html(r: &V) -> String {
    if r["theorems"].is_null() || r["declarations"]["theorems"].is_null() {
        return String::new();
    }
    let inspected = count(r.n("theorems"));
    let authored = count(r["declarations"].n("theorems"));
    format!(
        r###"<p class="count-explanation"><strong>How the theorem counts work.</strong> The source-declaration count is {authored}; it identifies theorems with their own source locations and excludes internal names, auxiliary recursors and no-confusion declarations. The axiom check inspects {inspected} theorem constants in the project’s compiled modules, including generated auxiliaries and declarations without their own source range. Neither count measures the number of results in the mathematical paper.</p>"###
    )
}
fn external_input_html(r: &V) -> String {
    let docs = lc::current_assumptions(&r["assumptions"]);
    let axioms = lc::current_axiom_files(r);
    let inputs = lc::current_external_inputs(r);
    let mut html = String::new();
    if !axioms.list().is_empty() {
        html += &format!(
            "<h2>Author axiom documentation</h2><p>{}. These files may contain axiom-check output or an axiom catalogue. Paperlane’s observed axiom results are listed above.</p>",
            source_file_links(r, &axioms.strings())
        )
    }
    if !docs.list().is_empty() || !inputs.list().is_empty() {
        html += "<h2>External mathematical inputs</h2><p>Explicit hypotheses in a theorem can express results the project assumes. They differ from axioms in Lean’s environment. The statuses here come from the authors’ documentation.</p>";
        if !docs.list().is_empty() {
            html += &format!(
                "<p>Input documentation: {}.</p>",
                source_file_links(r, &docs.strings())
            )
        }
        if !inputs.list().is_empty() {
            html += "<ul>";
            for status in ["assumed", "proved", "derived", "retired", "unknown"] {
                for e in inputs.list().iter().filter(|e| e["status"] == status) {
                    html += &format!(
                        r###"<li><strong>{}</strong> · {status} <span class="mono faint">({})</span>"###,
                        esc(e.s("label")),
                        esc(e.s("author_status"))
                    );
                    for key in ["declaration", "reference", "note"] {
                        if e.has(key) {
                            html += " · ";
                            html += &esc(e.s(key))
                        }
                    }
                    if e.has("catalogue") {
                        html += &format!(" · {}", source_file_links(r, &[e.s("catalogue")]))
                    }
                    html += "</li>";
                }
            }
            html += "</ul>";
        }
    }
    html
}
fn build_errors_html(r: &V) -> String {
    if !r.has("build_errors") {
        return String::new();
    }
    let items = r["build_errors"]
        .strings()
        .into_iter()
        .map(|s| format!("<li><code>{}</code></li>", esc(s)))
        .collect::<String>();
    format!(
        r#"<details class="check-errors"><summary>Build error details</summary><ul>{items}</ul></details>"#
    )
}
fn next_step(r: &V) -> String {
    let detail = lc::reported_detail(r);
    let text = match r.s("status") {
        "builds" => return String::new(),
        "timeout" => {
            "The runner reached its time limit. Check the last completed target in the build log before trying a longer run."
        }
        "sorry" => {
            "Review the theorem dependencies below to see which results may rely on unfinished proofs."
        }
        _ if r.has("custom_build") && lc::missing_replay_tool(&r["build_errors"]) => {
            "The replay tool was unavailable. This check gives no verdict on the compiled proofs."
        }
        _ if detail == lc::MISSING_BUILD_RESULT => {
            "Open the workflow log to see how far the build ran and whether its result was uploaded."
        }
        _ if detail.contains("no lakefile") || detail.contains("no lean-toolchain") => {
            "Check that the linked directory contains the intended toolchain and Lake configuration. Some projects use a separate verification script."
        }
        _ if detail.contains("compile any project") || detail.contains("no Lean source") => {
            "The default check found no compiled proof modules. If the project uses a named target or generates its sources, share the documented command below."
        }
        _ if r["build_errors"]
            .strings()
            .iter()
            .any(|s| s.to_lowercase().contains("no such file or directory")) =>
        {
            "A required file was missing. Check the selected directory and whether the checkout needs generated files or submodules."
        }
        _ if r["reason"] == "dependencies" => {
            "Check whether the pinned dependencies are available from a fresh checkout. A local path can work on the author’s machine while being absent on the runner."
        }
        _ if r["reason"] == "lean" => {
            "Start with the first compiler error below and confirm the Lean and Mathlib versions match the intended release."
        }
        _ => return String::new(),
    };
    format!(r###"<p class="result-note">{}</p>"###, esc(text))
}
fn feedback(correction: &str, status: &str) -> String {
    let prompt = if matches!(status, "fails" | "error" | "timeout") {
        "Share build instructions"
    } else {
        "Suggest a correction"
    };
    format!(
        r###"<aside class="report-feedback" data-feedback="{}" aria-label="Report feedback">
<div data-vote hidden>Was this report useful?
<button type="button" data-answer="yes">Yes</button>
<button type="button" data-answer="no">No</button></div>
<div data-reasons hidden>What could we improve?
<button type="button" data-answer="unclear">Explanation</button>
<button type="button" data-answer="wrong-project">Project match</button>
<button type="button" data-answer="setup">Build steps</button>
<button type="button" data-answer="scope">Proof coverage</button></div>
<span role="status" aria-live="polite"></span>
<a href="{}" data-feedback-link>{prompt} on GitHub ↗</a></aside>"###,
        esc(status),
        esc(correction)
    )
}
fn changes_html(r: &V, hist: &V) -> String {
    if !r["path"].is_string() {
        return String::new();
    }
    let mut sorted: Vec<_> = hist.list().iter().collect();
    sorted.sort_by_key(|h| std::cmp::Reverse(h.s("checked_at")));
    let Some(prior) = sorted.into_iter().map(|h| &h["evidence"]).find(|p| {
        p["repo"] == r["repo"]
            && p["path"] == r["path"]
            && p["build_targets"].list() == r["build_targets"].list()
            && p["custom_build"]["commands"] == r["custom_build"]["commands"]
            && p["custom_build"]["scope"] == r["custom_build"]["scope"]
            && p["custom_build_requirement"] == r["custom_build_requirement"]
            && p.has("checked_at")
            && p.s("checked_at") < r.s("checked_at")
            && p["axiom_note"] != "no compiled modules were found"
            && p["theorems"] != 0
    }) else {
        return String::new();
    };
    let mut changes = String::new();
    let mut change = |label: &str, old: String, new: String| {
        if !old.is_empty() && !new.is_empty() && old != new {
            changes += &format!("<li>{label} · {} → {}</li>", esc(old), esc(new))
        }
    };
    change(
        "Result",
        result_status(prior).into(),
        result_status(r).into(),
    );
    for (label, field, len) in [
        ("Commit", "commit", 10),
        ("Lean", "toolchain", usize::MAX),
        ("Mathlib", "mathlib", 10),
    ] {
        change(
            label,
            short(prior.s(field), len).into(),
            short(r.s(field), len).into(),
        )
    }
    if compiled(prior) && compiled(r) {
        change(
            "Sorry warnings",
            value(&prior["sorries"]),
            value(&r["sorries"]),
        );
        if prior["axioms"].is_array() && r["axioms"].is_array() {
            change(
                "Theorem declarations inspected",
                value(&prior["theorems"]),
                value(&r["theorems"]),
            );
            change(
                "Dependency on sorryAx",
                value(&prior["depends_on_sorry"]),
                value(&r["depends_on_sorry"]),
            );
            for (label, a, b) in [
                ("Extra axioms now observed", r, prior),
                ("Extra axioms no longer observed", prior, r),
            ] {
                let mut names = BTreeSet::from_iter(a["axioms"].strings());
                for name in b["axioms"].strings() {
                    names.remove(name);
                }
                if !names.is_empty() {
                    changes += &format!(
                        "<li>{label} · {}</li>",
                        esc(names.into_iter().collect::<Vec<_>>().join(", "))
                    )
                }
            }
        }
    }
    let summary = if changes.is_empty() {
        "<p>No changes in the fields recorded by both checks.</p>".into()
    } else {
        format!("<ul>{changes}</ul>")
    };
    format!(
        r###"<details class="technical-panel check-delta" data-panel="changes"><summary>Changes since the previous comparable check</summary><p>Compared with <a href="../../{}">the check on {}</a> in the same project directory with matching targets. Only fields available in both checks are compared. The number of inspected declarations can change with inspection coverage.</p>"###,
        esc(lc::evidence_record(r.s("repo"), prior, false).0),
        esc(date(prior))
    ) + &summary
        + "</details>"
}
fn checklist(r: &V) -> String {
    let mut steps = vec![
        "Link the paper version to a release or commit. Include the Lean directory if it is inside a larger repository.",
        "Pin Lean in <code>lean-toolchain</code> and record dependencies in <code>lake-manifest.json</code>.",
        "Try a clean checkout. Document any generated files and the exact command that compiles the proof modules.",
    ];
    if r["status"] == "sorry" {
        steps.push("Trace <code>sorry</code> warnings and <code>sorryAx</code> dependencies to the results you claim.")
    }
    if r.has("axioms") {
        steps.push("Explain the extra axioms under Full check details and which statements depend on them.")
    }
    let manifest = format!(
        r###"Connect numbered results to Lean declarations with <a href="{REPO}/blob/main/docs/lean-records.md#author-supplied-mappings">paperlane.json</a>."###
    );
    steps.push(if r.has("paper_mappings") {
        "Check the paper version, theorem numbers and declaration names in the recorded mapping."
    } else {
        &manifest
    });
    format!(
        r#"<details class="technical-panel" data-panel="checklist"><summary>Reproducibility checklist for authors</summary><ol><li>{}</li></ol></details>"#,
        steps.join("</li><li>")
    )
}
fn shell_words(args: &V) -> String {
    args.strings()
        .iter()
        .map(|s| {
            if !s.is_empty()
                && s.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_@%+=:,./-".contains(&c))
            {
                s.to_string()
            } else {
                format!("'{}'", s.replace('\'', "'\"'\"'"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}
fn facts_html(rows: Vec<(&str, String)>) -> String {
    rows.into_iter()
        .map(|(k, v)| format!(r###"<div><dt class="mono">{k}</dt><dd>{v}</dd></div>"###))
        .collect()
}
fn warning_html(r: &V, hist: &V) -> String {
    let Some(c) = coverage::comparison(r, hist) else {
        return String::new();
    };
    let previous = c.s("last_clean");
    let heading = if c.has("possible_regression") {
        "Possible build regression"
    } else {
        "Earlier clean build"
    };
    let scope = if c.has("comparable") {
        ""
    } else {
        " The earlier directory was not recorded."
    };
    let compare = if c.has("changed") {
        format!(
            r###" <a href="https://github.com/{}/compare/{previous}...{}">Compare revisions ↗</a>"###,
            esc(r.s("repo")),
            r.s("commit")
        )
    } else {
        String::new()
    };
    format!(
        r###"<p class="result-note"><strong>{heading}</strong> · {} Last clean on {} at <a href="https://github.com/{}/commit/{previous}">{}</a>.{scope}{compare}</p>"###,
        c.s("explanation"),
        esc(date(&c)),
        esc(r.s("repo")),
        short(previous, 8)
    )
}
impl Site<'_> {
    fn repo_html(
        &self,
        r: &V,
        papers: &[&V],
        kept: &HashSet<String>,
        lic: &V,
        hist: &V,
        report: &str,
    ) -> String {
        let base = self.base;
        let repo = r.s("repo");
        let prefix = "../../";
        let img = format!("{base}/lean/{report}.svg");
        let page_url = format!("{base}/lean/{report}.html");
        let md = format!(
            "[![{}: {}]({img})]({page_url})",
            badge::LEFT,
            badge::value(r)
        );
        let html_snip = format!(
            r###"<a href="{page_url}"><img src="{img}" alt="{}: {}"></a>"###,
            badge::LEFT,
            badge::value(r)
        );
        let requirement = &r["custom_build_requirement"];
        let mut detail = fallback(requirement.s("description"), lc::reported_detail(r));
        if r.has("custom_build") && lc::missing_replay_tool(&r["build_errors"]) {
            detail = lc::REPLAY_UNAVAILABLE
        }
        let warning = warning_html(r, hist);
        let mut result = esc(label(r));
        if !detail.is_empty() && !compiled(r) {
            result += &format!(r###" <span class="mono faint">({})</span>"###, esc(detail))
        }
        let mut rows = vec![("result", result)];
        let custom = &r["custom_build"];
        let mut custom_note = String::new();
        let reference_url = |v: &V| {
            format!(
                "https://github.com/{repo}/blob/{}/{}",
                r.s("commit"),
                quote(v.s("reference"))
                    .replace("%2F", "/")
                    .replace("%23", "#")
            )
        };
        if r.has("custom_build") {
            let reference = reference_url(custom);
            let count = custom["verified_modules"].list().len();
            custom_note = format!(
                r###"<p>{} {count} of {} documented modules independently replayed. <a href="{}">Build instructions ↗</a></p>"###,
                esc(custom.s("description")),
                custom["expected_modules"],
                esc(reference)
            );
            rows.push(("verification scope", esc(custom.s("description"))));
            rows.push((
                "commands",
                custom["commands"]
                    .list()
                    .iter()
                    .map(|c| format!("<code>{}</code>", esc(shell_words(c))))
                    .collect::<Vec<_>>()
                    .join("<br>"),
            ));
            rows.push((
                "replayed modules",
                fallback(&code_list(&custom["verified_modules"]), "None recorded").to_owned(),
            ));
        } else if r.has("custom_build_requirement") {
            custom_note = format!(
                r###"<p><a href="{}">Author’s rebuild instructions ↗</a></p>"###,
                esc(reference_url(requirement))
            )
        } else if matches!(r.s("status"), "error" | "fails") {
            let doc = lc::documented_project(repo, r.s("commit"));
            let hint = &doc["build_note"];
            if doc.has("build_note") && hint["path"] == r["path"] {
                let reference =
                    format!("https://github.com/{repo}/blob/{}/README.md", r.s("commit"));
                custom_note = format!(
                    r###"<p>{} <a href="{}">Project instructions ↗</a></p>"###,
                    esc(hint.s("description")),
                    esc(reference)
                )
            }
        }
        let staged = &r["staged_build"];
        if r.has("staged_build") {
            let audit = format!(
                "https://github.com/{repo}/blob/{}/{}",
                r.s("commit"),
                staged.s("audit")
            );
            custom_note = format!(
                r###"<p>Two hosted runners shared a <a href="{}">build checkpoint</a>. The full project exceeded the module limit for an axiom scan. Paperlane checked <code>{}</code> directly and ran the <a href="{}">author’s theorem check</a>.</p><p>Lean reported <code>{}</code> as the type. This theorem depends on {}.</p>"###,
                esc(staged.s("checkpoint_run")),
                esc(staged.s("theorem")),
                esc(audit),
                esc(staged.s("type")),
                esc(fallback(
                    &staged["axioms"].strings().join(", "),
                    "no axioms"
                ))
            );
            rows.push((
                "timing scope",
                "The build time and time limit cover the resumed stage only.".into(),
            ))
        }
        if r.has("recursive_submodules") {
            rows.push((
                "checkout",
                "Included pinned Git submodules recursively".into(),
            ))
        }
        if r.has("sibling_commits") {
            let owner = repo.split('/').next().unwrap();
            let mut siblings = r["sibling_commits"].pairs().collect::<Vec<_>>();
            siblings.sort_by_key(|(name, _)| *name);
            let links = siblings
                .into_iter()
                .map(|(name, v)| {
                    let sha = v.as_str().unwrap_or_default();
                    format!(
                        r###"<a href="https://github.com/{}/{}/tree/{}">{} · {}</a>"###,
                        esc(owner),
                        esc(name),
                        esc(sha),
                        esc(name),
                        esc(short(sha, 12))
                    )
                })
                .collect::<Vec<_>>()
                .join("<br>");
            rows.push(("sibling projects", links))
        }
        if r.has("build_targets") {
            rows.push((
                "build command",
                format!(
                    "<code>{}</code>",
                    esc(format!("lake build {}", shell_words(&r["build_targets"])))
                ),
            ))
        }
        if r.has("reviewed_at") {
            rows.push((
                "reviewed",
                esc(short(r.s("reviewed_at"), 10)) + " (review of the previous build evidence)",
            ))
        }
        if r.has("commit") {
            rows.push(("commit",format!(r###"<a class="mono" href="https://github.com/{}/tree/{}" target="_blank" rel="noopener">{}</a>"###,esc(repo),esc(r.s("commit")),esc(short(r.s("commit"),12)))))
        }
        if r.has("source") {
            rows.push((
                "built",
                if r["source"] == "pinned revision" {
                    "the requested pinned revision"
                } else {
                    "the newest commit on the default branch"
                }
                .into(),
            ))
        }
        if r.has("requested_commit") {
            rows.push((
                "requested commit",
                format!("<code>{}</code>", esc(r.s("requested_commit"))),
            ))
        }
        if r.has("toolchain") {
            rows.push((
                "lean",
                format!(r###"<span class="mono">{}</span>"###, esc(r.s("toolchain"))),
            ))
        }
        if r.has("mathlib") {
            rows.push(("mathlib",format!(r###"<a class="mono" href="https://github.com/leanprover-community/mathlib4/tree/{}" target="_blank" rel="noopener">{}</a>"###,esc(r.s("mathlib")),esc(short(r.s("mathlib"),12)))))
        }
        if r.has("challenge_sorries") {
            let n = r.n("challenge_sorries");
            rows.push(("challenge",format!(r###"{n} sorry warning{} in a statements-only file (the Palomar challenge named in <span class="mono">comparator.json</span>, or a file called Challenge or Statements), which states theorems with <code>sorry</code> on purpose. They are not counted, because other modules hold the proofs."###,plural(n))))
        }
        if compiled(r) {
            rows.push(("axioms", axioms_html(r)))
        }
        if r.has("depends_on_sorry") && r["axioms"].is_null() {
            rows.push((
                "sorry dependency",
                "A theorem in the inspected proof modules depends on <code>sorryAx</code>.".into(),
            ))
        }
        if r.has("reports") {
            let links=r["reports"].strings().iter().map(|a|{
            let kind=if a.rsplit('/').next().unwrap().contains('.'){"blob"}else{"tree"};
            format!(r###"<a class="mono" href="https://github.com/{}/{}/{}/{}" target="_blank" rel="noopener">{}</a>"###,esc(repo),kind,esc(fallback(r.s("commit"),"HEAD")),esc(a),esc(a))
        }).collect::<Vec<_>>().join(", ");
            rows.push(("report",format!(r###"{links} <span class="mono faint">(the authors' own verification report, not read by Paperlane)</span>"###)));
        }
        if r.has("path") {
            rows.push((
                "folder",
                format!(r###"<span class="mono">{}</span>"###, esc(r.s("path"))),
            ))
        }
        let size = size_html(r);
        if !size.is_empty() {
            rows.push(("size", esc(size)))
        }
        if !r["build_seconds"].is_null() {
            rows.push((
                "build time",
                format!(
                    r#"{} <span class="mono faint">{}</span>"#,
                    duration(r.n("build_seconds")),
                    if r.has("custom_build") {
                        "(custom build and verification)"
                    } else {
                        "(Lake build commands)"
                    }
                ),
            ))
        }
        rows.push(("licence", licence_html(lic)));
        rows.push(("checked", esc(date(r))));
        let record_path = lc::evidence_record(repo, r, false).0;
        rows.push((
            "record",
            format!(
                r###"<a href="{prefix}{}">immutable JSON for this check</a>"###,
                esc(&record_path)
            ),
        ));
        if r.has("run") {
            rows.push(("log",format!(r###"<a href="{}" target="_blank" rel="noopener">the build run on GitHub</a>"###,esc(r.s("run")))))
        }
        let facts = facts_html(rows);
        let assumed = external_input_html(r);
        let scope = if r["status"] == "builds" && r["axioms"].is_null() {
            format!(
                r###"<p class="result-error">{}</p>"###,
                "The build passed. The separate axiom and theorem inspection was unavailable."
            )
        } else {
            String::new()
        };
        let revision = if r.has("commit") {
            format!(
                r###" · <a href="https://github.com/{}/tree/{}">Commit {}</a>"###,
                esc(repo),
                esc(r.s("commit")),
                esc(short(r.s("commit"), 8))
            )
        } else {
            String::new()
        };
        let mut note = String::new();
        let n = &self.notes[repo];
        if !n.is_null() {
            let extra = n["links"]
                .list()
                .iter()
                .map(|v| {
                    format!(
                        r###"<a href="{}" target="_blank" rel="noopener">{}</a>."###,
                        esc(v[1].as_str().unwrap_or_default()),
                        esc(v[0].as_str().unwrap_or_default())
                    )
                })
                .collect::<Vec<_>>()
                .join(" ");
            note = format!(
                r###"<h2>Note from the author</h2><p class="assumed">{} {extra}</p>"###,
                esc(n.s("text"))
            )
        }
        let mut items = String::new();
        let mut scopes = String::new();
        let mut mapped = String::new();
        for p in papers {
            let href = if kept.contains(&slug(p)) {
                format!("{prefix}p/{}.html", slug(p))
            } else {
                p["links"].s("abs").into()
            };
            let identifier = if source(p) == "arxiv" {
                "arXiv"
            } else {
                "hexagon"
            };
            items += &format!(
                r###"<li><a href="{}">{}</a> <span class="mono faint">{identifier}:{}</span></li>"###,
                esc(href),
                tex_text(p.s("title")),
                esc(p.s("id"))
            );
            let (a, b) = mapping_sections(r, p, "", false);
            scopes += &a;
            mapped += &b;
        }
        let record = format!("{base}/{record_path}");
        let correction = correction_url(repo, &page_url, &record);
        let mut error = String::new();
        if !detail.is_empty() && !compiled(r) && !partial(r) {
            let mut error_detail = detail.to_string();
            if r["status"] == "fails" {
                let mut name = label(r).to_lowercase();
                if let Some(first) = name.get_mut(..1) {
                    first.make_ascii_uppercase()
                }
                error_detail = format!("{name}. {detail}")
            }
            error = format!(r###"<p class="result-error">{}</p>"###, esc(error_detail))
        }
        let project_label = if report != repo {
            format!(
                r###"<p class="mono faint project-directory">Checked directory · {}</p>"###,
                esc(r.s("path"))
            )
        } else {
            String::new()
        };
        let log = if r.has("run") {
            format!(
                r###" · <a href="{}" target="_blank" rel="noopener">Build log ↗</a>"###,
                esc(r.s("run"))
            )
        } else {
            String::new()
        };
        let body = format!(
            r###"<div class="wrap prose lean-page simple-report">
<header class="issue-head"><p class="kicker mono">Lean check</p><h1>{}.</h1><p class="repo-name"><a href="https://github.com/{}" target="_blank" rel="noopener">{} ↗</a></p>{project_label}</header>
<section class="simple-result"><p>{}</p>
{}
{warning}{custom_note}
{}
{}
{}
<div class="badge-actions"><img src="{prefix}lean/{}.svg" alt="{}: {}"><button type="button" class="btn ghost" data-copy-from="#snip-md" data-track="copy-badge-md">Copy README badge</button>{}<button type="button" class="link mono" data-share="lean">Share</button></div><p class="faint mono">Checked {}{revision}{}</p><pre id="snip-md" hidden>{}</pre></section>
{}
{}
{}
<h2>Paper{}</h2><ul class="lean-papers">{}</ul>
<details class="technical-panel" data-panel="details"><summary>Full check details</summary>
{}<dl class="facts">{facts}</dl>
{}{note}{assumed}{}{}{}
<p>A passing build means the project compiles at that revision. The formal statements and their relationship to the paper require their own review.</p></details>
<details class="technical-panel" data-panel="badges"><summary>Badge options</summary><p>The badge updates with the newest check and links to this report.</p><div class="snippet"><div class="md-bar"><span class="mono">HTML</span><button type="button" class="link mono" data-copy-from="#snip-html" data-track="copy-badge-html">copy</button></div><pre id="snip-html">{}</pre></div><p><a href="{prefix}lean/{}.json">Shields endpoint JSON</a></p></details></div>"###,
            esc(result_status(r)),
            esc(repo),
            esc(repo),
            esc(if partial(r) {
                r.s("detail")
            } else {
                status_sentence(r.s("status"))
            }),
            error,
            build_errors_html(r),
            if custom_note.is_empty() {
                next_step(r)
            } else {
                String::new()
            },
            scope,
            esc(report),
            esc(badge::LEFT),
            esc(badge::value(r)),
            citation_link(&record_path, r, prefix),
            esc(date(r)),
            log,
            esc(md),
            feedback(&correction, r.s("status")),
            changes_html(r, hist),
            checklist(r),
            plural(papers.len()),
            fallback(
                &items,
                "<li>Repository listed without an associated paper.</li>"
            ),
            scopes,
            theorem_count_html(r),
            mapping_html(&mapped),
            theorem_report_html(r),
            history_html(hist, repo, prefix),
            esc(html_snip),
            esc(report)
        );
        let mut identity = repo.to_string();
        if report != repo {
            identity = format!("{repo} / {}", r.s("path"));
            let rev = fallback(r.s("commit"), r.s("requested_commit"));
            if !rev.is_empty() {
                identity += &format!(" @ {}", short(rev, 12))
            }
        }
        let desc = format!(
            "{identity} · {} on {}. Inspect the Lean toolchain, project scope and dated build evidence.",
            result_status(r),
            date(r)
        );
        let mut software = json!({"@type":"SoftwareSourceCode","name":identity,"codeRepository":format!("https://github.com/{repo}"),"programmingLanguage":"Lean"});
        if r.has("commit") {
            software["version"] = r["commit"].clone()
        }
        let metadata = structured_data(
            "WebPage",
            json!({"name":format!("Lean build for {identity}"),"description":desc,"url":page_url,"about":software,"citation":record}),
        ) + &json_link(&record);
        self.page(
            &format!("{identity} · Lean build · Paperlane"),
            &body,
            prefix,
            &desc,
            "lean-repo",
            "",
            &format!("lean/{report}.html"),
            metadata,
        )
    }
    fn citation(&self, record: &str, r: &V, name: &str, report: &str) -> Result<()> {
        let Some(path) = citation_path(record, r) else {
            return Ok(());
        };
        let base = self.base;
        let revision = fallback(r.s("archive_sha256"), r.s("commit"));
        let source = if r.has("archive_sha256") {
            r.s("source_url").to_owned()
        } else {
            format!("https://github.com/{name}/tree/{revision}")
        };
        let status = if r["theorems"] == 0 && compiled(r) {
            "Historical build, no project theorems observed"
        } else {
            result_status(r)
        };
        let checked = r.s("checked_at");
        let citation = format!(
            "Paperlane Lean check for {name} at {} ({}). {status}. {base}/{path}",
            short(revision, 12),
            date(r)
        );
        let mut rows = vec![
            ("checked", esc(checked)),
            (
                if r.has("archive_sha256") {
                    "archive SHA-256"
                } else {
                    "commit"
                },
                format!(
                    r###"<a href="{}"><code>{}</code></a>"###,
                    esc(source),
                    esc(revision)
                ),
            ),
            ("folder", esc(fallback(r.s("path"), "root"))),
            ("Lean", esc(fallback(r.s("toolchain"), "unknown"))),
            ("result", esc(label(r))),
        ];
        if compiled(r) {
            rows.push(("axioms", axioms_html(r)))
        }
        if r.has("run") {
            rows.push((
                "log",
                format!(r###"<a href="{}">Build run</a>"###, esc(r.s("run"))),
            ))
        }
        let facts = facts_html(rows);
        let detail = if r.has("detail") {
            format!("<p>{}</p>", esc(lc::reported_detail(r)))
        } else {
            String::new()
        };
        let body = format!(
            r###"<div class="wrap prose lean-page simple-report">
<header class="issue-head"><p class="kicker mono">Recorded Lean check · {}</p>
<h1>{}.</h1><p class="repo-name">{}</p></header>
<section class="simple-result">{detail}
<p>This page shows one check. See the <a href="../{}">latest report</a> for later checks and corrections.
A build alone cannot establish that the formal statements match the paper.</p>
<dl class="facts">{facts}</dl>{}{}
<a href="../{}">Original JSON receipt</a></section>
<h2>Cite this check</h2><p id="citation" style="overflow-wrap:anywhere">{}</p>
<button type="button" class="btn ghost" data-copy-from="#citation" data-track="copy-check-citation">Copy citation</button></div>"###,
            esc(date(r)),
            esc(status),
            esc(name),
            esc(report),
            build_errors_html(r),
            if r.has("repo") {
                external_input_html(r)
            } else {
                String::new()
            },
            esc(record),
            esc(citation)
        );
        let description = format!(
            "Lean check of {name} at {} on {} · {status}. Dated build evidence and original JSON receipt.",
            short(revision, 12),
            date(r)
        );
        let metadata = structured_data(
            "WebPage",
            json!({"name":format!("Recorded Lean check of {name}"),"url":format!("{base}/{path}"),"description":description,"citation":format!("{base}/{record}"),"relatedLink":format!("{base}/{report}")}),
        ) + &json_link(&format!("{base}/{record}"));
        self.write(
            &path,
            self.page(
                &format!("{name} · {} · {} · Paperlane", date(r), short(revision, 12)),
                &body,
                "../",
                &description,
                "page",
                "",
                &path,
                metadata,
            ),
        )
    }
    fn evidence(&self, key: &str, r: &V, history: &V) -> Result<()> {
        let repo = r.s("repo");
        let mut records = vec![lc::evidence_record(repo, r, false)];
        for h in history.list() {
            records.push(lc::evidence_record(repo, h, true));
            if h["evidence"].is_object() {
                records.push(lc::history_evidence(repo, h))
            }
        }
        let mut seen = HashSet::new();
        for (path, content) in records {
            if !seen.insert(path.clone()) {
                continue;
            }
            let payload: V = serde_json::from_str(&content)?;
            if payload["kind"] == "build-result" {
                self.citation(&path, &payload["result"], repo, &format!("lean/{key}.html"))?
            }
            self.write(path, content)?;
        }
        Ok(())
    }
}
fn rank(v: &V) -> usize {
    lc::STATUSES
        .iter()
        .position(|&s| s == v.s("status"))
        .unwrap_or(99)
}
fn matched<'a>(entries: &'a [Entry], results: &V) -> HashMap<&'a str, Vec<&'a V>> {
    let mut matched = HashMap::new();
    for (p, _) in entries {
        for g in github(p) {
            if lc::linked_result(g, results).is_some() {
                matched
                    .entry(report_key(g))
                    .or_insert_with(Vec::new)
                    .push(p)
            }
        }
    }
    matched
}
fn select(v: &V, keys: &[&str]) -> V {
    if v.is_null() {
        return V::Null;
    }
    V::Object(
        keys.iter()
            .map(|&k| (k.to_string(), v[k].clone()))
            .collect(),
    )
}
fn timestamp(s: &str) -> Result<String> {
    Ok(DateTime::parse_from_rfc3339(s)?
        .format("%a, %d %b %Y %H:%M:%S %z")
        .to_string())
}
fn xml(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}
impl Site<'_> {
    fn lean_index(&self, results: &V, papers: &HashMap<&str, Vec<&V>>) -> String {
        let mut order = results.pairs().collect::<Vec<_>>();
        order.sort_by_key(|(key, r)| (rank(r), r.s("repo").to_lowercase(), *key));
        let mut counts = [0usize; 5];
        let mut rows = String::new();
        for &(key, r) in &order {
            counts[rank(r)] += 1;
            let title = papers
                .get(key.as_str())
                .and_then(|ps| ps.first())
                .map(|first| {
                    format!(
                        r###"<span class="t">{}</span>"###,
                        tex_text(first.s("title"))
                    )
                })
                .unwrap_or_default();
            rows += &format!(
                r###"<li><a href="lean/{}.html"><img src="lean/{}.svg" alt="{}" loading="lazy"><span class="mono repo">{}</span>{title}"###,
                esc(key),
                esc(key),
                esc(badge::value(r)),
                esc(r.s("repo"))
            );
            if !lc::current_assumptions(&r["assumptions"]).list().is_empty() {
                rows += r#"<span class="mono faint assumed-tag">has input documentation</span>"#
            }
            if r.has("axioms") && compiled(r) {
                let n = r["axioms"].list().len();
                rows += &format!(
                    r###"<span class="mono faint assumed-tag">{} extra axiom{}</span>"###,
                    n,
                    plural(n)
                )
            }
            rows += "</a></li>";
        }
        let summary = format!(
            "{} project checks: {} build with no sorry, {} build with sorry, {} fail, {} too large to build within the time limit and {} could not be checked.",
            order.len(),
            counts[0],
            counts[1],
            counts[2],
            counts[3],
            counts[4]
        );
        let body = format!(
            r###"<div class="wrap">
  <header class="issue-head"><p class="kicker mono">lean builds</p><h1>Checked <em>projects</em></h1>
  <p class="lede small">{} project checks. Open a result to see what happened and copy its badge.</p></header>
  <p class="mono faint"><a href="checks.html">Browse recent papers →</a></p>
  <ul class="lean-list">{}</ul>
  <details class="prose lean-data technical-panel" id="data">
    <summary>Use the results</summary>
    <p>Every result is published each day in two files that other sites and tools are welcome to read. <a href="lean/papers.json">lean/papers.json</a> lists every paper that links a checked Lean project, keyed by arXiv id. Each entry links the arXiv paper, the code and its evidence page, and gives the build status, the sorry count, extra axioms, the commit, the toolchain, the Mathlib revision and the code licence. <a href="lean/feed.xml">lean/feed.xml</a> is an RSS feed of the newest checks.</p>
    <p>Versioned Source archive results have a separate <a href="lean/source-builds.json">source build JSON index</a>.</p>
    <p>The results themselves are free to reuse under <a href="https://creativecommons.org/licenses/by/4.0/" target="_blank" rel="noopener">CC BY 4.0</a> with a link back to Paperlane. The Lean code belongs to each paper's authors and stays under their own licence, which is why the licence is listed with every result.</p>
  </details>
</div>"###,
            count(order.len()),
            rows
        );
        self.page(
            "Lean builds · Paperlane",
            &body,
            "",
            &summary,
            "lean-index",
            "repositories",
            "lean.html",
            String::new(),
        )
    }
    fn by_source(&self, source: &str, days: &[V], results: &V, licences: &V, history: &V) -> V {
        let base = self.base;
        let mut papers = BTreeMap::new();
        let entries = catalogue_papers(days);
        let matches = matched(&entries, results);
        let mut sorted = days.iter().collect::<Vec<_>>();
        sorted.sort_by_key(|day| day.s("date"));
        for day in sorted {
            for p in day["papers"].list() {
                let pid = p.s("id");
                let repos = github(p)
                    .iter()
                    .filter(|g| {
                        g.has("lean")
                            && matches
                                .get(report_key(g))
                                .is_some_and(|ps| ps.iter().any(|q| q["id"] == pid))
                            && lc::linked_result(g, results).is_some()
                    })
                    .collect::<Vec<_>>();
                if repos.is_empty() {
                    continue;
                }
                let url = if source == "arxiv" {
                    format!("https://arxiv.org/abs/{pid}")
                } else {
                    p["links"].s("abs").into()
                };
                let mut meta = json!({(source):pid,"title":p["title"],"listed":day["date"],"url":url,"repos":{}});
                if source == "hexagon" {
                    meta.extend_fields(json!({"source":"hexagon","arxiv_id":p["arxiv_id"],"contributors":p["authors"].list(),"paper_license":p["license"],"authorship_mode":p["authorship_mode"],"human_understanding":p["human_understanding"]}))
                }
                let e = papers.entry(pid).or_insert_with(|| meta.clone());
                if version(p) >= version(e) {
                    meta["listed"] = e["listed"].take();
                    meta["repos"] = e["repos"].take();
                    meta["version"] = p["version"].clone();
                    *e = meta;
                }
                for g in repos {
                    let key = report_key(g);
                    let r = &results[key];
                    let repo = fallback(r.s("repo"), key);
                    if e["repos"][repo].n("linked_version") > version(p) {
                        continue;
                    }
                    let links = github(p).iter().filter(|g| g["repo"] == repo);
                    let linked = if links.clone().any(unversioned) {
                        V::Null
                    } else {
                        p["version"].clone()
                    };
                    let discovery = links.clone().next().map(|g| &g["discovery"]);
                    let mut row = json!({"repo":repo,"url":format!("https://github.com/{repo}"),"page":format!("{base}/lean/{key}.html"),"badge":format!("{base}/lean/{key}.svg"),"label":label(r),"linked_version":linked,"discovery":discovery,"license":select(&licences[repo],&["spdx","name","url","checked_at"])});
                    row.extend_fields(select(r, LEAN_FIELDS));
                    row.extend_fields(receipt_urls(
                        base,
                        &lc::evidence_record(repo, r, false).0,
                        r,
                    ));
                    row["assumptions"] = lc::current_assumptions(&r["assumptions"]);
                    row["axiom_files"] = lc::current_axiom_files(r);
                    row["external_inputs"] = lc::current_external_inputs(r);
                    row["paper_mapping"] = mapping(r, p);
                    row["history"] = V::Array(
                        history[key]
                            .list()
                            .iter()
                            .map(|h| {
                                let mut entry = V::Object(
                                    h.pairs()
                                        .filter(|(k, _)| *k != "evidence")
                                        .map(|(k, v)| (k.clone(), v.clone()))
                                        .collect(),
                                );
                                entry["record_url"] =
                                    json!(format!("{base}/{}", lc::history_evidence(repo, h).0));
                                entry
                            })
                            .collect(),
                    );
                    e["repos"][repo] = row;
                }
            }
        }
        for e in papers.values_mut() {
            let mut repos = std::mem::take(e["repos"].as_object_mut().unwrap());
            for r in repos.values_mut() {
                for m in r["paper_mapping"].as_array_mut().into_iter().flatten() {
                    m["matches_linked_version"] = m["current_version"].clone();
                    m["current_version"] = json!(m["version"] == e["version"]);
                }
            }
            e["repos"] = V::Array(repos.into_iter().map(|(_, r)| r).collect())
        }
        let about = format!(
            "Paperlane's Lean build checks for papers associated with public Lean projects, keyed by {source} id. 'builds' means the project compiled with no sorry on a clean machine. It does not mean the Lean statements match the theorems in the paper. Axioms beyond propext, Classical.choice and Quot.sound are listed under axioms (null when not checked). Each Lean project belongs to its authors: license gives the code licence GitHub detects on the repository's default branch (spdx null means no licence file, so the code is not licensed for reuse; license null means not looked up yet). declarations counts what the authors declared (generated names left out); theorems counts all theorem constants inspected by the axiom audit, including generated helpers. paper_mapping contains author scope and commit-pinned source links when supplied. build_seconds times lake build alone, and history lists every check, oldest first. Fields added later are null on older checks."
        );
        let mut data = json!({"schema":1,"generated":self.built,"about":about});
        data["papers"] = V::Object(papers.into_iter().map(|(k, v)| (k.into(), v)).collect());
        data
    }
    fn feed(&self, source: &str, data: &[&V], index: &V) -> Result<String> {
        let base = self.base;
        let mut rows = vec![];
        for source_data in data {
            for (_, e) in source_data["papers"].pairs() {
                for r in e["repos"].list() {
                    rows.push((r.s("checked_at"), e, r))
                }
            }
        }
        rows.sort_by_key(|row| std::cmp::Reverse(row.0));
        let mut items = vec![];
        let merge = index.pairs().next().is_some();
        for (when, e, r) in rows.into_iter().take(60) {
            let Ok(published) = timestamp(when) else {
                continue;
            };
            let key = if source == "all" {
                fallback(e.s("source"), "arxiv")
            } else {
                source
            };
            let source_name = if key == "arxiv" { "arXiv" } else { "Hexagon" };
            let desc = format!(
                r###"<p>{} ({source_name}:{})</p><p>{}: {}</p><p>Code licence: {}</p><p><a href="{}">{source_name}</a> · <a href="{}">code</a> · <a href="{}">evidence</a></p>"###,
                esc(e.s("title")),
                esc(e.s(key)),
                esc(r.s("repo")),
                esc(r.s("label")),
                esc(licenses::label(&r["license"])),
                esc(e.s("url")),
                esc(r.s("url")),
                esc(r.s("page"))
            );
            let mut item = format!(
                r###"<item><title>{}</title><link>{}</link><guid isPermaLink="false">lean:{}{}:{}:{}</guid><pubDate>{}</pubDate><description>{}</description></item>"###,
                esc(format!("{}: {}", r.s("label"), e.s("title"))),
                esc(r.s("page")),
                if key == "arxiv" { "" } else { "hexagon:" },
                esc(e.s(key)),
                esc(r.s("repo")),
                esc(when),
                published,
                esc(desc)
            );
            if merge {
                item = item.replace("&quot;", "\"").replace("&#x27;", "'") + "\n"
            }
            items.push((DateTime::parse_from_rfc3339(when)?, item))
        }
        for (id, e) in index.pairs() {
            let r = &e["result"];
            let (source, versioned_id) = artifacts::parse_id(id)?;
            let title = format!(
                "{}: {} source {versioned_id}",
                label(r),
                artifacts::source_name(id)
            );
            let guid = format!("lean:{source}-source:{versioned_id}:{}", r.s("checked_at"));
            let description = format!(
                "Independent Lean archive build; SHA-256: {}.",
                fallback(r.s("archive_sha256"), "unavailable")
            );
            items.push((DateTime::parse_from_rfc3339(r.s("checked_at"))?,format!(r#"<item><title>{}</title><link>{}</link><guid isPermaLink="false">{guid}</guid><pubDate>{}</pubDate><description>{description}</description></item>"#,xml(&title),xml(e.s("page")),timestamp(r.s("checked_at"))?)));
        }
        if merge {
            items.sort_by_key(|x| std::cmp::Reverse(x.0))
        }
        let items = items
            .into_iter()
            .take(60)
            .map(|(_, text)| text)
            .collect::<Vec<_>>()
            .join(if merge { "" } else { "\n" });
        let feed_path = match source {
            "arxiv" => "lean/feed.xml",
            "hexagon" => "lean/hexagon-feed.xml",
            _ => "feed.xml",
        };
        let built = chrono::NaiveDateTime::parse_from_str(&self.built, "%Y-%m-%d %H:%M UTC")?
            .and_utc()
            .format("%a, %d %b %Y %H:%M:%S %z")
            .to_string();
        let mut feed = format!(
            r###"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:atom="http://www.w3.org/2005/Atom">
<channel>
<title>Paperlane: {}Lean build results</title>
<link>{}/lean.html</link>
<atom:link href="{}/{feed_path}" rel="self" type="application/rss+xml"/>
<description>Build results for Lean projects linked from {} papers, newest check first.</description>
<language>en</language>
<lastBuildDate>{}</lastBuildDate>
{}
</channel>
</rss>
"###,
            if source == "hexagon" { "Hexagon " } else { "" },
            esc(base),
            esc(base),
            if source == "all" {
                "arXiv and Hexagon"
            } else {
                source
            },
            built,
            items
        );
        if merge {
            feed = feed
                .replace(
                    r#"<?xml version="1.0" encoding="UTF-8"?>"#,
                    "<?xml version='1.0' encoding='utf-8'?>",
                )
                .replace(
                    r#"<rss version="2.0" xmlns:atom="http://www.w3.org/2005/Atom">"#,
                    r#"<rss xmlns:atom="http://www.w3.org/2005/Atom" version="2.0">"#,
                )
                .replace(
                    r#"type="application/rss+xml"/>"#,
                    r#"type="application/rss+xml" />"#,
                )
                .replace("\n</channel>\n</rss>\n", "</channel>\n</rss>\n");
        }
        Ok(feed)
    }
    #[allow(clippy::too_many_arguments)]
    fn lean_site(
        &self,
        results: &V,
        days: &[V],
        hex_days: &[V],
        entries: &[Entry],
        kept: &HashSet<String>,
        licences: &V,
        history: &V,
        archives: &V,
    ) -> Result<Vec<String>> {
        let papers = matched(entries, results);
        let mut paths = vec![];
        for (key, r) in results.pairs() {
            self.evidence(key, r, &history[key])?;
            self.write(format!("lean/{key}.svg"), badge::svg(r))?;
            self.write(
                format!("lean/{key}.json"),
                spaced(&badge::endpoint(r)) + "\n",
            )?;
            self.write(
                format!("lean/{key}.html"),
                self.repo_html(
                    r,
                    papers
                        .get(key.as_str())
                        .map(Vec::as_slice)
                        .unwrap_or_default(),
                    kept,
                    &licences[r.s("repo")],
                    &history[key],
                    key,
                ),
            )?;
            paths.push(format!("lean/{key}.html"))
        }
        paths.sort();
        paths.insert(0, "lean.html".into());
        self.write("lean.html", self.lean_index(results, &papers))?;
        let arxiv = self.by_source("arxiv", days, results, licences, history);
        let hex = self.by_source("hexagon", hex_days, results, licences, history);
        for (source, prefix, data) in [("arxiv", "", &arxiv), ("hexagon", "hexagon-", &hex)] {
            self.write(format!("lean/{prefix}papers.json"), pretty(data)?)?;
            self.write(
                format!("lean/{prefix}feed.xml"),
                self.feed(source, &[data], &V::Null)?,
            )?;
            for (id, e) in data["papers"].pairs() {
                if let Some(best) = e["repos"].list().iter().min_by_key(|r| rank(r)) {
                    self.write(
                        format!("lean/{source}/{}.svg", id.replace('/', "-")),
                        badge::svg(best),
                    )?
                }
            }
        }
        let index = self.artifact_site(archives, &mut paths)?;
        self.write("feed.xml", self.feed("all", &[&arxiv, &hex], &index)?)?;
        Ok(paths)
    }
    fn artifact_site(&self, archives: &V, paths: &mut Vec<String>) -> Result<V> {
        let mut index = json!({});
        let base = self.base;
        for (identifier, observations) in archives.pairs() {
            let Some(r) = observations.list().last() else {
                continue;
            };
            let report = artifacts::report_path(identifier);
            let slug = artifacts::slug(identifier);
            let (source, versioned_id) = artifacts::parse_id(identifier)?;
            let label = artifacts::source_name(identifier);
            let prefix = "../../../";
            let mut records = vec![];
            let mut path = String::new();
            for observation in observations.list() {
                let (receipt, content) = artifacts::receipt(identifier, observation);
                self.write(&receipt, content)?;
                self.citation(
                    &receipt,
                    observation,
                    &format!("{label} {versioned_id}"),
                    &report,
                )?;
                let mut record = observation.clone();
                record.extend_fields(receipt_urls(base, &receipt, observation));
                records.push(record);
                path = receipt;
            }
            let current = records.last().unwrap();
            let mut facts = vec![
                ("result", esc(lc::label(r, false))),
                (
                    "source",
                    format!(
                        r###"<a href="{}">versioned {label} source archive</a>"###,
                        esc(r.s("source_url"))
                    ),
                ),
                (
                    "SHA-256",
                    format!(
                        "<code>{}</code>",
                        esc(fallback(r.s("archive_sha256"), "unavailable"))
                    ),
                ),
                ("folder", esc(fallback(r.s("path"), "root"))),
                ("Lean", esc(fallback(r.s("toolchain"), "unknown"))),
                ("Mathlib", esc(fallback(r.s("mathlib"), "unknown"))),
                ("checked", esc(r.s("checked_at"))),
                (
                    "record",
                    format!(
                        r###"<a href="{}">immutable JSON</a>"###,
                        current.s("record_url")
                    ),
                ),
            ];
            let mut detail = String::new();
            let mut log = String::new();
            if r.has("run") {
                facts.push((
                    "run",
                    format!(r###"<a href="{}">build run</a>"###, esc(r.s("run"))),
                ));
                log = format!(r#" · <a href="{}">Build log ↗</a>"#, esc(r.s("run")))
            }
            if r.has("detail") {
                facts.push(("detail", esc(lc::reported_detail(r))));
                detail = format!(
                    r###"<p class="result-error">{}</p>"###,
                    esc(lc::reported_detail(r))
                )
            }
            if compiled(r) {
                facts.push(("axioms", axioms_html(r)))
            }
            let summary = facts_html(facts);
            let history_links = records
                .iter()
                .rev()
                .map(|h| {
                    format!(
                        r###"<li>{} · {} · <a href="{}">record</a></li>"###,
                        esc(h.s("checked_at")),
                        esc(lc::label(h, false)),
                        h.s("record_url")
                    )
                })
                .collect::<String>();
            let badge_url = format!("{base}/lean/artifacts/{source}/{slug}.svg");
            let markdown = format!(
                "[![Paperlane Lean: {}]({badge_url})]({base}/{report})",
                badge::value(r)
            );
            let body = format!(
                r###"<div class="wrap prose lean-page simple-report"><header class="issue-head"><p class="kicker mono">{label} source files · {}</p><h1>{}.</h1><p class="lede small">{}</p></header><section class="simple-result">{}<div class="badge-actions"><img src="{slug}.svg" alt="{}"><button type="button" class="btn ghost" data-copy-from="#source-snippet">Copy badge</button>{}<button type="button" class="link mono" data-share="source-build">Share</button></div><pre id="source-snippet" hidden>{}</pre><p class="faint mono">Checked {} · <a href="{}">Source files ↗</a>{}</p></section><details class="technical-panel" data-panel="details"><summary>Full check details</summary><dl class="facts">{summary}</dl>{}{}<h2>Check history</h2><ul>{history_links}</ul><p>The recorded SHA-256 identifies the exact archive used for the check.</p></details></div>"###,
                esc(versioned_id),
                esc(simple_status(r.s("status"))),
                esc(status_sentence(r.s("status"))),
                detail,
                esc(badge::value(r)),
                citation_link(&path, r, prefix),
                esc(markdown),
                esc(date(r)),
                esc(r.s("source_url")),
                log,
                theorem_count_html(r),
                theorem_report_html(r)
            );
            let desc = format!(
                "Lean build of {label} {versioned_id} source files · {}. Inspect the archive checksum and build evidence.",
                result_status(r)
            );
            let metadata = structured_data(
                "WebPage",
                json!({"name":format!("{label} source build {versioned_id}"),"url":format!("{base}/{report}"),"citation":current["record_url"]}),
            ) + &json_link(current.s("record_url"));
            self.write(
                &report,
                self.page(
                    &format!("{label} source build {versioned_id} · Paperlane"),
                    &body,
                    prefix,
                    &desc,
                    "lean-repo",
                    "",
                    &report,
                    metadata,
                ),
            )?;
            self.write(Path::new(&report).with_extension("svg"), badge::svg(r))?;
            index[identifier] = json!({(source):versioned_id,"source":source,"page":format!("{base}/{report}"),"badge":badge_url,"result":current,"history":records});
            paths.push(report)
        }
        let mut output = json!({"schema":1});
        output["builds"] = index;
        self.write("lean/source-builds.json", pretty(&output)?)?;
        Ok(output["builds"].take())
    }
}
fn summary(mappings: &V) -> String {
    let rows = mappings
        .list()
        .iter()
        .filter(|m| m.has("current_version"))
        .flat_map(|m| m["results"].list())
        .collect::<Vec<_>>();
    if rows.is_empty() {
        return String::new();
    }
    let found = rows
        .iter()
        .filter(|row| row["declaration_found"] == true)
        .count();
    if found == 0 {
        return "Mapped declarations have not been confirmed in the displayed report.".into();
    }
    let noun = if rows.len() == 1 {
        "declaration"
    } else {
        "declarations"
    };
    format!(
        "{found} of {} mapped {noun} found in the compiled report.",
        rows.len()
    )
}
fn paper_projects(p: &V, results: &V) -> String {
    let prefix = "../";
    let mut rows = String::new();
    for g in github(p).iter().chain(
        p.get("source_artifact")
            .filter(|_| p.has("source_artifact")),
    ) {
        let archive = !g.has("repo");
        let (name, code, result, fallback) = if archive {
            (
                "Paper source archive",
                g.s("url").to_owned(),
                &g["result"],
                "source-only",
            )
        } else {
            let repo = g.s("repo");
            (
                repo,
                format!("https://github.com/{repo}"),
                lc::linked_result(g, results).unwrap_or(&V::Null),
                project_status(g, results),
            )
        };
        let status = result.s("status");
        let (status, verdict, actions, mut detail, date) = if !result.is_null() {
            let report = if archive {
                prefix.to_owned() + &artifacts::report_path(result.s("artifact_id"))
            } else {
                format!("{prefix}lean/{}.html", report_key(g))
            };
            let svg = report.trim_end_matches(".html").to_string() + ".svg";
            let mut actions = format!(r###"<a href="{}">View build report →</a>"###, esc(&report));
            actions += &format!(
                r###"<button class="link mono" data-copy-badge="{}" data-report="{}">Copy badge</button>"###,
                esc(svg),
                esc(report)
            );
            let record = if result.has("artifact_id") {
                artifacts::receipt(result.s("artifact_id"), result)
            } else {
                lc::evidence_record(name, result, false)
            };
            actions += &citation_link(&record.0, result, prefix);
            let mut detail = String::new();
            if matches!(status, "fails" | "error" | "timeout") {
                detail = format!(
                    r###"<p class="result-error">{}. {}</p>"###,
                    esc(label(result)),
                    esc(lc::reported_detail(result))
                )
            }
            if result_status(result) == "Partial check passed" {
                detail = format!(
                    r###"<p class="progress-return">{}</p>"###,
                    esc(lc::reported_detail(result))
                )
            }
            detail += &build_errors_html(result);
            if !archive {
                let text = summary(&mapping(result, p));
                if !text.is_empty() {
                    detail += &format!(
                        r###"<p class="result-note">{} See the formalization details below for scope and source links.</p>"###,
                        esc(text)
                    )
                }
            }
            (
                status,
                result_status(result),
                actions,
                detail,
                format!(
                    r###"<span class="mono faint">Checked {}</span>"###,
                    esc(date(result))
                ),
            )
        } else {
            (
                fallback,
                simple_status(fallback),
                format!(r#"<a href="{}">View source ↗</a>"#, esc(&code)),
                String::new(),
                String::new(),
            )
        };
        if status == "unmatched" {
            detail=r#"<p class="result-note">We could not match a check to this paper’s revision and project folder.</p>"#.into()
        }
        rows += &format!(
            r###"<li><div><a href="{}" class="project-name">{}</a><span class="status-pill {status}">{}</span></div>{detail}<div class="request-actions">{actions}{date}</div></li>"###,
            esc(code),
            esc(name),
            esc(verdict)
        );
    }
    if rows.is_empty() {
        "<p>We have not located a public Lean project for this paper yet.</p>".into()
    } else {
        format!(r#"<ul class="request-projects paper-projects">{rows}</ul>"#)
    }
}
fn archive_status(artifact: &V) -> String {
    if artifact.has("result") {
        label(&artifact["result"])
    } else if artifacts::project_path(artifact).is_some() {
        "awaiting archive check".into()
    } else {
        "Lake project not located".into()
    }
}
fn catalogue_links(p: &V, results: &V) -> String {
    let prefix = "../";
    let mut parts = String::new();
    for g in github(p) {
        let repo = g.s("repo");
        let state = project_status(g, results);
        let (status, path) = match lc::linked_result(g, results) {
            Some(r) => (label(r), format!("{prefix}lean/{}.html", report_key(g))),
            None => (
                simple_status(state).into(),
                format!("https://github.com/{repo}"),
            ),
        };
        let older = if g.has("linked_version") && g["linked_version"] != p["version"] {
            format!(
                r###" <span class="faint">linked in v{}</span>"###,
                g["linked_version"]
            )
        } else {
            String::new()
        };
        let mut provenance = String::new();
        if g.has("discovery_url") && signals::github_repo(g.s("discovery_url")).is_some() {
            provenance = format!(
                r###" <a class="mono faint" href="{}">{}</a>"###,
                esc(g.s("discovery_url")),
                esc(fallback(g.s("discovery"), "paper link"))
            )
        } else if g.has("discovery") {
            provenance = format!(
                r###" <span class="mono faint">{}</span>"###,
                esc(g.s("discovery"))
            )
        }
        if g.has("linked_revision") {
            provenance += &format!(
                r###" <span class="mono faint">cites {}</span>"###,
                esc(short(g.s("linked_revision"), 12))
            )
        }
        parts += &format!(
            r###"<li><a href="{}" class="catalog-repo mono">{}</a>{} <span class="status-pill {state}">{}</span>{}</li>"###,
            esc(path),
            esc(repo),
            older,
            esc(status),
            provenance
        )
    }
    if !parts.is_empty() {
        parts = format!(r#"<ul class="catalog-repos">{parts}</ul>"#)
    }
    if p.has("source_artifact") {
        let a = &p["source_artifact"];
        let source = source_name(p);
        let link = if a.has("result") {
            format!(
                r###"<a href="{prefix}{}">{source} source build report</a>"###,
                artifacts::report_path(a["result"].s("artifact_id"))
            )
        } else {
            format!(
                r#"<a href="{}">{source} source archive</a>"#,
                esc(a.s("url"))
            )
        };
        parts += &format!(
            r###"<p class="mono faint">{link} · {} Lean files · <span class="status-pill {}">{}</span></p>"###,
            count(a.n("lean_files")),
            fallback(a["result"].s("status"), "queued"),
            esc(archive_status(a))
        )
    }
    if parts.is_empty() {
        parts += r#"<p class="mono faint">Lean mentioned · repository not yet located</p>"#
    }
    parts
}
fn paper_note(p: &V, reference: &str, states: &[&str]) -> String {
    if states.contains(&"unlocated") || states.contains(&"unmatched") {
        let question = if states.contains(&"unlocated") {
            "Know where the Lean code is?"
        } else {
            "Know which revision and folder to check?"
        };
        let body = format!(
            r###"Paper: {}
Version: {}

Public repository link:
Commit or tag, if known:
Lean project folder, if nested:
Where the paper and code are linked (e.g. README):
"###,
            p["links"].s("abs"),
            reference
        );
        let url = github_issue(&format!("Lean code for {reference}"), &body);
        format!(
            r###"<p id="code" class="result-note">{question} <a href="{}" data-code-suggestion>Suggest it in a public GitHub issue ↗</a></p>"###,
            esc(url)
        )
    } else if states.contains(&"builds") {
        r#"<p class="faint result-note">A green badge means the Lean project built successfully. Open the report for proof gaps, assumptions and the exact code checked.</p>"#.into()
    } else {
        String::new()
    }
}
fn paper_mappings(p: &V, base: &str, results: &V) -> (String, String) {
    let mut html = String::new();
    let mut md = vec![];
    for g in github(p) {
        let Some(r) = lc::linked_result(g, results) else {
            continue;
        };
        let report = fallback(g.s("project_key"), r.s("repo"));
        let (scope, results) = mapping_sections(r, p, &format!("../lean/{report}.html"), true);
        html += &scope;
        if !results.is_empty() {
            html += &format!(
                r###"<section class="paper-correspondence"><h2>Numbered results in Lean</h2><p>Author-documented correspondence. Source links open the checked revision; a compiled lookup is reported separately.</p>{results}</section>"###
            )
        }
        for m in mapping(r, p)
            .list()
            .iter()
            .filter(|m| m.has("current_version"))
        {
            if m.has("scope") {
                md.extend([
                    String::new(),
                    "## Author’s formalization scope".into(),
                    m.s("scope").into(),
                ])
            }
            if m.has("results") {
                md.extend([
                    String::new(),
                    "## Author-documented Lean correspondence".into(),
                    String::new(),
                ]);
                for row in m["results"].list() {
                    let d = row.s("declaration");
                    let mut url = row.s("source_url").to_owned();
                    if url.is_empty() && row.has("declaration_found") {
                        url = format!("{base}/lean/{report}.html#theorem-{}", quote(d))
                    }
                    let link = if url.is_empty() {
                        format!("`{d}`")
                    } else {
                        format!("[{}]({url})", d)
                    };
                    let mut line = format!("- {}: {link}", row.s("label"));
                    if row.has("note") {
                        line += &format!(" ({})", row.s("note"))
                    }
                    md.push(line)
                }
            }
            if m.has("reference") && r.has("commit") {
                md.push(format!(
                    "- Source documentation: https://github.com/{}/blob/{}/{}",
                    r.s("repo"),
                    r.s("commit"),
                    m.s("reference")
                ))
            }
        }
    }
    (html, md.join("\n"))
}
fn labels(p: &V, results: &V) -> Vec<&'static str> {
    let mut labels: Vec<_> = github(p)
        .iter()
        .map(|g| {
            lc::linked_result(g, results)
                .map(result_status)
                .unwrap_or_else(|| simple_status(project_status(g, results)))
        })
        .collect();
    if p.has("source_artifact") {
        let a = &p["source_artifact"];
        labels.push(if a.has("result") {
            result_status(&a["result"])
        } else {
            simple_status("source-only")
        })
    }
    labels
}
fn status_badges(states: &[&str], labels: &[&str]) -> String {
    let mut seen = HashSet::new();
    let mut out = String::new();
    let pairs = states
        .iter()
        .enumerate()
        .map(|(i, &s)| {
            (
                s,
                labels.get(i).copied().unwrap_or_else(|| simple_status(s)),
            )
        })
        .collect::<Vec<_>>();
    for &(s, l) in &pairs {
        if !seen.insert((s, l)) {
            continue;
        }
        let n = pairs.iter().filter(|&&v| v == (s, l)).count();
        out += &format!(
            r###"<span class="status-pill {}">{}{}</span>"###,
            esc(s),
            esc(l),
            if n > 1 {
                format!(" ×{n}")
            } else {
                String::new()
            }
        )
    }
    out
}
fn catalogue_cards(entries: &[Entry], results: &V) -> Vec<V> {
    let mut rows = vec![];
    for (p, day) in entries {
        let states = statuses(p, results);
        let labels = labels(p, results);
        let label = source_name(p);
        let mut search = format!(
            "{} {} {}v{}",
            p.s("title"),
            p.s("id"),
            p.s("id"),
            version(p)
        );
        for term in p["authors"]
            .strings()
            .into_iter()
            .chain(p["categories"].strings())
            .chain(github(p).iter().map(|g| g.s("repo")))
        {
            search.push(' ');
            search += term
        }
        let mut checked_at = "";
        let mut projects = vec![];
        for g in github(p) {
            if let Some(r) = lc::linked_result(g, results) {
                checked_at = checked_at.max(r.s("checked_at"));
                projects.push(g.s("repo").to_lowercase())
            }
        }
        if p["source_artifact"].has("result") {
            checked_at = checked_at.max(p["source_artifact"]["result"].s("checked_at"));
            projects.push(artifacts::paper_id(p))
        }
        let date_label = if checked_at.is_empty() {
            format!("Found {day}")
        } else {
            format!("Checked {}", short(checked_at, 10))
        };
        let authors = authors_text(p, 3);
        let author_line = if authors.is_empty() {
            String::new()
        } else {
            format!(r###"<p class="card-authors">{}</p>"###, esc(authors))
        };
        let content = format!(
            r###"<article class="catalog-row simple-row"><div class="simple-title"><p class="catalog-meta mono">{label} · {}</p><h2><a href="p/{}.html">{}</a></h2>{author_line}</div><div class="card-status" aria-label="Lean project results">{}</div></article>"###,
            esc(date_label),
            slug(p),
            tex_text(p.s("title")),
            status_badges(&states, &labels)
        );
        rows.push(json!({"page":format!("p/{}.html",slug(p)),"example":labels.len()==1&&labels[0]==simple_status(states[0]),"source":source(p),"id":p["id"],"version":version(p),"status":states,"search":search.to_lowercase(),"html":content,"checked_at":checked_at,"listed":day,"projects":projects}));
    }
    rows.sort_by(|a, b| {
        (b.s("checked_at"), b.s("listed")).cmp(&(a.s("checked_at"), a.s("listed")))
    });
    rows
}
fn examples(checked: &[&V]) -> String {
    let mut links = String::new();
    for (state, preferred) in [
        ("builds", "hexagon:2612.08245"),
        ("sorry", "hexagon:2612.06327"),
        ("fails", "arxiv:2611.09157"),
    ] {
        let mut options = checked.iter().filter(|r| {
            r.has("example") && r["status"].list().len() == 1 && r["status"][0] == state
        });
        if let Some(row) = options
            .clone()
            .find(|r| ident(r) == preferred)
            .or_else(|| options.next())
        {
            links += &format!(
                r###"<a class="status-pill {state}" data-example="{state}" href="{}">{} ↗</a>"###,
                esc(row.s("page")),
                simple_status(state)
            )
        }
    }
    if links.is_empty() {
        links
    } else {
        format!(
            r#"<nav class="check-examples" aria-label="Published examples"><span>Open an example</span>{links}</nav>"#
        )
    }
}
fn index_data(entries: &[Entry], results: &V, requested: &V) -> V {
    let mut papers = json!({});
    for (p, _) in entries {
        let mut projects = vec![];
        for g in github(p) {
            let repo = g.s("repo");
            let key = report_key(g);
            let r = lc::linked_result(g, results).unwrap_or(&V::Null);
            let ok = !r.is_null();
            let mappings = if ok { mapping(r, p) } else { V::Null };
            let scope = mappings
                .list()
                .iter()
                .find(|m| m.has("current_version") && m.has("scope"))
                .map(|m| &m["scope"]);
            let detail = if ok && !r["detail"].is_null() {
                Some(lc::reported_detail(r))
            } else {
                None
            };
            projects.push(json!({"name":repo,"status":project_status(g,results),"scope":scope,"report":if ok{format!("lean/{key}.html")}else{format!("https://github.com/{repo}")},"badge":ok.then(||format!("lean/{key}.svg")),"label":ok.then(||result_status(r)),"detail":detail,"checked_at":r["checked_at"],"custom_build":r["custom_build"],"project_path":r["path"],"build_targets":r["build_targets"],"build_errors":r["build_errors"]}))
        }
        if p.has("source_artifact") {
            let a = &p["source_artifact"];
            let r = &a["result"];
            let ok = a.has("result");
            let report = if ok {
                artifacts::report_path(r.s("artifact_id"))
            } else {
                a.s("url").into()
            };
            let detail = if ok && !r["detail"].is_null() {
                Some(lc::reported_detail(r))
            } else {
                None
            };
            projects.push(json!({"name":"Paper source files","status":fallback(r.s("status"),"source-only"),"report":report,"badge":ok.then(||report.trim_end_matches(".html").to_string()+".svg"),"detail":detail,"checked_at":r["checked_at"]}))
        }
        papers[ident(p)] = json!({"title":p["title"],"version":version(p),"page":format!("p/{}.html",slug(p)),"url":p["links"]["abs"],"projects":projects,"statuses":statuses(p,results)})
    }
    let mut data = json!({});
    data["papers"] = papers;
    data.extend_fields(paper_requests::public_data(requested));
    data
}
impl Site<'_> {
    fn paper(&self, p: &V, results: &V) -> Result<()> {
        let base = self.base;
        let source = source_name(p);
        let id = p.s("id");
        let title = p.s("title");
        let uri = p["links"].s("abs");
        let reference = format!("{}v{}", ident(p), version(p));
        let path = format!("p/{}.html", slug(p));
        let correction = correction_url(&reference, &format!("{base}/{path}"), "");
        let check = format!("../check.html?paper={}", quote(&reference));
        let states = statuses(p, results);
        let (mapped, mapped_md) = paper_mappings(p, base, results);
        let body = format!(
            r###"<div class="wrap prose paper-report"><header class="issue-head"><p class="kicker mono">{source} · {}v{}</p><h1>{}</h1><p class="authors">{}</p><p class="mono"><a href="{}">Read paper ↗</a> · <button type="button" class="link mono" data-share="paper">share</button> · <a href="{}">Report a correction ↗</a></p></header>
<section class="simple-result"><div class="result-heading"><h2>Lean check</h2></div>{}<a class="btn ghost" href="{check}" data-run-paper-check="{}">Run a fresh check</a>{}</section>
<details class="technical-panel" data-panel="formalization"><summary>More about the formalization</summary>{}{}<p><a href="{}.md">Paper and check details as Markdown</a> · <a href="../lean/v1/{}/{}.json">Paper JSON</a></p></details></div>"###,
            esc(id),
            version(p),
            tex_text(title),
            esc(authors_text(p, 12)),
            esc(uri),
            esc(correction),
            paper_projects(p, results),
            esc(&reference),
            paper_note(p, &reference, &states),
            catalogue_links(p, results),
            mapped,
            slug(p),
            p.s("source"),
            anchor(p)
        );
        let json_url = format!("{base}/lean/v1/{}/{}.json", p.s("source"), anchor(p));
        let mut seen = HashSet::new();
        let mut labels = labels(p, results);
        if p.has("source_artifact") && !p["source_artifact"].has("result") {
            labels.pop();
        }
        labels.retain(|v| seen.insert(*v));
        let verdict = if labels.is_empty() {
            simple_status(states[0]).into()
        } else {
            labels.join(", ")
        };
        let desc = format!("Lean check for {reference} · {verdict}. {title}");
        let authors = p["authors"]
            .strings()
            .iter()
            .map(|a| json!({"@type":"Person","name":a}))
            .collect::<Vec<_>>();
        let mut metadata = structured_data(
            "WebPage",
            json!({"url":format!("{base}/{path}"),"name":format!("Lean check for {title} ({reference})"),"about":{"@type":"ScholarlyArticle","headline":title,"identifier":reference,"url":uri,"author":authors},"relatedLink":json_url,"description":desc}),
        ) + &json_link(&json_url)
            + &alternate(&format!("{base}/p/{}.md", slug(p)), "text/markdown");
        if !states.iter().any(|s| lc::STATUSES.contains(s)) {
            metadata += NOINDEX
        }
        self.write(
            &path,
            self.page(
                &format!("{title} · {reference} · Lean check · Paperlane"),
                &body,
                "../",
                &desc,
                "single",
                "",
                &path,
                metadata,
            ),
        )?;
        let mut links = vec![];
        for g in github(p) {
            let repo = g.s("repo");
            if let Some(r) = lc::linked_result(g, results) {
                let receipt = lc::evidence_record(repo, r, false).0;
                links.push(format!("- [{repo}]({base}/lean/{}.html) · {} · {} · `{}` · [Build receipt]({base}/{receipt})",report_key(g),label(r),r.s("checked_at"),fallback(r.s("commit"),"revision unavailable")))
            } else {
                links.push(format!(
                    "- [{repo}](https://github.com/{repo}) · {}",
                    simple_status(project_status(g, results))
                ))
            }
        }
        if p.has("source_artifact") {
            let a = &p["source_artifact"];
            let r = &a["result"];
            let report = if a.has("result") {
                format!("{base}/{}", artifacts::report_path(r.s("artifact_id")))
            } else {
                a.s("url").into()
            };
            links.push(format!(
                "- [{source} source archive]({report}): {} Lean files, {}.",
                a["lean_files"],
                archive_status(a)
            ));
            if a.has("result") {
                let receipt = artifacts::receipt(r.s("artifact_id"), r).0;
                links.push(format!(
                    "  - [Archive receipt]({base}/{receipt}) · {}",
                    r.s("checked_at")
                ))
            }
        }
        let md = format!(
            "# {title}\n\n- Paper: {uri}\n- Authors: {}\n- [Public report]({base}/{path}) · [Paper JSON]({json_url})\n\n## Lean projects\n{}\n\nA build records compilation at the checked revision. The correspondence to the paper requires separate review.\n{mapped_md}\n\n{}\n",
            p["authors"].strings().join(", "),
            fallback(
                &links.join("\n"),
                "Lean mentioned, repository not yet located."
            ),
            p.s("abstract")
        );
        self.write(format!("p/{}.md", slug(p)), md)
    }
    fn home(&self, cards: &[V]) -> Result<Vec<String>> {
        let checked = cards
            .iter()
            .filter(|row| row.has("checked_at"))
            .collect::<Vec<_>>();
        let (mut recent, mut repeated, mut seen) = (vec![], vec![], HashSet::new());
        for row in &checked {
            let projects = row["projects"].strings();
            if !projects.is_empty() && projects.iter().all(|p| seen.contains(p)) {
                repeated.push(row.s("html"));
                continue;
            }
            seen.extend(projects);
            recent.push(row.s("html"));
            if recent.len() == 3 {
                break;
            }
        }
        let recent = recent
            .into_iter()
            .chain(repeated)
            .take(3)
            .collect::<String>();
        let action = "check.html";
        let form = format!(
            r###"<form class="paper-check-form" action="{action}" method="get" data-paper-check>
<label class="sr" for="paper-link">arXiv or Hexagon paper link</label>
<div class="paper-check-field"><input id="paper-link" name="paper" type="text" placeholder="Paste a paper link" required autocomplete="off" spellcheck="false"><button type="submit">Check paper <span aria-hidden="true">→</span></button></div>
<p class="check-form-error" aria-live="polite" hidden></p></form>"###
        );
        let body = format!(
            r###"<div class="wrap check-home"><section class="paper-hero">
<h1>Mathematics,<br><em>put to the test.</em></h1>
<p class="hero-desc">We look for Lean code in maths papers on arXiv and Hexagon and check that it runs.</p>
{}
<p class="form-hint">Free, no account needed. See a published result instantly or start a new check.</p>
<p id="queue-note" class="form-hint" role="status" hidden></p>
{}
<p class="daily-note mono"><span class="live-dot"></span> Checking papers every day <span>·</span> <a href="checks.html">{} papers checked</a></p></section>
<section class="home-recent"><div class="recent-heading"><h2>Recently checked</h2><a class="mono" href="checks.html">See all checks →</a></div>{}</section></div>"###,
            form,
            examples(&checked),
            count(checked.len()),
            fallback(&recent, "<p>Results will appear as checks finish.</p>")
        );
        self.write("index.html",self.page("Paperlane · Lean build checks for arXiv and Hexagon",&body,"","Find the Lean code behind a mathematics paper. Check whether it builds, inspect proof gaps and cite a dated result for the exact revision.","home","home","",String::new()))?;
        let first = checked
            .iter()
            .take(20)
            .map(|row| row.s("html"))
            .collect::<String>();
        let body = format!(
            r###"<div class="wrap catalog"><header class="issue-head"><h1>Recent <em>checks.</em></h1><p class="lede small">New results from arXiv and Hexagon. <a href="labs.html">OpenAI and Anthropic checks →</a></p></header>
<div class="catalog-controls"><label class="catalog-search"><span class="sr">Search papers</span><input id="catalog-q" type="search" placeholder="Search by title, author, paper ID or repository" autocomplete="off"></label>
<div class="catalog-filters mono"><label><span class="sr">Source</span><select id="catalog-source"><option value="">Both sources</option><option value="arxiv">arXiv</option><option value="hexagon">Hexagon</option></select></label><label><span class="sr">Result</span><select id="catalog-status"><option value="checked">Checked papers</option><option value="">All discovered papers</option><option value="builds">Builds</option><option value="sorry">Builds with gaps</option><option value="fails">Does not build</option><option value="timeout">Timed out</option><option value="error">Check incomplete</option><option value="queued">Waiting to check</option><option value="unmatched">No matching check</option><option value="source-only">Lean source files</option><option value="unlocated">Code not found</option></select></label><label><span class="sr">Sort</span><select id="catalog-sort"><option value="checks">Latest checks</option><option value="papers">Newest papers</option></select></label></div></div>
<div class="catalog-heading mono"><span id="catalog-count" aria-live="polite">{} papers</span><a href="index.html">Check a paper →</a></div>
<div id="catalog-list">{}</div><p id="catalog-empty" hidden>No matching papers. <a href="index.html" id="check-search-link">Look up a paper by its link.</a></p><button class="btn ghost" id="catalog-more"{}>Show more</button><noscript><p><a href="lean/catalogue.json">Full paper catalogue JSON</a></p></noscript><p class="catalog-end mono"><a href="lean.html">Browse by repository</a> · <a href="arxiv-checks-1.html">arXiv checks</a> · <a href="hexagon-checks-1.html">Hexagon checks</a> · <a href="feed.xml">RSS feed</a></p></div>"###,
            count(checked.len()),
            first,
            if checked.len() <= 20 { " hidden" } else { "" }
        );
        self.write(
            "checks.html",
            self.page(
                "Recent checks · Paperlane",
                &body,
                "",
                "Recent Lean build checks from arXiv and Hexagon.",
                "catalogue",
                "checks",
                "checks.html",
                String::new(),
            ),
        )?;
        self.write("check.html",self.page("Check a paper · Paperlane",&format!(r###"<div class="wrap check-page"><section id="paper-check-result" class="request-result" aria-live="polite" hidden></section><div class="check-entry"><header class="issue-head"><h1>Check a paper.</h1><p class="lede small">Find and check the Lean code behind a paper.</p></header><p class="check-another-label" hidden>Check another paper</p>{}</div><noscript><p><a href="checks.html">Browse existing checks</a>.</p></noscript></div>"###,form),"","Request a Lean check for an arXiv or Hexagon paper.","check-page","home","check.html",String::new()))?;
        self.write("about.html",self.page("About · Paperlane",&format!(r###"<div class="wrap prose about-simple"><header class="issue-head"><h1>Why Paperlane?</h1><p class="lede small">Good mathematics deserves work that readers can actually check.</p></header>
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
<details class="technical-panel" id="data"><summary>Data, technical details and integrations</summary><p>We record the exact source revision, Lean version, build status, theorem details, axioms and permanent receipts. The data is available under CC BY 4.0 and the code is open source.</p><p><a href="lean/catalogue.json">Paper catalogue JSON</a> · <a href="lean/papers.json">arXiv results</a> · <a href="lean/hexagon-papers.json">Hexagon results</a> · <a href="lean/source-builds.json">Source builds</a> · <a href="feed.xml">Lean RSS</a> · <a href="llms.txt">Agent guide</a></p><p>{ARXIV_THANKS} Hexagon metadata comes from its public API. <a href="{REPO}">Source code on GitHub</a>.</p></details></div>"###),"","How Paperlane checks Lean code from new maths papers.","about","about","about.html",String::new()))?;
        let mut paths = vec![];
        for (source, label) in [("arxiv", "arXiv"), ("hexagon", "Hexagon")] {
            let mut rows = checked
                .iter()
                .filter(|row| row["source"] == source)
                .collect::<Vec<_>>();
            rows.sort_by_key(|row| std::cmp::Reverse(row.s("id")));
            let pages = rows.len().div_ceil(75).max(1);
            for i in 1..=pages {
                let path = format!("{source}-checks-{i}.html");
                let pager = (1..=pages)
                    .map(|j| {
                        if j != i {
                            format!(r###"<a href="{source}-checks-{j}.html">{j}</a>"###)
                        } else {
                            format!(r###"<strong aria-current="page">{j}</strong>"###)
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                let title = format!("{label} papers with Lean checks · Page {i}");
                let body = format!(
                    r###"<div class="wrap"><header class="issue-head"><h1>{title}</h1><p>By paper ID · <a href="checks.html">Search both sources</a></p></header><nav class="check-pages" aria-label="Pages">{pager}</nav>"###
                ) + &rows
                    .iter()
                    .skip((i - 1) * 75)
                    .take(75)
                    .map(|row| row.s("html"))
                    .collect::<String>()
                    + &format!(
                        r###"<nav class="check-pages" aria-label="Pages">{pager}</nav></div>"###
                    );
                let desc = format!(
                    "Browse {label} Lean build results, project evidence and proof gaps. Page {i} of {}.",
                    pages
                );
                self.write(
                    &path,
                    self.page(
                        &format!("{title} · Paperlane"),
                        &body,
                        "",
                        &desc,
                        "directory",
                        "checks",
                        &path,
                        String::new(),
                    ),
                )?;
                paths.push(path)
            }
        }
        Ok(paths)
    }
}
fn copy_tree(src: &Path, dest: &Path) -> Result<()> {
    for entry in walkdir::WalkDir::new(src) {
        let e = entry?;
        let target = dest.join(e.path().strip_prefix(src)?);
        if e.file_type().is_dir() {
            fs::create_dir_all(target)?
        } else if e.file_type().is_file() {
            fs::copy(e.path(), target)?;
        }
    }
    Ok(())
}
fn incomplete_panel(groups: &BTreeMap<&str, Vec<&str>>, results: &V) -> String {
    if groups.is_empty() {
        return String::new();
    }
    let mut sections = String::new();
    for &(reason, label) in coverage::INCOMPLETE_REASONS {
        let Some(keys) = groups.get(reason) else {
            continue;
        };
        let mut links = String::new();
        for &key in keys {
            let r = &results[key];
            let mut name = r.s("repo").to_owned();
            if r.has("path") {
                name += " / ";
                name += r.s("path")
            }
            let revision = fallback(r.s("commit"), r.s("requested_commit"));
            if !revision.is_empty() {
                name += " · ";
                name += short(revision, 8)
            }
            links += &format!(
                r###"<li><a href="lean/{}.html">{}</a></li>"###,
                esc(key),
                esc(name)
            )
        }
        sections += &format!(
            "<details><summary>{} · {}</summary><ul>{}</ul></details>",
            esc(label),
            count(keys.len()),
            links
        )
    }
    let n = groups.values().map(Vec::len).sum();
    let title = if n == 1 {
        "Why was one project check incomplete?".into()
    } else {
        format!("Why were {} project checks incomplete?", count(n))
    };
    format!(
        r###"<details class="technical-panel incomplete-projects" id="incomplete-projects"><summary>{title}</summary>{}</details>"###,
        sections
    )
}
fn comparison_panel(comparisons: &V) -> String {
    let mut items = comparisons.pairs().collect::<Vec<_>>();
    if items.is_empty() {
        return String::new();
    }
    let flagged = items
        .iter()
        .filter(|(_, c)| c.has("possible_regression"))
        .count();
    items.sort_by_key(|(repo, c)| (!c.has("possible_regression"), repo.to_lowercase()));
    let mut rows = String::new();
    for (repo, c) in &items {
        let label = if c.has("possible_regression") {
            "Possible regression"
        } else {
            "Inconclusive"
        };
        rows += &format!(
            r###"<li><a href="lean/{}.html">{}</a><br>{label} · {} Last clean on {}.</li>"###,
            esc(repo),
            esc(repo),
            esc(c.s("explanation")),
            esc(date(c))
        )
    }
    format!(
        r###"<details class="technical-panel comparisons" id="comparisons"><summary>Changes since a clean build · {flagged} possible {} · {} inconclusive</summary><p>We flag failures or proof gaps on a different commit in the same project directory. Open a report to compare the evidence.</p><ul>"###,
        if flagged == 1 {
            "regression"
        } else {
            "regressions"
        },
        items.len() - flagged
    ) + &rows
        + "</ul></details>"
}
fn increment(obj: &mut V, key: &str, n: usize) {
    obj[key] = json!(obj.n(key) + n)
}
impl Site<'_> {
    fn dataset(&self, entries: &[Entry], results: &V, licences: &V) -> Result<Vec<String>> {
        let base = self.base;
        let mut rows = vec![];
        let mut records = HashMap::new();
        for (p, _) in entries {
            for g in github(p) {
                let Some(r) = lc::linked_result(g, results) else {
                    continue;
                };
                let repo = g.s("repo");
                let key = report_key(g);
                let record = records
                    .entry(key)
                    .or_insert_with(|| lc::evidence_record(repo, r, false).0);
                let custom = &r["custom_build"];
                rows.push(json!({"source":p["source"],"id":p["id"],"version":p["version"],"paper_url":p["links"]["abs"],"linked_version":g["linked_version"],
            "discovery":g["discovery"],"linked_revision":g["linked_revision"],"repo":repo,"url":format!("https://github.com/{repo}"),"path":r["path"],
            "commit":r["commit"],"checked_at":r["checked_at"],"status":r["status"],"label":label(r),"toolchain":r["toolchain"],"sorries":r["sorries"],
            "depends_on_sorry":r["depends_on_sorry"],"theorems":r["theorems"],"reason":r["reason"],"seconds":r["seconds"],
            "custom_scope":custom["scope"],"custom_outcome":custom["outcome"],"license":select(&licences[repo],&["spdx","url","checked_at"]),
            "page":format!("{base}/lean/{key}.html"),"record_url":format!("{base}/{record}")}));
            }
        }
        let key = |row: &V| {
            (
                row.s("source").to_owned(),
                row.s("id").to_owned(),
                row.s("repo").to_owned(),
            )
        };
        rows.sort_by_cached_key(key);
        let mut data = String::new();
        for row in &rows {
            writeln!(data, "{row}")?
        }
        self.write("lean/v1/builds.jsonl", &data)?;
        let dataset = self.out.join("lean/v1");
        let revision = env::var("PAPERLANE_DATA_REVISION")
            .ok()
            .filter(|s| !s.is_empty());
        let mut manifest = json!({"schema":1,"file":"builds.jsonl","sha256":format!("{:x}",Sha256::digest(data.as_bytes())),
    "rows":rows.len(),"repositories":rows.iter().map(|r|r.s("repo")).collect::<HashSet<_>>().len(),"bytes":data.len(),"base_url":base,"revision":revision,"bundle":"builds.zip"});
        manifest["downloads"] = coverage::snapshots(&dataset, &rows, &manifest["revision"])?;
        let mut files = vec![];
        let snapshots = Path::new("data/snapshots");
        if snapshots.is_dir() {
            copy_tree(snapshots, &dataset.join("snapshots"))?;
            for item in fs::read_dir(snapshots)? {
                let name = item?.file_name().to_string_lossy().into_owned();
                if name.ends_with(".zip") {
                    files.push(name)
                }
            }
            files.sort_by(|a, b| b.cmp(a));
            manifest["archives"] = json!(
                files
                    .iter()
                    .map(|s| format!("snapshots/{s}"))
                    .collect::<Vec<_>>()
            );
        }
        self.write(
            "lean/v1/manifest.json",
            crate::dump(&manifest, Some(2), true, false)? + "\n",
        )?;
        coverage::write_bundle(&dataset)?;
        Ok(files)
    }
    fn overview(
        &self,
        entries: &[Entry],
        results: &V,
        history: &V,
        archives: &V,
        snapshots: &[String],
    ) -> Result<()> {
        let base = self.base;
        let mut counts = json!({});
        let mut sources = json!({});
        let mut seen = BTreeSet::new();
        let mut receipts = HashSet::new();
        let mut checked_ids = HashSet::new();
        let mut outcomes = json!({"builds":0,"sorry":0,"fails":0,"timeout":0,"error":0});
        let mut first = BTreeMap::<String, usize>::new();
        let mut authors = json!({"schema":1,"authors":{},"papers":{}});
        for (p, _) in entries {
            let key = ident(p);
            let slug = slug(p);
            let mut projects = vec![];
            for g in github(p) {
                let repo = g.s("repo");
                let state = project_status(g, results);
                let r = lc::linked_result(g, results);
                let mut item = json!({"name":repo,"status":state,"label":r.map(result_status).unwrap_or_else(||simple_status(state))});
                if let Some(r) = r {
                    let k = report_key(g);
                    seen.insert(k);
                    item.extend_fields(json!({"report":format!("lean/{k}.html"),"badge":format!("lean/{k}.svg"),"commit":r["commit"],"checked_at":r["checked_at"],"path":r["path"]}));
                    item.extend_fields(receipt_urls(
                        base,
                        &lc::evidence_record(repo, r, false).0,
                        r,
                    ));
                    item["mappings"] = mapping(r, p);
                    let text = summary(&item["mappings"]);
                    if !text.is_empty() {
                        item["evidence"] = json!(text)
                    }
                }
                projects.push(item)
            }
            if p.has("source_artifact") {
                let a = &p["source_artifact"];
                let mut item = json!({"name":"Source archive","status":"source-only","label":"Lean files found"});
                if a.has("result") {
                    let r = &a["result"];
                    let report = artifacts::report_path(r.s("artifact_id"));
                    item.extend_fields(json!({"status":r["status"],"label":result_status(r),"report":report,"badge":report.trim_end_matches(".html").to_owned()+".svg","archive_sha256":r["archive_sha256"],"checked_at":r["checked_at"]}));
                    item.extend_fields(receipt_urls(
                        base,
                        &artifacts::receipt(r.s("artifact_id"), r).0,
                        r,
                    ))
                }
                projects.push(item)
            }
            let stage = coverage::backlog(&projects, github(p));
            let checked = stage == "checked";
            let clean = projects.iter().any(|r| r["status"] == "builds");
            let cross = if source(p) == "hexagon" && hexagon::ARXIV_RE.is_match(p.s("arxiv_id")) {
                Some(p.s("arxiv_id"))
            } else {
                None
            };
            if checked {
                let best = projects
                    .iter()
                    .filter(|r| r.has("record_url"))
                    .min_by_key(|r| rank(r))
                    .unwrap();
                increment(&mut outcomes, best.s("status"), 1);
                checked_ids.insert(if let Some(id) = cross {
                    format!(
                        "arxiv:{}",
                        id.rsplit_once('v')
                            .filter(|(_, v)| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
                            .map(|(s, _)| s)
                            .unwrap_or(id)
                    )
                } else {
                    key.clone()
                });
                receipts.extend(
                    projects
                        .iter()
                        .filter(|r| r.has("record_url"))
                        .map(|r| r.s("record_url").to_owned()),
                );
                let mut dates: Vec<_> = projects
                    .iter()
                    .filter(|r| r.has("checked_at"))
                    .map(date)
                    .collect();
                for (r, g) in projects.iter().zip(github(p)) {
                    if !r.has("commit") {
                        continue;
                    }
                    for h in history[report_key(g)].list() {
                        let prev = if h.has("evidence") { &h["evidence"] } else { h };
                        if h.has("checked_at")
                            && prev["path"] == r["path"]
                            && (!g.has("linked_revision") || g["linked_revision"] == h["commit"])
                        {
                            dates.push(date(h))
                        }
                    }
                }
                if let Some(min) = dates.iter().min() {
                    *first.entry(min.to_string()).or_default() += 1
                }
            }
            increment(&mut counts, stage, 1);
            increment(&mut counts, "clean", usize::from(clean));
            increment(
                &mut counts,
                "gaps",
                usize::from(projects.iter().any(|r| r["status"] == "sorry")),
            );
            let group = &mut sources[source(p)];
            if group.is_null() {
                *group = json!({"listed":0,"checked":0,"clean":0})
            }
            increment(group, "listed", 1);
            increment(group, "checked", usize::from(checked));
            increment(group, "clean", usize::from(clean));
            let page_url = format!("p/{slug}.html");
            let mut record = json!({"schema":1,"key":key,"stage":stage,"version":p["version"],"title":p["title"],"authors":p["authors"].list(),"source_url":p["links"]["abs"],"page":format!("{base}/{page_url}"),"projects":projects});
            if let Some(id) = cross {
                record["arxiv_id"] = json!(id)
            }
            if projects.len() == 1 && projects[0].get("commit").is_some() {
                record["paper_badge"] = json!(format!("lean/{}/{}.svg", source(p), anchor(p)))
            }
            self.write(
                format!("lean/v1/{}/{}.json", source(p), anchor(p)),
                pretty(&record)?,
            )?;
            let cards = projects
                .iter()
                .map(|project| {
                    let mut card = json!({});
                    for field in ["name", "label", "badge", "report", "evidence"] {
                        if let Some(v) = project.get(field) {
                            card[field] = v.clone()
                        }
                    }
                    card
                })
                .collect::<Vec<_>>();
            authors["papers"][&key] = json!({"title":p["title"],"version":p["version"],"page":page_url,"paper_badge":record["paper_badge"],"projects":cards});
            let mut distinct = HashSet::new();
            for author in p["authors"].strings() {
                if author.trim().is_empty() || !distinct.insert(author) {
                    continue;
                }
                let list = &mut authors["authors"][author];
                if list.is_null() {
                    *list = json!([])
                }
                list.as_array_mut().unwrap().push(json!(key));
            }
        }
        self.write("lean/v1/authors.json", authors.to_string())?;
        let today = chrono::NaiveDate::parse_from_str(&self.built[..10], "%Y-%m-%d")?;
        let dates = (0..14)
            .rev()
            .map(|i| (today - chrono::Duration::days(i)).to_string())
            .collect::<Vec<_>>();
        let mut daily = HashMap::<&str, usize>::new();
        for (repo, r) in results.pairs() {
            let times = history[repo]
                .list()
                .iter()
                .chain([r])
                .filter_map(|h| h["checked_at"].as_str())
                .collect::<HashSet<_>>();
            for t in times {
                *daily.entry(short(t, 10)).or_default() += 1
            }
        }
        let mut trend = json!({});
        let mut cumulative = json!({});
        let mut peak = 1;
        for day in &dates {
            let n = daily.get(day.as_str()).copied().unwrap_or_default();
            peak = peak.max(n);
            trend[day] = json!(n);
            cumulative[day] = json!(first.range(..=day.clone()).map(|(_, n)| *n).sum::<usize>())
        }
        let mut statuses = json!({});
        let mut comparisons = json!({});
        let mut groups = BTreeMap::new();
        let mut reasons = json!({});
        for &key in &seen {
            increment(&mut statuses, results[key].s("status"), 1);
            if let Some(c) = coverage::comparison(&results[key], &history[key]) {
                comparisons[key] = c
            }
        }
        let mut ordered = seen.iter().copied().collect::<Vec<_>>();
        ordered.sort_by_key(|&k| results[k].s("repo").to_lowercase());
        for &k in &ordered {
            if results[k]["status"] == "error" {
                let reason = coverage::incomplete_reason(&results[k]);
                groups.entry(reason).or_insert_with(Vec::new).push(k);
                increment(&mut reasons, reason, 1)
            }
        }
        ordered.sort_by_key(|&k| (results[k].s("checked_at"), k));
        let mut latest = json!({});
        for k in ordered {
            latest[results[k].s("repo").to_lowercase()] = results[k]["status"].clone()
        }
        let mut repository_statuses = json!({});
        for (_, state) in latest.pairs() {
            increment(
                &mut repository_statuses,
                state.as_str().unwrap_or_default(),
                1,
            )
        }
        let mut stats = json!({"schema":1,"generated":self.built,"clean":counts.n("clean"),"candidate":counts.n("candidate"),"review":counts.n("review"),"comparisons":comparisons,"current_papers_by_first_check":cumulative,"papers":entries.len(),"checked":counts.n("checked"),"with_gaps":counts.n("gaps"),"checked_after_explicit_links":checked_ids.len(),"distinct_receipts":receipts.len(),"paper_outcomes":outcomes,"unlocated":counts.n("unlocated"),"sources":sources,"repositories":latest.pairs().count(),"projects":seen.len(),"repository_statuses":repository_statuses,"project_statuses":statuses,"incomplete_project_reasons":reasons,"archive_versions":archives.pairs().filter(|(_,r)|!r.list().is_empty()).count(),"repository_checks_by_day":trend});
        let past = lc::load(Path::new("data/coverage-history.json"))?;
        let mut by_day = json!({});
        for d in &dates[..13] {
            if let Some(r) = past.get(d) {
                by_day[d] = r.clone()
            }
        }
        by_day[&dates[13]] = json!({"listed":entries.len(),"checked":counts.n("checked"),"clean":counts.n("clean"),"revision":env::var("PAPERLANE_DATA_REVISION").ok()});
        stats["coverage_by_day"] = by_day;
        self.write(
            "lean/v1/stats.json",
            crate::dump(&stats, Some(2), true, false)? + "\n",
        )?;
        let table = stats["coverage_by_day"]
            .as_object()
            .unwrap()
            .iter()
            .rev()
            .map(|(day, row)| {
                format!(
                    r###"<tr><th scope="row">{}{}</th><td>{}</td><td>{}</td><td>{}</td></tr>"###,
                    &day[5..],
                    if day == &dates[13] { " · now" } else { "" },
                    count(row.n("listed")),
                    count(row.n("checked")),
                    count(row.n("clean"))
                )
            })
            .collect::<String>();
        let archive_links = snapshots
            .iter()
            .map(|f| {
                format!(
                    r###"<a download href="lean/v1/snapshots/{}">{} (ZIP)</a>"###,
                    esc(f),
                    esc(f.trim_end_matches(".zip"))
                )
            })
            .collect::<String>();
        let columns=dates.iter().map(|day|{let n=trend.n(day);format!(r###"<div><b>{n}</b><i style="height:{}px"></i><time datetime="{day}">{}</time></div>"###,format!("{:.1}",(n*120) as f64/peak as f64),&day[8..])}).collect::<String>();
        let mut bars = String::new();
        for (s, l) in [("arxiv", "arXiv"), ("hexagon", "Hexagon")] {
            let Some(g) = sources.get(s) else { continue };
            let pct = format!(
                "{:.1}%",
                g.n("checked") as f64 / g.n("listed") as f64 * 100.
            );
            bars += &format!(
                r###"<div><strong>{}</strong><span>{} discovered · {} checked ({}) · {} with a clean build</span><progress value="{}" max="{}"></progress></div>"###,
                esc(l),
                count(g.n("listed")),
                count(g.n("checked")),
                pct,
                count(g.n("clean")),
                g.n("checked"),
                g.n("listed")
            )
        }
        let rows = lc::STATUSES
            .iter()
            .map(|state| {
                format!(
                    "<div><dt>{}</dt><dd>{}</dd></div>",
                    esc(simple_status(state)),
                    count(statuses.n(state))
                )
            })
            .collect::<String>();
        let outcome_rows = [
            "Clean build",
            "Build with gaps",
            "Build failed",
            "Timed out",
            "Incomplete",
        ]
        .into_iter()
        .zip(lc::STATUSES)
        .map(|(label, s)| {
            let n = count(outcomes.n(s));
            format!("<div><dt>{label}</dt><dd>{n}</dd></div>")
        })
        .collect::<String>();
        let fixed = if archive_links.is_empty() {
            String::new()
        } else {
            format!("<p>Fixed snapshots · {archive_links}</p>")
        };
        let body = format!(
            r###"<div class="wrap insights"><header class="issue-head"><p class="kicker mono">Updated {}</p><h1>Build <em>coverage.</em></h1>
<p class="lede small">Of {} paper records discovered by Paperlane, <strong>{}</strong> have a check and <strong>{}</strong> have at least one clean build.</p></header>
<p>We catalogue papers that mention Lean or have evidence of a Lean project. Each source ID counts once, even when several versions exist.</p>
<section class="source-bars">{bars}</section>
<p>Grouping checked records by explicit arXiv links leaves <strong>{}</strong> records. Other duplicates may remain. The checks refer to <strong>{}</strong> distinct build receipts. Several papers can share a build, and one paper can have several builds.</p>
<h2>Outcomes for {} checked records</h2>
<dl class="status-counts">{outcome_rows}</dl>
<p>Each record counts once, in the first applicable group above. For example, a clean build takes precedence over a timeout on another linked project. A clean build means the project compiled without detected proof gaps. It does not verify the entire paper.</p>
<p>Across all linked projects, {} records have a build with gaps, including records that also have a clean build.</p>
<p><a href="reproducibility.html">What happened when we rebuilt the code? Read the December study →</a></p>
<h2>Awaiting a first check</h2>
<dl class="status-counts"><div><dt>Candidate project located</dt><dd>{}</dd></div>
<div><dt>Link or source needs review</dt><dd>{}</dd></div>
<div><dt>Code still to locate</dt><dd>{}</dd></div></dl>
<h2>Coverage over time</h2>
<p>Each row counts paper records in that day’s catalogue, using the current matching rules. Earlier rows use the last stored revision of each UTC day. The latest row updates with this site.</p>
<table class="coverage-history"><thead><tr><th scope="col">UTC</th><th scope="col">Discovered</th><th scope="col">Checked</th><th scope="col">Clean</th></tr></thead><tbody>{table}</tbody></table>
<h2>Daily repository checks</h2><p class="mono">{} to {} · UTC · includes rechecks</p>
<div class="check-trend mono">{columns}</div>
<h2>{} projects in {} repositories</h2><dl class="status-counts">{rows}</dl>
<p>A shared repository can contain independent projects. Each pinned directory and revision has its own result. The chart includes historical repository checks, including projects no longer linked. We track {} source archive versions separately.</p>
{}
{}
<h2>Download the research dataset</h2>
<p>One row per paper and matched repository. Includes toolchains, proof gaps and links to build receipts. Source archives are separate.</p>
<p><a download href="lean/v1/builds.zip">All formats and checksums (ZIP)</a> · <a download href="lean/v1/builds.csv">CSV</a> · <a download href="lean/v1/builds.json">JSON</a> · <a download href="lean/v1/builds.jsonl">JSON Lines</a></p>
{}
<p><a href="lean/v1/stats.json">Statistics JSON</a> · <a href="lean/v1/manifest.json">Dataset manifest</a> · <a href="authors.html">Find an author</a></p></div>"###,
            esc(&self.built),
            count(entries.len()),
            count(counts.n("checked")),
            count(counts.n("clean")),
            count(checked_ids.len()),
            count(receipts.len()),
            count(counts.n("checked")),
            count(counts.n("gaps")),
            count(counts.n("candidate")),
            count(counts.n("review")),
            count(counts.n("unlocated")),
            dates[0],
            dates[13],
            count(seen.len()),
            count(stats.n("repositories")),
            count(stats.n("archive_versions")),
            incomplete_panel(&groups, results),
            comparison_panel(&comparisons),
            fixed
        );
        self.write("stats.html",self.page("Build coverage · Paperlane",&body,"","Explore Lean build coverage on arXiv and Hexagon and download Paperlane’s open build records, toolchains and receipt links.","page","stats","stats.html",dataset_metadata(base)))?;
        let body = r###"<div class="wrap insights"><header class="issue-head"><p class="kicker mono">Author dashboard</p>
<h1>Find your <em>papers.</em></h1><p class="lede small">Search by an author's published name to find reports and copy README badges.</p></header>
<label class="catalog-search"><span class="sr">Author name</span><input id="author-q" type="search" placeholder="Search by name" autocomplete="off"></label>
<p id="author-count" role="status" class="mono">Loading names…</p><div id="author-list"></div>
<p class="mono">Names come from paper metadata. Different people may share a name, and spelling variants appear separately.</p>
<noscript><a href="lean/v1/authors.json">Download the author index</a></noscript></div>"###;
        self.write("authors.html",self.page("Author dashboard · Paperlane",body,"","Find an author’s Lean projects and paper checks on arXiv and Hexagon. Get reports and README badges.","page","authors","authors.html",String::new()))
    }
}
use crate::{labs, labwatch};
fn lab_name(r: &V) -> &'static str {
    if r["repo"] == labs::OPENAI {
        "OpenAI"
    } else {
        "Anthropic"
    }
}
fn lab_rows(checks: &[&V]) -> (usize, usize, usize, usize) {
    let mut n = 0;
    let mut counts = json!({});
    for c in checks {
        for row in c["rows"].list() {
            increment(&mut counts, row.s("status"), 1);
            n += 1
        }
    }
    (
        n,
        counts.n("standard"),
        counts.n("gap"),
        counts.n("extra_axioms"),
    )
}
fn lab_feed(history: &[V], releases: &V, base: &str) -> Result<String> {
    let mut feed = format!(
        "<?xml version='1.0' encoding='utf-8'?>\n<rss version=\"2.0\"><channel><title>Paperlane · Lab checks</title><link>{}/labs.html</link><description>Checks of selected OpenAI and Anthropic Lean declarations. New names may include renames.</description>",
        xml(base)
    );
    let mut first = HashMap::new();
    for c in history {
        first
            .entry((c.s("repo"), c.s("commit"), c.s("topic")))
            .or_insert(c.s("id"));
    }
    let mut items = history.iter().rev().collect::<Vec<_>>();
    items.sort_by_key(|c| std::cmp::Reverse(c.s("checked_at")));
    for c in items.into_iter().take(60) {
        let (repo, sha, topic) = (c.s("repo"), c.s("commit"), c.s("topic"));
        let label = lab_name(c);
        let release = releases
            .list()
            .iter()
            .rev()
            .find(|r| r["repo"] == repo && r["commit"] == sha)
            .unwrap_or(&V::Null);
        let selected = HashSet::<&str>::from_iter(labs::names(&c["targets"]));
        let added = release["additions"][topic]
            .strings()
            .into_iter()
            .filter(|n| selected.contains(n) && first[&(repo, sha, topic)] == c.s("id"))
            .collect::<HashSet<_>>();
        let (n, standard, gaps, extra) = lab_rows(&[c]);
        let mut event = if !added.is_empty() {
            format!("{} newly listed in this topic", added.len())
        } else if release.has("baseline") && c.has("baseline") {
            "Baseline".into()
        } else if !c.has("baseline") {
            "Repeat check".into()
        } else {
            "First check".into()
        };
        if c["outcome"] != "inspected" {
            event += " · Incomplete"
        }
        let mut text = format!(
            "{} · {} of {} named declarations inspected. {} with standard axioms only, {} using sorryAx, {} with other axioms.",
            short(sha, 8),
            n,
            selected.len(),
            standard,
            gaps,
            extra
        );
        if !added.is_empty() {
            let new_rows = c["rows"]
                .list()
                .iter()
                .filter(|r| added.contains(r.s("name")))
                .collect::<Vec<_>>();
            let standard = new_rows
                .iter()
                .filter(|r| r["status"] == "standard")
                .count();
            text += &format!(
                " Of the {} newly listed names, {} were inspected and {standard} used only standard axioms. A rename can appear as an addition.",
                added.len(),
                new_rows.len()
            )
        }
        write!(
            feed,
            r#"<item><title>{}</title><link>{}/labs.html#check-{}</link><guid isPermaLink="true">{}</guid><pubDate>{}</pubDate><description>{}</description></item>"#,
            xml(&format!("{label} · {} · {event}", c.s("title"))),
            xml(base),
            xml(c.s("id")),
            xml(c.s("receipt")),
            timestamp(c.s("checked_at"))?,
            xml(&text)
        )?;
    }
    Ok(feed + "</channel></rss>")
}
fn lab_project(c: &V) -> String {
    let name = lab_name(c);
    let revision = c.s("commit");
    let url = format!(
        "https://github.com/{}/tree/{revision}/{}",
        c.s("repo"),
        c.s("path")
    );
    let by_name = c["rows"]
        .list()
        .iter()
        .map(|r| (r.s("name"), r))
        .collect::<HashMap<_, _>>();
    let total = labs::names(&c["targets"]).len();
    let status = match c.s("outcome") {
        "setup" => "Setup incomplete".into(),
        "build_failed" => "Module build failed".into(),
        "inspection_failed" => "Theorem inspection incomplete".into(),
        "timeout" => "Timed out".into(),
        _ => format!("{} of {total} inspected", by_name.len()),
    };
    let changes = if c.has("baseline") {
        "First observation".to_owned()
    } else {
        format!("{} newly listed here", c["new_names"].list().len())
    };
    let mut details = String::new();
    for (module, names) in c["targets"].pairs() {
        details += &format!(
            r###"<p><a href="{url}/{}.lean">{}</a></p>"###,
            module.replace('.', "/"),
            esc(module)
        );
        for n in names.strings() {
            let row = by_name.get(n);
            let label = match row.map(|r| r.s("status")) {
                Some("standard") => "Standard axioms only",
                Some("gap") => "Uses sorryAx",
                Some("extra_axioms") => "Additional axioms",
                _ => "Not inspected",
            };
            let axioms = row
                .map(|r| {
                    format!(
                        " · {}",
                        esc(fallback(&r["axioms"].strings().join(", "), "No axioms"))
                    )
                })
                .unwrap_or_default();
            let flag = if c["new_names"].strings().contains(&n) {
                " · New in this topic"
            } else {
                ""
            };
            details += &format!("<p><code>{}</code><br>{label}{axioms}{flag}</p>", esc(n))
        }
    }
    format!(
        r###"<article id="check-{}" class="lab-check">
<p class="kicker mono">{name} · {} UTC</p>
<h2>{}</h2>
<p><strong>{status}</strong> · {changes}</p>
<p><a href="{url}">{}</a> · {} · <a href="{}">Build log</a> · <a href="{}">Receipt</a></p>
<details class="technical-panel"><summary>Target modules and theorem names ({total})</summary>{}</details></article>"###,
        c.s("id"),
        esc(short(c.s("checked_at"), 16).replace('T', " ")),
        esc(c.s("title")),
        short(revision, 8),
        esc(c["toolchain"].as_str().unwrap_or("Toolchain unavailable")),
        esc(c.s("run")),
        esc(c.s("receipt")),
        details
    )
}
impl Site<'_> {
    fn lab_reports(&self) -> Result<()> {
        let data = labs::load()?;
        let inventory_data = labwatch::load()?;
        let mut known = HashMap::new();
        let mut history = vec![];
        let mut latest: Vec<((&str, &str), usize)> = vec![];
        for check in data["checks"].list() {
            let key = (check.s("repo"), check.s("topic"));
            let baseline = !known.contains_key(&key);
            let previous = known.entry(key).or_insert_with(HashSet::new);
            let declarations = labs::names(&check["targets"]);
            let new_names = if baseline {
                vec![]
            } else {
                declarations
                    .iter()
                    .copied()
                    .filter(|d| !previous.contains(d))
                    .collect::<Vec<_>>()
            };
            previous.extend(declarations);
            let path = format!("lean/v1/labs/{}.json", check.s("id"));
            self.write(&path, crate::dump(check, Some(2), false, false)? + "\n")?;
            let mut row = check.clone();
            row.extend_fields(json!({"baseline":baseline,"new_names":new_names,"receipt":format!("{}/{path}",self.base)}));
            history.push(row);
            let release = &inventory_data["current"][key.0];
            if !release.is_null()
                && (release["targets"].get(key.1).is_none()
                    || check["tree"] != release["tracked"][check.s("path")])
            {
                continue;
            }
            if let Some(pair) = latest.iter_mut().find(|(k, _)| *k == key) {
                pair.1 = history.len() - 1
            } else {
                latest.push((key, history.len() - 1))
            }
        }
        let past = history
            .iter()
            .enumerate()
            .filter(|(i, _)| !latest.iter().any(|(_, j)| i == j))
            .map(|(_, c)| c)
            .collect::<Vec<_>>();
        let mut pending_targets = json!({});
        for (repo, release) in inventory_data["current"].pairs() {
            for (topic, size) in release["targets"].pairs() {
                if !latest.iter().any(|(k, _)| *k == (repo, topic)) {
                    pending_targets[topic] = size.clone()
                }
            }
        }
        let mut current = latest.iter().map(|(_, i)| &history[*i]).collect::<Vec<_>>();
        current.sort_by_key(|c| std::cmp::Reverse(c.s("checked_at")));
        let releases = &inventory_data["history"];
        self.write("labs.xml", lab_feed(&history, releases, self.base)?)?;
        let (inspected, standard, gaps, extra) = lab_rows(&current);
        let selected_count = |checks: &[&V]| {
            checks
                .iter()
                .map(|c| labs::names(&c["targets"]).len())
                .sum::<usize>()
        };
        let targeted = selected_count(&current)
            + pending_targets
                .pairs()
                .map(|(k, _)| pending_targets.n(k))
                .sum::<usize>();
        let totals = json!({"targeted":targeted,"inspected":inspected,"standard":standard,"extra_axioms":extra,"gaps":gaps});
        let mut bars = String::new();
        let mut additions = json!({});
        let mut publishers = json!({});
        for (repo, label) in [(labs::OPENAI, "OpenAI"), (labs::ANTHROPIC, "Anthropic")] {
            let topics = current
                .iter()
                .copied()
                .filter(|c| c["repo"] == repo)
                .collect::<Vec<_>>();
            let release = &inventory_data["current"][repo];
            let expected = &release["targets"];
            let awaiting = expected
                .pairs()
                .filter(|(k, _)| pending_targets.get(k).is_some())
                .map(|(k, _)| expected.n(k))
                .sum::<usize>();
            let selected = awaiting + selected_count(&topics);
            if selected == 0 {
                continue;
            }
            let (n, standard, gaps, extra) = lab_rows(&topics);
            publishers[repo] = json!({"targeted":selected,"inspected":n,"pending":awaiting,"incomplete":selected-awaiting-n,"standard":standard,"gaps":gaps,"extra_axioms":extra});
            if !release.is_null() {
                let d = labwatch::report(release, &json!(current));
                if d.has("targeted") {
                    let comparison = format!(
                        "https://github.com/{repo}/compare/{}...{}",
                        d.s("previous"),
                        d.s("commit")
                    );
                    bars += &format!(
                        r###"<p><a href="{comparison}">{label} · {}</a> added {} named targets to the selected set. {} inspected, {} with standard axioms only, {} using sorryAx, {} with other axioms. {} pending, {} incomplete.</p>"###,
                        short(d.s("commit"), 8),
                        d["targeted"],
                        d["inspected"],
                        d["standard"],
                        d["gap"],
                        d["extra_axioms"],
                        d["pending"],
                        d["incomplete"]
                    )
                }
                additions[repo] = d;
            }
            bars += &format!(
                r###"<div id="{}"><strong>{label}</strong><span>{n} of {selected} inspected · {} with standard axioms only</span><progress aria-label="{label} inspection progress" value="{n}" max="{selected}"></progress></div>"###,
                label.to_lowercase(),
                standard
            )
        }
        let dataset = json!({"schema":1,"generated":self.built,"totals":totals,"publishers":publishers,"additions":additions,"releases":releases,"pending":pending_targets,"latest":current,"earlier_receipts":past.iter().rev().map(|c|c.s("receipt")).collect::<Vec<_>>()});
        self.write(
            "lean/v1/labs.json",
            crate::dump(&dataset, Some(2), true, false)? + "\n",
        )?;
        let mut inventory = String::new();
        let mut by_repo = json!({});
        for r in releases.list() {
            by_repo[r.s("repo")] = r.clone()
        }
        for (repo, release) in by_repo.pairs() {
            let sha = release.s("commit");
            let event = if release.has("baseline") {
                "Baseline".to_owned()
            } else {
                format!(
                    "{} added · {} removed",
                    release["added"], release["removed"]
                )
            };
            inventory += &format!(
                r###"<li><a href="https://github.com/{repo}/tree/{sha}">{repo} · {}</a> · {} {} · {event}</li>"###,
                short(sha, 8),
                release["total"],
                release.s("unit")
            )
        }
        let waiting = pending_targets
            .pairs()
            .map(|(topic, _)| {
                labs::AREAS
                    .iter()
                    .chain(labs::FOLDERS)
                    .find(|(k, _)| *k == topic)
                    .map(|(_, title)| title.to_string())
                    .unwrap_or_else(|| topic.trim_start_matches("OAI/").replace('/', " · "))
            })
            .collect::<Vec<_>>();
        let pending = if waiting.is_empty() {
            String::new()
        } else {
            format!(
                "<p>Awaiting current results for {}.</p>",
                esc(waiting.join(", "))
            )
        };
        let earlier = past
            .iter()
            .rev()
            .map(|c| {
                format!(
                    r###"<li id="check-{}"><a href="{}">{} · {} · {}</a></li>"###,
                    c.s("id"),
                    esc(c.s("receipt")),
                    esc(c.s("title")),
                    short(c.s("commit"), 8),
                    esc(date(c))
                )
            })
            .collect::<String>();
        let archive = if earlier.is_empty() {
            String::new()
        } else {
            format!(
                r###"<details class="technical-panel"><summary>Earlier receipts</summary><ul>{earlier}</ul></details>"###
            )
        };
        let summary = if !current.is_empty() || !waiting.is_empty() {
            format!(
                r###"<section class="source-bars">{}</section>
<dl class="status-counts"><div><dt>Theorems inspected in the latest results</dt><dd>{} of {}</dd></div>
<div><dt>Standard axioms only</dt><dd>{}</dd></div>
<div><dt>Depend on sorryAx</dt><dd>{}</dd></div>
<div><dt>Other additional axioms</dt><dd>{}</dd></div></dl>
<p>A theorem can use any subset of propext, Classical.choice and Quot.sound in the standard group. A build failure leaves the theorem unassessed. These checks do not compare the theorem with the paper or independently replay the kernel.</p>
<p>Counts cover the latest recorded check per topic, separate from the paper catalogue. A new name can reflect a rename. <a href="lean/v1/labs.json">Download the results</a></p>
"###,
                bars, inspected, targeted, standard, gaps, extra
            )
        } else {
            r#"<p>First checks pending. <a href="lean/v1/labs.json">Results JSON</a></p>"#.into()
        };
        let body = format!(
            r###"<div class="wrap insights"><header class="issue-head">
<p class="kicker mono">Independent checks · {}</p><h1>Lab <em>releases.</em></h1>
<p class="lede small">Paperlane builds selected Lean modules from <a href="https://github.com/openai/math">OpenAI</a> and <a href="https://github.com/anthropics/formal-math">Anthropic</a> and asks Lean which axioms each named theorem uses.</p>
<p><a href="labs.xml">Follow lab checks by RSS</a></p></header>
{summary}{pending}{}{archive}
<h2>Release inventory</h2>
<p>The scan counts names in OpenAI’s manifest and top-level project folders at Anthropic. These units differ. Only selected topics enter the build queue automatically.</p>
<ul>{}</ul>
<p><a href="https://github.com/pragyaangaur/paperlane/actions/workflows/lab-releases.yml">Follow the builds on GitHub</a></p></div>"###,
            esc(&self.built),
            current.iter().copied().map(lab_project).collect::<String>(),
            inventory
        );
        self.write("labs.html",self.page("Lab releases · Paperlane",&body,"","Independent checks of named Lean theorems from OpenAI and Anthropic, with pinned commits and axiom lists.","page","labs","labs.html",String::new()))
    }
}
fn redirect_html(target: &str) -> String {
    let script = "const target=new URL(".to_string()
        + &json!(target).to_string()
        + r#",location.href);const old=new URLSearchParams(location.search);for(const key of ["q","source","status","sort"]){if(old.get(key))target.searchParams.set(key,old.get(key));}if(!target.searchParams.has("q")){const query=old.get("id")||old.get("cat")||old.get("a")||old.get("f");if(query)target.searchParams.set("q",query);}location.replace(target.href);"#;
    format!(
        r###"<!doctype html><html lang="en"><meta charset="utf-8"><title>Paperlane Lean catalogue</title><script>{script}</script><noscript><meta http-equiv="refresh" content="0; url={}"></noscript><a href="{}">Open the Lean catalogue</a></html>"###,
        esc(target),
        esc(target)
    )
}
impl Site<'_> {
    fn corrections(&self, kept: &HashSet<String>) -> Result<()> {
        let refs = lc::load(Path::new("data/reviewed-citations.json"))?;
        for reference in refs["papers"].strings() {
            let (source, pid) = paper_requests::parse_ref(reference)?;
            let slug = slug(&json!({"source":source,"id":pid}));
            if kept.contains(&slug) {
                continue;
            }
            let domain = if source == "arxiv" {
                "arxiv.org"
            } else {
                "hexagonmath.org"
            };
            let original = format!("https://{domain}/abs/{pid}");
            let check = format!("{}/check.html?paper={}", self.base, quote(reference));
            let note = "The repository we previously linked cited this paper as related work. We removed the link because its build does not establish a Lean check for this paper.";
            let body = format!(
                r###"<div class="wrap prose"><p class="kicker mono">{}</p><h1>Repository link corrected</h1><p>{note}</p><p><a class="btn ghost" href="{}">Check this paper</a></p><p><a href="{}">Read the paper ↗</a></p></div>"###,
                esc(reference),
                esc(&check),
                esc(&original)
            );
            let path = format!("p/{slug}.html");
            self.write(
                &path,
                self.page(
                    &format!("{} · Link corrected · Paperlane", reference),
                    &body,
                    "../",
                    note,
                    "single",
                    "",
                    &path,
                    NOINDEX.to_owned(),
                ),
            )?;
            self.write(
                format!("p/{slug}.md"),
                format!(
                    r###"# {} · Repository link corrected

{note}

[Original paper]({original}) · [Check this paper]({check})
"###,
                    reference
                ),
            )?;
        }
        Ok(())
    }
    fn catalogue(&self, entries: &[Entry], results: &V) -> Result<()> {
        let mut catalogue = json!({"schema":1,"generated":self.built,"papers":{}});
        for (p, day) in entries {
            let repos=github(p).iter().map(|g|json!({"repo":g["repo"],"linked_version":g["linked_version"],"discovery":g["discovery"],"discovery_url":g["discovery_url"],"related_paper":g["related_paper"],"linked_revision":g["linked_revision"],"status":project_status(g,results),"url":format!("https://github.com/{}",g.s("repo"))})).collect::<Vec<_>>();
            catalogue["papers"][ident(p)] = json!({"source":source(p),"id":p["id"],"version":p["version"],"title":p["title"],"authors":p["authors"].list(),"url":p["links"]["abs"],"page":format!("{}/p/{}.html",self.base,slug(p)),"repos":repos,"status":statuses(p,results),"source_artifact":p["source_artifact"],"listed":day});
        }
        self.write("lean/catalogue.json", pretty(&catalogue)?)
    }
    fn static_pages(&self, days: &V, paths: &[String], cards: &[V]) -> Result<()> {
        let base = self.base;
        let study = reproduction::article(&reproduction::load()?);
        self.write(
            "reproducibility.html",
            self.page(
                "Can we rebuild the Lean code behind a paper? · Paperlane",
                &study,
                "",
                "A dated analysis of Lean checks across arXiv and Hexagon.",
                "page",
                "",
                "reproducibility.html",
                String::new(),
            ),
        )?;
        self.write(
            "latest.json",
            spaced(
                &json!({"date":days[0]["date"],"catalogue":format!("{base}/lean/catalogue.json")}),
            ) + "\n",
        )?;
        self.write("llms.txt",format!(r###"# Paperlane

Independent Lean build checks for arXiv and Hexagon papers. A passing build records compilation at a specific commit or source archive. It cannot establish that every paper claim was formalized.

## Look up a paper

Use the source and unversioned identifier together. Replace a slash in legacy arXiv IDs with a hyphen. Compare the returned version and project directory to the intended source. Cite the public report, checked date, exact commit or archive checksum and record_url. Report gaps, partial results and missing evidence explicitly. Never infer that unlocated code failed to compile.

- [Example paper JSON]({base}/lean/v1/hexagon/2612.08245.json)
- [Example Markdown]({base}/p/hexagon-2612.08245.md)
- [arXiv reports]({base}/arxiv-checks-1.html)
- [Hexagon reports]({base}/hexagon-checks-1.html)
- [Coverage and denominators]({base}/stats.html)
- [Fixed December study]({base}/reproducibility.html)

## Data

- [Compact repository builds, v1]({base}/lean/v1/manifest.json)
- [All tracked papers]({base}/lean/catalogue.json)
- [arXiv checks]({base}/lean/papers.json)
- [Hexagon checks]({base}/lean/hexagon-papers.json)
- [Source archive checks]({base}/lean/source-builds.json)
- [Latest checks RSS]({base}/feed.xml)
- [Method and submission]({base}/about.html)
"###))?;
        for (name, target) in [
            ("today", "checks.html"),
            ("archive", "checks.html"),
            ("mine", "checks.html"),
            ("ask", "index.html"),
            ("email", "index.html"),
            ("paper", "check.html"),
            ("hexagon", "checks.html?source=hexagon"),
        ] {
            self.write(format!("{name}.html"), redirect_html(target))?
        }
        let missing = format!(
            r#"<div class="wrap prose"><h1>Page not found</h1><p><a href="{}/index.html">Search the Lean catalogue</a> or <a href="{}/about.html#submit">submit a missing project</a>.</p></div>"#,
            esc(base),
            esc(base)
        );
        self.write(
            "404.html",
            self.page(
                "Page not found · Paperlane",
                &missing,
                &format!("{base}/"),
                "",
                "missing",
                "",
                "404.html",
                String::new(),
            ),
        )?;
        let mut sitemap="<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">".to_string();
        for url in ["", "checks.html", "about.html"]
            .into_iter()
            .chain(paths.iter().map(String::as_str))
            .chain(
                cards
                    .iter()
                    .filter(|r| r.has("checked_at"))
                    .map(|r| r.s("page")),
            )
        {
            sitemap += &format!("<url><loc>{}/{url}</loc></url>", esc(base))
        }
        self.write("sitemap.xml", sitemap + "</urlset>\n")
    }
}

#[allow(clippy::too_many_arguments)]
pub fn build(
    days: &V,
    out: &Path,
    base: &str,
    goatcounter: &str,
    lean: &V,
    licences: &V,
    history: &V,
    hex_data: &V,
    discovered: &V,
    source_builds: &V,
    requested: &V,
) -> Result<()> {
    build_owned(
        days,
        out,
        base,
        goatcounter,
        lean.clone(),
        licences,
        history.clone(),
        hex_data,
        discovered,
        source_builds,
        requested,
    )
}

/// Stage the entire tree before replacing a previous Paperlane build.
#[allow(clippy::too_many_arguments)]
pub fn build_owned(
    days: &V,
    out: &Path,
    base: &str,
    goatcounter: &str,
    mut lean: V,
    licences: &V,
    mut history: V,
    hex_data: &V,
    discovered: &V,
    source_builds: &V,
    requested: &V,
) -> Result<()> {
    ensure!(
        out.file_name().is_some() && !out.is_symlink(),
        "Invalid site output directory"
    );
    if out.exists() {
        ensure!(
            fs::read_dir(out)?.next().is_none()
                || (out.join(".nojekyll").is_file()
                    && out.join("lean/catalogue.json").is_file()
                    && out.join("index.html").is_file()),
            "Refusing to replace non-Paperlane directory {}",
            out.display()
        );
    }
    let parent = out
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let stage = tempfile::Builder::new()
        .prefix(".paperlane-")
        .tempdir_in(parent)?;
    let target = stage.path().join("site");
    fs::create_dir_all(target.join("p"))?;
    copy_tree(Path::new("paperlane/assets"), &target.join("assets"))?;
    let digest = |name: &str| -> Result<String> {
        Ok(format!(
            "{:x}",
            Sha256::digest(fs::read(target.join("assets").join(name))?)
        )[..12]
            .to_string())
    };
    let code = goatcounter.trim().to_lowercase();
    let analytics = if (2..=50).contains(&code.len())
        && code
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    {
        format!(
            r#"<script data-goatcounter="https://{code}.goatcounter.com/count" async src="https://gc.zgo.at/count.js"></script>"#
        )
    } else {
        String::new()
    };
    let now = match env::var("PAPERLANE_BUILT_AT") {
        Ok(when) => DateTime::parse_from_rfc3339(&when)?.with_timezone(&Utc),
        Err(_) => Utc::now(),
    };
    let site = Site {
        out: &target,
        base: base.trim_end_matches('/'),
        built: now.format("%Y-%m-%d %H:%M UTC").to_string(),
        analytics,
        js: digest("app.js")?,
        css: digest("style.css")?,
        api: env::var("PAPERLANE_REQUEST_API")
            .unwrap_or_default()
            .trim_end_matches('/')
            .into(),
        notes: lc::load(Path::new("data/lean_notes.json"))?,
    };
    site.write(".nojekyll", "")?;
    let requests = paper_requests::days(requested);
    let discovered = discovered.list().iter().chain(requests.list());
    let mut arxiv = days.list().to_vec();
    arxiv.extend_from_slice(lc::registered()?.list());
    let mut hex = hexagon::days(hex_data).list().to_vec();
    for d in discovered {
        match d.s("source") {
            "arxiv" => arxiv.push(d.clone()),
            "hexagon" => hex.push(d.clone()),
            _ => (),
        }
    }
    for rows in [&mut arxiv, &mut hex] {
        rows.sort_by(|a, b| b.s("date").cmp(a.s("date")))
    }
    let split = arxiv.len();
    arxiv.extend(hex);
    let mut all = V::Array(arxiv);
    lc::canonicalize(&mut all, &lean);
    projects::attach(
        &mut all,
        &mut lean,
        &mut history,
        &lc::load(Path::new("data/project-links.json"))?,
        Path::new("data/scoped"),
    )?;
    let mut entries = catalogue_papers(all.list());
    for (p, _) in &mut entries {
        if p.has("source_artifact") {
            let identifier = artifacts::paper_id(p);
            if let Some(last) = source_builds[identifier].list().last() {
                p["source_artifact"]["result"] = last.clone()
            }
        }
        site.paper(p, &lean)?;
    }
    let cards = catalogue_cards(&entries, &lean);
    let directories = site.home(&cards)?;
    site.write(
        "check-index.json",
        index_data(&entries, &lean, requested).to_string() + "\n",
    )?;
    site.write(
        "catalogue-cards.json",
        serde_json::to_string(&cards)? + "\n",
    )?;
    let kept = entries.iter().map(|(p, _)| slug(p)).collect();
    site.corrections(&kept)?;
    let (arxiv, hex) = all.list().split_at(split);
    let mut paths = site.lean_site(
        &lean,
        arxiv,
        hex,
        &entries,
        &kept,
        licences,
        &history,
        source_builds,
    )?;
    site.catalogue(&entries, &lean)?;
    let snapshots = site.dataset(&entries, &lean, licences)?;
    site.overview(&entries, &lean, &history, source_builds, &snapshots)?;
    site.lab_reports()?;
    paths.extend(directories);
    paths.extend(
        [
            "stats.html",
            "authors.html",
            "reproducibility.html",
            "labs.html",
        ]
        .map(String::from),
    );
    site.static_pages(days, &paths, &cards)?;
    let old = stage.path().join("previous");
    if out.exists() {
        fs::rename(out, &old)?
    }
    if let Err(e) = fs::rename(&target, out) {
        if old.exists()
            && let Err(restore) = fs::rename(&old, out)
        {
            let backup = stage.keep();
            anyhow::bail!(
                "Could not install new site ({e}) or restore old site ({restore}). Backup saved at {}",
                backup.join("previous").display()
            )
        }
        return Err(e.into());
    }
    println!(
        "Built {} Lean-linked or Lean-mentioning papers into {}",
        entries.len(),
        out.display()
    );
    Ok(())
}

const KATEX: &str = "https://cdn.jsdelivr.net/npm/katex@0.16.11/dist";
const ARXIV_THANKS: &str = "Thank you to arXiv for use of its open access interoperability.";
const REPO: &str = "https://github.com/pragyaangaur/paperlane";
const FONTS: &str = r###"<link rel="preload" href="{prefix}assets/fonts/geist-latin.woff2" as="font" type="font/woff2" crossorigin><link rel="preload" href="{prefix}assets/fonts/LM-regular.woff2" as="font" type="font/woff2" crossorigin>"###;
const LOGO: &str = r###"<svg class="mark" viewBox="0 0 48 48" aria-hidden="true"><g class="wind"><path d="M2.6 16.8c2.6.5 4.9.1 7.4-.9"/><path d="M.6 27.2c2.8.3 5.2-.4 6.9-2.1 1.8-1.8 1.4-4.6-.7-4.7-2.3-.1-2.9 3-1 4.9 2.1 2.1 5.6 2.1 8.6.6"/><path d="M3.4 34.6c2.7.5 5-.2 7.4-1.2"/></g><g transform="rotate(-14 29 24)"><path class="sheet" d="M16.5 8.6c5.3-1.2 10.6 1.1 16.4-.5l5 4.9c-1.6 9.4 1.4 17.9-.6 27.6-6.2 1.6-12.6-1.6-18.6.6-1.8-.2-3.2-1.6-3.1-3.6 1.4-9.4-1.6-19.3.9-29z"/><path class="fold" d="M32.9 8.1l.3 5.1 4.7-.2"/><path class="ink" d="M18.7 41.2c.9-1.5 2.4-2 3.9-1.4"/><path class="hl" d="M19.6 22.4c4.2-.6 8.6-.4 13.6-.5"/><g class="ink"><path d="M20.5 16.6c2.3-1.2 4 .9 6.1-.2 1.9-1 3.3.4 4.9-.3"/><path d="M20.6 22.5c2.8-.9 5 .8 7.6-.1 1.6-.5 2.8 0 4.1-.3"/><path d="M20.7 28.5c2.2-.8 4.1.6 6.1-.2"/></g><rect class="qed" x="29.4" y="26.9" width="2.6" height="2.6"/></g></svg>"###;
const ICON_GITHUB: &str = r###"<svg class="i" viewBox="0 0 16 16" aria-hidden="true"><path fill="currentColor" d="M8 0C3.58 0 0 3.58 0 8c0 3.54 2.29 6.53 5.47 7.59.4.07.55-.17.55-.38v-1.33c-2.23.48-2.7-1.07-2.7-1.07-.36-.92-.89-1.17-.89-1.17-.73-.5.06-.49.06-.49.8.06 1.23.83 1.23.83.72 1.23 1.88.87 2.34.67.07-.52.28-.87.5-1.07-1.78-.2-3.64-.89-3.64-3.95 0-.87.31-1.59.82-2.15-.08-.2-.36-1.02.08-2.12 0 0 .67-.21 2.2.82a7.6 7.6 0 0 1 4 0c1.53-1.04 2.2-.82 2.2-.82.44 1.1.16 1.92.08 2.12.51.56.82 1.27.82 2.15 0 3.07-1.87 3.75-3.65 3.95.29.25.54.73.54 1.48v2.2c0 .21.15.46.55.38A8 8 0 0 0 16 8c0-4.42-3.58-8-8-8z"/></svg>"###;
const THEME_BOOT: &str = "<script>try{if(localStorage.getItem('paperlane-theme')==='dark')document.documentElement.dataset.theme='dark'}catch(e){}</script>";
const LEAN_FIELDS: &[&str] = &[
    "status",
    "sorries",
    "depends_on_sorry",
    "theorems",
    "declarations",
    "axioms",
    "axiom_note",
    "reason",
    "lean_errors",
    "detail",
    "reviewed_at",
    "commit",
    "source",
    "requested_commit",
    "toolchain",
    "mathlib",
    "path",
    "assumptions",
    "reports",
    "lean_files",
    "lean_lines",
    "build_seconds",
    "checked_at",
    "run",
    "theorem_report",
    "custom_build",
    "custom_build_requirement",
    "build_targets",
    "build_errors",
    "staged_build",
];
