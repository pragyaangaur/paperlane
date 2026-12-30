use super::*;

fn later_euler_result() -> V {
    json!({"repo":"mcoiculescu/EulerBlowupPublic","path":"formalization/lean","commit":"a".repeat(40)})
}

#[test]
fn euler_priority_carries_names_only_for_the_same_project() {
    let mut r = later_euler_result();
    let names = ["TorusEuler.Paper.theorem_1_1", "TorusEuler.theorem11"];
    assert_eq!(report_priority(&r), names);
    assert_eq!(
        paper_mapping(&r, "arxiv", "2611.26772", &json!(1)),
        json!([])
    );
    for rev in [
        "fd3a1588967810b9abe42a1dcf46ee662d6434e2",
        "497e72ea4672b8e6e416205e9decd7198788c6af",
    ] {
        let maps = documented_mappings(s(&r["repo"]), rev);
        assert_eq!(declaration_names(&maps), names);
        assert_eq!(maps[0]["results"][0]["label"], "Theorem 1.1");
    }
    r["path"] = json!("another/project");
    assert!(report_priority(&r).is_empty());
    r = later_euler_result();
    r["paper_mappings"] = json!([]);
    assert!(report_priority(&r).is_empty());
}

#[test]
#[ignore = "requires Lean 4 on PATH"]
fn later_build_samples_present_names_without_inventing_missing_ones() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    let log = root.join("build.log");
    let mut source: String = (0..MAX_ROWS)
        .map(|i| format!("theorem A{i} : True := by trivial\n"))
        .collect();
    source.push_str("theorem TorusEuler.Paper.theorem_1_1 : True := by trivial\n");
    fs::write(root.join("Fixture.lean"), source)?;
    assert_eq!(
        sh(
            &["lean", "-o", "Fixture.olean", "Fixture.lean"],
            root,
            std::time::Duration::from_secs(60),
            &log
        )?,
        Some(0)
    );
    let mut r = later_euler_result();
    inspect_project(root, &mut r, &log, &["Fixture".into()], root.to_str(), true)?;
    let report = &r["theorem_report"];
    assert_eq!(report["total"], MAX_ROWS + 1);
    assert_eq!(arr(&report["rows"]).len(), MAX_ROWS);
    assert_eq!(report["rows"][0]["name"], "TorusEuler.Paper.theorem_1_1");
    assert!(
        arr(&report["rows"])
            .iter()
            .all(|row| row["name"] != "TorusEuler.theorem11")
    );
    assert!(r["paper_mappings"].is_null());
    Ok(())
}

#[test]
fn receipts_preserve_the_historical_bytes() {
    let row = json!({"status":"builds","commit":"a".repeat(40),"checked_at":"2026-12-30T01:00:00Z","note":"∀ α","long_tried":true});
    let (path, bytes) = evidence_record("Owner/Proj", &row, false);
    let expected = r#"{
 "kind": "build-result",
 "repo": "Owner/Proj",
 "result": {
  "checked_at": "2026-12-30T01:00:00Z",
  "commit": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
  "note": "∀ α",
  "status": "builds"
 },
 "schema": 1
}
"#;
    assert_eq!(bytes, expected);
    let digest = hex::encode(Sha256::digest(expected.as_bytes()));
    assert_eq!(
        path,
        format!("lean/records/owner/proj/{}/{digest}.json", "a".repeat(40))
    );
    assert!(bytes.ends_with('\n') && !bytes.contains("long_tried"));
    assert_eq!(
        history_evidence("Owner/Proj", &json!({"evidence":row})).0,
        path
    );
}
#[test]
fn incomplete_evidence_and_sorry_cannot_turn_green() {
    let mut row = json!({"repo":"x/y","status":"builds","commit":"1".repeat(40),"depends_on_sorry":true,"sorries":0});
    let checked = clean(&row, false).unwrap();
    assert_eq!(checked["status"], "sorry");
    assert_eq!(label(&checked, true), "sorryAx");
    row["theorems"] = json!(0);
    assert_eq!(clean(&row, false).unwrap()["detail"], NO_THEOREMS);
    row["theorems"] = json!(10);
    row["axiom_note"] = json!("no compiled modules were found");
    assert_eq!(clean(&row, false).unwrap()["status"], "error");
    row["requested_commit"] = json!("2".repeat(40));
    assert!(clean(&row, false).is_none());
    for repo in ["../name", "x/.", "x/b/../c", "./y", "a/", "/a"] {
        assert!(!valid_repo(repo))
    }
}
#[test]
fn a_positive_warning_count_overrides_a_clean_status() {
    let mut row = json!({"repo":"x/y","status":"builds","commit":"1".repeat(40),
        "depends_on_sorry":false,"theorems":10,"sorries":2});
    for archive in [false, true] {
        let checked = clean(&row, archive).unwrap();
        assert_eq!(checked["status"], "sorry");
        assert_eq!(label(&checked, false), "builds with 2 sorry warnings");
    }
    row["status"] = json!("fails");
    assert_eq!(clean(&row, false).unwrap()["status"], "fails");
    row["status"] = json!("builds");
    row["theorems"] = json!(0);
    assert_eq!(clean(&row, false).unwrap()["status"], "error");
}
#[test]
fn untrusted_report_is_bounded() {
    let raw = json!({"rows":[{"name":"Lemma","statement":"α".repeat(4001),"axioms":["B","A","A"]},{"name":"Lemma","statement":"False","axioms":[]},{"name":"x\n","statement":"False","axioms":[]}],"complete":true,"total":3});
    let clean = clean_theorem_report(&raw);
    assert_eq!(arr(&clean["rows"]).len(), 1);
    assert_eq!(clean["rows"][0]["axioms"], json!(["A", "B"]));
    assert_eq!(clean["rows"][0]["statement_truncated"], true);
    assert_eq!(clean["complete"], false);
    let mut raw = raw;
    raw["separate_modules"] = json!(["../x"]);
    assert!(clean_theorem_report(&raw).is_null());
}
#[test]
fn prefer_scoped_project_and_respect_revisions() {
    let mut g = json!({"repo":"x/y","lean":true,"lean_paths":["A/lean-toolchain","A/lakefile.lean","B/lean-toolchain","B/lakefile.toml"]});
    assert!(linked_project(&g).is_none());
    g["project_hint"] = json!("B/Proof.lean");
    g["linked_revision"] = json!("f".repeat(40));
    assert_eq!(linked_project(&g).as_deref(), Some("B"));
    let mut results = json!({"x/y":{"path":"B","commit":"a".repeat(40),"status":"builds"}});
    assert!(linked_result(&g, &results).is_none());
    results["x/y"]["commit"] = g["linked_revision"].clone();
    assert!(linked_result(&g, &results).is_some());
    results["x/y"]["path"] = json!("A");
    assert!(linked_result(&g, &results).is_none());
}
#[test]
fn pinned_missing_records_survive_retries() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("lean.json");
    let hist = tmp.path().join("lean-history.json");
    let jobs = json!([{"repo":"X/Y","path":"proof","revision":"1".repeat(40)}]);
    fs::write(
        tmp.path().join("result.json"),
        r#"{"repo":"Z/Q","status":"fails"}"#,
    )?;
    assert_eq!(
        record(tmp.path(), &path, None, Some(&jobs), false, Some(&hist))?,
        1
    );
    let results = load(&path)?;
    assert!(results.get("Z/Q").is_none());
    assert_eq!(results["X/Y"]["detail"], MISSING_BUILD_RESULT);
    let days = json!([{"papers":[{"signals":{"github":[{"repo":"X/Y","lean":true}]}}]}]);
    assert_eq!(plan(&days, &results, 20), arr(&jobs));
    assert_eq!(load(&hist)?["X/Y"][0]["evidence"], results["X/Y"]);
    Ok(())
}
#[test]
fn maps_and_input_files_preserve_scope() {
    let maps = clean_mappings(
        &json!([{"source":"arxiv","id":"2401.12345","version":1,"results":[{"label":"1","declaration":"Foo","source_path":"src/Foo.lean","source_line":31},{"label":"2","declaration":"Bar","source_path":"../Bar.lean"}]}]),
    );
    let r = json!({"repo":"X/Y","commit":"f".repeat(40),"paper_mappings":maps,"theorem_report":{"rows":[{"name":"Foo"}]}});
    let rows = paper_mapping(&r, "arxiv", "2401.12345", &json!(2));
    assert_eq!(rows[0]["current_version"], false);
    assert_eq!(rows[0]["results"][0]["declaration_found"], true);
    assert!(s(&rows[0]["results"][0]["source_url"]).ends_with("/src/Foo.lean#L31"));
    assert!(rows[0]["results"][1]["source_url"].is_null());
    let files = json!({"assumptions":["AXIOMS.md","Inputs.json","archive/inputs.md"],"axiom_files":["AXIOMS.md"]});
    assert_eq!(
        current_assumptions(&files["assumptions"]),
        json!(["Inputs.json"])
    );
    assert_eq!(current_axiom_files(&files), json!(["AXIOMS.md"]));
}

#[test]
fn hexagon_reserves_oldest_and_consistent_shared_projects() {
    let papers: Vec<_> = "abcdefgffh"
        .chars()
        .enumerate()
        .map(|(i, x)| json!({"id":i,"signals":{"github":[{"repo":format!("a/{x}"),"lean":true}]}}))
        .collect();
    let mut days = json!([{"papers":papers}]);
    let results = json!({});
    let jobs = plan_hexagon(&days, &results, &[], 5);
    assert_eq!(
        jobs.iter().map(|j| s(&j["repo"])).collect::<Vec<_>>(),
        ["a/a", "a/b", "a/c", "a/f", "a/h"]
    );
    days[0]["papers"][8]["signals"]["github"][0]["linked_revision"] = json!("a".repeat(40));
    assert_eq!(plan_hexagon(&days, &results, &[], 5)[3]["repo"], "a/d");
}
#[test]
fn pins_only_cross_identical_versions() {
    let sha = "d".repeat(40);
    let paper =
        json!({"id":"2612.00001","version":2,"signals":{"github":[{"repo":"a/b","lean":true}]}});
    let mut days =
        json!([{"source":"rss","papers":[paper]},{"source":"arxiv","papers":[paper,paper]}]);
    days[1]["papers"][1]["version"] = json!(1);
    let pin = &mut days[1]["papers"][0]["signals"]["github"][0];
    pin["linked_revision"] = json!(sha);
    pin["lean_paths"] = json!(["sub/lean-toolchain"]);
    canonicalize(&mut days, &json!({}));
    assert_eq!(
        plan(&days, &json!({}), 20),
        vec![json!({"repo":"a/b","path":"sub","revision":sha})]
    );
    assert!(days[1]["papers"][1]["signals"]["github"][0]["linked_revision"].is_null());
}
#[test]
fn rotate_overdue_repositories() {
    let when = "2026-12-24T00:00:00Z".parse::<DateTime<Utc>>().unwrap();
    let old =
        json!({"status":"builds","commit":"a".repeat(40),"checked_at":"2026-12-01T00:00:00Z"});
    let mut results = json!({"x/timeout":old,"x/fresh":old});
    results["x/timeout"]["status"] = json!("timeout");
    results["x/fresh"]["checked_at"] = json!("2026-12-23T23:00:00Z");
    for i in 0..450 {
        results[format!("x/r{i:03}")] = old.clone()
    }
    let mut seen = HashSet::new();
    for hour in 0..3 {
        let repos = head_candidates_at(&results, when + chrono::Duration::hours(hour), &[], 200);
        assert!(repos.len() <= 200);
        seen.extend(repos)
    }
    assert_eq!(seen.len(), 451);
    assert!(seen.contains("x/timeout") && !seen.contains("x/fresh"));
}
#[test]
fn scoped_retries_and_replay_completeness() {
    let days = json!([{"papers":[{"signals":{"github":[{"repo":"a/b","lean":true}]}}]}]);
    for attr in [
        json!({"custom_build_requirement":{"description":"setup"}}),
        json!({"custom_build":{"scope":"partial","outcome":"passed"}}),
    ] {
        let mut res = json!({"a/b":{"status":"error","commit":"c".repeat(40),"tries":1}});
        merge(&mut res["a/b"], attr);
        assert!(plan(&days, &res, 20).is_empty());
        assert_eq!(plan_at(&days, &res, now(), &["a/b".into()], 20).len(), 1);
    }
    let repo = "catgpp/triple-balance-18";
    let sha = "85630e12470a33ffaf928d741999828f8547111d";
    let recipe = custom_build_recipe(repo, sha, "").unwrap();
    assert!(custom_build_recipe(repo, sha, "another").is_none());
    let mut r = json!({"repo":repo,"commit":sha,"path":"","status":"builds"});
    assert!(clean(&r, false).is_none());
    r["custom_build"] = json!({"outcome":"passed","verified_modules":[]});
    assert_eq!(clean(&r, false).unwrap()["status"], "error");
    r["custom_build"]["verified_modules"] = recipe["modules"].clone();
    assert_eq!(clean(&r, false).unwrap()["status"], "builds");
}
#[test]
fn failure_diagnostics() {
    assert_eq!(failure_reason("error: no configuration file"), ("setup", 0));
    assert_eq!(
        failure_reason("error: mathlib: failed to clone repository"),
        ("dependencies", 0)
    );
    assert_eq!(
        failure_reason("A/B.lean:3:4: error: unknown identifier\nA/C.lean:9:1: error: x"),
        ("lean", 2)
    );
    assert_eq!(
        failure_reason("error: Solution.lean:1:0: cannot import module"),
        ("lean", 1)
    );
    assert_eq!(failure_reason("Segmentation fault"), ("other", 0));
    assert_eq!(
        label(
            &json!({"status":"fails","reason":"lean","lean_errors":2}),
            false
        ),
        "does not build: Lean reported 2 errors in the project's own files"
    );
    assert!(missing_replay_tool(&json!([
        "error: toolchain does not have the binary bin/leanchecker"
    ])));
    let err = build_error_lines(
        "error: no such file or directory\n  file: Missing.lean",
        Path::new("."),
    );
    assert_eq!(
        err,
        json!(["error: no such file or directory file: Missing.lean"])
    );
}
#[test]
fn do_not_hide_proofs_in_challenge_files() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let file = dir.join("Statements.lean");
    for text in [
        "theorem t : True := by trivial\n",
        "theorem t : True := by sorry\ntheorem u : True := by trivial\n",
        "theorem t : True := by\n  have u : True := by sorry\n  exact u\n",
    ] {
        fs::write(&file, text)?;
        assert!(statement_files(dir).is_empty())
    }
    fs::write(
        &file,
        "theorem t : True := by sorry\n@[simp] theorem u : True := by\n  sorry\n",
    )?;
    assert_eq!(statement_files(dir)["Statements.lean"], 2);
    let warning = "warning: ././Statements.lean:1:8: declaration uses 'sorry'\n";
    assert_eq!(challenge_sorries(dir, &warning.repeat(2)), 2);
    assert_eq!(challenge_sorries(dir, &warning.repeat(3)), 0);
    fs::write(
        dir.join("comparator.json"),
        r#"{"challenge_module":"Statements","theorem_names":["t"]}"#,
    )?;
    assert_eq!(challenge_sorries(dir, &warning.repeat(2)), 0);
    Ok(())
}
#[test]
fn code_size_modules_and_checkout_boundaries() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let project = tmp.path().join("proj");
    let lib = project.join(".lake/build/lib/lean");
    fs::create_dir_all(&lib)?;
    fs::write(lib.join("Proof.olean"), "compiled")?;
    fs::write(lib.join("Bad-Name.olean"), "compiled")?;
    fs::write(lib.join("Excluded.lean"), "excluded")?;
    fs::write(project.join("Proof.lean"), "def test := 1\n#check test")?;
    fs::write(project.join("lakefile.lean"), "lake")?;
    assert_eq!(code_size(&project, std::slice::from_ref(&project))?, (1, 2));
    assert_eq!(project_modules(&project, None), vec!["Proof"]);
    assert!(lake_output(&project, &project, &json!({"buildDir":"../.lake/build"})).is_none());
    assert!(lib.exists());
    assert!(lake_output(&project, &project, &json!({})).is_some());
    assert!(!lib.exists());
    Ok(())
}
#[test]
fn no_empty_project_pass() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let p = tmp.path();
    let mut r = json!({"repo":"a/b"});
    let log = p.join("build.log");
    assert_eq!(build_project(p, "", &mut r, &log, 1)?.0, "error");
    fs::write(p.join("lean-toolchain"), "fixture")?;
    assert_eq!(build_project(p, "", &mut r, &log, 1)?.0, "fails");
    fs::write(p.join("lakefile.toml"), "name='Empty'")?;
    assert_eq!(
        build_project(p, "", &mut r, &log, 1)?.1,
        "no Lean source files in the selected Lake project"
    );
    Ok(())
}
#[test]
fn independent_module_inspection_preserves_duplicate_names() {
    let evidence = "PAPERLANE_THEOREMS 4\nPAPERLANE_DECLS 1 2 0 0\nPAPERLANE_AXIOM propext\nPAPERLANE_AXIOM sorryAx\nPAPERLANE_AXIOM myAx\nPAPERLANE_THEOREM_TOTAL 1\nPAPERLANE_THEOREM_ROW {\"name\":\"t\",\"statement\":\"True\",\"axioms\":[\"sorryAx\"]}\nPAPERLANE_THEOREM_DONE\n";
    let mut parts = vec![("B".into(), evidence.into()), ("A".into(), evidence.into())];
    let text = combine_module_checks(&parts, &[]).unwrap();
    assert_eq!(parse_axioms(&text), Some((8, vec!["myAx".into()])));
    assert_eq!(parse_declarations(&text)["definitions"], 4);
    let report = parse_theorem_report(&text);
    assert_eq!(report["complete"], true);
    assert_eq!(report["rows"][0]["module"], "A");
    assert_eq!(report["rows"][1]["module"], "B");
    parts[1].1 = "PAPERLANE_THEOREMS 3".into();
    assert!(combine_module_checks(&parts, &[]).is_none());
    let script = axiom_script(
        &(0..3000)
            .map(|i| format!("Paper.Chapter{i}"))
            .collect::<Vec<_>>(),
        &[],
        false,
    );
    assert!(
        script.contains("import Paper.Chapter2999\n")
            && script.contains("splitOn \" \"")
            && !script.contains("@MODULES@")
    );
}
/// Run explicitly with an installed Lean 4 toolchain on PATH. The fixture
/// contains only these two local declarations and has no dependencies.
#[test]
#[ignore = "requires Lean 4 on PATH"]
fn local_lean_smoke() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let proj = tmp.path();
    let log = proj.join("build.log");
    for (proof, expected) in [("trivial", false), ("sorry", true)] {
        fs::write(
            proj.join("Fixture.lean"),
            format!("theorem fixture : True := by {proof}\n"),
        )?;
        assert_eq!(
            sh(
                &["lean", "-o", "Fixture.olean", "Fixture.lean"],
                proj,
                std::time::Duration::from_secs(60),
                &log
            )?,
            Some(0)
        );
        let mut result = json!({});
        inspect_project(
            proj,
            &mut result,
            &log,
            &["Fixture".into()],
            proj.to_str(),
            true,
        )?;
        assert_eq!(result["depends_on_sorry"], expected, "{result}");
        assert_eq!(result["theorem_report"]["rows"][0]["name"], "fixture");
    }
    Ok(())
}

#[test]
fn unbuildable_sibling_still_makes_the_paper_link_ambiguous() {
    let g = json!({"repo":"a/b","lean":true,"lean_paths":["Proof/lean-toolchain","Proof/lakefile.toml","lean_arXiv:2609.26743/adder-trace/lean-toolchain","lean_arXiv:2609.26743/adder-trace/lakefile.lean"]});
    assert_eq!(project_dir(&g["lean_paths"], "").as_deref(), Some("Proof"));
    assert_eq!(linked_project(&g), None);
    assert!(linked_result(&g, &json!({"a/b":{"status":"builds","path":"Proof"}})).is_none());
}

#[test]
fn full_git_ids_preserve_the_exact_project_and_receipt() {
    for len in [39, 40, 41, 63, 64, 65] {
        let sha = "a".repeat(len);
        let valid = matches!(len, 40 | 64);
        assert_eq!(COMMIT_RE.is_match(&sha), valid);
        let url = format!("https://github.com/a/b/tree/{sha}/formal");
        let details = crate::signals::github_link_details(&url);
        assert_eq!(details["linked_revision"] == sha, valid);
        let spec =
            json!({"repo":"a/b","path":"formal","revision":sha,"lake":"lakefile.toml","url":url});
        assert_eq!(crate::projects::validate(&spec).is_ok(), valid);
        let (path, _) = evidence_record("a/b", &json!({"commit":sha}), false);
        assert_eq!(path.contains(&format!("/{sha}/")), valid);
    }
    for bad in [
        "g".repeat(64),
        "A".repeat(64),
        format!("{}\n", "a".repeat(64)),
    ] {
        assert!(!COMMIT_RE.is_match(&bad));
    }
}
