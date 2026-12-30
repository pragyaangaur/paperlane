use super::*;
use chrono::Duration;
fn example_directory(path: &str) -> bool {
    path.split('/').any(|p| {
        matches!(
            p.to_ascii_lowercase().as_str(),
            "demo"
                | "demos"
                | "example"
                | "examples"
                | "sample"
                | "samples"
                | "test"
                | "tests"
                | "harness"
                | "tutorial"
                | "templates"
                | "docs"
        )
    })
}
fn roots(paths: &V) -> BTreeMap<&str, HashSet<&str>> {
    let mut groups = BTreeMap::<_, HashSet<_>>::new();
    for path in strings(paths) {
        let (dir, base) = path.rsplit_once('/').unwrap_or(("", path));
        if valid_path(dir) {
            groups.entry(dir).or_default().insert(base);
        }
    }
    groups
}
fn complete(names: &HashSet<&str>) -> bool {
    names.contains("lean-toolchain")
        && (names.contains("lakefile.lean") || names.contains("lakefile.toml"))
}
pub fn project_dir(paths: &V, hint: &str) -> Option<String> {
    let groups = roots(paths);
    let mut choices: Vec<_> = groups
        .iter()
        .filter(|(_, v)| complete(v))
        .map(|(&k, _)| k)
        .collect();
    if choices.is_empty() {
        choices.extend(
            groups
                .iter()
                .filter(|(_, v)| v.contains("lean-toolchain"))
                .map(|(&k, _)| k),
        );
    }
    if choices.is_empty() {
        choices.extend(groups.keys().copied());
    }
    if !hint.is_empty() {
        if let Some(&matching) = choices
            .iter()
            .filter(|&&d| d == hint || (!d.is_empty() && hint.starts_with(&format!("{d}/"))))
            .max_by_key(|d| d.len())
        {
            return Some(matching.into());
        }
        let fallback = choices.contains(&"");
        choices.retain(|d| d.starts_with(&format!("{hint}/")));
        if choices.is_empty() {
            return fallback.then(String::new);
        }
    }
    Some(
        choices
            .into_iter()
            .min_by_key(|&d| {
                (
                    example_directory(d),
                    if d.is_empty() {
                        0
                    } else {
                        d.split('/').count()
                    },
                    d,
                )
            })
            .unwrap_or("")
            .into(),
    )
}
fn detail(g: &V) -> V {
    let mut d = signals::github_link_details(s(&g["discovery_url"]));
    merge(&mut d, g.clone());
    d
}
fn resolve(d: &V) -> Option<String> {
    if d["revision_unresolved"] == true && s(&d["linked_revision"]).is_empty() {
        return None;
    }
    let paths = &d["lean_paths"];
    let hint = s(&d["project_hint"]);
    let root = project_dir(paths, hint)?;
    if !root.is_empty() && !(hint == root || hint.starts_with(&format!("{root}/"))) {
        let prefix = if hint.is_empty() {
            String::new()
        } else {
            format!("{hint}/")
        };
        // Directories ineligible for a build are still evidence of ambiguity.
        let listed: HashSet<_> = strings(paths).collect();
        if listed.iter().any(|path| {
            let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
            name == "lean-toolchain"
                && dir.starts_with(&prefix)
                && dir != root
                && !dir.starts_with(&format!("{root}/"))
                && !example_directory(dir)
                && ["lakefile.toml", "lakefile.lean"]
                    .iter()
                    .any(|file| listed.contains(format!("{dir}/{file}").as_str()))
        }) {
            return None;
        }
    }
    Some(root)
}
pub fn linked_project(check: &V) -> Option<String> {
    resolve(&detail(check))
}
pub fn linked_result<'a>(check: &V, results: &'a V) -> Option<&'a V> {
    let key = check.get("project_key").unwrap_or(&check["repo"]);
    let r = results.get(key.as_str()?)?;
    let d = detail(check);
    let sha = s(&d["linked_revision"]);
    if !sha.is_empty()
        && r["commit"] != sha
        && !(r["status"] == "error" && r["requested_commit"] == sha)
    {
        return None;
    }
    let path = resolve(&d)?;
    if !s(&d["project_hint"]).is_empty() && path != s(&r["path"]) {
        return None;
    }
    Some(r)
}
fn identity(source: &str, p: &V) -> (String, String, u64) {
    (
        p["source"]
            .as_str()
            .unwrap_or(if source == "hexagon" {
                "hexagon"
            } else {
                "arxiv"
            })
            .into(),
        s(&p["id"]).into(),
        p["version"].as_u64().unwrap_or(1),
    )
}
/// Reconcile raw announcements and explicit revision pins before planning or reporting.
pub fn canonicalize(days: &mut V, results: &V) {
    let mut canonical: HashMap<_, _> = results
        .as_object()
        .into_iter()
        .flat_map(|r| r.keys())
        .map(|key| (key.to_lowercase(), key.clone()))
        .collect();
    let mut excluded = HashMap::<_, HashSet<String>>::new();
    let mut explicit = HashMap::<_, HashMap<_, V>>::new();
    for day in arr(days) {
        for p in arr(&day["papers"]) {
            let id = identity(s(&day["source"]), p);
            excluded
                .entry(id.clone())
                .or_default()
                .extend(strings(&p["signals"]["excluded_github"]).map(str::to_string));
            for g in arr(&p["signals"]["github"]) {
                let sha = s(&g["linked_revision"]);
                if g["lean"] == true && COMMIT_RE.is_match(sha) {
                    explicit
                        .entry((id.clone(), s(&g["repo"]).to_lowercase()))
                        .or_default()
                        .insert((sha.to_owned(), linked_project(g)), g.clone());
                }
            }
        }
    }
    for day in days.as_array_mut().into_iter().flatten() {
        let source = s(&day["source"]).to_string();
        for p in day["papers"].as_array_mut().into_iter().flatten() {
            if p["signals"].get("github").is_none() {
                continue;
            }
            let id = identity(&source, p);
            let mut checks = json!({});
            for raw in arr(&p["signals"]["github"]) {
                let lower = s(&raw["repo"]).to_lowercase();
                let mut g = raw;
                if let Some(pins) = explicit
                    .get(&(id.clone(), lower.clone()))
                    .filter(|pins| pins.len() == 1)
                {
                    let resolved = pins.values().next().unwrap();
                    let url = s(&g["discovery_url"]);
                    let bare = s(&g["linked_revision"]).is_empty()
                        && s(&g["project_hint"]).is_empty()
                        && g["revision_unresolved"] != true
                        && s(&signals::github_link_details(url)["project_hint"]).is_empty();
                    let same = g["revision_unresolved"] == true
                        && !url.is_empty()
                        && url == resolved["discovery_url"];
                    if bare || same {
                        g = resolved;
                    }
                }
                if signals::unrelated(p, s(&g["repo"]), &id.0)
                    || (excluded[&id].contains(&lower) && g["discovery"] == "paper source or PDF")
                {
                    continue;
                }
                let repo = canonical
                    .entry(lower)
                    .or_insert_with(|| s(&g["repo"]).to_string())
                    .as_str();
                if checks[repo].is_null() || (g["lean"] == true && checks[repo]["lean"] != true) {
                    checks[repo] = g.clone();
                    checks[repo]["repo"] = json!(repo);
                }
            }
            let V::Object(checks) = checks else {
                unreachable!()
            };
            p["signals"]["lean_repo"] = json!(checks.values().any(|c| c["lean"] == true));
            p["signals"]["github"] = V::Array(checks.into_iter().map(|(_, v)| v).collect());
        }
    }
}
pub fn annotate(days: &mut V, results: &V) {
    for day in days.as_array_mut().into_iter().flatten() {
        for p in day["papers"].as_array_mut().into_iter().flatten() {
            if let Some(links) = p
                .get_mut("signals")
                .and_then(|x| x.get_mut("github"))
                .and_then(V::as_array_mut)
            {
                for g in links {
                    if let Some(result) = linked_result(g, results).filter(|_| g["lean"] == true) {
                        g["build"] = result.clone();
                    } else if let Some(obj) = g.as_object_mut() {
                        obj.shift_remove("build");
                    }
                }
            }
        }
    }
}
pub fn build_of(p: &V) -> Option<&V> {
    arr(&p["signals"]["github"])
        .iter()
        .filter_map(|g| g.get("build"))
        .filter(|b| b.is_object())
        .min_by_key(|b| {
            STATUSES
                .iter()
                .position(|x| *x == b["status"])
                .unwrap_or(usize::MAX)
        })
}
fn age(r: &V, when: DateTime<Utc>) -> Duration {
    s(&r["checked_at"])
        .parse::<DateTime<Utc>>()
        .map_or(Duration::zero(), |date| when - date)
}
pub fn plan(days: &V, results: &V, limit: usize) -> Vec<V> {
    plan_at(days, results, now(), &[], limit)
}
pub fn plan_at(
    days: &V,
    results: &V,
    when: DateTime<Utc>,
    force: &[String],
    limit: usize,
) -> Vec<V> {
    let mut jobs = vec![];
    let mut seen = HashSet::new();
    for day in arr(days) {
        for p in arr(&day["papers"]) {
            for g in arr(&p["signals"]["github"]) {
                if jobs.len() >= limit {
                    return jobs;
                }
                let repo = s(&g["repo"]);
                if g["lean"] != true || seen.contains(repo) {
                    continue;
                }
                let Some(path) = linked_project(g) else {
                    continue;
                };
                let old = &results[repo];
                let moved = !arr(&g["lean_paths"]).is_empty()
                    && example_directory(s(&old["path"]))
                    && !example_directory(&path);
                let custom = &old["custom_build"];
                let scoped = old["custom_build_requirement"].is_object()
                    || (custom["scope"] == "partial" && custom["outcome"] == "passed");
                let empty = !s(&old["commit"]).is_empty()
                    && s(&old["path"]) == path
                    && [
                        "no Lean source files",
                        "lake build did not compile any project Lean modules",
                    ]
                    .iter()
                    .any(|prefix| s(&old["detail"]).starts_with(prefix));
                let retry = old["status"] == "error"
                    && !scoped
                    && !empty
                    && old["tries"].as_u64().unwrap_or(1) < 3;
                let due = old.is_null()
                    || force.iter().any(|r| r == repo)
                    || moved
                    || retry
                    || (old["status"] == "error"
                        && s(&old["commit"]).is_empty()
                        && age(old, when) >= Duration::days(30))
                    || (p["signals"]["new_version"] == true
                        && s(&day["date"]) > s(&old["checked_at"]).get(..10).unwrap_or_default()
                        && age(old, when) > Duration::days(7));
                if !due {
                    continue;
                }
                let mut job = json!({"repo":repo,"path":path});
                let url = signals::github_link_details(s(&g["discovery_url"]));
                let mut sha = s(&g["linked_revision"]);
                if sha.is_empty() {
                    sha = s(&url["linked_revision"]);
                }
                if retry && sha.is_empty() && !s(&old["requested_commit"]).is_empty() {
                    sha = s(&old["requested_commit"]);
                    job["path"] = json!(s(&old["path"]));
                }
                if COMMIT_RE.is_match(sha) {
                    job["revision"] = json!(sha)
                }
                seen.insert(repo);
                jobs.push(job);
            }
        }
    }
    jobs
}
fn due(r: &V, when: DateTime<Utc>) -> bool {
    !s(&r["commit"]).is_empty()
        && age(r, when)
            >= Duration::days(if matches!(s(&r["status"]), "timeout" | "error") {
                7
            } else {
                1
            })
}
pub fn head_candidates(results: &V, skip: &[String]) -> Vec<String> {
    head_candidates_at(results, now(), skip, 200)
}
pub fn head_candidates_at(
    results: &V,
    when: DateTime<Utc>,
    skip: &[String],
    limit: usize,
) -> Vec<String> {
    if limit == 0 {
        return vec![];
    }
    let mut repos: Vec<_> = results
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(repo, r)| !skip.contains(repo) && due(r, when))
        .map(|(repo, _)| repo.clone())
        .collect();
    repos.sort_by_key(|s| s.to_lowercase());
    if repos.len() <= limit {
        return repos;
    }
    let group =
        (when.num_days_from_ce() as usize + when.hour() as usize) % repos.len().div_ceil(limit);
    repos.into_iter().skip(group * limit).take(limit).collect()
}
pub fn heads(repos: &[String], token: Option<&str>) -> V {
    let mut out = json!({});
    let Ok(client) = reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(30))
        .user_agent(crate::USER_AGENT)
        .build()
    else {
        return out;
    };
    let mut repos = repos.to_vec();
    repos.sort();
    for repo in repos {
        if !valid_repo(&repo) {
            continue;
        }
        let mut request = client
            .get(format!("https://api.github.com/repos/{repo}/commits/HEAD"))
            .header("Accept", "application/vnd.github.sha");
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        let response = request.send();
        if let Ok(res) = &response {
            if res.status() == 429
                || (res.status() == 403
                    && res
                        .headers()
                        .get("X-RateLimit-Remaining")
                        .is_some_and(|s| s == "0"))
            {
                eprintln!("GitHub API rate limit reached");
                break;
            }
        }
        match response.and_then(|r| r.error_for_status()?.text()) {
            Ok(body) if COMMIT_RE.is_match(body.trim()) => out[repo] = json!(body.trim()),
            Err(e) => eprintln!("could not read newest commit of {repo}: {e}"),
            _ => (),
        }
    }
    out
}
pub fn refresh_layouts(jobs: &mut [V], results: &V, heads: &V, token: Option<&str>) -> Result<()> {
    let mut cache = json!({});
    for job in jobs {
        let repo = s(&job["repo"]);
        let old = &results[repo];
        let sha = heads[repo].as_str();
        if !job["revision"].is_null() || (!old["requested_commit"].is_null() && sha.is_none()) {
            continue;
        }
        let missing =
            old["status"] == "error" && s(&old["detail"]).starts_with("no lean-toolchain");
        if !missing && (sha.is_none() || sha == old["commit"].as_str()) {
            continue;
        }
        let tree = signals::lean_check(repo, &mut cache, token, sha, None);
        if tree["lean"] != true || tree["incomplete_tree"] == true {
            continue;
        }
        let dirs = roots(&tree["lean_paths"]);
        let roots: Vec<_> = dirs
            .iter()
            .filter(|(_, names)| complete(names))
            .map(|(&k, _)| k)
            .collect();
        let [root] = roots[..] else { continue };
        let path = s(&job["path"]);
        if root == path
            || root.len() > 200
            || root.split('/').any(|p| p == ".")
            || example_directory(root)
        {
            continue;
        }
        if !root.is_empty()
            && !path.is_empty()
            && !root.ends_with(&format!("/{path}"))
            && !path.ends_with(&format!("/{root}"))
        {
            continue;
        }
        job["path"] = json!(root);
        if let Some(sha) = sha {
            job["revision"] = json!(sha);
        }
    }
    Ok(())
}
pub fn plan_updates(results: &V, head: &V) -> Vec<V> {
    let when = now();
    let mut jobs: Vec<_> = results
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(repo, r)| {
            !head[repo.as_str()].is_null() && head[repo.as_str()] != r["commit"] && due(r, when)
        })
        .collect();
    jobs.sort_by_key(|(_, r)| std::cmp::Reverse(age(r, when)));
    jobs.into_iter()
        .take(6)
        .map(|(repo, r)| json!({"repo":repo,"path":s(&r["path"])}))
        .collect()
}
pub fn plan_hexagon(days: &V, results: &V, skip: &[String], limit: usize) -> Vec<V> {
    if limit == 0 {
        return vec![];
    }
    let mut jobs = plan(days, results, usize::MAX);
    jobs.retain(|j| !skip.iter().any(|r| j["repo"] == *r));
    let n = (limit - limit / 4).min(jobs.len());
    let mut older: Vec<_> = jobs[n..].iter().rev().take(limit / 4).cloned().collect();
    if limit < 5 || jobs.len() <= limit {
        jobs.truncate(n);
        jobs.append(&mut older);
        return jobs;
    }
    let mut papers = HashMap::<_, HashSet<_>>::new();
    let mut targets = HashMap::<_, HashSet<_>>::new();
    for d in arr(days) {
        for p in arr(&d["papers"]) {
            for g in arr(&p["signals"]["github"]) {
                let repo = s(&g["repo"]);
                if results.get(repo).is_none() && g["lean"] == true {
                    papers.entry(repo).or_default().insert(p["id"].to_string());
                    targets
                        .entry(repo)
                        .or_default()
                        .insert((linked_project(g), s(&g["linked_revision"])));
                }
            }
        }
    }
    let mut keep = jobs.drain(..n - limit / 5).collect::<Vec<_>>();
    jobs.truncate(jobs.len() - older.len());
    jobs.sort_by_key(|j| {
        let repo = s(&j["repo"]);
        let count = papers.get(repo).map_or(0, HashSet::len);
        std::cmp::Reverse(
            if targets.get(repo).is_some_and(|t| t.len() == 1) && count > 1 {
                count
            } else {
                0
            },
        )
    });
    keep.extend(jobs.into_iter().take(limit / 5));
    keep.append(&mut older);
    keep
}
pub fn plan_evidence(results: &V, skip: &[String]) -> Vec<V> {
    let mut old: Vec<_> = results
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(repo, r)| {
            let report = &r["theorem_report"];
            !skip.contains(repo)
                && matches!(s(&r["status"]), "builds" | "sorry")
                && (r.get("theorem_report").is_none()
                    || r.get("external_inputs").is_none()
                    || (!arr(&report["rows"]).is_empty()
                        && report["expanded_types_collected"] != true))
        })
        .map(|(_, r)| r)
        .collect();
    old.sort_by_key(|r| {
        (
            arr(&current_assumptions(&r["assumptions"])).is_empty()
                && arr(&current_axiom_files(r)).is_empty(),
            s(&r["checked_at"]),
            s(&r["repo"]),
        )
    });
    old.into_iter()
        .take(2)
        .map(|r| job_for(r, s(&r["repo"]), s(&r["path"])))
        .collect()
}
fn job_for(r: &V, repo: &str, path: &str) -> V {
    let mut job = json!({"repo":repo,"path":path});
    if !s(&r["requested_commit"]).is_empty() {
        job["revision"] = r["requested_commit"].clone();
    }
    job
}
pub fn long_retry_due(job: &V, r: &V) -> bool {
    r["status"] == "timeout"
        && r["long_tried"] != true
        && r["minutes"].as_u64().unwrap_or(90) < 300
        && (s(&r["path"]).is_empty() || r["path"] == job["path"])
        && r["requested_commit"] == job["revision"]
}
pub fn plan_long(days: &V, results: &V) -> Vec<V> {
    let mut paths = HashMap::new();
    for d in arr(days) {
        for p in arr(&d["papers"]) {
            for g in arr(&p["signals"]["github"]) {
                if g["lean"] == true {
                    paths
                        .entry(s(&g["repo"]))
                        .or_insert_with(|| project_dir(&g["lean_paths"], "").unwrap_or_default());
                }
            }
        }
    }
    let when = now();
    let mut repos: Vec<_> = results
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(_, r)| {
            r["status"] == "timeout"
                && r["minutes"].as_u64().unwrap_or(90) < 300
                && r["long_tried"] != true
                && age(r, when) <= Duration::days(2)
        })
        .collect();
    repos.sort_by_key(|(repo, _)| *repo);
    repos
        .into_iter()
        .take(MAX_PER_RUN)
        .map(|(repo, r)| {
            let path = s(&r["path"]);
            let path = if path.is_empty() {
                paths.get(repo.as_str()).map_or("", String::as_str)
            } else {
                path
            };
            job_for(r, repo, path)
        })
        .collect()
}
