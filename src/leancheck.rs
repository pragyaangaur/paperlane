//! Lean check planning, evidence validation and isolated build execution.
use crate::{report_store, signals};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Datelike, SecondsFormat, Timelike, Utc};
use regex::Regex;
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::LazyLock,
};
use walkdir::WalkDir;

macro_rules! re {
    ($s:literal) => {{
        static PATTERN: LazyLock<Regex> = LazyLock::new(|| Regex::new($s).unwrap());
        &*PATTERN
    }};
}
pub static MODULE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z_][A-Za-z0-9_']*(\.[A-Za-z_][A-Za-z0-9_']*)*$").unwrap());
pub static AXIOM_NAME_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z_][\w.'-]{0,200}$").unwrap());
pub static PATH_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:[A-Za-z0-9_.-]{1,100}/){0,8}[A-Za-z0-9_.-]{0,100}$").unwrap()
});
pub static COMMIT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:[0-9a-f]{40}|[0-9a-f]{64})$").unwrap());
pub const STANDARD_AXIOMS: [&str; 3] = ["propext", "Classical.choice", "Quot.sound"];
pub const STATUSES: [&str; 5] = ["builds", "sorry", "fails", "timeout", "error"];
pub const MAX_AXIOMS: usize = 50;
pub const MAX_PER_RUN: usize = 20;
const MAX_MODULES: usize = 3000;
const MAX_ROWS: usize = 50;
const DECL_KINDS: [&str; 4] = ["theorems", "definitions", "types", "axioms"];
pub const MISSING_BUILD_RESULT: &str = "Paperlane received no usable build result.";
pub const NO_THEOREMS: &str = "The build compiled modules, but inspection found no project theorem declarations. Check the proof target and project directory.";
pub const REPLAY_UNAVAILABLE: &str =
    "The selected Lean toolchain does not include leanchecker. Independent replay is incomplete.";

pub fn valid_repo(repo: &str) -> bool {
    re!(r"^[A-Za-z0-9_.-]{1,100}/[A-Za-z0-9_.-]{1,100}$").is_match(repo)
        && !repo.split('/').any(|p| matches!(p, "." | ".."))
}
fn valid_path(path: &str) -> bool {
    PATH_RE.is_match(path) && !path.split('/').any(|p| p == "..")
}
pub fn now() -> DateTime<Utc> {
    Utc::now().with_nanosecond(0).unwrap()
}
pub fn iso(dt: DateTime<Utc>) -> String {
    dt.to_rfc3339_opts(SecondsFormat::AutoSi, true)
}
fn arr(v: &V) -> &[V] {
    v.as_array().map_or(&[], Vec::as_slice)
}
fn s(v: &V) -> &str {
    v.as_str().unwrap_or_default()
}
fn strings(v: &V) -> impl Iterator<Item = &str> {
    arr(v).iter().filter_map(V::as_str)
}
fn truncate(x: &str, n: usize) -> String {
    x.chars().take(n).collect()
}
fn merge(dst: &mut V, src: V) {
    if let V::Object(obj) = src {
        dst.as_object_mut().unwrap().extend(obj);
    }
}
fn read_json(path: &Path) -> Result<V> {
    Ok(serde_json::from_slice(&fs::read(path)?)?)
}
pub fn load(path: &Path) -> Result<V> {
    report_store::load(path)
}
pub fn registered() -> Result<V> {
    let path = Path::new("data/registered.json");
    if path.exists() {
        let d = read_json(path)?;
        if !arr(&d["papers"]).is_empty() {
            return Ok(json!([d]));
        }
    }
    Ok(json!([]))
}
pub fn reported_detail(r: &V) -> &str {
    let detail = s(&r["detail"]);
    if detail.eq_ignore_ascii_case("the build machine stopped before the build finished") {
        MISSING_BUILD_RESULT
    } else {
        detail
    }
}
fn reason_text(reason: &str) -> Option<&'static str> {
    Some(match reason {
        "setup" => "the project is not set up to build",
        "dependencies" => "a dependency could not be downloaded or resolved",
        "lean" => "Lean reported errors in the project's own files",
        "other" => "lake build failed for another reason",
        _ => return None,
    })
}
pub fn label(r: &V, short: bool) -> String {
    if !r["custom_build_requirement"].is_null() {
        return if short {
            "setup required"
        } else {
            "custom setup required"
        }
        .into();
    }
    if r["custom_build"]["scope"] == "partial" && r["custom_build"]["outcome"] == "passed" {
        return "partial check passed".into();
    }
    match (s(&r["status"]), short) {
        ("builds", true) => "builds".into(),
        ("builds", false) => "builds, no sorry".into(),
        ("sorry", _) => {
            let n = r["sorries"].as_u64().unwrap_or(0);
            if n == 0 && r["depends_on_sorry"] == true {
                return if short {
                    "sorryAx"
                } else {
                    "builds with a sorryAx dependency"
                }
                .into();
            }
            if short {
                format!("{n} sorry")
            } else {
                format!(
                    "builds with {n} sorry warning{}",
                    if n == 1 { "" } else { "s" }
                )
            }
        }
        ("fails", true) => "fails".into(),
        ("fails", false) => {
            let n = r["lean_errors"].as_u64().unwrap_or_default();
            if r["reason"] == "lean" && n > 0 {
                return format!(
                    "does not build: Lean reported {n} error{} in the project's own files",
                    if n == 1 { "" } else { "s" }
                );
            }
            reason_text(s(&r["reason"])).map_or_else(
                || "does not build".into(),
                |t| format!("does not build: {t}"),
            )
        }
        ("timeout", true) => "too large".into(),
        ("timeout", false) => "is too large to build within the check's time limit".into(),
        (_, true) => "unchecked".into(),
        _ => "could not be checked".into(),
    }
}

mod planning;
pub use planning::*;

mod documentation;
pub use documentation::*;
mod evidence;
pub use evidence::*;
mod inspection;
#[cfg(test)]
mod tests;
pub use inspection::*;
mod worker;
pub use worker::*;
