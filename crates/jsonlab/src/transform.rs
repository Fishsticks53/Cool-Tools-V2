//! Value transforms: recursive key sort and null-property removal.

use crate::value::{Value, compare_keys};

/// Sorts object keys at every level. Array order is never changed.
pub fn sort_keys(v: &Value) -> Value {
    match v {
        Value::Array(items) => Value::Array(items.iter().map(sort_keys).collect()),
        Value::Object(entries) => {
            let mut sorted: Vec<(String, Value)> = entries
                .iter()
                .map(|(k, v)| (k.clone(), sort_keys(v)))
                .collect();
            sorted.sort_by(|a, b| compare_keys(&a.0, &b.0));
            Value::Object(sorted)
        }
        other => other.clone(),
    }
}

/// Removes object properties whose value is `null`, at every level. Nulls
/// inside arrays are kept so array positions don't shift.
pub fn strip_nulls(v: &Value) -> Value {
    match v {
        Value::Array(items) => Value::Array(items.iter().map(strip_nulls).collect()),
        Value::Object(entries) => Value::Object(
            entries
                .iter()
                .filter(|(_, v)| !matches!(v, Value::Null))
                .map(|(k, v)| (k.clone(), strip_nulls(v)))
                .collect(),
        ),
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::minify;
    use crate::parse;

    fn keys(v: &Value) -> Vec<&str> {
        match v {
            Value::Object(e) => e.iter().map(|(k, _)| k.as_str()).collect(),
            _ => panic!("not an object"),
        }
    }

    #[test]
    fn sorts_recursively() {
        let v = sort_keys(&parse(r#"{"z":1,"a":2,"m":{"beta":"b","alpha":"a"}}"#).unwrap());
        assert_eq!(keys(&v), ["a", "m", "z"]);
        assert_eq!(keys(v.get("m").unwrap()), ["alpha", "beta"]);
        assert_eq!(minify(&v), r#"{"a":2,"m":{"alpha":"a","beta":"b"},"z":1}"#);
    }

    #[test]
    fn keeps_array_order() {
        let v = sort_keys(&parse(r#"[{"z":10,"a":20},{"y":30,"b":40},"string",null]"#).unwrap());
        let Value::Array(items) = v else { panic!() };
        assert_eq!(items.len(), 4);
        assert_eq!(keys(&items[0]), ["a", "z"]);
        assert_eq!(keys(&items[1]), ["b", "y"]);
        assert_eq!(items[2], Value::str("string"));
        assert_eq!(items[3], Value::Null);
    }

    #[test]
    fn strips_object_nulls_only() {
        let v = strip_nulls(&parse(r#"{"a":null,"b":"keep","c":{"c1":null,"c2":42}}"#).unwrap());
        assert_eq!(minify(&v), r#"{"b":"keep","c":{"c2":42}}"#);
        let v = strip_nulls(
            &parse(r#"{"nullableProp":null,"listWithNulls":[null,1,"text",null,{"itemProp":null,"valid":true}]}"#)
                .unwrap(),
        );
        assert_eq!(
            minify(&v),
            r#"{"listWithNulls":[null,1,"text",null,{"valid":true}]}"#
        );
    }

    #[test]
    fn primitive_roots_are_unchanged() {
        for t in ["null", "123", "\"test\""] {
            let v = parse(t).unwrap();
            assert_eq!(strip_nulls(&v), v);
            assert_eq!(sort_keys(&v), v);
        }
    }
}
