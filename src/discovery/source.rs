//! Examine bounded manuscript archives in memory. Never unpack them onto disk.
use super::*;
use flate2::read::MultiGzDecoder;
use sha2::{Digest, Sha256};
use std::{
    io::{Cursor, Read, Seek, Write},
    process::{Command, Stdio},
};
use wait_timeout::ChildExt;

const EXPANDED: u64 = 40 * 1024 * 1024;
#[derive(Default)]
struct Manuscript {
    chunks: Vec<String>,
    bytes: u64,
    lean: usize,
    markers: Vec<String>,
}
impl Manuscript {
    fn observe(&mut self, name: &str, size: u64, stream: impl Read) -> Result<()> {
        let filename = name.rsplit('/').next().unwrap_or_default();
        if filename.ends_with(".lean") {
            self.lean += 1
        }
        if signals::LEAN_FILES.contains(&filename) && self.markers.len() < 100 {
            self.markers.push(name.to_string())
        }
        if size <= MAX_TEXT as u64 - self.bytes
            && name.rsplit_once('.').is_some_and(|(_, ext)| {
                matches!(
                    ext.to_ascii_lowercase().as_str(),
                    "tex" | "txt" | "md" | "rst"
                )
            })
        {
            let mut text = Vec::new();
            stream.take(size).read_to_end(&mut text)?;
            self.chunks
                .push(String::from_utf8_lossy(&text).into_owned());
            self.bytes += size;
        }
        Ok(())
    }
}
pub fn inspect_source(input: &[u8]) -> Result<(String, Value)> {
    let mut body = input;
    let mut decoded = Vec::new();
    if body.starts_with(&[31, 139]) {
        MultiGzDecoder::new(body)
            .take(EXPANDED + 1)
            .read_to_end(&mut decoded)?;
        ensure!(
            decoded.len() as u64 <= EXPANDED,
            "expanded source exceeded size limit"
        );
        body = &decoded;
    }
    let mut file = Manuscript::default();
    if let Ok(mut archive) = zip::ZipArchive::new(Cursor::new(body)) {
        ensure!(
            archive.len() <= 20000,
            "expanded ZIP source exceeded member limit"
        );
        let mut remaining = EXPANDED;
        for i in 0..archive.len() {
            let m = archive.by_index(i)?;
            remaining = remaining
                .checked_sub(m.size())
                .context("expanded ZIP source exceeded size limit")?;
            if !m.is_dir() {
                file.observe(&m.name().to_owned(), m.size(), m)?
            }
        }
    } else {
        let mut archive = tar::Archive::new(body);
        let mut entries = archive.entries()?.peekable();
        if body.len() < 512 || entries.peek().is_some_and(Result::is_err) {
            return Ok((
                String::from_utf8_lossy(&body[..body.len().min(MAX_TEXT)]).into_owned(),
                Value::Null,
            ));
        }
        for m in entries {
            let member = m?;
            if member.header().entry_type().is_file() {
                let name = String::from_utf8_lossy(&member.path_bytes()).into_owned();
                file.observe(&name, member.size(), member)?
            }
        }
    }
    let artifact = if file.lean > 0 {
        json!({"lean_files":file.lean,"project_files":file.markers})
    } else {
        Value::Null
    };
    Ok((file.chunks.join("\n"), artifact))
}
fn pdf_text(body: &[u8]) -> Result<String> {
    let mut input = tempfile::tempfile()?;
    input.write_all(body)?;
    input.rewind()?;
    let mut proc = Command::new("pdftotext")
        .args(["-raw", "-", "-"])
        .env_clear()
        .env("PATH", "/usr/local/bin:/opt/homebrew/bin:/usr/bin:/bin")
        .stdin(input)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let out = proc.stdout.take().context("Missing PDF output")?;
    let reader = std::thread::spawn(move || -> std::io::Result<Vec<u8>> {
        let mut bytes = vec![];
        let mut output = out.take(MAX_TEXT as u64);
        output.read_to_end(&mut bytes)?;
        std::io::copy(&mut output.into_inner(), &mut std::io::sink())?;
        Ok(bytes)
    });
    let ok = match proc.wait_timeout(Duration::from_secs(30))? {
        Some(status) => status.success(),
        None => {
            let _ = proc.kill();
            let _ = proc.wait();
            false
        }
    };
    let bytes = reader
        .join()
        .map_err(|_| anyhow::anyhow!("PDF reader failed"))??;
    ensure!(ok, "PDF extraction failed");
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}
pub fn read_manuscript(p: &Value) -> (String, Value) {
    let source = source_of(p);
    let pid = text(&p["id"]);
    let valid = if source == "arxiv" {
        arxiv::ID_RE.is_match(pid)
    } else {
        hexagon::ID_RE.is_match(pid)
    };
    let version = p.get("version");
    if !valid || version.is_some_and(|v| !v.is_null() && v.as_u64().unwrap_or_default() == 0) {
        return (String::new(), Value::Null);
    }
    let ident = if version.is_some_and(Value::is_null) {
        pid.to_owned()
    } else {
        format!("{pid}v{}", version.and_then(Value::as_u64).unwrap_or(1))
    };
    let domain = if source == "arxiv" {
        "arxiv.org"
    } else {
        "hexagonmath.org"
    };
    let url = format!("https://{domain}/src/{ident}");
    let result = read_bytes(&url, MAX_DOWNLOAD, None).and_then(|body| {
        let (content, mut artifact) = inspect_source(&body)?;
        if !artifact.is_null() {
            artifact["url"] = url.into();
            artifact["observed_sha256"] = hex::encode(Sha256::digest(&body)).into()
        }
        Ok((content, artifact))
    });
    match result {
        Ok((content, artifact)) => {
            let start = content.trim_start();
            let html = start
                .get(..14.min(start.len()))
                .unwrap_or_default()
                .to_ascii_lowercase();
            if !artifact.is_null()
                || (!start.is_empty()
                    && !html.starts_with("<!doctype html")
                    && !html.starts_with("<html"))
            {
                return (content, artifact);
            }
        }
        Err(e) => eprintln!("source unavailable for {}: {e}", key(p)),
    }
    if source == "arxiv" {
        sleep(arxiv::API_PAUSE)
    }
    let pdf = read_bytes(&format!("https://{domain}/pdf/{ident}"), MAX_DOWNLOAD, None)
        .and_then(|bytes| pdf_text(&bytes))
        .unwrap_or_else(|e| {
            eprintln!("PDF unavailable for {}: {e}", key(p));
            String::new()
        });
    (pdf, Value::Null)
}
pub fn paper_text(p: &Value) -> String {
    read_manuscript(p).0
}
pub fn manuscript_body(text: &str) -> String {
    let body = re!(r"(?s)\\begin\s*\{thebibliography\}.*?\\end\s*\{thebibliography\}")
        .replace_all(text, "");
    if let Some(h) = re!(r"(?im)^\s*(?:\d+\.?\s+)?(?:References|Bibliography)\s*$")
        .find_iter(&body)
        .last()
    {
        let tail = &body[h.end()..];
        let appendix = re!(r"(?im)^\s*(?:Appendix(?:\s+[A-Z])?\b|Supplementary Material\b)")
            .find(tail)
            .map_or("", |m| &tail[m.start()..]);
        return format!("{}{appendix}", &body[..h.start()]);
    }
    body.into_owned()
}
pub fn source_links(text: &str) -> Object {
    let body = manuscript_body(text).replace(r"\_", "_");
    let body = re!(r"(github\.com/[^\s<>]+/)\s*\n\s*").replace_all(&body, "$1");
    signals::preferred_repo_links(&signals::find_links(&body).into())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn archive_metadata() {
        let mut tar = tar::Builder::new(vec![]);
        for name in [
            "paper.tex",
            "anc/lean/Main.lean",
            "anc/lean/lean-toolchain",
            "anc/lean/lakefile.toml",
        ] {
            let data = b"Code: https://github.com/a/deep\\_project";
            let mut h = tar::Header::new_gnu();
            h.set_size(data.len() as u64);
            h.set_cksum();
            tar.append_data(&mut h, name, &data[..]).unwrap();
        }
        let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gzip.write_all(&tar.into_inner().unwrap()).unwrap();
        let (text, meta) = inspect_source(&gzip.finish().unwrap()).unwrap();
        assert_eq!(meta["lean_files"], 1);
        assert_eq!(meta["project_files"].as_array().unwrap().len(), 2);
        assert!(source_links(&text).contains_key("a/deep_project"));
    }
    #[test]
    fn references_and_appendices() {
        for body in [
            "https://github.com/a/b\nReferences\nhttps://github.com/a/c\nAppendix A\nhttps://github.com/a/d",
            r"https://github.com/a/b \begin{thebibliography} https://github.com/a/c \end{thebibliography} https://github.com/a/d",
        ] {
            assert_eq!(
                source_links(body).keys().cloned().collect::<Vec<_>>(),
                ["a/b", "a/d"]
            )
        }
    }
}
