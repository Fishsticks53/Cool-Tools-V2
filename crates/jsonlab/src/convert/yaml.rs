//! YAML ⇄ JSON. Parsing uses yaml-rust2's event parser so anchors, aliases
//! and tags can be rejected (they have no JSON meaning). Plain scalars are
//! resolved with the YAML 1.2 core schema. Output is our own deterministic
//! emitter: block style, double-quoted strings, 2-space indent.

use crate::format::quote;
use crate::value::{Number, Value, is_json_number};
use yaml_rust2::parser::{Event, MarkedEventReceiver, Parser};
use yaml_rust2::scanner::{Marker, TScalarStyle};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YamlError(pub String);

impl std::fmt::Display for YamlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for YamlError {}

enum Frame {
    Seq(Vec<Value>),
    Map(Vec<(String, Value)>, Option<String>),
}

struct Builder {
    stack: Vec<Frame>,
    docs: Vec<Value>,
    error: Option<YamlError>,
}

impl Builder {
    fn fail(&mut self, msg: String, mark: Marker) {
        if self.error.is_none() {
            self.error = Some(YamlError(format!(
                "{msg} (line {}, column {})",
                mark.line(),
                mark.col() + 1
            )));
        }
    }

    fn push_value(&mut self, v: Value, mark: Marker) {
        match self.stack.last_mut() {
            None => self.docs.push(v),
            Some(Frame::Seq(items)) => items.push(v),
            Some(Frame::Map(entries, pending)) => match pending.take() {
                None => {
                    let key = match v {
                        Value::String(s) => s,
                        Value::Number(n) => n.as_str().to_string(),
                        Value::Bool(b) => b.to_string(),
                        Value::Null => "null".to_string(),
                        _ => {
                            return self
                                .fail("Only text keys can be converted to JSON".into(), mark);
                        }
                    };
                    if entries.iter().any(|(k, _)| *k == key) {
                        let msg = format!("Duplicate key \"{key}\"");
                        return self.fail(msg, mark);
                    }
                    *pending = Some(key);
                }
                Some(key) => entries.push((key, v)),
            },
        }
    }
}

impl MarkedEventReceiver for Builder {
    fn on_event(&mut self, ev: Event, mark: Marker) {
        if self.error.is_some() {
            return;
        }
        match ev {
            Event::Alias(_) => self.fail(
                "YAML anchors and aliases are not supported for JSON conversion".into(),
                mark,
            ),
            Event::Scalar(_, _, anchor, _)
            | Event::SequenceStart(anchor, _)
            | Event::MappingStart(anchor, _)
                if anchor > 0 =>
            {
                self.fail(
                    "YAML anchors and aliases are not supported for JSON conversion".into(),
                    mark,
                )
            }
            Event::Scalar(_, _, _, Some(_))
            | Event::SequenceStart(_, Some(_))
            | Event::MappingStart(_, Some(_)) => self.fail(
                "YAML custom tags are not supported for JSON conversion".into(),
                mark,
            ),
            Event::Scalar(text, style, _, None) => match resolve_scalar(&text, style) {
                Ok(v) => self.push_value(v, mark),
                Err(msg) => self.fail(msg, mark),
            },
            Event::SequenceStart(..) => self.stack.push(Frame::Seq(Vec::new())),
            Event::MappingStart(..) => self.stack.push(Frame::Map(Vec::new(), None)),
            Event::SequenceEnd | Event::MappingEnd => {
                let v = match self.stack.pop() {
                    Some(Frame::Seq(items)) => Value::Array(items),
                    Some(Frame::Map(entries, _)) => Value::Object(entries),
                    None => return,
                };
                self.push_value(v, mark);
            }
            _ => {}
        }
    }
}

/// YAML 1.2 core schema resolution for plain scalars; quoted and block
/// scalars are always strings.
fn resolve_scalar(text: &str, style: TScalarStyle) -> Result<Value, String> {
    if style != TScalarStyle::Plain {
        return Ok(Value::String(text.to_string()));
    }
    match text {
        "" | "~" | "null" | "Null" | "NULL" => return Ok(Value::Null),
        "true" | "True" | "TRUE" => return Ok(Value::Bool(true)),
        "false" | "False" | "FALSE" => return Ok(Value::Bool(false)),
        ".inf" | ".Inf" | ".INF" | "+.inf" | "+.Inf" | "+.INF" | "-.inf" | "-.Inf" | "-.INF"
        | ".nan" | ".NaN" | ".NAN" => {
            return Err(format!(
                "\"{text}\" (infinity or NaN) has no JSON equivalent"
            ));
        }
        _ => {}
    }
    if is_json_number(text) {
        return Ok(Value::num(text));
    }
    let unsigned = text.strip_prefix('+').unwrap_or(text);
    if unsigned != text && is_json_number(unsigned) {
        return Ok(Value::num(unsigned));
    }
    if let Some(hex) = text.strip_prefix("0x")
        && !hex.is_empty()
        && hex.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return u128::from_str_radix(hex, 16)
            .map(|n| Value::num(&n.to_string()))
            .map_err(|_| format!("\"{text}\" is too large"));
    }
    if let Some(oct) = text.strip_prefix("0o")
        && !oct.is_empty()
        && oct.bytes().all(|b| (b'0'..=b'7').contains(&b))
    {
        return u128::from_str_radix(oct, 8)
            .map(|n| Value::num(&n.to_string()))
            .map_err(|_| format!("\"{text}\" is too large"));
    }
    // Core-schema floats that JSON spells differently, such as "1." or ".5".
    if is_yaml_float(text)
        && let Ok(f) = text.parse::<f64>()
        && let Some(n) = Number::from_f64(f)
    {
        return Ok(Value::Number(n));
    }
    // A plain scalar with leading zeros such as "007" is an integer in YAML 1.2.
    if let Some(digits) = unsigned.strip_prefix('0')
        && !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
    {
        let trimmed = unsigned.trim_start_matches('0');
        let lit = if text.starts_with('-') {
            format!("-{trimmed}")
        } else {
            trimmed.to_string()
        };
        return Ok(Value::num(if trimmed.is_empty() { "0" } else { &lit }));
    }
    Ok(Value::String(text.to_string()))
}

/// `[-+]? ( \. [0-9]+ | [0-9]+ ( \. [0-9]* )? ) ( [eE] [-+]? [0-9]+ )?`
fn is_yaml_float(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    if matches!(b.first(), Some(b'+' | b'-')) {
        i += 1;
    }
    let int_start = i;
    while b.get(i).is_some_and(u8::is_ascii_digit) {
        i += 1;
    }
    let had_int = i > int_start;
    if b.get(i) == Some(&b'.') {
        i += 1;
        let fs = i;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        if !had_int && i == fs {
            return false;
        }
    } else if !had_int {
        return false;
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(b.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        let es = i;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        if i == es {
            return false;
        }
    }
    i == b.len()
}

/// Parses one YAML document into JSON.
pub fn yaml_to_json(text: &str) -> Result<Value, YamlError> {
    let mut b = Builder {
        stack: Vec::new(),
        docs: Vec::new(),
        error: None,
    };
    let mut parser = Parser::new_from_str(text);
    parser
        .load(&mut b, true)
        .map_err(|e| YamlError(format!("YAML syntax error: {e}")))?;
    if let Some(e) = b.error {
        return Err(e);
    }
    match b.docs.len() {
        0 => Ok(Value::Null),
        1 => Ok(b.docs.pop().unwrap_or(Value::Null)),
        n => Err(YamlError(format!(
            "The YAML has {n} documents; only one can be converted to JSON"
        ))),
    }
}

const RESERVED: &[&str] = &[
    "true", "false", "null", "yes", "no", "on", "off", "y", "n", "~",
];

fn yaml_key(k: &str) -> String {
    let plain = k
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        && !RESERVED.contains(&k.to_ascii_lowercase().as_str());
    if plain { k.to_string() } else { quote(k) }
}

fn scalar(v: &Value) -> Option<String> {
    match v {
        Value::Null => Some("null".into()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Number(n) => Some(n.as_str().to_string()),
        Value::String(s) => Some(quote(s)),
        Value::Array(a) if a.is_empty() => Some("[]".into()),
        Value::Object(o) if o.is_empty() => Some("{}".into()),
        _ => None,
    }
}

fn emit(v: &Value, indent: usize, out: &mut Vec<String>) {
    let pad = " ".repeat(indent);
    match v {
        Value::Object(entries) => {
            for (k, child) in entries {
                match scalar(child) {
                    Some(s) => out.push(format!("{pad}{}: {s}", yaml_key(k))),
                    None => {
                        out.push(format!("{pad}{}:", yaml_key(k)));
                        emit(child, indent + 2, out);
                    }
                }
            }
        }
        Value::Array(items) => {
            for child in items {
                match scalar(child) {
                    Some(s) => out.push(format!("{pad}- {s}")),
                    None => {
                        let start = out.len();
                        emit(child, indent + 2, out);
                        // Put the first line of the nested block after "- ".
                        let first = &out[start][indent + 2..];
                        out[start] = format!("{pad}- {first}");
                    }
                }
            }
        }
        other => out.push(format!("{pad}{}", scalar(other).unwrap_or_default())),
    }
}

/// Converts JSON to YAML (no trailing newline).
pub fn json_to_yaml(v: &Value) -> String {
    if let Some(s) = scalar(v) {
        return s;
    }
    let mut lines = Vec::new();
    emit(v, 0, &mut lines);
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    #[test]
    fn json_to_clean_yaml() {
        let v = parse(r#"{"name":"Cool Tools","version":2,"active":true,"tags":["offline","local-first"],"config":{"port":8765,"host":"127.0.0.1"}}"#).unwrap();
        let y = json_to_yaml(&v);
        for want in [
            "name: \"Cool Tools\"",
            "version: 2",
            "active: true",
            "tags:",
            "  - \"offline\"",
            "  - \"local-first\"",
            "config:",
            "  port: 8765",
        ] {
            assert!(y.contains(want), "missing {want:?} in\n{y}");
        }
    }

    #[test]
    fn round_trips() {
        for t in [
            r#"{"title":"Document","count":5,"ratio":3.14,"enabled":false,"items":["first","second"],"nested":{"desc":"hello world","valid":true}}"#,
            r#"[{"a":1,"b":[1,[2,3],{"c":null}]},[],{},"x: y","multi\nline","true","123"]"#,
            r#"{"weird key":1,"true":2,"":3,"-x":4,"big":123456789012345678901234567890}"#,
            r#"[[[1]], [{"k": [{"z": 1}]}]]"#,
        ] {
            let v = parse(t).unwrap();
            let y = json_to_yaml(&v);
            assert_eq!(yaml_to_json(&y).unwrap(), v, "yaml was:\n{y}");
        }
    }

    #[test]
    fn empty_structures_and_null() {
        assert_eq!(json_to_yaml(&parse("{}").unwrap()), "{}");
        assert_eq!(json_to_yaml(&parse("[]").unwrap()), "[]");
        assert_eq!(yaml_to_json("{}").unwrap(), parse("{}").unwrap());
        assert_eq!(yaml_to_json("[]").unwrap(), parse("[]").unwrap());
        let v = parse(r#"{"value":null}"#).unwrap();
        let y = json_to_yaml(&v);
        assert!(y.contains("value: null"));
        assert_eq!(yaml_to_json(&y).unwrap(), v);
    }

    #[test]
    fn rejects_anchors_tags_and_duplicates() {
        assert!(
            yaml_to_json("a: &value 1\nb: *value")
                .unwrap_err()
                .0
                .contains("anchors")
        );
        assert!(
            yaml_to_json("value: !custom 1")
                .unwrap_err()
                .0
                .contains("tags")
        );
        assert!(
            yaml_to_json("a: 1\na: 2")
                .unwrap_err()
                .0
                .contains("Duplicate")
        );
        assert!(yaml_to_json("a: .inf").is_err());
        assert!(yaml_to_json("a: [1, 2").is_err());
        assert!(
            yaml_to_json("a: 1\n---\nb: 2")
                .unwrap_err()
                .0
                .contains("documents")
        );
    }

    #[test]
    fn core_schema_scalars() {
        let v = yaml_to_json(
            "a: ~\nb: True\nc: 0x1F\nd: 0o17\ne: +5\nf: 1.\ng: .5\nh: 'quoted 1'\ni: yes\nj: 007",
        )
        .unwrap();
        assert_eq!(
            crate::format::minify(&v),
            r#"{"a":null,"b":true,"c":31,"d":15,"e":5,"f":1,"g":0.5,"h":"quoted 1","i":"yes","j":7}"#
        );
    }
}
