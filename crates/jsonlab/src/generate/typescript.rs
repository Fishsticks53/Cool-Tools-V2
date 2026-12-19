//! TypeScript interfaces. Fields sorted; optional when missing from some
//! samples; stable sorted unions; no guessing of string formats.

use super::{Defs, is_plain_object, pascal_words, sort_types, sorted_keys};
use crate::format::quote;
use crate::value::Value;

const KEYWORDS: &[&str] = &[
    "any",
    "boolean",
    "class",
    "const",
    "declare",
    "enum",
    "export",
    "extends",
    "false",
    "function",
    "if",
    "implements",
    "import",
    "infer",
    "interface",
    "keyof",
    "let",
    "module",
    "namespace",
    "never",
    "new",
    "null",
    "number",
    "object",
    "private",
    "protected",
    "public",
    "readonly",
    "return",
    "static",
    "string",
    "super",
    "this",
    "throw",
    "true",
    "type",
    "undefined",
    "unknown",
    "var",
    "void",
    "while",
    "with",
    "yield",
];

fn type_name(name: &str) -> String {
    let mut r = pascal_words(name);
    if r.is_empty() {
        r = "Nested".into();
    }
    if !r.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_' || c == '$') {
        r = format!("Model{r}");
    }
    if KEYWORDS.contains(&r.to_lowercase().as_str()) {
        r.push_str("Model");
    }
    r
}

fn prop_key(k: &str) -> String {
    let ident = k.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_' || c == '$')
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$');
    if ident && !KEYWORDS.contains(&k) {
        k.to_string()
    } else {
        quote(k)
    }
}

struct Gen {
    defs: Defs,
}

impl Gen {
    fn infer(&mut self, v: &Value, prop: &str) -> String {
        match v {
            Value::Null => "null".into(),
            Value::String(_) => "string".into(),
            Value::Number(_) => "number".into(),
            Value::Bool(_) => "boolean".into(),
            Value::Array(items) => {
                if items.is_empty() {
                    return "unknown[]".into();
                }
                if items.iter().all(is_plain_object) {
                    let sub = type_name(prop);
                    let samples: Vec<&Value> = items.iter().collect();
                    self.model_from_samples(&samples, &sub);
                    return format!("{sub}[]");
                }
                let types = sort_types(
                    items
                        .iter()
                        .map(|x| self.infer(x, &format!("{prop}Item")))
                        .collect(),
                );
                if types.len() == 1 {
                    format!("{}[]", types[0])
                } else {
                    format!("({})[]", types.join(" | "))
                }
            }
            Value::Object(_) => {
                let sub = type_name(prop);
                self.object(v, &sub);
                sub
            }
        }
    }

    fn object(&mut self, v: &Value, name: &str) {
        let Value::Object(entries) = v else { return };
        let mut lines = Vec::new();
        for k in sorted_keys(entries.iter().map(|(k, _)| k)) {
            let child = v.get(k).unwrap_or(&Value::Null);
            let t = self.infer(child, k);
            lines.push(format!("  {}: {t};", prop_key(k)));
        }
        self.defs.set(
            name,
            format!("export interface {name} {{\n{}\n}}", lines.join("\n")),
        );
    }

    fn model_from_samples(&mut self, samples: &[&Value], name: &str) {
        if samples.is_empty() {
            self.defs.set(name, format!("export interface {name} {{}}"));
            return;
        }
        // key -> (count, scalar types, nested objects), in first-seen order
        let mut stats: Vec<(String, usize, Vec<String>, Vec<&Value>)> = Vec::new();
        for s in samples {
            let Value::Object(entries) = s else { continue };
            for (k, v) in entries {
                let at = match stats.iter().position(|(n, ..)| n == k) {
                    Some(i) => i,
                    None => {
                        stats.push((k.clone(), 0, Vec::new(), Vec::new()));
                        stats.len() - 1
                    }
                };
                stats[at].1 += 1;
                if is_plain_object(v) {
                    stats[at].3.push(v);
                } else {
                    let t = self.infer(v, k);
                    stats[at].2.push(t);
                }
            }
        }
        stats.sort_by(|a, b| crate::value::compare_keys(&a.0, &b.0));
        let mut lines = Vec::new();
        for (k, count, types, subs) in stats {
            let mut types = types;
            if !subs.is_empty() {
                let sub = type_name(&k);
                self.model_from_samples(&subs, &sub);
                types.push(sub);
            }
            let types = sort_types(types);
            let t = if types.is_empty() {
                "unknown".to_string()
            } else {
                types.join(" | ")
            };
            let opt = if count < samples.len() { "?" } else { "" };
            lines.push(format!("  {}{opt}: {t};", prop_key(&k)));
        }
        self.defs.set(
            name,
            format!("export interface {name} {{\n{}\n}}", lines.join("\n")),
        );
    }
}

/// Generates TypeScript for `v`, naming the root type `root_name`.
pub fn generate(v: &Value, root_name: &str) -> String {
    let root = type_name(root_name);
    let mut g = Gen {
        defs: Defs::default(),
    };
    match v {
        Value::Array(items) if items.iter().all(is_plain_object) => {
            let samples: Vec<&Value> = items.iter().collect();
            g.model_from_samples(&samples, &root);
        }
        Value::Array(_) => {
            let t = g.infer(v, "Root");
            let mut out = g.defs.emit(&root);
            out.push(format!("export type {root} = {t};"));
            return out.join("\n\n");
        }
        Value::Object(_) => g.object(v, &root),
        _ => return format!("export type {root} = {};", g.infer(v, "Value")),
    }
    g.defs.emit(&root).join("\n\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    #[test]
    fn flat_object_sorted() {
        let ts = generate(
            &parse(r#"{"name":"Cool Tools","version":2,"active":true,"notes":null}"#).unwrap(),
            "AppConfig",
        );
        assert_eq!(
            ts,
            "export interface AppConfig {\n  active: boolean;\n  name: string;\n  notes: null;\n  version: number;\n}"
        );
    }

    #[test]
    fn nested_interfaces() {
        let ts = generate(
            &parse(r#"{"user":{"id":1,"username":"alice"},"settings":{"theme":"dark"}}"#).unwrap(),
            "Root",
        );
        for want in [
            "export interface User {",
            "  id: number;",
            "  username: string;",
            "export interface Settings {",
            "  theme: string;",
            "export interface Root {",
            "  settings: Settings;",
            "  user: User;",
        ] {
            assert!(ts.contains(want), "{want} in\n{ts}");
        }
        assert!(
            ts.ends_with("  user: User;\n}"),
            "root interface comes last"
        );
    }

    #[test]
    fn optional_and_unions_model_from_samples() {
        let ts = generate(&parse(r#"[{"id":1,"name":"First","tag":"dev"},{"id":2,"name":"Second"},{"id":3,"name":42,"count":10}]"#).unwrap(), "Item");
        for want in [
            "id: number;",
            "name: number | string;",
            "count?: number;",
            "tag?: string;",
        ] {
            assert!(ts.contains(want), "{want} in\n{ts}");
        }
    }

    #[test]
    fn primitive_and_empty_arrays() {
        let ts = generate(
            &parse(r#"{"tags":["a","b"],"emptyList":[]}"#).unwrap(),
            "Doc",
        );
        assert!(ts.contains("emptyList: unknown[];"));
        assert!(ts.contains("tags: string[];"));
        assert_eq!(
            generate(&parse("[1,\"a\"]").unwrap(), "Root"),
            "export type Root = (number | string)[];"
        );
        assert_eq!(
            generate(&parse("5").unwrap(), "Root"),
            "export type Root = number;"
        );
    }

    #[test]
    fn quotes_keys_and_sanitises_names() {
        let ts = generate(
            &parse(r#"{"display-name":"Cool Tools"}"#).unwrap(),
            "123-config",
        );
        assert!(ts.contains("export interface Model123Config"));
        assert!(ts.contains("  \"display-name\": string;"));
    }
}
