//! Versioned source archives are independent of the GitHub build history.
//! Never synthesize Git commits from archive digests.
use crate::{arxiv, discovery, hexagon, leancheck as lc};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Duration, Utc};
use serde_json::{Value as V, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fs,
    io::{self, Cursor, Read},
    path::{Component, Path, PathBuf},
    time::Instant,
};
pub const STORE: &str = "data/source-builds.json";
const MAX_EXPANDED: usize = 80 * 1024 * 1024;
const MAX_MEMBERS: usize = 20000;
fn s(v: &V) -> &str {
    v.as_str().unwrap_or_default()
}
pub fn parse_id(id: &str) -> Result<(&str, &str)> {
    let (source, value) = id.split_once(':').unwrap_or(("arxiv", id));
    let valid = match source {
        "arxiv" => arxiv::ID_RE.is_match(value),
        "hexagon" => hexagon::VERSIONED_RE.is_match(value),
        _ => false,
    };
    ensure!(
        valid
            && value.rsplit_once('v').is_some_and(|(_, n)| !n.is_empty()
                && n.bytes().all(|x| x.is_ascii_digit())
                && n.bytes().any(|x| x != b'0')),
        "A source build requires an exact arXiv or Hexagon version"
    );
    Ok((source, value))
}
pub fn normalized_id(id: &str) -> Result<String> {
    let (source, val) = parse_id(id)?;
    Ok(if source == "arxiv" {
        val.to_string()
    } else {
        format!("hexagon:{val}")
    })
}
fn paper_key(p: &V) -> String {
    format!(
        "{}:{}v{}",
        p["source"].as_str().unwrap_or("arxiv"),
        s(&p["id"]),
        p.get("version").unwrap_or(&json!(1))
    )
}
pub fn paper_id(p: &V) -> String {
    normalized_id(&paper_key(p)).expect("invalid versioned paper id")
}
pub fn slug(id: &str) -> String {
    parse_id(id)
        .expect("invalid identifier")
        .1
        .replace('/', "-")
}
pub fn source_name(id: &str) -> String {
    if id.starts_with("hexagon:") {
        "Hexagon"
    } else {
        "arXiv"
    }
    .into()
}
pub fn source_url(id: &str) -> String {
    let (source, val) = parse_id(id).expect("invalid identifier");
    let domain = if source == "arxiv" {
        "arxiv.org"
    } else {
        "hexagonmath.org"
    };
    format!("https://{domain}/src/{val}")
}
fn internal_repo(id: &str) -> String {
    format!("{}-source/{}", parse_id(id).unwrap().0, slug(id))
}
pub fn report_path(id: &str) -> String {
    format!(
        "lean/artifacts/{}/{}.html",
        parse_id(id).unwrap().0,
        slug(id)
    )
}
pub fn project_path(artifact: &V) -> Option<String> {
    let paths: Vec<_> = artifact["project_files"]
        .as_array()?
        .iter()
        .filter_map(V::as_str)
        .map(|x| {
            Path::new(x)
                .components()
                .filter(|c| *c != Component::CurDir)
                .collect::<PathBuf>()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    let path = lc::project_dir(&json!(paths), "")?;
    let has = |name: &str| {
        paths
            .iter()
            .any(|p| Path::new(p) == Path::new(&path).join(name))
    };
    (has("lean-toolchain") && (has("lakefile.lean") || has("lakefile.toml"))).then_some(path)
}
pub fn plan(catalogue: &V, previous: &V, force: Option<&str>, limit: usize) -> Result<Vec<V>> {
    let force = force
        .filter(|x| !x.is_empty())
        .map(normalized_id)
        .transpose()?;
    let when = lc::now();
    let mut jobs = vec![];
    for entry in catalogue["papers"]
        .as_object()
        .into_iter()
        .flat_map(|e| e.values())
    {
        let p = &entry["paper"];
        let Some(path) = project_path(&p["source_artifact"]) else {
            continue;
        };
        let id = normalized_id(&paper_key(p))?;
        if force.as_ref().is_some_and(|f| f != &id) {
            continue;
        }
        let old = previous[&id].as_array().and_then(|x| x.last());
        let mut job = json!({"id":id,"path":path});
        if let Some(r) = old.filter(|_| force.is_none()) {
            if r["status"] == "timeout" && r["minutes"].as_u64().unwrap_or(90) < 300 {
                job["minutes"] = json!(300)
            } else if r["status"] != "error"
                || when - s(&r["checked_at"]).parse::<DateTime<Utc>>()? < Duration::days(7)
            {
                continue;
            }
        }
        jobs.push((s(&entry["listed"]), job));
    }
    ensure!(
        force.is_none() || !jobs.is_empty(),
        "The requested version has no discovered Lake source project"
    );
    jobs.sort_by_key(|x| x.0);
    let mut selected = vec![];
    if force.is_none() && limit >= 2 {
        for hex in [false, true] {
            if let Some((_, job)) = jobs
                .iter()
                .find(|(_, j)| s(&j["id"]).starts_with("hexagon:") == hex)
            {
                selected.push(job.clone());
            }
        }
    }
    let used: HashSet<String> = selected.iter().map(|j| s(&j["id"]).into()).collect();
    selected.extend(
        jobs.into_iter()
            .map(|(_, j)| j)
            .filter(|j| !used.contains(s(&j["id"]))),
    );
    selected.truncate(limit);
    Ok(selected)
}
/// Keep output under the fresh staging directory. Treat declared lengths as
/// untrusted and limit actual decompressed bytes as well as member counts.
struct Extractor<'a> {
    target: &'a Path,
    seen: HashSet<PathBuf>,
    remaining: u64,
}
impl Extractor<'_> {
    fn member(&mut self, name: &str, directory: bool, mut source: impl Read) -> Result<()> {
        let path = Path::new(name);
        ensure!(
            !name.contains(['\\', '\0'])
                && path
                    .components()
                    .all(|p| matches!(p, Component::Normal(_) | Component::CurDir)),
            "Source archive contains an unsafe path"
        );
        let path: PathBuf = path
            .components()
            .filter(|c| *c != Component::CurDir)
            .collect();
        if path.as_os_str().is_empty() {
            return Ok(());
        }
        ensure!(
            self.seen.insert(path.clone()) || directory,
            "Source archive contains duplicate files"
        );
        let mut output = self.target.to_path_buf();
        for part in path.components() {
            output.push(part);
            ensure!(!output.is_symlink(), "Source archive contains unsafe link");
        }
        if directory {
            fs::create_dir_all(output)?;
            return Ok(());
        }
        fs::create_dir_all(output.parent().unwrap())?;
        let mut file = fs::File::create_new(output)?;
        let n = io::copy(&mut source.by_ref().take(self.remaining + 1), &mut file)?;
        ensure!(
            n <= self.remaining,
            "Source archive exceeds expanded size limit"
        );
        self.remaining -= n;
        Ok(())
    }
}
/// The ZIP reader indexes by filename and can coalesce repeated names before
/// by_index() sees them. Count original central directory records and reject
/// duplicate files before extracting any data. Repeated directory entries
/// remain harmless, as in the tar reader.
fn check_zip_names(body: &[u8], start: u64, indexed: usize) -> Result<()> {
    let mut dir = body
        .get(usize::try_from(start)?..)
        .context("Invalid ZIP directory offset")?;
    let mut names = HashSet::new();
    let mut entries = 0;
    while dir.starts_with(b"PK\x01\x02") {
        entries += 1;
        ensure!(
            entries <= MAX_MEMBERS,
            "ZIP source archive exceeds member limit"
        );
        let header = dir.get(..46).context("Incomplete ZIP central directory")?;
        // ZIP central directory header lengths for filename, extra and comment.
        let size = |i: usize| usize::from(u16::from_le_bytes([header[i], header[i + 1]]));
        let end = 46 + size(28);
        let name = dir.get(46..end).context("Incomplete ZIP member name")?;
        ensure!(
            names.insert(name) || name.ends_with(b"/"),
            "Source archive contains duplicate files"
        );
        dir = dir
            .get(end + size(30) + size(32)..)
            .context("Incomplete ZIP record")?;
    }
    ensure!(names.len() == indexed, "Ambiguous ZIP member names");
    Ok(())
}

pub fn extract_archive(body: &[u8], target: &Path) -> Result<()> {
    ensure!(
        !target.is_symlink(),
        "Source archive target is not a directory"
    );
    let mut inflated = vec![];
    let body = if body.starts_with(&[0x1f, 0x8b]) {
        flate2::read::MultiGzDecoder::new(body)
            .take(MAX_EXPANDED as u64 + 1)
            .read_to_end(&mut inflated)?;
        inflated.as_slice()
    } else {
        body
    };
    ensure!(
        body.len() <= MAX_EXPANDED,
        "Source archive exceeds expanded size limit"
    );
    let mut writer = Extractor {
        target,
        seen: HashSet::new(),
        remaining: MAX_EXPANDED as u64,
    };
    if let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(body)) {
        check_zip_names(body, zip.central_directory_start(), zip.len())?;
        for i in 0..zip.len() {
            let member = zip.by_index(i)?;
            ensure!(
                matches!(
                    member.unix_mode().unwrap_or(0) & 0o170000,
                    0 | 0o100000 | 0o040000
                ),
                "Source ZIP contains an unsupported member"
            );
            ensure!(
                member.size() <= writer.remaining,
                "ZIP source archive exceeds size limit"
            );
            let name = member.name().to_owned();
            writer.member(&name, member.is_dir(), member)?;
        }
    } else {
        for (i, entry) in tar::Archive::new(body).entries()?.enumerate() {
            ensure!(i < MAX_MEMBERS, "Source archive exceeds member limit");
            let entry = entry?;
            let kind = entry.header().entry_type();
            ensure!(
                kind.is_file() || kind.is_dir(),
                "Source archive contains an unsupported member"
            );
            let name = String::from_utf8(entry.path_bytes().into_owned())?;
            writer.member(&name, kind.is_dir(), entry)?;
        }
    }
    Ok(())
}
pub fn run(id: &str, path: &str, out: &Path, minutes: u64) -> Result<V> {
    let id = normalized_id(id)?;
    ensure!(
        lc::PATH_RE.is_match(path)
            && !path.split('/').any(|p| p == "..")
            && (1..=300).contains(&minutes),
        "Invalid archive build path or time limit"
    );
    fs::create_dir_all(out)?;
    let src = out.join("src");
    if src.exists() {
        fs::remove_dir_all(&src)?
    }
    fs::create_dir(&src)?;
    let mut result = json!({"repo":internal_repo(&id),"artifact_id":id,"archive_sha256":null,"path":path,"commit":null,"toolchain":null,"status":"error","sorries":0,"seconds":0,"minutes":minutes,"source":format!("{} source archive",source_name(&id)),"checked_at":lc::iso(lc::now())});
    let start = Instant::now();
    let extraction = discovery::read_bytes(&source_url(&id), MAX_EXPANDED, None).and_then(|body| {
        result["archive_sha256"] = json!(hex::encode(Sha256::digest(&body)));
        extract_archive(&body, &src)
    });
    let outcome = match extraction {
        Ok(()) => lc::build_project(&src, path, &mut result, &out.join("build.log"), minutes)?,
        Err(e) => ("error", format!("Source archive unavailable: {e}")),
    };
    lc::finish(out, result, start, outcome)
}
pub fn clean(raw: &V, id: &str, path: &str) -> Option<V> {
    parse_id(id).ok()?;
    if raw["artifact_id"] != id || raw["repo"] != internal_repo(id) || raw["path"] != path {
        return None;
    }
    let hash = &raw["archive_sha256"];
    if hash.is_null() {
        if raw["status"] != "error" {
            return None;
        }
    } else if s(hash).len() != 64
        || !s(hash)
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    {
        return None;
    }
    let mut clean = lc::clean(raw, true)?;
    for field in ["repo", "commit", "requested_commit"] {
        clean.as_object_mut()?.shift_remove(field);
    }
    clean["artifact_id"] = json!(id);
    clean["source"] = json!(format!("{} source archive", source_name(id)));
    clean["archive_sha256"] = hash.clone();
    clean["source_url"] = json!(source_url(id));
    Some(clean)
}
pub fn record(folder: &Path, store: &Path, planned: &V, url: Option<&str>) -> Result<usize> {
    let mut expected = HashMap::new();
    let mut ids = vec![];
    for job in planned.as_array().context("Invalid archive jobs")? {
        let id = s(&job["id"]);
        parse_id(id)?;
        if expected
            .insert(id, job["path"].as_str().context("Missing project path")?)
            .is_none()
        {
            ids.push(id);
        }
    }
    let mut results = lc::load(store)?;
    let mut observed = HashMap::new();
    for f in lc::result_files(folder) {
        let Ok(raw) = crate::read_json(&f) else {
            continue;
        };
        let id = s(&raw["artifact_id"]);
        if let Some(&path) = expected.get(id)
            && let Some(result) = clean(&raw, id, path)
        {
            observed.entry(id.to_owned()).or_insert(result);
        }
    }
    for id in ids {
        let mut result=observed.remove(id).unwrap_or_else(||json!({"artifact_id":id,"source":format!("{} source archive",source_name(id)),"source_url":source_url(id),"archive_sha256":null,"path":expected[id],"status":"error","sorries":0,"detail":lc::MISSING_BUILD_RESULT,"checked_at":lc::iso(lc::now())}));
        if let Some(url) = url {
            result["run"] = json!(url)
        }
        if results.get(id).is_none() {
            results[id] = json!([])
        }
        results[id]
            .as_array_mut()
            .context("Malformed archive history")?
            .push(result);
    }
    crate::replace(store, crate::pretty(&results)?.as_bytes())?;
    Ok(expected.len())
}
pub fn receipt(id: &str, result: &V) -> (String, String) {
    let (source, value) = parse_id(id).expect("invalid archive version");
    let payload =
        json!({"schema":1,"kind":format!("{source}-source-build"),(source):value,"result":result});
    let text = crate::canonical(&payload).expect("encode source-build receipt");
    let digest = hex::encode(Sha256::digest(text.as_bytes()));
    let hash = result["archive_sha256"].as_str().unwrap_or("unavailable");
    (
        format!(
            "lean/artifacts/{source}/{}/records/{hash}/{digest}.json",
            slug(id)
        ),
        text,
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn version_and_namespace() {
        assert!(parse_id("2401.12345").is_err());
        assert!(parse_id("2401.12345v0").is_err());
        assert_eq!(
            normalized_id("arxiv:math/0601001v3").unwrap(),
            "math/0601001v3"
        );
        assert_eq!(
            report_path("hexagon:2410.12345v2"),
            "lean/artifacts/hexagon/2410.12345v2.html"
        );
        assert_ne!(
            report_path("hexagon:2410.12345v2"),
            report_path("2410.12345v2")
        );
    }
    #[test]
    fn tar_and_zip_extraction() -> Result<()> {
        use io::Write;
        let tmp = tempfile::tempdir()?;
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        zip.start_file("../outside", zip::write::SimpleFileOptions::default())?;
        zip.write_all(b"bad")?;
        assert!(extract_archive(&zip.finish()?.into_inner(), tmp.path()).is_err());
        let mut tar = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_size(4);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append_data(&mut header, "anc/Proof.lean", &b"test"[..])?;
        extract_archive(&tar.into_inner()?, tmp.path())?;
        assert_eq!(fs::read(tmp.path().join("anc/Proof.lean"))?, b"test");
        Ok(())
    }
    #[test]
    fn zip_names_are_checked_before_extraction() -> Result<()> {
        use io::Write;
        let tmp = tempfile::tempdir()?;
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for name in ["proof.lean", "other.lean"] {
            writer.start_file(name, zip::write::SimpleFileOptions::default())?;
            writer.write_all(b"fixture")?;
        }
        let mut zip = writer.finish()?.into_inner();
        extract_archive(&zip, &tmp.path().join("valid"))?;
        assert_eq!(fs::read(tmp.path().join("valid/other.lean"))?, b"fixture");
        for i in 0..zip.len() - 10 {
            if &zip[i..i + 10] == b"other.lean" {
                zip[i..i + 10].copy_from_slice(b"proof.lean");
            }
        }
        let target = tmp.path().join("repeated");
        assert!(extract_archive(&zip, &target).is_err());
        assert!(!target.join("proof.lean").exists());
        Ok(())
    }

    #[test]
    fn plan_and_store_bind_the_source_version() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("source-builds.json");
        let id = "2610.00001v1";
        let cat = json!({"papers":{"x":{"paper":{"id":"2610.00001","source_artifact":{"project_files":["./anc/lean-toolchain","anc/lakefile.toml"]}},"listed":"2026-10-23"}}});
        let jobs = plan(&cat, &json!({}), None, 2)?;
        assert_eq!(jobs, vec![json!({"id":id,"path":"anc"})]);
        let mut raw = json!({"repo":internal_repo(id),"artifact_id":id,"path":"anc","status":"builds","theorems":3});
        assert!(clean(&raw, id, "anc").is_none());
        raw["archive_sha256"] = json!("a".repeat(64));
        fs::write(tmp.path().join("result.json"), crate::pretty(&raw)?)?;
        assert_eq!(record(tmp.path(), &path, &json!(jobs), None)?, 1);
        let results = lc::load(&path)?;
        assert!(results[id][0].get("commit").is_none());
        assert_eq!(results[id][0]["archive_sha256"], raw["archive_sha256"]);
        assert!(plan(&cat, &results, None, 2)?.is_empty());
        Ok(())
    }
}
