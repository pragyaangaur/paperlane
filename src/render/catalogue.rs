//! Searchable catalogue rows, one-off lookups, paper pages and source directories.
use super::*;

pub(super) fn summary(mappings: &V) -> String {
    let rows = mappings
        .list()
        .iter()
        .filter(|m| m.has("current_version"))
        .flat_map(|m| m["results"].list())
        .collect::<Vec<_>>();
    if rows.is_empty() {
        return String::new();
    }
    let found = rows
        .iter()
        .filter(|row| row["declaration_found"] == true)
        .count();
    if found == 0 {
        return "Mapped declarations have not been confirmed in the displayed report.".into();
    }
    let noun = if rows.len() == 1 {
        "declaration"
    } else {
        "declarations"
    };
    format!(
        "{found} of {} mapped {noun} found in the compiled report.",
        rows.len()
    )
}

pub(super) fn paper_projects(site: &Site, p: &V, results: &V) -> String {
    let prefix = "../";
    let mut rows = String::new();
    for g in github(p).iter().chain(
        p.get("source_artifact")
            .filter(|_| p.has("source_artifact")),
    ) {
        let archive = !g.has("repo");
        let (name, code, result, fallback) = if archive {
            (
                "Paper source archive",
                g.s("url").to_owned(),
                &g["result"],
                "source-only",
            )
        } else {
            let repo = g.s("repo");
            (
                repo,
                format!("https://github.com/{repo}"),
                lc::linked_result(g, results).unwrap_or(&V::Null),
                project_status(g, results),
            )
        };
        let status = result.s("status");
        let (status, verdict, actions, mut detail, date) = if !result.is_null() {
            let report = if archive {
                prefix.to_owned() + &artifacts::report_path(result.s("artifact_id"))
            } else {
                format!("{prefix}lean/{}.html", report_key(g))
            };
            let svg = report.trim_end_matches(".html").to_string() + ".svg";
            let mut actions = format!(r###"<a href="{}">View build report →</a>"###, esc(&report));
            actions += &format!(
                r###"<button class="link mono" data-copy-badge="{}" data-report="{}">Copy badge</button>"###,
                esc(svg),
                esc(report)
            );
            let record = if result.has("artifact_id") {
                artifacts::receipt(result.s("artifact_id"), result).0
            } else {
                site.record_path(report_key(g), name, result)
            };
            actions += &citation_link(&record, result, prefix);
            let mut detail = String::new();
            if matches!(status, "fails" | "error" | "timeout") {
                detail = format!(
                    r###"<p class="result-error">{}. {}</p>"###,
                    esc(label(result)),
                    esc(lc::reported_detail(result))
                )
            }
            if result_status(result) == "Partial check passed" {
                detail = format!(
                    r###"<p class="progress-return">{}</p>"###,
                    esc(lc::reported_detail(result))
                )
            }
            detail += &build_errors_html(result);
            if !archive {
                let text = summary(&mapping(result, p));
                if !text.is_empty() {
                    detail += &format!(
                        r###"<p class="result-note">{} See the formalization details below for scope and source links.</p>"###,
                        esc(text)
                    )
                }
            }
            (
                status,
                result_status(result),
                actions,
                detail,
                format!(
                    r###"<span class="mono faint">Checked {}</span>"###,
                    esc(date(result))
                ),
            )
        } else {
            (
                fallback,
                simple_status(fallback),
                format!(r#"<a href="{}">View source ↗</a>"#, esc(&code)),
                String::new(),
                String::new(),
            )
        };
        if status == "unmatched" {
            detail=r#"<p class="result-note">We could not match a check to this paper’s revision and project folder.</p>"#.into()
        }
        rows += &format!(
            r###"<li><div><a href="{}" class="project-name">{}</a><span class="status-pill {status}">{}</span></div>{detail}<div class="request-actions">{actions}{date}</div></li>"###,
            esc(code),
            esc(name),
            esc(verdict)
        );
    }
    if rows.is_empty() {
        "<p>We have not located a public Lean project for this paper yet.</p>".into()
    } else {
        format!(r#"<ul class="request-projects paper-projects">{rows}</ul>"#)
    }
}

fn archive_status(artifact: &V) -> String {
    if artifact.has("result") {
        label(&artifact["result"])
    } else if artifacts::project_path(artifact).is_some() {
        "awaiting archive check".into()
    } else {
        "Lake project not located".into()
    }
}

pub(super) fn catalogue_links(p: &V, results: &V) -> String {
    let prefix = "../";
    let mut parts = String::new();
    for g in github(p) {
        let repo = g.s("repo");
        let state = project_status(g, results);
        let (status, path) = match lc::linked_result(g, results) {
            Some(r) => (label(r), format!("{prefix}lean/{}.html", report_key(g))),
            None => (
                simple_status(state).into(),
                format!("https://github.com/{repo}"),
            ),
        };
        let older = if g.has("linked_version") && g["linked_version"] != p["version"] {
            format!(
                r###" <span class="faint">linked in v{}</span>"###,
                g["linked_version"]
            )
        } else {
            String::new()
        };
        let mut provenance = String::new();
        if g.has("discovery_url") && signals::github_repo(g.s("discovery_url")).is_some() {
            provenance = format!(
                r###" <a class="mono faint" href="{}">{}</a>"###,
                esc(g.s("discovery_url")),
                esc(fallback(g.s("discovery"), "paper link"))
            )
        } else if g.has("discovery") {
            provenance = format!(
                r###" <span class="mono faint">{}</span>"###,
                esc(g.s("discovery"))
            )
        }
        if g.has("linked_revision") {
            provenance += &format!(
                r###" <span class="mono faint">cites {}</span>"###,
                esc(short(g.s("linked_revision"), 12))
            )
        }
        parts += &format!(
            r###"<li><a href="{}" class="catalog-repo mono">{}</a>{} <span class="status-pill {state}">{}</span>{}</li>"###,
            esc(path),
            esc(repo),
            older,
            esc(status),
            provenance
        )
    }
    if !parts.is_empty() {
        parts = format!(r#"<ul class="catalog-repos">{parts}</ul>"#)
    }
    if p.has("source_artifact") {
        let a = &p["source_artifact"];
        let source = source_name(p);
        let link = if a.has("result") {
            format!(
                r###"<a href="{prefix}{}">{source} source build report</a>"###,
                artifacts::report_path(a["result"].s("artifact_id"))
            )
        } else {
            format!(
                r#"<a href="{}">{source} source archive</a>"#,
                esc(a.s("url"))
            )
        };
        parts += &format!(
            r###"<p class="mono faint">{link} · {} Lean files · <span class="status-pill {}">{}</span></p>"###,
            count(a.n("lean_files")),
            fallback(a["result"].s("status"), "queued"),
            esc(archive_status(a))
        )
    }
    if parts.is_empty() {
        parts += r#"<p class="mono faint">Lean mentioned · repository not yet located</p>"#
    }
    parts
}

pub(super) fn paper_note(p: &V, reference: &str, states: &[&str]) -> String {
    if states.contains(&"unlocated") || states.contains(&"unmatched") {
        let question = if states.contains(&"unlocated") {
            "Know where the Lean code is?"
        } else {
            "Know which revision and folder to check?"
        };
        let body = format!(
            r###"Paper: {}
Version: {}

Public repository link:
Commit or tag, if known:
Lean project folder, if nested:
Where the paper and code are linked (e.g. README):
"###,
            p["links"].s("abs"),
            reference
        );
        let url = github_issue(&format!("Lean code for {reference}"), &body);
        format!(
            r###"<p id="code" class="result-note">{question} <a href="{}" data-code-suggestion>Suggest it in a public GitHub issue ↗</a></p>"###,
            esc(url)
        )
    } else if states.contains(&"builds") {
        r#"<p class="faint result-note">A green badge means the Lean project built successfully. Open the report for proof gaps, assumptions and the exact code checked.</p>"#.into()
    } else {
        String::new()
    }
}

pub(super) fn paper_mappings(p: &V, base: &str, results: &V) -> (String, String) {
    let mut html = String::new();
    let mut md = vec![];
    for g in github(p) {
        let Some(r) = lc::linked_result(g, results) else {
            continue;
        };
        let report = fallback(g.s("project_key"), r.s("repo"));
        let (scope, results) = mapping_sections(r, p, &format!("../lean/{report}.html"), true);
        html += &scope;
        if !results.is_empty() {
            html += &format!(
                r###"<section class="paper-correspondence"><h2>Numbered results in Lean</h2><p>Author-documented correspondence. Source links open the checked revision; a compiled lookup is reported separately.</p>{results}</section>"###
            )
        }
        for m in mapping(r, p)
            .list()
            .iter()
            .filter(|m| m.has("current_version"))
        {
            if m.has("scope") {
                md.extend([
                    String::new(),
                    "## Author’s formalization scope".into(),
                    m.s("scope").into(),
                ])
            }
            if m.has("results") {
                md.extend([
                    String::new(),
                    "## Author-documented Lean correspondence".into(),
                    String::new(),
                ]);
                for row in m["results"].list() {
                    let d = row.s("declaration");
                    let mut url = row.s("source_url").to_owned();
                    if url.is_empty() && row.has("declaration_found") {
                        url = format!("{base}/lean/{report}.html#theorem-{}", quote(d))
                    }
                    let link = if url.is_empty() {
                        format!("`{d}`")
                    } else {
                        format!("[{}]({url})", d)
                    };
                    let mut line = format!("- {}: {link}", row.s("label"));
                    if row.has("note") {
                        line += &format!(" ({})", row.s("note"))
                    }
                    md.push(line)
                }
            }
            if m.has("reference") && r.has("commit") {
                md.push(format!(
                    "- Source documentation: https://github.com/{}/blob/{}/{}",
                    r.s("repo"),
                    r.s("commit"),
                    m.s("reference")
                ))
            }
        }
    }
    (html, md.join("\n"))
}

fn labels(p: &V, results: &V) -> Vec<&'static str> {
    let mut labels: Vec<_> = github(p)
        .iter()
        .map(|g| {
            lc::linked_result(g, results)
                .map(result_status)
                .unwrap_or_else(|| simple_status(project_status(g, results)))
        })
        .collect();
    if p.has("source_artifact") {
        let a = &p["source_artifact"];
        labels.push(if a.has("result") {
            result_status(&a["result"])
        } else {
            simple_status("source-only")
        })
    }
    labels
}

fn status_badges(states: &[&str], labels: &[&str]) -> String {
    let mut seen = HashSet::new();
    let mut out = String::new();
    let pairs = states
        .iter()
        .enumerate()
        .map(|(i, &s)| {
            (
                s,
                labels.get(i).copied().unwrap_or_else(|| simple_status(s)),
            )
        })
        .collect::<Vec<_>>();
    for &(s, l) in &pairs {
        if !seen.insert((s, l)) {
            continue;
        }
        let n = pairs.iter().filter(|&&v| v == (s, l)).count();
        out += &format!(
            r###"<span class="status-pill {}">{}{}</span>"###,
            esc(s),
            esc(l),
            if n > 1 {
                format!(" ×{n}")
            } else {
                String::new()
            }
        )
    }
    out
}

pub(super) fn catalogue_cards(entries: &[Entry], results: &V) -> Vec<V> {
    let mut rows = vec![];
    for (p, day) in entries {
        let states = statuses(p, results);
        let labels = labels(p, results);
        let label = source_name(p);
        let mut search = format!(
            "{} {} {}v{}",
            p.s("title"),
            p.s("id"),
            p.s("id"),
            version(p)
        );
        for term in p["authors"]
            .strings()
            .into_iter()
            .chain(p["categories"].strings())
            .chain(github(p).iter().map(|g| g.s("repo")))
        {
            search.push(' ');
            search += term
        }
        let mut checked_at = "";
        let mut projects = vec![];
        for g in github(p) {
            if let Some(r) = lc::linked_result(g, results) {
                checked_at = checked_at.max(r.s("checked_at"));
                projects.push(g.s("repo").to_lowercase())
            }
        }
        if p["source_artifact"].has("result") {
            checked_at = checked_at.max(p["source_artifact"]["result"].s("checked_at"));
            projects.push(artifacts::paper_id(p))
        }
        let date_label = if checked_at.is_empty() {
            format!("Found {day}")
        } else {
            format!("Checked {}", short(checked_at, 10))
        };
        let authors = authors_text(p, 3);
        let author_line = if authors.is_empty() {
            String::new()
        } else {
            format!(r###"<p class="card-authors">{}</p>"###, esc(authors))
        };
        let content = format!(
            r###"<article class="catalog-row simple-row"><div class="simple-title"><p class="catalog-meta mono">{label} · {}</p><h2><a href="p/{}.html">{}</a></h2>{author_line}</div><div class="card-status" aria-label="Lean project results">{}</div></article>"###,
            esc(date_label),
            slug(p),
            tex_text(p.s("title")),
            status_badges(&states, &labels)
        );
        rows.push(json!({"page":format!("p/{}.html",slug(p)),"example":labels.len()==1&&labels[0]==simple_status(states[0]),"source":source(p),"id":p["id"],"version":version(p),"status":states,"search":search.to_lowercase(),"html":content,"checked_at":checked_at,"listed":day,"projects":projects}));
    }
    rows.sort_by(|a, b| {
        (b.s("checked_at"), b.s("listed")).cmp(&(a.s("checked_at"), a.s("listed")))
    });
    rows
}

fn examples(checked: &[&V]) -> String {
    let mut links = String::new();
    for (state, preferred) in [
        ("builds", "hexagon:2612.08245"),
        ("sorry", "hexagon:2612.06327"),
        ("fails", "arxiv:2611.09157"),
    ] {
        let mut options = checked.iter().filter(|r| {
            r.has("example") && r["status"].list().len() == 1 && r["status"][0] == state
        });
        if let Some(row) = options
            .clone()
            .find(|r| ident(r) == preferred)
            .or_else(|| options.next())
        {
            links += &format!(
                r###"<a class="status-pill {state}" data-example="{state}" href="{}">{} ↗</a>"###,
                esc(row.s("page")),
                simple_status(state)
            )
        }
    }
    if links.is_empty() {
        links
    } else {
        format!(
            r#"<nav class="check-examples" aria-label="Published examples"><span>Open an example</span>{links}</nav>"#
        )
    }
}

pub(super) fn index_data(entries: &[Entry], results: &V, requested: &V) -> V {
    let mut papers = json!({});
    for (p, _) in entries {
        let mut projects = vec![];
        for g in github(p) {
            let repo = g.s("repo");
            let key = report_key(g);
            let r = lc::linked_result(g, results).unwrap_or(&V::Null);
            let ok = !r.is_null();
            let mappings = if ok { mapping(r, p) } else { V::Null };
            let scope = mappings
                .list()
                .iter()
                .find(|m| m.has("current_version") && m.has("scope"))
                .map(|m| &m["scope"]);
            let detail = if ok && !r["detail"].is_null() {
                Some(lc::reported_detail(r))
            } else {
                None
            };
            projects.push(json!({"name":repo,"status":project_status(g,results),"scope":scope,"report":if ok{format!("lean/{key}.html")}else{format!("https://github.com/{repo}")},"badge":ok.then(||format!("lean/{key}.svg")),"label":ok.then(||result_status(r)),"detail":detail,"checked_at":r["checked_at"],"custom_build":r["custom_build"],"project_path":r["path"],"build_targets":r["build_targets"],"build_errors":r["build_errors"]}))
        }
        if p.has("source_artifact") {
            let a = &p["source_artifact"];
            let r = &a["result"];
            let ok = a.has("result");
            let report = if ok {
                artifacts::report_path(r.s("artifact_id"))
            } else {
                a.s("url").into()
            };
            let detail = if ok && !r["detail"].is_null() {
                Some(lc::reported_detail(r))
            } else {
                None
            };
            projects.push(json!({"name":"Paper source files","status":fallback(r.s("status"),"source-only"),"report":report,"badge":ok.then(||report.trim_end_matches(".html").to_string()+".svg"),"detail":detail,"checked_at":r["checked_at"]}))
        }
        papers[ident(p)] = json!({"title":p["title"],"version":version(p),"page":format!("p/{}.html",slug(p)),"url":p["links"]["abs"],"projects":projects,"statuses":statuses(p,results)})
    }
    let mut data = json!({});
    data["papers"] = papers;
    data.extend_fields(paper_requests::public_data(requested));
    data
}

impl Site<'_> {
    pub(super) fn paper(&self, p: &V, results: &V) -> Result<()> {
        let base = self.base;
        let source = source_name(p);
        let id = p.s("id");
        let title = p.s("title");
        let uri = p["links"].s("abs");
        let reference = format!("{}v{}", ident(p), version(p));
        let path = format!("p/{}.html", slug(p));
        let correction = correction_url(&reference, &format!("{base}/{path}"), "");
        let check = format!("../check.html?paper={}", quote(&reference));
        let states = statuses(p, results);
        let (mapped, mapped_md) = paper_mappings(p, base, results);
        let body = format!(
            r###"<div class="wrap prose paper-report"><header class="issue-head"><p class="kicker mono">{source} · {}v{}</p><h1>{}</h1><p class="authors">{}</p><p class="mono"><a href="{}">Read paper ↗</a> · <button type="button" class="link mono" data-share="paper">share</button> · <a href="{}">Report a correction ↗</a></p></header>
<section class="simple-result"><div class="result-heading"><h2>Lean check</h2></div>{}<a class="btn ghost" href="{check}" data-run-paper-check="{}">Run a fresh check</a>{}</section>
<details class="technical-panel" data-panel="formalization"><summary>More about the formalization</summary>{}{}<p><a href="{}.md">Paper and check details as Markdown</a> · <a href="../lean/v1/{}/{}.json">Paper JSON</a></p></details></div>"###,
            esc(id),
            version(p),
            tex_text(title),
            esc(authors_text(p, 12)),
            esc(uri),
            esc(correction),
            paper_projects(self, p, results),
            esc(&reference),
            paper_note(p, &reference, &states),
            catalogue_links(p, results),
            mapped,
            slug(p),
            p.s("source"),
            anchor(p)
        );
        let json_url = format!("{base}/lean/v1/{}/{}.json", p.s("source"), anchor(p));
        let mut seen = HashSet::new();
        let mut labels = labels(p, results);
        if p.has("source_artifact") && !p["source_artifact"].has("result") {
            labels.pop();
        }
        labels.retain(|v| seen.insert(*v));
        let verdict = if labels.is_empty() {
            simple_status(states[0]).into()
        } else {
            labels.join(", ")
        };
        let desc = format!("Lean check for {reference} · {verdict}. {title}");
        let authors = p["authors"]
            .strings()
            .iter()
            .map(|a| json!({"@type":"Person","name":a}))
            .collect::<Vec<_>>();
        let mut metadata = structured_data(
            "WebPage",
            json!({"url":format!("{base}/{path}"),"name":format!("Lean check for {title} ({reference})"),"about":{"@type":"ScholarlyArticle","headline":title,"identifier":reference,"url":uri,"author":authors},"relatedLink":json_url,"description":desc}),
        ) + &json_link(&json_url)
            + &alternate(&format!("{base}/p/{}.md", slug(p)), "text/markdown");
        if !states.iter().any(|s| lc::STATUSES.contains(s)) {
            metadata += NOINDEX
        }
        self.write(
            &path,
            self.page(
                &format!("{title} · {reference} · Lean check · Paperlane"),
                &body,
                "../",
                &desc,
                "single",
                "",
                &path,
                metadata,
            ),
        )?;
        let mut links = vec![];
        for g in github(p) {
            let repo = g.s("repo");
            if let Some(r) = lc::linked_result(g, results) {
                let receipt = self.record_path(report_key(g), repo, r);
                links.push(format!("- [{repo}]({base}/lean/{}.html) · {} · {} · `{}` · [Build receipt]({base}/{receipt})",report_key(g),label(r),r.s("checked_at"),fallback(r.s("commit"),"revision unavailable")))
            } else {
                links.push(format!(
                    "- [{repo}](https://github.com/{repo}) · {}",
                    simple_status(project_status(g, results))
                ))
            }
        }
        if p.has("source_artifact") {
            let a = &p["source_artifact"];
            let r = &a["result"];
            let report = if a.has("result") {
                format!("{base}/{}", artifacts::report_path(r.s("artifact_id")))
            } else {
                a.s("url").into()
            };
            links.push(format!(
                "- [{source} source archive]({report}): {} Lean files, {}.",
                a["lean_files"],
                archive_status(a)
            ));
            if a.has("result") {
                let receipt = artifacts::receipt(r.s("artifact_id"), r).0;
                links.push(format!(
                    "  - [Archive receipt]({base}/{receipt}) · {}",
                    r.s("checked_at")
                ))
            }
        }
        let md = format!(
            "# {title}\n\n- Paper: {uri}\n- Authors: {}\n- [Public report]({base}/{path}) · [Paper JSON]({json_url})\n\n## Lean projects\n{}\n\nA build records compilation at the checked revision. The correspondence to the paper requires separate review.\n{mapped_md}\n\n{}\n",
            p["authors"].strings().join(", "),
            fallback(
                &links.join("\n"),
                "Lean mentioned, repository not yet located."
            ),
            p.s("abstract")
        );
        self.write(format!("p/{}.md", slug(p)), md)
    }

    pub(super) fn home(&self, cards: &[V]) -> Result<Vec<String>> {
        let checked = cards
            .iter()
            .filter(|row| row.has("checked_at"))
            .collect::<Vec<_>>();
        let (mut recent, mut repeated, mut seen) = (vec![], vec![], HashSet::new());
        for row in &checked {
            let projects = row["projects"].strings();
            if !projects.is_empty() && projects.iter().all(|p| seen.contains(p)) {
                repeated.push(row.s("html"));
                continue;
            }
            seen.extend(projects);
            recent.push(row.s("html"));
            if recent.len() == 3 {
                break;
            }
        }
        let recent = recent
            .into_iter()
            .chain(repeated)
            .take(3)
            .collect::<String>();
        let action = "check.html";
        let form = format!(
            r###"<form class="paper-check-form" action="{action}" method="get" data-paper-check>
<label class="sr" for="paper-link">arXiv or Hexagon paper link</label>
<div class="paper-check-field"><input id="paper-link" name="paper" type="text" placeholder="Paste a paper link" required autocomplete="off" spellcheck="false"><button type="submit">Check paper <span aria-hidden="true">→</span></button></div>
<p class="check-form-error" aria-live="polite" hidden></p></form>"###
        );
        let body = format!(
            r###"<div class="wrap check-home"><section class="paper-hero">
<h1>Mathematics,<br><em>put to the test.</em></h1>
<p class="hero-desc">We look for Lean code in maths papers on arXiv and Hexagon and check that it runs.</p>
{}
<p class="form-hint">Free, no account needed. See a published result instantly or start a new check.</p>
<p id="queue-note" class="form-hint" role="status" hidden></p>
{}
<p class="daily-note mono"><span class="live-dot"></span> Checking papers every day <span>·</span> <a href="checks.html">{} papers checked</a></p></section>
<section class="home-recent"><div class="recent-heading"><h2>Recently checked</h2><a class="mono" href="checks.html">See all checks →</a></div>{}</section></div>"###,
            form,
            examples(&checked),
            count(checked.len()),
            fallback(&recent, "<p>Results will appear as checks finish.</p>")
        );
        self.write("index.html",self.page("Paperlane · Lean build checks for arXiv and Hexagon",&body,"","Find the Lean code behind a mathematics paper. Check whether it builds, inspect proof gaps and cite a dated result for the exact revision.","home","home","",String::new()))?;
        let first = checked
            .iter()
            .take(20)
            .map(|row| row.s("html"))
            .collect::<String>();
        let body = format!(
            r###"<div class="wrap catalog"><header class="issue-head"><h1>Recent <em>checks.</em></h1><p class="lede small">New results from arXiv and Hexagon. <a href="labs.html">OpenAI and Anthropic checks →</a></p></header>
<div class="catalog-controls"><label class="catalog-search"><span class="sr">Search papers</span><input id="catalog-q" type="search" placeholder="Search by title, author, paper ID or repository" autocomplete="off"></label>
<div class="catalog-filters mono"><label><span class="sr">Source</span><select id="catalog-source"><option value="">Both sources</option><option value="arxiv">arXiv</option><option value="hexagon">Hexagon</option></select></label><label><span class="sr">Result</span><select id="catalog-status"><option value="checked">Checked papers</option><option value="">All discovered papers</option><option value="builds">Builds</option><option value="sorry">Builds with gaps</option><option value="fails">Does not build</option><option value="timeout">Timed out</option><option value="error">Check incomplete</option><option value="queued">Waiting to check</option><option value="unmatched">No matching check</option><option value="source-only">Lean source files</option><option value="unlocated">Code not found</option></select></label><label><span class="sr">Sort</span><select id="catalog-sort"><option value="checks">Latest checks</option><option value="papers">Newest papers</option></select></label></div></div>
<div class="catalog-heading mono"><span id="catalog-count" aria-live="polite">{} papers</span><a href="index.html">Check a paper →</a></div>
<div id="catalog-list">{}</div><p id="catalog-empty" hidden>No matching papers. <a href="index.html" id="check-search-link">Look up a paper by its link.</a></p><button class="btn ghost" id="catalog-more"{}>Show more</button><noscript><p><a href="lean/catalogue.json">Full paper catalogue JSON</a></p></noscript><p class="catalog-end mono"><a href="lean.html">Browse by repository</a> · <a href="arxiv-checks-1.html">arXiv checks</a> · <a href="hexagon-checks-1.html">Hexagon checks</a> · <a href="feed.xml">RSS feed</a></p></div>"###,
            count(checked.len()),
            first,
            if checked.len() <= 20 { " hidden" } else { "" }
        );
        self.write(
            "checks.html",
            self.page(
                "Recent checks · Paperlane",
                &body,
                "",
                "Recent Lean build checks from arXiv and Hexagon.",
                "catalogue",
                "checks",
                "checks.html",
                String::new(),
            ),
        )?;
        self.write("check.html",self.page("Check a paper · Paperlane",&format!(r###"<div class="wrap check-page"><section id="paper-check-result" class="request-result" aria-live="polite" hidden></section><div class="check-entry"><header class="issue-head"><h1>Check a paper.</h1><p class="lede small">Find and check the Lean code behind a paper.</p></header><p class="check-another-label" hidden>Check another paper</p>{}</div><noscript><p><a href="checks.html">Browse existing checks</a>.</p></noscript></div>"###,form),"","Request a Lean check for an arXiv or Hexagon paper.","check-page","home","check.html",String::new()))?;
        self.write("about.html",self.page("About · Paperlane",&format!(r###"<div class="wrap prose about-simple"><header class="issue-head"><h1>Why Paperlane?</h1><p class="lede small">Good mathematics deserves work that readers can actually check.</p></header>
<p>Mathematicians publish hundreds of papers every day. Some share their proofs in Lean, a tool that lets a computer check mathematical reasoning. Finding the code and getting it to run takes time, even when the authors have done the work.</p>
<p>Paperlane does that work every day. We go through arXiv and Hexagon papers, look for the Lean code on GitHub or in the paper's source files, and build it on a fresh machine. If the code runs, we give it a badge. If it doesn't, we share what went wrong.</p>
<h2 id="tags">What the result means</h2><p>A green badge means the project compiled. Checks that cannot confirm compilation of proof modules, including projects requiring a custom build, are marked incomplete. A detailed report also lists unfinished proofs and assumptions when available. Comparing a Lean statement with the claims made in the paper still takes mathematical judgment.</p>
<h2 id="cite">How do I cite a Lean check?</h2>
<p>Open the report and use <strong>Cite this check</strong> for a dated observation. Include the project directory, commit or archive checksum and the outcome. A README badge follows the latest result and can change.</p>
<h2>What if Paperlane finds no code?</h2>
<p>The search may have missed a repository or a nested project. Send the paper link, exact revision and folder through the correction link on the report. Missing code leaves the build question open.</p>
<p><a href="stats.html">Coverage and downloads</a> · <a href="labs.html">Lab releases</a> · <a href="reproducibility.html">December study</a> · <a href="llms.txt">Machine-readable guide</a></p>
<h2 id="feedback">Report feedback</h2>
<p>When analytics is available, you can rate a public build report and choose what needs improvement. GoatCounter counts these actions by outcome. The feedback buttons send no free text. To share details, review the suggested GitHub issue before posting. Issues are public, so leave out credentials and private links.</p>
<h2 id="submit">Have a paper?</h2><p><a href="index.html">Enter its link</a> and follow the check as we find the code, run Lean and prepare your result. No account needed. Bookmark the result to return for up to a day after it finishes. You can also <a href="{REPO}/issues/new?title=Lean%20project%20submission">suggest a paper for the public catalogue or report a correction on GitHub</a>.</p>
<details class="technical-panel" id="data"><summary>Data, technical details and integrations</summary><p>We record the exact source revision, Lean version, build status, theorem details, axioms and permanent receipts. The data is available under CC BY 4.0 and the code is open source.</p><p><a href="lean/catalogue.json">Paper catalogue JSON</a> · <a href="lean/papers.json">arXiv results</a> · <a href="lean/hexagon-papers.json">Hexagon results</a> · <a href="lean/source-builds.json">Source builds</a> · <a href="feed.xml">Lean RSS</a> · <a href="llms.txt">Agent guide</a></p><p>{ARXIV_THANKS} Hexagon metadata comes from its public API. <a href="{REPO}">Source code on GitHub</a>.</p></details></div>"###),"","How Paperlane checks Lean code from new maths papers.","about","about","about.html",String::new()))?;
        let mut paths = vec![];
        for (source, label) in [("arxiv", "arXiv"), ("hexagon", "Hexagon")] {
            let mut rows = checked
                .iter()
                .filter(|row| row["source"] == source)
                .collect::<Vec<_>>();
            rows.sort_by_key(|row| std::cmp::Reverse(row.s("id")));
            let pages = rows.len().div_ceil(75).max(1);
            for i in 1..=pages {
                let path = format!("{source}-checks-{i}.html");
                let pager = (1..=pages)
                    .map(|j| {
                        if j != i {
                            format!(r###"<a href="{source}-checks-{j}.html">{j}</a>"###)
                        } else {
                            format!(r###"<strong aria-current="page">{j}</strong>"###)
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" ");
                let title = format!("{label} papers with Lean checks · Page {i}");
                let body = format!(
                    r###"<div class="wrap"><header class="issue-head"><h1>{title}</h1><p>By paper ID · <a href="checks.html">Search both sources</a></p></header><nav class="check-pages" aria-label="Pages">{pager}</nav>"###
                ) + &rows
                    .iter()
                    .skip((i - 1) * 75)
                    .take(75)
                    .map(|row| row.s("html"))
                    .collect::<String>()
                    + &format!(
                        r###"<nav class="check-pages" aria-label="Pages">{pager}</nav></div>"###
                    );
                let desc = format!(
                    "Browse {label} Lean build results, project evidence and proof gaps. Page {i} of {}.",
                    pages
                );
                self.write(
                    &path,
                    self.page(
                        &format!("{title} · Paperlane"),
                        &body,
                        "",
                        &desc,
                        "directory",
                        "checks",
                        &path,
                        String::new(),
                    ),
                )?;
                paths.push(path)
            }
        }
        Ok(paths)
    }
}
