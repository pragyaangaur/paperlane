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
    path::{Path, PathBuf},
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
    utf8_percent_encode(
        text,
        &NON_ALPHANUMERIC
            .remove(b'-')
            .remove(b'.')
            .remove(b'_')
            .remove(b'~'),
    )
    .to_string()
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
