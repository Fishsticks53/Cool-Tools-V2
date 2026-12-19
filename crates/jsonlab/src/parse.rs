//! A strict JSON parser (RFC 8259) that keeps number literals and key order
//! and reports the exact line, column and position of the first error.

use crate::value::{Number, Value};
use std::fmt;

/// Objects and arrays nested deeper than this are rejected instead of
/// risking a stack overflow on hostile input.
pub const MAX_DEPTH: usize = 1000;

/// A syntax error. `line` and `column` are 1-based and count characters;
/// `position` is the 0-based character offset of the offending character.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub message: String,
    pub line: usize,
    pub column: usize,
    pub position: usize,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} (line {}, column {})",
            self.message, self.line, self.column
        )
    }
}

impl std::error::Error for ParseError {}

impl ParseError {
    /// The offending line and a caret under the error column, for display.
    pub fn snippet(&self, text: &str) -> (String, String) {
        let line = text.split('\n').nth(self.line - 1).unwrap_or("");
        let line = line.strip_suffix('\r').unwrap_or(line);
        // Keep long lines readable: show at most 60 characters either side.
        let chars: Vec<char> = line.chars().collect();
        let col = self.column.saturating_sub(1).min(chars.len());
        let start = col.saturating_sub(60);
        let end = (col + 60).min(chars.len());
        let mut shown: String = chars[start..end].iter().collect();
        let mut caret_at = col - start;
        if start > 0 {
            shown.insert(0, '…');
            caret_at += 1;
        }
        if end < chars.len() {
            shown.push('…');
        }
        let shown = shown.replace('\t', " ");
        (shown, format!("{}^", " ".repeat(caret_at)))
    }
}

/// Parses `text` as one JSON value.
pub fn parse(text: &str) -> Result<Value, ParseError> {
    let mut p = Parser {
        src: text,
        bytes: text.as_bytes(),
        i: 0,
    };
    p.skip_ws();
    if p.i >= p.bytes.len() {
        return Err(p.error_at(p.i, "Empty JSON input"));
    }
    let v = p.value(0)?;
    p.skip_ws();
    if p.i < p.bytes.len() {
        return Err(p.error_here("Unexpected data after the end of the JSON value"));
    }
    Ok(v)
}

struct Parser<'a> {
    src: &'a str,
    bytes: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn error_at(&self, byte_pos: usize, message: &str) -> ParseError {
        let byte_pos = byte_pos.min(self.bytes.len());
        // Snap to a char boundary so we never split a UTF-8 sequence.
        let mut bp = byte_pos;
        while bp > 0 && !self.src.is_char_boundary(bp) {
            bp -= 1;
        }
        let before = &self.src[..bp];
        let line = before.matches('\n').count() + 1;
        let line_start = before.rfind('\n').map_or(0, |i| i + 1);
        let column = before[line_start..].chars().count() + 1;
        let position = before.chars().count();
        ParseError {
            message: message.to_string(),
            line,
            column,
            position,
        }
    }

    fn error_here(&self, message: &str) -> ParseError {
        if self.i >= self.bytes.len() {
            return self.error_at(self.i, "Unexpected end of input");
        }
        let ch = self.src[self.i..].chars().next().unwrap_or(' ');
        self.error_at(self.i, &format!("{message} (found {})", describe(ch)))
    }

    fn skip_ws(&mut self) {
        while let Some(b' ' | b'\t' | b'\n' | b'\r') = self.bytes.get(self.i) {
            self.i += 1;
        }
    }

    fn value(&mut self, depth: usize) -> Result<Value, ParseError> {
        if depth > MAX_DEPTH {
            return Err(self.error_at(self.i, "Nesting is too deep"));
        }
        match self.bytes.get(self.i) {
            None => Err(self.error_here("Expected a value")),
            Some(b'{') => self.object(depth),
            Some(b'[') => self.array(depth),
            Some(b'"') => Ok(Value::String(self.string()?)),
            Some(b't') => self.literal("true", Value::Bool(true)),
            Some(b'f') => self.literal("false", Value::Bool(false)),
            Some(b'n') => self.literal("null", Value::Null),
            Some(b'-' | b'0'..=b'9') => self.number(),
            Some(_) => Err(self.error_here("Expected a value")),
        }
    }

    fn literal(&mut self, word: &str, v: Value) -> Result<Value, ParseError> {
        let end = self.i + word.len();
        if self.bytes.get(self.i..end) == Some(word.as_bytes()) {
            self.i = end;
            Ok(v)
        } else {
            Err(self.error_here("Expected a value"))
        }
    }

    fn number(&mut self) -> Result<Value, ParseError> {
        let start = self.i;
        let b = self.bytes;
        if b.get(self.i) == Some(&b'-') {
            self.i += 1;
        }
        match b.get(self.i) {
            Some(b'0') => {
                self.i += 1;
                if b.get(self.i).is_some_and(u8::is_ascii_digit) {
                    return Err(self.error_here("Numbers can't have leading zeros"));
                }
            }
            Some(c) if c.is_ascii_digit() => {
                while b.get(self.i).is_some_and(u8::is_ascii_digit) {
                    self.i += 1;
                }
            }
            _ => return Err(self.error_here("Expected a digit")),
        }
        if b.get(self.i) == Some(&b'.') {
            self.i += 1;
            if !b.get(self.i).is_some_and(u8::is_ascii_digit) {
                return Err(self.error_here("Expected a digit after the decimal point"));
            }
            while b.get(self.i).is_some_and(u8::is_ascii_digit) {
                self.i += 1;
            }
        }
        if matches!(b.get(self.i), Some(b'e' | b'E')) {
            self.i += 1;
            if matches!(b.get(self.i), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if !b.get(self.i).is_some_and(u8::is_ascii_digit) {
                return Err(self.error_here("Expected a digit in the exponent"));
            }
            while b.get(self.i).is_some_and(u8::is_ascii_digit) {
                self.i += 1;
            }
        }
        let lit = &self.src[start..self.i];
        Number::from_literal(lit)
            .map(Value::Number)
            .ok_or_else(|| self.error_at(start, "Invalid number"))
    }

    fn hex4(&mut self) -> Result<u32, ParseError> {
        let mut n = 0u32;
        for _ in 0..4 {
            let d = match self.bytes.get(self.i) {
                Some(c @ b'0'..=b'9') => c - b'0',
                Some(c @ b'a'..=b'f') => c - b'a' + 10,
                Some(c @ b'A'..=b'F') => c - b'A' + 10,
                _ => return Err(self.error_here("Expected four hex digits after \\u")),
            };
            n = n * 16 + u32::from(d);
            self.i += 1;
        }
        Ok(n)
    }

    fn string(&mut self) -> Result<String, ParseError> {
        let open = self.i;
        self.i += 1; // opening quote
        let mut out = String::new();
        let mut run_start = self.i;
        loop {
            match self.bytes.get(self.i) {
                None => return Err(self.error_at(open, "Unterminated string")),
                Some(b'"') => {
                    out.push_str(&self.src[run_start..self.i]);
                    self.i += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    out.push_str(&self.src[run_start..self.i]);
                    let esc_start = self.i;
                    self.i += 1;
                    let c = match self.bytes.get(self.i) {
                        Some(b'"') => '"',
                        Some(b'\\') => '\\',
                        Some(b'/') => '/',
                        Some(b'b') => '\u{8}',
                        Some(b'f') => '\u{c}',
                        Some(b'n') => '\n',
                        Some(b'r') => '\r',
                        Some(b't') => '\t',
                        Some(b'u') => {
                            self.i += 1;
                            let hi = self.hex4()?;
                            let code = if (0xD800..0xDC00).contains(&hi) {
                                if self.bytes.get(self.i..self.i + 2) != Some(b"\\u") {
                                    return Err(self.error_at(
                                        esc_start,
                                        "Unpaired surrogate escape (not supported)",
                                    ));
                                }
                                self.i += 2;
                                let lo = self.hex4()?;
                                if !(0xDC00..0xE000).contains(&lo) {
                                    return Err(self.error_at(
                                        esc_start,
                                        "Unpaired surrogate escape (not supported)",
                                    ));
                                }
                                0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00)
                            } else if (0xDC00..0xE000).contains(&hi) {
                                return Err(self.error_at(
                                    esc_start,
                                    "Unpaired surrogate escape (not supported)",
                                ));
                            } else {
                                hi
                            };
                            out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
                            run_start = self.i;
                            continue;
                        }
                        _ => return Err(self.error_here("Invalid escape in string")),
                    };
                    out.push(c);
                    self.i += 1;
                    run_start = self.i;
                }
                Some(c) if *c < 0x20 => {
                    return Err(self.error_here("Control characters must be escaped in strings"));
                }
                Some(_) => self.i += 1,
            }
        }
    }

    fn array(&mut self, depth: usize) -> Result<Value, ParseError> {
        self.i += 1;
        let mut items = Vec::new();
        self.skip_ws();
        if self.bytes.get(self.i) == Some(&b']') {
            self.i += 1;
            return Ok(Value::Array(items));
        }
        loop {
            self.skip_ws();
            items.push(self.value(depth + 1)?);
            self.skip_ws();
            match self.bytes.get(self.i) {
                Some(b',') => {
                    self.i += 1;
                    self.skip_ws();
                    if self.bytes.get(self.i) == Some(&b']') {
                        return Err(self.error_here("Trailing comma is not allowed"));
                    }
                }
                Some(b']') => {
                    self.i += 1;
                    return Ok(Value::Array(items));
                }
                _ => return Err(self.error_here("Expected ',' or ']' after an array item")),
            }
        }
    }

    fn object(&mut self, depth: usize) -> Result<Value, ParseError> {
        self.i += 1;
        let mut entries: Vec<(String, Value)> = Vec::new();
        let mut index: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        self.skip_ws();
        if self.bytes.get(self.i) == Some(&b'}') {
            self.i += 1;
            return Ok(Value::Object(entries));
        }
        loop {
            self.skip_ws();
            if self.bytes.get(self.i) != Some(&b'"') {
                return Err(self.error_here("Expected a property name in double quotes"));
            }
            let key = self.string()?;
            self.skip_ws();
            if self.bytes.get(self.i) != Some(&b':') {
                return Err(self.error_here("Expected ':' after the property name"));
            }
            self.i += 1;
            self.skip_ws();
            let v = self.value(depth + 1)?;
            // Duplicate keys: the last value wins (as in JavaScript), and the
            // key keeps its first position.
            match index.get(&key) {
                Some(&at) => entries[at].1 = v,
                None => {
                    index.insert(key.clone(), entries.len());
                    entries.push((key, v));
                }
            }
            self.skip_ws();
            match self.bytes.get(self.i) {
                Some(b',') => {
                    self.i += 1;
                    self.skip_ws();
                    if self.bytes.get(self.i) == Some(&b'}') {
                        return Err(self.error_here("Trailing comma is not allowed"));
                    }
                }
                Some(b'}') => {
                    self.i += 1;
                    return Ok(Value::Object(entries));
                }
                _ => return Err(self.error_here("Expected ',' or '}' after a property value")),
            }
        }
    }
}

fn describe(c: char) -> String {
    match c {
        '\n' => "a line break".into(),
        '\r' => "a carriage return".into(),
        '\t' => "a tab".into(),
        c if c.is_control() => format!("control character U+{:04X}", c as u32),
        c => format!("'{c}'"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_valid_documents() {
        assert_eq!(
            parse(r#"{"hello": "world"}"#).unwrap(),
            Value::Object(vec![("hello".into(), Value::str("world"))])
        );
        assert_eq!(
            parse("[1, 2, 3]").unwrap(),
            Value::Array(vec![Value::int(1), Value::int(2), Value::int(3)])
        );
        assert_eq!(parse("123").unwrap(), Value::int(123));
        assert_eq!(
            parse(r#""test string""#).unwrap(),
            Value::str("test string")
        );
        assert_eq!(parse("null").unwrap(), Value::Null);
        assert_eq!(parse(" true ").unwrap(), Value::Bool(true));
    }

    #[test]
    fn empty_input_is_line_1_column_1() {
        for text in ["", "   \n "] {
            let e = parse(text).unwrap_err();
            assert!(e.message.contains("Empty"));
            assert_eq!(e.line, if text.is_empty() { 1 } else { 2 });
        }
        let e = parse("").unwrap_err();
        assert_eq!((e.line, e.column, e.position), (1, 1, 0));
    }

    #[test]
    fn missing_value_points_at_closing_brace() {
        let e = parse("{\n  \"a\": 1,\n  \"b\": \n}").unwrap_err();
        assert_eq!((e.line, e.column), (4, 1));
        assert_eq!(e.position, 20);
    }

    #[test]
    fn double_comma_points_at_second_comma() {
        let e = parse("{\n  \"title\": \"Cool Tools\",,\n}").unwrap_err();
        assert_eq!(e.line, 2);
        assert_eq!(e.column, 25);
    }

    #[test]
    fn numbers_are_kept_exactly() {
        let v = parse("[1.10, 1e400, 123456789012345678901234567890, -0]").unwrap();
        let Value::Array(items) = v else { panic!() };
        let lits: Vec<_> = items
            .iter()
            .map(|v| match v {
                Value::Number(n) => n.as_str().to_string(),
                _ => panic!(),
            })
            .collect();
        assert_eq!(
            lits,
            ["1.10", "1e400", "123456789012345678901234567890", "-0"]
        );
    }

    #[test]
    fn rejects_non_json() {
        for bad in [
            "{'a':1}",
            "[1,]",
            "{\"a\":1,}",
            "01",
            "NaN",
            "[1 2]",
            "\"a\nb\"",
            "{\"a\" 1}",
            "tru",
            "1 2",
            "\"\\x\"",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn string_escapes_and_unicode() {
        assert_eq!(
            parse(r#""a\"b\\c\/d\n\u00e9\ud83d\ude00""#).unwrap(),
            Value::str("a\"b\\c/d\né😀")
        );
        assert!(parse(r#""\ud83d""#).is_err());
        assert!(parse(r#""\ude00""#).is_err());
    }

    #[test]
    fn positions_count_characters_not_bytes() {
        let e = parse("{\"é\": x}").unwrap_err();
        assert_eq!(e.column, 7);
        assert_eq!(e.position, 6);
    }

    #[test]
    fn duplicate_keys_last_wins_first_position() {
        let v = parse(r#"{"a":1,"b":2,"a":3}"#).unwrap();
        assert_eq!(
            v,
            Value::Object(vec![
                ("a".into(), Value::int(3)),
                ("b".into(), Value::int(2))
            ])
        );
    }

    #[test]
    fn deep_nesting_is_rejected_not_crashing() {
        let text = "[".repeat(MAX_DEPTH + 5);
        assert!(parse(&text).unwrap_err().message.contains("too deep"));
    }

    #[test]
    fn snippet_has_caret_under_error() {
        let text = "{\n  \"title\": \"Cool Tools\",,\n}";
        let e = parse(text).unwrap_err();
        let (line, caret) = e.snippet(text);
        assert_eq!(line, "  \"title\": \"Cool Tools\",,");
        assert_eq!(caret.len(), 25);
        assert!(caret.ends_with('^'));
    }

    #[test]
    fn unterminated_string_points_at_its_start() {
        let e = parse("{\"a\": \"abc").unwrap_err();
        assert_eq!(e.message, "Unterminated string");
        assert_eq!(e.column, 7);
    }
}
