//! Resumable source and metadata sweeps. Save independently after each phase.
use super::*;
use std::time::Instant;
const HISTORY: &str = "2013-01-01T00:00:00Z";
const QUERY: &str = r#"(all:"Lean 4" OR all:Mathlib OR all:Mathlib4 OR (all:Lean AND (all:formalization OR all:formalisation OR all:formalized OR all:formalised OR all:"theorem prover" OR all:proof OR all:verification)))"#;
const SHORT_PAUSE: Duration = Duration::from_millis(500);
fn arxiv_search(start: Time, end: Time, offset: usize, query: &str) -> Result<(Vec<Value>, bool)> {
    let query = format!(
        "{query} AND submittedDate:[{} TO {}]",
        start.format("%Y%m%d%H%M"),
        end.format("%Y%m%d%H%M")
    );
    let url = arxiv::api_url(&[
        ("search_query", &query),
        ("start", &offset.to_string()),
        ("max_results", "100"),
        ("sortBy", "submittedDate"),
        ("sortOrder", "descending"),
    ]);
    let (total, rows) = arxiv::parse_api(&arxiv::http_get(&url, 2)?)?;
    ensure!(
        offset >= total || !rows.is_empty(),
        "arXiv search unexpectedly returned an empty page"
    );
    Ok((
        rows.iter().map(arxiv_paper).collect(),
        offset + rows.len() < total,
    ))
}
fn field_time(v: &Value) -> Result<Time> {
    timestamp(v).context("Invalid discovery timestamp")
}
fn offset(state: &Value) -> usize {
    state["offset"].as_u64().unwrap_or(0) as usize
}
fn history(
    store: &mut Value,
    when: Time,
    first: Option<&str>,
    search: impl FnOnce(Time, Time, usize, &str) -> Result<(Vec<Value>, bool)>,
) -> Result<()> {
    let (k, earliest, end, query) = if let Some(day) = first {
        (
            "arxiv_math_scan",
            "1991-01-01T00:00:00Z",
            format!("{day}T00:00:00Z"),
            "cat:math.*",
        )
    } else {
        ("arxiv_scan", HISTORY, iso(when), QUERY)
    };
    if store[k].is_null() {
        store[k] = json!({"end":end,"offset":0})
    }
    let end = field_time(&store[k]["end"])?;
    let earliest = earliest.parse::<Time>()?;
    if end <= earliest {
        return Ok(());
    }
    let start = earliest.max(end - TimeDelta::days(30));
    let index = offset(&store[k]);
    let (rows, more) = search(start, end, index, query)?;
    if first.is_some() && store["arxiv_math_queue"].is_null() {
        store["arxiv_math_queue"] = json!({})
    }
    for p in &rows {
        if first.is_some() {
            let ident = format!("{}v{}", text(&p["id"]), p["version"].as_u64().unwrap_or(1));
            store["arxiv_math_queue"][ident] = text(&p["published"])
                .get(..10)
                .map(str::to_owned)
                .unwrap_or_else(|| start.date_naive().to_string())
                .into()
        }
        add_candidate(store, p, None, false)?;
    }
    if more {
        store[k]["offset"] = (index + rows.len()).into()
    } else {
        store[k]["end"] = iso(start - TimeDelta::minutes(1)).into();
        store[k]["offset"] = 0.into()
    }
    Ok(())
}
fn scan_arxiv(store: &mut Value, when: Time) -> Result<()> {
    let recent = &mut store["arxiv_recent"];
    if recent.is_null() {
        *recent = json!({"last_end":null})
    }
    if recent["end"].is_null() {
        let start = timestamp(&recent["last_end"])
            .map_or(when - TimeDelta::days(7), |t| t - TimeDelta::days(2));
        recent["start"] = iso(start).into();
        recent["end"] = iso(when).into();
        recent["offset"] = 0.into();
    }
    for _ in 0..5 {
        let recent = &store["arxiv_recent"];
        let index = offset(recent);
        let end = field_time(&recent["end"])?;
        let (rows, more) = arxiv_search(field_time(&recent["start"])?, end, index, QUERY)?;
        for row in &rows {
            add_candidate(store, row, None, false)?;
        }
        sleep(arxiv::API_PAUSE);
        if !more {
            store["arxiv_recent"] = json!({"last_end":iso(end),"start":null,"end":null,"offset":0});
            break;
        }
        store["arxiv_recent"]["offset"] = (index + rows.len()).into();
    }
    history(store, when, None, arxiv_search)?;
    sleep(arxiv::API_PAUSE);
    Ok(())
}
fn scan_hexagon(store: &mut Value) -> Result<()> {
    if store["hexagon_scan"].is_null() {
        store["hexagon_scan"] = json!({"cursor":null,"complete":false})
    }
    if store["hexagon_scan"]["complete"] == true {
        return Ok(());
    }
    for _ in 0..5 {
        let mut url = url::Url::parse(hexagon::API)?;
        url.query_pairs_mut().append_pair("limit", "100");
        if let Some(cursor) = store["hexagon_scan"]["cursor"].as_str() {
            url.query_pairs_mut().append_pair("cursor", cursor);
        }
        let data = hexagon::get_json(url.as_str())?;
        for work in data["works"]
            .as_array()
            .context("Missing works")?
            .iter()
            .filter(|w| w["status"] == "published")
        {
            let p = hexagon_paper(work)?;
            store["hexagon_detail_queue"][format!("{}v{}", text(&p["id"]), p["version"])] =
                text(&p["published"])[..10].into();
            add_candidate(store, &p, None, false)?;
        }
        ensure!(data["page"].is_object(), "Missing Hexagon pagination");
        if data["page"]["has_more"] != true {
            store["hexagon_scan"]["complete"] = true.into();
            break;
        }
        let cursor = &data["page"]["next_cursor"];
        ensure!(
            !text(cursor).is_empty() && cursor != &store["hexagon_scan"]["cursor"],
            "Hexagon cursor did not advance"
        );
        store["hexagon_scan"]["cursor"] = cursor.clone();
        sleep(SHORT_PAUSE)
    }
    Ok(())
}
fn details(
    store: &mut Value,
    when: Time,
    limit: usize,
    read: impl Fn(&str) -> Result<Value> + Sync,
    pause: impl Fn(Duration),
) -> Result<()> {
    if store["hexagon_details"].is_null() {
        store["hexagon_details"] = json!({})
    }
    let queue = store["hexagon_detail_queue"]
        .as_object()
        .context("Invalid Hexagon detail queue")?;
    let total = queue.len();
    let mut due: Vec<_> = queue
        .iter()
        .filter(|(id, _)| {
            timestamp(&store["hexagon_details"][*id])
                .is_none_or(|dt| when - dt >= TimeDelta::days(30))
        })
        .map(|(id, date)| (id.clone(), text(date).to_owned()))
        .collect();
    due.sort_by(|a, b| a.1.cmp(&b.1));
    let half = (limit / 2).min(due.len());
    due[half..].reverse();
    due.truncate(limit);
    let (mut failures, mut processed) = (0, 0);
    for batch in due.chunks(12) {
        for chunk in batch.chunks(4) {
            let results = std::thread::scope(|scope| {
                let handles: Vec<_> = chunk
                    .iter()
                    .map(|(id, _)| scope.spawn(|| read(id)))
                    .collect();
                handles
                    .into_iter()
                    .map(|h| h.join().expect("Hexagon detail worker"))
                    .collect::<Vec<_>>()
            });
            for ((id, date), res) in chunk.iter().zip(results) {
                match res {
                    Err(e)
                        if !e
                            .downcast_ref::<reqwest::Error>()
                            .and_then(|e| e.status())
                            .is_some_and(|s| matches!(s.as_u16(), 404 | 410)) =>
                    {
                        failures += 1;
                        continue;
                    }
                    Ok(raw) if raw["status"] == "published" => {
                        let Ok(p) = hexagon_paper(&raw) else {
                            failures += 1;
                            continue;
                        };
                        add_candidate(store, &p, Some(date), false)?;
                        let k = key(&p);
                        if !store["papers"][&k].is_null() {
                            store["papers"][k]["detail_checked_at"] = iso(when).into()
                        }
                    }
                    _ => {}
                }
                store["hexagon_details"][id] = iso(when).into();
                processed += 1
            }
        }
        if failures >= 5 {
            break;
        }
        pause(SHORT_PAUSE)
    }
    let left = total.saturating_sub(
        store["hexagon_details"]
            .as_object()
            .context("Invalid Hexagon scan state")?
            .len(),
    );
    println!(
        "Hexagon detail sweep: {processed} works inspected, {left} initial details remaining; {failures} retryable errors"
    );
    Ok(())
}
fn inventory(stored_days: &Value, store: &Value) -> Object {
    let mut ids = Object::new();
    for (k, source) in [
        ("hexagon_detail_queue", "hexagon"),
        ("arxiv_math_queue", "arxiv"),
    ] {
        for (id, date) in store[k].as_object().into_iter().flat_map(|m| m.iter()) {
            ids.insert(format!("{source}:{id}"), date.clone());
        }
    }
    let mut days: Vec<_> = arr(stored_days).iter().collect();
    days.sort_by_key(|d| text(&d["date"]));
    for day in days {
        for ident in arr(day
            .get("announcement_refs")
            .unwrap_or(&day["announcement_ids"]))
        .iter()
        .map(text)
        .filter(|s| arxiv::ID_RE.is_match(s))
        {
            ids.insert(format!("arxiv:{ident}"), day["date"].clone());
        }
    }
    ids
}
struct Sweep<'a> {
    path: &'a Path,
    when: Time,
    limit: usize,
    hexagon_only: bool,
}
impl Scan<'_> {
    pub(super) fn sweep(
        &mut self,
        store: &mut Value,
        path: &Path,
        when: Time,
        stored_days: &Value,
        source_limit: usize,
        hexagon_only: bool,
    ) -> Result<()> {
        if source_limit > 0 {
            self.sources(
                store,
                stored_days,
                Sweep {
                    path,
                    when,
                    limit: source_limit,
                    hexagon_only,
                },
                read_manuscript,
                fetch_version,
                sleep,
            )?;
        }
        if !hexagon_only {
            if let Err(e) = scan_arxiv(store, when) {
                eprintln!("arXiv discovery scan will retry: {e}")
            }
            save(store, path)?;
            if source_limit > 0 {
                let default = when.date_naive().to_string();
                let first = arr(stored_days)
                    .iter()
                    .map(|day| text(&day["date"]))
                    .min()
                    .unwrap_or(&default);
                match history(store, when, Some(first), arxiv_search) {
                    Err(e) => eprintln!("Historical mathematics inventory will retry: {e}"),
                    Ok(()) => sleep(arxiv::API_PAUSE),
                }
                save(store, path)?;
            }
            if let Err(e) = scan_hexagon(store) {
                eprintln!("Hexagon discovery scan will retry: {e}")
            }
            save(store, path)?;
        }
        details(store, when, 160, hexagon::read_work, sleep)?;
        save(store, path)?;
        if !hexagon_only {
            if store["github_scan"].is_null() {
                store["github_scan"] = json!({})
            }
            for recent in [true, false] {
                for (source, term) in [("arxiv", "arxiv"), ("hexagon", "hexagonmath")] {
                    if let Err(e) = self.reverse(store, when, recent, source, term) {
                        eprintln!("GitHub {source} reverse discovery will retry: {e}")
                    }
                    sleep(Duration::from_secs(2))
                }
                save(store, path)?;
            }
        }
        Ok(())
    }
    fn reverse(
        &mut self,
        store: &mut Value,
        when: Time,
        recent: bool,
        source: &str,
        term: &str,
    ) -> Result<()> {
        let earliest = HISTORY.parse::<Time>()?;
        let mut state = store["github_scan"][source].clone();
        if recent || state.is_null() || field_time(&state["end"])? <= earliest {
            state = json!({"end":iso(when),"page":1})
        }
        if !recent {
            store["github_scan"][source] = state.clone()
        }
        let end = field_time(&state["end"])?;
        let start = (end - TimeDelta::days(if recent { 3 } else { 30 })).max(earliest);
        let query = format!(
            "{term} in:readme language:Lean pushed:{}..{}",
            start.date_naive(),
            end.date_naive()
        );
        let page = state["page"].as_u64().unwrap_or(1);
        let answer = github_json(
            &search_path(&[
                ("q", &query),
                ("per_page", "10"),
                ("page", &page.to_string()),
                ("sort", "updated"),
                ("order", "desc"),
            ]),
            self.token,
        )?;
        let rows = arr(&answer["items"]);
        let mut links = HashMap::<String, Vec<(Value, std::sync::Arc<String>)>>::new();
        let mut ids = vec![];
        for item in rows {
            let Some(repo) = readme::repository(item) else {
                continue;
            };
            let Ok(content) = github_json(&format!("repos/{repo}/readme"), self.token)
                .and_then(|doc| readme::readme(&doc))
            else {
                continue;
            };
            let refs = referenced_papers(&content, source);
            if refs.is_empty() {
                continue;
            }
            let actual = canonical_repo(self.canonical, repo);
            let check = signals::lean_check(&actual, self.cache, self.token, None, None);
            if check["lean"] != true {
                continue;
            }
            let content = std::sync::Arc::new(content);
            for id in refs {
                if !links.contains_key(&id) {
                    ids.push(id.clone())
                }
                links
                    .entry(id)
                    .or_default()
                    .push((check.clone(), content.clone()))
            }
        }
        let papers: Vec<Value> = if source == "arxiv" {
            ids.sort();
            let batch: Vec<_> = ids.iter().map(|id| json!({"id":id})).collect();
            arxiv::api_by_ids(&batch)?
                .as_object()
                .context("Invalid arXiv API response")?
                .values()
                .map(arxiv_paper)
                .collect()
        } else {
            ids.iter()
                .filter_map(|id| {
                    hexagon::read_work(id)
                        .and_then(|w| hexagon::normalise(&w))
                        .ok()
                })
                .collect()
        };
        for mut p in papers {
            let mut checks = vec![];
            for (g, body) in links.get(text(&p["id"])).into_iter().flatten() {
                if !signals::unrelated(&p, text(&g["repo"]), "arxiv") && matches_paper(&p, body) {
                    let mut check = g.clone();
                    check["discovery"] = "GitHub README references paper".into();
                    checks.push(check)
                }
            }
            if checks.is_empty() {
                continue;
            }
            let mut sig = signals::compute(&p, &mut json!({}), false, None, None)?;
            sig["github"] = checks.into();
            sig["lean_repo"] = true.into();
            p["signals"] = sig;
            add_candidate(store, &p, None, false)?;
        }
        let total = answer["total_count"].as_u64().unwrap_or(0).min(1000);
        if !rows.is_empty() && page * 10 < total {
            state["page"] = (page + 1).into()
        } else {
            state["end"] = iso(start - TimeDelta::days(1)).into();
            state["page"] = 1.into()
        }
        if !recent {
            store["github_scan"][source] = state
        }
        Ok(())
    }
    fn sources(
        &mut self,
        store: &mut Value,
        days: &Value,
        opts: Sweep<'_>,
        read: impl Fn(&Value) -> (String, Value),
        fetch: impl Fn(&str, &str) -> Result<Value>,
        pause: impl Fn(Duration),
    ) -> Result<()> {
        let Sweep {
            path,
            when,
            limit,
            hexagon_only,
        } = opts;
        let all = inventory(days, store);
        if store["source_coverage"].is_null() {
            store["source_coverage"] = json!({})
        }
        let cutoff = iso(when - TimeDelta::hours(24));
        let stamp = iso(when);
        let arxiv_budget = if hexagon_only { 0 } else { limit * 2 / 3 };
        for (source, budget) in [("arxiv", arxiv_budget), ("hexagon", limit - arxiv_budget)] {
            if budget == 0 {
                continue;
            }
            let arxiv = source == "arxiv";
            let deadline = Instant::now() + Duration::from_secs(if arxiv { 360 } else { 240 });
            let prefix = format!("{source}:");
            let mut pending: Vec<_> = all
                .iter()
                .filter_map(|(k, date)| {
                    let coverage = &store["source_coverage"][k];
                    (k.starts_with(&prefix)
                        && text(&coverage["checked"]).is_empty()
                        && text(&coverage["attempted"]) <= cutoff.as_str()
                        && store["papers"][k]["source_scanned"] != true)
                        .then_some((text(date), k))
                })
                .collect();
            pending.sort_by(|a, b| b.cmp(a));
            let count = pending.len();
            let recent = (budget * 3 / 4).min(count);
            pending[recent..].reverse();
            pending.truncate(budget);
            let (mut processed, mut failures) = (0, 0);
            for (i, (date, k)) in pending.into_iter().enumerate() {
                if Instant::now() >= deadline {
                    break;
                }
                let id = &k[prefix.len()..];
                let Some(m) = (if arxiv {
                    arxiv::ID_RE.captures(id)
                } else {
                    re!(r"^(\d{4}\.\d{5})(?:v([1-9]\d*))?$").captures(id)
                }) else {
                    continue;
                };
                let version = m.get(2).and_then(|v| v.as_str().parse::<u64>().ok());
                let paper = json!({"id":&m[1],"version":version,"source":source});
                store["source_coverage"][k] = json!({"attempted":stamp});
                let res = (|| -> Result<()> {
                    let (body, artifact) = read(&paper);
                    ensure!(
                        !body.trim().is_empty() || !artifact.is_null(),
                        "empty source"
                    );
                    if !artifact.is_null()
                        || signals::LEAN_RE.is_match(&manuscript_body(&body))
                        || !source_links(&body).is_empty()
                    {
                        let mut entry = store["papers"][k].clone();
                        if entry.is_null() {
                            entry["paper"] = fetch(source, id)?;
                            if !arxiv {
                                entry["detail_checked_at"] = json!(stamp)
                            }
                        }
                        entry["listed"] = date.into();
                        entry["source_scanned"] = false.into();
                        // An unversioned reference must be read again at the resolved version.
                        self.inspect(
                            &mut entry,
                            |p| {
                                if version.is_some() {
                                    (body, artifact)
                                } else {
                                    read(p)
                                }
                            },
                            github_matches,
                            false,
                        )?;
                        ensure!(
                            entry["source_scanned"] == true,
                            "versioned manuscript unavailable"
                        );
                        add_candidate(store, &entry["paper"], Some(date), false)?;
                        let ident = key(&entry["paper"]);
                        if !store["papers"][&ident].is_null() {
                            let saved = &mut store["papers"][ident];
                            saved["source_scanned"] = true.into();
                            saved["attempted_at"] = json!(stamp);
                        }
                    }
                    Ok(())
                })();
                match res {
                    Ok(()) => {
                        store["source_coverage"][k]["checked"] = json!(stamp);
                        processed += 1;
                        failures = 0
                    }
                    Err(e) => {
                        eprintln!("source sweep will retry {k}: {e}");
                        failures += 1
                    }
                }
                if (i + 1) % 5 == 0 {
                    save(store, path)?
                }
                if failures >= 3 {
                    break;
                }
                pause(if arxiv { arxiv::API_PAUSE } else { SHORT_PAUSE })
            }
            save(store, path)?;
            println!("{source} manuscript sweep: {processed} inspected of {count} pending");
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn history_cursor() -> Result<()> {
        let mut store = json!({});
        history(
            &mut store,
            now(),
            Some("2026-12-01"),
            |_, _, offset, query| {
                assert_eq!(query, "cat:math.*");
                assert_eq!(offset, 0);
                Ok((
                    vec![json!({"id":"2610.00001","version":1,"signals":{"mentions_lean":false}})],
                    true,
                ))
            },
        )?;
        assert!(store["arxiv_math_queue"]["2610.00001v1"].is_string());
        assert_eq!(store["arxiv_math_scan"]["offset"], 1);
        assert!(store["papers"].is_null());
        Ok(())
    }
    #[test]
    fn detail_lookup() -> Result<()> {
        let mut store = json!({"hexagon_detail_queue":{"2612.00009v1":"2026-12-24"}});
        details(
            &mut store,
            now(),
            1,
            |_| {
                Ok(
                    json!({"status":"published","identifier":"2612.00009","versionNumber":1,"title":"test","publishedAt":"2026-12-24T10:00:00Z","comments":"https://github.com/author/new-lean"}),
                )
            },
            |_| {},
        )?;
        assert_eq!(
            store["papers"]["hexagon:2612.00009v1"]["paper"]["signals"]["code_links"][0],
            "https://github.com/author/new-lean"
        );
        assert!(!store["hexagon_details"]["2612.00009v1"].is_null());
        Ok(())
    }
    #[test]
    fn sweep_silent_announcements() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("discovery.json");
        let days = json!([{"date":"2026-12-24","announcement_refs":["2612.00001v2","2612.00002v1"],"papers":[]}]);
        let mut store = json!({"hexagon_detail_queue":{"2612.00003v1":"2026-12-24"}});
        let mut cache = json!({"owner/proof":{"repo":"owner/proof","status":"ok","lean":true,"lean_paths":["lean-toolchain"]}});
        let mut canonical = json!({});
        let mut session = Scan {
            cache: &mut cache,
            canonical: &mut canonical,
            token: None,
        };
        let read = |p: &Value| {
            if p["id"] == "2612.00001" {
                assert_eq!(p["version"], 2);
                ("https://github.com/owner/proof".into(), Value::Null)
            } else {
                ("A mathematical result".into(), Value::Null)
            }
        };
        let fetch = |source: &str, id: &str| {
            assert_eq!((source, id), ("arxiv", "2612.00001v2"));
            Ok(
                json!({"source":"arxiv","id":"2612.00001","version":2,"signals":{"mentions_lean":false,"github":[],"code_links":[]}}),
            )
        };
        session.sources(
            &mut store,
            &days,
            Sweep {
                path: &path,
                when: now(),
                limit: 1,
                hexagon_only: true,
            },
            read,
            fetch,
            |_| {},
        )?;
        assert_eq!(store["source_coverage"].as_object().unwrap().len(), 1);
        assert!(!store["source_coverage"]["hexagon:2612.00003v1"]["checked"].is_null());
        session.sources(
            &mut store,
            &days,
            Sweep {
                path: &path,
                when: now(),
                limit: 6,
                hexagon_only: false,
            },
            read,
            fetch,
            |_| {},
        )?;
        assert_eq!(store["source_coverage"].as_object().unwrap().len(), 3);
        assert_eq!(store["papers"].as_object().unwrap().len(), 1);
        assert_eq!(
            super::days(&store)[0]["papers"][0]["signals"]["github"][0]["repo"],
            "owner/proof"
        );
        Ok(())
    }

    #[test]
    fn failed_pages_preserve_cursors_and_retryable_details() -> Result<()> {
        let when = now();
        let mut store = json!({"arxiv_math_scan":{"offset":42,"end":"2026-01-02T01:00:00Z"},"hexagon_detail_queue":{"2601.00003v1":"2026-01-02","2601.00004v1":"2026-01-03"}});
        let before = store["arxiv_math_scan"].clone();
        assert!(
            history(
                &mut store,
                when,
                Some("2026-12-30"),
                |_, _, _, _| anyhow::bail!("Timeout")
            )
            .is_err()
        );
        assert_eq!(store["arxiv_math_scan"], before);
        details(
            &mut store,
            when,
            160,
            |id| {
                if id == "2601.00003v1" {
                    anyhow::bail!("Temporary error")
                } else {
                    Ok(json!({"status":"draft"}))
                }
            },
            |_| {},
        )?;
        assert!(store["hexagon_details"]["2601.00003v1"].is_null());
        assert_eq!(store["hexagon_details"]["2601.00004v1"], iso(when));
        assert!(store["papers"].is_null());
        Ok(())
    }
    #[test]
    fn unversioned_source_is_rechecked_before_recording_a_hash() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("discovery.json");
        let mut store = json!({"hexagon_detail_queue":{"2612.00003":"2026-12-24"}});
        let mut cache = json!({"owner/proof":{"repo":"owner/proof","status":"ok","lean":true,"lean_paths":["lean-toolchain"]}});
        let mut canonical = json!({});
        let mut session = Scan {
            cache: &mut cache,
            canonical: &mut canonical,
            token: None,
        };
        let read = |p: &Value| {
            let digest = if p["version"].is_null() {
                "unversioned"
            } else {
                assert_eq!(p["version"], 2);
                "pinned"
            };
            (
                "https://github.com/owner/proof".into(),
                json!({"observed_sha256":digest,"lean_files":1}),
            )
        };
        session.sources(
            &mut store,
            &json!([]),
            Sweep {
                path: &path,
                when: now(),
                limit: 1,
                hexagon_only: true,
            },
            read,
            |source, id| {
                assert_eq!(source, "hexagon");
                assert_eq!(id, "2612.00003");
                Ok(json!({"id":id,"source":source,"version":2,"signals":{"mentions_lean":false}}))
            },
            |_| {},
        )?;
        assert_eq!(
            store["papers"]["hexagon:2612.00003v2"]["paper"]["source_artifact"]["observed_sha256"],
            "pinned"
        );
        assert!(!store["source_coverage"]["hexagon:2612.00003"]["checked"].is_null());
        assert_eq!(store, load(&path)?);
        Ok(())
    }
    #[test]
    fn failed_sources_remain_pending_for_next_day() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("discovery.json");
        let mut store = json!({"hexagon_detail_queue":{"2612.00003v1":"2026-12-24"}});
        let when = now();
        let mut cache = json!({});
        let mut canonical = json!({});
        let mut session = Scan {
            cache: &mut cache,
            canonical: &mut canonical,
            token: None,
        };
        for h in [0, 23, 24] {
            session.sources(
                &mut store,
                &json!([]),
                Sweep {
                    path: &path,
                    when: when + TimeDelta::hours(h),
                    limit: 1,
                    hexagon_only: true,
                },
                |_| {
                    assert_ne!(h, 23);
                    ((if h == 0 { "" } else { "Paper text" }).into(), Value::Null)
                },
                |_, _| unreachable!(),
                |_| {},
            )?;
            let status = &store["source_coverage"]["hexagon:2612.00003v1"];
            assert_eq!(status["checked"].is_null(), h < 24);
            assert_eq!(
                status["attempted"],
                iso(if h < 24 {
                    when
                } else {
                    when + TimeDelta::hours(h)
                })
            );
        }
        Ok(())
    }
}
