//! Release bundles, read-only first-parent coverage analysis and verifier adapters.
use crate::{
    artifacts, command, discovery, dump, fields, hexagon, leancheck as lc, list, paper_requests,
    projects, quote_path, read_json, render, replace, s,
};
use anyhow::{Context, Result, ensure};
use chrono::{Days, NaiveDate, Utc};
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};
use std::{
    env, fs,
    io::{Read, Write},
    path::{Component, Path},
    process::Command,
};
use walkdir::WalkDir;
use zip::{ZipWriter, write::SimpleFileOptions};

fn redirect(name: &str) -> String {
    let target = format!(
        "/paperlane/{}",
        if name == "index.html" {
            String::new()
        } else {
            quote_path(name)
        }
    );
    format!(
        r#"<!doctype html>
<html lang="en"><meta charset="utf-8"><title>Paperlane</title>
<link rel="canonical" href="https://pragyaangaur.dev{target}">
<script>location.replace("{target}"+location.search+location.hash)</script>
<meta http-equiv="refresh" content="0;url={target}">
<a href="{target}">Continue to Paperlane</a></html>
"#
    )
}
fn deflated() -> SimpleFileOptions {
    SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated)
}
pub fn bundle(site: &Path, destination: &Path) -> Result<()> {
    let mut files = WalkDir::new(site)
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?;
    files.sort_by(|a, b| a.path().as_os_str().cmp(b.path().as_os_str()));
    let mut zip = ZipWriter::new(fs::File::create(destination)?);
    for item in files {
        if !item.file_type().is_file() || item.file_name() == ".nojekyll" {
            continue;
        }
        let name = item
            .path()
            .strip_prefix(site)?
            .to_str()
            .context("Non-UTF8 site path")?;
        zip.start_file(name, deflated())?;
        if name.ends_with(".html") {
            zip.write_all(redirect(name).as_bytes())?
        } else {
            std::io::copy(&mut fs::File::open(item.path())?, &mut zip)?;
        }
    }
    zip.finish()?;
    Ok(())
}
pub fn freeze(dataset: &Path, destination: &Path) -> Result<()> {
    let m = read_json(&dataset.join("manifest.json"))?;
    let rev = s(&m["revision"]);
    ensure!(
        lc::COMMIT_RE.is_match(rev),
        "Build with PAPERLANE_DATA_REVISION set to the source commit"
    );
    let mut files = vec![];
    for name in ["builds.csv", "builds.json"] {
        let bytes = fs::read(dataset.join(name))?;
        ensure!(
            hex::encode(Sha256::digest(&bytes)) == m["downloads"][name]["sha256"],
            "Checksum mismatch for {name}"
        );
        files.push((name, bytes))
    }
    let data: V = serde_json::from_slice(&files[1].1)?;
    let builds = list(&data["builds"]);
    ensure!(
        data["revision"] == rev && m["rows"] == builds.len(),
        "Inconsistent dataset revision or row count"
    );
    let day = builds
        .iter()
        .filter_map(|r| s(&r["checked_at"]).get(..10))
        .max()
        .context("Missing check date")?;
    day.parse::<NaiveDate>()?;
    let mut meta = json!({});
    for k in [
        "schema",
        "revision",
        "rows",
        "repositories",
        "base_url",
        "downloads",
    ] {
        meta[k] = m[k].clone()
    }
    meta["latest_check_date"] = json!(day);
    files.push((
        "manifest.json",
        dump(&meta, Some(2), true, false)?.into_bytes(),
    ));
    fs::create_dir_all(destination)?;
    let dest = destination.join(format!("{day}-{}.zip", &rev[..12]));
    let tmp = tempfile::NamedTempFile::new_in(destination)?;
    let mut zip = ZipWriter::new(tmp);
    for (name, bytes) in files {
        zip.start_file(name, deflated())?;
        zip.write_all(&bytes)?
    }
    zip.finish()?.persist_noclobber(&dest)?;
    println!("{}", dest.display());
    Ok(())
}
fn revision(day: NaiveDate) -> Result<String> {
    let until = format!("{day}T23:59:59Z");
    let shallow = command(
        Command::new("git").args(["rev-parse", "--is-shallow-repository"]),
        30,
        true,
    )?
    .trim()
        == "true";
    let rev = if shallow {
        let repo = env::var("GITHUB_REPOSITORY")?;
        command(
            Command::new("gh").args([
                "api",
                &format!("repos/{repo}/commits?sha=main&until={until}&per_page=1"),
                "--jq",
                ".[0].sha",
            ]),
            60,
            true,
        )?
    } else {
        command(
            Command::new("git").args([
                "rev-list",
                "--first-parent",
                "-1",
                &format!("--before={until}"),
                "HEAD",
            ]),
            60,
            true,
        )?
    };
    let rev = rev.trim();
    ensure!(lc::COMMIT_RE.is_match(rev), "No historical revision");
    if shallow {
        command(
            Command::new("git").args(["fetch", "--depth=1", "--no-tags", "origin", rev]),
            180,
            false,
        )?;
    }
    Ok(rev.into())
}
fn snapshot(rev: &str) -> Result<V> {
    ensure!(lc::COMMIT_RE.is_match(rev), "Invalid revision");
    let mut cmd = Command::new("git");
    cmd.args(["archive", rev, "data/days"]);
    for path in [
        "lean.json",
        "registered.json",
        "hexagon.json",
        "discovery.json",
        "source-builds.json",
        "paper-requests.json",
        "project-links.json",
        "scoped/",
    ] {
        if Command::new("git")
            .args(["cat-file", "-e", &format!("{rev}:data/{path}")])
            .output()?
            .status
            .success()
        {
            cmd.arg(format!("data/{path}"));
        }
    }
    let result = cmd.output()?;
    ensure!(result.status.success(), "Could not read snapshot");
    let mut archive = tar::Archive::new(result.stdout.as_slice());
    let mut files = json!({});
    let scoped = tempfile::tempdir()?;
    for entry in archive.entries()? {
        let mut entry = entry?;
        let name = entry.path()?.strip_prefix("data")?.to_path_buf();
        if !entry.header().entry_type().is_file() || !name.extension().is_some_and(|s| s == "json")
        {
            continue;
        }
        if name.starts_with("scoped") {
            let mut bytes = vec![];
            entry.read_to_end(&mut bytes)?;
            fs::write(scoped.path().join(name.file_name().unwrap()), bytes)?
        } else {
            files[name.to_str().context("Invalid path")?] = serde_json::from_reader(entry)?;
        }
    }
    let mut days = fields(&files)
        .filter(|(k, _)| k.starts_with("days/"))
        .rev()
        .map(|(_, v)| v.clone())
        .collect::<Vec<_>>();
    if !list(&files["registered.json"]["papers"]).is_empty() {
        days.push(files["registered.json"].clone())
    }
    let extra = [
        discovery::days(&files["discovery.json"]),
        paper_requests::days(&files["paper-requests.json"]),
    ];
    for source in ["arxiv", "hexagon"] {
        if source == "hexagon" {
            days.extend_from_slice(list(&hexagon::days(&files["hexagon.json"])))
        }
        for v in &extra {
            days.extend(list(v).iter().filter(|r| r["source"] == source).cloned())
        }
    }
    let mut days = V::Array(days);
    let mut results = files["lean.json"].take();
    lc::canonicalize(&mut days, &results);
    projects::attach(
        &mut days,
        &mut results,
        &mut json!({}),
        &files["project-links.json"],
        scoped.path(),
    )?;
    let (mut listed, mut checked, mut clean) = (0, 0, 0);
    for (p, _) in render::catalogue_papers(list(&days)) {
        listed += 1;
        let mut outcomes = list(&p["signals"]["github"])
            .iter()
            .filter_map(|g| lc::linked_result(g, &results))
            .collect::<Vec<_>>();
        if p["source_artifact"].is_object() {
            outcomes.extend(list(&files["source-builds.json"][artifacts::paper_id(&p)]).last());
        }
        if !outcomes.is_empty() {
            checked += 1
        }
        if outcomes.iter().any(|r| r["status"] == "builds") {
            clean += 1
        }
    }
    Ok(json!({"revision":rev,"listed":listed,"checked":checked,"clean":clean}))
}
pub fn collect(start: Option<NaiveDate>, end: Option<NaiveDate>) -> Result<()> {
    let yesterday = Utc::now().date_naive() - Days::new(1);
    let (mut day, last) = if let Some(d) = start {
        (d, end.context("Specify a range of completed UTC days")?)
    } else {
        (yesterday - Days::new(2), yesterday)
    };
    ensure!(
        day <= last && last <= yesterday,
        "Specify a range of completed UTC days"
    );
    let path = Path::new("data/coverage-history.json");
    let mut history = if path.try_exists()? {
        read_json(path)?
    } else {
        json!({})
    };
    while day <= last {
        let id = day.to_string();
        if start.is_some() || history[&id].is_null() {
            history[&id] = snapshot(&revision(day)?)?;
            println!("{day} {}", history[&id]);
        }
        day += chrono::TimeDelta::days(1)
    }
    replace(path, crate::canonical(&history)?.as_bytes())
}

// These reviewed upstream Python verifiers remove fresh objects at context
// exit. Supply one Rust-owned scratch path through their existing Python
// context manager API. Never alter the checked-out verifier on disk.
const AUTHOR_CONTEXT: &str = r#"import contextlib, runpy, sys, tempfile, os
prefix, scratch = sys.argv[1:3]
sys.argv = sys.argv[3:]
sys.path[0] = os.path.dirname(sys.argv[0])
original = tempfile.TemporaryDirectory
def temporary(*a, **kw):
    selected = (not a and not kw) if prefix == '@default' else kw.get('prefix') == prefix
    return contextlib.nullcontext(scratch) if selected else original(*a, **kw)
tempfile.TemporaryDirectory = temporary
runpy.run_path(sys.argv[0], run_name='__main__')
"#;
pub fn keep(
    prefix: &str,
    sub: &Path,
    destination: &Path,
    script: &Path,
    args: &[String],
) -> Result<()> {
    ensure!(
        sub.components()
            .all(|c| matches!(c, Component::Normal(_) | Component::CurDir)),
        "Invalid object directory"
    );
    ensure!(
        !destination.try_exists()? && !destination.is_symlink(),
        "Destination already exists"
    );
    let tmp = tempfile::Builder::new()
        .prefix("paperlane-replay-")
        .tempdir()?;
    let scratch = tmp.path().join("scratch");
    fs::create_dir(&scratch)?;
    let status = Command::new("python3")
        .args(["-B", "-c", AUTHOR_CONTEXT, prefix])
        .arg(&scratch)
        .arg(script.canonicalize()?)
        .args(args)
        .status()?;
    if !status.success() {
        drop(tmp);
        std::process::exit(status.code().unwrap_or(1))
    }
    let src = if sub == Path::new(".") {
        scratch.clone()
    } else {
        scratch.join(sub)
    };
    ensure!(
        src.is_dir()
            && !src.is_symlink()
            && src.canonicalize()?.starts_with(tmp.path().canonicalize()?)
            && src.read_dir()?.next().is_some(),
        "Expected fresh build objects"
    );
    ensure!(
        !destination.try_exists()? && !destination.is_symlink(),
        "Destination already exists"
    );
    if let Err(e) = fs::rename(&src, destination) {
        if e.kind() != std::io::ErrorKind::CrossesDevices {
            return Err(e.into());
        }
        let stage = tempfile::tempdir_in(destination.parent().context("Invalid destination")?)?;
        let objects = stage.path().join("objects");
        for file in WalkDir::new(&src) {
            let file = file?;
            let path = file.path();
            let target = objects.join(path.strip_prefix(&src)?);
            if file.file_type().is_dir() {
                fs::create_dir_all(target)?
            } else if file.file_type().is_symlink() {
                #[cfg(unix)]
                std::os::unix::fs::symlink(fs::read_link(path)?, target)?;
                #[cfg(not(unix))]
                anyhow::bail!("Cannot preserve symbolic link");
            } else {
                fs::copy(path, target)?;
            }
        }
        fs::rename(objects, destination)?;
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_bundle() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let src = tmp.path().join("site");
        fs::create_dir(&src)?;
        for n in ["index.html", "A B.html", ".nojekyll", "image.svg"] {
            fs::write(src.join(n), "original")?
        }
        let path = tmp.path().join("legacy.zip");
        bundle(&src, &path)?;
        let mut zip = zip::ZipArchive::new(fs::File::open(path)?)?;
        assert_eq!(zip.len(), 3);
        for file in ["index.html", "A B.html", "image.svg"] {
            let mut result = String::new();
            zip.by_name(file)?.read_to_string(&mut result)?;
            if file == "image.svg" {
                assert_eq!(result, "original")
            } else {
                assert!(result.contains("+location.search+location.hash"));
                assert!(result.contains(if file == "index.html" {
                    "/paperlane/\""
                } else {
                    "/paperlane/A%20B.html"
                }))
            }
        }
        Ok(())
    }
}
