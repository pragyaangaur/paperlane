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
pub mod reproduction;
pub mod licenses;
pub mod verify;
pub mod arxiv;
pub mod signals;
pub mod categories;
