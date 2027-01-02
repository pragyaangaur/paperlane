//! Separate evidence catalogue for named declarations in publisher releases.
use super::*;

use crate::{labs, labwatch};
fn lab_name(r: &V) -> &'static str {
    if r["repo"] == labs::OPENAI {
        "OpenAI"
    } else {
        "Anthropic"
    }
}

fn lab_rows(checks: &[&V]) -> (usize, usize, usize, usize) {
    let mut n = 0;
    let mut counts = json!({});
    for c in checks {
        for row in c["rows"].list() {
            increment(&mut counts, row.s("status"), 1);
            n += 1
        }
    }
    (
        n,
        counts.n("standard"),
        counts.n("gap"),
        counts.n("extra_axioms"),
    )
}

fn topic_name(topic: &str) -> String {
    labs::AREAS
        .iter()
        .chain(labs::NEW_AREAS)
        .chain(labs::FOLDERS)
        .find(|(k, _)| *k == topic)
        .map(|(_, title)| title.to_string())
        .unwrap_or_else(|| labs::openai_title(topic))
}

fn release_topics(report: &V) -> String {
    let mut groups = std::collections::BTreeMap::new();
    for row in report["rows"].list() {
        groups
            .entry(row.s("topic"))
            .or_insert_with(Vec::new)
            .push(row);
    }
    let mut html = String::new();
    for (topic, rows) in groups {
        let inspected = rows
            .iter()
            .filter(|r| matches!(r.s("status"), "standard" | "gap" | "extra_axioms"))
            .count();
        html += &format!(
            r#"<details class="technical-panel release-topic"><summary>{} · {} of {} inspected</summary>"#,
            esc(topic_name(topic)),
            inspected,
            rows.len()
        );
        if let Some(receipt) = rows.iter().find(|r| r.has("receipt")) {
            html += &format!(
                r#"<p><a href="{}">Build receipt and axiom lists</a></p>"#,
                esc(receipt.s("receipt"))
            );
        }
        for r in rows {
            let status = match r.s("status") {
                "standard" => "Standard axioms only",
                "gap" => "Uses sorryAx",
                "extra_axioms" => "Additional axioms",
                "pending" => "Pending",
                _ if r["module_compiled"] == true => "Module compiled, inspection incomplete",
                _ => "Incomplete",
            };
            html += &format!("<p><code>{}</code><br>{status}</p>", esc(r.s("name")));
        }
        html += "</details>";
    }
    html
}

#[test]
fn new_names_keep_pending_and_incomplete_separate() {
    let rows = json!({"rows":[
        {"topic":"A","name":"a","status":"standard","receipt":"one.json"},
        {"topic":"A","name":"b","status":"gap","receipt":"one.json"},
        {"topic":"A","name":"c","status":"extra_axioms","receipt":"one.json"},
        {"topic":"B","name":"d","status":"pending"},
        {"topic":"C","name":"e","status":"incomplete","receipt":"two.json"}
    ]});
    let html = release_topics(&rows);
    assert!(html.contains("A · 3 of 3 inspected"));
    assert_eq!(html.matches("0 of 1 inspected").count(), 2);
    assert_eq!(html.matches("one.json").count(), 1);
    for label in ["Uses sorryAx", "Additional axioms", "Pending", "Incomplete"] {
        assert!(html.contains(label));
    }
}

fn lab_feed(history: &[V], releases: &V, base: &str) -> Result<String> {
    let mut feed = format!(
        "<?xml version='1.0' encoding='utf-8'?>\n<rss version=\"2.0\"><channel><title>Paperlane · Lab checks</title><link>{}/labs.html</link><description>Checks of selected OpenAI and Anthropic Lean declarations. New names may include renames.</description>",
        xml(base)
    );
    let mut first = HashMap::new();
    for c in history {
        first
            .entry((c.s("repo"), c.s("commit"), c.s("topic")))
            .or_insert(c.s("id"));
    }
    let mut items = history.iter().rev().collect::<Vec<_>>();
    items.sort_by_key(|c| std::cmp::Reverse(c.s("checked_at")));
    for c in items.into_iter().take(60) {
        let (repo, sha, topic) = (c.s("repo"), c.s("commit"), c.s("topic"));
        let label = lab_name(c);
        let release = releases
            .list()
            .iter()
            .rev()
            .find(|r| r["repo"] == repo && r["commit"] == sha)
            .unwrap_or(&V::Null);
        let selected = HashSet::<&str>::from_iter(labs::names(&c["targets"]));
        let added = release["additions"][topic]
            .strings()
            .into_iter()
            .filter(|n| selected.contains(n) && first[&(repo, sha, topic)] == c.s("id"))
            .collect::<HashSet<_>>();
        let (n, standard, gaps, extra) = lab_rows(&[c]);
        let mut event = if !added.is_empty() {
            format!("{} newly listed in this topic", added.len())
        } else if release.has("baseline") && c.has("baseline") {
            "Baseline".into()
        } else if !c.has("baseline") {
            "Repeat check".into()
        } else {
            "First check".into()
        };
        if c["outcome"] != "inspected" {
            event += " · Incomplete"
        }
        let mut text = format!(
            "{} · {} of {} named declarations inspected. {} with standard axioms only, {} using sorryAx, {} with other axioms.",
            short(sha, 8),
            n,
            selected.len(),
            standard,
            gaps,
            extra
        );
        if !added.is_empty() {
            let new_rows = c["rows"]
                .list()
                .iter()
                .filter(|r| added.contains(r.s("name")))
                .collect::<Vec<_>>();
            let standard = new_rows
                .iter()
                .filter(|r| r["status"] == "standard")
                .count();
            text += &format!(
                " Of the {} newly listed names, {} were inspected and {standard} used only standard axioms. A rename can appear as an addition.",
                added.len(),
                new_rows.len()
            )
        }
        write!(
            feed,
            r#"<item><title>{}</title><link>{}/labs.html#check-{}</link><guid isPermaLink="true">{}</guid><pubDate>{}</pubDate><description>{}</description></item>"#,
            xml(&format!("{label} · {} · {event}", c.s("title"))),
            xml(base),
            xml(c.s("id")),
            xml(c.s("receipt")),
            timestamp(c.s("checked_at"))?,
            xml(&text)
        )?;
    }
    Ok(feed + "</channel></rss>")
}

fn lab_project(c: &V) -> String {
    let name = lab_name(c);
    let revision = c.s("commit");
    let url = format!(
        "https://github.com/{}/tree/{revision}/{}",
        c.s("repo"),
        c.s("path")
    );
    let by_name = c["rows"]
        .list()
        .iter()
        .map(|r| (r.s("name"), r))
        .collect::<HashMap<_, _>>();
    let total = labs::names(&c["targets"]).len();
    let status = match c.s("outcome") {
        "setup" => "Setup incomplete".into(),
        "build_failed" => "Module build failed".into(),
        "inspection_failed" => "Theorem inspection incomplete".into(),
        "timeout" => "Timed out".into(),
        _ => format!("{} of {total} inspected", by_name.len()),
    };
    let changes = if c.has("baseline") {
        "First observation".to_owned()
    } else {
        format!("{} newly listed here", c["new_names"].list().len())
    };
    let mut details = String::new();
    for (module, names) in c["targets"].pairs() {
        details += &format!(
            r###"<p><a href="{url}/{}.lean">{}</a></p>"###,
            module.replace('.', "/"),
            esc(module)
        );
        for n in names.strings() {
            let row = by_name.get(n);
            let label = match row.map(|r| r.s("status")) {
                Some("standard") => "Standard axioms only",
                Some("gap") => "Uses sorryAx",
                Some("extra_axioms") => "Additional axioms",
                _ => "Not inspected",
            };
            let axioms = row
                .map(|r| {
                    format!(
                        " · {}",
                        esc(fallback(&r["axioms"].strings().join(", "), "No axioms"))
                    )
                })
                .unwrap_or_default();
            let flag = if c["new_names"].strings().contains(&n) {
                " · New in this topic"
            } else {
                ""
            };
            details += &format!("<p><code>{}</code><br>{label}{axioms}{flag}</p>", esc(n))
        }
    }
    format!(
        r###"<article id="check-{}" class="lab-check">
<p class="kicker mono">{name} · {} UTC</p>
<h2>{}</h2>
<p><strong>{status}</strong> · {changes}</p>
<p><a href="{url}">{}</a> · {} · <a href="{}">Build log</a> · <a href="{}">Receipt</a></p>
<details class="technical-panel"><summary>Target modules and theorem names ({total})</summary>{}</details></article>"###,
        c.s("id"),
        esc(short(c.s("checked_at"), 16).replace('T', " ")),
        esc(c.s("title")),
        short(revision, 8),
        esc(c["toolchain"].as_str().unwrap_or("Toolchain unavailable")),
        esc(c.s("run")),
        esc(c.s("receipt")),
        details
    )
}

impl Site<'_> {
    pub(super) fn lab_reports(&self) -> Result<()> {
        let data = labs::load()?;
        let inventory_data = labwatch::load()?;
        let mut known = HashMap::new();
        let mut history = vec![];
        let mut latest: Vec<((&str, &str), usize)> = vec![];
        for check in data["checks"].list() {
            let key = (check.s("repo"), check.s("topic"));
            let baseline = !known.contains_key(&key);
            let previous = known.entry(key).or_insert_with(HashSet::new);
            let declarations = labs::names(&check["targets"]);
            let new_names = if baseline {
                vec![]
            } else {
                declarations
                    .iter()
                    .copied()
                    .filter(|d| !previous.contains(d))
                    .collect::<Vec<_>>()
            };
            previous.extend(declarations);
            let path = format!("lean/v1/labs/{}.json", check.s("id"));
            self.write(&path, crate::dump(check, Some(2), false, false)? + "\n")?;
            let mut row = check.clone();
            row.extend_fields(json!({"baseline":baseline,"new_names":new_names,"receipt":format!("{}/{path}",self.base)}));
            history.push(row);
            let release = &inventory_data["current"][key.0];
            if !release.is_null()
                && (release["targets"].get(key.1).is_none()
                    || check["tree"] != release["tracked"][check.s("path")])
            {
                continue;
            }
            if let Some(pair) = latest.iter_mut().find(|(k, _)| *k == key) {
                pair.1 = history.len() - 1
            } else {
                latest.push((key, history.len() - 1))
            }
        }
        let past = history
            .iter()
            .enumerate()
            .filter(|(i, _)| !latest.iter().any(|(_, j)| i == j))
            .map(|(_, c)| c)
            .collect::<Vec<_>>();
        let mut pending_targets = json!({});
        for (repo, release) in inventory_data["current"].pairs() {
            for (topic, size) in release["targets"].pairs() {
                if !latest.iter().any(|(k, _)| *k == (repo, topic)) {
                    pending_targets[topic] = size.clone()
                }
            }
        }
        let mut current = latest.iter().map(|(_, i)| &history[*i]).collect::<Vec<_>>();
        current.sort_by_key(|c| std::cmp::Reverse(c.s("checked_at")));
        let releases = &inventory_data["history"];
        self.write("labs.xml", lab_feed(&history, releases, self.base)?)?;
        let (inspected, standard, gaps, extra) = lab_rows(&current);
        let selected_count = |checks: &[&V]| {
            checks
                .iter()
                .map(|c| labs::names(&c["targets"]).len())
                .sum::<usize>()
        };
        let targeted = selected_count(&current)
            + pending_targets
                .pairs()
                .map(|(k, _)| pending_targets.n(k))
                .sum::<usize>();
        let totals = json!({"targeted":targeted,"inspected":inspected,"standard":standard,"extra_axioms":extra,"gaps":gaps});
        let mut bars = String::new();
        let mut additions = json!({});
        let mut publishers = json!({});
        for (repo, label) in [(labs::OPENAI, "OpenAI"), (labs::ANTHROPIC, "Anthropic")] {
            let topics = current
                .iter()
                .copied()
                .filter(|c| c["repo"] == repo)
                .collect::<Vec<_>>();
            let release = &inventory_data["current"][repo];
            let expected = &release["targets"];
            let awaiting = expected
                .pairs()
                .filter(|(k, _)| pending_targets.get(k).is_some())
                .map(|(k, _)| expected.n(k))
                .sum::<usize>();
            let selected = awaiting + selected_count(&topics);
            if selected == 0 {
                continue;
            }
            let (n, standard, gaps, extra) = lab_rows(&topics);
            publishers[repo] = json!({"targeted":selected,"inspected":n,"pending":awaiting,"incomplete":selected-awaiting-n,"standard":standard,"gaps":gaps,"extra_axioms":extra});
            if !release.is_null() {
                let d = labwatch::report(release, &json!(current));
                if d.has("targeted") {
                    let comparison = format!(
                        "https://github.com/{repo}/compare/{}...{}",
                        d.s("previous"),
                        d.s("commit")
                    );
                    bars += &format!(
                        r###"<h2 id="{}-release"><a href="{comparison}">{label} · {}</a></h2>
<p>{} newly listed names in scope · {} in compiled modules · {} inspected</p>
<p>{} with standard axioms only, {} using sorryAx, {} with other axioms. {} pending, {} incomplete.</p>
<p>These checks report Lean dependencies. They do not establish that a statement matches its paper. Names can change between releases.</p>{}<h3>All selected {label} results</h3>"###,
                        label.to_lowercase(),
                        short(d.s("commit"), 8),
                        d["targeted"],
                        d["in_compiled_modules"],
                        d["inspected"],
                        d["standard"],
                        d["gap"],
                        d["extra_axioms"],
                        d["pending"],
                        d["incomplete"],
                        release_topics(&d)
                    )
                }
                additions[repo] = d;
            }
            bars += &format!(
                r###"<div id="{}"><strong>{label}</strong><span>{n} of {selected} inspected · {} with standard axioms only</span><progress aria-label="{label} inspection progress" value="{n}" max="{selected}"></progress></div>"###,
                label.to_lowercase(),
                standard
            )
        }
        let dataset = json!({"schema":1,"generated":self.built,"totals":totals,"publishers":publishers,"additions":additions,"releases":releases,"pending":pending_targets,"latest":current,"earlier_receipts":past.iter().rev().map(|c|c.s("receipt")).collect::<Vec<_>>()});
        self.write(
            "lean/v1/labs.json",
            crate::dump(&dataset, Some(2), true, false)? + "\n",
        )?;
        let mut inventory = String::new();
        let mut by_repo = json!({});
        for r in releases.list() {
            by_repo[r.s("repo")] = r.clone()
        }
        for (repo, release) in by_repo.pairs() {
            let sha = release.s("commit");
            let event = if release.has("baseline") {
                "Baseline".to_owned()
            } else {
                format!(
                    "{} added · {} removed",
                    release["added"], release["removed"]
                )
            };
            inventory += &format!(
                r###"<li><a href="https://github.com/{repo}/tree/{sha}">{repo} · {}</a> · {} {} · {event}</li>"###,
                short(sha, 8),
                release["total"],
                release.s("unit")
            )
        }
        let waiting = pending_targets
            .pairs()
            .map(|(topic, _)| topic_name(topic))
            .collect::<Vec<_>>();
        let pending = if waiting.is_empty() {
            String::new()
        } else {
            format!(
                "<p>Awaiting current results for {}.</p>",
                esc(waiting.join(", "))
            )
        };
        let earlier = past
            .iter()
            .rev()
            .map(|c| {
                format!(
                    r###"<li id="check-{}"><a href="{}">{} · {} · {}</a></li>"###,
                    c.s("id"),
                    esc(c.s("receipt")),
                    esc(c.s("title")),
                    short(c.s("commit"), 8),
                    esc(date(c))
                )
            })
            .collect::<String>();
        let archive = if earlier.is_empty() {
            String::new()
        } else {
            format!(
                r###"<details class="technical-panel"><summary>Earlier receipts</summary><ul>{earlier}</ul></details>"###
            )
        };
        let summary = if !current.is_empty() || !waiting.is_empty() {
            format!(
                r###"<section class="source-bars">{}</section>
<dl class="status-counts"><div><dt>Theorems inspected in the latest results</dt><dd>{} of {}</dd></div>
<div><dt>Standard axioms only</dt><dd>{}</dd></div>
<div><dt>Depend on sorryAx</dt><dd>{}</dd></div>
<div><dt>Other additional axioms</dt><dd>{}</dd></div></dl>
<p>A theorem can use any subset of propext, Classical.choice and Quot.sound in the standard group. A build failure leaves the theorem unassessed. These checks do not compare the theorem with the paper or independently replay the kernel.</p>
<p>Counts cover the latest recorded check per topic, separate from the paper catalogue. A new name can reflect a rename. <a href="lean/v1/labs.json">Download the results</a></p>
"###,
                bars, inspected, targeted, standard, gaps, extra
            )
        } else {
            r#"<p>First checks pending. <a href="lean/v1/labs.json">Results JSON</a></p>"#.into()
        };
        let body = format!(
            r###"<div class="wrap insights"><header class="issue-head">
<p class="kicker mono">Independent checks · {}</p><h1>Lab <em>releases.</em></h1>
<p class="lede small">Paperlane builds selected Lean modules from <a href="https://github.com/openai/math">OpenAI</a> and <a href="https://github.com/anthropics/formal-math">Anthropic</a> and asks Lean which axioms each named theorem uses.</p>
<p><a href="labs.xml">Follow lab checks by RSS</a></p></header>
{summary}{pending}{}{archive}
<h2>Release inventory</h2>
<p>The scan counts names in OpenAI’s manifest and top-level project folders at Anthropic. These units differ. Only selected topics enter the build queue automatically.</p>
<ul>{}</ul>
<p><a href="https://github.com/pragyaangaur/paperlane/actions/workflows/lab-releases.yml">Follow the builds on GitHub</a></p></div>"###,
            esc(&self.built),
            current.iter().copied().map(lab_project).collect::<String>(),
            inventory
        );
        self.write("labs.html",self.page("Lab releases · Paperlane",&body,"","Independent checks of named Lean theorems from OpenAI and Anthropic, with pinned commits and axiom lists.","page","labs","labs.html",String::new()))
    }
}
