//! Inventory changes are independent of completed lab inspections.
use crate::{dump, fields, labs::*, list, read_json, replace, s, set_output};
use anyhow::{Context, Result, ensure};
use regex::Regex;
use serde_json::{Value as V, json};
use std::{collections::BTreeSet, env, fs, path::Path};
const STORE: &str = "data/lab-releases.json";
pub fn load() -> Result<V> {
    if Path::new(STORE).try_exists()? {
        read_json(Path::new(STORE))
    } else {
        Ok(json!({"current":{},"history":[]}))
    }
}
fn additions(repo: &str, old: &V, selected: &V) -> V {
    let mut add = json!({});
    if let Some(before) = old.get("selected") {
        let all = names(before).into_iter().collect::<BTreeSet<_>>();
        for (topic, ns) in fields(selected) {
            let delta = list(ns)
                .iter()
                .map(s)
                .filter(|n| {
                    if repo == OPENAI {
                        !all.contains(n)
                    } else {
                        !list(&before[topic]).iter().any(|x| x == n)
                    }
                })
                .collect::<BTreeSet<_>>();
            if !delta.is_empty() {
                add[topic] = json!(delta)
            }
        }
    }
    add
}
pub fn report(release: &V, current: &V) -> V {
    let mut rows = vec![];
    let mut out = json!({"commit":release["commit"],"previous":release["previous"],"targeted":0,"in_compiled_modules":0,"inspected":0,"rows":[],"standard":0,"gap":0,"extra_axioms":0,"incomplete":0,"pending":0});
    for (topic, group) in fields(&release["additions"]) {
        let c = list(current)
            .iter()
            .rev()
            .find(|c| {
                c["topic"] == *topic
                    && c["repo"] == release["repo"]
                    && c["tree"] == release["tracked"][s(&c["path"])]
            })
            .unwrap_or(&V::Null);
        for n in list(group) {
            let status = list(&c["rows"])
                .iter()
                .find(|r| r["name"] == *n)
                .map(|r| s(&r["status"]))
                .unwrap_or(if c.is_null() { "pending" } else { "incomplete" });
            let module_compiled = matches!(s(&c["outcome"]), "inspected" | "inspection_failed")
                && crate::labs::names(&c["targets"]).contains(&s(n));
            if module_compiled {
                out["in_compiled_modules"] =
                    json!(out["in_compiled_modules"].as_u64().unwrap() + 1);
            }
            rows.push(json!({"topic":topic,"name":n,"status":status,"module_compiled":module_compiled,"receipt":c["receipt"]}));
            out[status] = json!(out[status].as_u64().unwrap_or(0) + 1);
        }
    }
    out["targeted"] = json!(rows.len());
    out["inspected"] = json!(
        rows.len() as u64 - out["pending"].as_u64().unwrap() - out["incomplete"].as_u64().unwrap()
    );
    out["rows"] = V::Array(rows);
    out
}
fn changes(repo: &str, old: &V) -> Result<Option<V>> {
    let sha = head(repo)?;
    if old["commit"] == sha {
        return Ok(None);
    }
    let dirs = tree(repo, &sha, true)?;
    let mut tracked = json!({});
    let (keys, unit) = if repo == OPENAI {
        let yaml = raw(repo, &sha, "lean/formalization.yaml")?;
        let ns = Regex::new(r"(?m)^      declaration: (\S+)[ \t]*$")?
            .captures_iter(&yaml)
            .map(|c| c[1].to_string())
            .collect::<Vec<_>>();
        ensure!(
            !ns.is_empty()
                && ns.len()
                    == yaml
                        .lines()
                        .filter(|l| l.starts_with("    - comparator_config:"))
                        .count(),
            "OpenAI declaration format changed"
        );
        tracked["lean"] = dirs.get("lean").context("Missing lean folder")?.clone();
        (ns, "manifest names")
    } else {
        for (k, _) in fields(&folders(&dirs)) {
            if !dirs[k].is_null() {
                tracked[k] = dirs[k].clone()
            }
        }
        (
            fields(&dirs).map(|(k, _)| k.clone()).collect(),
            "project folders",
        )
    };
    let ids = keys.iter().map(|k| hash(k)).collect::<BTreeSet<_>>();
    let before = list(&old["ids"])
        .iter()
        .map(|v| s(v).to_string())
        .collect::<BTreeSet<_>>();
    let baseline = old.is_null() || old == &json!({});
    let needs = old["tracked"] != tracked;
    let (mut selected, mut targets) = (old["selected"].clone(), old["targets"].clone());
    if needs || selected.is_null() {
        selected = json!({});
        targets = json!({});
        for job in discover(repo, &sha)? {
            let mut ns = names(&job["targets"]);
            ns.sort();
            let topic = s(&job["topic"]);
            targets[topic] = json!(ns.len());
            selected[topic] = json!(ns)
        }
    }
    Ok(Some(
        json!({"repo":repo,"commit":sha,"tracked":tracked,"ids":ids,"unit":unit,"total":ids.len(),"targets":targets,"selected":selected,"additions":additions(repo,old,&selected),"previous":old["commit"],"baseline":baseline,"added":if baseline{0}else{ids.difference(&before).count()},"removed":if baseline{0}else{before.difference(&ids).count()},"needs_check":needs,"observed_at":timestamp()}),
    ))
}
pub fn run(action: &str) -> Result<()> {
    let mut data = load()?;
    if action == "heads" {
        let mut failure = None;
        for repo in [OPENAI, ANTHROPIC] {
            match head(repo) {
                Ok(sha) if data["current"][repo]["commit"] != sha => {
                    return set_output("changed", true);
                }
                Err(e) => failure = Some(e),
                _ => {}
            }
        }
        if let Some(e) = failure {
            return Err(e);
        }
        return set_output("changed", false);
    }
    let path = Path::new(&env::var("RUNNER_TEMP")?).join("lab-scan.json");
    if action == "scan" {
        let mut snapshots = vec![];
        for repo in publishers()? {
            if let Some(row) = changes(repo, &data["current"][repo])? {
                snapshots.push(row)
            }
        }
        fs::write(path, serde_json::to_vec(&snapshots)?)?;
        if snapshots.len() == 1 {
            set_output("commit", s(&snapshots[0]["commit"]))?
        }
        set_output("changed", !snapshots.is_empty())?;
        return set_output("build", snapshots.iter().any(|x| x["needs_check"] == true));
    }
    ensure!(action == "save", "Expected heads, scan or save");
    for row in list(&read_json(&path)?) {
        let repo = s(&row["repo"]);
        let previous = &data["current"][repo];
        if previous["commit"] == row["commit"] {
            continue;
        }
        let mut snapshot = row.clone();
        if repo == OPENAI {
            snapshot["initial_ids"] = previous
                .get("initial_ids")
                .or_else(|| previous.get("ids"))
                .unwrap_or(&row["ids"])
                .clone()
        }
        data["current"][repo] = snapshot.clone();
        for k in ["ids", "initial_ids", "tracked", "selected"] {
            snapshot.as_object_mut().unwrap().shift_remove(k);
        }
        data["history"]
            .as_array_mut()
            .context("missing history")?
            .push(snapshot);
    }
    fs::create_dir_all("data")?;
    replace(
        Path::new(STORE),
        (dump(&data, Some(1), true, false)? + "\n").as_bytes(),
    )
}
#[test]
fn topic_scope() {
    let old = json!({"selected":{"X":["T"]}});
    let new = json!({"Y":["T","Q"]});
    assert_eq!(additions(OPENAI, &old, &new), json!({"Y":["Q"]}));
    assert_eq!(additions(ANTHROPIC, &old, &new), json!({"Y":["Q","T"]}));
    let release = json!({"additions":new,"tracked":{"lean":"a"},"repo":OPENAI});
    let r = report(
        &release,
        &json!([{"repo":OPENAI,"path":"lean","tree":"b","topic":"Y","rows":[]}]),
    );
    assert_eq!(r["pending"], 2);
    assert_eq!(r["in_compiled_modules"], 0);
    let mut checks = json!([{"repo":OPENAI,"path":"lean","tree":"a","topic":"Y","targets":{"M":["Q","T"]},"outcome":"inspection_failed","rows":[]}]);
    let r = report(&release, &checks);
    assert_eq!(r["in_compiled_modules"], 2);
    assert_eq!(r["inspected"], 0);
    assert_eq!(r["incomplete"], 2);
    checks[0]["outcome"] = json!("timeout");
    assert_eq!(report(&release, &checks)["in_compiled_modules"], 0);
}
