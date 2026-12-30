//! Consistent project diagnostics and reproducible dataset exports.
use crate::leancheck;
use anyhow::Result;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{fs, io::Write, path::Path};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

pub const INCOMPLETE_REASONS: &[(&str, &str)] = &[
    ("runner", "No usable build result received"),
    ("modules", "No compiled project modules"),
    ("theorems", "No project theorems found in compiled modules"),
    ("partial", "Partial check passed, full proof unverified"),
    ("custom", "Project requires a separate build procedure"),
    ("sources", "No Lean sources in selected directory"),
    ("revision", "Checkout revision unavailable"),
    ("toolchain", "Toolchain missing or unavailable"),
    ("replay", "Independent replay tool unavailable"),
    ("other", "Other incomplete checks"),
];

pub fn incomplete_reason(r: &Value) -> &'static str {
    let d = leancheck::reported_detail(r).to_lowercase();
    let c = &r["custom_build"];
    match d.as_str() {
        s if s.eq_ignore_ascii_case(leancheck::MISSING_BUILD_RESULT) => "runner",
        "lake build did not compile any project lean modules" => "modules",
        s if s.eq_ignore_ascii_case(leancheck::NO_THEOREMS) => "theorems",
        _ if c["scope"] == "partial" && c["outcome"] == "passed" => "partial",
        _ if r["custom_build_requirement"]
            .as_object()
            .is_some_and(|m| !m.is_empty()) =>
        {
            "custom"
        }
        s if s.starts_with("no lean source files in the selected lake project") => "sources",
        "could not identify the checked-out git commit"
        | "compilation was reported but the checked-out git commit could not be identified" => {
            "revision"
        }
        s if s.starts_with("no lean-toolchain in ")
            || s == "the lean toolchain could not be installed" =>
        {
            "toolchain"
        }
        s if s.eq_ignore_ascii_case(leancheck::REPLAY_UNAVAILABLE) => "replay",
        _ => "other",
    }
}

pub fn comparison(r: &Value, history: &Value) -> Option<Value> {
    let status = r["status"].as_str()?;
    if status == "builds" {
        return None;
    }
    let mut entries: Vec<_> = history.as_array()?.iter().collect();
    entries.sort_by_key(|h| std::cmp::Reverse(h["checked_at"].as_str()));
    for entry in entries {
        let prev = entry
            .get("evidence")
            .filter(|e| e.is_object())
            .unwrap_or(entry);
        let Some(old) = prev["commit"].as_str() else {
            continue;
        };
        if prev["status"] != "builds"
            || prev["theorems"] == 0
            || !leancheck::COMMIT_RE.is_match(old)
            || prev["checked_at"].as_str() >= r["checked_at"].as_str()
            || prev.get("path").is_some_and(|p| p != &r["path"])
        {
            continue;
        }
        let known = prev.get("path").is_some();
        let changed = r["commit"]
            .as_str()
            .is_some_and(|x| x != old && leancheck::COMMIT_RE.is_match(x));
        let mut explanation = match status {
            "timeout" => "The latest check exceeded its time limit.",
            "error" => "The latest check was incomplete.",
            "sorry" => "The latest build reported proof gaps.",
            _ => match r["reason"].as_str() {
                Some("dependencies") => "Dependency resolution failed.",
                Some("setup") => "The build reported a project setup issue.",
                Some("lean") => "The Lean compiler reported errors.",
                _ => "The build failed.",
            },
        }
        .to_owned();
        if status == "error" {
            let group = incomplete_reason(r);
            if let Some((_, label)) = INCOMPLETE_REASONS
                .iter()
                .find(|(key, _)| *key == group && *key != "other")
            {
                explanation = format!("{label}.");
            }
        }
        return Some(
            json!({"last_clean":old,"checked_at":prev["checked_at"],"current":r["commit"],"changed":changed,"comparable":known,"explanation":explanation,"possible_regression":known&&changed&&matches!(status,"fails"|"sorry")}),
        );
    }
    None
}

pub fn backlog(projects: &[Value], links: &[Value]) -> &'static str {
    if projects.iter().any(|p| p.get("record_url").is_some()) {
        "checked"
    } else if projects.is_empty() {
        "unlocated"
    } else if projects.iter().zip(links).any(|(p, g)| {
        p["status"] == "queued" && g["lean"] == true && leancheck::linked_project(g).is_some()
    }) {
        "candidate"
    } else {
        "review"
    }
}

fn cell(v: &Value) -> String {
    let mut s = match v {
        Value::Null => String::new(),
        Value::Bool(x) => if *x { "True" } else { "False" }.to_owned(),
        Value::String(s) => s.clone(),
        Value::Object(_) | Value::Array(_) => {
            let mut v = v.clone();
            v.sort_all_objects();
            crate::spaced(&v)
        }
        Value::Number(n) => n.to_string(),
    };
    if v.is_string()
        && (s.trim_start().starts_with(['=', '+', '@', '-']) || s.starts_with(['\t', '\r', '\n']))
    {
        s.insert(0, '\'');
    }
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s
    }
}

pub fn snapshots(dataset: &Path, rows: &[Value], revision: &Value) -> Result<Value> {
    let fields: Vec<&str> = rows
        .first()
        .and_then(|r| r.as_object())
        .map(|m| m.keys().map(String::as_str).collect())
        .unwrap_or_else(|| vec!["source", "id", "repo", "status"]);
    let mut csv = fields.join(",") + "\r\n";
    for row in rows {
        csv += &fields
            .iter()
            .map(|k| cell(&row[k]))
            .collect::<Vec<_>>()
            .join(",");
        csv += "\r\n";
    }
    let files = [
        ("builds.csv", csv),
        (
            "builds.json",
            json!({"schema":1,"revision":revision,"builds":rows}).to_string(),
        ),
    ];
    let mut entries = json!({});
    for (name, data) in files {
        fs::write(dataset.join(name), data.as_bytes())?;
        entries[name] =
            json!({"sha256":format!("{:x}",Sha256::digest(data.as_bytes())),"bytes":data.len()});
    }
    Ok(entries)
}

pub fn write_bundle(dataset: &Path) -> Result<()> {
    let mut zip = ZipWriter::new(fs::File::create(dataset.join("builds.zip"))?);
    let opts = SimpleFileOptions::default()
        .unix_permissions(0o600)
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(zip::DateTime::default());
    for name in ["manifest.json", "builds.jsonl", "builds.json", "builds.csv"] {
        zip.start_file(name, opts)?;
        zip.write_all(&fs::read(dataset.join(name))?)?;
    }
    zip.finish()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn csv_formula_protection() {
        assert_eq!(cell(&json!("  +x")), "'  +x");
        assert_eq!(cell(&json!("a,b")), "\"a,b\"");
        assert_eq!(cell(&json!(-3)), "-3");
        assert_eq!(cell(&json!(true)), "True");
    }
    #[test]
    fn comparisons_require_comparable_revisions() {
        let latest =
            json!({"status":"fails","commit":"a".repeat(40),"checked_at":"2026-11-02","path":"p"});
        let mut old =
            json!([{"status":"builds","commit":"b".repeat(40),"checked_at":"2026-11-01"}]);
        assert_eq!(
            comparison(&latest, &old).unwrap()["possible_regression"],
            false
        );
        old[0]["path"] = json!("p");
        assert_eq!(
            comparison(&latest, &old).unwrap()["possible_regression"],
            true
        );
        old[0]["path"] = json!("q");
        assert!(comparison(&latest, &old).is_none());
    }
}
