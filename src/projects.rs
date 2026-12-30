//! Match reviewed paper versions to individually pinned Lake projects.
use crate::{leancheck, signals};
use anyhow::{Result, ensure};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs::OpenOptions, io::Write, path::Path};

pub fn key(spec: &Value) -> String {
    let identity = json!([
        spec["repo"].as_str().unwrap_or_default().to_lowercase(),
        spec["revision"],
        spec["path"]
    ]);
    format!("{:x}", Sha256::digest(identity.to_string()))
}

pub fn validate(spec: &Value) -> Result<()> {
    let field = |k: &str| spec[k].as_str().unwrap_or_default();
    let (repo, path, rev, url) = (
        field("repo"),
        field("path"),
        field("revision"),
        field("url"),
    );
    ensure!(
        leancheck::valid_repo(repo)
            && leancheck::COMMIT_RE.is_match(rev)
            && leancheck::PATH_RE.is_match(path)
            && !path.split('/').any(|s| matches!(s, "" | "." | ".."))
            && matches!(field("lake"), "lakefile.toml" | "lakefile.lean")
            && signals::github_repo(url).as_deref() == Some(repo),
        "Invalid reviewed project link"
    );
    let details = signals::github_link_details(url);
    ensure!(
        details.get("linked_revision").is_none_or(|v| v == rev),
        "Revision differs from source link"
    );
    if let Some(hint) = details["project_hint"].as_str().filter(|x| !x.is_empty()) {
        ensure!(
            path == hint || path.starts_with(&format!("{hint}/")),
            "Project outside cited directory"
        );
    }
    Ok(())
}

pub fn plan(links: &Value, folder: &Path, limit: usize) -> Result<Vec<Value>> {
    let mut jobs = serde_json::Map::new();
    for spec in links.as_object().into_iter().flat_map(|m| m.values()) {
        validate(spec)?;
        let token = key(spec);
        if !folder.join(format!("{token}.json")).exists() {
            jobs.insert(token.clone(),json!({"repo":spec["repo"],"revision":spec["revision"],"path":spec["path"],"scope":token}));
        }
    }
    Ok(jobs.into_iter().take(limit).map(|(_, j)| j).collect())
}

pub fn run() -> Result<()> {
    let jobs = plan(
        &leancheck::load(Path::new("data/project-links.json"))?,
        Path::new("data/scoped"),
        12,
    )?;
    println!("{} reviewed projects", jobs.len());
    let mut file = OpenOptions::new()
        .append(true)
        .create(true)
        .open(std::env::var("GITHUB_OUTPUT")?)?;
    writeln!(file, "matrix={}", json!({"include":jobs}))?;
    writeln!(file, "count={}", jobs.len())?;
    Ok(())
}

pub fn attach(
    days: &mut Value,
    results: &mut Value,
    history: &mut Value,
    links: &Value,
    folder: &Path,
) -> Result<()> {
    for day in days.as_array_mut().into_iter().flatten() {
        let default = if day["source"] == "hexagon" {
            "hexagon"
        } else {
            "arxiv"
        };
        for p in day["papers"].as_array_mut().into_iter().flatten() {
            let source = p["source"].as_str().unwrap_or(default);
            let name = format!(
                "{source}:{}v{}",
                p["id"].as_str().unwrap_or_default(),
                p["version"].as_u64().unwrap_or(1)
            );
            let Some(spec) = links.get(name) else {
                continue;
            };
            validate(spec)?;
            let repo = spec["repo"].as_str().unwrap();
            let path = spec["path"].as_str().unwrap();
            let revision = &spec["revision"];
            let token = key(spec);
            let report = format!("_projects/{token}");
            let Some(github) = p
                .get_mut("signals")
                .and_then(|v| v.get_mut("github"))
                .and_then(Value::as_array_mut)
            else {
                continue;
            };
            for g in github {
                if !g["repo"]
                    .as_str()
                    .unwrap_or_default()
                    .eq_ignore_ascii_case(repo)
                    || g["lean"] != true
                {
                    continue;
                }
                if (!g["discovery_url"].is_null()
                    && g["discovery_url"] != ""
                    && g["discovery_url"] != spec["url"])
                    || (!g["linked_revision"].is_null() && &g["linked_revision"] != revision)
                {
                    continue;
                }
                let mut loaded = leancheck::load(&folder.join(format!("{token}.json")))?;
                let result = &loaded[repo];
                if &result["commit"] != revision || result["path"] != path || result["repo"] != repo
                {
                    continue;
                }
                g["project_key"] = json!(report);
                g["project_hint"] = json!(path);
                g["linked_revision"] = revision.clone();
                g["discovery_url"] = spec["url"].clone();
                g["lean_paths"] = json!([
                    format!("{path}/lean-toolchain"),
                    format!("{path}/{}", spec["lake"].as_str().unwrap())
                ]);
                g.as_object_mut()
                    .unwrap()
                    .shift_remove("revision_unresolved");
                results[&report] = loaded[repo].take();
                let h = leancheck::load(&folder.join(format!("{token}-history.json")))?;
                history[&report] = h.get(repo).cloned().unwrap_or_else(|| json!([]));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pinned_project_scope() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let rev = "c".repeat(40);
        let spec = json!({"repo":"x/y","path":"second/lean","revision":rev,"url":format!("https://github.com/x/y/tree/{rev}/second"),"lake":"lakefile.toml"});
        let links = json!({"hexagon:2610.00001v1":spec,"other":spec});
        assert_eq!(plan(&links, tmp.path(), 12)?.len(), 1);
        let file = tmp.path().join(format!("{}.json", key(&spec)));
        for (ver, scope, sha, ok) in [
            (2, "second/lean", &rev, false),
            (1, "other", &rev, false),
            (1, "second/lean", &"a".repeat(40), false),
            (1, "second/lean", &rev, true),
        ] {
            std::fs::write(
                &file,
                json!({"x/y":{"commit":sha,"path":scope,"repo":"x/y","status":"fails"}})
                    .to_string(),
            )?;
            let mut days = json!([{"papers":[{"id":"2610.00001","source":"hexagon","version":ver,"signals":{"github":[{"repo":"x/y","lean":true}]}}]}]);
            let mut results = json!({});
            attach(&mut days, &mut results, &mut json!({}), &links, tmp.path())?;
            assert_eq!(results.as_object().unwrap().len(), usize::from(ok));
        }
        assert!(plan(&links, tmp.path(), 12)?.is_empty());
        for path in ["../unsafe", "unrelated", "/absolute"] {
            let mut invalid = spec.clone();
            invalid["path"] = json!(path);
            assert!(validate(&invalid).is_err());
        }
        Ok(())
    }
}
