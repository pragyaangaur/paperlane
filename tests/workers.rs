use anyhow::{Result, ensure};
use std::{fs, path::Path, process::Command};

#[test]
#[ignore = "requires the separate upstream verifier adapter and CPython"]
fn verifier_keeps_only_selected_fresh_objects() -> Result<()> {
    for (prefix, layout) in [("proof-", "."), ("proof-", "objects"), ("@default", ".")] {
        for fail in [true, false] {
            let temp = tempfile::tempdir()?;
            let root = temp.path();
            let arg = if prefix == "@default" {
                ""
            } else {
                "prefix='proof-'"
            };
            // A synthetic upstream script exercises the same Python API as the
            // reviewed projects without downloading or running any of their code.
            fs::write(
                root.join("author.py"),
                format!(
                    r#"import sys, tempfile
from pathlib import Path
with tempfile.TemporaryDirectory(prefix='other-') as other:
    (Path(other) / 'unrelated').touch()
with tempfile.TemporaryDirectory({arg}) as d:
    assert not Path(d).resolve().is_relative_to(Path.cwd())
    assert sys.argv[2] == '--jobs'
    out = Path(d) / sys.argv[1]
    out.mkdir(exist_ok=True)
    (out / 'Main.olean').write_bytes(b'fresh')
    if sys.argv[3] == 'fail': raise SystemExit(7)
"#
                ),
            )?;
            let status = Command::new(env!("CARGO_BIN_EXE_paperlane"))
                .current_dir(root)
                .args([
                    "keep-build-objects",
                    prefix,
                    layout,
                    "kept",
                    "author.py",
                    layout,
                    "--jobs",
                    if fail { "fail" } else { "pass" },
                ])
                .status()?;
            assert_eq!(status.code(), Some(if fail { 7 } else { 0 }));
            if fail {
                assert!(!root.join("kept").exists())
            } else {
                assert_eq!(fs::read_dir(root.join("kept"))?.count(), 1);
                assert_eq!(fs::read(root.join("kept/Main.olean"))?, b"fresh")
            }
        }
    }
    Ok(())
}
fn git(cwd: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .current_dir(cwd)
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.org",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()?;
    ensure!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(String::from_utf8(out.stdout)?.trim().to_owned())
}
fn commit(dir: &Path, key: &str, value: &str) -> Result<()> {
    fs::write(dir.join(key), value)?;
    git(dir, &["add", key])?;
    git(dir, &["commit", "-m", value])?;
    Ok(())
}
#[test]
fn publication_race() -> Result<()> {
    for conflict in [false, true] {
        let temp = tempfile::tempdir()?;
        let root = temp.path();
        let remote = root.join("remote");
        let writer = root.join("writer");
        let scan = root.join("scan");
        git(root, &["init", "--bare", "-b", "main", "remote"])?;
        let url = url::Url::from_directory_path(&remote).unwrap();
        git(root, &["clone", url.as_str(), "writer"])?;
        commit(&writer, "catalogue", "old")?;
        git(&writer, &["push", "origin", "main"])?;
        git(root, &["clone", "--depth=1", url.as_str(), "scan"])?;
        commit(&scan, "catalogue", "scan")?;
        if conflict {
            commit(&writer, "catalogue", "other")?
        } else {
            commit(&writer, "receipt", "first")?;
            commit(&writer, "receipt", "second")?
        }
        git(&writer, &["push", "origin", "main"])?;
        let out = Command::new("bash")
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/publish-ingestion.sh"))
            .arg("catalogue")
            .current_dir(&scan)
            .env("GITHUB_ACTIONS", "true")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.org")
            .output()?;
        assert_eq!(
            out.status.success(),
            !conflict,
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            git(&remote, &["show", "main:catalogue"])?,
            if conflict { "other" } else { "scan" }
        );
        if conflict {
            assert!(String::from_utf8_lossy(&out.stderr).contains("Metadata changed upstream"))
        } else {
            assert_eq!(git(&remote, &["show", "main:receipt"])?, "second");
            assert_eq!(
                git(&remote, &["rev-parse", "main^"])?,
                git(&writer, &["rev-parse", "HEAD"])?
            );
        }
    }
    Ok(())
}

#[test]
fn historical_scan_accepts_git_archive_metadata() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    git(root, &["init", "-b", "main"])?;
    fs::create_dir_all(root.join("data/days"))?;
    fs::write(root.join("data/lean.json"), "{}")?;
    fs::write(
        root.join("data/days/2020-01-01.json"),
        r#"{"date":"2020-01-01","papers":[]}"#,
    )?;
    git(root, &["add", "data"])?;
    let status = Command::new("git")
        .args([
            "-c",
            "user.name=Test",
            "-c",
            "user.email=test@example.org",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "-qm",
            "sample",
        ])
        .current_dir(root)
        .env("GIT_COMMITTER_DATE", "2020-01-01T00:00:00Z")
        .status()?;
    assert!(status.success());
    let rev = git(root, &["rev-parse", "HEAD"])?;
    let out = Command::new(env!("CARGO_BIN_EXE_paperlane"))
        .current_dir(root)
        .args(["coverage-history", "2020-01-01", "2020-01-01"])
        .output()?;
    ensure!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let history = paperlane::read_json(&root.join("data/coverage-history.json"))?;
    assert_eq!(history["2020-01-01"]["revision"], rev);
    assert_eq!(history["2020-01-01"]["listed"], 0);
    Ok(())
}
