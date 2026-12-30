//! Public catalogue requests and temporary, browser-specific one-off checks.
use crate::{
    artifacts, arxiv, command, discovery, fields, hexagon, leancheck as lc, list, pretty,
    read_json, replace, s, set_output, signals,
};
use anyhow::{Context, Result, bail, ensure};
use regex::Regex;
use serde_json::{Value as V, json};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};
const STORE: &str = "data/paper-requests.json";
const BAD: &str = "Enter an arXiv or Hexagon paper link.";
const LIMIT: usize = 6;
fn now() -> String {
    lc::iso(lc::now())
}
pub fn parse_ref(value: &str) -> Result<(String, String)> {
    let v = value.trim();
    ensure!(v.chars().count() <= 250, "{BAD}");
    let (source, id) = if let Some((scheme, rest)) = v.split_once("://") {
        ensure!(
            matches!(scheme.to_ascii_lowercase().as_str(), "https" | "http"),
            "{BAD}"
        );
        let (host, path) = rest.split_once('/').context(BAD)?;
        let src = match host.to_ascii_lowercase().as_str() {
            "arxiv.org" | "www.arxiv.org" | "export.arxiv.org" => "arxiv",
            "hexagonmath.org" | "www.hexagonmath.org" => "hexagon",
            _ => bail!("{BAD}"),
        };
        let path = percent_encoding::percent_decode_str(path.split(['?', '#']).next().unwrap())
            .decode_utf8()?;
        let path = path.strip_suffix('/').unwrap_or(&path);
        let id = match path.split_once('/') {
            Some(("abs" | "pdf" | "src" | "html", id)) => id.strip_suffix(".pdf").unwrap_or(id),
            None if src == "hexagon" => path,
            _ => bail!("{BAD}"),
        };
        (src.to_string(), id.to_string())
    } else {
        let (src, id) = v.split_once(':').unwrap_or(("arxiv", v));
        (src.to_lowercase(), id.to_string())
    };
    ensure!(
        match source.as_str() {
            "arxiv" => arxiv::ID_RE.captures(&id).is_some_and(|c| c
                .get(2)
                .is_none_or(|n| n.as_str().chars().any(|c| c != '0'))),
            "hexagon" => hexagon::VERSIONED_RE.is_match(&id),
            _ => false,
        },
        "{BAD}"
    );
    Ok((source, id))
}
fn ref_key(v: &str) -> Result<String> {
    let (src, id) = parse_ref(v)?;
    Ok(format!("{src}:{id}"))
}
fn paper_url(v: &str) -> Result<String> {
    let (src, id) = parse_ref(v)?;
    let domain = if src == "arxiv" {
        "arxiv.org"
    } else {
        "hexagonmath.org"
    };
    Ok(format!("https://{domain}/abs/{id}"))
}
pub fn check_url(v: &str, request: Option<&str>) -> Result<String> {
    let mut url = url::Url::parse("https://pragyaangaur.dev/paperlane/check.html")?;
    url.query_pairs_mut().append_pair("paper", &ref_key(v)?);
    if let Some(id) = request.filter(|s| !s.is_empty()) {
        url.query_pairs_mut().append_pair("request", id);
    }
    Ok(url.into())
}
pub fn load(path: &Path) -> Result<V> {
    if path.try_exists()? {
        read_json(path)
    } else {
        Ok(json!({"schema":1,"requests":{}}))
    }
}
fn save(data: &V, path: &Path) -> Result<()> {
    fs::create_dir_all(path.parent().unwrap())?;
    replace(path, pretty(data)?.as_bytes())
}
pub fn days(data: &V) -> V {
    let mut latest = json!({});
    for (_, r) in fields(&data["requests"]) {
        if !r["paper"].is_object() {
            continue;
        }
        let key = discovery::key(&r["paper"]);
        if s(&r["started_at"]) >= s(&latest[&key]["started_at"]) {
            latest[key] = r.clone()
        }
    }
    V::Array(fields(&latest).map(|(_,r)|json!({"date":s(&r["started_at"]).chars().take(10).collect::<String>(),"source":r["paper"]["source"],"papers":[r["paper"]]})).collect())
}
fn terminal(r: &V) -> bool {
    matches!(
        s(&r["state"]),
        "complete" | "lookup-error" | "no-code" | "incomplete"
    )
}
fn select_issue(mut issues: Vec<V>, data: &V, today: &str) -> Option<V> {
    let accepted = fields(&data["requests"])
        .map(|(_, r)| r)
        .filter(|r| r["issue"].is_number() && s(&r["started_at"]).starts_with(today))
        .collect::<Vec<_>>();
    if accepted.len() >= 12 {
        return None;
    }
    issues.sort_by(|a, b| {
        s(&a["created_at"])
            .cmp(s(&b["created_at"]))
            .then(a["number"].as_u64().cmp(&b["number"].as_u64()))
    });
    for i in issues {
        let actor = &i["user"];
        if !i["pull_request"].is_null()
            || i["state"] != "open"
            || actor["type"] == "Bot"
            || s(&actor["login"]).is_empty()
        {
            continue;
        }
        let Some(title) = s(&i["title"]).strip_prefix("Check paper: ") else {
            continue;
        };
        let Ok(key) = ref_key(title) else { continue };
        let Some(n) = i["number"].as_u64().filter(|n| *n > 0) else {
            continue;
        };
        let id = format!("issue-{n}");
        let old = &data["requests"][&id];
        if terminal(old)
            || old.is_null()
                && accepted
                    .iter()
                    .filter(|r| r["actor"] == actor["login"])
                    .count()
                    >= 3
        {
            continue;
        }
        let tries = old["attempts"].as_u64().unwrap_or(0);
        let mut req = json!({"id":id,"paper_ref":key,"issue":n,"actor":actor["login"],"attempts":tries.saturating_add(1)});
        if tries >= 2 {
            req["attempts"] = json!(tries);
            req["exhausted"] = json!(true)
        }
        return Some(req);
    }
    None
}
fn cached(source: &str, ident: &str, catalogue: &V, stored: &V) -> Result<Option<V>> {
    let (pid, version) = ident
        .rsplit_once('v')
        .filter(|(_, v)| v.bytes().all(|b| b.is_ascii_digit()))
        .map(|(p, v)| v.parse::<u64>().map(|n| (p, Some(n))))
        .transpose()?
        .unwrap_or((ident, None));
    let mut best = V::Null;
    let mut consider = |p: &V| {
        let ver = p["version"].as_u64().unwrap_or(1);
        if p["source"].as_str().unwrap_or("arxiv") == source
            && p["id"] == pid
            && version.is_none_or(|v| v == ver)
            && (best.is_null() || ver > best["version"].as_u64().unwrap_or(1))
        {
            best = p.clone()
        }
    };
    for (_, entry) in fields(&catalogue["papers"]) {
        consider(&entry["paper"])
    }
    for day in list(&days(stored)) {
        for p in list(&day["papers"]) {
            consider(p)
        }
    }
    if source == "arxiv" {
        for day in list(&crate::load_days(Path::new("data/days"))?) {
            for p in list(&day["papers"]) {
                consider(p)
            }
        }
    } else {
        for p in list(&hexagon::load(Path::new("data/hexagon.json"))?["papers"]) {
            consider(p)
        }
    }
    if best.is_null() {
        return Ok(None);
    }
    best["source"] = json!(source);
    best["signals"] = signals::compute(&best, &mut json!({}), false, None, None)?;
    Ok(Some(best))
}
fn state(req: &mut V, status: &str, msg: &str) {
    req["state"] = json!(status);
    req["message"] = json!(msg);
}
fn prepare(mut req: V, web: bool) -> Result<V> {
    req["started_at"] = json!(now());
    req["state"] = json!("checking");
    req["projects"] = json!([]);
    req["archives"] = json!([]);
    if req["exhausted"] == true {
        state(
            &mut req,
            "lookup-error",
            "The earlier check could not finish. Please request a new check.",
        );
        return Ok(req);
    }
    let (source, ident) = parse_ref(s(&req["paper_ref"]))?;
    let catalogue = discovery::load(Path::new("data/discovery.json"))?;
    let stored = load(Path::new(STORE))?;
    let mut paper = match discovery::fetch_version(&source, &ident) {
        Ok(p) => p,
        Err(err) => {
            eprintln!("Paper lookup did not finish: {err}");
            if let Some(p) = cached(&source, &ident, &catalogue, &stored)? {
                p
            } else {
                state(
                    &mut req,
                    "lookup-error",
                    "We could not open this paper. Check the link and try again.",
                );
                return Ok(req);
            }
        }
    };
    let key = discovery::key(&paper);
    req["resolved_ref"] = json!(key);
    if web
        && !s(&paper["title"]).trim().is_empty()
        && post_web(
            &req,
            "metadata",
            json!({"title":s(&paper["title"]).chars().take(1200).collect::<String>()}),
        )
        .is_err()
    {
        eprintln!("The live paper title could not be delivered; continuing the check.")
    }
    let mut old = &catalogue["papers"][&key]["paper"];
    if old.is_null() {
        old = fields(&stored["requests"])
            .rev()
            .find(|(_, r)| r["resolved_ref"] == key && r["paper"].is_object())
            .map_or(&V::Null, |(_, r)| &r["paper"])
    }
    let original = signals::preferred_repo_links(&paper["signals"]["code_links"])
        .keys()
        .map(|k| k.to_lowercase())
        .collect::<HashSet<_>>();
    let mut links = list(&paper["signals"]["code_links"]).to_vec();
    let mut previous = HashMap::new();
    for g in list(&old["signals"]["github"])
        .iter()
        .filter(|g| g["lean"] == true)
    {
        let repo = s(&g["repo"]);
        previous.insert(repo.to_lowercase(), g);
        if g["discovery"] != "paper source or PDF" {
            let url = if s(&g["discovery_url"]).is_empty() {
                json!(format!("https://github.com/{repo}"))
            } else {
                g["discovery_url"].clone()
            };
            if !links.contains(&url) {
                links.push(url)
            }
        }
    }
    paper["signals"]["code_links"] = V::Array(links);
    let mut entry = json!({"paper":paper});
    if source == "hexagon" {
        entry["detail_checked_at"] = json!(now())
    }
    let mut warning = vec![];
    let mut canonical = V::Object(
        fields(&read_json(Path::new("data/lean.json"))?)
            .map(|(repo, _)| (repo.to_lowercase(), json!(repo)))
            .collect(),
    );
    let result = discovery::discover_one(
        &mut entry,
        &mut json!({}),
        &mut canonical,
        env::var("GITHUB_TOKEN").ok().as_deref(),
        true,
    );
    if !entry["search_warning"].is_null() {
        warning.push("GitHub search was unavailable.")
    }
    if result.is_err() {
        warning.push("Part of the discovery step was unavailable.")
    }
    let mut paper = entry["paper"].take();
    if entry["source_scanned"] != true {
        warning.push("The paper source or PDF could not be inspected.")
    } else {
        let found = list(&paper["signals"]["github"])
            .iter()
            .map(|g| s(&g["repo"]).to_lowercase())
            .collect::<HashSet<_>>();
        let rejected = previous
            .iter()
            .filter(|(r, g)| g["discovery"] == "paper source or PDF" && !found.contains(*r))
            .map(|(r, _)| r.clone())
            .chain(
                list(&old["signals"]["excluded_github"])
                    .iter()
                    .map(|x| s(x).to_string()),
            )
            .collect::<BTreeSet<_>>();
        if !rejected.is_empty() {
            paper["signals"]["excluded_github"] = json!(
                rejected
                    .iter()
                    .filter(|r| !found.contains(*r))
                    .collect::<Vec<_>>()
            )
        }
    }
    for g in paper["signals"]["github"]
        .as_array_mut()
        .into_iter()
        .flatten()
    {
        let repo = s(&g["repo"]).to_lowercase();
        if let Some(p) = previous.get(&repo)
            && !original.contains(&repo)
            && g["discovery"] == "paper metadata"
        {
            g["discovery"] = p
                .get("discovery")
                .cloned()
                .unwrap_or(json!("previous paper check"))
        }
    }
    let checks = list(&paper["signals"]["github"]);
    if checks
        .iter()
        .any(|g| g["status"] == "error" || g["lean"].is_null())
    {
        warning.push("Some repositories could not be inspected.")
    }
    if checks
        .iter()
        .any(|g| g["lean"] == true && lc::linked_project(g).is_none())
    {
        warning.push("A cited GitHub revision or project directory could not be verified.")
    }
    let mut jobs = lc::plan(
        &json!([{"date":&s(&req["started_at"])[..10],"papers":[paper]}]),
        &json!({}),
        usize::MAX,
    );
    let artifact = &paper["source_artifact"];
    if let Some(path) = artifacts::project_path(artifact) {
        req["archives"] = json!([{"id":artifacts::paper_id(&paper),"path":path}])
    }
    if jobs.len() > LIMIT {
        jobs.truncate(LIMIT);
        warning.push("More projects were found and will be checked by the daily queue.")
    }
    if jobs.is_empty() && list(&req["archives"]).is_empty() {
        if !warning.is_empty() {
            state(
                &mut req,
                "incomplete",
                "We could not finish looking for Lean code. You can try again.",
            )
        } else if !artifact.is_null() {
            state(
                &mut req,
                "no-code",
                "We found Lean files, but no buildable project in the source archive.",
            )
        } else {
            state(
                &mut req,
                "no-code",
                "We looked for public Lean code and could not find a buildable project.",
            )
        }
    }
    req["projects"] = V::Array(jobs);
    req["paper"] = paper;
    req["warnings"] = json!(warning);
    Ok(req)
}
fn start(req: &V, path: &Path) -> Result<()> {
    let mut data = load(path)?;
    let id = s(&req["id"]);
    let old = &data["requests"][id];
    if old["run"] != req["run"] || !terminal(old) {
        data["requests"][id] = req.clone();
        save(&data, path)?
    }
    Ok(())
}
fn publish(mut req: V, repos: &Path, archives: &Path, root: &Path, private: bool) -> Result<V> {
    let index = root.join("lean.json");
    let archive = root.join("source-builds.json");
    let store = root.join("paper-requests.json");
    let run = req["run"].as_str();
    if !list(&req["projects"]).is_empty() {
        lc::record(
            repos,
            &index,
            run,
            Some(&req["projects"]),
            false,
            Some(&root.join("lean-history.json")),
        )?;
    }
    if !list(&req["archives"]).is_empty() {
        artifacts::record(archives, &archive, &req["archives"], run)?;
    }
    let mut observations = vec![];
    for (kind, path) in [("projects", index), ("archives", archive)] {
        if list(&req[kind]).is_empty() {
            continue;
        }
        let results = lc::load(&path)?;
        for job in list(&req[kind]) {
            let repo = kind == "projects";
            let id = s(&job[if repo { "repo" } else { "id" }]);
            let r = if repo {
                results.get(id)
            } else {
                list(&results[id]).last()
            }
            .context("Missing recorded result")?;
            let name = if repo {
                id.into()
            } else {
                format!("{} source files", artifacts::source_name(id))
            };
            let mut row = json!({"name":name,"status":r["status"],"label":lc::label(r,false),"detail":r["detail"]});
            if !private {
                let (report, receipt) = if repo {
                    (
                        format!("lean/{id}.html"),
                        lc::evidence_record(id, r, false).0,
                    )
                } else {
                    (artifacts::report_path(id), artifacts::receipt(id, r).0)
                };
                row["badge"] = json!(report.trim_end_matches(".html").to_string() + ".svg");
                row["report"] = json!(report);
                row["receipt"] = json!(receipt);
            } else {
                for k in [
                    "checked_at",
                    "toolchain",
                    "sorries",
                    "theorems",
                    "build_errors",
                ] {
                    row[k] = r[k].clone()
                }
                if repo {
                    let mut url = format!("https://github.com/{id}");
                    if let Some(rev) = r["commit"].as_str().or(job["revision"].as_str()) {
                        url += &format!("/tree/{rev}");
                        if !s(&job["path"]).is_empty() {
                            url.push('/');
                            url += &crate::quote_path(s(&job["path"]))
                        }
                    }
                    row["code_url"] = json!(url);
                    row["project_path"] = job["path"].clone();
                    for k in ["commit", "custom_build", "build_targets"] {
                        row[k] = r[k].clone()
                    }
                } else {
                    row["code_url"] = r["source_url"].clone();
                    row["sha256"] = r["archive_sha256"].clone()
                }
            }
            observations.push(row)
        }
    }
    if !observations.is_empty() {
        state(&mut req, "complete", "Your checks are finished.")
    }
    req["finished_at"] = json!(now());
    if private {
        let mut out = pick(
            &req,
            &["id", "paper_ref", "state", "message", "finished_at", "run"],
        );
        out["warnings"] = req.get("warnings").cloned().unwrap_or(json!([]));
        out["title"] = req["paper"]["title"].clone();
        out["paper_url"] = url_for(&req)?;
        out["observations"] = V::Array(observations);
        return Ok(out);
    }
    if !observations.is_empty() {
        req["observations"] = V::Array(observations)
    }
    let mut data = load(&store)?;
    data["requests"][s(&req["id"])] = req.clone();
    save(&data, &store)?;
    Ok(req)
}
fn pick(v: &V, keys: &[&str]) -> V {
    V::Object(
        keys.iter()
            .filter_map(|k| v.get(*k).map(|x| (k.to_string(), x.clone())))
            .collect(),
    )
}
fn url_for(req: &V) -> Result<V> {
    let url = &req["paper"]["links"]["abs"];
    Ok(if s(url).is_empty() {
        json!(paper_url(s(&req["paper_ref"]))?)
    } else {
        url.clone()
    })
}
pub fn public_data(data: &V) -> V {
    let mut records = json!({});
    let mut latest = json!({});
    let mut rows = fields(&data["requests"])
        .map(|(_, v)| v)
        .collect::<Vec<_>>();
    rows.sort_by_key(|r| s(&r["started_at"]));
    for r in rows {
        let mut row = pick(
            r,
            &[
                "id",
                "paper_ref",
                "resolved_ref",
                "state",
                "started_at",
                "finished_at",
                "message",
                "warnings",
                "observations",
                "run",
                "issue",
            ],
        );
        row["title"] = r["paper"]["title"].clone();
        row["paper_url"] = url_for(r).unwrap_or_default();
        row["project_count"] = json!(list(&r["projects"]).len() + list(&r["archives"]).len());
        records[s(&r["id"])] = row;
        for k in ["paper_ref", "resolved_ref"] {
            if let Some(id) = r[k].as_str() {
                latest[id] = r["id"].clone()
            }
        }
    }
    json!({"latest":latest,"requests":records})
}
fn web_request(input: &str) -> Result<V> {
    let v: V = serde_json::from_str(input)?;
    let id = s(&v["id"]);
    let claim = s(&v["claim"]);
    let valid = Regex::new("^[0-9a-f-]{36}$")?;
    ensure!(
        valid.is_match(id) && valid.is_match(claim),
        "Invalid one-off check ticket"
    );
    Ok(
        json!({"id":format!("web-{id}"),"ticket":id,"claim":claim,"paper_ref":ref_key(s(&v["paper_ref"]))?,"attempts":v.get("attempts").cloned().unwrap_or(json!(1))}),
    )
}
fn post_web(req: &V, action: &str, mut body: V) -> Result<()> {
    let endpoint = env::var("PAPERLANE_REQUEST_API")?;
    let secret = env::var("PAPERLANE_REQUEST_WORKER_SECRET")?;
    ensure!(
        endpoint.starts_with("https://") && !secret.is_empty(),
        "One-off request service is not configured"
    );
    body["id"] = req["ticket"].clone();
    body["claim"] = req["claim"].clone();
    let result: V = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .build()?
        .post(format!(
            "{}/api/worker/{action}",
            endpoint.trim_end_matches('/')
        ))
        .bearer_auth(secret)
        .json(&body)
        .send()?
        .error_for_status()?
        .json()?;
    ensure!(result["ok"] == true, "Could not update the one-off check");
    Ok(())
}
#[derive(clap::Subcommand)]
pub enum Request {
    Plan {
        #[arg(long, default_value = "")]
        paper: String,
        #[arg(long, default_value = "")]
        web_request: String,
        #[arg(long,default_value="public",value_parser=["public","one-off"])]
        mode: String,
        #[arg(long, default_value = "request-plan.json")]
        out: PathBuf,
        #[arg(long)]
        repository: String,
        #[arg(long)]
        run_id: String,
        #[arg(long)]
        run_url: String,
    },
    Start {
        #[arg(long)]
        plan: PathBuf,
    },
    Publish {
        #[arg(long)]
        plan: PathBuf,
        #[arg(long)]
        repo_results: PathBuf,
        #[arg(long)]
        archive_results: PathBuf,
    },
    OneOff {
        #[arg(long)]
        plan: PathBuf,
        #[arg(long)]
        repo_results: PathBuf,
        #[arg(long)]
        archive_results: PathBuf,
        #[arg(long, default_value = "check-result.json")]
        out: PathBuf,
    },
    FinishWeb {
        #[arg(long)]
        plan: PathBuf,
        #[arg(long)]
        result: PathBuf,
    },
    Notify {
        #[arg(long)]
        plan: PathBuf,
    },
}
pub fn run(action: Request) -> Result<()> {
    let store = Path::new(STORE);
    match action {
        Request::Plan {
            paper,
            web_request: payload,
            mode,
            out,
            repository,
            run_id,
            run_url,
        } => {
            let web = !payload.is_empty();
            let selected = if web {
                Some(web_request(&payload)?)
            } else if !paper.is_empty() {
                Some(
                    json!({"id":format!("manual-{run_id}"),"paper_ref":ref_key(&paper)?,"attempts":1}),
                )
            } else {
                ensure!(lc::valid_repo(&repository), "Invalid repository");
                let output=command(Command::new("gh").args(["api","--paginate","--slurp",&format!("repos/{repository}/issues?state=open&sort=created&direction=asc&per_page=100")]),90,true)?;
                select_issue(
                    serde_json::from_str::<Vec<Vec<V>>>(&output)?
                        .into_iter()
                        .flatten()
                        .collect(),
                    &load(store)?,
                    &now()[..10],
                )
            };
            set_output("active", selected.is_some())?;
            set_output("web_request", web)?;
            set_output("one_off", web || mode == "one-off")?;
            let Some(mut request) = selected else {
                return Ok(());
            };
            request["run"] = json!(run_url);
            let prepared = prepare(request, web)?;
            replace(&out, pretty(&prepared)?.as_bytes())?;
            for (name, key) in [("repo", "projects"), ("archive", "archives")] {
                set_output(&format!("{name}_matrix"), json!({"include":prepared[key]}))?;
                set_output(&format!("{name}_count"), list(&prepared[key]).len())?;
            }
        }
        Request::Start { plan } => start(&read_json(&plan)?, store)?,
        Request::Publish {
            plan,
            repo_results,
            archive_results,
        } => {
            publish(
                read_json(&plan)?,
                &repo_results,
                &archive_results,
                Path::new("data"),
                false,
            )?;
        }
        Request::OneOff {
            plan,
            repo_results,
            archive_results,
            out,
        } => {
            let temp = tempfile::tempdir()?;
            let result = publish(
                read_json(&plan)?,
                &repo_results,
                &archive_results,
                temp.path(),
                true,
            )?;
            replace(&out, pretty(&result)?.as_bytes())?;
        }
        Request::FinishWeb { plan, result } => post_web(
            &read_json(&plan)?,
            "finish",
            json!({"result":read_json(&result)?}),
        )?,
        Request::Notify { plan } => {
            let req = read_json(&plan)?;
            if let Some(n) = req["issue"].as_u64() {
                let data = load(store)?;
                let current = data["requests"].get(s(&req["id"])).unwrap_or(&req);
                let link = check_url(s(&req["paper_ref"]), req["id"].as_str())?;
                let mut lines = vec![
                    current["message"]
                        .as_str()
                        .unwrap_or("Your check is ready.")
                        .to_string(),
                    String::new(),
                    format!("[View your Paperlane check]({link})"),
                    String::new(),
                ];
                lines.extend(
                    list(&current["observations"])
                        .iter()
                        .map(|r| format!("- {}: {}", s(&r["name"]), s(&r["label"]))),
                );
                command(
                    Command::new("gh").args([
                        "issue",
                        "comment",
                        &n.to_string(),
                        "--body",
                        &lines.join("\n"),
                    ]),
                    90,
                    false,
                )?;
                command(
                    Command::new("gh").args(["issue", "close", &n.to_string()]),
                    90,
                    false,
                )?;
            }
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn references() -> Result<()> {
        for (v, want) in [
            (
                "https://arxiv.org/pdf/math/0601001v2.pdf",
                "arxiv:math/0601001v2",
            ),
            (
                "https://hexagonmath.org/2612.07135v1?from=pdf",
                "hexagon:2612.07135v1",
            ),
            (
                "https://www.hexagonmath.org/2612.07135/",
                "hexagon:2612.07135",
            ),
            ("2612.37669", "arxiv:2612.37669"),
        ] {
            assert_eq!(ref_key(v)?, want)
        }
        for v in [
            "https://evil.example/abs/2612.37669",
            "https://arxiv.org@evil.example/abs/2612.37669",
            "https://arxiv.org/2612.37669",
            "hexagon:2612.07135v0",
            "arxiv:2612.37669v0",
            "https://arxiv.org/abs/2612.37669;ls",
        ] {
            assert!(parse_ref(v).is_err())
        }
        Ok(())
    }
    #[test]
    fn guest_ticket() -> Result<()> {
        let mut payload = json!({"id":"a205405f-08c8-4a1c-bece-3b364621e9a0","claim":"fd94426d-0b2d-45fc-9c8d-4fb882b795c7","paper_ref":"hexagon:2612.07136v1"});
        assert_eq!(web_request(&payload.to_string())?["ticket"], payload["id"]);
        payload["claim"] = json!("bad");
        assert!(web_request(&payload.to_string()).is_err());
        Ok(())
    }
    #[test]
    fn issue_limits() {
        let day = "2026-12-25";
        let mut data = json!({"requests":{}});
        for n in 1..4 {
            data["requests"][format!("issue-{n}")] =
                json!({"issue":n,"actor":"reader","state":"complete","started_at":day})
        }
        let issues = |n, user: &str| json!({"number":n,"title":"Check paper: arxiv:2612.37669","state":"open","user":{"login":user}});
        assert_eq!(
            select_issue(vec![issues(5, "other"), issues(4, "reader")], &data, day).unwrap()["id"],
            "issue-5"
        );
        data["requests"]["issue-4"] = json!({"attempts":2});
        assert_eq!(
            select_issue(vec![issues(4, "reader")], &data, day).unwrap()["exhausted"],
            true
        );
    }
    #[test]
    fn private_and_public_results() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path();
        let req = json!({"id":"manual-1","paper_ref":"arxiv:2610.00001","state":"checking","projects":[{"repo":"x/y","path":""}],"archives":[],"actor":"secret","run":"https://github.com/example/repo/actions/runs/1"});
        let result = json!({"repo":"x/y","path":"","commit":"a".repeat(40),"toolchain":"leanprover/lean4:v4.35.0","status":"builds","sorries":0,"seconds":90,"detail":"","checked_at":"2026-10-23T08:00:00Z"});
        let folder = root.join("results");
        fs::create_dir(&folder)?;
        fs::write(folder.join("result.json"), result.to_string())?;
        let before = fs::read(STORE)?;
        let shared = fs::read("data/lean.json")?;
        let plan = root.join("plan");
        fs::write(&plan, req.to_string())?;
        let out = root.join("check");
        run(Request::OneOff {
            plan,
            repo_results: folder.clone(),
            archive_results: folder.clone(),
            out: out.clone(),
        })?;
        assert_eq!(read_json(&out)?["observations"][0]["status"], "builds");
        assert_eq!(before, fs::read(STORE)?);
        assert_eq!(shared, fs::read("data/lean.json")?);
        let store = root.join("paper-requests.json");
        start(&req, &store)?;
        let saved = publish(req.clone(), &folder, &folder, root, false)?;
        assert!(s(&saved["observations"][0]["receipt"]).ends_with(".json"));
        start(&req, &store)?;
        let public = public_data(&load(&store)?);
        assert!(!public.to_string().contains("secret"));
        assert_eq!(public["requests"]["manual-1"]["state"], "complete");
        Ok(())
    }
}
