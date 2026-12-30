//! Command-line entry point shared by scheduled and manual workers.
use anyhow::{Context, Result, bail, ensure};
use chrono::{Datelike, Utc};
use clap::{Args, Parser, Subcommand};
use paperlane::{leancheck as lc, paper_requests as requests, *};
use serde_json::{Value as V, json};
use std::{
    collections::BTreeSet,
    env, fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};
const REQUESTS: &str = "data/paper-requests.json";
#[derive(Parser)]
#[command(
    name = "paperlane",
    version,
    about = "Independent Lean checks and evidence for arXiv and Hexagon papers"
)]
struct Cli {
    #[arg(long, default_value = "data/days")]
    data: PathBuf,
    #[command(subcommand)]
    action: Action,
}
#[derive(Args)]
struct Sources {
    #[arg(long, default_value = "data/lean.json")]
    lean: PathBuf,
    #[arg(long, default_value = "data/hexagon.json")]
    hexagon: PathBuf,
    #[arg(long, default_value = "data/discovery.json")]
    discovery: PathBuf,
}
#[derive(Args)]
struct Plan {
    #[command(flatten)]
    sources: Sources,
    #[arg(long)]
    date: Option<String>,
    #[arg(long, default_value_t = 1)]
    days: u32,
    #[arg(long, default_value = "")]
    force: String,
    #[arg(long)]
    revision: Option<String>,
    #[arg(long)]
    hexagon_feed: bool,
    #[arg(long)]
    long: bool,
    #[arg(long)]
    updates: bool,
}
#[derive(Subcommand)]
enum Action {
    /// Read an arXiv announcement
    Fetch {
        #[arg(long)]
        api_date: Option<String>,
        #[arg(long)]
        no_github: bool,
        #[arg(long)]
        force: bool,
        #[arg(long, default_value_t = 0)]
        wait: u64,
    },
    HexagonFetch {
        #[arg(long, default_value = "data/lean.json")]
        lean: PathBuf,
        #[arg(long, default_value = "data/hexagon.json")]
        hexagon: PathBuf,
        #[arg(long)]
        days: Option<i64>,
        #[arg(long)]
        id: Vec<String>,
        #[arg(long)]
        no_github: bool,
    },
    Discover {
        #[command(flatten)]
        sources: Sources,
        #[arg(long, default_value_t = 20)]
        limit: usize,
        #[arg(long, default_value_t = 0)]
        source_limit: usize,
        #[arg(long)]
        hexagon_only: bool,
        #[arg(long)]
        arxiv_id: Vec<String>,
        #[arg(long)]
        hexagon_id: Vec<String>,
        #[arg(long)]
        no_scan: bool,
    },
    /// Render the public static site from a local snapshot
    Build {
        #[command(flatten)]
        sources: Sources,
        #[arg(long, default_value = "_site")]
        out: PathBuf,
        #[arg(
            long,
            env = "PAPERLANE_BASE_URL",
            default_value = "http://localhost:8000"
        )]
        base_url: String,
        #[arg(long, env = "PAPERLANE_GOATCOUNTER", default_value = "")]
        goatcounter: String,
        #[arg(long, default_value = "data/lean-history.json")]
        history: PathBuf,
        #[arg(long, default_value = "data/licenses.json")]
        licenses: PathBuf,
        #[arg(long, default_value = "data/source-builds.json")]
        artifacts: PathBuf,
    },
    ArtifactPlan {
        #[arg(long, default_value = "data/discovery.json")]
        discovery: PathBuf,
        #[arg(long, default_value = "data/source-builds.json")]
        artifacts: PathBuf,
        #[arg(long)]
        id: Option<String>,
    },
    ArtifactRun {
        #[arg(long)]
        id: String,
        #[arg(long)]
        path: String,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value_t = 90)]
        minutes: u64,
    },
    ArtifactRecord {
        #[arg(long)]
        folder: PathBuf,
        #[arg(long)]
        expect: String,
        #[arg(long)]
        run_url: Option<String>,
        #[arg(long, default_value = "data/source-builds.json")]
        artifacts: PathBuf,
    },
    Licenses {
        #[arg(long, default_value = "data/lean.json")]
        lean: PathBuf,
        #[arg(long, default_value = "data/licenses.json")]
        licenses: PathBuf,
    },
    LeanPlan(Plan),
    /// Execute third-party code only in an isolated disposable runner
    LeanRun {
        #[arg(long)]
        repo: String,
        #[arg(long, default_value = "")]
        path: String,
        #[arg(long)]
        out: PathBuf,
        #[arg(long, default_value_t = 60)]
        minutes: u64,
        #[arg(long)]
        revision: Option<String>,
    },
    LeanRecord {
        #[arg(long)]
        folder: PathBuf,
        #[arg(long, default_value = "data/lean.json")]
        lean: PathBuf,
        #[arg(long)]
        run_url: Option<String>,
        #[arg(long, default_value = "data/lean-history.json")]
        history: PathBuf,
        #[arg(long)]
        keep_missing: bool,
        #[arg(long)]
        expect: Option<String>,
    },
    RetryDue,
    Check {
        #[arg(long)]
        site: String,
        #[arg(long = "final")]
        final_check: bool,
    },
    #[command(subcommand)]
    PaperRequests(requests::Request),
    Projects,
    Labs {
        action: String,
    },
    Labwatch {
        action: String,
    },
    Reproduction,
    VerifySite {
        site: PathBuf,
    },
    LegacyBundle {
        site: PathBuf,
        destination: PathBuf,
    },
    FreezeDataset {
        #[arg(long, default_value = "_site/lean/v1")]
        dataset: PathBuf,
    },
    CoverageHistory {
        start: Option<chrono::NaiveDate>,
        end: Option<chrono::NaiveDate>,
    },
    KeepBuildObjects {
        prefix: String,
        subdirectory: PathBuf,
        destination: PathBuf,
        script: PathBuf,
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        arguments: Vec<String>,
    },
    Similarity {
        #[arg(long, default_value = "_site/lean/catalogue.json")]
        catalogue: PathBuf,
        #[arg(long, default_value_t = 0)]
        searches: usize,
    },
    Supplements {
        #[arg(long, default_value_t = 0)]
        offset: usize,
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
}
fn planned(text: &str) -> Result<V> {
    let mut data: V = serde_json::from_str(text)?;
    ensure!(
        data["include"].is_array(),
        "Expected a matrix with an include array"
    );
    Ok(data["include"].take())
}
fn matrix(jobs: Vec<V>) -> Result<()> {
    println!("{} projects to build", jobs.len());
    set_output("count", jobs.len())?;
    set_output("matrix", json!({"include":jobs}))
}
fn rows(v: &V) -> &[V] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
fn names(jobs: &[V]) -> Vec<String> {
    jobs.iter()
        .filter_map(|j| j["repo"].as_str().map(String::from))
        .collect()
}
fn lean_plan(root: &Path, p: Plan, token: Option<&str>) -> Result<Vec<V>> {
    let mut arxiv = paperlane::into_rows(load_days(root)?);
    arxiv.extend(paperlane::into_rows(lc::registered()?));
    let mut hex = paperlane::into_rows(hexagon::days(&hexagon::load(&p.sources.hexagon)?));
    for days in [
        discovery::days(&discovery::load(&p.sources.discovery)?),
        requests::days(&requests::load(Path::new(REQUESTS))?),
    ] {
        for d in paperlane::into_rows(days) {
            if d["source"] == "arxiv" {
                arxiv.push(d)
            } else if d["source"] == "hexagon" {
                hex.push(d)
            }
        }
    }
    for days in [&mut arxiv, &mut hex] {
        days.sort_by(|a, b| b["date"].as_str().cmp(&a["date"].as_str()))
    }
    let split = arxiv.len();
    arxiv.extend(hex);
    let mut days = V::Array(arxiv);
    let results = report_store::planning_index(&p.sources.lean)?;
    lc::canonicalize(&mut days, &results);
    let forced = p
        .force
        .split(',')
        .filter(|r| !r.is_empty())
        .collect::<BTreeSet<_>>();
    if let Some(ref rev) = p.revision {
        ensure!(
            forced.len() == 1 && lc::COMMIT_RE.is_match(rev),
            "--revision requires one --force owner/repo and a full 40- or 64-character Git SHA"
        )
    }
    if !forced.is_empty() {
        ensure!(
            forced.len() <= lc::MAX_PER_RUN,
            "A forced run supports up to {} repositories",
            lc::MAX_PER_RUN
        );
        let candidates = lc::plan(&days, &json!({}), usize::MAX);
        let mut jobs = vec![];
        let mut repairs = vec![];
        for repo in forced {
            let prior = &results[repo];
            let candidate = candidates
                .iter()
                .rev()
                .find(|j| j["repo"] == repo)
                .unwrap_or(&V::Null);
            ensure!(
                !prior.is_null() || !candidate.is_null(),
                "The forced repository {repo} is not listed in Paperlane"
            );
            let repair = prior["detail"].as_str().is_some_and(|d| {
                d.starts_with("no lean-toolchain") || d.starts_with("no lakefile")
            });
            let path = prior["path"]
                .as_str()
                .filter(|s| !s.is_empty() && (!repair || candidate.is_null()))
                .or(candidate["path"].as_str())
                .unwrap_or("");
            let mut job = json!({"repo":repo,"path":path});
            if let Some(rev) = p
                .revision
                .as_deref()
                .or(candidate["revision"].as_str())
                .or(prior["requested_commit"].as_str())
            {
                job["revision"] = json!(rev);
                job["path"] = json!(lc::proof_directory(repo, rev, path));
            } else if repair {
                repairs.push(jobs.len())
            }
            jobs.push(job)
        }
        if p.updates && !repairs.is_empty() {
            let mut fixes = repairs.iter().map(|&i| jobs[i].clone()).collect::<Vec<_>>();
            let heads = lc::heads(&names(&fixes), token);
            lc::refresh_layouts(&mut fixes, &results, &heads, token)?;
            for (i, v) in repairs.into_iter().zip(fixes) {
                jobs[i] = v
            }
        }
        return Ok(jobs);
    }
    if p.long {
        return Ok(lc::plan_long(&days, &results));
    }
    let mut arxiv = days.take();
    let hex = V::Array(arxiv.as_array_mut().unwrap().split_off(split));
    if let Some(date) = p.date {
        arxiv.as_array_mut().unwrap().retain(|d| d["date"] == date);
        return Ok(lc::plan(&arxiv, &results, lc::MAX_PER_RUN));
    }
    let mut jobs = vec![];
    let mut heads = V::Null;
    if p.updates {
        let pins = rows(&arxiv)
            .iter()
            .chain(rows(&hex))
            .flat_map(|d| rows(&d["papers"]))
            .flat_map(|p| rows(&p["signals"]["github"]))
            .filter(|g| g["linked_revision"].is_string())
            .filter_map(|g| g["repo"].as_str().map(String::from))
            .collect::<Vec<_>>();
        heads = lc::heads(&lc::head_candidates(&results, &pins), token);
        jobs.extend(lc::plan_updates(&results, &heads));
        jobs.extend(lc::plan_evidence(&results, &names(&jobs)));
    }
    for (index, source) in [&arxiv, &hex, &arxiv].into_iter().enumerate() {
        let room = lc::MAX_PER_RUN.saturating_sub(jobs.len());
        let limit = if index != 0 {
            room
        } else if p.hexagon_feed {
            room / 4
        } else {
            room.div_ceil(2)
        };
        jobs.extend(lc::plan_hexagon(source, &results, &names(&jobs), limit));
    }
    if p.updates {
        lc::refresh_layouts(&mut jobs, &results, &heads, token)?
    }
    Ok(jobs)
}
fn unchanged(path: &Path, papers: &V) -> Result<bool> {
    if !path.try_exists()? {
        return Ok(false);
    }
    let day = read_json(path)?;
    let ids = |arr: &V| V::Array(rows(arr).iter().map(|r| r["id"].clone()).collect());
    Ok(day
        .get("announcement_ids")
        .cloned()
        .unwrap_or_else(|| ids(&day["papers"]))
        == ids(papers))
}
fn fetch(root: &Path, api_date: Option<String>, force: bool, wait: u64, check: bool) -> Result<()> {
    let mut day = if let Some(date) = api_date {
        arxiv::fetch_api_day(&date)?
    } else {
        let (mut when, mut items) = arxiv::read_rss()?;
        let start = Instant::now();
        let step = Duration::from_secs(900);
        while rows(&items).is_empty()
            && Utc::now().weekday().number_from_monday() <= 5
            && start.elapsed() + step <= Duration::from_secs(wait.saturating_mul(60))
        {
            std::thread::sleep(step);
            (when, items) = arxiv::read_rss()?;
        }
        if !force
            && !rows(&items).is_empty()
            && unchanged(&root.join(format!("{when}.json")), &items)?
        {
            return set_output("changed", false);
        }
        let Some(day) = arxiv::fetch_rss_day(&when, &items)? else {
            return set_output("changed", false);
        };
        day
    };
    let date = day["date"].as_str().context("missing date")?.to_owned();
    date.parse::<chrono::NaiveDate>()?;
    fs::create_dir_all(root)?;
    let path = root.join(format!("{date}.json"));
    if !force && unchanged(&path, &day["papers"])? {
        return set_output("changed", false);
    }
    day["fetched_at"] = json!(lc::iso(lc::now()));
    signals::add_signals(&mut day, check)?;
    let mut record = json!({"schema":1});
    record
        .as_object_mut()
        .unwrap()
        .append(day.as_object_mut().unwrap());
    replace(
        &path,
        pretty(&signals::compact_announcement(record))?.as_bytes(),
    )?;
    set_output("changed", true)?;
    set_output("date", date)
}
fn check(root: &Path, site: &str, final_check: bool) -> Result<()> {
    let newest = if root.try_exists()? {
        fs::read_dir(root)?
            .map(|entry| entry.map(|e| e.path()))
            .collect::<std::io::Result<Vec<_>>>()?
            .into_iter()
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .filter_map(|path| path.file_stem()?.to_str().map(String::from))
            .max()
    } else {
        None
    }
    .unwrap_or_else(|| "None".into());
    let url = format!(
        "{}/latest.json?t={}",
        site.trim_end_matches('/'),
        Utc::now().timestamp()
    );
    let live = reqwest::blocking::Client::builder()
        .user_agent(USER_AGENT)
        .timeout(Duration::from_secs(60))
        .build()?
        .get(url)
        .send()
        .and_then(|r| r.error_for_status()?.json::<V>())
        .ok()
        .and_then(|v| v["date"].as_str().map(String::from))
        .unwrap_or_else(|| "None".into());
    println!("Newest stored day {newest}, live site shows {live}");
    set_output("stale", live != newest)?;
    if !final_check {
        return Ok(());
    }
    let today = Utc::now().date_naive();
    let weekday = today.weekday().number_from_monday() <= 5;
    let problem = if weekday && newest != today.to_string() {
        if arxiv::read_rss().is_ok_and(|(_, items)| rows(&items).is_empty()) {
            println!(
                "::notice title=No arXiv announcement::arXiv's feed is empty on {today}, so no issue is expected."
            );
            return Ok(());
        }
        Some(format!(
            "No issue was stored for {today}. arXiv's feed has papers, but every run today failed to fetch them."
        ))
    } else if live != newest {
        Some(format!(
            "The live site shows {live} but the newest stored day is {newest}. The deploy failed."
        ))
    } else {
        None
    };
    if let Some(path) = env::var_os("GITHUB_STEP_SUMMARY") {
        fs::write(
            path,
            match &problem {
                Some(msg) => format!(
                    "## Paperlane missed an issue\n\n{msg}\n\nRe-run the Daily feed workflow by hand once arXiv is reachable.\n"
                ),
                None => format!("Paperlane is up to date. The live site shows {live}.\n"),
            },
        )?
    }
    if let Some(msg) = problem {
        bail!("::error title=Paperlane missed an issue::{msg}")
    }
    Ok(())
}
fn main() -> Result<()> {
    let Cli { data, action } = Cli::parse();
    let token = env::var("GITHUB_TOKEN").ok();
    let token = token.as_deref();
    match action {
        Action::Fetch {
            api_date,
            no_github,
            force,
            wait,
        } => fetch(&data, api_date, force, wait, !no_github)?,
        Action::HexagonFetch {
            lean,
            hexagon,
            days,
            id,
            no_github,
        } => set_output(
            "changed",
            hexagon::fetch(&hexagon, days, &id, !no_github, token, &lc::load(&lean)?)?,
        )?,
        Action::Discover {
            sources,
            limit,
            source_limit,
            hexagon_only,
            arxiv_id,
            hexagon_id,
            no_scan,
        } => {
            discovery::refresh(
                &sources.discovery,
                &load_days(&data)?,
                &hexagon::load(&sources.hexagon)?,
                &report_store::planning_index(&sources.lean)?,
                token,
                limit,
                &arxiv_id,
                &hexagon_id,
                !no_scan,
                source_limit,
                hexagon_only,
            )?;
        }
        Action::Build {
            sources,
            out,
            base_url,
            goatcounter,
            history,
            licenses,
            artifacts,
        } => {
            let days = load_days(&data)?;
            let lean = lc::load(&sources.lean)?;
            let mut base = base_url;
            if base.starts_with("http://")
                && !regex::Regex::new(r"^http://(?:localhost|127\.0\.0\.1)\b")?.is_match(&base)
            {
                base.insert(4, 's')
            }
            let discovered = discovery::days(&discovery::load(&sources.discovery)?);
            render::build_owned(
                days,
                &out,
                &base,
                &goatcounter,
                lean,
                &licenses::load(&licenses)?,
                report_store::RenderHistory::load(&history)?,
                hexagon::load(&sources.hexagon)?,
                discovered,
                &lc::load(&artifacts)?,
                &requests::load(Path::new(REQUESTS))?,
            )?;
        }
        Action::ArtifactPlan {
            discovery,
            artifacts,
            id,
        } => {
            let mut store = discovery::load(&discovery)?;
            for day in rows(&requests::days(&requests::load(Path::new(REQUESTS))?)) {
                for p in rows(&day["papers"]) {
                    discovery::add_candidate(&mut store, p, day["date"].as_str(), true)?;
                }
            }
            matrix(artifacts::plan(
                &store,
                &lc::load(&artifacts)?,
                id.as_deref(),
                2,
            )?)?;
        }
        Action::ArtifactRun {
            id,
            path,
            out,
            minutes,
        } => {
            artifacts::run(&id, &path, &out, minutes)?;
        }
        Action::ArtifactRecord {
            folder,
            expect,
            run_url,
            artifacts,
        } => {
            let n = artifacts::record(&folder, &artifacts, &planned(&expect)?, run_url.as_deref())?;
            println!("Stored {n} source build observations")
        }
        Action::Licenses { lean, licenses } => {
            let repos = lc::load(&lean)?
                .as_object()
                .context("Missing repository list")?
                .keys()
                .cloned()
                .collect();
            set_output("changed", licenses::refresh(repos, &licenses, token)? > 0)?
        }
        Action::LeanPlan(p) => matrix(lean_plan(&data, p, token)?)?,
        Action::LeanRun {
            repo,
            path,
            out,
            minutes,
            revision,
        } => {
            lc::run(&repo, &path, &out, minutes, revision.as_deref())?;
        }
        Action::LeanRecord {
            folder,
            lean,
            run_url,
            history,
            keep_missing,
            expect,
        } => {
            let n = lc::record(
                &folder,
                &lean,
                run_url.as_deref(),
                expect.as_deref().map(planned).transpose()?.as_ref(),
                keep_missing,
                Some(&history),
            )?;
            set_output("changed", n > 0)?;
        }
        Action::RetryDue => {
            let job: V = serde_json::from_str(&env::var("PROJECT")?)?;
            let results = lc::load(Path::new("data/lean.json"))?;
            if !lc::long_retry_due(
                &job,
                &results[job["repo"].as_str().context("Missing repository")?],
            ) {
                set_output("superseded", true)?
            }
        }
        Action::Check { site, final_check } => check(&data, &site, final_check)?,
        Action::PaperRequests(req) => requests::run(req)?,
        Action::Projects => projects::run()?,
        Action::Labs { action } => labs::run(&action)?,
        Action::Labwatch { action } => labwatch::run(&action)?,
        Action::Reproduction => println!("{}", dump(&reproduction::load()?, Some(2), true, true)?),
        Action::VerifySite { site } => verify::run(&site)?,
        Action::LegacyBundle { site, destination } => maintenance::bundle(&site, &destination)?,
        Action::FreezeDataset { dataset } => {
            maintenance::freeze(&dataset, Path::new("data/snapshots"))?
        }
        Action::CoverageHistory { start, end } => maintenance::collect(start, end)?,
        Action::KeepBuildObjects {
            prefix,
            subdirectory,
            destination,
            script,
            arguments,
        } => maintenance::keep(&prefix, &subdirectory, &destination, &script, &arguments)?,
        Action::Similarity {
            catalogue,
            searches,
        } => similarity::run(&catalogue, searches)?,
        Action::Supplements { offset, limit } => supplements::run(offset, limit)?,
    }
    Ok(())
}
#[test]
fn command_line() {
    use clap::CommandFactory;
    Cli::command().debug_assert();
}
