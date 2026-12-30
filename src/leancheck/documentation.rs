//! Per-revision recipes and bounded, author-provided metadata.
use super::*;
pub(super) fn axiom_file(path: &str) -> bool {
    re!(r"(?i)^axioms?(\.(md|json|txt|lean|toml|ya?ml))?$")
        .is_match(path.rsplit('/').next().unwrap_or(""))
}
pub(super) fn current(path: &str) -> bool {
    !path.rsplit('/').skip(1).any(|d| {
        matches!(
            d.to_ascii_lowercase().as_str(),
            "history" | "archive" | "archived" | "old" | "deprecated" | "legacy"
        )
    })
}
pub fn current_assumptions(paths: &V) -> V {
    json!(
        strings(paths)
            .filter(|p| current(p) && !axiom_file(p))
            .collect::<Vec<_>>()
    )
}
pub fn current_axiom_files(r: &V) -> V {
    let mut seen = HashSet::new();
    json!(
        strings(&r["axiom_files"])
            .chain(strings(&r["assumptions"]))
            .filter(|p| current(p) && axiom_file(p) && seen.insert(*p))
            .collect::<Vec<_>>()
    )
}
pub(super) fn printable(text: &str) -> bool {
    !re!(r"[\pC\pZ&&[^ ]]").is_match(text)
}
fn field(v: &V, n: usize) -> Option<&str> {
    v.as_str()
        .filter(|x| !x.is_empty() && x.chars().count() <= n && printable(x))
}
pub fn clean_mappings(papers: &V) -> V {
    if !papers.is_array() {
        return V::Null;
    }
    let mut out = vec![];
    let mut seen = HashSet::new();
    let mut remaining = 200;
    for p in arr(papers).iter().take(MAX_ROWS) {
        let (source, id, version) = (
            s(&p["source"]),
            s(&p["id"]),
            p["version"].as_u64().unwrap_or_default(),
        );
        let valid = match source {
            "arxiv" => re!(r"^(?:[0-9]{4}\.[0-9]{4,5}|[a-zA-Z.-]+/[0-9]{7})$").is_match(id),
            "hexagon" => re!(r"^[0-9]{4}\.[0-9]{5}$").is_match(id),
            _ => false,
        };
        if !valid
            || !p["results"].is_array()
            || !(1..=10000).contains(&version)
            || !seen.insert((source, id, version))
        {
            continue;
        }
        let mut results = vec![];
        for r in arr(&p["results"]).iter().take(remaining) {
            let (Some(label), Some(decl)) =
                (field(&r["label"], 200), field(&r["declaration"], 300))
            else {
                continue;
            };
            let path = r["source_path"].as_str().filter(|x| {
                valid_path(x) && x.ends_with(".lean") && !x.split('/').any(|p| p == ".")
            });
            let line = r["source_line"]
                .as_u64()
                .filter(|n| path.is_some() && (1..=10_000_000).contains(n));
            results.push(json!({"label":label,"declaration":decl,"note":field(&r["note"],1000),"source_path":path,"source_line":line}));
        }
        remaining -= results.len();
        let reference = p["reference"].as_str().filter(|x| valid_path(x));
        let origin = if p["origin"] == "repository-documentation"
            && reference.is_some_and(|v| !v.is_empty())
        {
            "repository-documentation"
        } else {
            "manifest"
        };
        out.push(json!({"source":source,"id":id,"version":version,"results":results,"origin":origin,"reference":reference,"scope":field(&p["scope"],3000)}));
        if remaining == 0 {
            break;
        }
    }
    V::Array(out)
}
fn manifest_json(path: &Path) -> Option<V> {
    if path.is_symlink() || !path.is_file() || path.metadata().ok()?.len() > 128 * 1024 {
        return None;
    }
    read_json(path).ok()
}
pub fn read_manifest(src: &Path, proj: &Path) -> V {
    [proj, src]
        .into_iter()
        .filter_map(|p| manifest_json(&p.join("paperlane.json")))
        .find(|v| v["schema"] == 1)
        .unwrap_or_else(|| json!({}))
}
fn docs() -> &'static V {
    static DOCS: LazyLock<V> = LazyLock::new(|| {
        let path = Path::new("data/lean-documentation.json");
        if !path.exists() {
            json!({})
        } else {
            read_json(path).expect("Malformed lean-documentation.json")
        }
    });
    &DOCS
}
pub fn documented_project(repo: &str, commit: &str) -> V {
    let d = &docs()[repo];
    if COMMIT_RE.is_match(commit) && d["revisions"][commit].is_object() {
        d["revisions"][commit].clone()
    } else if !commit.is_empty() && d["commit"] == commit {
        d.clone()
    } else {
        json!({})
    }
}
pub fn proof_directory(repo: &str, commit: &str, default: &str) -> String {
    let d = documented_project(repo, commit);
    let path = s(&d["proof_directory"]);
    if d["custom_build_requirement"]["path"] == default
        && valid_path(path)
        && !path.split('/').any(|p| p.is_empty() || p == ".")
    {
        path
    } else {
        default
    }
    .into()
}
fn modules_valid(v: &V, limit: usize) -> bool {
    (1..=limit).contains(&arr(v).len()) && arr(v).iter().all(|m| MODULE_RE.is_match(s(m)))
}
pub fn documented_targets(repo: &str, commit: &str, project: &str) -> V {
    let config = &documented_project(repo, commit)["lake_build"];
    if config["path"] == project && modules_valid(&config["targets"], 100) {
        config["targets"].clone()
    } else {
        json!([])
    }
}
pub fn custom_build_recipe(repo: &str, commit: &str, project: &str) -> Option<&'static V> {
    let d = &docs()[repo];
    if commit.is_empty()
        || (commit != d["commit"] && !strings(&d["additional_recipe_commits"]).any(|c| c == commit))
    {
        return None;
    }
    let recipe = &d["custom_build"];
    if recipe["path"] != project || !matches!(s(&recipe["scope"]), "full" | "partial") {
        return None;
    }
    let commands = arr(&recipe["commands"]);
    if !(1..=10).contains(&commands.len())
        || !commands.iter().all(|c| {
            (1..=100).contains(&arr(c).len())
                && arr(c)
                    .iter()
                    .all(|a| (1..=300).contains(&s(a).chars().count()))
        })
    {
        return None;
    }
    if !modules_valid(&recipe["modules"], MAX_MODULES)
        || !matches!(s(&recipe["source_root"]), "" | "lean")
    {
        return None;
    }
    let root = s(&recipe["output_root"]);
    let pattern = s(&recipe["objects"]);
    if root.is_empty() || !valid_path(root) || root.split('/').any(|p| p == ".") {
        return None;
    }
    if (pattern != root && !pattern.starts_with(&format!("{root}/")))
        || !re!(r"^[A-Za-z0-9_./*-]+$").is_match(pattern)
        || pattern.split('/').any(|p| matches!(p, "." | ".." | "**"))
        || pattern.matches('*').count() > 1
    {
        return None;
    }
    ["description", "reference"]
        .iter()
        .all(|k| !s(&recipe[*k]).is_empty())
        .then_some(recipe)
}
pub fn custom_build_requirement(repo: &str, commit: &str, path: &str) -> Option<V> {
    let note = &documented_project(repo, commit)["custom_build_requirement"];
    (note["path"] == path
        && ["description", "reference"]
            .iter()
            .all(|k| !s(&note[*k]).is_empty()))
    .then(|| json!({"description":note["description"],"reference":note["reference"]}))
}
pub fn custom_build_summary(recipe: &V, outcome: &str, verified: &V) -> V {
    let modules = arr(&recipe["modules"]);
    let verified: Vec<_> = modules
        .iter()
        .filter(|m| arr(verified).contains(m))
        .collect();
    let outcome = if !matches!(outcome, "passed" | "failed")
        || (outcome == "passed" && verified.len() != modules.len())
    {
        "incomplete"
    } else {
        outcome
    };
    json!({"scope":recipe["scope"],"outcome":outcome,"description":recipe["description"],"reference":recipe["reference"],"commands":recipe["commands"],"verified_modules":verified,"expected_modules":modules.len()})
}
pub fn documented_mappings(repo: &str, commit: &str) -> V {
    clean_mappings(&documented_project(repo, commit)["papers"])
}

/// A reviewed revision can suggest names to inspect in a later build of the
/// same project. Never carry its paper correspondence into the new receipt.
pub(crate) fn report_priority(r: &V) -> Vec<String> {
    if !r["paper_mappings"].is_null() || !COMMIT_RE.is_match(s(&r["commit"])) {
        return vec![];
    }
    let repo = s(&r["repo"]);
    let priority = &docs()[repo]["report_priority"];
    let from = s(&priority["from_revision"]);
    if !COMMIT_RE.is_match(from) || !priority["path"].is_string() || priority["path"] != r["path"] {
        return vec![];
    }
    declaration_names(&documented_mappings(repo, from))
}

pub(super) fn declaration_names(maps: &V) -> Vec<String> {
    arr(maps)
        .iter()
        .flat_map(|m| arr(&m["results"]))
        .map(|r| s(&r["declaration"]).to_string())
        .collect()
}

pub fn paper_mapping(r: &V, source: &str, pid: &str, version: &V) -> V {
    let report = &r["theorem_report"];
    let repo = s(&r["repo"]);
    let sha = s(&r["commit"]);
    let maps = if r["paper_mappings"].is_null() {
        documented_mappings(repo, sha)
    } else {
        r["paper_mappings"].clone()
    };
    let mut matches = vec![];
    for mut m in arr(&maps)
        .iter()
        .filter(|m| m["source"] == source && m["id"] == pid)
        .cloned()
    {
        m["current_version"] = json!(m["version"] == *version);
        for row in m["results"].as_array_mut().into_iter().flatten() {
            let count = arr(&report["rows"])
                .iter()
                .filter(|x| x["name"] == row["declaration"])
                .count();
            row["declaration_found"] = if report.as_object().is_none_or(|o| o.is_empty())
                || (!arr(&report["separate_modules"]).is_empty()
                    && (report["complete"] != true || count > 1))
            {
                V::Null
            } else {
                json!(count > 0)
            };
            let path = s(&row["source_path"]);
            row["source_url"] = if !path.is_empty() && COMMIT_RE.is_match(sha) {
                let line = row["source_line"]
                    .as_u64()
                    .map_or(String::new(), |n| format!("#L{n}"));
                json!(format!("https://github.com/{repo}/blob/{sha}/{path}{line}"))
            } else {
                V::Null
            };
        }
        matches.push(m)
    }
    matches.sort_by_key(|m| {
        (
            m["current_version"] != true,
            std::cmp::Reverse(m["version"].as_u64()),
        )
    });
    V::Array(matches)
}
fn input_status(raw: &str) -> &str {
    match raw {
        "assumed" | "proved" | "retired" | "derived" | "unknown" => raw,
        "proved_in_project_not_an_external_assumption" => "proved",
        "derived_from_recorded_inputs" => "derived",
        "conditional_transfer_hypothesis" | "independent_single_stage_interfaces_implemented" => {
            "assumed"
        }
        _ if raw.starts_with("retired_") => "retired",
        _ if [
            "consumed_explicit_",
            "precise_unproved_",
            "explicit_independent_",
        ]
        .iter()
        .any(|p| raw.starts_with(p)) =>
        {
            "assumed"
        }
        _ => "unknown",
    }
}
pub fn clean_external_inputs(rows: &V) -> V {
    if !rows.is_array() {
        return V::Null;
    }
    let mut result = vec![];
    for row in arr(rows).iter().take(100) {
        let select = |key: &str, alt: &str| {
            field(
                if s(&row[key]).is_empty() {
                    &row[alt]
                } else {
                    &row[key]
                },
                200,
            )
        };
        let (Some(label), Some(raw)) = (select("label", "id"), select("author_status", "status"))
        else {
            continue;
        };
        let catalogue = row["catalogue"].as_str().filter(|p| valid_path(p));
        result.push(json!({"label":label,"status":input_status(raw),"author_status":raw,"catalogue":catalogue,"declaration":field(&row["declaration"],300),"reference":field(&row["reference"],500),"note":field(&row["note"],1000)}));
    }
    V::Array(result)
}
pub fn current_external_inputs(r: &V) -> V {
    if r["external_inputs"].is_null() {
        clean_external_inputs(
            &documented_project(s(&r["repo"]), s(&r["commit"]))["external_inputs"],
        )
    } else {
        r["external_inputs"].clone()
    }
}
pub fn external_inputs(src: &Path, manifest: &V, paths: &V) -> V {
    if let Some(v) = manifest.get("external_inputs") {
        return clean_external_inputs(v);
    }
    let mut rows = vec![];
    for name in strings(paths) {
        if !matches!(
            name.rsplit('/')
                .next()
                .unwrap_or_default()
                .to_ascii_lowercase()
                .as_str(),
            "external_inputs.json" | "external-inputs.json"
        ) {
            continue;
        }
        if let Some(data) = manifest_json(&src.join(name)) {
            for mut row in arr(&data)
                .iter()
                .take(100)
                .filter(|r| r.is_object())
                .cloned()
            {
                row["catalogue"] = json!(name);
                rows.push(row)
            }
        }
    }
    if rows.is_empty() {
        V::Null
    } else {
        clean_external_inputs(&V::Array(rows))
    }
}
