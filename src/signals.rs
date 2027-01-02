//! Extract observable paper signals and inspect linked public repository trees.
use crate::USER_AGENT;
use anyhow::{Result, ensure};
use regex::Regex;
use serde_json::{Map, Value, json};
use std::{path::Path, sync::LazyLock, time::Duration};
type Object = Map<String, Value>;

pub const CODE_HOSTS: &[&str] = &[
    "bitbucket.org",
    "codeberg.org",
    "git.sr.ht",
    "github.com",
    "gitlab.com",
    "huggingface.co",
];
pub const LEAN_FILES: &[&str] = &["lakefile.lean", "lakefile.toml", "lean-toolchain"];
pub const SHARED_LEAN_REPOS: &[&str] = &[
    "cslib-community/cslib-frontier",
    "google-deepmind/formal-conjectures",
    "google-deepmind/formal-papers",
    "leanprover-community/aesop",
    "leanprover-community/batteries",
    "leanprover-community/mathlib",
    "leanprover-community/mathlib4",
    "leanprover/cslib",
    "leanprover/elan",
    "leanprover/lean",
    "leanprover/lean4",
    "leanprover/std4",
    "palomarregistry/palomarsubmission",
];
pub const GITHUB_NOT_USERS: &[&str] = &[
    "about",
    "features",
    "marketplace",
    "orgs",
    "search",
    "settings",
    "sponsors",
    "topics",
];
// Reviewed corrections apply across versions but stay scoped to one source.
const UNRELATED_REPOS: &[(&str, &str, &str)] = &[
    (
        "arxiv",
        "2612.22450",
        "rkielgpt-creator/modular-frege-lean-formalization",
    ),
    // The sunflower project explicitly excludes the cited orthogoval theorem.
    ("arxiv", "2210.11961", "sproutseeds/sunflower-lean"),
    // Both READMEs cite the bounded-torsion result as prior work.
    ("arxiv", "2404.02244", "fwb1997/charp-sumproduct-fourier"),
    ("arxiv", "2404.02244", "cozuya/coldharvest-lean-proofs"),
    // The flow proof borrows a discrete-time argument for a different result.
    ("arxiv", "2407.00314", "giorgiomb/lly-flow-lean"),
    // The frame experiments compare their result to Faulhuber and Petersen.
    (
        "arxiv",
        "2609.02610",
        "josiahpark/set-of-frames-experiments",
    ),
    // The Chern-band README credits earlier work by Rupflin and Woodward.
    ("arxiv", "2603.25361", "canerganis/chern-band-ideality"),
    // The modular addition proof cites a special case of a splitting theorem.
    ("arxiv", "2103.15633", "ae-hackathons/mais-o62-width"),
    // The rainbow sunflower proof answers conjectures from the earlier paper.
    ("arxiv", "1908.08483", "edisonymy/rainbow-sunflowers-lean"),
    // The squares proof specializes a strategy from Section 3.2.
    (
        "arxiv",
        "2104.14766",
        "palomararchive/haoruilee--jsp-000699-lean--5951898ebdf1",
    ),
    // The new result addresses a restricted case of the earlier entropy conjecture.
    (
        "arxiv",
        "2008.01138",
        "shrishpremkrishna/entropy-log-concave-sums",
    ),
    // The frame energy project lists these papers under prior work.
    (
        "arxiv",
        "1902.09443",
        "shrishpremkrishna/frame-energy-transition",
    ),
    (
        "arxiv",
        "1901.06096",
        "shrishpremkrishna/frame-energy-transition",
    ),
    (
        "arxiv",
        "1907.10861",
        "shrishpremkrishna/frame-energy-transition",
    ),
    (
        "arxiv",
        "1904.11159",
        "shrishpremkrishna/frame-energy-transition",
    ),
    (
        "arxiv",
        "1101.0140",
        "shrishpremkrishna/frame-energy-transition",
    ),
    // The project answers Question 8.17 in the cited paper.
    ("arxiv", "2609.39952", "sourabhsoni0104/4321"),
    // A later counterexample addresses the equal-length question.
    ("arxiv", "1611.06724", "sourabhsoni0104/equal-length-gamma"),
    // A later proof answers Conjecture 8.1.
    (
        "arxiv",
        "1509.06077",
        "sourabhsoni0104/semigroup-partition-density",
    ),
    // The feedback code credits a prior bound and an earlier recursion.
    ("arxiv", "2607.29681", "voidsolana/c11-shannon-capacity"),
    ("arxiv", "2607.27869", "voidsolana/c11-shannon-capacity"),
    // Method citation only, confirmed by the maintainer in issue #2.
    ("arxiv", "2609.22077", "alejandrozarco/thomson-n7-log"),
    // Earlier Hexagon metadata included the registry checker or the problem
    // library alongside the authors' actual proof repositories.
    ("hexagon", "2612.05828", "palomarregistry/palomarsubmission"),
    ("hexagon", "2612.05448", "palomarregistry/palomarsubmission"),
    (
        "hexagon",
        "2612.05375",
        "google-deepmind/formal-conjectures",
    ),
    (
        "hexagon",
        "2612.05374",
        "google-deepmind/formal-conjectures",
    ),
    // The singular SQG repository refers readers to Silvestre for a different endpoint.
    ("hexagon", "2612.02082", "x-jn/gsqg-singular"),
    ("arxiv", "2412.00937", "alejandrozarco/kissing-number-5"),
    ("arxiv", "2404.18794", "alejandrozarco/kissing-number-5"),
];
pub fn unrelated(paper: &Value, repo: &str, source: &str) -> bool {
    UNRELATED_REPOS.contains(&(
        paper["source"].as_str().unwrap_or(source),
        paper["id"].as_str().unwrap_or_default(),
        repo.to_ascii_lowercase().as_str(),
    ))
}
static LINKS: LazyLock<fancy_regex::Regex> = LazyLock::new(|| {
    fancy_regex::Regex::new(r#"(?i)https?://[^\s<>\"'{}|\\^`]+|(?<![\w/.@-])(?:www\.)?(?:github\.com|gitlab\.com|codeberg\.org|bitbucket\.org)/[^\s<>\"'{}|\\^`]+"#).unwrap()
});
pub static LEAN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\bLean[ ~]?4\b|\b[Mm]athlib(?:4)?\b|\b(?:in|using|with|into) Lean\b|\bLean (?:proof|formali[sz]ation|theorem prover|code|project|library|formaliz|formalis)").unwrap()
});
fn trim_url(mut url: &str) -> &str {
    url = url.trim_end_matches(['.', ',', ';', ':', '!', '?', '\'', '"']);
    for (open, close) in [('(', ')'), ('[', ']'), ('{', '}')] {
        while url.ends_with(close) && url.matches(close).count() > url.matches(open).count() {
            url = url[..url.len() - 1].trim_end_matches(['.', ',', ';', ':', '!', '?']);
        }
    }
    url
}
pub fn find_links(text: &str) -> Vec<String> {
    let mut links = vec![];
    for m in LINKS
        .find_iter(&html_escape::decode_html_entities(text))
        .flatten()
    {
        let url = trim_url(m.as_str());
        let s = if url
            .get(..7)
            .is_some_and(|s| s.eq_ignore_ascii_case("http://"))
        {
            format!("https://{}", &url[7..])
        } else if url.get(..4).is_some_and(|s| s.eq_ignore_ascii_case("http")) {
            url.into()
        } else {
            format!("https://{url}")
        };
        if !links.contains(&s) {
            links.push(s)
        }
    }
    links
}
// Retain the original path to reject dot segments rather than normalize them.
fn parts(url: &str) -> (&str, &str) {
    let Some((_, rest)) = url.split_once("://") else {
        return ("", "");
    };
    let base = rest.split(['?', '#']).next().unwrap_or_default();
    base.split_once('/').unwrap_or((base, ""))
}
fn host(url: &str) -> String {
    let s = parts(url).0.to_ascii_lowercase();
    s.strip_prefix("www.").unwrap_or(&s).to_owned()
}
fn safe_component(part: &str) -> bool {
    !matches!(part, "" | "." | "..")
        && part
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
}
pub fn github_repo(url: &str) -> Option<String> {
    if host(url) != "github.com" {
        return None;
    }
    let mut p = parts(url).1.split('/').filter(|s| !s.is_empty());
    let owner = p.next()?;
    let repo = p.next()?;
    let repo = repo.strip_suffix(".git").unwrap_or(repo);
    (safe_component(owner)
        && safe_component(repo)
        && !GITHUB_NOT_USERS.contains(&owner.to_ascii_lowercase().as_str()))
    .then(|| format!("{owner}/{repo}"))
}
fn sha(s: &str) -> bool {
    crate::leancheck::COMMIT_RE.is_match(s)
}
fn decode(s: &str) -> String {
    percent_encoding::percent_decode_str(s)
        .decode_utf8_lossy()
        .into_owned()
}
pub fn github_link_details(url: &str) -> Value {
    resolve_link(url, |_| None)
}
pub fn resolve_link(url: &str, mut resolve: impl FnMut(&str) -> Option<String>) -> Value {
    if github_repo(url).is_none() {
        return json!({});
    }
    let p: Vec<_> = parts(url).1.trim_matches('/').split('/').collect();
    let mut d = json!({"discovery_url":url});
    if p.len() >= 5 && p[2..4] == ["releases", "tag"] {
        if let Some(s) = resolve(&decode(&p[4..].join("/"))).filter(|s| sha(s)) {
            d["linked_revision"] = s.into()
        } else {
            d["revision_unresolved"] = true.into()
        }
    } else if p.len() >= 4 && matches!(p[2], "tree" | "blob" | "commit") {
        let reference = decode(p[3]);
        let mut start = 4;
        let end = p.len() - usize::from(p[2] == "blob");
        if sha(&reference) {
            d["linked_revision"] = reference.into()
        } else if !matches!(reference.as_str(), "main" | "master" | "HEAD") {
            for stop in 4..=end.min(7) {
                if let Some(s) = resolve(&decode(&p[3..stop].join("/"))).filter(|s| sha(s)) {
                    d["linked_revision"] = s.into();
                    start = stop;
                    break;
                }
            }
            if d["linked_revision"].is_null() {
                d["revision_unresolved"] = true.into()
            }
        }
        if start < end && p[2] != "commit" && d["revision_unresolved"] != true {
            let path: Vec<_> = p[start..end].iter().map(|s| decode(s)).collect();
            if path.iter().all(|s| safe_component(s)) {
                d["project_hint"] = path.join("/").into()
            }
        }
    }
    d
}
pub fn shared(repo: &str) -> bool {
    SHARED_LEAN_REPOS.contains(&repo.to_ascii_lowercase().as_str())
}
pub fn preferred_repo_links(links: &Value) -> Object {
    let mut selected = Object::new();
    for link in links
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        let Some(repo) = github_repo(link).filter(|repo| !shared(repo)) else {
            continue;
        };
        let d = github_link_details(link);
        let score = if !d["linked_revision"].is_null() {
            3
        } else if d["revision_unresolved"] == true {
            2
        } else if !d["project_hint"].is_null() {
            1
        } else {
            0
        };
        let key = repo.to_ascii_lowercase();
        if selected
            .get(&key)
            .is_none_or(|v| v[0].as_i64().unwrap() < score)
        {
            selected.insert(key, json!([score, repo, link]));
        }
    }
    selected
        .values()
        .map(|v| (v[1].as_str().unwrap().to_owned(), v[2].clone()))
        .collect()
}
fn tree_result(repo: &str, tree: &Value) -> Result<Value> {
    ensure!(tree.is_object(), "bad GitHub tree");
    let mut hits: Vec<&str> = tree["tree"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| t["type"] == "blob")
        .filter_map(|t| t["path"].as_str())
        .filter(|p| {
            let mut components = p.split('/');
            LEAN_FILES.contains(&components.next_back().unwrap_or(""))
                && !components.any(|c| matches!(c, ".lake" | "node_modules" | "vendor" | ".git"))
        })
        .collect();
    hits.sort();
    let truncated = tree["truncated"] == true;
    let lean = if hits.is_empty() && truncated {
        Value::Null
    } else {
        (!hits.is_empty()).into()
    };
    let mut v = json!({"repo":repo,"status":"ok","lean":lean,"lean_paths":hits});
    if truncated || hits.len() > 200 {
        v["incomplete_tree"] = true.into()
    }
    Ok(v)
}
fn missing_repo(repo: &str, status: u16) -> Option<Value> {
    matches!(status, 404 | 409 | 451).then(|| {
        json!({
            "repo":repo,"status":"missing",
            "lean":if status==409{Some(false)}else{None},
            "lean_paths":[]
        })
    })
}
pub fn lean_check(
    repo: &str,
    cache: &mut Value,
    token: Option<&str>,
    revision: Option<&str>,
    hint: Option<&str>,
) -> Value {
    let key = revision.map_or_else(|| repo.to_owned(), |rev| format!("{repo}@{rev}"));
    if cache[&key].is_null() {
        let reference = revision.filter(|r| sha(r)).unwrap_or("HEAD");
        let url = format!("https://api.github.com/repos/{repo}/git/trees/{reference}?recursive=1");
        let result = (|| -> Result<Value> {
            let mut req = reqwest::blocking::Client::builder()
                .user_agent(USER_AGENT)
                .timeout(Duration::from_secs(60))
                .build()?
                .get(url)
                .header("Accept", "application/vnd.github+json");
            if let Some(t) = token {
                req = req.bearer_auth(t)
            }
            let resp = req.send()?;
            let code = resp.status().as_u16();
            if let Some(missing) = missing_repo(repo, code) {
                return Ok(missing);
            }
            tree_result(repo, &resp.error_for_status()?.json()?)
        })();
        cache[&key] = result.unwrap_or_else(|e| {
            eprintln!("GitHub check failed for {repo}: {e}");
            json!({"repo":repo,"status":"error","lean":null,"lean_paths":[]})
        });
    }
    let mut result = cache[&key].clone();
    if let Some(paths) = result["lean_paths"].as_array_mut() {
        if let Some(hint) = hint.filter(|h| !h.is_empty()) {
            paths.sort_by_key(|p| {
                let dir = p
                    .as_str()
                    .and_then(|s| s.rsplit_once('/'))
                    .map_or("", |x| x.0);
                !(dir == hint
                    || dir.starts_with(&format!("{hint}/"))
                    || (!dir.is_empty() && hint.starts_with(&format!("{dir}/"))))
            });
        }
        paths.truncate(200);
    }
    result
}
pub fn author_links() -> Result<Value> {
    let path = Path::new("data/author_links.json");
    if path.try_exists()? {
        Ok(serde_json::from_slice(&std::fs::read(path)?)?)
    } else {
        Ok(json!({}))
    }
}
pub fn compute(
    paper: &Value,
    cache: &mut Value,
    check: bool,
    token: Option<&str>,
    extra: Option<&Value>,
) -> Result<Value> {
    let text = ["abstract", "comments"]
        .iter()
        .filter_map(|k| paper[*k].as_str())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    let mut links = find_links(&text);
    let mut lean_formalization = false;
    for f in paper["formalizations"].as_array().into_iter().flatten() {
        if let Some(url) = f["url"].as_str().filter(|u| u.starts_with("https://"))
            && !links.iter().any(|s| s == url)
        {
            links.push(url.to_owned())
        }
        lean_formalization |= f["platform"]
            .as_str()
            .is_some_and(|s| s.to_lowercase().contains("lean"));
    }
    let id = paper["id"].as_str().unwrap_or("");
    let key = if paper["source"] == "hexagon" {
        format!("hexagon:{id}")
    } else {
        id.to_owned()
    };
    let fallback;
    let documented = if let Some(e) = extra {
        e
    } else {
        fallback = author_links()?;
        &fallback
    };
    let version = paper["version"].as_u64().unwrap_or(1);
    for k in [format!("{key}v{version}"), key] {
        for url in documented[k]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if !links.iter().any(|s| s == url) {
                links.push(url.into())
            }
        }
    }
    let (code, other): (Vec<_>, Vec<_>) = links
        .into_iter()
        .partition(|u| CODE_HOSTS.contains(&host(u).as_str()));
    let mut checks = vec![];
    if check {
        for (repo, link) in preferred_repo_links(&json!(code)) {
            let d = github_link_details(link.as_str().unwrap());
            let mut check = lean_check(
                &repo,
                cache,
                token,
                d["linked_revision"].as_str(),
                d["project_hint"].as_str(),
            );
            check
                .as_object_mut()
                .unwrap()
                .extend(d.as_object().unwrap().clone());
            check["discovery"] = "explicit paper link".into();
            checks.push(check);
        }
    }
    Ok(
        json!({"code_links":code,"other_links":other,"github":checks,"lean_repo":checks.iter().any(|c|c["lean"]==true),"mentions_lean":lean_formalization||LEAN_RE.is_match(&text)||LEAN_RE.is_match(paper["title"].as_str().unwrap_or("")),"new_version":version>1||paper["announce_type"].as_str().is_some_and(|s|s.starts_with("replace")),"journal_ref":paper["journal_ref"].as_str().is_some_and(|s|!s.is_empty())}),
    )
}
pub fn relevant_candidate(p: &Value) -> bool {
    let sig = &p["signals"];
    sig["lean_repo"] == true
        || sig["mentions_lean"] == true
        || [&sig["code_links"], &p["formalizations"]]
            .iter()
            .any(|v| v.as_array().is_some_and(|a| !a.is_empty()))
        || p["source_artifact"]
            .as_object()
            .is_some_and(|m| !m.is_empty())
}
pub fn compact_announcement(mut day: Value) -> Value {
    let papers = day["papers"].as_array().cloned().unwrap_or_default();
    if day["announcement_ids"].is_null() {
        day["announcement_ids"] = papers.iter().map(|p| p["id"].clone()).collect()
    }
    if day["announcement_refs"].is_null()
        && day["announcement_ids"].as_array().map(Vec::len) == Some(papers.len())
    {
        day["announcement_refs"] = papers
            .iter()
            .map(|p| {
                json!(format!(
                    "{}v{}",
                    p["id"].as_str().unwrap_or(""),
                    p["version"].as_u64().unwrap_or(1)
                ))
            })
            .collect();
    }
    day["papers"] = papers.into_iter().filter(relevant_candidate).collect();
    day
}
pub fn add_signals(day: &mut Value, check: bool) -> Result<()> {
    let extra = author_links()?;
    let token = std::env::var("GITHUB_TOKEN").ok();
    let mut cache = json!({});
    for p in day["papers"].as_array_mut().into_iter().flatten() {
        p["signals"] = compute(p, &mut cache, check, token.as_deref(), Some(&extra))?;
    }
    if let Some(c) = cache.as_object().filter(|m| !m.is_empty()) {
        println!(
            "GitHub: checked {} repos, {} Lean projects",
            c.len(),
            c.values().filter(|v| v["lean"] == true).count()
        )
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn links_and_refs() {
        assert_eq!(
            find_links(
                "Code at https://github.com/foo/bar). See (github.com/a/b.git), and http://example.org/x."
            ),
            [
                "https://github.com/foo/bar",
                "https://github.com/a/b.git",
                "https://example.org/x"
            ]
        );
        assert_eq!(
            github_repo("https://github.com/a/b.git").as_deref(),
            Some("a/b")
        );
        for url in [
            "https://github.com/a",
            "https://github.com/orgs/b",
            "https://gitlab.com/a/b",
            "https://github.com/a/../b",
        ] {
            assert_eq!(github_repo(url), None);
        }
        let sha = "b".repeat(40);
        let d = resolve_link("https://github.com/a/b/blob/r/v2/proof/x.lean", |s| {
            (s == "r/v2").then(|| sha.clone())
        });
        assert_eq!(d["project_hint"], "proof");
        assert_eq!(d["linked_revision"], sha);
        assert_eq!(
            github_link_details("https://github.com/a/b/releases/tag/v2")["revision_unresolved"],
            true
        );
    }
    #[test]
    fn mentions() {
        for s in [
            "machine-verified in Lean~4.",
            "A Lean 4 formalization",
            "uses Mathlib",
            "formalized in Lean.",
        ] {
            assert!(LEAN_RE.is_match(s))
        }
        for s in ["a lean proof", "Leanne Smith", "lean manufacturing"] {
            assert!(!LEAN_RE.is_match(s))
        }
        assert_eq!(
            crate::categories::math_categories(&json!([
                "cs.IT", "math-ph", "math.CO", "cs.CC", "math.CO"
            ])),
            ["math.IT", "math.MP", "math.CO"]
        );
    }
    #[test]
    fn versioned_author_links_and_compaction() {
        let extra = json!({"hexagon:2612.00001v2":["https://github.com/a/b"]});
        let mut day = json!({"papers":[{"id":"2612.00001","version":2,"source":"hexagon"},{"id":"2612.00001","version":1,"source":"hexagon"},{"id":"2612.00001","version":2}]});
        for p in day["papers"].as_array_mut().unwrap() {
            p["signals"] = compute(p, &mut json!({}), false, None, Some(&extra)).unwrap();
        }
        let compact = compact_announcement(day);
        assert_eq!(compact["papers"].as_array().unwrap().len(), 1);
        assert_eq!(
            compact["papers"][0]["signals"]["code_links"],
            json!(["https://github.com/a/b"])
        );
        assert_eq!(compact["papers"][0]["signals"]["new_version"], true);
        assert_eq!(
            compact["announcement_refs"],
            json!(["2612.00001v2", "2612.00001v1", "2612.00001v2"])
        );
        assert_eq!(compact_announcement(compact.clone()), compact);
    }
    #[test]
    fn tree_selection_and_prior_work() {
        let tree = json!({"tree":[{"path":"vendor/x/lean-toolchain","type":"blob"},{"path":"a/lakefile.lean","type":"blob"},{"path":"z/lean-toolchain","type":"blob"}]});
        let mut cache = json!({"a/b":tree_result("a/b",&tree).unwrap()});
        let result = lean_check("a/b", &mut cache, None, None, Some("z/proof"));
        assert_eq!(
            result["lean_paths"],
            json!(["z/lean-toolchain", "a/lakefile.lean"])
        );
        assert!(unrelated(
            &json!({"id":"2609.39952"}),
            "SOURABHSONI0104/4321",
            "arxiv"
        ));
        assert!(!unrelated(
            &json!({"id":"2609.39952"}),
            "SOURABHSONI0104/4321",
            "hexagon"
        ));
    }

    #[test]
    fn all_reviewed_citations_stay_out_of_build_plans() {
        use crate::leancheck::{canonicalize, plan};
        assert!(UNRELATED_REPOS.contains(&("arxiv", "2609.39952", "sourabhsoni0104/4321")));
        for &(source, id, repo) in UNRELATED_REPOS {
            let repo = repo.to_ascii_uppercase();
            let link = |name: &str| json!({"repo":name,"lean":true,"lean_paths":["lean-toolchain","lakefile.toml"]});
            let mut days = json!([{"source":source,"date":"2026-12-29","papers":[{"id":id,"version":2,"signals":{"github":[link(&repo),link("author/proof")]}}]}]);
            canonicalize(&mut days, &json!({}));
            let jobs = plan(&days, &json!({}), 20);
            assert_eq!(jobs.len(), 1, "{source}:{id} {repo}");
            assert_eq!(jobs[0]["repo"], "author/proof");
            let other = if source == "arxiv" {
                "hexagon"
            } else {
                "arxiv"
            };
            assert!(!unrelated(&json!({"id":id}), &repo, other));
        }
    }
    #[test]
    fn truncated_trees_remain_unknown_and_hints_precede_truncation() -> Result<()> {
        let unknown = tree_result("a/b", &json!({"truncated":true,"tree":[]}))?;
        assert!(unknown["lean"].is_null());
        assert_eq!(unknown["incomplete_tree"], true);
        let paths: Vec<_> = (0..=202)
            .map(|n| json!({"type":"blob","path":format!("dir{n:03}/lean-toolchain")}))
            .collect();
        let full = tree_result("a/b", &json!({"tree":paths}))?;
        let mut cache = json!({"a/b":full});
        let result = lean_check("a/b", &mut cache, None, None, Some("dir202"));
        assert_eq!(result["incomplete_tree"], true);
        assert_eq!(result["lean_paths"].as_array().unwrap().len(), 200);
        assert_eq!(result["lean_paths"][0], "dir202/lean-toolchain");
        assert_eq!(cache["a/b"]["lean_paths"].as_array().unwrap().len(), 203);
        Ok(())
    }
    #[test]
    fn missing_repositories_keep_unknown_status_separate() {
        for status in [404, 451] {
            assert!(missing_repo("a/b", status).unwrap()["lean"].is_null())
        }
        assert_eq!(missing_repo("a/b", 409).unwrap()["lean"], false);
        for status in [403, 429, 500] {
            assert!(missing_repo("a/b", status).is_none())
        }
    }
    #[test]
    fn release_tags_commit_selection_and_path_scope() {
        use crate::leancheck::{linked_project, linked_result, plan};
        let sha = "c".repeat(40);
        let url = "https://github.com/owner/proof/tree/paper-v1/results/paper";
        let generic = "https://github.com/owner/proof";
        let links = json!([generic, url, "https://github.com/leanprover/lean4"]);
        let preferred = preferred_repo_links(&links);
        assert_eq!(preferred.len(), 1);
        assert_eq!(preferred["owner/proof"], url);
        let paths = json!([
            "results/abc/lean/lean-toolchain",
            "results/abc/lean/lakefile.toml",
            "results/paper/lean/lean-toolchain",
            "results/paper/lean/lakefile.toml"
        ]);
        let mut check = resolve_link(url, |r| (r == "paper-v1").then(|| sha.clone()));
        check["repo"] = "owner/proof".into();
        check["lean"] = true.into();
        check["lean_paths"] = paths.clone();
        let days = json!([{"date":"2026-10-23","papers":[{"signals":{"github":[check]}}]}]);
        assert_eq!(
            plan(&days, &json!({}), 20),
            vec![json!({"repo":"owner/proof","path":"results/paper/lean","revision":sha})]
        );
        let mut results =
            json!({"owner/proof":{"status":"builds","path":"results/abc/lean","commit":sha}});
        assert!(linked_result(&check, &results).is_none());
        results["owner/proof"]["path"] = "results/paper/lean".into();
        assert_eq!(
            linked_result(&check, &results),
            Some(&results["owner/proof"])
        );
        let mut unresolved = github_link_details(url);
        unresolved["lean_paths"] = paths;
        assert!(linked_project(&unresolved).is_none());
        let release = resolve_link(
            "https://github.com/owner/proof/releases/tag/chapter%2Fv2",
            |r| (r == "chapter/v2").then(|| sha.clone()),
        );
        assert_eq!(release["linked_revision"], sha);
    }
    #[test]
    fn code_links_do_not_claim_an_unobserved_build() -> Result<()> {
        let paper = json!({"id":"2612.00001","abstract":"See https://github.com/x/y.","comments":null,"version":2,"announce_type":"replace"});
        let s = compute(&paper, &mut json!({}), false, None, Some(&json!({})))?;
        assert_eq!(s["code_links"], json!(["https://github.com/x/y"]));
        assert_eq!(s["lean_repo"], false);
        assert_eq!(s["new_version"], true);
        let extra = json!({"2612.00001":["https://github.com/author/proof"]});
        let s = compute(&paper, &mut json!({}), false, None, Some(&extra))?;
        assert_eq!(s["code_links"][1], "https://github.com/author/proof");
        Ok(())
    }
}
