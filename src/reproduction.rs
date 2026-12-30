//! Recompute the dated reproducibility study from immutable downloads.
use crate::read_json;
use anyhow::{Context, Result, ensure};
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::File,
    io::Read,
    path::Path,
};
pub const STEM: &str = "2026-12-28-b23183428851";
const TERMINAL: [&str; 5] = ["builds", "sorry", "fails", "timeout", "error"];
pub fn summarize(rows: &V, papers: &V) -> Result<V> {
    let rows = rows.as_array().context("expected builds")?;
    let mut receipts = BTreeMap::new();
    for row in rows {
        let key = row["record_url"].as_str().unwrap_or("");
        ensure!(
            !key.is_empty() && TERMINAL.contains(&row["status"].as_str().unwrap_or("")),
            "Missing receipt or unknown outcome"
        );
        if let Some(old) = receipts.insert(key, row) {
            ensure!(
                old["status"] == row["status"],
                "Conflicting outcomes for the same receipt"
            )
        }
    }
    let mut sources = json!({});
    for source in ["arxiv", "hexagon"] {
        sources[source] = json!({"listed":0,"checked":0,"clean":0});
    }
    for (key, values) in papers.as_object().context("expected papers")? {
        let source = key.split_once(':').context("Unknown paper source")?.0;
        ensure!(!sources[source].is_null(), "Unknown paper source");
        let statuses = values.as_array().context("expected statuses")?;
        for (k, v) in [
            ("listed", true),
            (
                "checked",
                statuses
                    .iter()
                    .any(|s| TERMINAL.contains(&s.as_str().unwrap_or(""))),
            ),
            ("clean", statuses.iter().any(|s| s == "builds")),
        ] {
            if v {
                inc(&mut sources[source], k)
            }
        }
    }
    let mut out = json!({"rows":rows.len(),"receipts":receipts.len(),"repositories":0,"outcomes":{},"sources":sources,"failures":{},"incomplete":{},"zero_theorems":0,"unknown_theorems":0,"custom_passes":0});
    let mut repos = BTreeSet::new();
    for row in receipts.values() {
        repos.insert(row["repo"].as_str().context("no repo")?.to_lowercase());
        let status = row["status"].as_str().unwrap();
        inc(&mut out["outcomes"], status);
        match status {
            "fails" => inc(
                &mut out["failures"],
                row["reason"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("unspecified"),
            ),
            "error" => inc(
                &mut out["incomplete"],
                row["label"].as_str().context("no label")?,
            ),
            "builds" => {
                if row["theorems"] == 0 {
                    inc(&mut out, "zero_theorems")
                }
                if row["theorems"].is_null() {
                    inc(&mut out, "unknown_theorems")
                }
                if row["custom_scope"] == "full" {
                    inc(&mut out, "custom_passes")
                }
            }
            _ => {}
        }
    }
    out["repositories"] = json!(repos.len());
    Ok(out)
}
fn inc(v: &mut V, k: &str) {
    v[k] = json!(v[k].as_u64().unwrap_or(0) + 1)
}
pub fn load() -> Result<V> {
    let root = Path::new("data/snapshots");
    let catalogue = read_json(&root.join(format!("{STEM}.json")))?;
    let mut zip = zip::ZipArchive::new(File::open(root.join(format!("{STEM}.zip")))?)?;
    let manifest: V = serde_json::from_reader(zip.by_name("manifest.json")?)?;
    let mut raw = vec![];
    zip.by_name("builds.json")?.read_to_end(&mut raw)?;
    ensure!(
        manifest["downloads"]["builds.json"]["sha256"] == hex::encode(Sha256::digest(&raw)),
        "Snapshot checksum mismatch"
    );
    let builds: V = serde_json::from_slice(&raw)?;
    ensure!(
        catalogue["revision"] == manifest["revision"]
            && builds["revision"] == manifest["revision"]
            && manifest["rows"] == builds["builds"].as_array().context("No builds")?.len(),
        "Snapshot versions disagree"
    );
    summarize(&builds["builds"], &catalogue["papers"])
}
fn comma(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',')
        }
        out.push(c)
    }
    out
}
pub fn article(data: &V) -> String {
    let count = |v: &V| v.as_u64().unwrap_or(0);
    let n = count(&data["receipts"]);
    let outcomes = &data["outcomes"];
    let sources = &data["sources"];
    let mut bars = String::new();
    for (k, name) in [
        ("builds", "Built without detected gaps"),
        ("sorry", "Built with gaps"),
        ("fails", "Build failed"),
        ("timeout", "Timed out"),
        ("error", "Incomplete check"),
    ] {
        let num = count(&outcomes[k]);
        bars += &format!(
            r#"<div class="study-bar"><span>{name}</span><strong>{} · {:.1}%</strong><meter aria-label="{name}" value="{num}" max="{n}"></meter></div>"#,
            comma(num),
            num as f64 * 100. / n as f64
        );
    }
    let (mut lines, mut listed, mut checked) = (String::new(), 0, 0);
    for (k, name) in [("arxiv", "arXiv"), ("hexagon", "Hexagon")] {
        let s = &sources[k];
        let l = count(&s["listed"]);
        let c = count(&s["checked"]);
        listed += l;
        checked += c;
        lines += &format!(
            r#"<tr><th scope="row">{name}</th><td>{}</td><td>{} ({:.1}%)</td><td>{}</td></tr>"#,
            comma(l),
            comma(c),
            c as f64 * 100. / l as f64,
            comma(count(&s["clean"]))
        );
    }
    let fail = &data["failures"];
    let incomplete = &data["incomplete"];
    let other = count(&outcomes["fails"])
        - ["setup", "dependencies", "lean"]
            .iter()
            .map(|k| count(&fail[*k]))
            .sum::<u64>();
    let clean = count(&outcomes["builds"]);
    format!(
        r##"<article class="wrap prose study"><header class="issue-head"><p class="mono kicker">Field notes · 28 December 2026</p>
<h1>Can we rebuild the Lean code behind a paper?</h1>
<p class="lede small">Of {} distinct project checks, <strong>{} ({:.1}%)</strong> compiled without detected proof gaps. The hard part often came before compilation. We had a check for only {} of {} paper records in our catalogue.</p></header>
<h2>What happened on a fresh machine?</h2>
<p>We used a clean runner, the project's Lean toolchain and its build instructions. Some repositories contain several projects. We counted each distinct build receipt once across {} repositories, even when several papers cited the same code.</p>
<figure>{bars}<figcaption>Each bar uses all {} repository checks as its denominator.</figcaption></figure>
<p><strong>Scope review.</strong> Of the {} clean labels at capture, {} recorded zero project theorem declarations and {} had no count. The current checker treats an observed zero as incomplete. Requiring a positive inspected count leaves {} clean observations in this snapshot. The original evidence remains available.</p>
<p>A build can finish while leaving unfinished proofs. For example, Lean accepts <code>sorry</code> as a placeholder. Even a clean build leaves a separate question for the reader. Do the formal statements capture the claims in the paper?</p>
<h2>Where builds stopped</h2>
<p>Among {} failed builds, {} had a setup problem, {} had dependency problems and {} reported Lean errors. The other {other} had other or unclassified causes. These categories describe the recorded failure, which may occur before Lean reads a theorem.</p>
<p>We kept {} timeouts and {} incomplete attempts separate. The latter include {} requiring custom setup and {} successful partial replay. A project may need generated inputs, as the <a href="p/2502.10152.html">Thomson example</a> illustrates. We counted {} successful full custom builds in the first bar.</p>
<h2>How much did we reach?</h2>
<p>This table counts each source ID once. A paper can link to several projects, and the same work can appear on both platforms. Here we also include checks of Lean projects inside paper source archives.</p>
<table><thead><tr><th>Source</th><th>Listed</th><th>Checked</th><th>Clean¹</th></tr></thead><tbody>{lines}</tbody></table>
<p>¹ At least one clean result. Checked includes failures, timeouts and incomplete attempts. Listed covers records Paperlane discovered through Lean mentions or project evidence. We cannot extrapolate from this selected sample to all papers or all Lean projects.</p>
<h2>Help a reader repeat your build</h2>
<p>Link a specific release, give the project folder and exact command, and try it on a fresh checkout. Point readers from each claimed result to its Lean declaration. <a href="index.html">Check your paper →</a></p>
<h2>Repeat the analysis</h2>
<p>This snapshot has {} paper–project links. Group the <a href="lean/v1/snapshots/{STEM}.zip">downloadable rows</a> by <code>record_url</code> for the chart. Count the <a href="lean/v1/snapshots/{STEM}.json">paper statuses</a> by source for the table. See the <a href="https://github.com/pragyaangaur/paperlane/blob/main/docs/reproduction.md">method and script</a> or <a href="stats.html">current coverage</a>.</p></article>"##,
        comma(n),
        comma(count(&outcomes["builds"])),
        clean as f64 * 100. / n as f64,
        comma(checked),
        comma(listed),
        comma(count(&data["repositories"])),
        comma(n),
        comma(count(&outcomes["builds"])),
        data["zero_theorems"],
        data["unknown_theorems"],
        comma(clean - count(&data["zero_theorems"]) - count(&data["unknown_theorems"])),
        outcomes["fails"],
        fail["setup"],
        fail["dependencies"],
        fail["lean"],
        outcomes["timeout"],
        outcomes["error"],
        incomplete["custom setup required"],
        incomplete["partial check passed"],
        data["custom_passes"],
        comma(count(&data["rows"]))
    )
}
#[test]
fn frozen_article_matches_published_bytes() -> Result<()> {
    let snapshot = load()?;
    assert_eq!(snapshot["receipts"], 1167);
    assert_eq!(
        hex::encode(Sha256::digest(article(&snapshot))),
        "a9a66ecfa3d68077bdb771d8511824a93ea8e7833d20e2de723838ea1bd80637"
    );
    Ok(())
}
