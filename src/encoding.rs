//! Bytes are part of the evidence API. Match the historical JSON layout,
//! including UTF-16 escapes, number formatting, whitespace and final newline.
use anyhow::Result;
use serde_json::Value;
use std::fmt::Write;

pub fn pretty(value: &Value) -> Result<String> {
    Ok(dump(value, Some(1), false, false)? + "\n")
}
pub fn canonical(value: &Value) -> Result<String> {
    Ok(dump(value, Some(1), false, true)? + "\n")
}
pub fn spaced(value: &Value) -> String {
    dump(value, Some(usize::MAX), false, false).expect("serialize JSON value")
}

pub fn dump(value: &Value, indent: Option<usize>, ascii: bool, sorted: bool) -> Result<String> {
    let mut encoder = Encoder {
        out: Vec::new(),
        indent,
        sorted,
        resolve: None,
    };
    encoder.value(value, 0)?;
    let text = String::from_utf8(encoder.out)?;
    if !ascii || (text.is_ascii() && !text.contains('\x7f')) {
        return Ok(text);
    }
    let mut out = String::with_capacity(text.len());
    for c in text.encode_utf16() {
        if c < 127 {
            out.push(c as u8 as char)
        } else {
            write!(out, "\\u{c:04x}")?
        }
    }
    Ok(out)
}
// A large field shared across rows can be borrowed at serialization time.
// The callback receives the nesting level, field name and local value.
type Resolve<'a> = dyn Fn(usize, &str, &Value) -> Result<Option<&'a Value>> + 'a;
pub(crate) fn pretty_resolved<'a>(value: &Value, resolve: &'a Resolve<'a>) -> Result<String> {
    let mut encoder = Encoder {
        out: Vec::new(),
        indent: Some(1),
        sorted: false,
        resolve: Some(resolve),
    };
    encoder.value(value, 0)?;
    encoder.out.push(b'\n');
    Ok(String::from_utf8(encoder.out)?)
}
struct Encoder<'a> {
    out: Vec<u8>,
    indent: Option<usize>,
    sorted: bool,
    resolve: Option<&'a Resolve<'a>>,
}
impl Encoder<'_> {
    fn separator(&mut self, depth: usize, comma: bool) {
        if comma {
            self.out.push(b',')
        }
        match self.indent {
            Some(usize::MAX) => {
                if comma {
                    self.out.push(b' ')
                }
            }
            Some(n) => {
                self.out.push(b'\n');
                self.out.resize(self.out.len() + depth * n, b' ');
            }
            None => {}
        }
    }
    fn members<'a>(
        &mut self,
        fields: impl Iterator<Item = (&'a String, &'a Value)>,
        depth: usize,
    ) -> Result<()> {
        self.out.push(b'{');
        let mut comma = false;
        for (key, original) in fields {
            self.separator(depth + 1, comma);
            comma = true;
            serde_json::to_writer(&mut self.out, key)?;
            self.out.push(b':');
            if self.indent.is_some() {
                self.out.push(b' ');
            }
            let field = match self.resolve {
                Some(resolve) => resolve(depth, key, original)?.unwrap_or(original),
                None => original,
            };
            self.value(field, depth + 1)?;
        }
        if comma {
            self.separator(depth, false);
        }
        self.out.push(b'}');
        Ok(())
    }
    fn sorted_object<'a>(
        &mut self,
        fields: impl Iterator<Item = (&'a String, &'a Value)>,
        depth: usize,
    ) -> Result<()> {
        let mut entries: Vec<_> = fields.collect();
        entries.sort_unstable_by_key(|&(key, _)| key);
        self.members(entries.into_iter(), depth)
    }
    fn value(&mut self, value: &Value, d: usize) -> Result<()> {
        match value {
            Value::Object(map) if self.sorted => self.sorted_object(map.iter(), d)?,
            Value::Object(map) => self.members(map.iter(), d)?,
            Value::Array(items) => {
                self.out.push(b'[');
                for (i, v) in items.iter().enumerate() {
                    self.separator(d + 1, i > 0);
                    self.value(v, d + 1)?
                }
                if !items.is_empty() {
                    self.separator(d, false)
                }
                self.out.push(b']');
            }
            Value::Number(n) if n.is_f64() => {
                let s = format!("{:?}", n.as_f64().unwrap());
                if let Some((base, e)) = s.split_once('e') {
                    self.out
                        .extend_from_slice(format!("{base}e{:+03}", e.parse::<i32>()?).as_bytes())
                } else {
                    self.out.extend_from_slice(s.as_bytes())
                }
            }
            _ => serde_json::to_writer(&mut self.out, value)?,
        }
        Ok(())
    }
}

/// Encode the immutable envelope in canonical key order. Borrow the result
/// so that historical summaries never copy the full nested proof report.
pub(crate) fn evidence(repo: &str, result: &Value, kind: &str) -> Result<String> {
    let mut encoder = Encoder {
        out: Vec::new(),
        indent: Some(1),
        sorted: true,
        resolve: None,
    };
    encoder.out.extend_from_slice(b"{\n \"kind\": ");
    serde_json::to_writer(&mut encoder.out, kind)?;
    encoder.out.extend_from_slice(b",\n \"repo\": ");
    serde_json::to_writer(&mut encoder.out, repo)?;
    encoder.out.extend_from_slice(b",\n \"result\": ");
    if let Some(map) = result.as_object() {
        encoder.sorted_object(
            map.iter()
                .filter(|(k, _)| !matches!(k.as_str(), "evidence" | "long_tried")),
            1,
        )?;
    } else {
        encoder.value(result, 1)?;
    }
    encoder.out.extend_from_slice(b",\n \"schema\": 1\n}\n");
    Ok(String::from_utf8(encoder.out)?)
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn borrowed_receipt_matches_the_historical_canonical_envelope() -> Result<()> {
        for kind in ["build-result", "historical-summary"] {
            for input in [
                json!({"evidence":{"rows":["large report"]},"long_tried":true}),
                json!({"z":"∀\n🙂","a":[1e-6,{"long_tried":true,"evidence":1}],"long_tried":false}),
                json!({"evidence":null,"status":"builds","commit":"abc"}),
                Value::Null,
            ] {
                let mut result = input.clone();
                if let Some(obj) = result.as_object_mut() {
                    obj.shift_remove("evidence");
                    obj.shift_remove("long_tried");
                }
                let repo = "Author/Example";
                let old = json!({"repo":repo,"result":result,"schema":1,"kind":kind});
                assert_eq!(evidence(repo, &input, kind)?, canonical(&old)?);
            }
        }
        Ok(())
    }
    #[test]
    fn historical_formats() {
        let v = json!({"z":[1e-6,"∀🙂",{}],"a":true});
        assert_eq!(spaced(&v), r#"{"z": [1e-06, "∀🙂", {}], "a": true}"#);
        assert_eq!(
            dump(&v, None, true, true).unwrap(),
            r#"{"a":true,"z":[1e-06,"\u2200\ud83d\ude42",{}]}"#
        );
        assert_eq!(
            canonical(&v).unwrap(),
            "{\n \"a\": true,\n \"z\": [\n  1e-06,\n  \"∀🙂\",\n  {}\n ]\n}\n"
        );
    }
}
