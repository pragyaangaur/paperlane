use super::*;
#[test]
fn receipts_preserve_the_historical_bytes() {
    let row = json!({"status":"builds","commit":"a".repeat(40),"checked_at":"2026-12-30T01:00:00Z","note":"∀ α","long_tried":true});
    let (path, bytes) = evidence_record("Owner/Proj", &row, false);
    assert_eq!(
        path,
        "lean/records/owner/proj/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/7ad45d6260b4d6cd4c2b01ea0c05618896ff11f1aceddf34a206fff7b522ca5a.json"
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
