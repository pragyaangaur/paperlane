//! Collect unverified manuscript, deposit and profile leads. No catalogue writes.
use crate::{discovery, hexagon::text, leancheck::valid_repo, signals, similarity};
use anyhow::{Context, Result};
use regex::Regex;
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap},
    io::Write,
    path::Path,
    sync::LazyLock,
    thread::sleep,
    time::Duration,
};
type Set = BTreeSet<String>;
type Owners = HashMap<String, Set>;
type Cache = HashMap<String, Value>;
fn references(text: &str) -> (Set, Set, Set) {
    static BREAK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(github\.com/)\s+").unwrap());
    static ZENODO: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\bzenodo(?:\.org/records?/|\.)([0-9]{4,12})\b").unwrap());
    static PROFILE: LazyLock<fancy_regex::Regex> = LazyLock::new(|| {
        fancy_regex::Regex::new(r"(?i)github\.com/([a-z0-9-]{1,39})/?(?=[}\s>#?]|$)").unwrap()
    });
    let cleaned = discovery::manuscript_body(text).replace(r"\_", "_");
    let body = BREAK.replace_all(&cleaned, "$1");
    let deposits = ZENODO
        .captures_iter(&body)
        .map(|m| m[1].to_owned())
        .collect();
    let profiles = PROFILE
        .captures_iter(&body)
        .flatten()
        .map(|m| m[1].to_owned())
        .collect();
    (
        discovery::source_links(&body).keys().cloned().collect(),
        deposits,
        profiles,
    )
}
fn deposit_links(id: &str) -> Result<Set> {
    let data: Value = serde_json::from_slice(&discovery::read_bytes(
        &format!("https://zenodo.org/api/records/{id}"),
        discovery::MAX_TEXT,
        None,
    )?)?;
    let metadata = data.get("metadata").context("Missing deposit metadata")?;
    let mut links = Set::new();
    for field in metadata["related_identifiers"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|r| &r["identifier"])
        .chain(std::iter::once(&metadata["description"]))
    {
        links.extend(discovery::source_links(text(field)).keys().cloned());
    }
    Ok(links)
}
fn leads(p: &Value, owners: &Owners, cache: &mut Cache) -> Value {
    static VALID_NAME: LazyLock<Regex> =
        LazyLock::new(|| Regex::new("^[A-Za-z0-9-]{1,39}$").unwrap());
    let body = discovery::paper_text(p);
    let (mut direct, deposits, mut profiles) = references(&body);
    for id in deposits.iter().take(3) {
        match deposit_links(id) {
            Ok(rows) => direct.extend(rows),
            Err(_) => eprintln!("Unavailable Zenodo record {id}"),
        }
    }
    for a in p["authors"].as_array().into_iter().flatten() {
        if let Some(names) = owners.get(text(a)).filter(|v| v.len() == 1) {
            profiles.extend(names.iter().cloned())
        }
    }
    let mut candidates = similarity::Candidates::new();
    for user in profiles.iter().take(3).filter(|u| VALID_NAME.is_match(u)) {
        let rows = cache.entry(user.to_owned()).or_insert_with(|| {
            similarity::github(&format!(
                "users/{user}/repos?type=owner&sort=updated&per_page=100"
            ))
            .unwrap_or_else(|_| json!([]))
        });
        for row in rows.as_array().into_iter().flatten() {
            if row["private"] != true && row["fork"] != true && row["language"] == "Lean" {
                candidates.insert(
                    text(&row["full_name"]).to_owned(),
                    text(&row["description"]).to_owned(),
                );
            }
        }
    }
    let mut ranked = similarity::rank(text(&p["title"]), &candidates, &HashMap::new());
    ranked.truncate(4);
    direct.retain(|r| valid_repo(r) && !signals::shared(r));
    json!({"id":discovery::key(p),"manuscript":!body.is_empty(),"deposits":deposits,"repositories":direct,"profile_matches":ranked})
}
pub fn run(offset: usize, limit: usize) -> Result<()> {
    let data = crate::read_json(Path::new("_site/lean/catalogue.json"))?;
    let papers = data["papers"]
        .as_object()
        .context("Missing catalogue papers")?;
    let mut owners = Owners::new();
    let mut cache = Cache::new();
    for p in papers.values() {
        if let Some([author]) = p["authors"].as_array().map(Vec::as_slice) {
            let names = owners.entry(text(author).to_owned()).or_default();
            for link in p["repos"].as_array().into_iter().flatten() {
                if let Some((owner, _)) = text(&link["repo"]).split_once('/') {
                    names.insert(owner.into());
                }
            }
        }
    }
    let mut pending: Vec<_> = papers
        .values()
        .filter(|p| p["status"] == json!(["unlocated"]))
        .collect();
    pending.sort_by_key(|p| {
        (
            !p["authors"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|a| owners.get(text(a)).is_some_and(|names| !names.is_empty())),
            !similarity::LEAN.is_match(text(&p["title"])),
        )
    });
    let mut out = std::io::stdout().lock();
    for p in pending.into_iter().skip(offset).take(limit) {
        writeln!(
            out,
            "{}",
            crate::dump(
                &leads(p, &owners, &mut cache),
                Some(usize::MAX),
                true,
                false
            )?
        )?;
        out.flush()?;
        sleep(Duration::from_secs(3));
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn footnotes_and_bibliography() {
        let (direct, deposits, profiles) = references(
            "\\footnote{https://github.com/\na/b} https://github.com/person\nReferences\nhttps://github.com/other/work\nSupplementary Material\nhttps://doi.org/10.5281/zenodo.123456",
        );
        assert_eq!(direct, Set::from(["a/b".into()]));
        assert_eq!(deposits, Set::from(["123456".into()]));
        assert!(profiles.contains("person"));
    }
}
