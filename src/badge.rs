//! Static badges and shields.io endpoints for project checks.
use serde_json::{Value, json};

pub const LEFT: &str = "Paperlane Lean";

fn text_width(text: &str) -> usize {
    text.chars()
        .map(|c| match c {
            _ if "fijlrtI.,:;'!|() ".contains(c) => 3.6,
            _ if "mwMW@%".contains(c) => 10.0,
            _ if c.is_uppercase() || c.is_numeric() => 7.6,
            _ => 6.6,
        })
        .sum::<f64>()
        .round_ties_even() as usize
}

fn colours(r: &Value) -> (&'static str, &'static str) {
    match r["status"].as_str().unwrap_or_default() {
        "builds" => ("#c8f53c", "#111210"),
        "sorry" => ("#f5d63c", "#111210"),
        "fails" => ("#d9534f", "#ffffff"),
        _ => ("#8a8a85", "#ffffff"),
    }
}

pub fn value(r: &Value) -> String {
    if r["custom_build_requirement"]
        .as_object()
        .is_some_and(|v| !v.is_empty())
    {
        return "setup required".into();
    }
    let custom = &r["custom_build"];
    if custom["scope"] == "partial" && custom["outcome"] == "passed" {
        return "partial check".into();
    }
    let n = r["sorries"].as_u64().unwrap_or(0);
    match r["status"].as_str().unwrap_or_default() {
        "builds" => "builds".into(),
        "sorry" if n == 0 && r["depends_on_sorry"] == true => "builds, sorryAx".into(),
        "sorry" => format!("builds, {n} sorry"),
        "fails" => "fails".into(),
        "timeout" => "too large".into(),
        _ => "not checked".into(),
    }
}

pub fn endpoint(r: &Value) -> Value {
    json!({"schemaVersion":1,"label":LEFT,"message":value(r),"color":colours(r).0.trim_start_matches('#')})
}

pub fn svg(r: &Value) -> String {
    let right = value(r);
    let (bg, fg) = colours(r);
    let lw = text_width(LEFT) + 12;
    let rw = text_width(&right) + 12;
    let w = lw + rw;
    let title = format!("{LEFT}: {right}");
    let x1 = lw as f64 / 2.;
    let x2 = lw as f64 + rw as f64 / 2.;
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="20" role="img" aria-label="{title}">
<title>{title}</title>
<clipPath id="r"><rect width="{w}" height="20" rx="3"/></clipPath>
<g clip-path="url(#r)"><rect width="{lw}" height="20" fill="#111210"/><rect x="{lw}" width="{rw}" height="20" fill="{bg}"/></g>
<g font-family="Verdana,Geneva,DejaVu Sans,sans-serif" font-size="11" text-anchor="middle">
<text x="{x1:.1}" y="14" fill="#fdfdfc">{LEFT}</text>
<text x="{x2:.1}" y="14" fill="{fg}">{right}</text>
</g>
</svg>
"##
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn badge_scope_and_gaps() {
        for (input, expected) in [
            (
                json!({"status":"sorry","depends_on_sorry":true}),
                "builds, sorryAx",
            ),
            (json!({"status":"sorry","sorries":3}), "builds, 3 sorry"),
            (
                json!({"status":"error","custom_build":{"scope":"partial","outcome":"passed"}}),
                "partial check",
            ),
            (
                json!({"status":"error","custom_build_requirement":{"description":"verify separately"}}),
                "setup required",
            ),
            (json!({"status":"timeout"}), "too large"),
        ] {
            assert_eq!(endpoint(&input)["message"], expected);
            assert!(svg(&input).contains(&format!("<title>{LEFT}: {expected}</title>")));
        }
    }
}
