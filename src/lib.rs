//! Shared data formats for Paperlane's offline catalogue and build workers.
pub const USER_AGENT: &str = "Paperlane/0.1.0 (+https://github.com/pragyaangaur/paperlane)";

mod encoding;
pub use encoding::{canonical, dump, pretty, spaced};
pub mod report_store;

use anyhow::{Context, Result};
use serde_json::Value;
use std::{fs, io::Write, path::Path};

pub fn read_json(path: &Path) -> Result<Value> {
    serde_json::from_slice(&fs::read(path).with_context(|| format!("Read {}", path.display()))?)
        .with_context(|| format!("Parse {}", path.display()))
}

pub fn replace(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut file = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
    file.write_all(bytes)?;
    if let Ok(metadata) = fs::metadata(path) {
        file.as_file().set_permissions(metadata.permissions())?;
    }
    file.persist(path)?;
    Ok(())
}
pub mod arxiv;
pub mod badge;
pub mod categories;
pub mod coverage;
pub mod leancheck;
pub mod licenses;
pub mod projects;
pub mod reproduction;
pub mod signals;
pub mod verify;

pub fn set_output(name: &str, value: impl std::fmt::Display) -> Result<()> {
    if let Some(path) = std::env::var_os("GITHUB_OUTPUT") {
        let line = value.to_string();
        anyhow::ensure!(!line.contains(['\n', '\r']), "invalid multiline output");
        writeln!(
            fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)?,
            "{name}={line}"
        )?;
    }
    Ok(())
}
pub(crate) fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}
pub(crate) fn list(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}
pub(crate) fn fields(v: &Value) -> impl DoubleEndedIterator<Item = (&String, &Value)> {
    v.as_object().into_iter().flat_map(|m| m.iter())
}

/// Capture subprocess output via a private temporary file so a full pipe
/// cannot deadlock the worker while the deadline is enforced.
pub(crate) fn command(
    cmd: &mut std::process::Command,
    seconds: u64,
    capture: bool,
) -> Result<String> {
    use std::{
        io::{Read, Seek},
        process::Stdio,
        time::Duration,
    };
    use wait_timeout::ChildExt;
    let mut file = tempfile::tempfile()?;
    if capture {
        cmd.stdout(Stdio::from(file.try_clone()?));
    }
    let mut child = cmd.spawn()?;
    let Some(status) = child.wait_timeout(Duration::from_secs(seconds))? else {
        let _ = child.kill();
        let _ = child.wait();
        return Err(std::io::Error::from(std::io::ErrorKind::TimedOut).into());
    };
    if capture && !status.success() && cmd.get_args().any(|a| a == "PaperlaneProbe.lean") {
        // Show only a bounded diagnostic from the isolated theorem probe.
        file.seek(std::io::SeekFrom::End(
            -file.metadata()?.len().min(4096).cast_signed(),
        ))?;
        let mut data = Vec::new();
        Read::by_ref(&mut file).take(4096).read_to_end(&mut data)?;
        eprintln!(
            "Lean probe diagnostic: {:?}",
            String::from_utf8_lossy(&data)
        );
    }
    anyhow::ensure!(
        status.success(),
        "{:?} exited with {status}",
        cmd.get_program()
    );
    file.rewind()?;
    let mut out = String::new();
    file.read_to_string(&mut out)?;
    Ok(out)
}
pub mod artifacts;
pub mod discovery;
pub mod hexagon;
pub mod labs;
pub mod labwatch;
pub mod paper_requests;
pub mod render;
pub fn load_days(root: &Path) -> Result<Value> {
    if !root.try_exists()? {
        return Ok(Value::Array(vec![]));
    }
    let mut paths = fs::read_dir(root)?
        .map(|p| p.map(|p| p.path()))
        .collect::<std::io::Result<Vec<_>>>()?;
    paths.sort_by(|a, b| b.cmp(a));
    Ok(Value::Array(
        paths
            .iter()
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .map(|p| read_json(p))
            .collect::<Result<_>>()?,
    ))
}
pub fn quote_path(text: &str) -> String {
    use std::fmt::Write;
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"_-./~".contains(&b) {
            out.push(b as char)
        } else {
            write!(out, "%{b:02X}").unwrap()
        }
    }
    out
}
pub mod maintenance;
pub mod similarity;
pub mod supplements;

/// Take the rows of a temporary JSON array without cloning nested papers.
pub fn into_rows(array: Value) -> Vec<Value> {
    match array {
        Value::Array(rows) => rows,
        _ => Vec::new(),
    }
}
