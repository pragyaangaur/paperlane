//! Distinguish direct paper evidence from citations to prior work.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use fancy_regex::Regex as Fancy;
fn comparable(text: &str) -> String {
    re!(r"\w+")
        .find_iter(&text.to_lowercase())
        .map(|m| m.as_str())
        .collect::<Vec<_>>()
        .join(" ")
}
fn cells(line: &str) -> Vec<&str> {
    let line = line.trim();
    let line = line.strip_prefix('|').unwrap_or(line);
    let line = if line.ends_with(r"\|") {
        line
    } else {
        line.strip_suffix('|').unwrap_or(line)
    };
    let mut parts = vec![];
    let mut start = 0;
    for (i, _) in line.match_indices('|') {
        if !line[..i].ends_with('\\') {
            parts.push(&line[start..i]);
            start = i + 1;
        }
    }
    parts.push(&line[start..]);
    parts
}
pub fn readme_body(text: &str) -> String {
    let lines: Vec<_> = text.lines().collect();
    let mut kept = vec![];
    let mut skip: Option<usize> = None;
    let mut paragraph = false;
    let mut fence: Option<String> = None;
    let mut ignored = HashSet::<usize>::new();
    for (i, &raw) in lines.iter().enumerate() {
        let next = lines.get(i + 1).copied().unwrap_or("");
        let mut line = raw.to_owned();
        if fence.is_none()
            && re!(r"^ {0,3}[A-Za-z]").is_match(raw)
            && let Some(m) = re!(r"^ {0,3}(={3,}|-{3,})\s*$").captures(next)
        {
            line = format!(
                "{} {}",
                if m[1].starts_with('=') { "#" } else { "##" },
                raw.trim()
            )
        }
        if let Some(marker) = &fence {
            let trimmed = line.trim_start_matches(' ');
            if line.len() - trimmed.len() <= 3
                && trimmed.starts_with(marker)
                && trimmed
                    .trim_end()
                    .bytes()
                    .all(|c| c == marker.as_bytes()[0])
            {
                fence = None
            }
        } else if let Some(m) = re!(r"^ {0,3}(\x60{3,}|~{3,})").captures(&line) {
            fence = Some(m[1].into())
        } else if let Some(m) = re!(r"^ {0,3}(#{1,6})\s+(.+)").captures(&line) {
            let level = m[1].len();
            if skip.is_none_or(|s| s >= level) {
                let title = comparable(&m[2]);
                let title = re!(r"^(?:\d+ )+").replace(&title, "");
                skip = matches!(
                    title.as_ref(),
                    "references"
                        | "bibliography"
                        | "works cited"
                        | "prior work"
                        | "related work"
                        | "related works"
                        | "upstream code and related work"
                        | "concurrent and related work"
                        | "further reading"
                        | "references and related work"
                        | "prior work and antecedents"
                        | "prior work and background"
                        | "prior work and credits"
                        | "what was known before"
                )
                .then_some(level)
            }
        }
        if line.trim().is_empty() || fence.is_some() || line.trim_start().starts_with('#') {
            paragraph = false
        } else if let Some(m) = re!(r"^ {0,3}(\*\*|__)([^*_]{1,60})(\*\*|__)").captures(&line)
            && m[1] == m[3]
        {
            paragraph = matches!(
                comparable(&m[2]).as_str(),
                "what was known before" | "prior work" | "related work"
            )
        }
        if paragraph {
            ignored.clear();
            continue;
        }
        if fence.is_some() || skip.is_some() || !line.contains('|') {
            ignored.clear()
        } else if next.contains('|') {
            let header = cells(&line);
            let separator = cells(next);
            if header.len() > 1
                && header.len() == separator.len()
                && separator.iter().all(|s| re!(r"^\s*:?-+:?\s*$").is_match(s))
            {
                ignored = header
                    .iter()
                    .enumerate()
                    .filter_map(|(idx, s)| {
                        matches!(
                            comparable(s).as_str(),
                            "earlier and related work"
                                | "prior work"
                                | "related work"
                                | "related works"
                                | "earlier work"
                                | "prior and related work"
                        )
                        .then_some(idx)
                    })
                    .collect();
            }
        }
        if skip.is_none() {
            if !ignored.is_empty() {
                line = cells(&line)
                    .into_iter()
                    .enumerate()
                    .filter_map(|(idx, c)| (!ignored.contains(&idx)).then_some(c))
                    .collect::<Vec<_>>()
                    .join(" | ")
            }
            kept.push(line)
        }
    }
    without_method_citations(&kept.join("\n"))
}
static METHOD: LazyLock<Fancy> = LazyLock::new(|| {
    Fancy::new(r#"(?i)\b(?:follows?|following|uses?|using|adapts?|adapting)\s+(?:the\s+)?[^.!?;:#\[\]()\n]{0,45}?\b(?:method|approach|technique)\s+of\s+[^.!?;:#\[\]()\n]{0,100}?(?:\n(?!\n)[^.!?;:#\[\]()\n]{0,80}?)?[ \t(]*(?:\[[^\]\n]{1,240}\]\(https?://(?:www\.)?(?:arxiv\.org|hexagonmath\.org)/[^)\s]+\)|(?:https?://(?:www\.)?(?:arxiv\.org|hexagonmath\.org)/(?:abs/|pdf/)?|(?:arxiv|hexagon):\s*)\d{4}\.\d{4,5}(?:v\d+)?)"#).unwrap()
});
const HEX_URL: &str = r"(?<![\w.-])(?:www\.)?hexagonmath\.org/(?:(?:abs|pdf)/)?";
fn without_method_citations(text: &str) -> String {
    METHOD
        .try_replacen(text, 0, " ")
        .map(|s| s.into_owned())
        .unwrap_or_default()
}
pub fn matches_paper(p: &Value, body: &str) -> bool {
    let source = source_of(p);
    let url = if source == "arxiv" {
        r"arxiv\.org/(?:abs|pdf)/"
    } else {
        HEX_URL
    };
    let pid = regex::escape(text(&p["id"]));
    let pattern = format!(r"(?i)(?:{url}|\b{source}\s*:?\s*){pid}(?:v\d+)?(?!\w|\.\d)");
    let title = comparable(text(&p["title"]));
    (Fancy::new(&pattern).is_ok_and(|r| r.is_match(body).unwrap_or(false)))
        || (title.split_whitespace().count() >= 5 && comparable(body).contains(&title))
}
pub fn referenced_papers(body: &str, source: &str) -> Vec<String> {
    static ARXIV: LazyLock<Fancy> = LazyLock::new(|| {
        Fancy::new(r"(?i)(?:arxiv\.org/(?:abs|pdf)/|\barxiv\s*:\s*)([0-9]{4}\.[0-9]{4,5}|[a-z-]+(?:\.[A-Z]{2})?/\d{7})(?:v[1-9]\d*)?(?!\w|\.\d)").unwrap()
    });
    static HEX: LazyLock<Fancy> = LazyLock::new(|| {
        Fancy::new(&format!(
            r"(?i)(?:{HEX_URL}|\bhexagon\s*:\s*)([0-9]{{4}}\.[0-9]{{5}})(?:v[1-9]\d*)?(?!\w|\.\d)"
        ))
        .unwrap()
    });
    let pattern = if source == "arxiv" { &ARXIV } else { &HEX };
    let mut refs = vec![];
    for m in pattern.captures_iter(body).flatten() {
        let id = m[1].to_owned();
        if !refs.contains(&id) {
            refs.push(id)
        }
        if refs.len() == 10 {
            break;
        }
    }
    refs
}
pub(super) fn repository(item: &Value) -> Option<&str> {
    let repo = text(&item["full_name"]);
    (valid_repo(repo) && !signals::shared(repo) && item["private"] != true).then_some(repo)
}
pub(super) fn readme(doc: &Value) -> Result<String> {
    ensure!(doc["encoding"] == "base64", "Unsupported README encoding");
    let data = text(&doc["content"]).split_whitespace().collect::<String>();
    Ok(readme_body(&String::from_utf8_lossy(
        &STANDARD.decode(data)?,
    )))
}
pub fn github_matches(p: &Value, token: Option<&str>) -> Result<Vec<String>> {
    search_with(p, |path| github_json(path, token), sleep)
}
fn search_with(
    p: &Value,
    get: impl Fn(&str) -> Result<Value>,
    pause: impl Fn(Duration),
) -> Result<Vec<String>> {
    let mut queries = vec![format!("\"{}\" in:readme", text(&p["id"]))];
    let title = re!(r"[^\w\s-]").replace_all(text(&p["title"]), " ");
    let words: Vec<_> = title.split_whitespace().take(10).collect();
    if words.len() >= 4 {
        queries.push(format!("\"{}\" in:readme", words.join(" ")))
    }
    let mut seen = HashSet::new();
    let mut found = vec![];
    for query in queries {
        let answer = get(&search_path(&[("q", &query), ("per_page", "8")]))?;
        for item in arr(&answer["items"]) {
            let Some(repo) = repository(item).filter(|repo| seen.insert(repo.to_ascii_lowercase()))
            else {
                continue;
            };
            let Ok(body) = get(&format!("repos/{repo}/readme")).and_then(|doc| readme(&doc)) else {
                continue;
            };
            let description = without_method_citations(text(&item["description"]));
            if matches_paper(p, &format!("{body}\n{description}")) {
                found.push(repo.to_owned())
            }
        }
        if !found.is_empty() {
            break;
        }
        pause(Duration::from_secs(2));
    }
    Ok(found)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn section_boundaries() {
        let body = readme_body(
            "# Project\narXiv:2501.00001\n## Upstream code and related work\narXiv:2404.18794\n### Nested\nhexagon:2612.00001\n## Reproduce\nhexagon:2612.00002\n## 4. References\n### Works cited\narXiv:2412.00937\n",
        );
        assert_eq!(referenced_papers(&body, "arxiv"), ["2501.00001"]);
        assert_eq!(referenced_papers(&body, "hexagon"), ["2612.00002"]);
        for title in [
            "Prior work and antecedents",
            "Prior work and background",
            "3. Prior work and credits",
        ] {
            assert_eq!(
                readme_body(&format!("# Proof\n## {title}\narXiv:2601.12345\n## Build")),
                "# Proof\n## Build"
            )
        }
        assert!(readme_body("~~~\n# References\n~~~\narXiv:2501.00001").contains("arXiv:2501"));
        let body = readme_body(
            "https://arxiv.org/pdf/2601.12345v3.pdf and hexagon:2612.11111.\nReferences\n----------\narXiv:2501.99999\nBuild\n=====\narXiv:2501.1234.\n",
        );
        assert_eq!(
            referenced_papers(&body, "arxiv"),
            ["2601.12345", "2501.1234"]
        );
        assert_eq!(referenced_papers(&body, "hexagon"), ["2612.11111"]);
        let p = json!({"id":"2601.12345","title":"Example"});
        assert!(matches_paper(&p, &body));
        for suffix in ["6", ".2", "xyz"] {
            assert!(!matches_paper(&p, &format!("arXiv:2601.12345{suffix}")))
        }
    }
    #[test]
    fn credited_methods() {
        let body = readme_body(
            "We formalize arXiv:2502.10152. The proof follows the\n$N = 8$ method of Kryvonos, Liehr and Taylor ([arXiv:2609.22077](https://arxiv.org/abs/2609.22077)).\nWe also formalize the method of Smith (arXiv:2501.00001).",
        );
        assert_eq!(
            referenced_papers(&body, "arxiv"),
            ["2502.10152", "2501.00001"]
        );
        assert!(
            !readme_body("Using the approach of Smith (hexagon:2612.12345)").contains("2612.12345")
        );
        assert!(
            readme_body("Using the approach of Smith. Our paper is hexagon:2612.12345")
                .contains("2612.12345")
        );
    }
    #[test]
    fn prior_columns_and_paragraphs() {
        let body = readme_body(
            "| Problem | Proof | Earlier and related work |\n|---|:---:|---:|\n| size \\|G\\| | arXiv:2611.11111 | arXiv:2611.22222 |\n| B | hexagon:2611.33333 | Previous paper |\n\nRelated work | Our project\n--- | ---\narXiv:2611.44444 | arXiv:2611.55555\n\nPaper | Reference\n--- | ---\narXiv:2611.66666 | arXiv:2611.77777\n",
        );
        assert_eq!(
            referenced_papers(&body, "arxiv"),
            ["2611.11111", "2611.55555", "2611.66666", "2611.77777"]
        );
        assert_eq!(referenced_papers(&body, "hexagon"), ["2611.33333"]);
        assert!(!body.contains("Previous paper"));
        let body = readme_body(
            "**What was known before.** Smith (arXiv:2001.00001)\nand Jones (arXiv:2102.00002) proved earlier bounds.\n**Our result.** arXiv:2503.00003\n__Related work:__ arXiv:2204.00004\n\nWe formalize arXiv:2605.00005.",
        );
        assert_eq!(
            referenced_papers(&body, "arxiv"),
            ["2503.00003", "2605.00005"]
        );
    }
    #[test]
    fn short_hexagon_and_namespaces() {
        let paper =
            json!({"source":"hexagon","id":"2612.08235","title":"A long enough title to match"});
        for url in [
            "https://hexagonmath.org/2612.08235",
            "https://www.hexagonmath.org/2612.08235v2",
            "https://hexagonmath.org/pdf/2612.08235v1.pdf",
        ] {
            assert!(matches_paper(&paper, url));
            assert_eq!(referenced_papers(url, "hexagon"), ["2612.08235"]);
        }
        for url in [
            "https://otherhexagonmath.org/2612.08235",
            "https://hexagonmath.org/2612.082350",
            "arXiv:2612.08235",
        ] {
            assert!(!matches_paper(&paper, url));
            assert!(referenced_papers(url, "hexagon").is_empty());
        }
        assert!(matches_paper(&paper, "A LONG ENOUGH TITLE TO MATCH."));
        let found = search_with(
            &paper,
            |path| {
                if path.starts_with("search/") {
                    return Ok(
                        json!({"items":[{"full_name":"owner/proof"},{"full_name":"other/repo"}]}),
                    );
                }
                let body = if path.contains("owner/proof") {
                    "https://hexagonmath.org/abs/2612.08235v2"
                } else {
                    "arXiv:2612.08235"
                };
                Ok(json!({"encoding":"base64","content":STANDARD.encode(body)}))
            },
            |_| {},
        )
        .unwrap();
        assert_eq!(found, ["owner/proof"]);
    }

    #[test]
    fn unreadable_private_or_related_readmes_do_not_create_matches() -> Result<()> {
        let p = json!({"source":"arxiv","id":"2501.12345","title":"A short title"});
        let found = search_with(
            &p,
            |path| {
                if path.starts_with("search/") {
                    return Ok(json!({"items":[
                        {"full_name":"a/missing"},{"full_name":"a/broken"},{"full_name":"a/citation"},
                        {"full_name":"a/private","private":true},{"full_name":"leanprover/lean4"},
                        {"full_name":"a/direct"},{"full_name":"A/DIRECT"}
                    ]}));
                }
                let body = match path {
                    "repos/a/missing/readme" => anyhow::bail!("not found"),
                    "repos/a/broken/readme" => {
                        return Ok(json!({"encoding":"base64","content":"bad!"}));
                    }
                    "repos/a/citation/readme" => "# Proof\n## Prior work\narXiv:2501.12345",
                    "repos/a/direct/readme" => "# Proof\narXiv:2501.12345",
                    _ => panic!("unexpected lookup {path}"),
                };
                Ok(json!({"encoding":"base64","content":STANDARD.encode(body)}))
            },
            |_| unreachable!(),
        )?;
        assert_eq!(found, ["a/direct"]);
        Ok(())
    }
}
