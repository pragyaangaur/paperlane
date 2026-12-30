//! Regression checks for complete generated sites, including assets and redirects.
//! Run with PAPERLANE_REFERENCE_SITE and PAPERLANE_CANDIDATE_SITE set to two
//! independently generated trees for the same data revision and build minute.
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{
    collections::BTreeSet,
    env, fs,
    io::Read,
    path::{Path, PathBuf},
};
use walkdir::WalkDir;
fn paths(root: &Path) -> Result<BTreeSet<PathBuf>> {
    let mut files = BTreeSet::new();
    for item in WalkDir::new(root) {
        let item = item?;
        ensure!(
            !item.path_is_symlink(),
            "Unexpected symlink {}",
            item.path().display()
        );
        if item.file_type().is_file() {
            files.insert(item.path().strip_prefix(root)?.to_path_buf());
        }
    }
    Ok(files)
}
fn members(path: &Path) -> Result<Vec<(String, Vec<u8>)>> {
    let mut zip = zip::ZipArchive::new(fs::File::open(path)?)?;
    let mut contents = vec![];
    for i in 0..zip.len() {
        let mut file = zip.by_index(i)?;
        let mut bytes = vec![];
        file.read_to_end(&mut bytes)?;
        contents.push((file.name().to_owned(), bytes));
    }
    contents.sort();
    Ok(contents)
}
fn compare(a: &Path, b: &Path) -> Result<usize> {
    let files = paths(a)?;
    let other = paths(b)?;
    ensure!(
        files == other,
        "Path differences: {:?}",
        files
            .symmetric_difference(&other)
            .take(12)
            .collect::<Vec<_>>()
    );
    let mut exact = 0;
    let mut errors = vec![];
    for path in &files {
        let x = a.join(path);
        let y = b.join(path);
        if fs::read(&x)? == fs::read(&y)? {
            exact += 1;
            continue;
        }
        // The Python status counts originated in a set. Do not relax receipt
        // bytes, other API payloads, HTML, feeds or any individual ZIP member.
        if path == Path::new("lean/v1/stats.json")
            && paperlane::read_json(&x)? == paperlane::read_json(&y)?
        {
            continue;
        }
        if path == Path::new("lean/v1/builds.zip") && members(&x)? == members(&y)? {
            continue;
        }
        errors.push(path);
    }
    ensure!(
        errors.is_empty(),
        "{} changes, first differences {:?} ",
        errors.len(),
        errors.iter().take(20).collect::<Vec<_>>()
    );
    println!("{} paths checked, {exact} identical files", files.len());
    Ok(files.len())
}
#[test]
#[ignore = "requires two same-revision builds, see docs/rust-migration.md"]
fn full_release() -> Result<()> {
    let reference = PathBuf::from(env::var("PAPERLANE_REFERENCE_SITE")?);
    let candidate = PathBuf::from(env::var("PAPERLANE_CANDIDATE_SITE")?);
    ensure!(
        reference.canonicalize()? != candidate.canonicalize()?,
        "Cannot compare a directory against itself"
    );
    paperlane::verify::run(&candidate)?;
    ensure!(compare(&reference, &candidate)? > 0, "No files compared");
    Ok(())
}
#[test]
fn compare_rejects_missing_and_modified_assets() -> Result<()> {
    let a = tempfile::tempdir()?;
    let b = tempfile::tempdir()?;
    for root in [&a, &b] {
        fs::create_dir_all(root.path().join("lean/v1"))?
    }
    let path = "lean/v1/stats.json";
    fs::write(a.path().join(path), r#"{"clean":1,"checked":2}"#)?;
    fs::write(b.path().join(path), r#"{"checked":2,"clean":1}"#)?;
    compare(a.path(), b.path())?;
    fs::write(b.path().join(path), r#"{"checked":2,"clean":2}"#)?;
    assert!(compare(a.path(), b.path()).is_err());
    fs::copy(a.path().join(path), b.path().join(path))?;
    fs::write(a.path().join("receipt.json"), "{}")?;
    assert!(compare(a.path(), b.path()).is_err());
    fs::write(b.path().join("receipt.json"), "{}\n")?;
    assert!(compare(a.path(), b.path()).is_err());
    Ok(())
}
#[test]
fn freeze_checks_inputs_and_refuses_overwrite() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dataset = tmp.path();
    let dest = dataset.join("frozen");
    let revision = "a".repeat(40);
    let mut manifest = serde_json::json!({"revision":revision,"schema":1,"rows":1,"repositories":1,"base_url":"https://example.org","downloads":{}});
    let data =
        serde_json::json!({"revision":revision,"builds":[{"checked_at":"2026-12-28T00:00:00Z"}]});
    let csv = "repo\nx/y\n".to_owned();
    for (name, body) in [("builds.csv", csv), ("builds.json", data.to_string())] {
        use sha2::Digest;
        manifest["downloads"][name] =
            serde_json::json!({"sha256":hex::encode(sha2::Sha256::digest(body.as_bytes()))});
        fs::write(dataset.join(name), body)?;
    }
    fs::write(dataset.join("manifest.json"), manifest.to_string())?;
    paperlane::maintenance::freeze(dataset, &dest)?;
    let saved = members(&dest.join("2026-12-28-aaaaaaaaaaaa.zip"))?;
    let m: Value = serde_json::from_slice(
        &saved
            .iter()
            .find(|(n, _)| n == "manifest.json")
            .context("missing manifest")?
            .1,
    )?;
    assert_eq!(m["latest_check_date"], "2026-12-28");
    assert!(paperlane::maintenance::freeze(dataset, &dest).is_err());
    fs::write(dataset.join("builds.csv"), "different")?;
    assert!(paperlane::maintenance::freeze(dataset, &dataset.join("invalid")).is_err());
    Ok(())
}
