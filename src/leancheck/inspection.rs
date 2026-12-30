//! Independent Lean inspection. Report only project-owned modules, with
//! explicitly identified challenge statements separated from solutions.
use super::*;
use std::io::{BufRead, Write};
use std::time::{Duration, Instant};

fn under(path: &Path, root: &Path) -> bool {
    path.canonicalize()
        .ok()
        .zip(root.canonicalize().ok())
        .is_some_and(|(p, r)| p.starts_with(r))
}
fn challenge_module(path: &Path) -> Option<(String, Vec<V>)> {
    let comp = read_json(&path.join("comparator.json")).ok()?;
    let module = s(&comp["challenge_module"]);
    if !re!(r"^[\w.]+$").is_match(module)
        || (!comp["theorem_names"].is_null() && !comp["theorem_names"].is_array())
    {
        return None;
    }
    Some((module.into(), arr(&comp["theorem_names"]).to_vec()))
}
struct Challenge {
    statement: String,
    module: String,
    solution: String,
    names: Vec<V>,
}
fn nested_challenges(root: &Path) -> Vec<Challenge> {
    let config = read_toml(&root.join("lakefile.toml"));
    let mut seen = HashSet::new();
    let mut out = vec![];
    for library in arr(&config["lean_lib"]) {
        let dir = s(&library["srcDir"]);
        if dir.is_empty() || Path::new(dir).is_absolute() || dir.split('/').any(|p| p == "..") {
            continue;
        }
        let src = root.join(dir);
        if !src.is_dir() || !under(&src, root) || !seen.insert(src.clone()) {
            continue;
        }
        for f in WalkDir::new(&src)
            .into_iter()
            .filter_map(Result::ok)
            .filter(|e| e.file_name() == "comparator.json")
        {
            let file = f.path();
            if !under(file, &src)
                || file
                    .strip_prefix(root)
                    .unwrap()
                    .iter()
                    .any(|p| p.to_string_lossy().starts_with('.'))
            {
                continue;
            }
            let Some((module, names)) = challenge_module(file.parent().unwrap()) else {
                continue;
            };
            let Ok(meta) = read_json(file) else { continue };
            let solution = s(&meta["solution_module"]);
            if names.is_empty()
                || !MODULE_RE.is_match(solution)
                || solution == module
                || !MODULE_RE.is_match(&module)
            {
                continue;
            }
            let statement = src.join(format!("{}.lean", module.replace('.', "/")));
            let proof = src.join(format!("{}.lean", solution.replace('.', "/")));
            if statement.parent() != file.parent()
                || !statement.is_file()
                || !proof.is_file()
                || !under(&statement, &src)
                || !under(&proof, &src)
            {
                continue;
            }
            out.push(Challenge {
                statement: statement
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                module,
                solution: solution.into(),
                names,
            });
        }
    }
    out
}
fn mapped_declarations(maps: &V, proj: &Path) -> Vec<String> {
    let mut names: Vec<_> = arr(maps)
        .iter()
        .flat_map(|m| arr(&m["results"]))
        .map(|r| s(&r["declaration"]).to_string())
        .collect();
    let mut challenges = challenge_module(proj).map(|x| x.1).unwrap_or_default();
    for ch in nested_challenges(proj) {
        challenges.extend(ch.names)
    }
    names.extend(
        challenges
            .iter()
            .take(MAX_ROWS)
            .filter_map(V::as_str)
            .filter(|n| !n.is_empty() && n.chars().count() <= 300 && printable(n))
            .map(str::to_string),
    );
    let mut seen = HashSet::new();
    names.retain(|n| seen.insert(n.clone()));
    names.truncate(MAX_ROWS);
    names
}
pub fn statement_files(proj: &Path) -> HashMap<String, usize> {
    let mut found: HashMap<_, _> = nested_challenges(proj)
        .into_iter()
        .map(|c| (c.statement, c.names.len()))
        .collect();
    if let Some((module, names)) = challenge_module(proj) {
        found.insert(format!("{}.lean", module.replace('.', "/")), names.len());
    }
    for e in WalkDir::new(proj)
        .into_iter()
        .filter_entry(|e| {
            e.depth() == 0
                || (!e.file_name().to_string_lossy().starts_with('.')
                    && !matches!(e.file_name().to_str(), Some("lake-packages" | "build")))
        })
        .filter_map(Result::ok)
    {
        let p = e.path();
        if p.extension().is_none_or(|x| x != "lean")
            || !matches!(
                p.file_stem()
                    .and_then(|x| x.to_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase()
                    .as_str(),
                "challenge"
                    | "statement"
                    | "statements"
                    | "challengestatement"
                    | "challengestatements"
            )
        {
            continue;
        }
        let key = p.strip_prefix(proj).unwrap().to_string_lossy().into_owned();
        if found.contains_key(&key) || !under(p, proj) {
            continue;
        }
        let Ok(bytes) = fs::read(p) else { continue };
        let text = String::from_utf8_lossy(&bytes);
        let statements: Vec<_> =
            re!(r"(?m)^\s*(?:@\[[^\]]*\]\s*)?(?:private\s+|protected\s+)?(?:theorem|lemma)\s")
                .split(&text)
                .skip(1)
                .collect();
        if !statements.is_empty()
            && statements.iter().all(|part| {
                part.matches(":=").count() == 1
                    && re!(r":=\s*(?:by\s+)?sorry\s*(?:--[^\n]*)?(?:\n\s*end(?:\s+[\w.]+)?\s*)*\z")
                        .is_match(part)
            })
        {
            found.insert(key, statements.len());
        }
    }
    found
}
pub fn challenge_sorries(proj: &Path, text: &str) -> usize {
    let mut counts = HashMap::new();
    for caps in
        re!(r"([^\s:]+\.lean):\d+:\d+: declaration uses ['\x60]sorry['\x60]").captures_iter(text)
    {
        *counts
            .entry(caps.get(1).unwrap().as_str().trim_start_matches("./"))
            .or_insert(0usize) += 1;
    }
    statement_files(proj)
        .iter()
        .map(|(p, n)| {
            counts
                .get(p.as_str())
                .copied()
                .filter(|c| c <= n)
                .unwrap_or(0)
        })
        .sum()
}
pub(super) fn warnings(proj: &Path, text: &str, r: &mut V) {
    let skipped = challenge_sorries(proj, text);
    r["challenge_sorries"] = json!(skipped);
    r["sorries"] = json!(
        re!(r"declaration uses ['\x60]sorry['\x60]")
            .find_iter(text)
            .count()
            .saturating_sub(skipped)
    );
}
pub fn project_modules(proj: &Path, lib_root: Option<&Path>) -> Vec<String> {
    let default = proj.join(".lake/build/lib");
    let root = lib_root.unwrap_or(&default);
    let mut mods = BTreeSet::new();
    for lib in [root.join("lean"), root.to_path_buf()] {
        for e in WalkDir::new(&lib).into_iter().filter_map(Result::ok) {
            let f = e.path();
            if !e.file_type().is_file() || f.extension().is_none_or(|x| x != "olean") {
                continue;
            }
            let name = f
                .strip_prefix(&lib)
                .unwrap()
                .with_extension("")
                .to_string_lossy()
                .replace('/', ".");
            if MODULE_RE.is_match(&name) {
                mods.insert(name);
            }
        }
        if !mods.is_empty() {
            break;
        }
    }
    mods.into_iter().collect()
}
pub fn code_size(proj: &Path, extras: &[PathBuf]) -> Result<(usize, usize)> {
    let mut seen = HashSet::new();
    let mut lines = 0;
    for dir in std::iter::once(proj).chain(extras.iter().map(|p| p.as_path())) {
        for entry in WalkDir::new(dir)
            .into_iter()
            .filter_entry(|e| !matches!(e.file_name().to_str(), Some(".lake" | "lake-packages")))
        {
            let entry = entry?;
            let f = entry.path();
            if !entry.file_type().is_file()
                || f.extension().is_none_or(|ext| ext != "lean")
                || matches!(
                    entry.file_name().to_str(),
                    Some(".paperlane_axioms.lean" | "lakefile.lean")
                )
                || !seen.insert(f.canonicalize()?)
            {
                continue;
            }
            let mut file = std::io::BufReader::new(fs::File::open(f)?);
            let mut buf = vec![];
            while file.read_until(b'\n', &mut buf)? > 0 {
                lines += 1;
                buf.clear()
            }
        }
    }
    Ok((seen.len(), lines))
}
pub fn axiom_script(modules: &[String], preferred: &[String], summary_only: bool) -> String {
    let imports = modules
        .iter()
        .map(|m| format!("import {m}"))
        .collect::<Vec<_>>()
        .join("\n");
    let mods = if modules.len() > 128 {
        format!(
            "({}.splitOn \" \").map String.toName",
            json!(modules.join(" "))
        )
    } else {
        format!(
            "([{}] : List Name)",
            modules
                .iter()
                .map(|m| format!("\x60{m}"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    let mut script = include_str!("summary.lean.tpl")
        .replace("@IMPORTS@", &imports)
        .replace("@MODULES@", &mods);
    if !summary_only {
        let names = preferred
            .iter()
            .map(|n| json!(n).to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let selection = if preferred.is_empty() {
            "alphabetical"
        } else {
            "author-prioritised"
        };
        script.push_str(
            &include_str!("rows.lean.tpl")
                .replace("@LIMIT@", &MAX_ROWS.to_string())
                .replace("@SELECTION@", selection)
                .replace("@NAMES@", &names),
        );
    }
    script
}
pub fn parse_axioms(text: &str) -> Option<(u64, Vec<String>)> {
    let n = re!(r"PAPERLANE_THEOREMS (\d+)").captures(text)?[1]
        .parse()
        .ok()?;
    let names = re!(r"PAPERLANE_AXIOM (\S+)")
        .captures_iter(text)
        .map(|c| c[1].to_owned())
        .filter(|n| {
            AXIOM_NAME_RE.is_match(n) && n != "sorryAx" && !STANDARD_AXIOMS.contains(&n.as_str())
        })
        .collect::<BTreeSet<_>>()
        .into_iter()
        .take(MAX_AXIOMS)
        .collect();
    Some((n, names))
}
pub fn parse_declarations(text: &str) -> V {
    let Some(cap) = re!(r"PAPERLANE_DECLS (\d+) (\d+) (\d+) (\d+)")
        .captures_iter(text)
        .last()
    else {
        return V::Null;
    };
    let mut decl = json!({});
    for (i, key) in DECL_KINDS.iter().enumerate() {
        let Ok(n) = cap[i + 1].parse::<u64>() else {
            return V::Null;
        };
        decl[*key] = json!(n);
    }
    decl
}
pub fn parse_theorem_report(text: &str) -> V {
    let Some(n) = text.lines().find_map(|l| {
        l.strip_prefix("PAPERLANE_THEOREM_TOTAL ")?
            .parse::<u64>()
            .ok()
    }) else {
        return V::Null;
    };
    let rows: Vec<V> = text
        .lines()
        .filter_map(|l| serde_json::from_str(l.strip_prefix("PAPERLANE_THEOREM_ROW ")?).ok())
        .collect();
    let modules = text
        .lines()
        .find_map(|l| l.strip_prefix("PAPERLANE_MODULES "))
        .unwrap_or("")
        .split_whitespace()
        .collect::<Vec<_>>();
    clean_theorem_report(
        &json!({"total":n,"rows":rows,"separate_modules":modules,"selection":if text.contains("PAPERLANE_THEOREM_SELECTION author-prioritised"){"author-prioritised"}else{"alphabetical"},"complete":text.contains("PAPERLANE_THEOREM_DONE")}),
    )
}
pub fn combine_module_checks(parts: &[(String, String)], preferred: &[String]) -> Option<String> {
    let mut counts = [0u64; 4];
    let mut inspected = 0u64;
    let mut rows = vec![];
    let mut axioms = BTreeSet::new();
    for (module, text) in parts {
        inspected = inspected.checked_add(parse_axioms(text)?.0)?;
        let decl = parse_declarations(text);
        let report = parse_theorem_report(text);
        if report.is_null() || decl["theorems"] != report["total"] {
            return None;
        }
        for (i, k) in DECL_KINDS.iter().enumerate() {
            counts[i] = counts[i].checked_add(decl[*k].as_u64()?)?;
        }
        for c in re!(r"(?m)^PAPERLANE_AXIOM (\S+)$").captures_iter(text) {
            axioms.insert(c[1].to_string());
        }
        for mut row in arr(&report["rows"]).iter().cloned() {
            row["module"] = json!(module);
            rows.push(row);
        }
    }
    rows.sort_by(|a, b| {
        let order = |r: &V| !preferred.iter().any(|p| p == s(&r["name"]));
        (order(a), s(&a["name"]), s(&a["module"])).cmp(&(order(b), s(&b["name"]), s(&b["module"])))
    });
    let names = parts
        .iter()
        .map(|p| p.0.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    let mut text = format!(
        "PAPERLANE_THEOREMS {inspected}\nPAPERLANE_DECLS {} {} {} {}\nPAPERLANE_MODULES {names}\nPAPERLANE_THEOREM_TOTAL {}\n",
        counts[0], counts[1], counts[2], counts[3], counts[0]
    );
    if !preferred.is_empty() {
        text.push_str("PAPERLANE_THEOREM_SELECTION author-prioritised\n")
    }
    for name in axioms {
        text.push_str(&format!("PAPERLANE_AXIOM {name}\n"));
    }
    for row in rows.iter().take(MAX_ROWS) {
        text.push_str(&format!("PAPERLANE_THEOREM_ROW {row}\n"));
    }
    text.push_str("PAPERLANE_THEOREM_DONE\n");
    Some(text)
}
fn inspect_modules(
    proj: &Path,
    log: &Path,
    modules: &[String],
    preferred: &[String],
    lean_path: Option<&str>,
    standalone: bool,
) -> Result<(String, String)> {
    let mut skip: HashSet<_> = statement_files(proj)
        .keys()
        .map(|p| p.trim_end_matches(".lean").replace('/', "."))
        .collect();
    for ch in nested_challenges(proj) {
        skip.remove(&ch.statement.trim_end_matches(".lean").replace('/', "."));
        if modules.contains(&ch.solution) {
            skip.insert(ch.module);
        }
    }
    let mods: Vec<_> = modules
        .iter()
        .filter(|m| !skip.contains(*m))
        .cloned()
        .collect();
    let empty = |note: &str| Ok((String::new(), note.into()));
    if mods.is_empty() {
        return empty("no compiled modules were found");
    }
    if mods.len() > MAX_MODULES {
        return empty(&format!(
            "Inspection skipped. {} modules exceed the limit of {MAX_MODULES}.",
            mods.len()
        ));
    }
    let script = proj.join(".paperlane_axioms.lean");
    ensure!(!script.is_symlink(), "Refusing symlinked inspection script");
    let out = log.with_file_name("axioms.log");
    let mut cmd = vec![];
    if !standalone {
        cmd.extend(["lake", "env"])
    }
    let env = format!("LEAN_PATH={}", lean_path.unwrap_or_default());
    if lean_path.is_some() {
        cmd.extend(["env", &env])
    }
    cmd.extend(["lean", ".paperlane_axioms.lean"]);
    let start = Instant::now();
    let inspect = |group: &[String], summary: bool| -> Result<(Option<i32>, String)> {
        crate::replace(&script, axiom_script(group, preferred, summary).as_bytes())?;
        crate::replace(&out, b"")?;
        let remaining = Duration::from_secs(1200).saturating_sub(start.elapsed());
        let code = sh(&cmd, proj, remaining, &out)?;
        let text = read_log(&out, 0)?;
        fs::OpenOptions::new()
            .append(true)
            .open(log)?
            .write_all(text.as_bytes())?;
        Ok((code, text))
    };
    let (code, text) = inspect(&mods, false)?;
    if code.is_some_and(|c| c != 0) && text.contains("unknown identifier 'collectAxioms'") {
        let (status, t) = inspect(&mods, true)?;
        if status == Some(0) && parse_axioms(&t).is_some() {
            return Ok((
                t,
                "Project totals only. This Lean version lacks collectAxioms.".into(),
            ));
        }
        return empty("the project totals check could not finish");
    }
    if parse_axioms(&text).is_some()
        && (code == Some(0) || (code.is_none() && text.contains("PAPERLANE_THEOREM_TOTAL ")))
    {
        return Ok((text, String::new()));
    }
    if code.is_none() {
        return empty("the axiom check ran for more than 20 minutes");
    }
    if !(2..=32).contains(&mods.len()) {
        return empty("the axiom check could not run");
    }
    let mut parts = vec![];
    for module in mods {
        let (code, text) = inspect(std::slice::from_ref(&module), false)?;
        if code != Some(0) || !text.contains("PAPERLANE_THEOREM_DONE") {
            return empty("the separate module checks did not all finish");
        }
        parts.push((module, text));
    }
    match combine_module_checks(&parts, preferred) {
        Some(merged) => Ok((
            merged,
            format!("Inspected {} modules separately", parts.len()),
        )),
        None => empty("the separate module summaries were incomplete"),
    }
}
pub(super) fn inspect_project(
    proj: &Path,
    r: &mut V,
    log: &Path,
    modules: &[String],
    lean_path: Option<&str>,
    standalone: bool,
) -> Result<()> {
    let preferred = mapped_declarations(&r["paper_mappings"], proj);
    let (text, note) = inspect_modules(proj, log, modules, &preferred, lean_path, standalone)?;
    crate::replace(&log.with_file_name("axioms.log"), text.as_bytes())?;
    let summary = parse_axioms(&text);
    r["theorems"] = json!(summary.as_ref().map(|x| x.0));
    r["axioms"] = json!(summary.map(|x| x.1));
    r["axiom_note"] = json!(note);
    r["declarations"] = parse_declarations(&text);
    r["theorem_report"] = parse_theorem_report(&text);
    r["depends_on_sorry"] = if text.lines().any(|l| l == "PAPERLANE_AXIOM sorryAx") {
        json!(true)
    } else if text.contains("PAPERLANE_THEOREM_TOTAL ") {
        json!(false)
    } else {
        V::Null
    };
    Ok(())
}
