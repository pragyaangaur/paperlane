//! Bounded discovery beyond announcement metadata. Only metadata and observed links persist.
use crate::{
    USER_AGENT, arxiv,
    hexagon::{self, text, timestamp},
    leancheck::{iso, now, valid_repo},
    signals,
};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, TimeDelta, Utc};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    io::Read,
    path::Path,
    sync::LazyLock,
    thread::sleep,
    time::Duration,
};
type Object = Map<String, Value>;
type Time = DateTime<Utc>;
pub const STORE: &str = "data/discovery.json";
pub const MAX_DOWNLOAD: usize = 12 * 1024 * 1024;
pub const MAX_TEXT: usize = 3 * 1024 * 1024;
const REVISIT: TimeDelta = TimeDelta::days(14);
macro_rules! re {
    ($s:literal) => {{
        static RE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new($s).unwrap());
        &*RE
    }};
}
mod readme;
mod source;
pub use readme::{github_matches, matches_paper, readme_body, referenced_papers};
pub use source::{inspect_source, manuscript_body, paper_text, read_manuscript, source_links};

fn arr(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn source_of(p: &Value) -> &str {
    p["source"].as_str().unwrap_or("arxiv")
}
pub fn key(p: &Value) -> String {
    format!(
        "{}:{}v{}",
        source_of(p),
        text(&p["id"]),
        p["version"].as_u64().unwrap_or(1)
    )
}
pub fn load(path: &Path) -> Result<Value> {
    if path.try_exists()? {
        crate::read_json(path)
    } else {
        Ok(json!({"schema":1,"papers":{}}))
    }
}
pub fn save(store: &Value, path: &Path) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?
    }
    crate::replace(path, crate::pretty(store)?.as_bytes())
}
pub fn days(data: &Value) -> Value {
    let mut groups = BTreeMap::new();
    for entry in data["papers"]
        .as_object()
        .into_iter()
        .flat_map(|m| m.values())
    {
        let p = &entry["paper"];
        let sig = &p["signals"];
        if sig["mentions_lean"] != true && sig["lean_repo"] != true {
            continue;
        }
        groups
            .entry((text(&entry["listed"]), source_of(p)))
            .or_insert_with(Vec::new)
            .push(p)
    }
    groups
        .into_iter()
        .rev()
        .map(|((date, source), papers)| json!({"date":date,"source":source,"papers":papers}))
        .collect()
}
pub fn read_bytes(url: &str, limit: usize, token: Option<&str>) -> Result<Vec<u8>> {
    let mut req = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(35))
        .user_agent(USER_AGENT)
        .build()?
        .get(url);
    if let Some(t) = token {
        req = req.bearer_auth(t)
    }
    let mut body = Vec::new();
    req.send()?
        .error_for_status()?
        .take(limit as u64 + 1)
        .read_to_end(&mut body)?;
    ensure!(
        body.len() <= limit,
        "discovery response exceeded size limit"
    );
    Ok(body)
}
pub fn github_json(path: &str, token: Option<&str>) -> Result<Value> {
    Ok(serde_json::from_slice(&read_bytes(
        &format!("https://api.github.com/{path}"),
        MAX_TEXT,
        token,
    )?)?)
}
fn search_path(args: &[(&str, &str)]) -> String {
    format!(
        "search/repositories?{}",
        url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(args)
            .finish()
    )
}
pub(crate) fn resolve(repo: &str, reference: &str, token: Option<&str>) -> Option<String> {
    if reference.is_empty() || reference.chars().count() > 150 {
        return None;
    }
    const ENCODE: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'~');
    let encoded = percent_encoding::utf8_percent_encode(reference, ENCODE);
    github_json(&format!("repos/{repo}/commits/{encoded}"), token).ok()?["sha"]
        .as_str()
        .map(str::to_owned)
}
fn arxiv_paper(e: &Value) -> Value {
    let mut paper = arxiv::paper(
        e,
        &Value::Null,
        if e["version"].as_u64().unwrap_or(1) > 1 {
            "replace"
        } else {
            "new"
        },
    );
    paper["source"] = "arxiv".into();
    paper
}
fn hexagon_paper(work: &Value) -> Result<Value> {
    let mut p = hexagon::normalise(work)?;
    p["signals"] = signals::compute(
        &hexagon::candidate(&p, work),
        &mut json!({}),
        false,
        None,
        None,
    )?;
    Ok(p)
}
pub fn fetch_version(source: &str, ident: &str) -> Result<Value> {
    if source == "hexagon" {
        let work = hexagon::read_work(ident)?;
        ensure!(
            work["status"] == "published",
            "This work is not publicly available."
        );
        let p = hexagon_paper(&work)?;
        ensure!(
            !ident.contains('v') || format!("{}v{}", text(&p["id"]), p["version"]) == ident,
            "The requested version is unavailable."
        );
        return Ok(p);
    }
    let m = arxiv::ID_RE
        .captures(ident)
        .context("Invalid arXiv identifier")?;
    let url = arxiv::api_url(&[("id_list", ident), ("max_results", "1")]);
    let (_, rows) = arxiv::parse_api(&arxiv::http_get(&url, 2)?)?;
    let e = rows
        .first()
        .filter(|e| {
            text(&e["id"]) == &m[1]
                && m.get(2)
                    .is_none_or(|v| v.as_str().parse::<u64>().ok() == e["version"].as_u64())
        })
        .context("The requested paper or version is unavailable.")?;
    let mut paper = arxiv_paper(e);
    paper["signals"] = signals::compute(&paper, &mut json!({}), false, None, None)?;
    Ok(paper)
}
fn checks_for(sig: &Value) -> Object {
    arr(&sig["github"])
        .iter()
        .map(|g| (text(&g["repo"]).to_ascii_lowercase(), g.clone()))
        .collect()
}
fn excluded(sig: &Value) -> BTreeSet<String> {
    arr(&sig["excluded_github"])
        .iter()
        .filter_map(Value::as_str)
        .map(str::to_owned)
        .collect()
}
fn finish(sig: &mut Value, checks: Object) {
    let lean = checks.values().any(|g| g["lean"] == true);
    sig["github"] = checks.into_iter().map(|(_, v)| v).collect();
    sig["lean_repo"] = lean.into()
}
pub fn add_candidate(
    store: &mut Value,
    p: &Value,
    listed: Option<&str>,
    requested: bool,
) -> Result<bool> {
    let mut p = p.clone();
    p["source"] = source_of(&p).into();
    let mut sig = if p["signals"].as_object().is_some_and(|m| !m.is_empty()) {
        p["signals"].clone()
    } else {
        signals::compute(&p, &mut json!({}), false, None, None)?
    };
    if !(requested
        || sig["mentions_lean"] == true
        || !arr(&sig["code_links"]).is_empty()
        || sig["lean_repo"] == true
        || !arr(&p["formalizations"]).is_empty())
    {
        return Ok(false);
    }
    let ident = key(&p);
    let old = &store["papers"][&ident];
    if !old.is_null() {
        let previous = &old["paper"]["signals"];
        if !old["paper"]["source_artifact"].is_null() && p["source_artifact"].is_null() {
            p["source_artifact"] = old["paper"]["source_artifact"].clone()
        }
        let mut checks = checks_for(&sig);
        let mut removed = excluded(previous);
        removed.extend(excluded(&sig));
        removed.retain(|s| !checks.contains_key(s));
        for g in arr(&previous["github"]) {
            let key = text(&g["repo"]).to_ascii_lowercase();
            if removed.contains(&key) && g["discovery"] == "paper source or PDF" {
                continue;
            }
            if checks.get(&key).is_none_or(|new| {
                g["lean"] == true
                    && (new["lean"] != true
                        || !text(&g["discovery_url"]).is_empty()
                        || text(&new["discovery"]).is_empty())
            }) {
                checks.insert(key, g.clone());
            }
        }
        finish(&mut sig, checks);
        if !removed.is_empty()
            || !arr(&previous["excluded_github"]).is_empty()
            || !arr(&sig["excluded_github"]).is_empty()
        {
            sig["excluded_github"] = json!(removed)
        }
        sig["mentions_lean"] =
            (sig["mentions_lean"] == true || previous["mentions_lean"] == true).into();
        let mut urls = vec![];
        for u in arr(&sig["code_links"])
            .iter()
            .chain(arr(&previous["code_links"]))
        {
            if !urls.contains(u) {
                urls.push(u.clone())
            }
        }
        sig["code_links"] = urls.into();
    }
    p["signals"] = sig;
    let date = old["listed"]
        .as_str()
        .or(listed)
        .or_else(|| text(&p["published"]).get(..10))
        .map(str::to_owned)
        .unwrap_or_else(|| now().date_naive().to_string());
    let mut row = old.clone();
    row["paper"] = p;
    row["listed"] = date.into();
    let changed = &row != old;
    store["papers"][ident] = row;
    Ok(changed)
}
fn canonical_repo(canonical: &mut Value, repo: &str) -> String {
    let key = repo.to_ascii_lowercase();
    if canonical[&key].is_null() {
        canonical[&key] = repo.into()
    }
    text(&canonical[&key]).to_owned()
}

struct Scan<'a> {
    cache: &'a mut Value,
    canonical: &'a mut Value,
    token: Option<&'a str>,
}
impl Scan<'_> {
    fn observe(&mut self, p: &Value, checks: &mut Object, links: &Object) {
        for (repo, record) in links {
            if signals::unrelated(p, repo, "arxiv") || signals::shared(repo) {
                continue;
            }
            let actual = canonical_repo(self.canonical, repo);
            let key = actual.to_ascii_lowercase();
            let mut detail = signals::resolve_link(text(&record[1]), |reference| {
                resolve(&actual, reference, self.token)
            });
            let revision = detail["linked_revision"].as_str();
            let hint = detail["project_hint"].as_str();
            if let Some(old) = checks.get(&key).filter(|o| {
                o["lean"] == true
                    && revision.is_none_or(|r| o["linked_revision"] == r)
                    && hint.is_none_or(|h| o["project_hint"] == h)
            }) {
                detail["discovery"] = record[0].clone();
                detail
                    .as_object_mut()
                    .unwrap()
                    .extend(old.as_object().unwrap().clone());
                checks.insert(key, detail);
            } else {
                let mut observed =
                    signals::lean_check(&actual, self.cache, self.token, revision, hint);
                observed
                    .as_object_mut()
                    .unwrap()
                    .extend(detail.as_object().unwrap().clone());
                observed["discovery"] = record[0].clone();
                checks.insert(key, observed);
            }
        }
    }
    fn inspect(
        &mut self,
        entry: &mut Value,
        read: impl FnOnce(&Value) -> (String, Value),
        search: impl FnOnce(&Value, Option<&str>) -> Result<Vec<String>>,
        search_unmentioned: bool,
    ) -> Result<()> {
        let mut p = entry["paper"].clone();
        let mut sig = p["signals"].clone();
        let mut checks = checks_for(&sig);
        checks.retain(|repo, _| !signals::unrelated(&p, repo, "arxiv"));
        let mut links: Object = signals::preferred_repo_links(&sig["code_links"])
            .into_iter()
            .map(|(r, u)| (r, json!(["paper metadata", u])))
            .collect();
        if source_of(&p) == "hexagon"
            && timestamp(&entry["detail_checked_at"]).is_none_or(|t| now() - t >= REVISIT)
        {
            let ident = format!("{}v{}", text(&p["id"]), p["version"].as_u64().unwrap_or(1));
            match hexagon::read_work(&ident).and_then(|raw| hexagon_paper(&raw)) {
                Ok(detail) => {
                    sig["mentions_lean"] = (sig["mentions_lean"] == true
                        || detail["signals"]["mentions_lean"] == true)
                        .into();
                    p["formalizations"] = detail["formalizations"].clone();
                    entry["detail_checked_at"] = iso(now()).into();
                    links.extend(
                        signals::preferred_repo_links(&detail["signals"]["code_links"])
                            .into_iter()
                            .map(|(r, u)| (r, json!(["Hexagon work metadata", u]))),
                    );
                }
                Err(e) => eprintln!("Hexagon detail lookup failed for {}: {e}", key(&p)),
            }
        }
        self.observe(&p, &mut checks, &links);
        if !checks.values().any(|g| g["lean"] == true) || entry["source_scanned"] != true {
            let (content, artifact) = read(&p);
            if !artifact.is_null() {
                p["source_artifact"] = artifact;
                sig["mentions_lean"] = true.into()
            }
            if !content.is_empty() || !p["source_artifact"].is_null() {
                entry["source_scanned"] = true.into()
            }
            if signals::LEAN_RE.is_match(&manuscript_body(&content)) {
                sig["mentions_lean"] = true.into()
            }
            let manuscript = source_links(&content);
            if entry["source_scanned"] == true {
                let present: HashSet<_> = links
                    .keys()
                    .chain(manuscript.keys())
                    .map(|s| s.to_ascii_lowercase())
                    .collect();
                let mut removed = excluded(&sig);
                checks.retain(|key, g| {
                    if g["discovery"] == "paper source or PDF" && !present.contains(key) {
                        removed.insert(key.clone());
                        false
                    } else {
                        true
                    }
                });
                sig["excluded_github"] = json!(removed);
            }
            self.observe(
                &p,
                &mut checks,
                &manuscript
                    .into_iter()
                    .map(|(r, u)| (r, json!(["paper source or PDF", u])))
                    .collect(),
            );
        }
        if search_unmentioned
            || (sig["mentions_lean"] == true && !checks.values().any(|g| g["lean"] == true))
        {
            match search(&p, self.token) {
                Ok(found) => self.observe(
                    &p,
                    &mut checks,
                    &found
                        .into_iter()
                        .map(|r| {
                            let url = format!("https://github.com/{r}");
                            (r, json!(["GitHub README matches paper", url]))
                        })
                        .collect(),
                ),
                Err(e) if search_unmentioned => {
                    eprintln!("Repository search unavailable: {e}");
                    entry["search_warning"] = true.into()
                }
                Err(e) => {
                    p["signals"] = sig;
                    entry["paper"] = p;
                    return Err(e);
                }
            }
        }
        if !arr(&sig["excluded_github"]).is_empty() {
            let mut removed = excluded(&sig);
            removed.retain(|k| !checks.contains_key(k));
            sig["excluded_github"] = json!(removed)
        }
        finish(&mut sig, checks);
        p["signals"] = sig;
        entry["paper"] = p;
        entry["attempted_at"] = iso(now()).into();
        Ok(())
    }
}
pub fn discover_one(
    entry: &mut Value,
    cache: &mut Value,
    canonical: &mut Value,
    token: Option<&str>,
    search_unmentioned: bool,
) -> Result<()> {
    Scan {
        cache,
        canonical,
        token,
    }
    .inspect(entry, read_manuscript, github_matches, search_unmentioned)
}
