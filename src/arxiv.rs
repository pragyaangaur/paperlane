//! Read the arXiv mathematics announcement and enrich its entries from the Atom API.
use crate::{USER_AGENT, categories};
use anyhow::{Result, ensure};
use chrono::{DateTime, Datelike, Days, NaiveDate};
use regex::Regex;
use roxmltree::{Document, Node};
use serde_json::{Value, json};
use std::{sync::LazyLock, thread::sleep, time::Duration};

const RSS_URL: &str = "https://rss.arxiv.org/rss/math";
pub const API_URL: &str = "https://export.arxiv.org/api/query";
const LIST_URL: &str = "https://arxiv.org/list/math/new?skip=0&show=2000";
pub const API_PAUSE: Duration = Duration::from_millis(3100);
const IDENT: &str = r"(\d{4}\.\d{4,5}|[a-z][a-z\-]*(?:\.[A-Z]{2})?/\d{7})(?:v(\d+))?";
pub static ID_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("^{IDENT}$")).unwrap());
static ID_IN_URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(IDENT).unwrap());

fn retry_after(attempt: u64, status: u16, after: Option<&str>) -> u64 {
    if matches!(status, 429 | 503) {
        after
            .filter(|v| v.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|v| v.parse::<u64>().ok())
            .map_or(60 * attempt, |s| s.min(600))
    } else {
        5 * attempt
    }
}
pub fn http_get(url: &str, tries: u64) -> Result<Vec<u8>> {
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(90))
        .user_agent(USER_AGENT)
        .build()?;
    for attempt in 1..=tries.max(1) {
        let mut wait = 5 * attempt;
        let result = client.get(url).send().and_then(|r| {
            wait = retry_after(
                attempt,
                r.status().as_u16(),
                r.headers().get("retry-after").and_then(|s| s.to_str().ok()),
            );
            r.error_for_status()?.bytes()
        });
        match result {
            Ok(b) => return Ok(b.to_vec()),
            Err(e) if attempt >= tries => return Err(e.into()),
            Err(e) => {
                eprintln!("fetch failed ({e}), retrying in {wait}s");
                sleep(Duration::from_secs(wait))
            }
        }
    }
    unreachable!()
}
fn clean(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn nonempty(s: String) -> Option<String> {
    (!s.is_empty()).then_some(s)
}
fn child<'a>(n: Node<'a, '_>, name: &str) -> Option<&'a str> {
    n.children()
        .find(|c| c.has_tag_name(name))
        .map(|c| c.text().unwrap_or_default())
}
fn split_id(s: &str) -> Option<(&str, Option<u64>)> {
    let m = ID_IN_URL.captures(s)?;
    Some((
        m.get(1)?.as_str(),
        m.get(2).and_then(|v| v.as_str().parse().ok()),
    ))
}
pub fn parse_rss(body: &[u8]) -> Result<(String, Value)> {
    let doc = Document::parse(std::str::from_utf8(body)?)?;
    let day = doc
        .root_element()
        .children()
        .find(|c| c.has_tag_name("channel"))
        .and_then(|c| child(c, "pubDate"))
        .filter(|s| !s.is_empty())
        .map(DateTime::parse_from_rfc2822)
        .transpose()?
        .map(|d| d.date_naive().to_string())
        .unwrap_or_default();
    let kind_re = Regex::new(r"Announce Type:\s*(\S+)")?;
    let mut items = vec![];
    for item in doc.descendants().filter(|c| c.has_tag_name("item")) {
        let get = |field| child(item, field).unwrap_or_default();
        let Some((id, version)) = split_id(if get("guid").is_empty() {
            get("link")
        } else {
            get("guid")
        }) else {
            continue;
        };
        let desc = get("description");
        let kind = child(item, "announce_type")
            .filter(|s| !s.is_empty())
            .or_else(|| kind_re.captures(desc)?.get(1).map(|m| m.as_str()))
            .unwrap_or("new");
        let authors: Vec<_> = get("creator")
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        let categories: Vec<_> = item
            .children()
            .filter(|c| c.has_tag_name("category"))
            .filter_map(|c| c.text().map(str::trim))
            .collect();
        items.push(json!({"id":id,"version":version,"announce_type":kind.trim(),"license":child(item,"rights"),"title":clean(get("title")),"abstract":clean(desc.split_once("Abstract:").map_or("",|x|x.1)),"authors":authors,"categories":categories}));
    }
    Ok((day, items.into()))
}
pub fn parse_api(body: &[u8]) -> Result<(usize, Vec<Value>)> {
    let doc = Document::parse(std::str::from_utf8(body)?)?;
    let root = doc.root_element();
    let total = child(root, "totalResults")
        .filter(|s| !s.is_empty())
        .unwrap_or("0")
        .trim()
        .parse()?;
    let mut rows = vec![];
    for e in root.children().filter(|c| c.has_tag_name("entry")) {
        let Some((id, version)) = split_id(child(e, "id").unwrap_or_default()) else {
            continue;
        };
        let field = |name| clean(child(e, name).unwrap_or_default());
        let title = field("title");
        if title == "Error" {
            continue;
        }
        let authors: Vec<_> = e
            .children()
            .filter(|c| c.has_tag_name("author"))
            .map(|a| clean(child(a, "name").unwrap_or_default()))
            .collect();
        let cats: Vec<_> = e
            .children()
            .filter(|c| c.has_tag_name("category"))
            .map(|c| c.attribute("term"))
            .collect();
        let primary = e
            .children()
            .find(|c| c.has_tag_name("primary_category"))
            .and_then(|c| c.attribute("term"));
        rows.push(json!({"id":id,"version":version.unwrap_or(1).max(1),"title":title,"authors":authors,"abstract":field("summary"),"comments":nonempty(field("comment")),"journal_ref":nonempty(field("journal_ref")),"doi":nonempty(field("doi")),"primary_category":primary,"categories":cats,"published":child(e,"published"),"updated":child(e,"updated")}));
    }
    Ok((total, rows))
}
/// Reader-facing listing used only if the Atom API cannot be reached.
fn parse_list(html: &str) -> Result<Value> {
    let tags = Regex::new(r"<[^>]+>")?;
    let text = |s: &str| {
        clean(&html_escape::decode_html_entities(
            &tags.replace_all(s, " "),
        ))
    };
    let href = Regex::new(r#"href ?= ?"/abs/([^"]+)""#)?;
    let fields = Regex::new(r"(?s)<div class='list-([a-z]+)[^']*'>(.*?)</div>")?;
    let labels = Regex::new(r"^\s*(Title|Comments|Subjects):")?;
    let cats = Regex::new(r"\(([^()\s]+)\)")?;
    let prim = Regex::new(r#"(?s)primary-subject">(.*?)</span>"#)?;
    let links = Regex::new(r"(?s)<a [^>]*>(.*?)</a>")?;
    let abstract_re = Regex::new(r"(?s)<p class='mathjax'>(.*?)</p>")?;
    let mut out = json!({});
    for row in Regex::new(r"(?s)<dt>(.*?)</dt>\s*<dd>(.*?)</dd>")?.captures_iter(html) {
        let Some(m) = href.captures(&row[1]) else {
            continue;
        };
        let Some((id, _)) = split_id(&m[1]) else {
            continue;
        };
        let divs: Vec<_> = fields.captures_iter(&row[2]).collect();
        let get = |name: &str| divs.iter().find(|m| &m[1] == name).map_or("", |m| &m[2]);
        let grab = |name| labels.replace(&text(get(name)), "").trim().to_owned();
        let authors: Vec<_> = links
            .captures_iter(get("authors"))
            .map(|m| text(&m[1]))
            .collect();
        let categories: Vec<_> = cats
            .captures_iter(&text(get("subjects")))
            .map(|m| m[1].to_owned())
            .collect();
        let pcat = prim
            .captures(get("subjects"))
            .and_then(|m| cats.captures(&text(&m[1])).map(|c| c[1].to_owned()));
        let abstract_text = abstract_re
            .captures(&row[2])
            .map(|m| text(&m[1]))
            .unwrap_or_default();
        out[id] = json!({"id":id,"version":1,"title":grab("title"),"authors":authors,"abstract":abstract_text,"comments":nonempty(grab("comments")),"journal_ref":null,"doi":null,"primary_category":pcat,"categories":categories,"published":null,"updated":null});
    }
    Ok(out)
}
pub fn api_url(args: &[(&str, &str)]) -> String {
    let params = url::form_urlencoded::Serializer::new(String::new())
        .extend_pairs(args)
        .finish();
    format!("{API_URL}?{params}")
}
pub(crate) fn api_by_ids(items: &[Value]) -> Result<Value> {
    details_with(items, false, |url| http_get(url, 6), sleep)
}
/// Only a current RSS announcement can fall back to today's public listing.
/// Never substitute this listing for a targeted or historical lookup.
fn details_with(
    items: &[Value],
    rss: bool,
    mut get: impl FnMut(&str) -> Result<Vec<u8>>,
    pause: impl Fn(Duration),
) -> Result<Value> {
    let mut details = json!({});
    for (i, chunk) in items.chunks(100).enumerate() {
        let ids = chunk
            .iter()
            .filter_map(|p| p["id"].as_str())
            .collect::<Vec<_>>()
            .join(",");
        let query = api_url(&[("id_list", &ids), ("max_results", &chunk.len().to_string())]);
        let bytes = match get(&query) {
            Ok(b) => b,
            Err(err) if !rss => return Err(err),
            Err(err) => {
                eprintln!("API failed ({err}), reading arXiv listing");
                let mut listing = parse_list(&String::from_utf8_lossy(&get(LIST_URL)?))?;
                for (id, p) in listing.as_object_mut().unwrap() {
                    if let Some(item) = items.iter().find(|r| r["id"] == id.as_str()) {
                        p["version"] = item["version"].clone()
                    }
                }
                return Ok(listing);
            }
        };
        for row in parse_api(&bytes)?.1 {
            let id = row["id"].as_str().unwrap().to_owned();
            details[id] = row
        }
        println!(
            "API details {}/{}",
            ((i + 1) * 100).min(items.len()),
            items.len()
        );
        pause(API_PAUSE)
    }
    Ok(details)
}
pub fn paper(base: &Value, extra: &Value, kind: &str) -> Value {
    let version = base["version"].as_u64().unwrap_or(1).max(1);
    let id = base["id"].as_str().unwrap_or_default();
    let primary = base["primary_category"]
        .as_str()
        .filter(|s| !s.is_empty())
        .or_else(|| base["categories"][0].as_str());
    let mut categories = vec![json!(primary)];
    categories.extend(base["categories"].as_array().into_iter().flatten().cloned());
    json!({"id":id,"version":version,"announce_type":kind,"title":base["title"],"authors":base["authors"],"abstract":base["abstract"],"comments":base["comments"],"journal_ref":base["journal_ref"],"doi":base["doi"],"primary_category":primary,"categories":base["categories"],"license":extra["license"],"published":base["published"],"updated":base["updated"],"math_categories":categories::math_categories(&categories.into()),"links":{"abs":format!("https://arxiv.org/abs/{id}v{version}"),"pdf":format!("https://arxiv.org/pdf/{id}v{version}")}})
}
pub fn read_rss() -> Result<(String, Value)> {
    let (day, items) = parse_rss(&http_get(RSS_URL, 6)?)?;
    println!(
        "RSS: {} entries, announced {day}",
        items.as_array().unwrap().len()
    );
    Ok((day, items))
}
pub fn fetch_rss_day(when: &str, items: &Value) -> Result<Option<Value>> {
    let Some(items) = items.as_array().filter(|a| !a.is_empty()) else {
        return Ok(None);
    };
    ensure!(!when.is_empty(), "arXiv feed has no announcement date");
    let details = details_with(items, true, |url| http_get(url, 6), sleep)?;
    let papers: Vec<_> = items
        .iter()
        .map(|item| {
            paper(
                details
                    .get(item["id"].as_str().unwrap_or(""))
                    .unwrap_or(item),
                item,
                item["announce_type"].as_str().unwrap_or("new"),
            )
        })
        .collect();
    Ok(Some(json!({"date":when,"source":"rss","papers":papers})))
}
fn previous_weekday(day: NaiveDate) -> Result<NaiveDate> {
    let mut day = day;
    loop {
        day = day
            .checked_sub_days(Days::new(1))
            .ok_or_else(|| anyhow::anyhow!("arXiv date underflow"))?;
        if day.weekday().num_days_from_monday() < 5 {
            return Ok(day);
        }
    }
}
pub fn fetch_api_day(day: &str) -> Result<Value> {
    let day: NaiveDate = day.parse()?;
    let end = previous_weekday(day)?;
    let start = previous_weekday(end)?;
    let query = format!(
        "cat:math.* AND submittedDate:[{}1800 TO {}1800]",
        start.format("%Y%m%d"),
        end.format("%Y%m%d")
    );
    let mut papers = vec![];
    for offset in (0..).step_by(500) {
        let url = api_url(&[
            ("search_query", &query),
            ("start", &offset.to_string()),
            ("max_results", "500"),
            ("sortBy", "submittedDate"),
            ("sortOrder", "ascending"),
        ]);
        let (total, rows) = parse_api(&http_get(&url, 6)?)?;
        papers.extend(rows.iter().map(|e| {
            paper(
                e,
                &Value::Null,
                if e["primary_category"]
                    .as_str()
                    .is_some_and(|c| c.starts_with("math"))
                {
                    "new"
                } else {
                    "cross"
                },
            )
        }));
        println!("API window {}/{total}", (offset + 500).min(total));
        sleep(API_PAUSE);
        if rows.is_empty() || offset + 500 >= total {
            break;
        }
    }
    Ok(json!({"date":day.to_string(),"source":"api-window","papers":papers}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retries_respect_backoff_and_server_delays() {
        assert_eq!(retry_after(2, 429, Some("37")), 37);
        assert_eq!(retry_after(2, 503, Some("7200")), 600);
        assert_eq!(retry_after(2, 503, Some("invalid")), 120);
        assert_eq!(retry_after(2, 500, None), 10);
    }
    #[test]
    fn api_outage_falls_back_for_rss_only() -> Result<()> {
        let items = [json!({"id":"2610.00001","version":4})];
        let mut listing_calls = 0;
        let mut get = |url: &str| {
            if url == LIST_URL {
                listing_calls += 1;
                return Ok(br#"<dt><a href="/abs/2610.00001">link</a></dt><dd><div class='list-title'>Title: via listing</div></dd>"#.to_vec());
            }
            anyhow::bail!("API unavailable")
        };
        assert!(details_with(&items, false, &mut get, |_| unreachable!()).is_err());
        let rows = details_with(&items, true, &mut get, |_| unreachable!())?;
        assert_eq!(listing_calls, 1);
        assert_eq!(rows["2610.00001"]["version"], 4);
        assert_eq!(rows["2610.00001"]["title"], "via listing");
        Ok(())
    }
    #[test]
    fn api_batches_and_malformed_responses() -> Result<()> {
        let items: Vec<_> = (0..101)
            .map(|n| json!({"id":format!("2610.{n:05}")}))
            .collect();
        let mut urls = vec![];
        let data = details_with(
            &items,
            false,
            |url| {
                urls.push(url.to_owned());
                Ok(br#"<feed xmlns="http://www.w3.org/2005/Atom"><entry><id>https://arxiv.org/abs/2610.00001v1</id><title>Title</title></entry></feed>"#.to_vec())
            },
            |d| assert_eq!(d, API_PAUSE),
        )?;
        assert_eq!(urls.len(), 2);
        assert!(urls[0].ends_with("&max_results=100"));
        assert!(urls[1].ends_with("?id_list=2610.00100&max_results=1"));
        assert_eq!(data["2610.00001"]["title"], "Title");
        assert!(
            details_with(
                &items,
                true,
                |url| {
                    assert_ne!(url, LIST_URL);
                    Ok(b"<feed>".to_vec())
                },
                |_| unreachable!()
            )
            .is_err()
        );
        assert!(fetch_rss_day("", &json!([]))?.is_none());
        assert!(fetch_rss_day("", &json!(items)).is_err());
        Ok(())
    }
    #[test]
    fn weekend_cutoff_and_old_identifiers() -> Result<()> {
        assert_eq!(
            previous_weekday("2026-12-28".parse()?)?.to_string(),
            "2026-12-25"
        );
        assert_eq!(
            split_id("https://arxiv.org/abs/math.AG/0601001v2"),
            Some(("math.AG/0601001", Some(2)))
        );
        assert_eq!(split_id("bad id"), None);
        Ok(())
    }
    #[test]
    fn rss() {
        let (day, items) = parse_rss(include_bytes!("../tests/fixtures/math.rss")).unwrap();
        assert_eq!(day, "2026-10-23");
        for (i, (id, v, kind)) in [
            ("2610.31212", 1, "new"),
            ("2610.31638", 1, "cross"),
            ("math/0601001", 3, "replace"),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(items[i]["id"], id);
            assert_eq!(items[i]["version"], v);
            assert_eq!(items[i]["announce_type"], kind)
        }
        assert_eq!(items[0]["authors"], json!(["Ada Lovelace", "Emmy Noether"]));
        assert!(
            items[0]["abstract"]
                .as_str()
                .unwrap()
                .starts_with("We prove a theorem.")
        );
        assert_eq!(items[1]["categories"], json!(["cs.CC", "math.CO"]));
        assert_eq!(parse_rss(b"<rss><channel/></rss>").unwrap().1, json!([]));
    }
    #[test]
    fn metadata() {
        let atom=br#"<feed xmlns="http://www.w3.org/2005/Atom" xmlns:a="http://arxiv.org/schemas/atom"><totalResults>1</totalResults><entry><id>https://arxiv.org/abs/2612.00001v3</id><title>A   title</title><category term="math.CO"/><a:primary_category term="cs.IT"/></entry></feed>"#;
        let (total, rows) = parse_api(atom).unwrap();
        assert_eq!(total, 1);
        let p = paper(&rows[0], &Value::Null, "replace");
        assert_eq!(p["links"]["abs"], "https://arxiv.org/abs/2612.00001v3");
        assert_eq!(p["math_categories"], json!(["math.IT", "math.CO"]));
        let listing=parse_list(r#"<dt><a href="/abs/2612.00001">link</a></dt><dd><div class='list-title'>Title: A &amp; B</div><div class='list-authors'><a href='x'>Ada</a></div></dd>"#).unwrap();
        assert_eq!(listing["2612.00001"]["title"], "A & B");
        assert_eq!(listing["2612.00001"]["authors"], json!(["Ada"]));
    }
}
