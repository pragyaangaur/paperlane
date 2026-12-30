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
        out: String::new(),
        indent,
        sorted,
        resolve: None,
    };
    encoder.value(value, 0)?;
    if !ascii || (encoder.out.is_ascii() && !encoder.out.contains('\x7f')) {
        return Ok(encoder.out);
    }
    let mut out = String::with_capacity(encoder.out.len());
    for c in encoder.out.encode_utf16() {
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
        out: String::new(),
        indent: Some(1),
        sorted: false,
        resolve: Some(resolve),
    };
    encoder.value(value, 0)?;
    encoder.out.push('\n');
    Ok(encoder.out)
}
struct Encoder<'a> {
    out: String,
    indent: Option<usize>,
    sorted: bool,
    resolve: Option<&'a Resolve<'a>>,
}
impl Encoder<'_> {
    fn separator(&mut self, depth: usize, comma: bool) {
        if comma {
            self.out.push(',')
        }
        match self.indent {
            Some(usize::MAX) => {
                if comma {
                    self.out.push(' ')
                }
            }
            Some(n) => {
                self.out.push('\n');
                self.out.extend(std::iter::repeat_n(' ', depth * n));
            }
            None => {}
        }
    }
    fn value(&mut self, value: &Value, d: usize) -> Result<()> {
        match value {
            Value::Object(map) => {
                self.out.push('{');
                let mut entries: Vec<_> = map.iter().collect();
                if self.sorted {
                    entries.sort_unstable_by_key(|&(key, _)| key);
                }
                for (i, (k, v)) in entries.into_iter().enumerate() {
                    self.separator(d + 1, i > 0);
                    self.out.push_str(&serde_json::to_string(k)?);
                    self.out
                        .push_str(if self.indent.is_some() { ": " } else { ":" });
                    let field = match self.resolve {
                        Some(resolve) => resolve(d, k, v)?.unwrap_or(v),
                        None => v,
                    };
                    self.value(field, d + 1)?;
                }
                if !map.is_empty() {
                    self.separator(d, false)
                }
                self.out.push('}');
            }
            Value::Array(items) => {
                self.out.push('[');
                for (i, v) in items.iter().enumerate() {
                    self.separator(d + 1, i > 0);
                    self.value(v, d + 1)?
                }
                if !items.is_empty() {
                    self.separator(d, false)
                }
                self.out.push(']');
            }
            Value::Number(n) if n.is_f64() => {
                let s = format!("{:?}", n.as_f64().unwrap());
                if let Some((base, e)) = s.split_once('e') {
                    write!(self.out, "{base}e{:+03}", e.parse::<i32>()?)?
                } else {
                    self.out.push_str(&s)
                }
            }
            _ => self.out.push_str(&serde_json::to_string(value)?),
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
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
