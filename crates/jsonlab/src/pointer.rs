//! RFC 6901 JSON Pointer escaping, flatten and unflatten.

use crate::value::Value;
use std::collections::{BTreeMap, HashMap};

/// Errors from flatten/unflatten, with a plain-language message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PointerError(pub String);

impl std::fmt::Display for PointerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PointerError {}

/// Escapes a reference token: `~` becomes `~0` and `/` becomes `~1`.
pub fn escape(segment: &str) -> String {
    segment.replace('~', "~0").replace('/', "~1")
}

/// Reverses [`escape`]. A `~` not followed by `0` or `1` is an error.
pub fn unescape(segment: &str) -> Result<String, PointerError> {
    let mut out = String::with_capacity(segment.len());
    let mut chars = segment.chars();
    while let Some(c) = chars.next() {
        if c == '~' {
            match chars.next() {
                Some('0') => out.push('~'),
                Some('1') => out.push('/'),
                _ => {
                    return Err(PointerError(format!(
                        "Invalid JSON Pointer escape in segment \"{segment}\""
                    )));
                }
            }
        } else {
            out.push(c);
        }
    }
    Ok(out)
}

fn is_index(key: &str) -> bool {
    key == "0"
        || (!key.is_empty() && !key.starts_with('0') && key.bytes().all(|b| b.is_ascii_digit()))
}

/// Flattens a value into `(pointer, leaf)` pairs in document order. Empty
/// objects and arrays are kept as leaves. A primitive root gives `("", v)`.
pub fn flatten(v: &Value) -> Result<Vec<(String, Value)>, PointerError> {
    let mut out = Vec::new();
    match v {
        Value::Object(e) if e.is_empty() => out.push((String::new(), v.clone())),
        Value::Array(a) if a.is_empty() => out.push((String::new(), v.clone())),
        Value::Object(_) | Value::Array(_) => walk(v, String::new(), &mut out)?,
        _ => out.push((String::new(), v.clone())),
    }
    Ok(out)
}

fn walk(v: &Value, path: String, out: &mut Vec<(String, Value)>) -> Result<(), PointerError> {
    match v {
        Value::Array(items) if !items.is_empty() => {
            for (i, item) in items.iter().enumerate() {
                walk(item, format!("{path}/{i}"), out)?;
            }
        }
        Value::Object(entries) if !entries.is_empty() => {
            for (k, item) in entries {
                if is_index(k) {
                    return Err(PointerError(format!(
                        "Cannot flatten numeric object key \"{k}\" without ambiguity with an array index"
                    )));
                }
                walk(item, format!("{path}/{}", escape(k)), out)?;
            }
        }
        leaf => out.push((path, leaf.clone())),
    }
    Ok(())
}

enum Node {
    Leaf(Value),
    Branch(Branch),
}

/// Children in insertion order plus a name index, so large documents stay fast.
#[derive(Default)]
struct Branch {
    children: Vec<(String, Node)>,
    index: HashMap<String, usize>,
}

impl Branch {
    fn push(&mut self, key: String, node: Node) -> usize {
        let at = self.children.len();
        self.index.insert(key.clone(), at);
        self.children.push((key, node));
        at
    }
}

/// Rebuilds a nested value from `(pointer, value)` pairs. Rejects pointers
/// that conflict (a scalar used as a container, mixed index and property
/// keys, gaps in array indices, duplicates).
pub fn unflatten(flat: &[(String, Value)]) -> Result<Value, PointerError> {
    if flat.is_empty() {
        return Ok(Value::Object(Vec::new()));
    }
    if flat.len() == 1 && flat[0].0.is_empty() {
        return Ok(flat[0].1.clone());
    }
    let mut root = Branch::default();
    for (pointer, value) in flat {
        let Some(rest) = pointer.strip_prefix('/') else {
            return Err(PointerError(format!(
                "Conflict: Invalid JSON Pointer \"{pointer}\" does not start with /"
            )));
        };
        let segments = rest
            .split('/')
            .map(unescape)
            .collect::<Result<Vec<_>, _>>()?;
        let mut current = &mut root;
        for (i, seg) in segments.iter().enumerate() {
            let last = i == segments.len() - 1;
            let pos = current.index.get(seg).copied();
            if last {
                if pos.is_some() {
                    return Err(PointerError(format!(
                        "Conflict: Path \"{pointer}\" already defined as container or duplicate"
                    )));
                }
                current.push(seg.clone(), Node::Leaf(value.clone()));
            } else {
                let idx = match pos {
                    Some(p) => p,
                    None => current.push(seg.clone(), Node::Branch(Branch::default())),
                };
                match &mut current.children[idx].1 {
                    Node::Branch(children) => current = children,
                    Node::Leaf(_) => {
                        return Err(PointerError(format!(
                            "Conflict: Path segment \"{seg}\" in \"{pointer}\" already holds a scalar value"
                        )));
                    }
                }
            }
        }
    }
    build(Node::Branch(root))
}

fn build(node: Node) -> Result<Value, PointerError> {
    let children = match node {
        Node::Leaf(v) => return Ok(v),
        Node::Branch(b) => b.children,
    };
    if children.is_empty() {
        return Ok(Value::Object(Vec::new()));
    }
    let numeric = children.iter().filter(|(k, _)| is_index(k)).count();
    if numeric > 0 && numeric < children.len() {
        let keys: Vec<&str> = children.iter().map(|(k, _)| k.as_str()).collect();
        return Err(PointerError(format!(
            "Conflict: Node contains both numeric index and object properties: [{}]",
            keys.join(", ")
        )));
    }
    if numeric == children.len() {
        let mut by_index: BTreeMap<usize, Node> = BTreeMap::new();
        for (k, n) in children {
            let i: usize = k
                .parse()
                .map_err(|_| PointerError(format!("Conflict: Array index \"{k}\" is too large")))?;
            by_index.insert(i, n);
        }
        let max = *by_index.keys().next_back().unwrap_or(&0);
        if by_index.len() != max + 1 {
            return Err(PointerError(format!(
                "Conflict: Array indices must be contiguous from 0 through {max}"
            )));
        }
        return Ok(Value::Array(
            by_index
                .into_values()
                .map(build)
                .collect::<Result<_, _>>()?,
        ));
    }
    Ok(Value::Object(
        children
            .into_iter()
            .map(|(k, n)| Ok((k, build(n)?)))
            .collect::<Result<_, PointerError>>()?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    fn pairs(v: &[(String, Value)]) -> Vec<(String, String)> {
        v.iter()
            .map(|(k, v)| (k.clone(), crate::format::minify(v)))
            .collect()
    }

    fn p(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect()
    }

    #[test]
    fn escaping() {
        assert_eq!(escape("regular"), "regular");
        assert_eq!(escape("tilde~key"), "tilde~0key");
        assert_eq!(escape("slash/key"), "slash~1key");
        assert_eq!(escape("both/and~together"), "both~1and~0together");
        assert_eq!(escape("~0/~1"), "~00~1~01");
        assert_eq!(unescape("tilde~0key").unwrap(), "tilde~key");
        assert_eq!(unescape("slash~1key").unwrap(), "slash/key");
        assert_eq!(
            unescape("both~1and~0together").unwrap(),
            "both/and~together"
        );
        assert_eq!(unescape("~00~1~01").unwrap(), "~0/~1");
        assert!(
            unescape("invalid~2escape")
                .unwrap_err()
                .0
                .to_lowercase()
                .contains("invalid json pointer")
        );
        assert!(unescape("end~").is_err());
    }

    #[test]
    fn flattens_nested_objects_and_arrays() {
        let v = parse(r#"{"app":{"name":"Cool Tools","details":{"version":2,"active":true}}}"#)
            .unwrap();
        assert_eq!(
            pairs(&flatten(&v).unwrap()),
            p(&[
                ("/app/name", "\"Cool Tools\""),
                ("/app/details/version", "2"),
                ("/app/details/active", "true")
            ])
        );
        let v =
            parse(r#"{"users":[{"name":"Alice","role":"admin"},{"name":"Bob","role":"user"}]}"#)
                .unwrap();
        assert_eq!(
            pairs(&flatten(&v).unwrap()),
            p(&[
                ("/users/0/name", "\"Alice\""),
                ("/users/0/role", "\"admin\""),
                ("/users/1/name", "\"Bob\""),
                ("/users/1/role", "\"user\"")
            ])
        );
    }

    #[test]
    fn escapes_keys_and_keeps_empty_containers() {
        let v = parse(r#"{"path/to/item":{"weird~name":"val"}}"#).unwrap();
        assert_eq!(
            pairs(&flatten(&v).unwrap()),
            p(&[("/path~1to~1item/weird~0name", "\"val\"")])
        );
        let v = parse(r#"{"emptyObj":{},"emptyArr":[]}"#).unwrap();
        assert_eq!(
            pairs(&flatten(&v).unwrap()),
            p(&[("/emptyObj", "{}"), ("/emptyArr", "[]")])
        );
    }

    #[test]
    fn primitive_roots() {
        for t in ["\"hello\"", "123", "null"] {
            assert_eq!(pairs(&flatten(&parse(t).unwrap()).unwrap()), p(&[("", t)]));
        }
        assert_eq!(
            unflatten(&[(String::new(), Value::int(42))]).unwrap(),
            Value::int(42)
        );
    }

    #[test]
    fn round_trips() {
        for t in [
            r#"{"title":"Cool Tools","meta":{"version":2,"tags":["agent","json","tools"],"nested":{"ok":true,"count":null}}}"#,
            r#"{"folder/subfolder":{"doc~1":"content"}}"#,
            r#"[[1,2],{"a":[]}]"#,
        ] {
            let v = parse(t).unwrap();
            assert_eq!(unflatten(&flatten(&v).unwrap()).unwrap(), v, "{t}");
        }
    }

    fn flat(list: &[(&str, Value)]) -> Vec<(String, Value)> {
        list.iter()
            .map(|(a, b)| (a.to_string(), b.clone()))
            .collect()
    }

    #[test]
    fn rejects_conflicts() {
        let e = unflatten(&flat(&[
            ("/config", Value::str("scalar-value")),
            ("/config/host", Value::str("localhost")),
        ]))
        .unwrap_err();
        assert!(e.0.to_lowercase().contains("conflict"));
        let e = unflatten(&flat(&[
            ("/items/0", Value::str("first")),
            ("/items/property", Value::str("bad")),
        ]))
        .unwrap_err();
        assert!(e.0.to_lowercase().contains("conflict"));
        let e = unflatten(&flat(&[
            ("/items/0", Value::str("first")),
            ("/items/2", Value::str("third")),
        ]))
        .unwrap_err();
        assert!(e.0.contains("contiguous"));
        let e = flatten(&parse(r#"{"0":"object key"}"#).unwrap()).unwrap_err();
        assert!(e.0.contains("ambigu"));
        assert!(unflatten(&flat(&[("nope", Value::Null)])).is_err());
        assert!(unflatten(&flat(&[("/a", Value::Null), ("/a", Value::Null)])).is_err());
    }
}
