//! The JSON value model. Objects keep key order; numbers keep their literal.

use std::cmp::Ordering;

/// A JSON number stored as its exact source literal (always valid JSON
/// number grammar).
#[derive(Debug, Clone)]
pub struct Number(String);

impl Number {
    /// Builds a number from a literal, returning `None` if it is not valid
    /// JSON number grammar.
    pub fn from_literal(s: &str) -> Option<Number> {
        if is_json_number(s) {
            Some(Number(s.to_string()))
        } else {
            None
        }
    }

    pub fn from_i64(n: i64) -> Number {
        Number(n.to_string())
    }

    /// Builds a number from a finite float using the shortest representation
    /// that round-trips. Returns `None` for NaN and infinities.
    pub fn from_f64(f: f64) -> Option<Number> {
        if !f.is_finite() {
            return None;
        }
        let s = format!("{f}");
        // Rust prints integral floats without a fraction ("3"); JSON allows that.
        Number::from_literal(&s).or_else(|| Number::from_literal(&format!("{f:e}")))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// True when the literal has no fraction or exponent part.
    pub fn is_integer_literal(&self) -> bool {
        !self.0.contains(['.', 'e', 'E'])
    }

    /// True when the value is mathematically an integer (`1.0`, `1e2` count).
    pub fn is_integral(&self) -> bool {
        let c = self.canonical();
        c.digits.is_empty() || c.exponent >= 0
    }

    pub fn as_i64(&self) -> Option<i64> {
        if self.is_integer_literal() {
            self.0.parse().ok()
        } else {
            None
        }
    }

    pub fn as_f64(&self) -> f64 {
        self.0.parse().unwrap_or(f64::NAN)
    }

    /// Exact decimal normal form: sign, significant digits without leading or
    /// trailing zeros, and the power of ten of the last digit. Zero has no
    /// digits and no sign.
    pub fn canonical(&self) -> Canonical {
        let s = self.0.as_str();
        let (neg, rest) = match s.strip_prefix('-') {
            Some(r) => (true, r),
            None => (false, s),
        };
        let (mantissa, exp) = match rest.find(['e', 'E']) {
            Some(i) => (&rest[..i], rest[i + 1..].parse::<i64>().unwrap_or(0)),
            None => (rest, 0),
        };
        let (int_part, frac_part) = match mantissa.find('.') {
            Some(i) => (&mantissa[..i], &mantissa[i + 1..]),
            None => (mantissa, ""),
        };
        let mut digits: String = format!("{int_part}{frac_part}");
        let mut exponent = exp - frac_part.len() as i64;
        let trimmed_lead = digits.trim_start_matches('0').len();
        digits = digits[digits.len() - trimmed_lead..].to_string();
        while digits.ends_with('0') {
            digits.pop();
            exponent += 1;
        }
        if digits.is_empty() {
            return Canonical {
                negative: false,
                digits,
                exponent: 0,
            };
        }
        Canonical {
            negative: neg,
            digits,
            exponent,
        }
    }
}

/// See [`Number::canonical`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Canonical {
    pub negative: bool,
    pub digits: String,
    pub exponent: i64,
}

impl PartialEq for Number {
    /// Numeric equality: `1`, `1.0` and `10e-1` are equal.
    fn eq(&self, other: &Self) -> bool {
        self.canonical() == other.canonical()
    }
}

/// Checks the JSON number grammar:
/// `-? (0 | [1-9][0-9]*) (. [0-9]+)? ([eE] [+-]? [0-9]+)?`
pub fn is_json_number(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    if b.get(i) == Some(&b'-') {
        i += 1;
    }
    match b.get(i) {
        Some(b'0') => i += 1,
        Some(c) if c.is_ascii_digit() => {
            while b.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
        }
        _ => return false,
    }
    if b.get(i) == Some(&b'.') {
        i += 1;
        let start = i;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        if i == start {
            return false;
        }
    }
    if matches!(b.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(b.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        let start = i;
        while b.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        if i == start {
            return false;
        }
    }
    i == b.len()
}

/// A JSON value. Objects are ordered lists of unique keys.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Number(Number),
    String(String),
    Array(Vec<Value>),
    Object(Vec<(String, Value)>),
}

impl Value {
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Null => "null",
            Value::Bool(_) => "boolean",
            Value::Number(_) => "number",
            Value::String(_) => "string",
            Value::Array(_) => "array",
            Value::Object(_) => "object",
        }
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Object(entries) => entries.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn is_object(&self) -> bool {
        matches!(self, Value::Object(_))
    }

    /// Convenience for tests and generated values.
    pub fn int(n: i64) -> Value {
        Value::Number(Number::from_i64(n))
    }

    pub fn num(literal: &str) -> Value {
        Value::Number(Number::from_literal(literal).expect("valid JSON number literal"))
    }

    pub fn str(s: &str) -> Value {
        Value::String(s.to_string())
    }

    /// Structural equality that ignores object key order (used by diff and
    /// round-trip tests). Numbers compare numerically.
    pub fn same_as(&self, other: &Value) -> bool {
        match (self, other) {
            (Value::Object(a), Value::Object(b)) => {
                a.len() == b.len()
                    && a.iter().all(|(k, va)| {
                        b.iter()
                            .find(|(kb, _)| kb == k)
                            .is_some_and(|(_, vb)| va.same_as(vb))
                    })
            }
            (Value::Array(a), Value::Array(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.same_as(y))
            }
            _ => self == other,
        }
    }
}

/// Compares object keys the way JavaScript's default sort does (UTF-16 code
/// units), so Sort keys gives the same order as the previous web version.
pub fn compare_keys(a: &str, b: &str) -> Ordering {
    a.encode_utf16().cmp(b.encode_utf16())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grammar() {
        for ok in [
            "0",
            "-0",
            "1",
            "10",
            "1.5",
            "-1.5e10",
            "1E+2",
            "1e-2",
            "123456789012345678901234567890",
        ] {
            assert!(is_json_number(ok), "{ok}");
        }
        for bad in [
            "", "-", "01", "1.", ".5", "+1", "1e", "1e+", "NaN", "Infinity", "0x10", "1 ",
        ] {
            assert!(!is_json_number(bad), "{bad}");
        }
    }

    #[test]
    fn numeric_equality_is_exact() {
        assert_eq!(
            Number::from_literal("1").unwrap(),
            Number::from_literal("1.0").unwrap()
        );
        assert_eq!(
            Number::from_literal("1").unwrap(),
            Number::from_literal("10e-1").unwrap()
        );
        assert_eq!(
            Number::from_literal("0").unwrap(),
            Number::from_literal("-0.000").unwrap()
        );
        assert_ne!(
            Number::from_literal("12345678901234567890").unwrap(),
            Number::from_literal("12345678901234567891").unwrap()
        );
        assert_ne!(
            Number::from_literal("0.1").unwrap(),
            Number::from_literal("0.10000000000000001").unwrap()
        );
    }

    #[test]
    fn integral_detection() {
        assert!(Number::from_literal("2").unwrap().is_integral());
        assert!(Number::from_literal("2.0").unwrap().is_integral());
        assert!(Number::from_literal("1e2").unwrap().is_integral());
        assert!(!Number::from_literal("1.5").unwrap().is_integral());
        assert!(Number::from_literal("0").unwrap().is_integral());
    }

    #[test]
    fn from_f64() {
        assert_eq!(Number::from_f64(2.75).unwrap().as_str(), "2.75");
        assert_eq!(Number::from_f64(3.0).unwrap().as_str(), "3");
        assert!(Number::from_f64(f64::NAN).is_none());
        assert!(Number::from_f64(1e300).is_some());
    }

    #[test]
    fn key_order_matches_utf16() {
        assert_eq!(compare_keys("a", "b"), Ordering::Less);
        assert_eq!(compare_keys("B", "a"), Ordering::Less);
        // U+FF5E (BMP, after surrogates) sorts after U+1F600 in UTF-16.
        assert_eq!(compare_keys("\u{FF5E}", "\u{1F600}"), Ordering::Greater);
    }
}
