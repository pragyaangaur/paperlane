//! Offline contracts for public pages, scope handling, links and stable evidence.
use super::*;
use crate::read_json;
use tempfile::tempdir;

fn site(out: &Path) -> Site<'_> {
    Site {
        receipts: HashMap::new(),
        out,
        base: "https://example.org/paperlane",
        built: "2026-10-23 08:00 UTC".into(),
        css: "style".into(),
        js: "app".into(),
        analytics: String::new(),
        api: String::new(),
        notes: json!({}),
    }
}
fn result(status: &str) -> V {
    json!({"repo":"x/y","path":"","status":status,"commit":"a".repeat(40),"toolchain":"leanprover/lean4:v4.35.0","sorries":0,"checked_at":"2026-10-23T08:00:00Z","seconds":90,"detail":""})
}
fn paper() -> V {
    json!({"source":"arxiv","id":"2610.00001","version":1,"title":"Title 2610.00001 with $x^2$","authors":["A. Author","B. Author"],"abstract":"An abstract & more.","links":{"abs":"https://arxiv.org/abs/2610.00001v1"},"signals":{"mentions_lean":true,"github":[{"repo":"x/y","lean":true,"lean_paths":["lean-toolchain"]}]}})
}

#[test]
fn archive_links_and_public_search_survive_a_complete_rebuild() -> Result<()> {
    let tmp = tempdir()?;
    let out = tmp.path().join("web");
    let mut old = paper();
    old["id"] = json!("2607.00001");
    let mut unrelated = paper();
    unrelated["id"] = json!("2610.00003");
    unrelated["signals"] = json!({"github":[]});
    let days = json!([{"source":"rss","date":"2026-10-23","papers":[paper(),unrelated]},{"source":"rss","date":"2026-07-01","papers":[old]}]);
    let render = |data: &V| {
        build(
            data,
            &out,
            "https://example.org/paperlane/",
            "example",
            &json!({}),
            &json!({}),
            &json!({}),
            &json!({}),
            &json!([]),
            &json!({}),
            &json!({}),
        )
    };
    render(&days)?;
    for name in [
        "index.html",
        "checks.html",
        "check.html",
        "check-index.json",
        "about.html",
        "latest.json",
        "feed.xml",
        "llms.txt",
        "lean/catalogue.json",
        "assets/app.js",
        "p/2610.00001.md",
        "p/2610.00001.html",
        "p/2607.00001.html",
        "404.html",
        "sitemap.xml",
    ] {
        assert!(out.join(name).is_file(), "{name}")
    }
    for name in [
        "days/2026-07-01.html",
        "p/2610.00003.md",
        "latest-titles.md",
        "hexagon.json",
    ] {
        assert!(!out.join(name).exists())
    }
    let home = fs::read_to_string(out.join("index.html"))?;
    assert!(home.contains("id=\"paper-link\""));
    assert!(!home.contains("id=\"catalog-q\""));
    assert!(home.contains("example.goatcounter.com"));
    let request = fs::read_to_string(out.join("check.html"))?;
    assert!(request.contains("noindex,follow"));
    assert!(request.contains("no-referrer"));
    assert!(!request.contains("goatcounter.com"));
    assert!(fs::read_to_string(out.join("checks.html"))?.contains("id=\"catalog-q\""));
    assert!(fs::read_to_string(out.join("p/2610.00001.html"))?.contains("Waiting to check"));
    assert!(fs::read_to_string(out.join("p/2610.00001.md"))?.starts_with("# Title 2610.00001"));
    let data = read_json(&out.join("lean/catalogue.json"))?;
    assert_eq!(
        data["papers"]["arxiv:2610.00001"]["page"],
        "https://example.org/paperlane/p/2610.00001.html"
    );
    assert_eq!(
        data["papers"]["arxiv:2610.00001"]["status"],
        json!(["queued"])
    );
    assert!(!fs::read_to_string(out.join("feed.xml"))?.contains("<item>"));
    assert!(
        fs::read_to_string(out.join("llms.txt"))?
            .contains("https://example.org/paperlane/lean/catalogue.json")
    );
    let mut bad = days.clone();
    bad[0]["papers"][0]["id"] = json!("..");
    // A bad archive identifier or path must never replace a working tree.
    let mut invalid = result("builds");
    invalid["repo"] = json!("../untrusted");
    assert!(
        build(
            &bad,
            &out,
            "https://example.org",
            "",
            &json!({"../untrusted":invalid}),
            &json!({}),
            &json!({}),
            &json!({}),
            &json!([]),
            &json!({}),
            &json!({})
        )
        .is_err()
    );
    assert_eq!(fs::read_to_string(out.join("index.html"))?, home);
    assert!(!tmp.path().join("untrusted.html").exists());
    render(&days)?;
    Ok(())
}

#[test]
fn build_refuses_non_site_content() -> Result<()> {
    let tmp = tempdir()?;
    let path = tmp.path().join("existing");
    fs::write(&path, b"untouched")?;
    assert!(
        build(
            &json!([]),
            tmp.path(),
            "",
            "",
            &V::Null,
            &V::Null,
            &V::Null,
            &V::Null,
            &V::Null,
            &V::Null,
            &V::Null
        )
        .is_err()
    );
    assert_eq!(fs::read(path)?, b"untouched");
    Ok(())
}

#[test]
fn safe_titles_and_script_data() -> Result<()> {
    assert_eq!(
        tex_text("Lax--Wendroff and A---B <i>"),
        "Lax–Wendroff and A—B &lt;i&gt;"
    );
    assert_eq!(tex_text("x -- y"), "x -- y");
    let title = "A </script><b>title</b>";
    let markup = structured_data("WebPage", json!({"name":title}));
    assert_eq!(markup.matches("</script>").count(), 1);
    let tmp = tempdir()?;
    let mut p = paper();
    p["title"] = json!(title);
    p["source"] = json!("hexagon");
    p["version"] = json!(2);
    let site = site(tmp.path());
    site.paper(&p, &json!({}))?;
    let html = fs::read_to_string(tmp.path().join("p/hexagon-2610.00001.html"))?;
    assert!(html.contains("hexagon:2610.00001v2"));
    let data: V = serde_json::from_str(
        html.split_once(r#"<script type="application/ld+json">"#)
            .unwrap()
            .1
            .split_once("</script>")
            .unwrap()
            .0,
    )?;
    assert_eq!(data["about"]["headline"], title);
    assert_eq!(data["about"]["identifier"], "hexagon:2610.00001v2");
    assert!(dataset_metadata(site.base).contains("application/zip"));
    Ok(())
}

#[test]
fn source_directories_paginate_checked_records_only() -> Result<()> {
    let tmp = tempdir()?;
    let site = site(tmp.path());
    let mut rows=(0..76).map(|i|json!({"id":i.to_string(),"html":format!("<p>paper-{i}</p>"),"source":"arxiv","checked_at":"2026-12-28"})).collect::<Vec<_>>();
    rows.push(json!({"id":"0","source":"hexagon","html":"pending","checked_at":""}));
    site.home(&rows)?;
    assert!(
        fs::read_to_string(tmp.path().join("arxiv-checks-1.html"))?.contains("arxiv-checks-2.html")
    );
    assert!(!fs::read_to_string(tmp.path().join("hexagon-checks-1.html"))?.contains("pending"));
    Ok(())
}

#[test]
fn shared_project_counts_separate_sources_and_only_merge_explicit_ids() -> Result<()> {
    let tmp = tempdir()?;
    let site = site(tmp.path());
    let mut entries = vec![(paper(), String::new()), (paper(), String::new())];
    entries[1].0["source"] = json!("hexagon");
    let mut r = result("sorry");
    r["sorries"] = json!(1);
    let dataset = tmp.path().join("lean/v1");
    let run = |entries: &[Entry], r: &V| -> Result<V> {
        site.overview(
            entries,
            &json!({"x/y":r}),
            &json!({"x/y":[r]}),
            &json!({}),
            &[],
        )?;
        read_json(&dataset.join("stats.json"))
    };
    let stats = run(&entries, &r)?;
    assert_eq!(stats["checked"], 2);
    assert_eq!(stats["with_gaps"], 2);
    assert_eq!(stats["repositories"], 1);
    assert_eq!(
        stats["paper_outcomes"],
        json!({"builds":0,"sorry":2,"fails":0,"timeout":0,"error":0})
    );
    assert_eq!(stats["checked_after_explicit_links"], 2);
    assert_eq!(stats["distinct_receipts"], 1);
    assert_eq!(stats["repository_checks_by_day"]["2026-10-23"], 1);
    let authors = read_json(&dataset.join("authors.json"))?;
    assert_eq!(
        authors["authors"]["A. Author"],
        json!(["arxiv:2610.00001", "hexagon:2610.00001"])
    );
    for key in authors["authors"]["A. Author"].strings() {
        let info = read_json(&dataset.join(format!("{}.json", key.replace(':', "/"))))?;
        assert_eq!(info["key"], key);
        assert!(
            info["projects"][0]
                .s("record_url")
                .contains("/lean/records/")
        );
    }
    entries[1].0["arxiv_id"] = json!("2610.00001v3");
    assert_eq!(run(&entries, &r)?["checked_after_explicit_links"], 1);
    entries[1].0["arxiv_id"] = json!("bad-id");
    assert_eq!(run(&entries, &r)?["checked_after_explicit_links"], 2);
    let mut stopped = result("error");
    stopped["detail"] = json!("the build machine stopped before the build finished");
    let stats = run(&entries, &stopped)?;
    assert_eq!(stats["incomplete_project_reasons"], json!({"runner":1}));
    assert_eq!(stats["paper_outcomes"]["error"], 2);
    let page = fs::read_to_string(tmp.path().join("stats.html"))?;
    assert!(page.contains("No usable build result received · 1"));
    assert!(page.contains("href=\"lean/x/y.html\""));
    Ok(())
}

#[test]
fn no_matching_revision_cannot_inherit_a_badge() {
    let mut p = paper();
    p["version"] = json!(2);
    p["signals"]["github"][0]["linked_revision"] = json!("b".repeat(40));
    let results = json!({"x/y":result("builds")});
    assert!(
        catalogue::paper_projects(&site(Path::new(".")), &p, &json!({}))
            .contains("Waiting to check")
    );
    let html = catalogue::paper_projects(&site(Path::new(".")), &p, &results);
    assert!(html.contains("No matching check"));
    assert!(!html.contains("Copy badge"));
    assert!(catalogue::catalogue_links(&p, &results).contains("No matching check"));
    let days = json!([{"date":"2026-11-01","papers":[paper()]},{"date":"2026-11-03","papers":[p]}]);
    let site = site(Path::new("."));
    let data = site.by_source("arxiv", days.list(), &results, &json!({}), &json!({}));
    assert_eq!(data["papers"], json!({}));
}

#[test]
fn public_code_prompt_and_diagnostics() {
    for status in ["unmatched", "unlocated"] {
        let note = catalogue::paper_note(&paper(), "arxiv:2610.00001v1", &[status]);
        assert!(note.contains("public GitHub issue"));
        assert!(note.contains("arxiv%3A2610.00001v1"));
        assert!(note.contains("project+folder"));
        assert!(!note.contains("green badge"));
    }
    for status in [
        "queued",
        "source-only",
        "error",
        "fails",
        "timeout",
        "sorry",
    ] {
        assert!(catalogue::paper_note(&paper(), "arxiv:2610.00001v1", &[status]).is_empty())
    }
    assert!(
        catalogue::paper_note(&paper(), "arxiv:2610.00001v1", &["builds"]).contains("green badge")
    );
    let feedback = reports::feedback("https://example.org/?a=1&b=2", "fails");
    for needle in [
        "data-vote hidden",
        "data-reasons hidden",
        "Share build instructions on GitHub",
        "a=1&amp;b=2",
    ] {
        assert!(feedback.contains(needle))
    }
    assert!(reports::next_step(&result("builds")).is_empty());
    assert!(reports::next_step(&result("timeout")).contains("time limit"));
    assert!(
        reports::next_step(&json!({"status":"fails","reason":"dependencies"}))
            .contains("local path")
    );
    assert!(
        reports::next_step(
            &json!({"status":"fails","build_errors":["error: no such file or directory"]})
        )
        .contains("missing")
    );
    assert!(reports::next_step(&json!({"status":"error","detail":"lake build did not compile any project Lean modules"})).contains("named target"));
}

#[test]
fn citations_exclude_unverifiable_sources_and_preserve_scope() -> Result<()> {
    let r = result("builds");
    let tmp = tempdir()?;
    let site = site(tmp.path());
    for (key, v) in [
        ("commit", V::Null),
        ("axiom_note", json!("no compiled modules were found")),
    ] {
        let mut bad = r.clone();
        bad[key] = v;
        let path = lc::evidence_record("x/y", &bad, false).0;
        assert!(receipt_urls(site.base, &path, &bad)["citation_url"].is_null());
        assert!(citation_link(&path, &bad, "../").is_empty());
    }
    let mut partial = r.clone();
    partial["custom_build"] = json!({"scope":"partial","outcome":"passed"});
    partial["detail"] = json!("Only <one> target");
    site.evidence("x/y", &partial, &json!([]), &Default::default())?;
    let path = lc::evidence_record("x/y", &partial, false).0;
    let page = fs::read_to_string(
        tmp.path()
            .join(reports::citation_path(&path, &partial).unwrap()),
    )?;
    for needle in [
        "Partial check passed",
        "Only &lt;one&gt; target",
        "not checked",
    ] {
        assert!(page.contains(needle))
    }
    assert!(!page.contains("x/y.svg"));
    let mut staged = r;
    staged["staged_build"] = json!({"checkpoint_run":"https://example.org/run","audit":"lean/Audit.lean","theorem":"Example.main","type":"Example.Claim","axioms":["propext"]});
    let page = site.repo_html(&staged, &[], &HashSet::new(), &V::Null, &V::Null, "x/y");
    for needle in [
        "resumed stage only",
        "Example.main",
        "Example.Claim",
        "exceeded the module limit",
    ] {
        assert!(page.contains(needle))
    }
    Ok(())
}

#[test]
fn searchable_paper_label_needs_a_unique_compiled_declaration() {
    let mut r = result("builds");
    r["theorem_report"] =
        json!({"total":52,"rows":[{"name":"Demo.main","statement":"True","axioms":[]}]});
    let mapping = json!({"results":[
        {"label":"Theorem 1.1 <full>","declaration":"Demo.main"},
        {"label":"Missing result","declaration":"Demo.missing"}
    ]});
    r["paper_mappings"] = json!([mapping]);
    let html = theorem_report_html(&r);
    assert!(html.contains(r#"id="theorem-Demo.main""#));
    assert!(html.contains("Theorem 1.1 &lt;full&gt; · Demo.main"));
    assert!(!html.contains("Missing result"));
    r["paper_mappings"] = json!([mapping, mapping]);
    assert!(!theorem_report_html(&r).contains("Theorem 1.1"));
    r["paper_mappings"] = json!([mapping]);
    r["theorem_report"]["separate_modules"] = json!(["Demo"]);
    assert!(!theorem_report_html(&r).contains("Theorem 1.1"));
}

#[test]
fn theorem_and_mapping_scope_distinguish_partial_reports() {
    let mut r = result("sorry");
    r["theorem_report"] = json!({"total":2,"rows":[{"name":"Demo.a","statement":"True","expanded_statement":"∀ P, P → P","axioms":[]},{"name":"Demo.b","statement":"False","axioms":["custom","sorryAx"]}]});
    let rendered = theorem_report_html(&r);
    for needle in [
        "id=\"theorem-Demo.b\"",
        "class=\"theorem-tools\" hidden",
        "Axiom dependencies: custom, sorryAx",
        "Unfolded theorem type",
    ] {
        assert!(rendered.contains(needle))
    }
    assert_eq!(rendered.matches("class=\"proof-gap\"").count(), 1);
    let axioms = axioms_html(
        &json!({"theorems":2,"axioms":[],"depends_on_sorry":true,"axiom_note":"Project totals only. <test>"}),
    );
    assert!(axioms.contains("sorryAx"));
    assert!(axioms.contains("Project totals only. &lt;test&gt;"));
    assert!(axioms_html(&json!({"axioms":null})).contains("not checked"));
    assert!(axioms_html(&json!({"axioms":["Extra"],"depends_on_sorry":true})).contains("sorryAx"));
    r["theorems"] = json!(251);
    r["declarations"] = json!({"theorems":90});
    assert!(theorem_count_html(&r).contains("251"));
    assert!(theorem_count_html(&r).contains("90"));
    r["paper_mappings"] = json!([{"source":"arxiv","id":"2610.00001","version":1,"scope":"External certificates","results":[{"label":"Theorem 1","declaration":"Demo.a","source_path":"Demo/Main.lean","source_line":42}]}]);
    let results = json!({"x/y":r});
    let mut p = paper();
    let (html, md) = catalogue::paper_mappings(&p, "https://example.org", &results);
    for output in [html, md] {
        assert!(output.contains("External certificates"));
        assert!(output.contains("#L42"))
    }
    p["version"] = json!(2);
    assert_eq!(
        catalogue::paper_mappings(&p, "https://example.org", &results),
        (String::new(), String::new())
    );
    let observed = json!([{"current_version":false,"results":[{"declaration_found":true}]},{"current_version":true,"results":[{"declaration_found":true},{"declaration_found":false},{"declaration_found":null}]}]);
    assert!(summary(&observed).contains("1 of 3 mapped declarations"));
}

#[test]
fn receipt_links_distinguish_project_scopes_and_repeated_observations() -> Result<()> {
    let tmp = tempdir()?;
    let mut site = site(tmp.path());
    let mut current = result("builds");
    let summary = json!({"checked_at":"2026-10-20T00:00:00Z","status":"error"});
    let older =
        json!({"checked_at":"2026-10-21T00:00:00Z","status":"sorry","evidence":result("sorry")});
    let history = json!([summary, older, older]);
    for key in ["_projects/first", "_projects/second"] {
        current["path"] = json!(key);
        let paths = site.evidence(key, &current, &history, &Default::default())?;
        assert_eq!(paths.history.len(), 3);
        for (h, link) in history.list().iter().zip(&paths.history) {
            let (path, bytes) = lc::history_evidence("x/y", h);
            assert_eq!(*link, path);
            assert_eq!(fs::read_to_string(tmp.path().join(link))?, bytes);
        }
        site.receipts.insert(key.into(), paths);
        assert_eq!(
            site.record_path(key, "x/y", &current),
            lc::evidence_record("x/y", &current, false).0
        );
    }
    assert_ne!(
        site.receipts["_projects/first"].current,
        site.receipts["_projects/second"].current
    );
    Ok(())
}
