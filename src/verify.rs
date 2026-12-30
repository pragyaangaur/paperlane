//! Independent release checks. Follow the same URLs a client would use.
use crate::{dump, read_json};
use anyhow::{Context, Result, ensure};
use regex::Regex;
use serde::Deserialize;
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::Read,
    path::{Path, PathBuf},
};
fn text(v: &V) -> Result<&str> {
    v.as_str().context("missing string")
}
fn items(v: &V) -> Result<&Vec<V>> {
    v.as_array().context("expected list")
}
fn digest(b: &[u8]) -> String {
    hex::encode(Sha256::digest(b))
}
fn local(site: &Path, base: &str, url: &str) -> Result<PathBuf> {
    let relative = url
        .strip_prefix(base)
        .with_context(|| format!("URL outside site: {url}"))?;
    let file = site
        .join(
            percent_encoding::percent_decode_str(if relative.is_empty() {
                "index.html"
            } else {
                relative
            })
            .decode_utf8()?
            .as_ref(),
        )
        .canonicalize()
        .with_context(|| format!("Missing local evidence for {url}"))?;
    ensure!(
        file.starts_with(site) && file.is_file(),
        "Invalid evidence path {url}"
    );
    Ok(file)
}
// Hash the original bytes, then keep only the fields used for cross-checks.
// The same receipt may be linked from many papers and include a large proof report.
#[derive(Deserialize)]
struct Receipt {
    result: Evidence,
}
#[derive(Deserialize)]
struct Evidence {
    #[serde(default)]
    repo: V,
    #[serde(default)]
    commit: V,
    #[serde(default)]
    path: V,
    status: V,
    #[serde(default)]
    sorries: V,
    #[serde(default)]
    depends_on_sorry: V,
}
fn receipt(path: &Path) -> Result<Evidence> {
    let raw = fs::read(path)?;
    ensure!(
        path.file_stem().and_then(|p| p.to_str()) == Some(digest(&raw).as_str()),
        "Receipt digest mismatch: {}",
        path.display()
    );
    let result = serde_json::from_slice::<Receipt>(&raw)?.result;
    ensure!(
        result.status != "builds"
            || (result.sorries.as_u64().unwrap_or(0) == 0 && result.depends_on_sorry != true),
        "Contradictory proof-gap evidence: {}",
        path.display()
    );
    Ok(result)
}
fn verify_downloads(site: &Path, manifest: &V, base: &str) -> Result<()> {
    let root = site.join("lean");
    let api = root.join("v1");
    ensure!(
        manifest["revision"] == fs::read_to_string(site.join("commit.txt"))?.trim(),
        "Build manifest and deployed revision differ"
    );
    let mut bundle = zip::ZipArchive::new(fs::File::open(api.join("builds.zip"))?)?;
    ensure!(bundle.len() == 4, "Unexpected dataset bundle contents");
    for name in ["manifest.json", "builds.jsonl", "builds.json", "builds.csv"] {
        let bytes = fs::read(api.join(name))?;
        let mut archived = Vec::new();
        bundle.by_name(name)?.read_to_end(&mut archived)?;
        ensure!(bytes == archived, "Stale dataset bundle member: {name}");
        if name == "manifest.json" {
            continue;
        }
        let meta = if name == "builds.jsonl" {
            manifest
        } else {
            &manifest["downloads"][name]
        };
        ensure!(
            meta["bytes"] == bytes.len() && meta["sha256"] == digest(&bytes),
            "Manifest mismatch for {name}"
        );
    }
    let data = read_json(&api.join("builds.json"))?;
    let rows = items(&data["builds"])?;
    let jsonl = fs::read_to_string(api.join("builds.jsonl"))?;
    let mut lines = jsonl.lines();
    for row in rows {
        let line = lines.next().context("Missing build row")?;
        ensure!(
            *row == serde_json::from_str::<V>(line)?,
            "Inconsistent build rows"
        );
    }
    ensure!(
        lines.next().is_none() && manifest["rows"] == rows.len(),
        "Inconsistent build rows"
    );
    drop(jsonl);
    let mut table = csv::Reader::from_path(api.join("builds.csv"))?;
    ensure!(
        table.records().try_fold(0usize, |n, r| r.map(|_| n + 1))? == rows.len(),
        "Wrong number of CSV rows"
    );
    let prefix = format!("{base}lean/");
    let mut receipts = HashMap::new();
    for row in rows {
        let page = local(&root, &prefix, text(&row["page"])?)?;
        ensure!(
            page.extension().is_some_and(|s| s == "html") && page.with_extension("svg").is_file(),
            "Missing project badge {}",
            page.display()
        );
        let path = local(&root, &prefix, text(&row["record_url"])?)?;
        if !receipts.contains_key(&path) {
            receipts.insert(path.clone(), receipt(&path)?);
        }
        let evidence = &receipts[&path];
        for (field, value) in [
            ("repo", &evidence.repo),
            ("commit", &evidence.commit),
            ("path", &evidence.path),
            ("status", &evidence.status),
        ] {
            ensure!(
                value.as_str().unwrap_or("") == row[field].as_str().unwrap_or(""),
                "Receipt disagrees on {field}: {}",
                path.display()
            );
        }
    }
    println!(
        "Verified {} build rows against {} receipts",
        rows.len(),
        receipts.len()
    );
    Ok(())
}
fn verify_search(site: &Path, base: &str) -> Result<HashSet<String>> {
    let xml = fs::read_to_string(site.join("sitemap.xml"))?;
    let tree = roxmltree::Document::parse(&xml)?;
    let mut urls = HashSet::new();
    let mut titles = HashSet::new();
    ensure!(
        fs::read_to_string(site.join("check.html"))?.contains(r#"name="robots" content="noindex"#),
        "Temporary checks must be excluded from indexing"
    );
    let title = Regex::new(r"(?s)<title>(.*?)</title>")?;
    let canonical = Regex::new(r#"<link rel="canonical" href="([^"]+)""#)?;
    let desc = Regex::new(r#"<meta name="description" content="[^"]+""#)?;
    let schema = Regex::new(r#"(?s)<script type="application/ld\+json">(.*?)</script>"#)?;
    let alternate = Regex::new(
        r#"<link rel="alternate" type="(?:application/json|text/markdown|text/plain)" href="([^"]+)""#,
    )?;
    for node in tree.descendants().filter(|n| n.has_tag_name("loc")) {
        let url = node.text().context("empty sitemap entry")?;
        ensure!(
            urls.insert(url.to_owned()) && !url.contains(['?', '#']),
            "Unexpected or duplicate URL in sitemap: {url}"
        );
        let html = fs::read_to_string(local(site, base, url)?)?;
        let head = html.split("</head>").next().unwrap();
        let cap = title.captures(head).context("Missing page title")?;
        let name = html_escape::decode_html_entities(&cap[1])
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        ensure!(
            !name.is_empty() && titles.insert(name),
            "Missing or duplicate page title at {url}"
        );
        let links = canonical
            .captures_iter(head)
            .map(|c| html_escape::decode_html_entities(&c[1]).into_owned())
            .collect::<Vec<_>>();
        ensure!(
            links == [url] && !head.contains("content=\"noindex") && desc.is_match(head),
            "Invalid index entry: {url}"
        );
        ensure!(schema.is_match(head), "Missing structured data: {url}");
        for c in schema.captures_iter(head) {
            ensure!(
                serde_json::from_str::<V>(&c[1])?["url"] == url,
                "Invalid structured data: {url}"
            )
        }
        for c in alternate.captures_iter(head) {
            local(site, base, &html_escape::decode_html_entities(&c[1]))?;
        }
    }
    ensure!(urls.contains(base), "Missing homepage");
    println!("Verified {} canonical sitemap URLs", urls.len());
    Ok(urls)
}
#[derive(Deserialize)]
struct Index<T> {
    papers: HashMap<String, T>,
}
#[derive(Deserialize)]
struct CatalogueIdentity {
    id: String,
    source: String,
    title: String,
}
#[derive(Deserialize)]
struct LookupIdentity {
    version: V,
    page: String,
}

fn verify_papers(site: &Path, base: &str, urls: &HashSet<String>) -> Result<()> {
    let api = site.join("lean/v1");
    let Index { papers } = serde_json::from_slice::<Index<CatalogueIdentity>>(&fs::read(
        site.join("lean/catalogue.json"),
    )?)?;
    let Index { papers: lookup } =
        serde_json::from_slice::<Index<LookupIdentity>>(&fs::read(site.join("check-index.json"))?)?;
    ensure!(
        papers.len() == lookup.len() && papers.keys().all(|k| lookup.contains_key(k)),
        "Catalogue and lookup differ"
    );
    let mut records = HashSet::new();
    let mut receipts = HashSet::new();
    let mut outcomes = json!({"builds":0,"sorry":0,"fails":0,"timeout":0,"error":0});
    let version = Regex::new(r"v[0-9]+$")?;
    let mut checked = 0;
    for (k, p) in &papers {
        let slug = p.id.replace('/', "-");
        let e = read_json(&api.join(&p.source).join(format!("{slug}.json")))?;
        let url = text(&e["page"])?;
        let md = fs::read_to_string(local(site, base, url)?.with_extension("md"))?;
        ensure!(
            e["version"] == lookup[k].version
                && e["key"] == *k
                && e["title"] == p.title
                && url == format!("{base}{}", lookup[k].page)
                && md.contains(url)
                && md.contains(text(&e["source_url"])?),
            "Paper identity mismatch for {k}"
        );
        let projects = items(&e["projects"])?
            .iter()
            .filter(|r| r["record_url"].as_str().is_some_and(|s| !s.is_empty()))
            .collect::<Vec<_>>();
        ensure!(
            projects.is_empty() == (e["stage"] != "checked")
                && projects.is_empty() != urls.contains(url),
            "Paper evidence and indexing disagree for {k}"
        );
        if projects.is_empty() {
            continue;
        }
        checked += 1;
        let cross = e["arxiv_id"]
            .as_str()
            .filter(|s| p.source == "hexagon" && !s.is_empty());
        records.insert(
            cross
                .map(|s| format!("arxiv:{}", version.replace(s, "")))
                .unwrap_or_else(|| k.clone()),
        );
        let status = ["builds", "sorry", "fails", "timeout", "error"]
            .into_iter()
            .find(|s| projects.iter().any(|r| r["status"] == *s))
            .context("Unknown paper outcome")?;
        outcomes[status] = json!(outcomes[status].as_u64().unwrap() + 1);
        for r in projects {
            let u = text(&r["record_url"])?;
            receipts.insert(u.to_owned());
            let result = receipt(&local(site, base, u)?)?;
            ensure!(
                r["status"] == result.status && md.contains(u),
                "Receipt mismatch for {k}"
            );
            if let Some(link) = r["citation_url"].as_str().filter(|s| !s.is_empty()) {
                ensure!(
                    fs::read_to_string(local(site, base, link)?)?.contains(u),
                    "Wrong citation for {k}"
                )
            }
            if r["commit"].as_str().is_some_and(|s| !s.is_empty()) {
                ensure!(
                    r["commit"] == result.commit && r["path"] == result.path,
                    "Scope mismatch for {k}"
                )
            }
            for f in ["report", "badge"] {
                local(
                    site,
                    "",
                    text(&r[f])?.strip_prefix(base).unwrap_or(text(&r[f])?),
                )?;
            }
        }
    }
    let stats = read_json(&api.join("stats.json"))?;
    ensure!(
        stats["paper_outcomes"] == outcomes
            && stats["checked"] == checked
            && stats["clean"] == outcomes["builds"]
            && stats["distinct_receipts"] == receipts.len()
            && stats["checked_after_explicit_links"] == records.len(),
        "Coverage totals disagree"
    );
    println!("Verified {} paper records", papers.len());
    Ok(())
}
fn verify_labs(site: &Path, base: &str) -> Result<()> {
    let api = site.join("lean/v1");
    let idx = read_json(&api.join("labs.json"))?;
    let mut topics = HashSet::new();
    let mut counts = HashMap::new();
    let mut targeted = idx["pending"]
        .as_object()
        .context("pending")?
        .values()
        .filter_map(V::as_u64)
        .sum::<u64>();
    for check in items(&idx["latest"])? {
        ensure!(
            topics.insert((&check["repo"], &check["topic"])),
            "Duplicate current lab topic"
        );
        let mut ev = check.clone();
        for k in ["receipt", "baseline", "new_names"] {
            ev.as_object_mut().unwrap().shift_remove(k);
        }
        let id = text(&ev["id"])?.to_owned();
        ensure!(
            check["receipt"] == format!("{base}lean/v1/labs/{id}.json"),
            "Lab receipt URL mismatch"
        );
        ev.as_object_mut().unwrap().shift_remove("id");
        ensure!(
            digest(dump(&ev, Some(usize::MAX), true, true)?.as_bytes()) == id,
            "Lab receipt mismatch"
        );
        ev["id"] = json!(id);
        ensure!(
            read_json(&api.join(format!("labs/{id}.json")))? == ev,
            "Lab receipt evidence mismatch"
        );
        for names in check["targets"].as_object().context("targets")?.values() {
            targeted += items(names)?.len() as u64
        }
        for row in items(&check["rows"])? {
            *counts.entry(text(&row["status"])?).or_insert(0u64) += 1
        }
    }
    let count = |k: &str| counts.get(k).copied().unwrap_or(0);
    ensure!(
        idx["totals"]
            == json!({"targeted":targeted,"inspected":counts.values().sum::<u64>(),"standard":count("standard"),"gaps":count("gap"),"extra_axioms":count("extra_axioms")}),
        "Lab totals disagree"
    );
    println!("Verified {} current lab receipts", topics.len());
    Ok(())
}
pub fn run(site: &Path) -> Result<()> {
    let site = site.canonicalize()?;
    let m = read_json(&site.join("lean/v1/manifest.json"))?;
    let base = format!("{}/", text(&m["base_url"])?.trim_end_matches('/'));
    verify_labs(&site, &base)?;
    let urls = verify_search(&site, &base)?;
    verify_papers(&site, &base, &urls)?;
    verify_downloads(&site, &m, &base)
}
#[test]
fn outside_urls_rejected() {
    assert!(local(Path::new("/tmp"), "https://site/", "https://elsewhere/").is_err());
}

#[test]
fn reject_a_clean_status_with_positive_gap_evidence() -> Result<()> {
    let folder = tempfile::tempdir()?;
    for (status, count, dependency, valid) in [
        ("builds", 0, false, true),
        ("builds", 1, false, false),
        ("builds", 0, true, false),
        ("sorry", 2, false, true),
    ] {
        let data =
            json!({"result":{"status":status,"sorries":count,"depends_on_sorry":dependency}})
                .to_string();
        let file = folder
            .path()
            .join(format!("{}.json", digest(data.as_bytes())));
        fs::write(&file, data)?;
        assert_eq!(receipt(&file).is_ok(), valid);
    }
    Ok(())
}
