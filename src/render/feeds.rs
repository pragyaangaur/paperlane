//! Source-specific build indexes, feeds, badge paths and source archive reports.
use super::*;

fn matched<'a>(entries: &'a [Entry], results: &V) -> HashMap<&'a str, Vec<&'a V>> {
    let mut matched = HashMap::new();
    for (p, _) in entries {
        for g in github(p) {
            if lc::linked_result(g, results).is_some() {
                matched
                    .entry(report_key(g))
                    .or_insert_with(Vec::new)
                    .push(p)
            }
        }
    }
    matched
}

impl Site<'_> {
    fn lean_index(&self, results: &V, papers: &HashMap<&str, Vec<&V>>) -> String {
        let mut order = results.pairs().collect::<Vec<_>>();
        order.sort_by_key(|(key, r)| (rank(r), r.s("repo").to_lowercase(), *key));
        let mut counts = [0usize; 5];
        let mut rows = String::new();
        for &(key, r) in &order {
            counts[rank(r)] += 1;
            let title = papers
                .get(key.as_str())
                .and_then(|ps| ps.first())
                .map(|first| {
                    format!(
                        r###"<span class="t">{}</span>"###,
                        tex_text(first.s("title"))
                    )
                })
                .unwrap_or_default();
            rows += &format!(
                r###"<li><a href="lean/{}.html"><img src="lean/{}.svg" alt="{}" loading="lazy"><span class="mono repo">{}</span>{title}"###,
                esc(key),
                esc(key),
                esc(badge::value(r)),
                esc(r.s("repo"))
            );
            if !lc::current_assumptions(&r["assumptions"]).list().is_empty() {
                rows += r#"<span class="mono faint assumed-tag">has input documentation</span>"#
            }
            if r.has("axioms") && compiled(r) {
                let n = r["axioms"].list().len();
                rows += &format!(
                    r###"<span class="mono faint assumed-tag">{} extra axiom{}</span>"###,
                    n,
                    plural(n)
                )
            }
            rows += "</a></li>";
        }
        let summary = format!(
            "{} project checks: {} build with no sorry, {} build with sorry, {} fail, {} too large to build within the time limit and {} could not be checked.",
            order.len(),
            counts[0],
            counts[1],
            counts[2],
            counts[3],
            counts[4]
        );
        let body = format!(
            r###"<div class="wrap">
  <header class="issue-head"><p class="kicker mono">lean builds</p><h1>Checked <em>projects</em></h1>
  <p class="lede small">{} project checks. Open a result to see what happened and copy its badge.</p></header>
  <p class="mono faint"><a href="checks.html">Browse recent papers →</a></p>
  <ul class="lean-list">{}</ul>
  <details class="prose lean-data technical-panel" id="data">
    <summary>Use the results</summary>
    <p>Every result is published each day in two files that other sites and tools are welcome to read. <a href="lean/papers.json">lean/papers.json</a> lists every paper that links a checked Lean project, keyed by arXiv id. Each entry links the arXiv paper, the code and its evidence page, and gives the build status, the sorry count, extra axioms, the commit, the toolchain, the Mathlib revision and the code licence. <a href="lean/feed.xml">lean/feed.xml</a> is an RSS feed of the newest checks.</p>
    <p>Versioned Source archive results have a separate <a href="lean/source-builds.json">source build JSON index</a>.</p>
    <p>The results themselves are free to reuse under <a href="https://creativecommons.org/licenses/by/4.0/" target="_blank" rel="noopener">CC BY 4.0</a> with a link back to Paperlane. The Lean code belongs to each paper's authors and stays under their own licence, which is why the licence is listed with every result.</p>
  </details>
</div>"###,
            count(order.len()),
            rows
        );
        self.page(
            "Lean builds · Paperlane",
            &body,
            "",
            &summary,
            "lean-index",
            "repositories",
            "lean.html",
            String::new(),
        )
    }

    pub(super) fn by_source(
        &self,
        source: &str,
        days: &[V],
        results: &V,
        licences: &V,
        history: &V,
    ) -> V {
        let base = self.base;
        let mut papers = BTreeMap::new();
        let entries = catalogue_papers(days);
        let matches = matched(&entries, results);
        let mut sorted = days.iter().collect::<Vec<_>>();
        sorted.sort_by_key(|day| day.s("date"));
        for day in sorted {
            for p in day["papers"].list() {
                let pid = p.s("id");
                let repos = github(p)
                    .iter()
                    .filter(|g| {
                        g.has("lean")
                            && matches
                                .get(report_key(g))
                                .is_some_and(|ps| ps.iter().any(|q| q["id"] == pid))
                            && lc::linked_result(g, results).is_some()
                    })
                    .collect::<Vec<_>>();
                if repos.is_empty() {
                    continue;
                }
                let url = if source == "arxiv" {
                    format!("https://arxiv.org/abs/{pid}")
                } else {
                    p["links"].s("abs").into()
                };
                let mut meta = json!({(source):pid,"title":p["title"],"listed":day["date"],"url":url,"repos":{}});
                if source == "hexagon" {
                    meta.extend_fields(json!({"source":"hexagon","arxiv_id":p["arxiv_id"],"contributors":p["authors"].list(),"paper_license":p["license"],"authorship_mode":p["authorship_mode"],"human_understanding":p["human_understanding"]}))
                }
                let e = papers.entry(pid).or_insert_with(|| meta.clone());
                if version(p) >= version(e) {
                    meta["listed"] = e["listed"].take();
                    meta["repos"] = e["repos"].take();
                    meta["version"] = p["version"].clone();
                    *e = meta;
                }
                for g in repos {
                    let key = report_key(g);
                    let r = &results[key];
                    let repo = fallback(r.s("repo"), key);
                    if e["repos"][repo].n("linked_version") > version(p) {
                        continue;
                    }
                    let links = github(p).iter().filter(|g| g["repo"] == repo);
                    let linked = if links.clone().any(unversioned) {
                        V::Null
                    } else {
                        p["version"].clone()
                    };
                    let discovery = links.clone().next().map(|g| &g["discovery"]);
                    let mut row = json!({"repo":repo,"url":format!("https://github.com/{repo}"),"page":format!("{base}/lean/{key}.html"),"badge":format!("{base}/lean/{key}.svg"),"label":label(r),"linked_version":linked,"discovery":discovery,"license":select(&licences[repo],&["spdx","name","url","checked_at"])});
                    // A repository can appear under many papers. Carry its exact
                    // project key here and borrow the report only when encoding.
                    for &field in LEAN_FIELDS {
                        row[field] = if field == "theorem_report" {
                            V::String(key.to_owned())
                        } else {
                            r[field].clone()
                        };
                    }
                    row.extend_fields(receipt_urls(
                        base,
                        &lc::evidence_record(repo, r, false).0,
                        r,
                    ));
                    row["assumptions"] = lc::current_assumptions(&r["assumptions"]);
                    row["axiom_files"] = lc::current_axiom_files(r);
                    row["external_inputs"] = lc::current_external_inputs(r);
                    row["paper_mapping"] = mapping(r, p);
                    row["history"] = V::Array(
                        history[key]
                            .list()
                            .iter()
                            .map(|h| {
                                let mut entry = V::Object(
                                    h.pairs()
                                        .filter(|(k, _)| *k != "evidence")
                                        .map(|(k, v)| (k.clone(), v.clone()))
                                        .collect(),
                                );
                                entry["record_url"] =
                                    json!(format!("{base}/{}", lc::history_evidence(repo, h).0));
                                entry
                            })
                            .collect(),
                    );
                    e["repos"][repo] = row;
                }
            }
        }
        for e in papers.values_mut() {
            let mut repos = std::mem::take(e["repos"].as_object_mut().unwrap());
            for r in repos.values_mut() {
                for m in r["paper_mapping"].as_array_mut().into_iter().flatten() {
                    m["matches_linked_version"] = m["current_version"].clone();
                    m["current_version"] = json!(m["version"] == e["version"]);
                }
            }
            e["repos"] = V::Array(repos.into_iter().map(|(_, r)| r).collect())
        }
        let about = format!(
            "Paperlane's Lean build checks for papers associated with public Lean projects, keyed by {source} id. 'builds' means the project compiled with no sorry on a clean machine. It does not mean the Lean statements match the theorems in the paper. Axioms beyond propext, Classical.choice and Quot.sound are listed under axioms (null when not checked). Each Lean project belongs to its authors: license gives the code licence GitHub detects on the repository's default branch (spdx null means no licence file, so the code is not licensed for reuse; license null means not looked up yet). declarations counts what the authors declared (generated names left out); theorems counts all theorem constants inspected by the axiom audit, including generated helpers. paper_mapping contains author scope and commit-pinned source links when supplied. build_seconds times lake build alone, and history lists every check, oldest first. Fields added later are null on older checks."
        );
        let mut data = json!({"schema":1,"generated":self.built,"about":about});
        data["papers"] = V::Object(papers.into_iter().map(|(k, v)| (k.into(), v)).collect());
        data
    }

    fn feed(&self, source: &str, data: &[&V], index: &V) -> Result<String> {
        let base = self.base;
        let mut rows = vec![];
        for source_data in data {
            for (_, e) in source_data["papers"].pairs() {
                for r in e["repos"].list() {
                    rows.push((r.s("checked_at"), e, r))
                }
            }
        }
        rows.sort_by_key(|row| std::cmp::Reverse(row.0));
        let mut items = vec![];
        let merge = index.pairs().next().is_some();
        for (when, e, r) in rows.into_iter().take(60) {
            let Ok(published) = timestamp(when) else {
                continue;
            };
            let key = if source == "all" {
                fallback(e.s("source"), "arxiv")
            } else {
                source
            };
            let source_name = if key == "arxiv" { "arXiv" } else { "Hexagon" };
            let desc = format!(
                r###"<p>{} ({source_name}:{})</p><p>{}: {}</p><p>Code licence: {}</p><p><a href="{}">{source_name}</a> · <a href="{}">code</a> · <a href="{}">evidence</a></p>"###,
                esc(e.s("title")),
                esc(e.s(key)),
                esc(r.s("repo")),
                esc(r.s("label")),
                esc(licenses::label(&r["license"])),
                esc(e.s("url")),
                esc(r.s("url")),
                esc(r.s("page"))
            );
            let mut item = format!(
                r###"<item><title>{}</title><link>{}</link><guid isPermaLink="false">lean:{}{}:{}:{}</guid><pubDate>{}</pubDate><description>{}</description></item>"###,
                esc(format!("{}: {}", r.s("label"), e.s("title"))),
                esc(r.s("page")),
                if key == "arxiv" { "" } else { "hexagon:" },
                esc(e.s(key)),
                esc(r.s("repo")),
                esc(when),
                published,
                esc(desc)
            );
            if merge {
                item = item.replace("&quot;", "\"").replace("&#x27;", "'") + "\n"
            }
            items.push((DateTime::parse_from_rfc3339(when)?, item))
        }
        for (id, e) in index.pairs() {
            let r = &e["result"];
            let (source, versioned_id) = artifacts::parse_id(id)?;
            let title = format!(
                "{}: {} source {versioned_id}",
                label(r),
                artifacts::source_name(id)
            );
            let guid = format!("lean:{source}-source:{versioned_id}:{}", r.s("checked_at"));
            let description = format!(
                "Independent Lean archive build; SHA-256: {}.",
                fallback(r.s("archive_sha256"), "unavailable")
            );
            items.push((DateTime::parse_from_rfc3339(r.s("checked_at"))?,format!(r#"<item><title>{}</title><link>{}</link><guid isPermaLink="false">{guid}</guid><pubDate>{}</pubDate><description>{description}</description></item>"#,xml(&title),xml(e.s("page")),timestamp(r.s("checked_at"))?)));
        }
        if merge {
            items.sort_by_key(|x| std::cmp::Reverse(x.0))
        }
        let items = items
            .into_iter()
            .take(60)
            .map(|(_, text)| text)
            .collect::<Vec<_>>()
            .join(if merge { "" } else { "\n" });
        let feed_path = match source {
            "arxiv" => "lean/feed.xml",
            "hexagon" => "lean/hexagon-feed.xml",
            _ => "feed.xml",
        };
        let built = chrono::NaiveDateTime::parse_from_str(&self.built, "%Y-%m-%d %H:%M UTC")?
            .and_utc()
            .format("%a, %d %b %Y %H:%M:%S %z")
            .to_string();
        let mut feed = format!(
            r###"<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0" xmlns:atom="http://www.w3.org/2005/Atom">
<channel>
<title>Paperlane: {}Lean build results</title>
<link>{}/lean.html</link>
<atom:link href="{}/{feed_path}" rel="self" type="application/rss+xml"/>
<description>Build results for Lean projects linked from {} papers, newest check first.</description>
<language>en</language>
<lastBuildDate>{}</lastBuildDate>
{}
</channel>
</rss>
"###,
            if source == "hexagon" { "Hexagon " } else { "" },
            esc(base),
            esc(base),
            if source == "all" {
                "arXiv and Hexagon"
            } else {
                source
            },
            built,
            items
        );
        if merge {
            feed = feed
                .replace(
                    r#"<?xml version="1.0" encoding="UTF-8"?>"#,
                    "<?xml version='1.0' encoding='utf-8'?>",
                )
                .replace(
                    r#"<rss version="2.0" xmlns:atom="http://www.w3.org/2005/Atom">"#,
                    r#"<rss xmlns:atom="http://www.w3.org/2005/Atom" version="2.0">"#,
                )
                .replace(
                    r#"type="application/rss+xml"/>"#,
                    r#"type="application/rss+xml" />"#,
                )
                .replace("\n</channel>\n</rss>\n", "</channel>\n</rss>\n");
        }
        Ok(feed)
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) fn lean_site(
        &self,
        results: &V,
        days: &[V],
        hex_days: &[V],
        entries: &[Entry],
        kept: &HashSet<String>,
        licences: &V,
        history: &V,
        archives: &V,
    ) -> Result<Vec<String>> {
        let papers = matched(entries, results);
        let mut paths = vec![];
        for (key, r) in results.pairs() {
            self.evidence(key, r, &history[key])?;
            self.write(format!("lean/{key}.svg"), badge::svg(r))?;
            self.write(
                format!("lean/{key}.json"),
                spaced(&badge::endpoint(r)) + "\n",
            )?;
            self.write(
                format!("lean/{key}.html"),
                self.repo_html(
                    r,
                    papers
                        .get(key.as_str())
                        .map(Vec::as_slice)
                        .unwrap_or_default(),
                    kept,
                    &licences[r.s("repo")],
                    &history[key],
                    key,
                ),
            )?;
            paths.push(format!("lean/{key}.html"))
        }
        paths.sort();
        paths.insert(0, "lean.html".into());
        self.write("lean.html", self.lean_index(results, &papers))?;
        let arxiv = self.by_source("arxiv", days, results, licences, history);
        let hex = self.by_source("hexagon", hex_days, results, licences, history);
        for (source, prefix, data) in [("arxiv", "", &arxiv), ("hexagon", "hexagon-", &hex)] {
            self.write(
                format!("lean/{prefix}papers.json"),
                source_json(data, results)?,
            )?;
            self.write(
                format!("lean/{prefix}feed.xml"),
                self.feed(source, &[data], &V::Null)?,
            )?;
            for (id, e) in data["papers"].pairs() {
                if let Some(best) = e["repos"].list().iter().min_by_key(|r| rank(r)) {
                    self.write(
                        format!("lean/{source}/{}.svg", id.replace('/', "-")),
                        badge::svg(best),
                    )?
                }
            }
        }
        let index = self.artifact_site(archives, &mut paths)?;
        self.write("feed.xml", self.feed("all", &[&arxiv, &hex], &index)?)?;
        Ok(paths)
    }

    fn artifact_site(&self, archives: &V, paths: &mut Vec<String>) -> Result<V> {
        let mut index = json!({});
        let base = self.base;
        for (identifier, observations) in archives.pairs() {
            let Some(r) = observations.list().last() else {
                continue;
            };
            let report = artifacts::report_path(identifier);
            let slug = artifacts::slug(identifier);
            let (source, versioned_id) = artifacts::parse_id(identifier)?;
            let label = artifacts::source_name(identifier);
            let prefix = "../../../";
            let mut records = vec![];
            let mut path = String::new();
            for observation in observations.list() {
                let (receipt, content) = artifacts::receipt(identifier, observation);
                self.write(&receipt, content)?;
                self.citation(
                    &receipt,
                    observation,
                    &format!("{label} {versioned_id}"),
                    &report,
                )?;
                let mut record = observation.clone();
                record.extend_fields(receipt_urls(base, &receipt, observation));
                records.push(record);
                path = receipt;
            }
            let current = records.last().unwrap();
            let mut facts = vec![
                ("result", esc(lc::label(r, false))),
                (
                    "source",
                    format!(
                        r###"<a href="{}">versioned {label} source archive</a>"###,
                        esc(r.s("source_url"))
                    ),
                ),
                (
                    "SHA-256",
                    format!(
                        "<code>{}</code>",
                        esc(fallback(r.s("archive_sha256"), "unavailable"))
                    ),
                ),
                ("folder", esc(fallback(r.s("path"), "root"))),
                ("Lean", esc(fallback(r.s("toolchain"), "unknown"))),
                ("Mathlib", esc(fallback(r.s("mathlib"), "unknown"))),
                ("checked", esc(r.s("checked_at"))),
                (
                    "record",
                    format!(
                        r###"<a href="{}">immutable JSON</a>"###,
                        current.s("record_url")
                    ),
                ),
            ];
            let mut detail = String::new();
            let mut log = String::new();
            if r.has("run") {
                facts.push((
                    "run",
                    format!(r###"<a href="{}">build run</a>"###, esc(r.s("run"))),
                ));
                log = format!(r#" · <a href="{}">Build log ↗</a>"#, esc(r.s("run")))
            }
            if r.has("detail") {
                facts.push(("detail", esc(lc::reported_detail(r))));
                detail = format!(
                    r###"<p class="result-error">{}</p>"###,
                    esc(lc::reported_detail(r))
                )
            }
            if compiled(r) {
                facts.push(("axioms", axioms_html(r)))
            }
            let summary = facts_html(facts);
            let history_links = records
                .iter()
                .rev()
                .map(|h| {
                    format!(
                        r###"<li>{} · {} · <a href="{}">record</a></li>"###,
                        esc(h.s("checked_at")),
                        esc(lc::label(h, false)),
                        h.s("record_url")
                    )
                })
                .collect::<String>();
            let badge_url = format!("{base}/lean/artifacts/{source}/{slug}.svg");
            let markdown = format!(
                "[![Paperlane Lean: {}]({badge_url})]({base}/{report})",
                badge::value(r)
            );
            let body = format!(
                r###"<div class="wrap prose lean-page simple-report"><header class="issue-head"><p class="kicker mono">{label} source files · {}</p><h1>{}.</h1><p class="lede small">{}</p></header><section class="simple-result">{}<div class="badge-actions"><img src="{slug}.svg" alt="{}"><button type="button" class="btn ghost" data-copy-from="#source-snippet">Copy badge</button>{}<button type="button" class="link mono" data-share="source-build">Share</button></div><pre id="source-snippet" hidden>{}</pre><p class="faint mono">Checked {} · <a href="{}">Source files ↗</a>{}</p></section><details class="technical-panel" data-panel="details"><summary>Full check details</summary><dl class="facts">{summary}</dl>{}{}<h2>Check history</h2><ul>{history_links}</ul><p>The recorded SHA-256 identifies the exact archive used for the check.</p></details></div>"###,
                esc(versioned_id),
                esc(simple_status(r.s("status"))),
                esc(status_sentence(r.s("status"))),
                detail,
                esc(badge::value(r)),
                citation_link(&path, r, prefix),
                esc(markdown),
                esc(date(r)),
                esc(r.s("source_url")),
                log,
                theorem_count_html(r),
                theorem_report_html(r)
            );
            let desc = format!(
                "Lean build of {label} {versioned_id} source files · {}. Inspect the archive checksum and build evidence.",
                result_status(r)
            );
            let metadata = structured_data(
                "WebPage",
                json!({"name":format!("{label} source build {versioned_id}"),"url":format!("{base}/{report}"),"citation":current["record_url"]}),
            ) + &json_link(current.s("record_url"));
            self.write(
                &report,
                self.page(
                    &format!("{label} source build {versioned_id} · Paperlane"),
                    &body,
                    prefix,
                    &desc,
                    "lean-repo",
                    "",
                    &report,
                    metadata,
                ),
            )?;
            self.write(Path::new(&report).with_extension("svg"), badge::svg(r))?;
            index[identifier] = json!({(source):versioned_id,"source":source,"page":format!("{base}/{report}"),"badge":badge_url,"result":current,"history":records});
            paths.push(report)
        }
        let mut output = json!({"schema":1});
        output["builds"] = index;
        self.write("lean/source-builds.json", pretty(&output)?)?;
        Ok(output["builds"].take())
    }
}
const LEAN_FIELDS: &[&str] = &[
    "status",
    "sorries",
    "depends_on_sorry",
    "theorems",
    "declarations",
    "axioms",
    "axiom_note",
    "reason",
    "lean_errors",
    "detail",
    "reviewed_at",
    "commit",
    "source",
    "requested_commit",
    "toolchain",
    "mathlib",
    "path",
    "assumptions",
    "reports",
    "lean_files",
    "lean_lines",
    "build_seconds",
    "checked_at",
    "run",
    "theorem_report",
    "custom_build",
    "custom_build_requirement",
    "build_targets",
    "build_errors",
    "staged_build",
];

fn source_json(index: &V, results: &V) -> Result<String> {
    crate::encoding::pretty_resolved(index, &|depth, field, key| {
        // Only papers.<id>.repos[<index>].theorem_report holds a reference.
        // Nested fields of the original evidence must pass through untouched.
        if depth != 4 || field != "theorem_report" {
            return Ok(None);
        }
        let Some(row) = key.as_str().and_then(|k| results.get(k)) else {
            anyhow::bail!("Unknown project in source index: {key}")
        };
        Ok(Some(&row["theorem_report"]))
    })
}

#[test]
fn source_json_borrows_the_exact_project_and_preserves_the_wire_format() -> Result<()> {
    let report = json!({"rows":[{"name":"∀ x","theorem_report":"unchanged"}]});
    let results = json!({"a/b":{},"_projects/scoped":{"theorem_report":report}});
    let index = json!({"papers":{"x":{"repos":[{"theorem_report":"a/b"},{"theorem_report":"_projects/scoped"}]}}});
    let full =
        json!({"papers":{"x":{"repos":[{"theorem_report":null},{"theorem_report":report}]}}});
    assert_eq!(source_json(&index, &results)?, pretty(&full)?);
    assert!(source_json(&index, &json!({})).is_err());
    Ok(())
}
