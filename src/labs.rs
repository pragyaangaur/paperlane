//! Restricted publisher inventories. Only reviewed areas may become build jobs.
use crate::{dump, fields, leancheck as lc, list, read_json, replace, s, set_output};
use anyhow::{Context, Result, bail, ensure};
use chrono::{SecondsFormat, Utc};
use regex::Regex;
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};
use std::{collections::BTreeSet, env, fs, io::Read, path::Path, time::Duration};
pub const OPENAI: &str = "openai/math";
pub const ANTHROPIC: &str = "anthropics/formal-math";
const STORE: &str = "data/lab-checks.json";
pub const AREAS: &[(&str, &str)] = &[
    ("OAI/Geometry/PlaneColoring", "Plane coloring"),
    (
        "OAI/Combinatorics/EuclideanRamsey",
        "Euclidean Ramsey theory",
    ),
    (
        "OAI/Combinatorics/SphericalRamsey",
        "Spherical Ramsey theory",
    ),
    (
        "OAI/Combinatorics/PerfectMatching",
        "Perfect matching entropy",
    ),
];
pub const FOLDERS: &[(&str, &str)] = &[
    ("isp-hilbert-spaces", "Invariant subspaces"),
    ("zeta23", "Zeros of the zeta function"),
];
// Select only post-baseline names in these folders. Older declarations in
// the same directories belong to separate releases.
pub const NEW_AREAS: &[(&str, &str)] = &[
    ("OAI/MathematicalPhysics/NavierStokes", "Navier–Stokes"),
    ("OAI/NumberTheory/Langlands", "Langlands"),
    ("OAI/MathematicalPhysics/Euler", "Euler flows"),
    (
        "OAI/MathematicalPhysics/NewtonianGravity",
        "Newtonian gravity",
    ),
    ("OAI/MathematicalPhysics/VacuumCollapse", "Vacuum collapse"),
];
const NEW_FIELDS: &[&str] = &["CategoryTheory", "MeasureTheory", "SetTheory", "Topology"];
const NEW_TOPICS: &[&str] = &[
    "banachspaces",
    "coloring",
    "colouring",
    "eulercharacteristic",
    "hadwiger",
    "hilbertspaces",
    "invariantsubspaces",
    "kakeya",
    "kissingnumber",
    "minimalsurfaces",
    "perfectmatching",
    "poincare",
    "ramsey",
    "ricciflow",
    "riemannhypothesis",
    "sperner",
    "spherepacking",
    "tiling",
    "tilings",
    "treewidth",
    "triangulation",
    "zetazeros",
];
pub fn hash(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}
pub fn timestamp() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Secs, false)
}
pub fn fetch(url: &str) -> Result<String> {
    let mut req = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .user_agent("Paperlane-release-checks")
        .build()?
        .get(url);
    if url.starts_with("https://api.github.com/")
        && let Ok(key) = env::var("GH_TOKEN")
    {
        req = req.bearer_auth(key)
    }
    let mut text = String::new();
    req.send()?
        .error_for_status()?
        .take(2_000_000)
        .read_to_string(&mut text)?;
    Ok(text)
}
pub fn api(repo: &str, path: &str) -> Result<V> {
    Ok(serde_json::from_str(&fetch(&format!(
        "https://api.github.com/repos/{repo}/{path}"
    ))?)?)
}
pub fn head(repo: &str) -> Result<String> {
    let row = api(repo, "commits/main")?;
    let sha = s(&row["sha"]);
    ensure!(lc::COMMIT_RE.is_match(sha), "Invalid upstream revision");
    Ok(sha.to_string())
}
pub fn tree(repo: &str, sha: &str, dirs: bool) -> Result<V> {
    let tree = api(repo, &format!("git/trees/{sha}"))?;
    ensure!(tree["truncated"] != true, "Incomplete repository listing");
    let mut out = json!({});
    for row in tree["tree"].as_array().context("Missing repository tree")? {
        let path = s(&row["path"]);
        if !dirs || (row["type"] == "tree" && !path.starts_with('.')) {
            out[path] = row["sha"].clone()
        }
    }
    Ok(out)
}
pub fn raw(repo: &str, sha: &str, path: &str) -> Result<String> {
    fetch(&format!(
        "https://raw.githubusercontent.com/{repo}/{sha}/{path}"
    ))
}
fn reviewed(topic: &str) -> bool {
    NEW_TOPICS.contains(
        &topic
            .to_lowercase()
            .replace(|c: char| c == '-' || c == '_' || c.is_ascii_digit(), "")
            .as_str(),
    )
}
pub fn folders(root: &V) -> V {
    let mut out = json!({});
    for &(k, v) in FOLDERS {
        out[k] = json!(v)
    }
    let valid = Regex::new("^[a-z][a-z0-9-]{1,65}$").unwrap();
    for (name, _) in fields(root) {
        if valid.is_match(name) && reviewed(name) {
            out[name] = json!(name[..1].to_uppercase() + &name[1..].replace('-', " "))
        }
    }
    out
}
pub fn names(targets: &V) -> Vec<&str> {
    fields(targets)
        .flat_map(|(_, g)| list(g).iter().map(s))
        .collect()
}
fn append(row: &mut V, k: &str, v: V) {
    if row[k].is_null() {
        row[k] = json!([])
    }
    row[k].as_array_mut().unwrap().push(v)
}
// A single slow branch must not prevent inspection of unrelated results.
// Keep modules together when they share most of their imports.
fn build_topic(area: &str, path: &str) -> String {
    let module = path.rsplit('/').next().unwrap_or("");
    let group = match area {
        "OAI/MathematicalPhysics/VacuumCollapse" => match module {
            "StableNakedSingularities" | "MultipleVacuumSingularities" => "Stable attractors",
            "CosmicCensorship" => "Cosmic censorship",
            "CauchyHorizonBranching" => "Cauchy horizons",
            "BlackHoleFormation" => "Black hole formation",
            "VacuumWaveFocusing" => "Wave focusing",
            "AntiDeSitterCosmicCensorship" => "Anti-de Sitter",
            _ => return area.into(),
        },
        "OAI/NumberTheory/Langlands" => match module {
            "GeneralizedRamanujan"
            | "GrandRiemannHypothesis"
            | "GlobalLanglandsGroup"
            | "StrongArtin"
            | "LanglandsFunctoriality" => "Automorphic forms",
            "WeightMonodromy" | "BlochKato" | "HasseWeil" | "GaloisReciprocity" => {
                "Galois representations"
            }
            "UnramifiedFontaineMazur" => "Fontaine–Mazur",
            "HeckeRiemannHypothesis" => "Hecke L-functions",
            _ => return area.into(),
        },
        _ => return area.into(),
    };
    format!("{area}/{group}")
}

pub fn openai_title(topic: &str) -> String {
    for (area, title) in AREAS.iter().chain(NEW_AREAS) {
        if topic == *area {
            return title.to_string();
        }
        if let Some(group) = topic.strip_prefix(&format!("{area}/")) {
            return format!("{title} · {group}");
        }
    }
    topic.trim_start_matches("OAI/").replace('/', " · ")
}

fn openai_targets(text: &str, baseline: &V) -> Result<V> {
    let (_, body) = text
        .split_once("\n  main_results:\n")
        .context("OpenAI manifest format changed")?;
    let declaration = Regex::new(r"(?m)^      declaration: (\S+)\s*$")?;
    let file = Regex::new(r"(?m)^      file: (\S+)\.lean\s*$")?;
    let mut out = json!({});
    for block in Regex::new(r"(?m)^    - ")?.split(body).skip(1) {
        let Some(f) = file.captures(block) else {
            continue;
        };
        let path = &f[1];
        let name = declaration
            .captures(block)
            .and_then(|c| c.get(1))
            .map_or("", |m| m.as_str());
        let area = if let Some(&(a, _)) = AREAS
            .iter()
            .find(|(a, _)| path.starts_with(&format!("{a}/")))
        {
            a.to_string()
        } else {
            let parts = path.split('/').collect::<Vec<_>>();
            if list(baseline).is_empty()
                || name.is_empty()
                || parts.len() < 3
                || parts[0] != "OAI"
                || list(baseline).contains(&json!(hash(name)))
            {
                continue;
            }
            let area = parts[..3].join("/");
            if !NEW_AREAS.iter().any(|(a, _)| *a == area)
                && !NEW_FIELDS.contains(&parts[1])
                && !(matches!(parts[1], "Geometry" | "Combinatorics" | "Analysis")
                    && reviewed(parts[2]))
            {
                continue;
            }
            area
        };
        let module = path.replace('/', ".");
        ensure!(
            lc::MODULE_RE.is_match(&module) && lc::MODULE_RE.is_match(name),
            "Unrecognized theorem entry in {area}"
        );
        append(&mut out[build_topic(&area, path)], &module, json!(name));
    }
    ensure!(
        AREAS.iter().all(|(a, _)| !out[*a].is_null()),
        "Missing reviewed topic"
    );
    Ok(out)
}
fn anthropic_targets(configs: &[V]) -> Result<V> {
    let mut out = json!({});
    for c in configs {
        let m = s(&c["solution_module"]);
        let ns = list(&c["theorem_names"]);
        ensure!(
            !ns.is_empty()
                && lc::MODULE_RE.is_match(m)
                && (m == "Solution" || m.starts_with("Solution."))
                && ns.iter().all(|n| lc::MODULE_RE.is_match(s(n))),
            "Invalid Anthropic comparator metadata"
        );
        for n in ns {
            append(&mut out, m, n.clone())
        }
    }
    ensure!(out != json!({}), "No comparator targets");
    Ok(out)
}
pub fn discover(repo: &str, sha: &str) -> Result<Vec<V>> {
    ensure!(lc::COMMIT_RE.is_match(sha), "Invalid release commit");
    let root = tree(repo, sha, false)?;
    let job = |folder: &str, topic: &str, title: &str, targets: &V| -> Result<V> {
        let ns = names(targets);
        ensure!(
            (1..=200).contains(&ns.len()) && ns.iter().collect::<BTreeSet<_>>().len() == ns.len(),
            "Unexpected number of declarations"
        );
        ensure!(root[folder].is_string(), "Missing release folder");
        Ok(
            json!({"repo":repo,"commit":sha,"tree":root[folder],"path":folder,"topic":topic,"title":title,"targets":targets,"schema":1}),
        )
    };
    if repo == OPENAI {
        let inv = crate::labwatch::load()?;
        let r = &inv["current"][OPENAI];
        let rows = openai_targets(
            &raw(repo, sha, "lean/formalization.yaml")?,
            r.get("initial_ids").unwrap_or(&r["ids"]),
        )?;
        return fields(&rows)
            .map(|(a, t)| {
                let name = openai_title(a);
                job("lean", a, &name, t)
            })
            .collect();
    }
    ensure!(repo == ANTHROPIC, "Unknown publisher");
    let mut jobs = vec![];
    let cmp = Regex::new(r"^comparator(?:-[\w-]+)?\.json$")?;
    let cfg = Regex::new(r"^config[\w-]*\.json$")?;
    for (folder, title) in fields(&folders(&root)) {
        let files = tree(
            repo,
            root[folder].as_str().context("missing folder")?,
            false,
        )?;
        let mut paths = fields(&files)
            .filter(|(n, _)| cmp.is_match(n))
            .map(|(n, _)| n.clone())
            .collect::<Vec<_>>();
        if let Some(id) = files["comparator"].as_str() {
            for (n, _) in fields(&tree(repo, id, false)?) {
                if cfg.is_match(n) {
                    paths.push(format!("comparator/{n}"))
                }
            }
        }
        paths.sort();
        let mut configs = vec![];
        for p in paths {
            configs.push(serde_json::from_str(&raw(
                repo,
                sha,
                &format!("{folder}/{p}"),
            )?)?)
        }
        jobs.push(job(
            folder,
            folder,
            s(title),
            &anthropic_targets(&configs)?,
        )?);
    }
    Ok(jobs)
}
pub fn publishers() -> Result<Vec<&'static str>> {
    Ok(match env::var("LAB_REPO").unwrap_or_default().as_str() {
        "" | "both" => vec![OPENAI, ANTHROPIC],
        OPENAI => vec![OPENAI],
        ANTHROPIC => vec![ANTHROPIC],
        _ => bail!("Unknown lab"),
    })
}
pub fn load() -> Result<V> {
    let p = Path::new(STORE);
    if p.try_exists()? {
        read_json(p)
    } else {
        Ok(json!({"schema":1,"checks":[]}))
    }
}
fn toolchain(t: &str) -> bool {
    Regex::new(r"^leanprover/lean4:v[0-9.]+(?:-rc[0-9]+)?$")
        .unwrap()
        .is_match(t)
}
fn validate(job: &V, obs: &V) -> Result<V> {
    let status = s(&obs["outcome"]);
    ensure!(
        matches!(
            status,
            "setup" | "build_failed" | "inspection_failed" | "timeout" | "inspected"
        ),
        "Unknown check status"
    );
    let mut result = json!({"outcome":status,"rows":[]});
    if toolchain(s(&obs["toolchain"])) {
        result["toolchain"] = obs["toolchain"].clone()
    }
    if status != "inspected" {
        return Ok(result);
    }
    let expected = names(&job["targets"]);
    let rows = list(&obs["rows"]);
    ensure!(
        !expected.is_empty()
            && result["toolchain"].is_string()
            && rows.iter().map(|r| s(&r["name"])).eq(expected),
        "Incomplete or unexpected theorem list"
    );
    for r in rows {
        let axs = r["axioms"].as_array().context("Invalid axiom list")?;
        ensure!(
            axs.len() <= 100 && axs.iter().all(|a| lc::AXIOM_NAME_RE.is_match(s(a))),
            "Invalid axiom list"
        );
        let set = axs.iter().map(s).collect::<BTreeSet<_>>();
        let label = if set.contains("sorryAx") {
            "gap"
        } else if set.iter().any(|a| !lc::STANDARD_AXIOMS.contains(a)) {
            "extra_axioms"
        } else {
            "standard"
        };
        append(
            &mut result,
            "rows",
            json!({"name":r["name"],"axioms":set,"status":label}),
        );
    }
    Ok(result)
}
fn needs_check(job: &V, checks: &[V], retry: bool) -> bool {
    let latest = checks.iter().rev().find(|c| {
        ["repo", "topic", "tree", "schema", "targets"]
            .iter()
            .all(|k| c[*k] == job[*k])
    });
    latest.is_none_or(|c| retry && c["outcome"] != "inspected")
}
fn plan() -> Result<()> {
    let repos = publishers()?;
    let revision = env::var("LAB_REVISION").unwrap_or_default();
    ensure!(
        revision.is_empty() || (repos.len() == 1 && lc::COMMIT_RE.is_match(&revision)),
        "A revision must identify one lab and a full commit"
    );
    let topic = env::var("LAB_TOPIC").unwrap_or_default();
    ensure!(
        topic.is_empty() || !revision.is_empty(),
        "Choose a pinned release for a single topic"
    );
    let mut found = topic.is_empty();
    let retry = env::var("RETRY").as_deref() == Ok("true");
    let data = load()?;
    let mut todo = vec![];
    for repo in repos {
        let sha = if revision.is_empty() {
            head(repo)?
        } else {
            revision.clone()
        };
        for job in discover(repo, &sha)? {
            if !topic.is_empty() && job["topic"] != topic {
                continue;
            }
            found = true;
            if !needs_check(&job, list(&data["checks"]), retry) {
                continue;
            }
            todo.push(job);
        }
    }
    ensure!(found, "Unknown topic for this release");
    set_output("count", todo.len())?;
    set_output("matrix", json!({"include":todo}))
}
pub fn run(action: &str) -> Result<()> {
    if action == "plan" {
        return plan();
    }
    let mut job: V = serde_json::from_str(&env::var("JOB")?)?;
    if action == "build" {
        return build(&job);
    }
    ensure!(action == "record", "Unknown command");
    let p = Path::new("observations/observation.json");
    ensure!(
        p.is_file() && !p.is_symlink() && p.metadata()?.len() <= 100000,
        "Missing or oversized runner observation"
    );
    let mut data = load()?;
    let run = env::var("RUN")?;
    if list(&data["checks"])
        .iter()
        .any(|c| c["run"] == run && c["topic"] == job["topic"])
    {
        return Ok(());
    }
    let row = validate(&job, &read_json(p)?)?;
    for (k, v) in fields(&row) {
        job[k] = v.clone()
    }
    job["run"] = json!(run);
    job["checked_at"] = json!(timestamp());
    job["id"] = json!(hash(&dump(&job, Some(usize::MAX), true, true)?));
    append(&mut data, "checks", job);
    replace(
        Path::new(STORE),
        (dump(&data, Some(1), true, false)? + "\n").as_bytes(),
    )
}
fn probe(targets: &V) -> String {
    let modules = fields(targets)
        .map(|(m, _)| format!("import {m}"))
        .collect::<Vec<_>>()
        .join("\n");
    let names = crate::spaced(&json!(names(targets)));
    format!(
        r#"import Lean
{modules}
set_option maxHeartbeats 0
open Lean Elab Command in
#eval show CommandElabM Unit from do
  let env ← getEnv
  for text in ({names} : List String) do
    let n := text.toName
    let some (.thmInfo _) := env.find? n | throwError "expected a theorem: {{text}}"
    let axs ← collectAxioms n
    let row := Json.mkObj [("name", toJson text), ("axioms", toJson (axs.map Name.toString))]
    IO.println s!"PAPERLANE_LAB {{row.compress}}"
"#
    )
}
fn build(job: &V) -> Result<()> {
    let mut data = json!({"outcome":"setup","rows":[]});
    let mut result = build_inner(job, &mut data);
    if result
        .as_ref()
        .err()
        .and_then(|e| e.downcast_ref::<std::io::Error>())
        .is_some_and(|e| e.kind() == std::io::ErrorKind::TimedOut)
    {
        data["outcome"] = json!("timeout");
        result = Ok(())
    }
    fs::write("observation.json", crate::spaced(&data))?;
    result
}
fn build_inner(job: &V, data: &mut V) -> Result<()> {
    let (repo, sha, folder) = (s(&job["repo"]), s(&job["commit"]), s(&job["path"]));
    ensure!(
        matches!(repo, OPENAI | ANTHROPIC)
            && lc::COMMIT_RE.is_match(sha)
            && Regex::new("^[a-z][a-z0-9-]{1,65}$")?.is_match(folder),
        "Unexpected release"
    );
    let run = |cwd: &Path, cmd: &[&str], timeout, capture| {
        crate::command(
            std::process::Command::new(cmd[0])
                .args(&cmd[1..])
                .current_dir(cwd),
            timeout,
            capture,
        )
    };
    let src = Path::new("checkout");
    let project = src.join(folder);
    run(
        Path::new("."),
        &["git", "init", "-q", "checkout"],
        600,
        false,
    )?;
    run(
        src,
        &[
            "git",
            "remote",
            "add",
            "origin",
            &format!("https://github.com/{repo}.git"),
        ],
        600,
        false,
    )?;
    run(
        src,
        &[
            "git",
            "sparse-checkout",
            "set",
            "--no-cone",
            &format!("/{folder}/"),
        ],
        600,
        false,
    )?;
    run(
        src,
        &[
            "git",
            "fetch",
            "--depth=1",
            "--filter=blob:none",
            "origin",
            sha,
        ],
        600,
        false,
    )?;
    run(src, &["git", "checkout", "--detach", sha], 600, false)?;
    ensure!(
        job["tree"]
            == run(
                src,
                &["git", "rev-parse", &format!("HEAD:{folder}")],
                600,
                true
            )?
            .trim(),
        "Unexpected release tree"
    );
    ensure!(
        !project.is_symlink()
            && !project.join(".lake").try_exists()?
            && !project.join(".lake").is_symlink(),
        "Pre-existing build directory"
    );
    let text = fs::read_to_string(project.join("lean-toolchain"))?;
    let tc = text.trim();
    ensure!(toolchain(tc), "Unexpected toolchain");
    data["toolchain"] = json!(tc);
    run(&project, &["elan", "toolchain", "install", tc], 1200, false)?;
    run(&project, &["lake", "exe", "cache", "get"], 1800, false)?;
    // Only an unprivileged Actions worker may resume.
    // Restore generated objects after checkout and dependency setup. Lake
    // still builds the exact targets and the probe runs only after success.
    if env::var("LAB_RESUME").is_ok_and(|s| !s.is_empty()) {
        ensure!(
            repo == OPENAI && env::var("GITHUB_ACTIONS").as_deref() == Ok("true"),
            "Unexpected lab continuation"
        );
        fs::create_dir_all(project.join(".lake"))?;
        let archive = Path::new("progress/progress.tar.zst").canonicalize()?;
        run(
            &project,
            &[
                "tar",
                "--zstd",
                "-xf",
                archive.to_str().context("Invalid progress path")?,
                "-C",
                ".lake",
                "build",
            ],
            900,
            false,
        )?;
        fs::remove_file(archive)?;
    }
    data["outcome"] = json!("build_failed");
    let modules = fields(&job["targets"])
        .map(|(k, _)| format!("+{k}"))
        .collect::<Vec<_>>();
    ensure!(
        !modules.is_empty()
            && modules.iter().all(|m| lc::MODULE_RE.is_match(&m[1..]))
            && names(&job["targets"])
                .iter()
                .all(|n| lc::MODULE_RE.is_match(n)),
        "Invalid targets"
    );
    let mut lake = std::process::Command::new("lake");
    lake.arg("build").args(&modules).current_dir(&project);
    let budget = if job["topic"] == "OAI/MathematicalPhysics/VacuumCollapse/Anti-de Sitter" {
        // Save before the memory-intensive exterior modules. Limit parallel
        // elaboration when resuming on the next standard runner.
        if env::var("LAB_RESUME").is_ok_and(|s| !s.is_empty()) {
            lake.env("LEAN_NUM_THREADS", "1");
            16500
        } else {
            9000
        }
    } else if repo == OPENAI {
        16500
    } else {
        14400
    };
    crate::command(&mut lake, budget, false)?;
    let compiled = lc::project_modules(&project, None);
    ensure!(
        modules
            .iter()
            .all(|m| compiled.iter().any(|c| c == &m[1..])),
        "A target module was not compiled"
    );
    data["outcome"] = json!("inspection_failed");
    // Independent challenge modules can declare the same auxiliary names.
    // Require each theorem to resolve in its own advertised import.
    let mut rows = vec![];
    for (module, targets) in fields(&job["targets"]) {
        fs::write(
            project.join("PaperlaneProbe.lean"),
            probe(&json!({(module):targets})),
        )?;
        let log = run(
            &project,
            &["lake", "env", "lean", "-s65536", "PaperlaneProbe.lean"],
            1200,
            true,
        )?;
        for line in log.lines().filter_map(|l| l.strip_prefix("PAPERLANE_LAB ")) {
            rows.push(serde_json::from_str::<V>(line)?);
        }
    }
    data["rows"] = V::Array(rows);
    data["outcome"] = json!("inspected");
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validate_actual_checks() -> Result<()> {
        let data = load()?;
        for r in list(&data["checks"]) {
            assert_eq!(validate(r, r)?["rows"], r["rows"]);
        }
        Ok(())
    }
    #[test]
    fn axiom_review() -> Result<()> {
        let job = json!({"targets":{"Main":["a","b"]}});
        let mut obs = json!({"outcome":"inspected","toolchain":"leanprover/lean4:v4.24.0","rows":[{"name":"a","axioms":["sorryAx"]},{"name":"b","axioms":["Custom"]}]});
        let result = validate(&job, &obs)?;
        assert_eq!(result["rows"][0]["status"], "gap");
        assert_eq!(result["rows"][1]["status"], "extra_axioms");
        obs["rows"][0]["name"] = json!("unexpected");
        assert!(validate(&job, &obs).is_err());
        Ok(())
    }
    #[test]
    fn metadata() {
        assert!(
            anthropic_targets(&[json!({"solution_module":"Main","theorem_names":["ok"]})]).is_err()
        );
        assert!(
            anthropic_targets(&[json!({"solution_module":"Solution.A","theorem_names":["ok"]})])
                .is_ok()
        );
        assert!(openai_targets("no results", &V::Null).is_err());
        assert!(reviewed("Ricci-Flow2"));
        assert!(!reviewed("unreviewed"));
    }
}

#[cfg(test)]
mod scope_tests {
    use super::*;
    #[test]
    fn split_expensive_imports() {
        let area = "OAI/NumberTheory/Langlands";
        let group = build_topic(area, "Challenges/GeneralizedRamanujan");
        assert_eq!(
            group,
            build_topic(area, "Challenges/GrandRiemannHypothesis")
        );
        assert_ne!(
            group,
            build_topic(area, "Challenges/HeckeRiemannHypothesis")
        );
        assert_eq!(openai_title(&group), "Langlands · Automorphic forms");
        assert_eq!(
            build_topic("OAI/Topology/Test", "Challenges/GrandRiemannHypothesis"),
            "OAI/Topology/Test"
        );
    }
    #[test]
    fn manifest_areas() -> Result<()> {
        let mut text = String::from("  schema: 4\n  main_results:\n");
        for (i, (path, _)) in AREAS.iter().enumerate() {
            text += &format!(
                "    - comparator_config: {i}\n      declaration: OAI.a{i}\n      file: {path}/Main.lean\n"
            );
        }
        text += "    - comparator_config: other\n      declaration: OAI.new\n      file: OAI/Topology/Compact/Main.lean\n";
        assert_eq!(
            fields(&openai_targets(&text, &json!([]))?).count(),
            AREAS.len()
        );
        assert_eq!(
            fields(&openai_targets(&text, &json!([hash("OAI.new")]))?).count(),
            AREAS.len()
        );
        assert_eq!(
            fields(&openai_targets(&text, &json!([hash("OAI.old")]))?).count(),
            AREAS.len() + 1
        );
        for (i, (path, _)) in NEW_AREAS.iter().enumerate() {
            text += &format!(
                "    - comparator_config: test\n      declaration: Test.a{i}\n      file: {path}/Nested/Main.lean\n"
            );
        }
        text += "    - comparator_config: other\n      declaration: Test.other\n      file: OAI/MathematicalPhysics/Other/Main.lean\n";
        let rows = openai_targets(&text, &json!([hash("Test.a0")]))?;
        assert!(rows[NEW_AREAS[0].0].is_null());
        assert!(rows["OAI/MathematicalPhysics/Other"].is_null());
        for (i, (path, _)) in NEW_AREAS.iter().enumerate().skip(1) {
            assert_eq!(names(&rows[*path]), vec![format!("Test.a{i}")]);
        }
        assert!(openai_targets(&text.replace("OAI.a0", "OAI.a0;bad"), &json!([])).is_err());
        Ok(())
    }
    #[test]
    fn retry_respects_tree() {
        let check = json!({"repo":OPENAI,"topic":"A","schema":1,"tree":"a","commit":"b","targets":{"Main":["A"]},"outcome":"inspected"});
        let mut job = check.clone();
        job["commit"] = json!("c");
        assert!(!needs_check(&job, std::slice::from_ref(&check), true));
        job["tree"] = json!("new");
        assert!(needs_check(&job, std::slice::from_ref(&check), false));
        let mut failed = job.clone();
        failed["outcome"] = json!("timeout");
        assert!(!needs_check(&job, std::slice::from_ref(&failed), false));
        assert!(needs_check(&job, &[failed], true));
    }
    #[test]
    fn incorrect_evidence_rejected() {
        let job = json!({"targets":{"Main":["X"]}});
        let mut evidence = json!({"toolchain":"leanprover/lean4:v4.36.0","outcome":"inspected","rows":[{"name":"X","axioms":["sorryAx"],"status":"standard"}]});
        assert_eq!(
            validate(&job, &evidence).unwrap()["rows"][0]["status"],
            "gap"
        );
        for rows in [
            json!([]),
            json!([{"name":"X","axioms":["<b>"]}]),
            json!([{"name":"X","axioms":[]},{"name":"X","axioms":[]}]),
        ] {
            evidence["rows"] = rows;
            assert!(validate(&job, &evidence).is_err());
        }
        evidence["outcome"] = json!("timeout");
        assert!(list(&validate(&job, &evidence).unwrap()["rows"]).is_empty());
    }
}
