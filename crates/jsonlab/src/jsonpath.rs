//! A small JSONPath engine with no dynamic evaluation.
//!
//! Supported: `$`, `.key`, `['key']` / `["key"]`, `.*` / `[*]`, `[n]`
//! (negative counts from the end), slices `[start:end:step]`, and recursive
//! descent `..key`, `..*`, `..[n]`. Filter (`?()`) and script (`()`)
//! expressions are rejected; they are never evaluated.

use crate::pointer::escape;
use crate::value::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathError(pub String);

impl std::fmt::Display for PathError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PathError {}

#[derive(Debug, Clone, PartialEq)]
enum Selector {
    Name(String),
    Wildcard,
    Index(i64),
    Slice(Option<i64>, Option<i64>, i64),
}

#[derive(Debug, Clone, PartialEq)]
struct Segment {
    descendant: bool,
    selector: Selector,
}

/// One match: its normalised JSON Pointer and the value.
#[derive(Debug, Clone, PartialEq)]
pub struct Match<'a> {
    pub pointer: String,
    pub value: &'a Value,
}

fn invalid(msg: &str) -> PathError {
    PathError(format!("Invalid JSONPath: {msg}"))
}

fn parse_path(path: &str) -> Result<Vec<Segment>, PathError> {
    let p = path.trim();
    let Some(rest) = p.strip_prefix('$') else {
        return Err(invalid(&format!(
            "expression must start with '$', got \"{path}\""
        )));
    };
    let chars: Vec<char> = rest.chars().collect();
    let mut i = 0;
    let mut segs = Vec::new();
    while i < chars.len() {
        let mut descendant = false;
        match chars[i] {
            '.' => {
                i += 1;
                if chars.get(i) == Some(&'.') {
                    descendant = true;
                    i += 1;
                }
                match chars.get(i) {
                    Some('*') => {
                        i += 1;
                        segs.push(Segment {
                            descendant,
                            selector: Selector::Wildcard,
                        });
                    }
                    Some('[') if descendant => {
                        let (sel, next) = parse_bracket(&chars, i)?;
                        i = next;
                        segs.push(Segment {
                            descendant,
                            selector: sel,
                        });
                    }
                    Some(c) if is_name_char(*c) => {
                        let start = i;
                        while i < chars.len() && is_name_char(chars[i]) {
                            i += 1;
                        }
                        let name: String = chars[start..i].iter().collect();
                        segs.push(Segment {
                            descendant,
                            selector: Selector::Name(name),
                        });
                    }
                    _ => return Err(invalid("expected a property name after '.'")),
                }
            }
            '[' => {
                let (sel, next) = parse_bracket(&chars, i)?;
                i = next;
                segs.push(Segment {
                    descendant,
                    selector: sel,
                });
            }
            c if c.is_whitespace() => {
                return Err(invalid("unexpected space"));
            }
            c => return Err(invalid(&format!("unexpected character '{c}'"))),
        }
    }
    Ok(segs)
}

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-' || c == '$' || (c as u32) > 0x7f
}

/// Parses `[...]` starting at `chars[i] == '['`; returns the selector and
/// the index after `]`.
fn parse_bracket(chars: &[char], start: usize) -> Result<(Selector, usize), PathError> {
    let mut i = start + 1;
    let skip_ws = |i: &mut usize| {
        while *i < chars.len() && chars[*i] == ' ' {
            *i += 1;
        }
    };
    skip_ws(&mut i);
    let sel = match chars.get(i) {
        Some('\'' | '"') => {
            let quote = chars[i];
            i += 1;
            let mut name = String::new();
            loop {
                match chars.get(i) {
                    None => return Err(invalid("unterminated quoted name")),
                    Some('\\') => {
                        match chars.get(i + 1) {
                            Some(c @ ('\\' | '\'' | '"')) => name.push(*c),
                            _ => return Err(invalid("unsupported escape in quoted name")),
                        }
                        i += 2;
                    }
                    Some(c) if *c == quote => {
                        i += 1;
                        break;
                    }
                    Some(c) => {
                        name.push(*c);
                        i += 1;
                    }
                }
            }
            Selector::Name(name)
        }
        Some('*') => {
            i += 1;
            Selector::Wildcard
        }
        Some('?' | '(') => {
            return Err(invalid("filter and script expressions are not supported"));
        }
        _ => {
            // index or slice
            let close = chars[i..]
                .iter()
                .position(|c| *c == ']')
                .map(|p| p + i)
                .ok_or_else(|| invalid("missing ']'"))?;
            let body: String = chars[i..close].iter().collect();
            i = close;
            parse_index_or_slice(body.trim())?
        }
    };
    skip_ws(&mut i);
    if chars.get(i) != Some(&']') {
        return Err(invalid("expected ']'"));
    }
    Ok((sel, i + 1))
}

fn parse_int(s: &str) -> Result<i64, PathError> {
    let ok = !s.is_empty()
        && s.strip_prefix('-')
            .unwrap_or(s)
            .bytes()
            .all(|b| b.is_ascii_digit());
    if !ok {
        return Err(invalid(&format!("\"{s}\" is not a whole number")));
    }
    s.parse()
        .map_err(|_| invalid(&format!("\"{s}\" is out of range")))
}

fn parse_index_or_slice(body: &str) -> Result<Selector, PathError> {
    if body.contains(':') {
        let parts: Vec<&str> = body.split(':').map(str::trim).collect();
        if parts.len() > 3 {
            return Err(invalid("a slice has at most three parts"));
        }
        let opt = |s: &str| -> Result<Option<i64>, PathError> {
            if s.is_empty() {
                Ok(None)
            } else {
                parse_int(s).map(Some)
            }
        };
        let start = opt(parts[0])?;
        let end = opt(parts.get(1).copied().unwrap_or(""))?;
        let step = opt(parts.get(2).copied().unwrap_or(""))?.unwrap_or(1);
        if step == 0 {
            return Err(invalid("slice step can't be 0"));
        }
        Ok(Selector::Slice(start, end, step))
    } else {
        Ok(Selector::Index(parse_int(body)?))
    }
}

/// Indices selected by a slice on an array of length `len` (RFC 9535 rules).
fn slice_indices(len: usize, start: Option<i64>, end: Option<i64>, step: i64) -> Vec<usize> {
    let len = len as i64;
    let norm = |i: i64| if i >= 0 { i } else { len + i };
    let mut out = Vec::new();
    if step > 0 {
        let lo = norm(start.unwrap_or(0)).clamp(0, len);
        let hi = norm(end.unwrap_or(len)).clamp(0, len);
        let mut i = lo;
        while i < hi {
            out.push(i as usize);
            i += step;
        }
    } else {
        let hi = norm(start.unwrap_or(len - 1)).clamp(-1, len - 1);
        let lo = match end {
            Some(e) => norm(e).clamp(-1, len - 1),
            None => -1,
        };
        let mut i = hi;
        while i > lo {
            out.push(i as usize);
            i += step;
        }
    }
    out
}

fn select<'a>(sel: &Selector, ptr: &str, v: &'a Value, out: &mut Vec<Match<'a>>) {
    match (sel, v) {
        (Selector::Name(n), Value::Object(entries)) => {
            if let Some((k, child)) = entries.iter().find(|(k, _)| k == n) {
                out.push(Match {
                    pointer: format!("{ptr}/{}", escape(k)),
                    value: child,
                });
            }
        }
        (Selector::Wildcard, Value::Object(entries)) => {
            for (k, child) in entries {
                out.push(Match {
                    pointer: format!("{ptr}/{}", escape(k)),
                    value: child,
                });
            }
        }
        (Selector::Wildcard, Value::Array(items)) => {
            for (i, child) in items.iter().enumerate() {
                out.push(Match {
                    pointer: format!("{ptr}/{i}"),
                    value: child,
                });
            }
        }
        (Selector::Index(n), Value::Array(items)) => {
            let len = items.len() as i64;
            let idx = if *n < 0 { len + n } else { *n };
            if (0..len).contains(&idx) {
                out.push(Match {
                    pointer: format!("{ptr}/{idx}"),
                    value: &items[idx as usize],
                });
            }
        }
        (Selector::Slice(s, e, step), Value::Array(items)) => {
            for i in slice_indices(items.len(), *s, *e, *step) {
                out.push(Match {
                    pointer: format!("{ptr}/{i}"),
                    value: &items[i],
                });
            }
        }
        _ => {}
    }
}

fn descend<'a>(sel: &Selector, ptr: String, v: &'a Value, out: &mut Vec<Match<'a>>) {
    // Document order: the node's own matches first, then each child's.
    select(sel, &ptr, v, out);
    match v {
        Value::Object(entries) => {
            for (k, child) in entries {
                descend(sel, format!("{ptr}/{}", escape(k)), child, out);
            }
        }
        Value::Array(items) => {
            for (i, child) in items.iter().enumerate() {
                descend(sel, format!("{ptr}/{i}"), child, out);
            }
        }
        _ => {}
    }
}

/// Runs `path` against `root` and returns every match in document order.
pub fn query<'a>(root: &'a Value, path: &str) -> Result<Vec<Match<'a>>, PathError> {
    let segs = parse_path(path)?;
    let mut current = vec![Match {
        pointer: String::new(),
        value: root,
    }];
    for seg in &segs {
        let mut next = Vec::new();
        for m in &current {
            if seg.descendant {
                descend(&seg.selector, m.pointer.clone(), m.value, &mut next);
            } else {
                select(&seg.selector, &m.pointer, m.value, &mut next);
            }
        }
        current = next;
    }
    Ok(current)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::minify;
    use crate::parse;

    fn data() -> Value {
        parse(
            r#"{"store":{"book":[
              {"category":"reference","author":"Nigel Rees","title":"Sayings of the Century","price":8.95},
              {"category":"fiction","author":"Evelyn Waugh","title":"Sword of Honour","price":12.99},
              {"category":"fiction","author":"Herman Melville","title":"Moby Dick","isbn":"0-553-21311-3","price":8.99}],
              "bicycle":{"color":"red","price":19.95}}}"#,
        )
        .unwrap()
    }

    fn q(path: &str) -> Vec<String> {
        let d = data();
        query(&d, path)
            .unwrap()
            .iter()
            .map(|m| minify(m.value))
            .collect()
    }

    #[test]
    fn root() {
        let d = data();
        let r = query(&d, "$").unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].value, &d);
        assert_eq!(r[0].pointer, "");
    }

    #[test]
    fn dot_and_index() {
        assert_eq!(q("$.store.bicycle.color"), ["\"red\""]);
        assert_eq!(q("$.store.book[0].title"), ["\"Sayings of the Century\""]);
        assert_eq!(q("$.store.book[-1].title"), ["\"Moby Dick\""]);
    }

    #[test]
    fn slices_and_wildcards() {
        assert_eq!(
            q("$.store.book[0:2].title"),
            ["\"Sayings of the Century\"", "\"Sword of Honour\""]
        );
        assert_eq!(
            q("$.store.book[*].author"),
            ["\"Nigel Rees\"", "\"Evelyn Waugh\"", "\"Herman Melville\""]
        );
        assert_eq!(q("$.store.book[::-1].price"), ["8.99", "12.99", "8.95"]);
        assert_eq!(q("$.store.book[-2:].price"), ["12.99", "8.99"]);
        assert_eq!(q("$.store.bicycle.*"), ["\"red\"", "19.95"]);
    }

    #[test]
    fn recursive_descent_in_document_order() {
        assert_eq!(q("$..price"), ["8.95", "12.99", "8.99", "19.95"]);
        assert_eq!(q("$..book[2].isbn"), ["\"0-553-21311-3\""]);
    }

    #[test]
    fn bracket_names_and_pointers() {
        assert_eq!(q("$['store']['bicycle']['color']"), ["\"red\""]);
        assert_eq!(q("$[\"store\"].bicycle[\"color\"]"), ["\"red\""]);
        let d = data();
        let r = query(&d, "$..isbn").unwrap();
        assert_eq!(r[0].pointer, "/store/book/2/isbn");
    }

    #[test]
    fn no_match_is_empty() {
        assert!(q("$.store.nonexistent").is_empty());
        assert!(q("$.store.book[99]").is_empty());
    }

    #[test]
    fn unsafe_or_invalid_expressions_are_rejected() {
        let d = data();
        for bad in [
            "console.log(1)",
            "$.store; process.exit(1)",
            "$.book[?(@.price<10)]",
            "$[(1+1)]",
            "$.",
            "$[",
            "$[0:1:0]",
            "$[abc]",
        ] {
            let e = query(&d, bad).unwrap_err();
            assert!(
                e.0.to_lowercase().contains("invalid jsonpath"),
                "{bad}: {e}"
            );
        }
    }
}
