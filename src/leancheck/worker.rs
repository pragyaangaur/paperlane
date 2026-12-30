//! This module is invoked exclusively in isolated build jobs. Child
//! commands use argument vectors. Never evaluate an author's shell string.
use super::*;
use std::io::{Read, Seek, SeekFrom, Write};
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};
use wait_timeout::ChildExt;
type Outcome = (&'static str, String);
fn seconds(n: u64) -> Duration {
    Duration::from_secs(n)
}
fn exit_code(status: ExitStatus) -> i32 {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return -signal;
        }
    }
    status.code().unwrap_or(-1)
}
pub(super) fn sh(cmd: &[&str], cwd: &Path, timeout: Duration, log: &Path) -> Result<Option<i32>> {
    if timeout.is_zero() {
        return Ok(None);
    }
    let mut out = fs::OpenOptions::new().create(true).append(true).open(log)?;
    writeln!(out, "\n$ {}", cmd.join(" "))?;
    let mut child = Command::new(cmd[0])
        .args(&cmd[1..])
        .current_dir(cwd)
        .stdout(out.try_clone()?)
        .stderr(out)
        .stdin(Stdio::null())
        .spawn()?;
    if let Some(status) = child.wait_timeout(timeout)? {
        return Ok(Some(exit_code(status)));
    }
    let _ = child.kill();
    child.wait()?;
    Ok(None)
}
fn retry(cmd: &[&str], cwd: &Path, timeout: u64, log: &Path, tries: u64) -> Result<bool> {
    for i in 0..tries {
        if i > 0 {
            std::thread::sleep(seconds(i * 30));
        }
        if sh(cmd, cwd, seconds(timeout), log)? == Some(0) {
            return Ok(true);
        }
    }
    Ok(false)
}
fn capture(cmd: &[&str], cwd: &Path) -> Result<String> {
    let mut out = tempfile::tempfile()?;
    let mut child = Command::new(cmd[0])
        .args(&cmd[1..])
        .current_dir(cwd)
        .stdout(out.try_clone()?)
        .stderr(Stdio::null())
        .stdin(Stdio::null())
        .spawn()?;
    let Some(status) = child.wait_timeout(seconds(60))? else {
        let _ = child.kill();
        child.wait()?;
        anyhow::bail!("Command timed out")
    };
    ensure!(status.success(), "Command exited unsuccessfully");
    out.rewind()?;
    let mut text = String::new();
    out.take(1024 * 1024).read_to_string(&mut text)?;
    Ok(text.trim().into())
}
pub(super) fn read_log(path: &Path, start: u64) -> Result<String> {
    let mut file = fs::File::open(path)?;
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = vec![];
    file.read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}
pub fn missing_replay_tool(lines: &V) -> bool {
    strings(lines)
        .any(|line| line.contains("does not have the binary") && line.contains("leanchecker"))
}
pub fn failure_reason(text: &str) -> (&'static str, usize) {
    let errors = re!(r"(?m)(?:^error: [^\n]+?\.lean:\d+:\d+:|\.lean:\d+:\d+: error\b)")
        .find_iter(text)
        .count();
    let reason=if re!(r"(?i)no configuration file|lakefile\.(lean|toml).{0,40}(not found|does not exist)|could not find .{0,20}lakefile|no such file or directory[^\n]*(?:\n\s*| )file: [^\n]+\.lean").is_match(text){"setup"}
 else if re!(r"(?i)error:.{0,200}(failed to clone|failed to fetch|could not resolve|git exited|external command 'git' exited|cloning|unknown package|package directory not found|manifest|dependency|revision)").is_match(text){"dependencies"}
 else if errors>0{"lean"}else{"other"};
    (reason, errors)
}
pub fn build_error_lines(text: &str, src: &Path) -> V {
    let mut text = re!(r"\x1b\[[0-?]*[ -/]*[@-~]")
        .replace_all(text, "")
        .into_owned();
    for root in [std::path::absolute(src), src.canonicalize()]
        .into_iter()
        .flatten()
    {
        text = text.replace(&format!("{}/", root.display()), "")
    }
    let lines: Vec<_> = text.lines().collect();
    let mut errors = vec![];
    for (i, line) in lines.iter().enumerate() {
        if !re!(r"(?i)\berror:|^fatal: unable to read tree \((?:[a-f0-9]{40}|[a-f0-9]{64})\)")
            .is_match(line)
        {
            continue;
        }
        let mut line = (*line).to_owned();
        if let Some(next) = lines.get(i + 1).filter(|t| t.trim().starts_with("file:")) {
            line.push(' ');
            line.push_str(next.trim())
        }
        let line = printable_line(line.trim());
        if !line.is_empty() && !errors.contains(&line) {
            errors.push(line)
        }
        if errors.len() == 6 {
            break;
        }
    }
    json!(errors)
}
pub fn mathlib_rev(manifest: &Path) -> Option<String> {
    let data = read_json(manifest).ok()?;
    let pkg = arr(&data["packages"])
        .iter()
        .find(|p| s(&p["name"]).eq_ignore_ascii_case("mathlib"))?;
    let rev = s(&pkg["rev"]);
    re!(r"^(?:[a-f0-9]{7,40}|[a-f0-9]{64})$")
        .is_match(rev)
        .then(|| rev.into())
}
fn documents(src: &Path, r: &mut V) {
    let mut assumptions = vec![];
    let mut axioms = vec![];
    let mut reports = vec![];
    for e in WalkDir::new(src)
        .min_depth(1)
        .into_iter()
        .filter_entry(|e| {
            let n = e.file_name().to_string_lossy();
            !e.file_type().is_dir()
                || (!n.starts_with('.')
                    && !matches!(&*n, "build" | "node_modules")
                    && current(&format!("{n}/x")))
        })
        .filter_map(Result::ok)
    {
        let name = e.file_name().to_string_lossy();
        let path = e
            .path()
            .strip_prefix(src)
            .unwrap()
            .to_string_lossy()
            .into_owned();
        if e.file_type().is_dir() {
            if e.depth()<=2&&re!(r"(?i)^(verifications?|verification[-_]reports?|comparator([-_ ]?(reports?|receipts?|results?))?|audit|reports?)$").is_match(&name){reports.push(path)}
            continue;
        }
        if e.depth() <= 3
            && re!(r"(?i)^(verification|comparator[-_]?report|audit[-_]?report)\.(md|pdf|txt)$")
                .is_match(&name)
        {
            reports.push(path.clone())
        }
        if axiom_file(&name){axioms.push(path)}
 else if re!(r"(?i)^(assumptions?|external[_-]?inputs?|hypotheses)(\.(md|json|txt|lean|toml|ya?ml))?$").is_match(&name){assumptions.push(path)}
    }
    for (name, mut files, limit) in [
        ("assumptions", assumptions, 5),
        ("axiom_files", axioms, 5),
        ("reports", reports, 3),
    ] {
        files.sort_by(|a, b| (a.matches('/').count(), a).cmp(&(b.matches('/').count(), b)));
        files.truncate(limit);
        r[name] = json!(files);
    }
}
pub(super) fn read_toml(path: &Path) -> V {
    fs::read_to_string(path)
        .ok()
        .and_then(|t| toml::from_str::<toml::Value>(&t).ok())
        .and_then(|v| serde_json::to_value(v).ok())
        .unwrap_or_else(|| json!({}))
}
fn lake_configuration(proj: &Path, log: &Path) -> Result<V> {
    if !proj.join("lakefile.lean").is_file() {
        return Ok(read_toml(&proj.join("lakefile.toml")));
    }
    let temp = tempfile::tempdir()?;
    let file = temp.path().join("lakefile.toml");
    if sh(
        &["lake", "translate-config", "toml", &file.to_string_lossy()],
        proj,
        seconds(90),
        log,
    )? == Some(0)
    {
        return Ok(read_toml(&file));
    }
    let text = read_log(&proj.join("lakefile.lean"), 0)?;
    let libs: Vec<_> = re!(r"(?m)^\s*lean_lib\s+([A-Za-z_][A-Za-z0-9_'.]*)")
        .captures_iter(&text)
        .map(|c| json!({"name":c[1]}))
        .collect();
    Ok(json!({"lean_lib":libs}))
}
fn libraries(config: &V) -> Vec<&str> {
    let mut seen = HashSet::new();
    arr(&config["lean_lib"])
        .iter()
        .map(|x| s(&x["name"]))
        .filter(|n| MODULE_RE.is_match(n) && seen.insert(*n))
        .collect()
}
fn source_dirs(src: &Path, proj: &Path, config: &V) -> Result<Vec<PathBuf>> {
    let base = proj.join(config["srcDir"].as_str().unwrap_or("."));
    let src = src.canonicalize()?;
    let proj = proj.canonicalize()?;
    let candidates = arr(&config["lean_lib"])
        .iter()
        .chain(arr(&config["lean_exe"]))
        .filter_map(|t| t["srcDir"].as_str())
        .map(|p| base.join(p));
    Ok(std::iter::once(base.clone())
        .chain(candidates)
        .filter_map(|p| p.canonicalize().ok())
        .filter(|p| p.is_dir() && p.starts_with(&src) && p != &proj)
        .collect())
}
/// Resolve even nonexistent output paths component by component before clearing
/// generated files. Reject dangling symlinks and checkout escapes.
fn resolve(path: &Path) -> Option<PathBuf> {
    let mut p = PathBuf::new();
    for part in std::path::absolute(path).ok()?.components() {
        match part {
            std::path::Component::CurDir => (),
            std::path::Component::ParentDir => {
                p.pop();
            }
            _ => {
                p.push(part);
                if p.is_symlink() {
                    p = p.canonicalize().ok()?
                }
            }
        }
    }
    Some(p)
}
pub fn lake_output(src: &Path, proj: &Path, config: &V) -> Option<PathBuf> {
    let root = src.canonicalize().ok()?;
    let build = proj.join(config["buildDir"].as_str().unwrap_or(".lake/build"));
    let lib = build.join(config["leanLibDir"].as_str().unwrap_or("lib"));
    if build.is_symlink()
        || lib.is_symlink()
        || !resolve(&lib)?.starts_with(&root)
        || !resolve(&build)?.starts_with(&root)
    {
        return None;
    }
    if build.ends_with(".lake/build")
        && resolve(&build)? != root
        && resolve(&build)? != proj.canonicalize().ok()?
    {
        if build.exists() {
            fs::remove_dir_all(&build).ok()?;
        }
    } else if lib.is_dir() {
        for e in WalkDir::new(&lib) {
            let e = e.ok()?;
            if e.file_type().is_file()
                && matches!(
                    e.path().extension().and_then(|x| x.to_str()),
                    Some("olean" | "ilean" | "trace")
                )
            {
                fs::remove_file(e.path()).ok()?;
            }
        }
    }
    Some(lib)
}
pub fn reviewed_setup(repo: &str, sha: &str, path: &str) -> (Vec<String>, bool) {
    let entry = documented_project(repo, sha);
    if entry["build_note"]["path"] != path {
        return (vec![], false);
    }
    let setup = match s(&entry["setup"]) {
        "fetch_deps" => vec!["bash", "scripts/fetch_deps.sh"],
        "fetch_vitali" => vec!["python3", "fetch_vitali.py"],
        "prepare_companion" => vec!["python3", "../../prepare_dependencies.py"],
        "prepare_arrow_wilf" => vec!["bash", "scripts/prepare-arrow-wilf.sh"],
        "prepare_boolean" => vec!["python3", "scripts/prepare_dependencies.py"],
        "lake_update" => vec!["lake", "update"],
        _ => vec![],
    };
    let mut setup: Vec<String> = setup.into_iter().map(str::to_owned).collect();
    if entry["setup"] == "prepare_arrow_wilf" {
        setup[1] = std::path::absolute(&setup[1])
            .unwrap()
            .to_string_lossy()
            .into_owned();
    }
    (setup, entry["serial_build"] == true)
}
fn recover_mathlib_tree(proj: &Path, rev: &str, log: &Path) -> Result<bool> {
    let repo = proj.join(".lake/packages/mathlib");
    if !COMMIT_RE.is_match(rev)
        || !repo.join(".git").is_dir()
        || !repo.canonicalize()?.starts_with(proj.canonicalize()?)
    {
        return Ok(false);
    }
    let tail = read_log(log, log.metadata()?.len().saturating_sub(8192))?;
    if !tail.contains(&format!("fatal: unable to read tree ({rev})")) {
        return Ok(false);
    }
    Ok(sh(
        &[
            "git",
            "fetch",
            "--no-tags",
            "--depth=1",
            "https://github.com/leanprover-community/mathlib4.git",
            rev,
        ],
        &repo,
        seconds(300),
        log,
    )? == Some(0))
}
fn prepare_siblings(src: &Path, owner: &str, pins: &V, log: &Path) -> Result<()> {
    let editions = read_json(&src.join("DEPENDENCIES.json"))?;
    let pins = pins.as_object().context("Invalid sibling pins")?;
    ensure!(
        editions.as_object().is_some_and(|e| e.len() == pins.len()),
        "Invalid sibling editions"
    );
    for (name, rev) in pins {
        let repo = format!("{owner}/{name}");
        let sha = s(rev);
        ensure!(
            valid_repo(&repo) && COMMIT_RE.is_match(sha),
            "Invalid sibling pin"
        );
        let sibling = src.with_file_name(name);
        fs::create_dir(&sibling)?;
        ensure!(
            sh(&["git", "init", "--quiet"], &sibling, seconds(30), log)? == Some(0),
            "Sibling git init failed"
        );
        ensure!(
            retry(
                &[
                    "git",
                    "fetch",
                    "--depth=1",
                    "--no-tags",
                    &format!("https://github.com/{repo}.git"),
                    sha
                ],
                &sibling,
                180,
                log,
                2
            )?,
            "Sibling fetch failed"
        );
        ensure!(
            sh(
                &["git", "checkout", "--detach", sha],
                &sibling,
                seconds(60),
                log
            )? == Some(0),
            "Sibling checkout failed"
        );
        let manifest = sibling.join("SHA256SUMS");
        ensure!(
            !manifest.is_symlink()
                && editions[name]["manifest_sha256"]
                    == hex::encode(Sha256::digest(fs::read(manifest)?)),
            "Sibling manifest mismatch"
        );
    }
    Ok(())
}
fn error(detail: impl Into<String>) -> Outcome {
    ("error", detail.into())
}
fn success(r: &V) -> Outcome {
    (
        if r["sorries"].as_u64().unwrap_or_default() > 0 || r["depends_on_sorry"] == true {
            "sorry"
        } else {
            "builds"
        },
        String::new(),
    )
}
pub(crate) fn finish(out: &Path, mut r: V, start: Instant, (status, detail): Outcome) -> Result<V> {
    r["status"] = json!(status);
    r["detail"] = json!(detail);
    r["seconds"] = json!(start.elapsed().as_secs());
    crate::replace(
        &out.join("result.json"),
        (crate::dump(&r, Some(1), true, false)? + "\n").as_bytes(),
    )?;
    println!(
        "{}: {status} {detail}",
        r["artifact_id"].as_str().unwrap_or(s(&r["repo"]))
    );
    Ok(r)
}
pub fn run(repo: &str, path: &str, out: &Path, minutes: u64, revision: Option<&str>) -> Result<V> {
    ensure!(
        valid_repo(repo) && valid_path(path),
        "Refusing an odd repository or path: {repo} {path}"
    );
    ensure!(
        revision.is_none_or(|sha| COMMIT_RE.is_match(sha)),
        "A pinned revision must be a full 40- or 64-character Git commit SHA."
    );
    fs::create_dir_all(out)?;
    let src = out.join("src");
    let log = out.join("build.log");
    if src.exists() {
        fs::remove_dir_all(&src)?;
    }
    let mut r = json!({"repo":repo,"path":path,"commit":null,"toolchain":null,"status":"error","sorries":0,"seconds":0,"detail":"","minutes":minutes,"assumptions":[],"checked_at":iso(now()),"source":if revision.is_some(){"pinned revision"}else{"default branch"},"requested_commit":revision});
    let start = Instant::now();
    if !retry(
        &[
            "git",
            "clone",
            "--depth",
            "1",
            "--quiet",
            &format!("https://github.com/{repo}.git"),
            &src.to_string_lossy(),
        ],
        Path::new("."),
        600,
        &log,
        3,
    )? {
        return finish(out, r, start, error("the repository could not be cloned"));
    }
    if let Some(sha) = revision {
        if !retry(
            &["git", "fetch", "--depth", "1", "origin", sha],
            &src,
            600,
            &log,
            3,
        )? {
            return finish(
                out,
                r,
                start,
                error("the pinned revision could not be fetched"),
            );
        }
        if sh(
            &["git", "checkout", "--detach", sha],
            &src,
            seconds(60),
            &log,
        )? != Some(0)
        {
            return finish(
                out,
                r,
                start,
                error("the pinned revision could not be checked out"),
            );
        }
    }
    let sha = capture(&["git", "rev-parse", "HEAD"], &src).unwrap_or_default();
    if !COMMIT_RE.is_match(&sha) {
        return finish(
            out,
            r,
            start,
            error("Could not identify the checked-out Git commit"),
        );
    }
    if revision.is_some_and(|rev| rev != sha) {
        return finish(
            out,
            r,
            start,
            error("the pinned revision did not match the checked-out commit"),
        );
    }
    r["commit"] = json!(sha);
    let entry = documented_project(repo, &sha);
    if entry["recursive_submodules"] == true {
        let cmd = [
            "git",
            "-c",
            "protocol.allow=never",
            "-c",
            "protocol.https.allow=always",
            "submodule",
            "update",
            "--init",
            "--recursive",
            "--checkout",
            "--depth=1",
        ];
        if !retry(&cmd, &src, 600, &log, 2)? {
            return finish(
                out,
                r,
                start,
                error("The pinned Git submodules could not be fetched"),
            );
        }
        r["recursive_submodules"] = json!(true);
    }
    let pins = &entry["sibling_commits"];
    let outcome = if pins.as_object().is_some_and(|p| !p.is_empty())
        && entry["build_note"]["path"] == path
    {
        let temp = tempfile::tempdir_in(out)?;
        let checkout = temp.path().join("src");
        fs::rename(&src, &checkout)?;
        let built =
            if prepare_siblings(&checkout, repo.split('/').next().unwrap(), pins, &log).is_ok() {
                r["sibling_commits"] = pins.clone();
                build_project(&checkout, path, &mut r, &log, minutes)
            } else {
                Ok(error(
                    "Could not reproduce the sibling editions in DEPENDENCIES.json",
                ))
            };
        fs::rename(checkout, &src)?;
        built?
    } else {
        build_project(&src, path, &mut r, &log, minutes)?
    };
    finish(out, r, start, outcome)
}
pub(crate) fn build_project(
    src: &Path,
    path: &str,
    r: &mut V,
    log: &Path,
    minutes: u64,
) -> Result<Outcome> {
    fs::OpenOptions::new().create(true).append(true).open(log)?;
    documents(src, r);
    let proj = &src.join(path);
    let repo = s(&r["repo"]).to_owned();
    let sha = s(&r["commit"]).to_owned();
    if !resolve(proj).is_some_and(|p| src.canonicalize().is_ok_and(|root| p.starts_with(root))) {
        return Ok(error("The selected project directory escapes the checkout"));
    }
    let manifest = read_manifest(src, proj);
    r["paper_mappings"] = if let Some(papers) = manifest.get("papers") {
        clean_mappings(papers)
    } else {
        documented_mappings(&repo, &sha)
    };
    r["external_inputs"] = external_inputs(src, &manifest, &r["assumptions"]);
    if r["external_inputs"].is_null() {
        r["external_inputs"] = current_external_inputs(r);
    }
    let tc = proj.join("lean-toolchain");
    let dir = if path.is_empty() { "the root" } else { path };
    if !tc.is_file() {
        return Ok(error(format!("no lean-toolchain in {dir}")));
    }
    let toolchain = truncate(fs::read_to_string(&tc)?.trim(), 100);
    r["toolchain"] = json!(toolchain);
    let (files, lines) = code_size(proj, &[])?;
    r["lean_files"] = json!(files);
    r["lean_lines"] = json!(lines);
    let recipe = custom_build_recipe(&repo, &sha, path);
    let standalone = recipe.is_some_and(|v| v["standalone"] == true);
    if !standalone && !proj.join("lakefile.lean").is_file() && !proj.join("lakefile.toml").is_file()
    {
        r["reason"] = json!("setup");
        return Ok(("fails", format!("no lakefile in {dir}")));
    }
    if let Some(req) = custom_build_requirement(&repo, &sha, path) {
        r["custom_build_requirement"] = req.clone();
        return Ok(error(s(&req["description"])));
    }
    if files == 0 && (src.canonicalize()? == proj.canonicalize()? || code_size(src, &[])?.0 == 0) {
        return Ok(error("no Lean source files in the selected Lake project"));
    }
    if !retry(
        &["elan", "toolchain", "install", &toolchain],
        Path::new("."),
        1200,
        log,
        3,
    )? {
        return Ok(error("the Lean toolchain could not be installed"));
    }
    if standalone {
        return custom_verification(proj, r, recipe.unwrap(), log, minutes);
    }
    let (setup, serial) = reviewed_setup(&repo, &sha, path);
    if !setup.is_empty()
        && sh(
            &setup.iter().map(String::as_str).collect::<Vec<_>>(),
            proj,
            seconds(600),
            log,
        )? != Some(0)
    {
        r["reason"] = json!("dependencies");
        r["build_errors"] = build_error_lines(&read_log(log, 0)?, src);
        return Ok(error(format!(
            "The documented dependency setup did not complete: {}",
            setup.join(" ")
        )));
    }
    let config = lake_configuration(proj, log)?;
    let (files, lines) = code_size(proj, &source_dirs(src, proj, &config)?)?;
    r["lean_files"] = json!(files);
    r["lean_lines"] = json!(lines);
    if files == 0 {
        return Ok(error(
            "no Lean source files in the selected Lake project or its configured source directories",
        ));
    }
    let Some(lib) = lake_output(src, proj, &config) else {
        return Ok(error(
            "The project's build output could not be safely cleared inside the checkout",
        ));
    };
    let manifest = proj.join("lake-manifest.json");
    r["mathlib"] = json!(mathlib_rev(&manifest));
    if manifest.is_file() && fs::read_to_string(&manifest)?.contains("\"mathlib\"") {
        let cmd = ["lake", "exe", "cache", "get"];
        if sh(&cmd, proj, seconds(1800), log)?.is_some_and(|c| c != 0)
            && recover_mathlib_tree(proj, s(&r["mathlib"]), log)?
        {
            sh(&cmd, proj, seconds(1800), log)?;
        }
    }
    if let Some(recipe) = recipe {
        return custom_verification(proj, r, recipe, log, minutes);
    }
    let mark = log.metadata()?.len();
    let started = Instant::now();
    let mut build = |targets: &[&str]| -> Result<Option<i32>> {
        if !targets.is_empty() {
            r["build_targets"] = json!(targets)
        }
        let mut cmd = if serial {
            vec!["env", "LEAN_NUM_THREADS=1"]
        } else {
            vec![]
        };
        cmd.extend(["lake", "build"]);
        cmd.extend_from_slice(targets);
        sh(
            &cmd,
            proj,
            seconds(minutes.saturating_mul(60)).saturating_sub(started.elapsed()),
            log,
        )
    };
    let targets = documented_targets(&repo, &sha, path);
    let mut code = build(&strings(&targets).collect::<Vec<_>>())?;
    if arr(&targets).is_empty() && code == Some(0) && project_modules(proj, Some(&lib)).is_empty() {
        let targets = libraries(&config);
        if !targets.is_empty() {
            code = build(&targets)?;
        }
    }
    r["build_seconds"] = json!(started.elapsed().as_secs());
    let text = read_log(log, mark)?;
    warnings(proj, &text, r);
    let Some(code) = code else {
        return Ok((
            "timeout",
            format!("lake build ran for more than {minutes} minutes"),
        ));
    };
    if code != 0 {
        let (reason, errors) = failure_reason(&text);
        r["reason"] = json!(reason);
        r["lean_errors"] = json!(errors);
        r["build_errors"] = build_error_lines(&text, src);
        return Ok(("fails", format!("lake build exited with code {code}")));
    }
    let modules = project_modules(proj, Some(&lib));
    if modules.is_empty() {
        return Ok(error("lake build did not compile any project Lean modules"));
    }
    inspect_project(proj, r, log, &modules, None, false)?;
    if r["axiom_note"] == "no compiled modules were found" {
        return Ok(error(
            "The build finished but no compiled proof modules were available for inspection",
        ));
    }
    if r["theorems"] == 0 {
        return Ok(error(NO_THEOREMS));
    }
    Ok(success(r))
}

fn custom_verification(
    proj: &Path,
    r: &mut V,
    recipe: &V,
    log: &Path,
    minutes: u64,
) -> Result<Outcome> {
    let started = Instant::now();
    let mut verified: Vec<String> = vec![];
    r["custom_build"] = custom_build_summary(recipe, "incomplete", &json!([]));
    let root = proj.join(s(&recipe["output_root"]));
    let base = proj.canonicalize()?;
    if root.is_symlink() || !resolve(&root).is_some_and(|p| p != base && p.starts_with(&base)) {
        return Ok(error("The custom build output directory is not usable"));
    }
    if root.exists() && fs::remove_dir_all(&root).is_err() {
        return Ok(error(
            "The previous custom build output could not be cleared",
        ));
    }
    let step = |cmd: &[&str]| {
        sh(
            cmd,
            proj,
            seconds(minutes.saturating_mul(60)).saturating_sub(started.elapsed()),
            log,
        )
    };
    macro_rules! done {
        ($outcome:expr,$status:expr,$detail:expr) => {{
            r["custom_build"] = custom_build_summary(recipe, $outcome, &json!(verified));
            r["build_seconds"] = json!(started.elapsed().as_secs());
            if $outcome != "passed" {
                r["build_errors"] = build_error_lines(&read_log(log, 0)?, proj);
            }
            return Ok(($status, $detail.into()));
        }};
        ($detail:expr) => {
            done!("incomplete", "error", $detail)
        };
    }
    for command in arr(&recipe["commands"]) {
        let mut cmd = strings(command).collect::<Vec<_>>();
        let exe;
        if let Some(pos) = cmd
            .iter()
            .position(|a| *a == "@paperlane/keep-build-objects.py")
        {
            exe = std::env::current_exe()?.to_string_lossy().into_owned();
            cmd.splice(..=pos, [&exe, "keep-build-objects"]);
        }
        match step(&cmd)? {
            None => done!(
                "incomplete",
                "timeout",
                "The documented custom verification ran out of time"
            ),
            Some(0) => (),
            _ => done!(
                "failed",
                "error",
                "The documented custom build command did not complete successfully"
            ),
        }
    }
    let standalone = recipe["standalone"] == true;
    if standalone || recipe["recompile_with_lake"] == true {
        if root.exists() || root.is_symlink() {
            done!("Module output directory was already populated")
        }
        fs::create_dir_all(&root)?;
        let root = root.canonicalize()?;
        let env = format!("LEAN_PATH={}", root.display());
        for module in strings(&recipe["modules"]) {
            let relative = module.replace('.', "/");
            let obj = root.join(format!("{relative}.olean"));
            fs::create_dir_all(obj.parent().unwrap())?;
            let mut cmd = if standalone {
                vec!["env", env.as_str()]
            } else {
                vec!["lake", "env"]
            };
            cmd.extend(["lean", "-j1"]);
            let source_root = s(&recipe["source_root"]);
            let source = if source_root.is_empty() {
                format!("{relative}.lean")
            } else {
                cmd.extend(["-R", source_root]);
                format!("{source_root}/{relative}.lean")
            };
            let obj = obj.to_string_lossy();
            cmd.extend(["-o", &obj, &source]);
            match step(&cmd)? {
                None => done!("incomplete", "timeout", "Module compilation timed out"),
                Some(0) => (),
                _ => done!("failed", "error", "Lean module compilation failed"),
            }
        }
    }
    let pattern = format!(
        "{}/{}",
        glob::Pattern::escape(&proj.to_string_lossy()),
        s(&recipe["objects"])
    );
    let outputs: Vec<_> = glob::glob(&pattern)?
        .flatten()
        .filter(|p| {
            p.is_dir()
                && !p.is_symlink()
                && p.canonicalize()
                    .ok()
                    .zip(root.canonicalize().ok())
                    .is_some_and(|(p, root)| root.starts_with(&base) && p.starts_with(root))
        })
        .collect();
    let [objects] = outputs.as_slice() else {
        done!("The custom build did not produce the expected object directory")
    };
    let objects = objects.canonicalize()?;
    for module in strings(&recipe["modules"]) {
        let path = objects.join(format!("{}.olean", module.replace('.', "/")));
        if !path.is_file()
            || path.is_symlink()
            || !path.canonicalize()?.starts_with(&objects)
            || path.metadata()?.len() == 0
        {
            done!("The custom build did not produce all expected compiled modules")
        }
    }
    let cmd: &[&str] = if standalone {
        &["lean", "--print-prefix"]
    } else {
        &["lake", "env", "printenv", "LEAN_PATH"]
    };
    let Some(env) = capture(cmd, proj).ok().filter(|x| !x.is_empty()) else {
        done!("The dependency environment for independent replay could not be read")
    };
    let mut lean_path = objects.to_string_lossy().into_owned();
    let checker = if standalone {
        let binary = Path::new(&env).join("bin/leanchecker");
        if !binary.is_file() {
            done!(REPLAY_UNAVAILABLE)
        }
        binary.to_string_lossy().into_owned()
    } else {
        lean_path.push(':');
        lean_path.push_str(&env);
        "leanchecker".into()
    };
    let mut replay = if standalone {
        vec![]
    } else {
        vec!["lake", "env"]
    };
    let env = format!("LEAN_PATH={lean_path}");
    replay.extend(["env", &env, &checker]);
    if recipe["fresh_replay"] == true {
        replay.push("--fresh")
    }
    for module in strings(&recipe["modules"]) {
        let offset = log.metadata()?.len();
        replay.push(module);
        match step(&replay)? {
            None => done!(
                "incomplete",
                "timeout",
                "The independent replay ran out of time"
            ),
            Some(0) => verified.push(module.into()),
            Some(code) => {
                let text = read_log(log, offset)?;
                if missing_replay_tool(&json!(text.lines().collect::<Vec<_>>())) {
                    done!(REPLAY_UNAVAILABLE)
                }
                let outcome = if code < 0 {
                    format!("signal {}", -code)
                } else {
                    format!("exit code {code}")
                };
                done!(
                    "failed",
                    "error",
                    format!("Independent replay of {module} stopped with {outcome}")
                )
            }
        }
        replay.pop();
    }
    inspect_project(proj, r, log, &verified, Some(&lean_path), standalone)?;
    warnings(proj, &read_log(log, 0)?, r);
    if recipe["scope"] == "partial" {
        done!(
            "passed",
            "error",
            "The documented short verification and independent replay passed. The full proof remains unverified."
        )
    }
    if r["axiom_note"] == "no compiled modules were found" {
        done!("No compiled proof modules were available for the axiom inspection")
    }
    if r["theorems"] == 0 {
        done!(NO_THEOREMS)
    }
    done!("passed", success(r).0, "")
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    /// The child inherits only test executables in PATH. No real remote,
    /// package manager, toolchain installer or upstream code is involved.
    #[test]
    fn offline_worker_contract() -> Result<()> {
        const CHILD: &str = "PAPERLANE_TEST_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let bin = tempfile::tempdir()?;
            for tool in ["git", "elan", "lake"] {
                let exe = bin.path().join(tool);
                fs::write(&exe, include_bytes!("worker-fixture.sh"))?;
                fs::set_permissions(&exe, fs::Permissions::from_mode(0o700))?;
            }
            let status = Command::new(std::env::current_exe()?)
                .args([
                    "--exact",
                    "leancheck::worker::tests::offline_worker_contract",
                    "--nocapture",
                ])
                .env("PATH", bin.path())
                .env(CHILD, bin.path())
                .status()?;
            ensure!(status.success(), "Worker fixture failed");
            return Ok(());
        }
        let bin = PathBuf::from(std::env::var_os(CHILD).unwrap());
        ensure!(
            std::env::var_os("PATH").as_deref() == Some(bin.as_os_str())
                && fs::read(bin.join("git"))? == include_bytes!("worker-fixture.sh"),
            "Worker fixture is not isolated"
        );
        let tmp = tempfile::tempdir()?;
        let out = tmp.path();
        let sha = "a".repeat(40);
        let r = run("fixture/fixture", "", out, 1, Some(&sha))?;
        assert_eq!(r["status"], "builds", "{r}");
        assert_eq!(r["build_targets"], json!(["Fixture"]));
        assert_eq!(r["theorems"], 1);
        assert_eq!(r["theorem_report"]["rows"][0]["name"], "proof");
        assert_eq!(
            r["checked_at"],
            read_json(&out.join("result.json"))?["checked_at"]
        );
        let log = out.join("build.log");
        let text = fs::read_to_string(&log)?;
        for command in [
            "git fetch --depth 1 origin",
            "git checkout --detach",
            "elan toolchain install test-lean",
            "lake build Fixture",
            "lake env lean .paperlane_axioms.lean",
        ] {
            assert!(text.contains(command), "{text}");
        }
        let src = out.join("src");
        let stage = |mode: &str, minutes: u64| -> Result<(Outcome, V)> {
            fs::write(&log, b"")?;
            fs::write(src.join("mode"), mode)?;
            let mut r = json!({"repo":"fixture/fixture","commit":sha});
            let result = build_project(&src, "", &mut r, &log, minutes)?;
            Ok((result, r))
        };
        assert_eq!(stage("timeout", 0)?.0.0, "timeout");
        assert_eq!(stage("gap", 1)?.0.0, "sorry");
        assert_eq!(stage("empty", 1)?.0.0, "error");
        let (failed, r) = stage("failure", 1)?;
        assert_eq!(failed.0, "fails");
        assert_eq!(r["lean_errors"], 1);
        let (old, r) = stage("old", 1)?;
        assert_eq!(old.0, "builds");
        assert!(s(&r["axiom_note"]).contains("lacks collectAxioms"));
        let recipe = json!({"scope":"full","commands":[["lake","fixture"]],"modules":["Fixture"],"objects":"objects","output_root":"objects","fresh_replay":true});
        for (mode, status, outcome) in [
            ("missing", "error", "incomplete"),
            ("no-checker", "error", "incomplete"),
            ("replay-error", "error", "failed"),
            ("pass", "builds", "passed"),
        ] {
            fs::write(&log, b"")?;
            fs::write(src.join("mode"), mode)?;
            let mut r = json!({});
            let check = custom_verification(&src, &mut r, &recipe, &log, 1)?;
            assert_eq!(check.0, status, "{mode} {r}");
            assert_eq!(r["custom_build"]["outcome"], outcome);
        }
        assert!(fs::read_to_string(&log)?.contains("leanchecker --fresh Fixture"));
        let pins = json!({"companion":sha});
        fs::write(
            src.join("DEPENDENCIES.json"),
            crate::pretty(
                &json!({"companion":{"manifest_sha256":hex::encode(Sha256::digest(b"edition"))}}),
            )?,
        )?;
        prepare_siblings(&src, "fixture", &pins, &log)?;
        let bad = json!({"other":sha});
        assert!(prepare_siblings(&src, "fixture", &bad, &log).is_err());
        Ok(())
    }
    #[test]
    #[ignore = "requires an installed Lean 4 toolchain with leanchecker"]
    fn standalone_replay_smoke() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let proj = tmp.path();
        let log = proj.join("build.log");
        let recipe = json!({"scope":"full","commands":[["lean","--version"]],"standalone":true,"modules":["Fixture"],"output_root":"objects","objects":"objects"});
        fs::write(
            proj.join("Fixture.lean"),
            "theorem fixture : True := by trivial\n",
        )?;
        let mut r = json!({});
        let outcome = custom_verification(proj, &mut r, &recipe, &log, 1)?;
        assert_eq!(outcome.0, "builds", "{r}\n{}", read_log(&log, 0)?);
        assert_eq!(r["custom_build"]["verified_modules"], json!(["Fixture"]));
        assert_eq!(r["depends_on_sorry"], false);
        Ok(())
    }
}
