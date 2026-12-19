//! TOML ⇄ JSON. TOML has no null and a TOML document must be a table, so
//! those are rejected with a clear reason. Numbers that TOML can't hold
//! exactly (beyond 64-bit integers, or decimals that a 64-bit float would
//! round) are rejected rather than silently changed.

use crate::value::{Number, Value};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TomlError(pub String);

impl std::fmt::Display for TomlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for TomlError {}

fn find_null(v: &Value, path: &str) -> Option<String> {
    match v {
        Value::Null => Some(if path.is_empty() {
            "/".into()
        } else {
            path.into()
        }),
        Value::Array(items) => items
            .iter()
            .enumerate()
            .find_map(|(i, x)| find_null(x, &format!("{path}/{i}"))),
        Value::Object(e) => e
            .iter()
            .find_map(|(k, x)| find_null(x, &format!("{path}/{}", crate::pointer::escape(k)))),
        _ => None,
    }
}

/// Says whether `v` can be written as TOML without losing anything, and why not.
pub fn check_representable(v: &Value) -> Result<(), TomlError> {
    if !v.is_object() {
        return Err(TomlError(
            "TOML root must be a table (object). Bare values and root arrays can't be represented."
                .into(),
        ));
    }
    if let Some(p) = find_null(v, "") {
        return Err(TomlError(format!(
            "TOML does not support null values; found null at path {p}."
        )));
    }
    to_toml_value(v, "").map(|_| ())
}

fn to_toml_value(v: &Value, path: &str) -> Result<toml::Value, TomlError> {
    Ok(match v {
        Value::Null => {
            return Err(TomlError(format!(
                "TOML does not support null values; found null at path {path}."
            )));
        }
        Value::Bool(b) => toml::Value::Boolean(*b),
        Value::String(s) => toml::Value::String(s.clone()),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                toml::Value::Integer(i)
            } else if n.is_integer_literal() {
                return Err(TomlError(format!(
                    "The number {} at path {} is too large for TOML (64-bit integers only).",
                    n.as_str(),
                    if path.is_empty() { "/" } else { path }
                )));
            } else {
                let f = n.as_f64();
                let exact = Number::from_f64(f).is_some_and(|back| back == *n);
                if !exact {
                    return Err(TomlError(format!(
                        "The number {} at path {} can't be stored exactly in TOML.",
                        n.as_str(),
                        if path.is_empty() { "/" } else { path }
                    )));
                }
                toml::Value::Float(f)
            }
        }
        Value::Array(items) => toml::Value::Array(
            items
                .iter()
                .enumerate()
                .map(|(i, x)| to_toml_value(x, &format!("{path}/{i}")))
                .collect::<Result<_, _>>()?,
        ),
        Value::Object(entries) => {
            let mut t = toml::Table::new();
            for (k, x) in entries {
                t.insert(
                    k.clone(),
                    to_toml_value(x, &format!("{path}/{}", crate::pointer::escape(k)))?,
                );
            }
            toml::Value::Table(t)
        }
    })
}

/// Converts a JSON object to TOML text.
pub fn json_to_toml(v: &Value) -> Result<String, TomlError> {
    check_representable(v)
        .map_err(|e| TomlError(format!("Lossless conversion rejected: {}", e.0)))?;
    let toml::Value::Table(t) = to_toml_value(v, "")? else {
        return Err(TomlError("TOML root must be a table (object).".into()));
    };
    toml::to_string(&t).map_err(|e| TomlError(format!("Couldn't write TOML: {e}")))
}

fn from_toml_value(v: &toml::Value, path: &str) -> Result<Value, TomlError> {
    Ok(match v {
        toml::Value::String(s) => Value::String(s.clone()),
        toml::Value::Integer(i) => Value::int(*i),
        toml::Value::Float(f) => Value::Number(Number::from_f64(*f).ok_or_else(|| {
            TomlError(format!(
                "Infinity or NaN at path {path} has no JSON equivalent"
            ))
        })?),
        toml::Value::Boolean(b) => Value::Bool(*b),
        toml::Value::Datetime(_) => {
            return Err(TomlError(format!(
                "Date/time values are not valid JSON at path {}",
                if path.is_empty() { "/" } else { path }
            )));
        }
        toml::Value::Array(items) => Value::Array(
            items
                .iter()
                .enumerate()
                .map(|(i, x)| from_toml_value(x, &format!("{path}/{i}")))
                .collect::<Result<_, _>>()?,
        ),
        toml::Value::Table(t) => Value::Object(
            t.iter()
                .map(|(k, x)| {
                    Ok((
                        k.clone(),
                        from_toml_value(x, &format!("{path}/{}", crate::pointer::escape(k)))?,
                    ))
                })
                .collect::<Result<_, TomlError>>()?,
        ),
    })
}

/// Parses TOML into JSON. Date/time values and NaN/infinity are rejected.
pub fn toml_to_json(text: &str) -> Result<Value, TomlError> {
    let table: toml::Table = text
        .parse()
        .map_err(|e: toml::de::Error| TomlError(format!("TOML syntax error: {}", e.message())))?;
    from_toml_value(&toml::Value::Table(table), "")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    #[test]
    fn root_must_be_a_table() {
        for t in ["\"string\"", "123", "[1,2]", "null"] {
            assert!(check_representable(&parse(t).unwrap()).is_err(), "{t}");
        }
    }

    #[test]
    fn nulls_are_rejected_with_path() {
        let v = parse(r#"{"app":"Cool Tools","author":null}"#).unwrap();
        let e = check_representable(&v).unwrap_err();
        assert!(e.0.contains("null") && e.0.contains("/author"), "{e}");
        assert!(json_to_toml(&v).unwrap_err().0.contains("null"));
    }

    #[test]
    fn writes_expected_toml() {
        let v = parse(r#"{"title":"Cool Tools","version":2,"active":true,"items":["one","two"],"server":{"host":"127.0.0.1","port":8765}}"#).unwrap();
        check_representable(&v).unwrap();
        let t = json_to_toml(&v).unwrap();
        for want in [
            "title = \"Cool Tools\"",
            "version = 2",
            "active = true",
            "items = [\"one\", \"two\"]",
            "[server]",
            "host = \"127.0.0.1\"",
            "port = 8765",
        ] {
            assert!(t.contains(want), "missing {want:?} in\n{t}");
        }
    }

    #[test]
    fn round_trips() {
        for t in [
            r#"{"name":"Cool Tools","version":2,"beta":false,"tags":["agent","sync"],"database":{"driver":"sqlite","threads":4}}"#,
            r#"{"service-name":"Cool Tools","workers":[{"id":1,"enabled":true},{"id":2,"enabled":false}]}"#,
            r#"{"ratio":3.14,"neg":-0.5,"mixed":[1,"a",true]}"#,
        ] {
            let v = parse(t).unwrap();
            let toml_text = json_to_toml(&v).unwrap();
            assert!(toml_to_json(&toml_text).unwrap().same_as(&v), "{toml_text}");
        }
    }

    #[test]
    fn inexact_numbers_are_rejected_not_rounded() {
        assert!(
            json_to_toml(&parse(r#"{"n":123456789012345678901234567890}"#).unwrap())
                .unwrap_err()
                .0
                .contains("too large")
        );
        assert!(
            json_to_toml(&parse(r#"{"n":0.10000000000000000001}"#).unwrap())
                .unwrap_err()
                .0
                .contains("exactly")
        );
    }

    #[test]
    fn rejects_dates_and_bad_syntax() {
        assert!(
            toml_to_json("when = 1979-05-27T07:32:00Z")
                .unwrap_err()
                .0
                .contains("Date")
        );
        assert!(toml_to_json("a = ").is_err());
    }
}
