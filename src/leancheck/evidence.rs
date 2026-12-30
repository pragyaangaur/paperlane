//! Publication boundary. Build jobs run third-party code. Reconstruct records
//! field by field and bind accepted evidence to the planned checkout.
use super::*;
fn bounded(x: &V, max: i64) -> V {
    if let Some(n) = x.as_i64() {
        json!(n.clamp(0, max))
    } else if x.is_u64() {
        json!(max)
    } else {
        V::Null
    }
}
fn integer(x: &V, default: i64, max: i64) -> Option<i64> {
    let n = match x {
        V::Null => default,
        V::String(t) if t.is_empty() => default,
        V::String(t) => t.trim().parse().ok()?,
        V::Bool(b) => i64::from(*b),
        _ => x.as_f64()? as i64,
    };
    Some(if n == 0 { default } else { n.clamp(0, max) })
}
fn short(x: &str) -> String {
    truncate(&re!(r"[^\w .,:'()-]").replace_all(x, ""), 200)
}
fn clean_hypotheses(h: &V) -> V {
    if !h.is_array() {
        return V::Null;
    }
    V::Array(arr(h).iter().take(30).filter_map(|row|{
 let (name,t)=(row["name"].as_str()?,row["type"].as_str()?);
 Some(json!({"name":truncate(name,300),"type":truncate(t,4000),"type_truncated":t.chars().count()>4000||row["type_truncated"]==true}))
 }).collect())
}
pub fn clean_theorem_report(report: &V) -> V {
    let total = bounded(&report["total"], 10_000_000);
    let Some(total) = total.as_u64() else {
        return V::Null;
    };
    let Some(all) = report["rows"].as_array() else {
        return V::Null;
    };
    let modules = arr(&report["separate_modules"]);
    if report
        .get("separate_modules")
        .is_some_and(|v| !v.is_array())
        || modules.len() > 32
        || modules
            .iter()
            .any(|x| s(x).len() > 300 || !MODULE_RE.is_match(s(x)))
    {
        return V::Null;
    }
    let mut seen = HashSet::new();
    let mut rows = vec![];
    for r in all.iter().take(MAX_ROWS) {
        let (Some(name), Some(st), Some(axioms)) = (
            r["name"].as_str(),
            r["statement"].as_str(),
            r["axioms"].as_array(),
        ) else {
            continue;
        };
        let module = if modules.is_empty() {
            None
        } else if modules.contains(&r["module"]) {
            r["module"].as_str()
        } else {
            continue;
        };
        let valid = |v: &str| printable(v) && v.chars().count() <= 300;
        if !valid(name)
            || st.is_empty()
            || !axioms.iter().all(|a| a.as_str().is_some_and(valid))
            || !seen.insert((module, name))
        {
            continue;
        }
        let axioms: BTreeSet<_> = axioms.iter().filter_map(V::as_str).collect();
        let expanded = r["expanded_statement"]
            .as_str()
            .filter(|x| !x.is_empty() && (*x != st || r["expanded_statement_truncated"] == true));
        let mut row = json!({"name":name});
        if let Some(m) = module {
            row["module"] = json!(m)
        }
        merge(
            &mut row,
            json!({
            "statement":truncate(st,4000),
            "expanded_statement":expanded.map(|x|truncate(x,4000)),
            "expanded_statement_truncated":expanded.is_some_and(|x|x.chars().count()>4000||r["expanded_statement_truncated"]==true),
            "statement_truncated":st.chars().count()>4000||r["statement_truncated"]==true,
            "axioms":axioms.iter().take(100).collect::<Vec<_>>(),
            "axioms_truncated":axioms.len()>100||r["axioms_truncated"]==true,
            "hypotheses":clean_hypotheses(&r["hypotheses"]),
            "hypotheses_truncated":r["hypotheses_truncated"]==true||arr(&r["hypotheses"]).len()>30
            }),
        );
        rows.push(row);
    }
    if total < rows.len() as u64 {
        return V::Null;
    }
    let mut out = json!({"total":total});
    if !modules.is_empty() {
        out["separate_modules"] = json!(modules)
    }
    out["selection"] = json!(if report["selection"] == "author-prioritised" {
        "author-prioritised"
    } else {
        "alphabetical"
    });
    let n = rows.len() as u64;
    out["rows"] = V::Array(rows);
    out["expanded_types_collected"] =
        json!(report["expanded_types_collected"].as_bool().unwrap_or_else(
            || !all.is_empty() && all.iter().all(|r| r.get("expanded_statement").is_some())
        ));
    out["complete"] = json!(report["complete"] == true && total == n);
    out
}
pub fn clean(r: &V, source_archive: bool) -> Option<V> {
    let repo = r["repo"].as_str()?;
    let mut status = r["status"].as_str()?;
    if !valid_repo(repo) || !STATUSES.contains(&status) {
        return None;
    }
    let commit = s(&r["commit"]);
    let revision = &r["requested_commit"];
    if !revision.is_null()
        && (!COMMIT_RE.is_match(s(revision)) || (commit != revision && status != "error"))
    {
        return None;
    }
    // Keep a positive proof-gap count even if a worker reports a clean build.
    let sorries = integer(&r["sorries"], 0, 100000)?;
    if status == "builds" && (sorries > 0 || r["depends_on_sorry"] == true) {
        status = "sorry"
    }
    let mut detail = s(&r["detail"]);
    let path = s(&r["path"]);
    let path = if PATH_RE.is_match(path) {
        truncate(path, 200)
    } else {
        String::new()
    };
    let recipe = custom_build_recipe(repo, commit, &path);
    if matches!(status, "builds" | "sorry") && recipe.is_some() && r["custom_build"].is_null() {
        return None;
    }
    let req = custom_build_requirement(repo, commit, &path);
    let siblings = &r["sibling_commits"];
    if !siblings.is_null() {
        let doc = documented_project(repo, commit);
        if siblings.as_object().is_none_or(|o| o.is_empty())
            || siblings != &doc["sibling_commits"]
            || path != doc["build_note"]["path"]
        {
            return None;
        }
    }
    let mut custom = None;
    if !r["custom_build"].is_null() {
        let obs = &r["custom_build"];
        if !obs["verified_modules"].is_array() {
            return None;
        }
        let summary = custom_build_summary(recipe?, s(&obs["outcome"]), &obs["verified_modules"]);
        if matches!(status, "builds" | "sorry")
            && (summary["scope"] != "full" || summary["outcome"] != "passed")
        {
            status = "error";
            detail = "The custom verification did not establish a complete proof build";
        }
        custom = Some(summary);
    }
    if req.is_some() {
        status = "error"
    }
    if matches!(status, "builds" | "sorry") {
        if !source_archive && !COMMIT_RE.is_match(commit) {
            status = "error";
            detail =
                "Compilation was reported but the checked-out Git commit could not be identified"
        } else if r["theorems"] == 0 || r["theorems"] == false {
            status = "error";
            detail = NO_THEOREMS
        } else if r["axiom_note"] == "no compiled modules were found" {
            status = "error";
            detail =
                "The build finished but no compiled proof modules were available for inspection"
        }
    }
    let paths = |key: &str, n| {
        strings(&r[key])
            .filter(|a| !a.is_empty() && PATH_RE.is_match(a) && !a.contains(".."))
            .take(n)
            .collect::<Vec<_>>()
    };
    let toolchain = truncate(&re!(r"[^\w./:+-]").replace_all(s(&r["toolchain"]), ""), 100);
    let reason = s(&r["reason"]);
    let failed = r["status"] == "fails";
    let mut out = json!({
    "repo":repo,"path":path,"commit":COMMIT_RE.is_match(commit).then_some(commit),
    "toolchain":(!toolchain.is_empty()).then_some(toolchain),"status":status,
    "depends_on_sorry":r["depends_on_sorry"].as_bool(),"sorries":sorries,"seconds":integer(&r["seconds"],0,100000)?,
    "detail":req.as_ref().map_or_else(||short(detail),|x|s(&x["description"]).into()),"minutes":integer(&r["minutes"],90,360)?,
    "assumptions":paths("assumptions",5),"axiom_files":paths("axiom_files",5),"external_inputs":clean_external_inputs(&r["external_inputs"]),
    "reports":paths("reports",3),"reason":(failed&&reason_text(reason).is_some()).then_some(reason),
    "lean_errors":if failed{integer(&r["lean_errors"],0,100000)?}else{0},
    "mathlib":r["mathlib"].as_str().filter(|x|re!(r"^[0-9a-f]{7,40}$").is_match(x)),
    "source":if revision.is_null(){"default branch"}else{"pinned revision"}
    });
    if r["recursive_submodules"] == true
        && documented_project(repo, commit)["recursive_submodules"] == true
    {
        out["recursive_submodules"] = json!(true)
    }
    out["requested_commit"] = revision.clone();
    if !siblings.is_null() {
        out["sibling_commits"] = siblings.clone()
    }
    let mut decl = json!({});
    for key in DECL_KINDS {
        decl[key] = bounded(&r["declarations"][key], 10_000_000);
        if decl[key].is_null() {
            decl = V::Null;
            break;
        }
    }
    let axioms = r["axioms"].as_array().map(|_| {
        strings(&r["axioms"])
            .filter(|x| {
                AXIOM_NAME_RE.is_match(x) && !STANDARD_AXIOMS.contains(x) && *x != "sorryAx"
            })
            .collect::<BTreeSet<_>>()
            .into_iter()
            .take(MAX_AXIOMS)
            .collect::<Vec<_>>()
    });
    merge(
        &mut out,
        json!({
        "theorems":bounded(&r["theorems"],10_000_000),
        "axioms":axioms,"axiom_note":short(s(&r["axiom_note"])),"declarations":decl,
        "theorem_report":clean_theorem_report(&r["theorem_report"]),"paper_mappings":clean_mappings(&r["paper_mappings"]),
        "lean_files":bounded(&r["lean_files"],1_000_000),"lean_lines":bounded(&r["lean_lines"],100_000_000),"build_seconds":bounded(&r["build_seconds"],100000)
        }),
    );
    if r["build_errors"].is_array() {
        out["build_errors"] = json!(
            arr(&r["build_errors"])
                .iter()
                .take(6)
                .filter_map(V::as_str)
                .map(printable_line)
                .collect::<Vec<_>>()
        )
    }
    if let Some(custom) = custom {
        out["custom_build"] = custom
    }
    if let Some(req) = req {
        out["custom_build_requirement"] = req
    }
    if r["build_targets"].is_array() {
        out["build_targets"] = json!(
            strings(&r["build_targets"])
                .filter(|t| MODULE_RE.is_match(t))
                .take(100)
                .collect::<Vec<_>>()
        )
    }
    out["challenge_sorries"] = json!(
        bounded(&r["challenge_sorries"], 1000)
            .as_u64()
            .unwrap_or_default()
    );
    out["checked_at"] = json!(iso(now()));
    Some(out)
}
pub(super) fn printable_line(line: &str) -> String {
    truncate(&re!(r"[\pC\pZ&&[^ ]]").replace_all(line, ""), 300)
}
fn snapshot(r: &V) -> V {
    let mut snap = json!({});
    for k in [
        "checked_at",
        "commit",
        "status",
        "sorries",
        "theorems",
        "declarations",
        "build_seconds",
        "lean_files",
        "lean_lines",
        "toolchain",
        "mathlib",
        "reviewed_at",
    ] {
        snap[k] = r[k].clone()
    }
    snap["axiom_count"] = json!(r["axioms"].as_array().map(Vec::len));
    snap["evidence"] = r.clone();
    snap
}
pub fn evidence_record(repo: &str, r: &V, legacy: bool) -> (String, String) {
    let mut result = r.clone();
    if let Some(obj) = result.as_object_mut() {
        obj.shift_remove("evidence");
        obj.shift_remove("long_tried");
    }
    let payload = json!({"schema":1,"kind":if legacy{"historical-summary"}else{"build-result"},"repo":repo,"result":result});
    let content = crate::canonical(&payload).expect("encode immutable evidence");
    let sha = r["commit"]
        .as_str()
        .filter(|x| COMMIT_RE.is_match(x))
        .unwrap_or("unavailable");
    let digest = hex::encode(Sha256::digest(content.as_bytes()));
    (
        format!("lean/records/{}/{sha}/{digest}.json", repo.to_lowercase()),
        content,
    )
}
pub fn history_evidence(repo: &str, h: &V) -> (String, String) {
    if h["evidence"].is_object() {
        evidence_record(repo, &h["evidence"], false)
    } else {
        evidence_record(repo, h, true)
    }
}
fn write_records(path: &Path, records: &V, history: bool) -> Result<()> {
    let create = std::env::var("PAPERLANE_WRITE_REPORTS").as_deref() == Ok("1")
        && path
            .parent()
            .and_then(|p| p.canonicalize().ok())
            .is_some_and(|p| fs::canonicalize("data").ok() == Some(p));
    report_store::write(path, records, create, history)
}
fn add_history(path: &Path, results: &V, repos: &BTreeSet<String>, previous: &V) -> Result<()> {
    let mut hist = load(path)?;
    for repo in repos {
        let prior = &previous[repo];
        if hist.get(repo).is_none() {
            hist[repo] = json!([])
        }
        let rows = hist[repo].as_array_mut().context("Invalid history")?;
        if !prior.is_null() && !rows.iter().any(|h| h["evidence"] == *prior) {
            if let Some(h) = rows.iter_mut().rev().find(|h| {
                h["checked_at"] == prior["checked_at"]
                    && h["commit"] == prior["commit"]
                    && h.get("evidence").is_none()
            }) {
                h["evidence"] = prior.clone();
            } else {
                rows.push(snapshot(prior));
            }
        }
        rows.push(snapshot(&results[repo]));
    }
    write_records(path, &hist, true)
}
fn previous_tries(old: &V) -> u64 {
    if old["status"] == "error" {
        old["tries"].as_u64().unwrap_or(1)
    } else {
        0
    }
}
pub(crate) fn result_files(folder: &Path) -> Vec<PathBuf> {
    let mut files: Vec<_> = WalkDir::new(folder)
        .into_iter()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_file() && e.file_name() == "result.json")
        .map(|e| e.into_path())
        .collect();
    files.sort();
    files
}
pub fn record(
    folder: &Path,
    store: &Path,
    url: Option<&str>,
    planned: Option<&V>,
    keep_missing: bool,
    history: Option<&Path>,
) -> Result<usize> {
    let mut results = load(store)?;
    let previous = results.clone();
    let mut expected = BTreeMap::new();
    if let Some(plan) = planned {
        for job in plan.as_array().context("Invalid job plan")? {
            let repo = job["repo"].as_str().context("Missing repository")?;
            ensure!(
                valid_repo(repo) && job["path"].is_string(),
                "Invalid planned repository"
            );
            expected.insert(repo, job);
        }
    }
    let mut n = 0;
    let mut seen = BTreeSet::new();
    for path in result_files(folder) {
        let Some(mut r) = read_json(&path).ok().and_then(|raw| clean(&raw, false)) else {
            eprintln!("Skipping malformed result in {}", path.display());
            continue;
        };
        let repo = s(&r["repo"]).to_string();
        if planned.is_some()
            && expected.get(repo.as_str()).is_none_or(|job| {
                job["revision"] != r["requested_commit"] || job["path"] != r["path"]
            })
        {
            eprintln!("Skipping unplanned result in {}", path.display());
            continue;
        }
        if let Some(url) = url {
            r["run"] = json!(url)
        }
        if r["status"] == "error" {
            if keep_missing && results[&repo]["status"] == "timeout" {
                continue;
            }
            r["tries"] = json!(previous_tries(&results[&repo]) + 1);
        }
        results[&repo] = r;
        seen.insert(repo);
        n += 1;
    }
    for (repo, job) in expected {
        if seen.contains(repo) {
            continue;
        }
        if keep_missing {
            if results.get(repo).is_some() {
                results[repo]["long_tried"] = json!(true)
            }
            continue;
        }
        let mut missing = json!({"repo":repo,"path":job["path"],"commit":null,"toolchain":null,"status":"error","sorries":0,"seconds":0,"detail":MISSING_BUILD_RESULT,"checked_at":iso(now()),"tries":previous_tries(&results[repo])+1});
        if let Some(url) = url {
            missing["run"] = json!(url)
        }
        if !s(&job["revision"]).is_empty() {
            missing["source"] = json!("pinned revision");
            missing["requested_commit"] = job["revision"].clone()
        }
        results[repo] = missing;
        seen.insert(repo.into());
        n += 1;
    }
    write_records(store, &results, false)?;
    if let Some(path) = history {
        add_history(path, &results, &seen, &previous)?
    }
    Ok(n)
}
