//! GitHub reports the default branch licence, independently of the checked commit.
use crate::{USER_AGENT, dump, read_json, replace};
use anyhow::Result;
use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde_json::{Value as V, json};
use std::path::Path;

pub fn load(path: &Path) -> Result<V> {
    if path.try_exists()? {
        read_json(path)
    } else {
        Ok(json!({}))
    }
}
fn lookup(repo: &str, token: Option<&str>) -> Result<V> {
    let client = reqwest::blocking::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(std::time::Duration::from_secs(60))
        .build()?;
    let req = client
        .get(format!("https://api.github.com/repos/{repo}/license"))
        .header("Accept", "application/vnd.github+json");
    let checked = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
    let response = if let Some(t) = token {
        req.bearer_auth(t)
    } else {
        req
    }
    .send()?;
    if response.status().as_u16() == 404 {
        return Ok(json!({"checked_at":checked,"spdx":null,"name":null,"url":null}));
    }
    let data: V = response.error_for_status()?.json()?;
    let lic = &data["license"];
    let spdx = lic["spdx_id"]
        .as_str()
        .filter(|id| !id.is_empty() && *id != "NOASSERTION")
        .unwrap_or("other");
    let name = if spdx == "other" {
        json!("a licence GitHub could not identify")
    } else {
        lic["name"].clone()
    };
    Ok(json!({"checked_at":checked,"spdx":spdx,"name":name,"url":data["html_url"]}))
}
pub fn refresh(mut repos: Vec<String>, store: &Path, token: Option<&str>) -> Result<usize> {
    repos.sort();
    let mut known = load(store)?;
    let mut changed = 0;
    let now = Utc::now();
    for repo in repos {
        let old = &known[&repo];
        if let Some(ts) = old["checked_at"].as_str()
            && now - DateTime::parse_from_rfc3339(ts)?.with_timezone(&Utc) < Duration::days(30)
        {
            continue;
        }
        match lookup(&repo, token) {
            Ok(entry) => {
                if old.is_null() || ["name", "spdx", "url"].iter().any(|k| old[*k] != entry[*k]) {
                    changed += 1
                }
                known[repo] = entry
            }
            Err(e) => eprintln!("licence lookup failed for {repo}: {e}"),
        }
    }
    known.as_object_mut().unwrap().sort_keys();
    replace(
        store,
        (dump(&known, Some(1), true, false)? + "\n").as_bytes(),
    )?;
    Ok(changed)
}
pub fn label(entry: &V) -> String {
    if entry.as_object().is_none_or(|m| m.is_empty()) {
        return "not looked up yet".into();
    }
    match entry["spdx"].as_str() {
        None => "no licence file, so the code is not licensed for reuse",
        Some("other") => "a licence file GitHub could not identify",
        Some(id) => entry["name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(id),
    }
    .into()
}
#[test]
fn labels() {
    assert_eq!(label(&V::Null), "not looked up yet");
    assert!(label(&json!({"spdx":null})).starts_with("no licence file"));
    assert!(label(&json!({"spdx":"other"})).ends_with("could not identify"));
    assert_eq!(label(&json!({"spdx":"MIT"})), "MIT");
}
