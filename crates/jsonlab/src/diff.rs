//! Structural diff by RFC 6901 pointer. Arrays compare by index; object key
//! order is ignored; numbers compare by exact numeric value.

use crate::pointer::escape;
use crate::value::Value;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiffKind {
    Added,
    Removed,
    Changed,
    TypeChanged,
}

impl DiffKind {
    pub fn label(self) -> &'static str {
        match self {
            DiffKind::Added => "added",
            DiffKind::Removed => "removed",
            DiffKind::Changed => "changed",
            DiffKind::TypeChanged => "type changed",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DiffItem {
    pub kind: DiffKind,
    pub path: String,
    pub old: Option<Value>,
    pub new: Option<Value>,
}

/// Lists the differences from `left` to `right`.
pub fn diff(left: &Value, right: &Value) -> Vec<DiffItem> {
    let mut out = Vec::new();
    walk(left, right, String::new(), &mut out);
    out
}

fn walk(a: &Value, b: &Value, path: String, out: &mut Vec<DiffItem>) {
    match (a, b) {
        (Value::Object(ae), Value::Object(be)) => {
            let bmap: HashMap<&str, &Value> = be.iter().map(|(k, v)| (k.as_str(), v)).collect();
            let amap: HashMap<&str, &Value> = ae.iter().map(|(k, v)| (k.as_str(), v)).collect();
            for (k, v) in ae {
                if !bmap.contains_key(k.as_str()) {
                    out.push(DiffItem {
                        kind: DiffKind::Removed,
                        path: format!("{path}/{}", escape(k)),
                        old: Some(v.clone()),
                        new: None,
                    });
                }
            }
            for (k, v) in be {
                if !amap.contains_key(k.as_str()) {
                    out.push(DiffItem {
                        kind: DiffKind::Added,
                        path: format!("{path}/{}", escape(k)),
                        old: None,
                        new: Some(v.clone()),
                    });
                }
            }
            for (k, va) in ae {
                if let Some(vb) = bmap.get(k.as_str()) {
                    walk(va, vb, format!("{path}/{}", escape(k)), out);
                }
            }
        }
        (Value::Array(aa), Value::Array(ba)) => {
            for i in 0..aa.len().max(ba.len()) {
                let sub = format!("{path}/{i}");
                match (aa.get(i), ba.get(i)) {
                    (Some(x), Some(y)) => walk(x, y, sub, out),
                    (Some(x), None) => out.push(DiffItem {
                        kind: DiffKind::Removed,
                        path: sub,
                        old: Some(x.clone()),
                        new: None,
                    }),
                    (None, Some(y)) => out.push(DiffItem {
                        kind: DiffKind::Added,
                        path: sub,
                        old: None,
                        new: Some(y.clone()),
                    }),
                    (None, None) => {}
                }
            }
        }
        _ if a.type_name() != b.type_name() => out.push(DiffItem {
            kind: DiffKind::TypeChanged,
            path,
            old: Some(a.clone()),
            new: Some(b.clone()),
        }),
        _ if a == b => {}
        _ => out.push(DiffItem {
            kind: DiffKind::Changed,
            path,
            old: Some(a.clone()),
            new: Some(b.clone()),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    fn d(a: &str, b: &str) -> Vec<DiffItem> {
        diff(&parse(a).unwrap(), &parse(b).unwrap())
    }

    fn item(kind: DiffKind, path: &str, old: Option<&str>, new: Option<&str>) -> DiffItem {
        DiffItem {
            kind,
            path: path.into(),
            old: old.map(|t| parse(t).unwrap()),
            new: new.map(|t| parse(t).unwrap()),
        }
    }

    #[test]
    fn identical_is_empty() {
        assert!(
            d(
                r#"{"a":1,"b":[2,3],"c":{"d":"test"}}"#,
                r#"{"a":1,"b":[2,3],"c":{"d":"test"}}"#
            )
            .is_empty()
        );
        assert!(d(r#"{"x":1,"y":2}"#, r#"{"y":2,"x":1}"#).is_empty());
        assert!(d("1.0", "1").is_empty());
    }

    #[test]
    fn primitive_and_type_changes() {
        assert_eq!(
            d("42", "99"),
            vec![item(DiffKind::Changed, "", Some("42"), Some("99"))]
        );
        assert_eq!(
            d("123", "\"123\""),
            vec![item(
                DiffKind::TypeChanged,
                "",
                Some("123"),
                Some("\"123\"")
            )]
        );
    }

    #[test]
    fn object_add_remove_change() {
        let r = d(
            r#"{"keep":"same","modify":"old","removeMe":123}"#,
            r#"{"keep":"same","modify":"new","addMe":true}"#,
        );
        assert!(r.contains(&item(
            DiffKind::Changed,
            "/modify",
            Some("\"old\""),
            Some("\"new\"")
        )));
        assert!(r.contains(&item(DiffKind::Removed, "/removeMe", Some("123"), None)));
        assert!(r.contains(&item(DiffKind::Added, "/addMe", None, Some("true"))));
        assert_eq!(r.len(), 3);
    }

    #[test]
    fn escaped_paths() {
        assert_eq!(
            d(
                r#"{"sub/folder":{"val~1":10}}"#,
                r#"{"sub/folder":{"val~1":20}}"#
            ),
            vec![item(
                DiffKind::Changed,
                "/sub~1folder/val~01",
                Some("10"),
                Some("20")
            )]
        );
    }

    #[test]
    fn arrays_by_index() {
        let r = d(r#"["apple","banana","cherry"]"#, r#"["apple","blueberry"]"#);
        assert!(r.contains(&item(
            DiffKind::Changed,
            "/1",
            Some("\"banana\""),
            Some("\"blueberry\"")
        )));
        assert!(r.contains(&item(DiffKind::Removed, "/2", Some("\"cherry\""), None)));
        assert_eq!(
            d("[1]", "[1,2,3]"),
            vec![
                item(DiffKind::Added, "/1", None, Some("2")),
                item(DiffKind::Added, "/2", None, Some("3"))
            ]
        );
    }

    #[test]
    fn big_numbers_differ_exactly() {
        assert_eq!(d("12345678901234567890", "12345678901234567891").len(), 1);
    }
}
