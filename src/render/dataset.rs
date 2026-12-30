//! Public API, research downloads, author lookups and coverage statistics.
use super::*;

fn incomplete_panel(groups: &BTreeMap<&str, Vec<&str>>, results: &V) -> String {
    if groups.is_empty() {
        return String::new();
    }
    let mut sections = String::new();
    for &(reason, label) in coverage::INCOMPLETE_REASONS {
        let Some(keys) = groups.get(reason) else {
            continue;
        };
        let mut links = String::new();
        for &key in keys {
            let r = &results[key];
            let mut name = r.s("repo").to_owned();
            if r.has("path") {
                name += " / ";
                name += r.s("path")
            }
            let revision = fallback(r.s("commit"), r.s("requested_commit"));
            if !revision.is_empty() {
                name += " · ";
                name += short(revision, 8)
            }
            links += &format!(
                r###"<li><a href="lean/{}.html">{}</a></li>"###,
                esc(key),
                esc(name)
            )
        }
        sections += &format!(
            "<details><summary>{} · {}</summary><ul>{}</ul></details>",
            esc(label),
            count(keys.len()),
            links
        )
    }
    let n = groups.values().map(Vec::len).sum();
    let title = if n == 1 {
        "Why was one project check incomplete?".into()
    } else {
        format!("Why were {} project checks incomplete?", count(n))
    };
    format!(
        r###"<details class="technical-panel incomplete-projects" id="incomplete-projects"><summary>{title}</summary>{}</details>"###,
        sections
    )
}

fn comparison_panel(comparisons: &V) -> String {
    let mut items = comparisons.pairs().collect::<Vec<_>>();
    if items.is_empty() {
        return String::new();
    }
    let flagged = items
        .iter()
        .filter(|(_, c)| c.has("possible_regression"))
        .count();
    items.sort_by_key(|(repo, c)| (!c.has("possible_regression"), repo.to_lowercase()));
    let mut rows = String::new();
    for (repo, c) in &items {
        let label = if c.has("possible_regression") {
            "Possible regression"
        } else {
            "Inconclusive"
        };
        rows += &format!(
            r###"<li><a href="lean/{}.html">{}</a><br>{label} · {} Last clean on {}.</li>"###,
            esc(repo),
            esc(repo),
            esc(c.s("explanation")),
            esc(date(c))
        )
    }
    format!(
        r###"<details class="technical-panel comparisons" id="comparisons"><summary>Changes since a clean build · {flagged} possible {} · {} inconclusive</summary><p>We flag failures or proof gaps on a different commit in the same project directory. Open a report to compare the evidence.</p><ul>"###,
        if flagged == 1 {
            "regression"
        } else {
            "regressions"
        },
        items.len() - flagged
    ) + &rows
        + "</ul></details>"
}

impl Site<'_> {
    pub(super) fn dataset(
        &self,
        entries: &[Entry],
        results: &V,
        licences: &V,
    ) -> Result<Vec<String>> {
        let base = self.base;
        let mut rows = vec![];
        let mut records = HashMap::new();
        for (p, _) in entries {
            for g in github(p) {
                let Some(r) = lc::linked_result(g, results) else {
                    continue;
                };
                let repo = g.s("repo");
                let key = report_key(g);
                let record = records
                    .entry(key)
                    .or_insert_with(|| lc::evidence_record(repo, r, false).0);
                let custom = &r["custom_build"];
                rows.push(json!({"source":p["source"],"id":p["id"],"version":p["version"],"paper_url":p["links"]["abs"],"linked_version":g["linked_version"],
            "discovery":g["discovery"],"linked_revision":g["linked_revision"],"repo":repo,"url":format!("https://github.com/{repo}"),"path":r["path"],
            "commit":r["commit"],"checked_at":r["checked_at"],"status":r["status"],"label":label(r),"toolchain":r["toolchain"],"sorries":r["sorries"],
            "depends_on_sorry":r["depends_on_sorry"],"theorems":r["theorems"],"reason":r["reason"],"seconds":r["seconds"],
            "custom_scope":custom["scope"],"custom_outcome":custom["outcome"],"license":select(&licences[repo],&["spdx","url","checked_at"]),
            "page":format!("{base}/lean/{key}.html"),"record_url":format!("{base}/{record}")}));
            }
        }
        let key = |row: &V| {
            (
                row.s("source").to_owned(),
                row.s("id").to_owned(),
                row.s("repo").to_owned(),
            )
        };
        rows.sort_by_cached_key(key);
        let mut data = String::new();
        for row in &rows {
            writeln!(data, "{row}")?
        }
        self.write("lean/v1/builds.jsonl", &data)?;
        let dataset = self.out.join("lean/v1");
        let revision = env::var("PAPERLANE_DATA_REVISION")
            .ok()
            .filter(|s| !s.is_empty());
        let mut manifest = json!({"schema":1,"file":"builds.jsonl","sha256":format!("{:x}",Sha256::digest(data.as_bytes())),
    "rows":rows.len(),"repositories":rows.iter().map(|r|r.s("repo")).collect::<HashSet<_>>().len(),"bytes":data.len(),"base_url":base,"revision":revision,"bundle":"builds.zip"});
        manifest["downloads"] = coverage::snapshots(&dataset, &rows, &manifest["revision"])?;
        let mut files = vec![];
        let snapshots = Path::new("data/snapshots");
        if snapshots.is_dir() {
            copy_tree(snapshots, &dataset.join("snapshots"))?;
            for item in fs::read_dir(snapshots)? {
                let name = item?.file_name().to_string_lossy().into_owned();
                if name.ends_with(".zip") {
                    files.push(name)
                }
            }
            files.sort_by(|a, b| b.cmp(a));
            manifest["archives"] = json!(
                files
                    .iter()
                    .map(|s| format!("snapshots/{s}"))
                    .collect::<Vec<_>>()
            );
        }
        self.write(
            "lean/v1/manifest.json",
            crate::dump(&manifest, Some(2), true, false)? + "\n",
        )?;
        coverage::write_bundle(&dataset)?;
        Ok(files)
    }

    pub(super) fn overview(
        &self,
        entries: &[Entry],
        results: &V,
        history: &V,
        archives: &V,
        snapshots: &[String],
    ) -> Result<()> {
        let base = self.base;
        let mut counts = json!({});
        let mut sources = json!({});
        let mut seen = BTreeSet::new();
        let mut receipts = HashSet::new();
        let mut checked_ids = HashSet::new();
        let mut outcomes = json!({"builds":0,"sorry":0,"fails":0,"timeout":0,"error":0});
        let mut first = BTreeMap::<String, usize>::new();
        let mut authors = json!({"schema":1,"authors":{},"papers":{}});
        for (p, _) in entries {
            let key = ident(p);
            let slug = slug(p);
            let mut projects = vec![];
            for g in github(p) {
                let repo = g.s("repo");
                let state = project_status(g, results);
                let r = lc::linked_result(g, results);
                let mut item = json!({"name":repo,"status":state,"label":r.map(result_status).unwrap_or_else(||simple_status(state))});
                if let Some(r) = r {
                    let k = report_key(g);
                    seen.insert(k);
                    item.extend_fields(json!({"report":format!("lean/{k}.html"),"badge":format!("lean/{k}.svg"),"commit":r["commit"],"checked_at":r["checked_at"],"path":r["path"]}));
                    item.extend_fields(receipt_urls(
                        base,
                        &lc::evidence_record(repo, r, false).0,
                        r,
                    ));
                    item["mappings"] = mapping(r, p);
                    let text = summary(&item["mappings"]);
                    if !text.is_empty() {
                        item["evidence"] = json!(text)
                    }
                }
                projects.push(item)
            }
            if p.has("source_artifact") {
                let a = &p["source_artifact"];
                let mut item = json!({"name":"Source archive","status":"source-only","label":"Lean files found"});
                if a.has("result") {
                    let r = &a["result"];
                    let report = artifacts::report_path(r.s("artifact_id"));
                    item.extend_fields(json!({"status":r["status"],"label":result_status(r),"report":report,"badge":report.trim_end_matches(".html").to_owned()+".svg","archive_sha256":r["archive_sha256"],"checked_at":r["checked_at"]}));
                    item.extend_fields(receipt_urls(
                        base,
                        &artifacts::receipt(r.s("artifact_id"), r).0,
                        r,
                    ))
                }
                projects.push(item)
            }
            let stage = coverage::backlog(&projects, github(p));
            let checked = stage == "checked";
            let clean = projects.iter().any(|r| r["status"] == "builds");
            let cross = if source(p) == "hexagon" && hexagon::ARXIV_RE.is_match(p.s("arxiv_id")) {
                Some(p.s("arxiv_id"))
            } else {
                None
            };
            if checked {
                let best = projects
                    .iter()
                    .filter(|r| r.has("record_url"))
                    .min_by_key(|r| rank(r))
                    .unwrap();
                increment(&mut outcomes, best.s("status"), 1);
                checked_ids.insert(if let Some(id) = cross {
                    format!(
                        "arxiv:{}",
                        id.rsplit_once('v')
                            .filter(|(_, v)| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()))
                            .map(|(s, _)| s)
                            .unwrap_or(id)
                    )
                } else {
                    key.clone()
                });
                receipts.extend(
                    projects
                        .iter()
                        .filter(|r| r.has("record_url"))
                        .map(|r| r.s("record_url").to_owned()),
                );
                let mut dates: Vec<_> = projects
                    .iter()
                    .filter(|r| r.has("checked_at"))
                    .map(date)
                    .collect();
                for (r, g) in projects.iter().zip(github(p)) {
                    if !r.has("commit") {
                        continue;
                    }
                    for h in history[report_key(g)].list() {
                        let prev = if h.has("evidence") { &h["evidence"] } else { h };
                        if h.has("checked_at")
                            && prev["path"] == r["path"]
                            && (!g.has("linked_revision") || g["linked_revision"] == h["commit"])
                        {
                            dates.push(date(h))
                        }
                    }
                }
                if let Some(min) = dates.iter().min() {
                    *first.entry(min.to_string()).or_default() += 1
                }
            }
            increment(&mut counts, stage, 1);
            increment(&mut counts, "clean", usize::from(clean));
            increment(
                &mut counts,
                "gaps",
                usize::from(projects.iter().any(|r| r["status"] == "sorry")),
            );
            let group = &mut sources[source(p)];
            if group.is_null() {
                *group = json!({"listed":0,"checked":0,"clean":0})
            }
            increment(group, "listed", 1);
            increment(group, "checked", usize::from(checked));
            increment(group, "clean", usize::from(clean));
            let page_url = format!("p/{slug}.html");
            let mut record = json!({"schema":1,"key":key,"stage":stage,"version":p["version"],"title":p["title"],"authors":p["authors"].list(),"source_url":p["links"]["abs"],"page":format!("{base}/{page_url}"),"projects":projects});
            if let Some(id) = cross {
                record["arxiv_id"] = json!(id)
            }
            if projects.len() == 1 && projects[0].get("commit").is_some() {
                record["paper_badge"] = json!(format!("lean/{}/{}.svg", source(p), anchor(p)))
            }
            self.write(
                format!("lean/v1/{}/{}.json", source(p), anchor(p)),
                pretty(&record)?,
            )?;
            let cards = projects
                .iter()
                .map(|project| {
                    let mut card = json!({});
                    for field in ["name", "label", "badge", "report", "evidence"] {
                        if let Some(v) = project.get(field) {
                            card[field] = v.clone()
                        }
                    }
                    card
                })
                .collect::<Vec<_>>();
            authors["papers"][&key] = json!({"title":p["title"],"version":p["version"],"page":page_url,"paper_badge":record["paper_badge"],"projects":cards});
            let mut distinct = HashSet::new();
            for author in p["authors"].strings() {
                if author.trim().is_empty() || !distinct.insert(author) {
                    continue;
                }
                let list = &mut authors["authors"][author];
                if list.is_null() {
                    *list = json!([])
                }
                list.as_array_mut().unwrap().push(json!(key));
            }
        }
        self.write("lean/v1/authors.json", authors.to_string())?;
        let today = chrono::NaiveDate::parse_from_str(&self.built[..10], "%Y-%m-%d")?;
        let dates = (0..14)
            .rev()
            .map(|i| (today - chrono::Duration::days(i)).to_string())
            .collect::<Vec<_>>();
        let mut daily = HashMap::<&str, usize>::new();
        for (repo, r) in results.pairs() {
            let times = history[repo]
                .list()
                .iter()
                .chain([r])
                .filter_map(|h| h["checked_at"].as_str())
                .collect::<HashSet<_>>();
            for t in times {
                *daily.entry(short(t, 10)).or_default() += 1
            }
        }
        let mut trend = json!({});
        let mut cumulative = json!({});
        let mut peak = 1;
        for day in &dates {
            let n = daily.get(day.as_str()).copied().unwrap_or_default();
            peak = peak.max(n);
            trend[day] = json!(n);
            cumulative[day] = json!(first.range(..=day.clone()).map(|(_, n)| *n).sum::<usize>())
        }
        let mut statuses = json!({});
        let mut comparisons = json!({});
        let mut groups = BTreeMap::new();
        let mut reasons = json!({});
        for &key in &seen {
            increment(&mut statuses, results[key].s("status"), 1);
            if let Some(c) = coverage::comparison(&results[key], &history[key]) {
                comparisons[key] = c
            }
        }
        let mut ordered = seen.iter().copied().collect::<Vec<_>>();
        ordered.sort_by_key(|&k| results[k].s("repo").to_lowercase());
        for &k in &ordered {
            if results[k]["status"] == "error" {
                let reason = coverage::incomplete_reason(&results[k]);
                groups.entry(reason).or_insert_with(Vec::new).push(k);
                increment(&mut reasons, reason, 1)
            }
        }
        ordered.sort_by_key(|&k| (results[k].s("checked_at"), k));
        let mut latest = json!({});
        for k in ordered {
            latest[results[k].s("repo").to_lowercase()] = results[k]["status"].clone()
        }
        let mut repository_statuses = json!({});
        for (_, state) in latest.pairs() {
            increment(
                &mut repository_statuses,
                state.as_str().unwrap_or_default(),
                1,
            )
        }
        let mut stats = json!({"schema":1,"generated":self.built,"clean":counts.n("clean"),"candidate":counts.n("candidate"),"review":counts.n("review"),"comparisons":comparisons,"current_papers_by_first_check":cumulative,"papers":entries.len(),"checked":counts.n("checked"),"with_gaps":counts.n("gaps"),"checked_after_explicit_links":checked_ids.len(),"distinct_receipts":receipts.len(),"paper_outcomes":outcomes,"unlocated":counts.n("unlocated"),"sources":sources,"repositories":latest.pairs().count(),"projects":seen.len(),"repository_statuses":repository_statuses,"project_statuses":statuses,"incomplete_project_reasons":reasons,"archive_versions":archives.pairs().filter(|(_,r)|!r.list().is_empty()).count(),"repository_checks_by_day":trend});
        let past = lc::load(Path::new("data/coverage-history.json"))?;
        let mut by_day = json!({});
        for d in &dates[..13] {
            if let Some(r) = past.get(d) {
                by_day[d] = r.clone()
            }
        }
        by_day[&dates[13]] = json!({"listed":entries.len(),"checked":counts.n("checked"),"clean":counts.n("clean"),"revision":env::var("PAPERLANE_DATA_REVISION").ok()});
        stats["coverage_by_day"] = by_day;
        self.write(
            "lean/v1/stats.json",
            crate::dump(&stats, Some(2), true, false)? + "\n",
        )?;
        let table = stats["coverage_by_day"]
            .as_object()
            .unwrap()
            .iter()
            .rev()
            .map(|(day, row)| {
                format!(
                    r###"<tr><th scope="row">{}{}</th><td>{}</td><td>{}</td><td>{}</td></tr>"###,
                    &day[5..],
                    if day == &dates[13] { " · now" } else { "" },
                    count(row.n("listed")),
                    count(row.n("checked")),
                    count(row.n("clean"))
                )
            })
            .collect::<String>();
        let archive_links = snapshots
            .iter()
            .map(|f| {
                format!(
                    r###"<a download href="lean/v1/snapshots/{}">{} (ZIP)</a>"###,
                    esc(f),
                    esc(f.trim_end_matches(".zip"))
                )
            })
            .collect::<String>();
        let columns=dates.iter().map(|day|{let n=trend.n(day);format!(r###"<div><b>{n}</b><i style="height:{:.1}px"></i><time datetime="{day}">{}</time></div>"###,(n*120) as f64/peak as f64,&day[8..])}).collect::<String>();
        let mut bars = String::new();
        for (s, l) in [("arxiv", "arXiv"), ("hexagon", "Hexagon")] {
            let Some(g) = sources.get(s) else { continue };
            let pct = format!(
                "{:.1}%",
                g.n("checked") as f64 / g.n("listed") as f64 * 100.
            );
            bars += &format!(
                r###"<div><strong>{}</strong><span>{} discovered · {} checked ({}) · {} with a clean build</span><progress value="{}" max="{}"></progress></div>"###,
                esc(l),
                count(g.n("listed")),
                count(g.n("checked")),
                pct,
                count(g.n("clean")),
                g.n("checked"),
                g.n("listed")
            )
        }
        let rows = lc::STATUSES
            .iter()
            .map(|state| {
                format!(
                    "<div><dt>{}</dt><dd>{}</dd></div>",
                    esc(simple_status(state)),
                    count(statuses.n(state))
                )
            })
            .collect::<String>();
        let outcome_rows = [
            "Clean build",
            "Build with gaps",
            "Build failed",
            "Timed out",
            "Incomplete",
        ]
        .into_iter()
        .zip(lc::STATUSES)
        .map(|(label, s)| {
            let n = count(outcomes.n(s));
            format!("<div><dt>{label}</dt><dd>{n}</dd></div>")
        })
        .collect::<String>();
        let fixed = if archive_links.is_empty() {
            String::new()
        } else {
            format!("<p>Fixed snapshots · {archive_links}</p>")
        };
        let body = format!(
            r###"<div class="wrap insights"><header class="issue-head"><p class="kicker mono">Updated {}</p><h1>Build <em>coverage.</em></h1>
<p class="lede small">Of {} paper records discovered by Paperlane, <strong>{}</strong> have a check and <strong>{}</strong> have at least one clean build.</p></header>
<p>We catalogue papers that mention Lean or have evidence of a Lean project. Each source ID counts once, even when several versions exist.</p>
<section class="source-bars">{bars}</section>
<p>Grouping checked records by explicit arXiv links leaves <strong>{}</strong> records. Other duplicates may remain. The checks refer to <strong>{}</strong> distinct build receipts. Several papers can share a build, and one paper can have several builds.</p>
<h2>Outcomes for {} checked records</h2>
<dl class="status-counts">{outcome_rows}</dl>
<p>Each record counts once, in the first applicable group above. For example, a clean build takes precedence over a timeout on another linked project. A clean build means the project compiled without detected proof gaps. It does not verify the entire paper.</p>
<p>Across all linked projects, {} records have a build with gaps, including records that also have a clean build.</p>
<p><a href="reproducibility.html">What happened when we rebuilt the code? Read the December study →</a></p>
<h2>Awaiting a first check</h2>
<dl class="status-counts"><div><dt>Candidate project located</dt><dd>{}</dd></div>
<div><dt>Link or source needs review</dt><dd>{}</dd></div>
<div><dt>Code still to locate</dt><dd>{}</dd></div></dl>
<h2>Coverage over time</h2>
<p>Each row counts paper records in that day’s catalogue, using the current matching rules. Earlier rows use the last stored revision of each UTC day. The latest row updates with this site.</p>
<table class="coverage-history"><thead><tr><th scope="col">UTC</th><th scope="col">Discovered</th><th scope="col">Checked</th><th scope="col">Clean</th></tr></thead><tbody>{table}</tbody></table>
<h2>Daily repository checks</h2><p class="mono">{} to {} · UTC · includes rechecks</p>
<div class="check-trend mono">{columns}</div>
<h2>{} projects in {} repositories</h2><dl class="status-counts">{rows}</dl>
<p>A shared repository can contain independent projects. Each pinned directory and revision has its own result. The chart includes historical repository checks, including projects no longer linked. We track {} source archive versions separately.</p>
{}
{}
<h2>Download the research dataset</h2>
<p>One row per paper and matched repository. Includes toolchains, proof gaps and links to build receipts. Source archives are separate.</p>
<p><a download href="lean/v1/builds.zip">All formats and checksums (ZIP)</a> · <a download href="lean/v1/builds.csv">CSV</a> · <a download href="lean/v1/builds.json">JSON</a> · <a download href="lean/v1/builds.jsonl">JSON Lines</a></p>
{}
<p><a href="lean/v1/stats.json">Statistics JSON</a> · <a href="lean/v1/manifest.json">Dataset manifest</a> · <a href="authors.html">Find an author</a></p></div>"###,
            esc(&self.built),
            count(entries.len()),
            count(counts.n("checked")),
            count(counts.n("clean")),
            count(checked_ids.len()),
            count(receipts.len()),
            count(counts.n("checked")),
            count(counts.n("gaps")),
            count(counts.n("candidate")),
            count(counts.n("review")),
            count(counts.n("unlocated")),
            dates[0],
            dates[13],
            count(seen.len()),
            count(stats.n("repositories")),
            count(stats.n("archive_versions")),
            incomplete_panel(&groups, results),
            comparison_panel(&comparisons),
            fixed
        );
        self.write("stats.html",self.page("Build coverage · Paperlane",&body,"","Explore Lean build coverage on arXiv and Hexagon and download Paperlane’s open build records, toolchains and receipt links.","page","stats","stats.html",dataset_metadata(base)))?;
        let body = r###"<div class="wrap insights"><header class="issue-head"><p class="kicker mono">Author dashboard</p>
<h1>Find your <em>papers.</em></h1><p class="lede small">Search by an author's published name to find reports and copy README badges.</p></header>
<label class="catalog-search"><span class="sr">Author name</span><input id="author-q" type="search" placeholder="Search by name" autocomplete="off"></label>
<p id="author-count" role="status" class="mono">Loading names…</p><div id="author-list"></div>
<p class="mono">Names come from paper metadata. Different people may share a name, and spelling variants appear separately.</p>
<noscript><a href="lean/v1/authors.json">Download the author index</a></noscript></div>"###;
        self.write("authors.html",self.page("Author dashboard · Paperlane",body,"","Find an author’s Lean projects and paper checks on arXiv and Hexagon. Get reports and README badges.","page","authors","authors.html",String::new()))
    }
}
