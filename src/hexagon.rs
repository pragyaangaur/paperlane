//! Hexagon works API. Cursors advance only after all pages have been validated.
use crate::{
    USER_AGENT, categories, discovery,
    leancheck::{iso, now, valid_repo},
    signals,
};
use anyhow::{Context, Result, bail, ensure};
use chrono::{DateTime, NaiveDate, NaiveDateTime, TimeDelta, Utc};
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    path::Path,
    sync::LazyLock,
    thread::{self, sleep},
    time::Duration,
};
pub const STORE: &str = "data/hexagon.json";
pub(crate) const API: &str = "https://hexagonmath.org/api/v1/works";
pub static ID_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{4}\.\d{5}$").unwrap());
pub static VERSIONED_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d{4}\.\d{5}(?:v[1-9]\d*)?$").unwrap());
pub static ARXIV_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:\d{4}\.\d{4,5}|[A-Za-z.-]+/\d{7})(?:v[1-9]\d*)?$").unwrap());
pub fn timestamp(value: &Value) -> Option<DateTime<Utc>> {
    let s = value.as_str()?;
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|t| t.to_utc())
        .or_else(|| s.parse::<NaiveDateTime>().ok().map(|t| t.and_utc()))
        .or_else(|| {
            s.parse::<NaiveDate>()
                .ok()?
                .and_hms_opt(0, 0, 0)
                .map(|t| t.and_utc())
        })
}
fn retryable(status: Option<u16>) -> bool {
    matches!(status, None | Some(429 | 500 | 502 | 503 | 504))
}
pub(crate) fn get_json(url: &str) -> Result<Value> {
    let client = reqwest::blocking::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(60))
        .build()?;
    for attempt in 1..=3 {
        match client
            .get(url)
            .header("Accept", "application/json")
            .send()
            .and_then(|r| r.error_for_status()?.bytes())
        {
            Ok(bytes) => return Ok(serde_json::from_slice(&bytes)?),
            Err(err) if attempt == 3 || !retryable(err.status().map(|s| s.as_u16())) => {
                return Err(err.into());
            }
            Err(_) => sleep(Duration::from_secs(3 * attempt)),
        }
    }
    unreachable!()
}
fn read_works(
    since: DateTime<Utc>,
    mut get: impl FnMut(&str) -> Result<Value>,
    pause: impl Fn(Duration),
) -> Result<Vec<Value>> {
    let mut result = vec![];
    let mut seen = HashSet::new();
    let mut cursor = None::<String>;
    for _ in 0..200 {
        let mut url = url::Url::parse(API)?;
        url.query_pairs_mut().append_pair("limit", "100");
        if let Some(c) = &cursor {
            url.query_pairs_mut().append_pair("cursor", c);
        }
        let data = get(url.as_str())?;
        let works = data["works"]
            .as_array()
            .context("Unexpected Hexagon response")?;
        let page = &data["page"];
        ensure!(page.is_object(), "Unexpected Hexagon pagination");
        let mut cutoff = false;
        for work in works {
            if timestamp(&work["publishedAt"])
                .context("Hexagon work has no valid publication timestamp")?
                < since
            {
                cutoff = true
            } else {
                result.push(work.clone())
            }
        }
        if cutoff || page["has_more"] != true {
            return Ok(result);
        }
        let next = page["next_cursor"]
            .as_str()
            .context("Hexagon pagination did not advance")?;
        ensure!(
            !next.is_empty() && seen.insert(next.to_owned()),
            "Hexagon pagination did not advance"
        );
        cursor = Some(next.to_owned());
        pause(Duration::from_millis(500));
    }
    bail!("Hexagon pagination limit reached; no partial fetch was stored")
}
pub fn read_work(id: &str) -> Result<Value> {
    ensure!(
        VERSIONED_RE.is_match(id),
        "Invalid Hexagon identifier: {id}"
    );
    get_json(&format!("{API}/{id}"))?
        .get("work")
        .cloned()
        .context("Missing Hexagon work")
}
pub fn text(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}
fn nonempty(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.is_empty())
}
fn abstract_license(name: &str) -> Option<&'static str> {
    match name {
        "CC BY 4.0" => Some("https://creativecommons.org/licenses/by/4.0/"),
        "CC BY-SA 4.0" => Some("https://creativecommons.org/licenses/by-sa/4.0/"),
        "CC0 1.0" => Some("https://creativecommons.org/publicdomain/zero/1.0/"),
        _ => None,
    }
}
// The historical JSON format preserves exactly six digits when fractional
// seconds are present, including millisecond timestamps from the works API.
fn publication_timestamp(t: DateTime<Utc>) -> String {
    use chrono::SecondsFormat::{Micros, Secs};
    t.to_rfc3339_opts(
        if t.timestamp_subsec_micros() == 0 {
            Secs
        } else {
            Micros
        },
        true,
    )
}
pub fn normalise(work: &Value) -> Result<Value> {
    let id = text(&work["identifier"]);
    let version = work["versionNumber"].as_u64().unwrap_or(0);
    ensure!(
        ID_RE.is_match(id) && version > 0 && nonempty(&work["title"]).is_some(),
        "Malformed Hexagon work identifier or title"
    );
    let published = timestamp(&work["publishedAt"])
        .with_context(|| format!("Missing publishedAt for Hexagon {id}"))?;
    let mut cats = vec![];
    for c in std::iter::once(&work["subject"])
        .chain(work["crossListSubjects"].as_array().into_iter().flatten())
        .filter_map(nonempty)
    {
        if !cats.contains(&c) {
            cats.push(c)
        }
    }
    let mut authors: Vec<_> = work["authors"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| nonempty(&a["name"]))
        .collect();
    if authors.is_empty() {
        authors.extend(nonempty(&work["sponsorName"]))
    }
    let license = nonempty(&work["license"]);
    let allowed = license.and_then(abstract_license);
    let license_url = nonempty(&work["licenseDetails"]["url"])
        .filter(|s| s.starts_with("https://creativecommons.org/"))
        .or(allowed);
    let arxiv = text(&work["arxivId"]);
    let arxiv = arxiv.strip_prefix("arXiv:").unwrap_or(arxiv);
    let arxiv = arxiv.strip_prefix("arxiv:").unwrap_or(arxiv);
    let formalizations: Vec<_> = work["formalizations"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|f| nonempty(&f["platform"]).is_some() && text(&f["url"]).starts_with("https://"))
        .map(|f| json!({"platform":f["platform"],"url":f["url"]}))
        .collect();
    Ok(
        json!({"source":"hexagon","id":id,"version":version,"title":work["title"],"authors":authors,"published":publication_timestamp(published),"updated":work["versionCreatedAt"],"primary_category":cats.first().copied().unwrap_or(""),"categories":cats,"math_categories":categories::math_categories(&json!(cats)),"license":license,"license_url":license_url,"abstract":allowed.map(|_|text(&work["abstract"])),"authorship_mode":nonempty(&work["authorshipMode"]),"human_understanding":nonempty(&work["humanUnderstanding"]),"arxiv_id":ARXIV_RE.is_match(arxiv).then_some(arxiv),"formalizations":formalizations,"links":{"abs":format!("https://hexagonmath.org/abs/{id}v{version}"),"pdf":format!("https://hexagonmath.org/pdf/{id}v{version}")},"announce_type":if version>1{"replace"}else{"new"}}),
    )
}
pub fn load(path: &Path) -> Result<Value> {
    if path.try_exists()? {
        crate::read_json(path)
    } else {
        Ok(json!({"schema":1,"papers":[]}))
    }
}
pub fn days(data: &Value) -> Value {
    let mut groups = BTreeMap::new();
    for p in data["papers"].as_array().into_iter().flatten() {
        let date = text(&p["published"]).get(..10).unwrap_or_default();
        groups.entry(date).or_insert_with(Vec::new).push(p)
    }
    groups
        .into_iter()
        .rev()
        .map(|(date, papers)| json!({"date":date,"source":"hexagon","papers":papers}))
        .collect()
}
pub fn checked_link(repo: &str, url: &str, token: Option<&str>) -> Value {
    let detail = signals::resolve_link(url, |reference| discovery::resolve(repo, reference, token));
    let mut tree = signals::lean_check(
        repo,
        &mut json!({}),
        token,
        detail["linked_revision"].as_str(),
        detail["project_hint"].as_str(),
    );
    tree.as_object_mut()
        .unwrap()
        .extend(detail.as_object().unwrap().clone());
    tree["discovery"] = "explicit paper link".into();
    tree
}
pub fn candidate(p: &Value, work: &Value) -> Value {
    let mut c = p.clone();
    for field in ["abstract", "comments"] {
        c[field] = text(&work[field]).into()
    }
    c
}
fn publication_day(p: &Value) -> &str {
    text(&p["published"]).get(..10).unwrap_or("")
}
fn remember(ids: &mut Map<String, Value>, p: &Value, replace: bool) {
    let key = format!("{}v{}", text(&p["id"]), p["version"]);
    if replace || !ids.contains_key(&key) {
        ids.insert(key, publication_day(p).into());
    }
}
struct Staged {
    paper: Value,
    checks: Vec<(String, String, Option<Value>)>,
}
fn merge(
    old: &Value,
    raw: &[Value],
    when: DateTime<Utc>,
    results: &Value,
    check_github: bool,
    pin: bool,
    check: impl Fn(&str, &str) -> Value + Sync,
) -> Result<Value> {
    let mut papers = Map::new();
    let mut work_ids = old["work_ids"].as_object().cloned().unwrap_or_default();
    let mut canonical: HashMap<_, _> = results
        .as_object()
        .into_iter()
        .flat_map(|m| m.keys())
        .map(|k| (k.to_ascii_lowercase(), k.clone()))
        .collect();
    for p in old["papers"].as_array().into_iter().flatten() {
        remember(&mut work_ids, p, false);
        for g in p["signals"]["github"].as_array().into_iter().flatten() {
            let repo = text(&g["repo"]);
            canonical
                .entry(repo.to_ascii_lowercase())
                .or_insert_with(|| repo.to_owned());
        }
        papers.insert(text(&p["id"]).into(), p.clone());
    }
    let mut pending = BTreeSet::new();
    let mut staged = HashMap::<String, Staged>::new();
    let extra = signals::author_links()?;
    for work in raw.iter().filter(|w| w["status"] == "published") {
        let mut paper = normalise(work)?;
        remember(&mut work_ids, &paper, true);
        let id = text(&paper["id"]).to_owned();
        let prior = papers.get(&id).unwrap_or(&Value::Null);
        if pin || prior["pinned"] == true {
            paper["pinned"] = true.into()
        }
        let version = paper["version"].as_u64();
        if prior["version"].as_u64() > version
            || staged
                .get(&id)
                .is_some_and(|s| s.paper["version"].as_u64() > version)
        {
            continue;
        }
        if !prior.is_null() && work.get("formalizations").is_none() {
            paper["formalizations"] = prior
                .get("formalizations")
                .cloned()
                .unwrap_or_else(|| json!([]))
        }
        // Use the original abstract for discovery even if we cannot redistribute it.
        let found = signals::compute(
            &candidate(&paper, work),
            &mut json!({}),
            false,
            None,
            Some(&extra),
        )?;
        let mut checks = vec![];
        for (repo, link) in signals::preferred_repo_links(&found["code_links"]) {
            if !valid_repo(&repo) {
                continue;
            }
            let key = repo.to_ascii_lowercase();
            let actual = canonical.entry(key).or_insert(repo).clone();
            let url = text(&link).to_owned();
            let prev = prior["signals"]["github"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|g| text(&g["repo"]).eq_ignore_ascii_case(&actual));
            if let Some(g) = prev.filter(|g| {
                g["status"] == "ok"
                    && !g["lean"].is_null()
                    && prior["version"] == paper["version"]
                    && g["discovery_url"] == url
                    && (!check_github || g["revision_unresolved"] != true)
            }) {
                let mut g = g.clone();
                g["repo"] = actual.clone().into();
                checks.push((actual, url, Some(g)));
            } else if check_github {
                pending.insert((actual.clone(), url.clone()));
                checks.push((actual, url, None))
            }
        }
        paper["signals"] = found;
        staged.insert(id, Staged { paper, checks });
    }
    let mut observed = HashMap::new();
    let pairs: Vec<_> = pending.into_iter().collect();
    for chunk in pairs.chunks(6) {
        thread::scope(|scope| {
            let handles: Vec<_> = chunk
                .iter()
                .map(|(repo, url)| scope.spawn(|| check(repo, url)))
                .collect();
            for (pair, handle) in chunk.iter().zip(handles) {
                observed.insert(pair.clone(), handle.join().expect("Hexagon tree worker"));
            }
        });
    }
    for (id, Staged { mut paper, checks }) in staged {
        let checked: Vec<_> = checks
            .into_iter()
            .map(|(repo, url, prev)| prev.unwrap_or_else(|| observed[&(repo, url)].clone()))
            .collect();
        paper["signals"]["lean_repo"] = checked.iter().any(|c| c["lean"] == true).into();
        paper["signals"]["github"] = checked.into();
        papers.insert(id, paper);
    }
    let cutoff = (when - TimeDelta::days(7)).date_naive().to_string();
    let mut kept: Vec<_> = papers
        .into_iter()
        .map(|(_, p)| p)
        .filter(|p| {
            signals::relevant_candidate(p)
                || p["pinned"] == true
                || p["signals"]["github"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|g| g["status"] == "error")
        })
        .collect();
    for p in &mut kept {
        if publication_day(p) < cutoff.as_str() && p["pinned"] != true {
            p["abstract"] = Value::Null
        }
    }
    kept.sort_by(|a, b| {
        (text(&b["published"]), text(&b["id"])).cmp(&(text(&a["published"]), text(&a["id"])))
    });
    if old["papers"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        == kept
        && old["work_ids"].as_object().is_none_or(|m| m == &work_ids)
        && (work_ids.is_empty() || old["work_ids"].is_object())
    {
        return Ok(old.clone());
    }
    Ok(
        json!({"schema":1,"source":"hexagon","fetched_at":iso(when),"work_ids":work_ids,"papers":kept}),
    )
}
pub fn fetch(
    path: &Path,
    initial_days: Option<i64>,
    ids: &[String],
    check_github: bool,
    token: Option<&str>,
    results: &Value,
) -> Result<bool> {
    let when = now();
    let old = load(path)?;
    let since = if let Some(n) = initial_days {
        ensure!(n >= 1, "--days must be positive");
        when.checked_sub_signed(TimeDelta::try_days(n).context("--days too large")?)
            .context("--days too large")?
    } else if let Some(previous) = timestamp(&old["fetched_at"]) {
        when.min(previous) - TimeDelta::days(2)
    } else {
        when - TimeDelta::days(7)
    };
    let raw = if ids.is_empty() {
        read_works(since, get_json, sleep)?
    } else {
        ids.iter()
            .map(|id| read_work(id))
            .collect::<Result<Vec<_>>>()?
    };
    println!("Hexagon: read {} published metadata records", raw.len());
    let mut new = merge(
        &old,
        &raw,
        when,
        results,
        check_github,
        !ids.is_empty(),
        |repo, url| checked_link(repo, url, token),
    )?;
    if new == old {
        return Ok(false);
    }
    if !ids.is_empty() {
        new["fetched_at"] = old["fetched_at"].clone()
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?
    }
    crate::replace(path, crate::pretty(&new)?.as_bytes())?;
    Ok(true)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn work() -> Value {
        json!({"identifier":"2612.00420","versionNumber":1,"title":"A Lean result","abstract":"Lean 4 proof.","comments":"Code: https://github.com/Example/Theorem","subject":"math.CO","crossListSubjects":["math.NT"],"authors":[{"name":"A. Contributor"}],"publishedAt":"2026-12-24T10:00:00Z","status":"published","license":"CC BY 4.0","arxivId":"2612.00420v2"})
    }
    fn today() -> DateTime<Utc> {
        timestamp(&json!("2026-12-24T12:00:00Z")).unwrap()
    }
    #[test]
    fn pagination() {
        let mut old = work();
        old["publishedAt"] = "2026-12-20T10:00:00Z".into();
        let mut urls = vec![];
        let works=read_works(today()-TimeDelta::days(1),|url|{
 urls.push(url.to_string());Ok(json!({"works":[if urls.len()==1{work()}else{old.clone()}],"page":{"has_more":true,"next_cursor":"cursor+A"}}))
 },|_|{}).unwrap();
        assert_eq!(works.len(), 1);
        assert!(urls[1].contains("cursor=cursor%2BA"));
        assert!(
            read_works(
                today(),
                |_| Ok(json!({"works":[],"page":{"has_more":true,"next_cursor":"loop"}})),
                |_| {}
            )
            .is_err()
        );
    }
    #[test]
    fn publication_time_and_explicit_version_links() -> Result<()> {
        let mut raw = work();
        raw["publishedAt"] = "2026-12-24T10:00:00.810+05:30".into();
        raw["authors"] = json!([]);
        raw["sponsorName"] = "Research team".into();
        raw["formalizations"] = json!([{"platform":"Lean 4","url":"https://github.com/owner/proofs/tree/main/lean"},{"platform":"Lean 4","url":"file:///tmp"}]);
        raw["arxivId"] = "arXiv:math.AG/0601001v2".into();
        let p = normalise(&raw)?;
        assert_eq!(p["published"], "2026-12-24T04:30:00.810000Z");
        assert_eq!(p["authors"], json!(["Research team"]));
        assert_eq!(p["arxiv_id"], "math.AG/0601001v2");
        let signals = signals::compute(&p, &mut json!({}), false, None, Some(&json!({})))?;
        assert_eq!(signals["mentions_lean"], true);
        assert_eq!(
            signals["code_links"],
            json!(["https://github.com/owner/proofs/tree/main/lean"])
        );
        Ok(())
    }
    #[test]
    fn partial_pages_and_failure_policy() {
        for code in [None, Some(429), Some(500), Some(502), Some(503), Some(504)] {
            assert!(retryable(code))
        }
        for code in [401, 403, 404, 410, 422] {
            assert!(!retryable(Some(code)))
        }
        let mut calls = 0;
        let result = read_works(
            today() - TimeDelta::days(1),
            |_| {
                calls += 1;
                if calls > 1 {
                    bail!("unavailable")
                }
                Ok(json!({"works":[work()],"page":{"has_more":true,"next_cursor":"second"}}))
            },
            |_| {},
        );
        assert!(result.is_err());
        assert_eq!(calls, 2);
        for data in [
            json!({"works":[]}),
            json!({"works":[{"publishedAt":"invalid"}],"page":{}}),
            json!({"works":[],"page":{"has_more":true}}),
        ] {
            assert!(read_works(today(), |_| Ok(data.clone()), |_| {}).is_err());
        }
        assert!(read_work("2612.12345v0").is_err());
    }
    #[test]
    fn restricted_metadata_discovers_links_without_publishing_abstract() -> Result<()> {
        let mut raw = work();
        raw["license"] = "All rights reserved".into();
        raw["abstract"] = "https://github.com/owner/companion".into();
        raw["comments"] = Value::Null;
        let result = merge(
            &json!({}),
            &[raw],
            today(),
            &Value::Null,
            false,
            false,
            |_, _| unreachable!(),
        )?;
        let p = &result["papers"][0];
        assert!(p["abstract"].is_null());
        assert_eq!(
            p["signals"]["code_links"],
            json!(["https://github.com/owner/companion"])
        );
        Ok(())
    }
    #[test]
    fn lower_versions_do_not_displace_published_metadata() -> Result<()> {
        let mut newer = work();
        newer["versionNumber"] = 3.into();
        let result = merge(
            &json!({}),
            &[newer, work()],
            today(),
            &Value::Null,
            false,
            false,
            |_, _| unreachable!(),
        )?;
        assert_eq!(result["papers"][0]["version"], 3);
        assert_eq!(result["work_ids"].as_object().unwrap().len(), 2);
        let same = merge(
            &result,
            &[work()],
            today() + TimeDelta::hours(1),
            &Value::Null,
            false,
            false,
            |_, _| unreachable!(),
        )?;
        assert_eq!(result, same);
        Ok(())
    }
    #[test]
    fn metadata() {
        let mut w = work();
        let p = normalise(&w).unwrap();
        assert_eq!(
            p["links"]["abs"],
            "https://hexagonmath.org/abs/2612.00420v1"
        );
        assert_eq!(p["math_categories"], json!(["math.CO", "math.NT"]));
        assert_eq!(p["arxiv_id"], "2612.00420v2");
        assert_eq!(p["authors"][0], "A. Contributor");
        assert_eq!(p["abstract"], "Lean 4 proof.");
        w["license"] = "All rights reserved".into();
        assert!(normalise(&w).unwrap()["abstract"].is_null());
        w["versionNumber"] = true.into();
        assert!(normalise(&w).is_err());
    }
    #[test]
    fn canonical_aging_and_pins() {
        let checked = merge(
            &json!({}),
            &[work()],
            today(),
            &json!({"example/theorem":{}}),
            true,
            false,
            |repo, _| json!({"repo":repo,"status":"ok","lean":true}),
        )
        .unwrap();
        assert_eq!(
            days(&checked)[0]["papers"][0]["signals"]["github"][0]["repo"],
            "example/theorem"
        );
        let aged = merge(
            &checked,
            &[],
            today() + TimeDelta::days(30),
            &Value::Null,
            false,
            false,
            |_, _| unreachable!(),
        )
        .unwrap();
        assert!(aged["papers"][0]["abstract"].is_null());
        assert_eq!(aged["papers"][0]["signals"]["lean_repo"], true);
        let pinned = merge(
            &json!({}),
            &[work()],
            today() + TimeDelta::days(30),
            &Value::Null,
            false,
            true,
            |_, _| unreachable!(),
        )
        .unwrap();
        assert_eq!(pinned["papers"][0]["abstract"], "Lean 4 proof.");
    }
    #[test]
    fn retry_unresolved_versions() {
        let rows = [1, 2].map(|n| {
            let mut w = work();
            w["identifier"] = format!("2612.0000{n}").into();
            w["comments"] = format!("https://github.com/Example/Theorem/releases/tag/v{n}").into();
            w
        });
        let first=merge(&json!({}),&rows,today(),&Value::Null,true,false,|repo,url|json!({"repo":repo,"status":"ok","lean":true,"discovery_url":url,"revision_unresolved":true})).unwrap();
        let fixed=merge(&first,&rows,today(),&Value::Null,true,false,|repo,url|json!({"repo":repo,"status":"ok","lean":true,"discovery_url":url,"linked_revision":url.chars().last().unwrap().to_string().repeat(40)})).unwrap();
        for p in fixed["papers"].as_array().unwrap() {
            assert_eq!(
                p["signals"]["github"][0]["linked_revision"],
                text(&p["id"])[9..].repeat(40)
            )
        }
        let same = merge(
            &fixed,
            &rows,
            today(),
            &Value::Null,
            true,
            false,
            |_, _| unreachable!(),
        )
        .unwrap();
        assert_eq!(fixed, same);
    }
}
