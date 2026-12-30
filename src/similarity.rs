//! Rank possible repository links for human review. Never write evidence.
use crate::{discovery, hexagon::text, leancheck::valid_repo, signals};
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use regex::Regex;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io::Write,
    path::Path,
    process::{Command, Stdio},
    sync::LazyLock,
    thread::sleep,
    time::Duration,
};
use unicode_normalization::{UnicodeNormalization, char::canonical_combining_class};
const STOP: &[&str] = &[
    "and",
    "for",
    "from",
    "into",
    "over",
    "the",
    "that",
    "this",
    "with",
    "via",
    "using",
    "their",
    "some",
    "new",
    "proof",
    "proofs",
    "lean",
    "formal",
    "formalized",
    "formalization",
    "theorem",
    "theorems",
    "conjecture",
    "problem",
    "verified",
];
pub(crate) static LEAN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\blean\b").unwrap());
pub type Candidates = BTreeMap<String, String>;
type Frequencies = HashMap<String, usize>;
fn digits(s: &str) -> bool {
    s.chars().all(|c| c.is_ascii_digit())
}
fn terms(text: &str) -> BTreeSet<String> {
    static LEAN4: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\blean\s*4\b").unwrap());
    let lower = text.to_lowercase().replace('ß', "ss").replace('ς', "σ");
    let normalized: String = LEAN4
        .replace_all(&lower, "")
        .nfkd()
        .filter(|c| canonical_combining_class(*c) == 0)
        .collect();
    normalized
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty() && (w.chars().count() >= 3 || digits(w)) && !STOP.contains(w))
        .map(str::to_owned)
        .collect()
}
fn name(repo: &str) -> &str {
    repo.rsplit('/').next().unwrap_or("")
}
/// Downweight common words and require an exact match on problem numbers.
pub(crate) fn rank(title: &str, candidates: &Candidates, frequencies: &Frequencies) -> Vec<Value> {
    let target = terms(title);
    if target.is_empty() {
        return vec![];
    }
    let numbers: BTreeSet<_> = target
        .iter()
        .filter(|w| digits(w) && w.len() >= 2)
        .cloned()
        .collect();
    let weight = |s: &String| 1.0 / (2.0 + *frequencies.get(s).unwrap_or(&0) as f64).log2();
    let denom = target.iter().map(weight).sum::<f64>();
    let mut ranked = vec![];
    for (repo, desc) in candidates {
        let words = terms(&format!("{} {desc}", name(repo)));
        if !numbers.is_subset(&words) {
            continue;
        }
        let common: Vec<_> = target.intersection(&words).collect();
        let score = common.iter().copied().map(weight).sum::<f64>() / denom;
        if score >= 0.42 && (common.len() >= 3 || common.len() >= 2 && !numbers.is_empty()) {
            let rounded = format!("{score:.3}").parse::<f64>().unwrap();
            ranked.push(json!({"repo":repo,"coverage":rounded,"terms":common}));
        }
    }
    // Stable sort keeps lexicographic repository order for ties.
    ranked.sort_by(|a, b| {
        b["coverage"]
            .as_f64()
            .partial_cmp(&a["coverage"].as_f64())
            .unwrap()
    });
    ranked
}
pub(crate) fn github(path: &str) -> Result<Value> {
    let output = crate::command(
        Command::new("gh").args(["api", path]).stdin(Stdio::null()),
        45,
        true,
    )?;
    Ok(serde_json::from_str(&output)?)
}
fn review(
    papers: &Value,
    mut searches: usize,
    get: impl Fn(&str) -> Result<Value>,
    pause: impl Fn(Duration),
    mut emit: impl FnMut(Value) -> Result<()>,
) -> Result<()> {
    let papers = papers.as_object().context("Missing catalogue papers")?;
    let mut frequencies = Frequencies::new();
    let mut repos = HashMap::<String, BTreeSet<&str>>::new();
    for paper in papers.values() {
        for w in terms(text(&paper["title"])) {
            *frequencies.entry(w).or_default() += 1
        }
        for link in paper["repos"].as_array().into_iter().flatten() {
            let repo = text(&link["repo"]);
            for word in terms(name(repo)) {
                repos.entry(word).or_default().insert(repo);
            }
        }
    }
    for (key, p) in papers {
        if p["status"] != json!(["unlocated"]) {
            continue;
        }
        let title = text(&p["title"]);
        let mut words: Vec<_> = terms(title).into_iter().collect();
        let mut candidates = Candidates::new();
        for w in &words {
            for repo in repos.get(w).into_iter().flatten() {
                candidates.insert((*repo).to_owned(), String::new());
            }
        }
        if searches > 0 && LEAN.is_match(title) && words.len() >= 2 {
            searches -= 1;
            words.sort_by_key(|w| (frequencies[w], std::cmp::Reverse(w.chars().count())));
            let query = format!(
                "{} language:Lean in:name,description,readme",
                words[..2].join(" ")
            );
            let params = url::form_urlencoded::Serializer::new(String::new())
                .append_pair("q", &query)
                .append_pair("per_page", "5")
                .finish();
            let response = get(&format!("search/repositories?{params}")).unwrap_or_else(|_| {
                searches = 0;
                json!({"items":[]})
            });
            for row in response["items"].as_array().into_iter().flatten() {
                let repo = text(&row["full_name"]);
                if row["private"] == true || !valid_repo(repo) || signals::shared(repo) {
                    continue;
                }
                let mut desc = text(&row["description"]).to_owned();
                if let Ok(doc) = get(&format!("repos/{repo}/readme"))
                    && let Ok(data) = STANDARD
                        .decode(text(&doc["content"]).split_whitespace().collect::<String>())
                {
                    desc.push(' ');
                    desc.extend(
                        discovery::readme_body(&String::from_utf8_lossy(&data))
                            .chars()
                            .take(1800),
                    )
                }
                candidates.insert(repo.to_owned(), desc);
            }
            pause(Duration::from_secs(3))
        }
        let mut ranked = rank(title, &candidates, &frequencies);
        if !ranked.is_empty() {
            ranked.truncate(3);
            emit(json!({"paper":key,"title":title,"candidates":ranked}))?
        }
    }
    Ok(())
}
pub fn run(catalogue: &Path, searches: usize) -> Result<()> {
    ensure!(searches <= 20, "--searches must be between 0 and 20");
    let data = crate::read_json(catalogue)?;
    let mut out = std::io::stdout().lock();
    review(&data["papers"], searches, github, sleep, |lead| {
        writeln!(out, "{}", crate::spaced(&lead))?;
        out.flush()?;
        Ok(())
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn problem_numbers_and_unicode() -> Result<()> {
        let papers = json!({"arxiv:1":{"title":"Earlier work","status":["builds"],"repos":[{"repo":"x/erdos-216"},{"repo":"x/erdos-2160"}]},"hexagon:2":{"title":"Erdős problem 216 in Lean 4","status":["unlocated"],"repos":[]}});
        let mut rows = vec![];
        review(
            &papers,
            0,
            |_| unreachable!(),
            |_| unreachable!(),
            |r| {
                rows.push(r);
                Ok(())
            },
        )?;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["candidates"].as_array().unwrap().len(), 1);
        assert_eq!(rows[0]["candidates"][0]["repo"], "x/erdos-216");
        assert_eq!(
            terms("Lužar–Soták in Lean 4"),
            BTreeSet::from(["luzar".into(), "sotak".into()])
        );
        Ok(())
    }
    #[test]
    fn private_repos_skipped() -> Result<()> {
        review(
            &json!({"arxiv:1":{"title":"Some graph coloring bounds in Lean","status":["unlocated"],"repos":[]}}),
            1,
            |_| Ok(json!({"items":[{"full_name":"x/graph-coloring-bounds","private":true}]})),
            |_| {},
            |_| unreachable!(),
        )
    }

    #[test]
    fn search_quota_preserves_local_rankings() -> Result<()> {
        let papers = json!({
            "arxiv:0":{"title":"Earlier","status":["builds"],"repos":[{"repo":"x/graph-coloring-bounds"}]},
            "arxiv:1":{"title":"Graph coloring bounds in Lean","status":["unlocated"],"repos":[]},
            "hexagon:2":{"title":"Graph coloring bounds in Lean 4","status":["unlocated"],"repos":[]}
        });
        let calls = std::cell::Cell::new(0);
        let mut rows = vec![];
        review(
            &papers,
            2,
            |_| {
                calls.set(calls.get() + 1);
                anyhow::bail!("Rate limited")
            },
            |_| {},
            |row| {
                rows.push(row);
                Ok(())
            },
        )?;
        assert_eq!(calls.get(), 1);
        assert_eq!(rows.len(), 2);
        for row in rows {
            assert_eq!(row["candidates"][0]["repo"], "x/graph-coloring-bounds")
        }
        Ok(())
    }
}
