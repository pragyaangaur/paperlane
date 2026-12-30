//! Shared content-addressed theorem reports. Verify every referenced blob before use.
use crate::{dump, read_json, replace};
use anyhow::{Context, Result, ensure};
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
};
const REF: &str = "theorem_report_sha256";
const REPORT: &str = "theorem_report";
fn name(path: &Path) -> &str {
    path.file_name().and_then(|s| s.to_str()).unwrap_or("")
}
fn index(path: &Path) -> bool {
    matches!(name(path), "lean.json" | "lean-history.json")
}
fn blob(path: &Path, d: &str) -> Result<PathBuf> {
    ensure!(
        d.len() == 64 && d.bytes().all(|b| matches!(b,b'0'..=b'9'|b'a'..=b'f')),
        "Invalid theorem report digest"
    );
    Ok(path
        .with_file_name("theorem-reports")
        .join(&d[..2])
        .join(format!("{d}.json")))
}
fn each(data: &mut V, path: &Path, mut f: impl FnMut(&mut V) -> Result<()>) -> Result<()> {
    for row in data
        .as_object_mut()
        .context("expected report index")?
        .values_mut()
    {
        if name(path) == "lean-history.json" {
            for obs in row.as_array_mut().context("expected history list")? {
                if obs["evidence"].is_object() {
                    f(&mut obs["evidence"])?;
                }
            }
        } else {
            f(row)?;
        }
    }
    Ok(())
}
pub fn load(path: &Path) -> Result<V> {
    read_index(path, |value| value)
}

/// Read-only input for the planner and discovery. They check whether a report
/// has rows and whether expanded types were collected, but don't use the
/// declarations. Keep one real row if present, never write this projection.
pub fn planning_index(path: &Path) -> Result<V> {
    read_index(path, |mut report| {
        if let Some(rows) = report.get_mut("rows").and_then(V::as_array_mut) {
            rows.truncate(1);
            rows.shrink_to_fit();
        }
        report
    })
}

fn read_index(path: &Path, project: impl Fn(V) -> V) -> Result<V> {
    if !path.try_exists()? {
        return Ok(json!({}));
    }
    let mut data = read_json(path)?;
    if !index(path) {
        return Ok(data);
    }
    each(&mut data, path, |row| {
        if let Some(d) = row.get(REF) {
            let digest = d.as_str().context("Invalid theorem report digest")?;
            let source = blob(path, digest)?;
            ensure!(
                row.get(REPORT).is_none(),
                "Ambiguous inline and external theorem report"
            );
            // Move the document into the row. Retaining a cache of every
            // expanded report also kept a second copy of almost the entire index.
            let bytes = fs::read(&source)?;
            ensure!(
                hex::encode(Sha256::digest(&bytes)) == digest,
                "Theorem report checksum mismatch in {}",
                source.display()
            );
            let report = project(serde_json::from_slice(&bytes)?);
            row.as_object_mut().unwrap().shift_remove(REF);
            row[REPORT] = report;
        }
        Ok(())
    })?;
    Ok(data)
}
pub fn write(path: &Path, records: &V, create: bool, history: bool) -> Result<()> {
    let mut data = records.clone();
    if index(path) && (create || path.with_file_name("theorem-reports").is_dir()) {
        each(&mut data, path, |row| {
            if !row[REPORT].is_object() {
                return Ok(());
            }
            let text = dump(&row[REPORT], None, false, true)? + "\n";
            if text.len() < 4096 {
                return Ok(());
            }
            let digest = hex::encode(Sha256::digest(text.as_bytes()));
            let dest = blob(path, &digest)?;
            if dest.try_exists()? {
                ensure!(
                    fs::read(&dest)? == text.as_bytes(),
                    "Theorem report checksum mismatch in {}",
                    dest.display()
                );
            } else if create {
                fs::create_dir_all(dest.parent().unwrap())?;
                replace(&dest, text.as_bytes())?;
            } else {
                return Ok(());
            }
            row.as_object_mut().unwrap().shift_remove(REPORT);
            row[REF] = V::String(digest);
            Ok(())
        })?;
    }
    data.as_object_mut().context("expected index")?.sort_keys();
    replace(
        path,
        (dump(&data, Some(1), !history, false)? + "\n").as_bytes(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn planning_preserves_queue_decisions_and_authenticates_every_report() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let p = tmp.path().join("lean.json");
        let mut data = json!({});
        for (repo, expanded, rows) in [
            ("a/old", false, json!(["x".repeat(5000), "y"])),
            ("a/new", true, json!(["x".repeat(5000), "y"])),
            ("a/empty", false, json!([])),
        ] {
            data[repo] = json!({"repo":repo,"status":"builds","external_inputs":[],
                "theorem_report":{"expanded_types_collected":expanded,"rows":rows,"note":"x".repeat(4200)}});
        }
        write(&p, &data, true, false)?;
        let projected = planning_index(&p)?;
        assert_eq!(
            projected["a/old"][REPORT]["rows"].as_array().unwrap().len(),
            1
        );
        assert_eq!(
            crate::leancheck::plan_evidence(&data, &[]),
            crate::leancheck::plan_evidence(&projected, &[])
        );
        assert_eq!(load(&p)?, data);
        let index = read_json(&p)?;
        fs::write(blob(&p, index["a/new"][REF].as_str().unwrap())?, "{}")?;
        assert!(planning_index(&p).is_err());
        Ok(())
    }
    #[test]
    fn round_trip() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let p = tmp.path().join("lean.json");
        let h = tmp.path().join("lean-history.json");
        let latest = json!({"repo":"x/y","theorem_report":{"rows":["∀ x, ".repeat(1200)]}});
        let current = json!({"x/y":latest});
        let history = json!({"x/y":[{"status":"timeout"},{"evidence":latest},{"evidence":latest}]});
        write(&p, &current, false, false)?;
        assert_eq!(read_json(&p)?, current);
        write(&p, &current, true, false)?;
        write(&h, &history, true, true)?;
        assert_eq!(load(&p)?, current);
        let mut rows = load(&h)?;
        assert_eq!(rows, history);
        rows["x/y"][1]["evidence"][REPORT] = V::Null;
        assert_eq!(rows["x/y"][2]["evidence"], latest);
        let stored = read_json(&p)?;
        let d = stored["x/y"][REF].as_str().unwrap();
        assert_eq!(read_json(&h)?["x/y"][1]["evidence"][REF], d);
        let scoped = tmp.path().join("scoped.json");
        write(&scoped, &current, true, false)?;
        assert_eq!(read_json(&scoped)?, current);
        fs::write(blob(&p, d)?, "{}")?;
        assert!(
            load(&h)
                .unwrap_err()
                .to_string()
                .contains("checksum mismatch")
        );
        assert!(write(&p, &current, true, false).is_err());
        assert!(blob(&p, &"../".repeat(25)).is_err());
        Ok(())
    }
}
