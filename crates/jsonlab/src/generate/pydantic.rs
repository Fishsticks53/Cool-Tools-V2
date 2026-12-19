//! Pydantic v2 models. A field missing from some samples becomes
//! `T | None = None`; a field always present but sometimes null becomes a
//! required `T | None`. Python keywords and invalid names get
//! `Field(alias=...)`.

use super::{Defs, is_plain_object, pascal_words, sort_types, sorted_keys};
use crate::format::quote;
use crate::value::Value;
use std::collections::HashSet;

const KEYWORDS: &[&str] = &[
    "False", "None", "True", "and", "as", "assert", "async", "await", "break", "class", "continue",
    "def", "del", "elif", "else", "except", "finally", "for", "from", "global", "if", "import",
    "in", "is", "lambda", "nonlocal", "not", "or", "pass", "raise", "return", "try", "while",
    "with", "yield",
];

fn model_name(name: &str) -> String {
    let mut r = pascal_words(name);
    if r.is_empty() {
        r = "NestedModel".into();
    }
    if !r.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        r = format!("Model{r}");
    }
    if KEYWORDS.contains(&r.as_str()) {
        r.push_str("Model");
    }
    r
}

fn field_name(key: &str, used: &mut HashSet<String>) -> String {
    let mut base: String = key
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if base.is_empty() {
        base = "field".into();
    }
    if !base.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        base = format!("field_{base}");
    }
    if KEYWORDS.contains(&base.as_str()) {
        base.push('_');
    }
    let mut candidate = base.clone();
    let mut n = 2;
    while used.contains(&candidate) {
        candidate = format!("{base}_{n}");
        n += 1;
    }
    used.insert(candidate.clone());
    candidate
}

fn merge_numeric(types: Vec<String>) -> Vec<String> {
    let has_float = types.iter().any(|t| t == "float");
    let types: Vec<String> = types
        .into_iter()
        .filter(|t| !(has_float && t == "int"))
        .collect();
    sort_types(types)
}

type FieldStat<'a> = (String, usize, usize, Vec<String>, Vec<&'a Value>);

struct Gen {
    defs: Defs,
    used_field: bool,
}

impl Gen {
    fn infer(&mut self, v: &Value, prop: &str) -> String {
        match v {
            Value::Null => "None".into(),
            Value::String(_) => "str".into(),
            Value::Number(n) => if n.is_integral() { "int" } else { "float" }.into(),
            Value::Bool(_) => "bool".into(),
            Value::Array(items) => {
                if items.is_empty() {
                    return "list[Any]".into();
                }
                if items.iter().all(is_plain_object) {
                    let sub = model_name(prop);
                    let samples: Vec<&Value> = items.iter().collect();
                    self.model_from_samples(&samples, &sub);
                    return format!("list[{sub}]");
                }
                let types = merge_numeric(
                    items
                        .iter()
                        .map(|x| self.infer(x, &format!("{prop}Item")))
                        .collect(),
                );
                format!("list[{}]", types.join(" | "))
            }
            Value::Object(_) => {
                let sub = model_name(prop);
                self.object(v, &sub);
                sub
            }
        }
    }

    fn line(&mut self, ident: &str, key: &str, ty: &str, default_none: bool) -> String {
        let alias = ident != key;
        if alias {
            self.used_field = true;
        }
        match (alias, default_none) {
            (true, true) => format!(
                "    {ident}: {ty} = Field(default=None, alias={})",
                quote(key)
            ),
            (true, false) => format!("    {ident}: {ty} = Field(alias={})", quote(key)),
            (false, true) => format!("    {ident}: {ty} = None"),
            (false, false) => format!("    {ident}: {ty}"),
        }
    }

    fn object(&mut self, v: &Value, name: &str) {
        let Value::Object(entries) = v else { return };
        let mut used = HashSet::new();
        let mut lines = Vec::new();
        for k in sorted_keys(entries.iter().map(|(k, _)| k)) {
            let ident = field_name(k, &mut used);
            let ty = self.infer(v.get(k).unwrap_or(&Value::Null), k);
            lines.push(self.line(&ident, k, &ty, false));
        }
        self.defs.set(
            name,
            format!("class {name}(BaseModel):\n{}", lines.join("\n")),
        );
    }

    fn model_from_samples(&mut self, samples: &[&Value], name: &str) {
        if samples.is_empty() {
            self.defs
                .set(name, format!("class {name}(BaseModel):\n    pass"));
            return;
        }
        // key -> (present, nulls, types, nested objects), first-seen order
        let mut stats: Vec<FieldStat> = Vec::new();
        for s in samples {
            let Value::Object(entries) = s else { continue };
            for (k, v) in entries {
                let at = match stats.iter().position(|(n, ..)| n == k) {
                    Some(i) => i,
                    None => {
                        stats.push((k.clone(), 0, 0, Vec::new(), Vec::new()));
                        stats.len() - 1
                    }
                };
                stats[at].1 += 1;
                match v {
                    Value::Null => stats[at].2 += 1,
                    Value::Object(_) => stats[at].4.push(v),
                    _ => {
                        let t = self.infer(v, k);
                        stats[at].3.push(t);
                    }
                }
            }
        }
        stats.sort_by(|a, b| crate::value::compare_keys(&a.0, &b.0));
        let mut used = HashSet::new();
        let mut lines = Vec::new();
        for (k, present, nulls, types, subs) in stats {
            let ident = field_name(&k, &mut used);
            let mut types = types;
            if !subs.is_empty() {
                let sub = model_name(&k);
                self.model_from_samples(&subs, &sub);
                types.push(sub);
            }
            let types = merge_numeric(types);
            let mut ty = if types.is_empty() {
                "Any".to_string()
            } else {
                types.join(" | ")
            };
            let absent = present < samples.len();
            if absent || nulls > 0 {
                ty.push_str(" | None");
            }
            lines.push(self.line(&ident, &k, &ty, absent));
        }
        self.defs.set(
            name,
            format!("class {name}(BaseModel):\n{}", lines.join("\n")),
        );
    }
}

/// Generates Pydantic v2 models for `v`, naming the root model `root_name`.
pub fn generate(v: &Value, root_name: &str) -> String {
    let root = model_name(root_name);
    let mut g = Gen {
        defs: Defs::default(),
        used_field: false,
    };
    match v {
        Value::Array(items) if items.iter().all(is_plain_object) => {
            let samples: Vec<&Value> = items.iter().collect();
            g.model_from_samples(&samples, &root);
        }
        Value::Array(_) => {
            let t = g.infer(v, "Root");
            let models = g.defs.emit(&root);
            let import = if g.used_field {
                "from pydantic import BaseModel, Field\n\n\n"
            } else {
                "from pydantic import BaseModel\n\n\n"
            };
            let mut out =
                String::from("from __future__ import annotations\n\nfrom typing import Any\n\n");
            if !models.is_empty() {
                out.push_str(import);
                out.push_str(&models.join("\n\n"));
                out.push_str("\n\n\n");
            }
            out.push_str(&format!("{root} = {t}"));
            return out;
        }
        Value::Object(_) => g.object(v, &root),
        _ => {
            return format!(
                "from __future__ import annotations\n\n{root} = {}",
                g.infer(v, "Value")
            );
        }
    }
    let body = g.defs.emit(&root).join("\n\n");
    let mut out = String::from("from __future__ import annotations\n\n");
    if body.contains("list[Any]") || body.contains(": Any") || body.contains("Any |") {
        out.push_str("from typing import Any\n\n");
    }
    out.push_str(if g.used_field {
        "from pydantic import BaseModel, Field\n\n\n"
    } else {
        "from pydantic import BaseModel\n\n\n"
    });
    out + &body
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse;

    #[test]
    fn flat_model_sorted() {
        let py = generate(
            &parse(r#"{"name":"Cool Tools","version":2,"active":true,"ratio":1.5}"#).unwrap(),
            "AppConfig",
        );
        assert_eq!(
            py,
            "from __future__ import annotations\n\nfrom pydantic import BaseModel\n\n\nclass AppConfig(BaseModel):\n    active: bool\n    name: str\n    ratio: float\n    version: int"
        );
    }

    #[test]
    fn nested_models() {
        let py = generate(
            &parse(r#"{"user":{"id":1,"username":"alice"},"active":true}"#).unwrap(),
            "RootModel",
        );
        for want in [
            "class User(BaseModel):",
            "    id: int",
            "    username: str",
            "class RootModel(BaseModel):",
            "    active: bool",
            "    user: User",
        ] {
            assert!(py.contains(want), "{want} in\n{py}");
        }
    }

    #[test]
    fn absent_vs_nullable() {
        let py = generate(&parse(r#"[{"id":1,"notes":"present","tag":"dev"},{"id":2,"notes":null,"tag":"prod"},{"id":3,"notes":"here"}]"#).unwrap(), "ItemModel");
        assert!(py.contains("    id: int\n"));
        assert!(py.contains("    notes: str | None\n"));
        assert!(py.contains("    tag: str | None = None"));
    }

    #[test]
    fn lists_and_keyword_alias() {
        let py = generate(
            &parse(r#"{"items":["alpha","beta"],"from":"origin"}"#).unwrap(),
            "Message",
        );
        assert!(py.contains("items: list[str]"));
        assert!(py.contains("from_: str = Field(alias=\"from\")"));
        assert!(py.contains("from pydantic import BaseModel, Field"));
    }

    #[test]
    fn invalid_names_aliased_and_model_sanitised() {
        let py = generate(
            &parse(r#"{"display-name":"Cool Tools"}"#).unwrap(),
            "123-config",
        );
        assert!(py.contains("class Model123Config(BaseModel):"));
        assert!(py.contains("display_name: str = Field(alias=\"display-name\")"));
    }

    #[test]
    fn any_is_imported_when_used() {
        let py = generate(&parse(r#"{"empty":[]}"#).unwrap(), "Root");
        assert!(py.contains("from typing import Any"));
        assert!(py.contains("empty: list[Any]"));
        let py = generate(&parse(r#"[1, 2.5]"#).unwrap(), "Root");
        assert!(py.ends_with("Root = list[float]"));
    }
}
