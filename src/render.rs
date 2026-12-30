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

mod catalogue;
mod dataset;
mod feeds;
mod lab_reports;
mod reports;

use catalogue::{catalogue_cards, index_data, summary};
use reports::{
    axioms_html, build_errors_html, citation_link, facts_html, mapping_sections, receipt_urls,
    theorem_count_html, theorem_report_html,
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
// Keys are the rendered project keys (including scoped projects), not just
// repository names. History positions refer to the frozen input order.
struct Receipts {
    repo: String,
    current: String,
    history: Vec<String>,
}

struct Site<'a> {
    receipts: HashMap<String, Receipts>,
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
    fn record_path(&self, key: &str, repo: &str, result: &V) -> String {
        self.receipts
            .get(key)
            .filter(|paths| paths.repo == repo)
            .map(|paths| paths.current.clone())
            .unwrap_or_else(|| lc::evidence_record(repo, result, false).0)
    }

    fn history_links(&self, key: &str) -> &[String] {
        self.receipts
            .get(key)
            .map_or(&[], |paths| paths.history.as_slice())
    }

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

fn rank(v: &V) -> usize {
    lc::STATUSES
        .iter()
        .position(|&s| s == v.s("status"))
        .unwrap_or(99)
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

fn increment(obj: &mut V, key: &str, n: usize) {
    obj[key] = json!(obj.n(key) + n)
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

    fn static_pages(&self, latest: &V, paths: &[String], cards: &[V]) -> Result<()> {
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
            spaced(&json!({"date":latest,"catalogue":format!("{base}/lean/catalogue.json")}))
                + "\n",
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
        days.clone(),
        out,
        base,
        goatcounter,
        lean.clone(),
        licences,
        history.clone(),
        hex_data.clone(),
        discovered.clone(),
        source_builds,
        requested,
    )
}

/// Stage the entire tree before replacing a previous Paperlane build.
#[allow(clippy::too_many_arguments)]
pub fn build_owned(
    days: V,
    out: &Path,
    base: &str,
    goatcounter: &str,
    mut lean: V,
    licences: &V,
    history: impl Into<crate::report_store::RenderHistory>,
    hex_data: V,
    discovered: V,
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
    let mut site = Site {
        receipts: HashMap::new(),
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
    let latest = days[0]["date"].clone();
    let mut arxiv = crate::into_rows(days);
    arxiv.extend(crate::into_rows(lc::registered()?));
    let mut hex = crate::into_rows(hexagon::days(&hex_data));
    drop(hex_data);
    let requests = paper_requests::days(requested);
    for d in crate::into_rows(discovered)
        .into_iter()
        .chain(crate::into_rows(requests))
    {
        match d.s("source") {
            "arxiv" => arxiv.push(d),
            "hexagon" => hex.push(d),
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
    let crate::report_store::RenderHistory {
        rows: mut history,
        reports,
    } = history.into();
    projects::attach(
        &mut all,
        &mut lean,
        &mut history,
        &lc::load(Path::new("data/project-links.json"))?,
        Path::new("data/scoped"),
    )?;
    // Freeze links only after all pinned projects have been attached.
    for (key, result) in lean.pairs() {
        let paths = site.evidence(key, result, &history[key], &reports)?;
        ensure!(
            paths.history.len() == history[key].list().len(),
            "Missing receipt links for {key}"
        );
        site.receipts.insert(key.clone(), paths);
    }
    drop(reports);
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
    drop(all);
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
    site.static_pages(&latest, &paths, &cards)?;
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

#[cfg(test)]
mod tests;
