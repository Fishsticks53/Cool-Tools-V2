//! Serialising values: pretty (2-space indent) and minified, with the same
//! string escaping as JavaScript's `JSON.stringify`.

use crate::value::Value;

/// Pretty JSON with the given indent width. No trailing newline (saving to a
/// file adds one).
pub fn pretty(v: &Value, indent: usize) -> String {
    let mut out = String::new();
    write_value(&mut out, v, Some(indent), 0);
    out
}

/// Compact single-line JSON.
pub fn minify(v: &Value) -> String {
    let mut out = String::new();
    write_value(&mut out, v, None, 0);
    out
}

/// Appends `s` as a JSON string literal.
pub fn write_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    write_string(&mut out, s);
    out
}

fn newline(out: &mut String, indent: Option<usize>, level: usize) {
    if let Some(n) = indent {
        out.push('\n');
        out.extend(std::iter::repeat_n(' ', n * level));
    }
}

fn write_value(out: &mut String, v: &Value, indent: Option<usize>, level: usize) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(n.as_str()),
        Value::String(s) => write_string(out, s),
        Value::Array(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                newline(out, indent, level + 1);
                write_value(out, item, indent, level + 1);
            }
            newline(out, indent, level);
            out.push(']');
        }
        Value::Object(entries) => {
            if entries.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push('{');
            for (i, (k, item)) in entries.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                newline(out, indent, level + 1);
                write_string(out, k);
                out.push(':');
                if indent.is_some() {
                    out.push(' ');
                }
                write_value(out, item, indent, level + 1);
            }
            newline(out, indent, level);
            out.push('}');
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    #[test]
    fn pretty_uses_two_spaces() {
        let v = parse(r#"{"a":1,"b":[2,3]}"#).unwrap();
        assert_eq!(
            pretty(&v, 2),
            "{\n  \"a\": 1,\n  \"b\": [\n    2,\n    3\n  ]\n}"
        );
    }

    #[test]
    fn pretty_primitives() {
        assert_eq!(pretty(&Value::int(42), 2), "42");
        assert_eq!(pretty(&Value::str("str"), 2), "\"str\"");
        assert_eq!(pretty(&Value::Null, 2), "null");
        assert_eq!(pretty(&parse("{}").unwrap(), 2), "{}");
        assert_eq!(pretty(&parse("[]").unwrap(), 2), "[]");
    }

    #[test]
    fn minify_nested() {
        let v = parse(
            r#"{ "name": "Cool Tools", "version": 2, "active": true, "items": [1, null, {"key": "val"}] }"#,
        )
        .unwrap();
        assert_eq!(
            minify(&v),
            r#"{"name":"Cool Tools","version":2,"active":true,"items":[1,null,{"key":"val"}]}"#
        );
    }

    #[test]
    fn escaping_matches_json_stringify() {
        assert_eq!(quote("a\"b\\c\n\t\u{1}/é"), r#""a\"b\\c\n\t\u0001/é""#);
    }

    #[test]
    fn exact_numbers_survive_formatting() {
        let text = r#"{"big":123456789012345678901234567890,"f":1.10,"e":1E+2}"#;
        let v = parse(text).unwrap();
        assert_eq!(minify(&v), text);
    }
}
