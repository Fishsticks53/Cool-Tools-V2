//! Text-in, text-out entry points used by the UI. Every action works on the
//! whole document in Rust, so it runs at any size (the editor widget is not
//! involved).

use crate::convert::{toml_conv, yaml};
use crate::diff::{DiffItem, diff};
use crate::format::{minify, pretty};
use crate::generate::{pydantic, typescript};
use crate::parse::{ParseError, parse};
use crate::pointer::{flatten, unflatten};
use crate::transform::{sort_keys, strip_nulls};
use crate::value::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Format,
    Minify,
    SortKeys,
    StripNulls,
    Flatten,
    Unflatten,
    ToYaml,
    FromYaml,
    ToToml,
    FromToml,
    TypeScript,
    Pydantic,
}

impl Action {
    pub const ALL: [Action; 12] = [
        Action::Format,
        Action::Minify,
        Action::SortKeys,
        Action::StripNulls,
        Action::Flatten,
        Action::Unflatten,
        Action::ToYaml,
        Action::FromYaml,
        Action::ToToml,
        Action::FromToml,
        Action::TypeScript,
        Action::Pydantic,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Action::Format => "Format",
            Action::Minify => "Minify",
            Action::SortKeys => "Sort keys",
            Action::StripNulls => "Strip nulls",
            Action::Flatten => "Flatten",
            Action::Unflatten => "Unflatten",
            Action::ToYaml => "JSON → YAML",
            Action::FromYaml => "YAML → JSON",
            Action::ToToml => "JSON → TOML",
            Action::FromToml => "TOML → JSON",
            Action::TypeScript => "TypeScript types",
            Action::Pydantic => "Pydantic models",
        }
    }

    /// File extension for saving this action's output.
    pub fn output_extension(self) -> &'static str {
        match self {
            Action::ToYaml => "yaml",
            Action::ToToml => "toml",
            Action::TypeScript => "ts",
            Action::Pydantic => "py",
            _ => "json",
        }
    }
}

/// Why an action failed. `location` is set for JSON syntax errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionError {
    pub message: String,
    pub location: Option<ParseError>,
}

impl ActionError {
    fn msg(m: impl Into<String>) -> Self {
        Self {
            message: m.into(),
            location: None,
        }
    }
}

impl From<ParseError> for ActionError {
    fn from(e: ParseError) -> Self {
        Self {
            message: e.to_string(),
            location: Some(e),
        }
    }
}

/// Runs `action` on `input`.
pub fn run(action: Action, input: &str) -> Result<String, ActionError> {
    let json = || parse(input).map_err(ActionError::from);
    Ok(match action {
        Action::Format => pretty(&json()?, 2),
        Action::Minify => minify(&json()?),
        Action::SortKeys => pretty(&sort_keys(&json()?), 2),
        Action::StripNulls => pretty(&strip_nulls(&json()?), 2),
        Action::Flatten => {
            let pairs = flatten(&json()?).map_err(|e| ActionError::msg(e.0))?;
            pretty(&Value::Object(pairs), 2)
        }
        Action::Unflatten => {
            let v = json()?;
            let Value::Object(pairs) = v else {
                return Err(ActionError::msg(
                    "Unflatten needs an object whose keys are JSON Pointers, like {\"/a/b\": 1}",
                ));
            };
            pretty(&unflatten(&pairs).map_err(|e| ActionError::msg(e.0))?, 2)
        }
        Action::ToYaml => yaml::json_to_yaml(&json()?),
        Action::FromYaml => pretty(
            &yaml::yaml_to_json(input).map_err(|e| ActionError::msg(e.0))?,
            2,
        ),
        Action::ToToml => toml_conv::json_to_toml(&json()?).map_err(|e| ActionError::msg(e.0))?,
        Action::FromToml => pretty(
            &toml_conv::toml_to_json(input).map_err(|e| ActionError::msg(e.0))?,
            2,
        ),
        Action::TypeScript => typescript::generate(&json()?, "Root"),
        Action::Pydantic => pydantic::generate(&json()?, "RootModel"),
    })
}

/// Result of a JSONPath query: matches as `(pointer, minified value)` and
/// the values as a pretty JSON array.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueryResult {
    pub matches: Vec<(String, String)>,
    pub output: String,
}

pub fn query(input: &str, path: &str) -> Result<QueryResult, ActionError> {
    let v = parse(input)?;
    let found = crate::jsonpath::query(&v, path).map_err(|e| ActionError::msg(e.0))?;
    let values = Value::Array(found.iter().map(|m| m.value.clone()).collect());
    Ok(QueryResult {
        matches: found
            .iter()
            .map(|m| (display_pointer(&m.pointer), minify(m.value)))
            .collect(),
        output: pretty(&values, 2),
    })
}

/// Diffs two JSON texts. Errors name which side failed to parse.
pub fn diff_texts(left: &str, right: &str) -> Result<Vec<DiffItem>, ActionError> {
    let l = parse(left).map_err(|e| ActionError {
        message: format!("Left side: {e}"),
        location: Some(e),
    })?;
    let r = parse(right).map_err(|e| ActionError::msg(format!("Right side: {e}")))?;
    Ok(diff(&l, &r))
}

/// The root pointer is the empty string; show it as `/` (root) for people.
pub fn display_pointer(p: &str) -> String {
    if p.is_empty() {
        "(root)".into()
    } else {
        p.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_action_runs_on_a_sample() {
        let input = r#"{"b":{"x":null,"y":[1,2]},"a":"text"}"#;
        for a in Action::ALL {
            let r = match a {
                Action::FromYaml => run(a, "a: 1"),
                Action::FromToml => run(a, "a = 1"),
                Action::Unflatten => run(a, r#"{"/a/b":1}"#),
                Action::ToToml => run(a, r#"{"a":1}"#),
                _ => run(a, input),
            };
            assert!(r.is_ok(), "{a:?}: {r:?}");
        }
    }

    #[test]
    fn syntax_errors_carry_location() {
        let e = run(Action::Format, "{\"a\": }").unwrap_err();
        let loc = e.location.unwrap();
        assert_eq!((loc.line, loc.column), (1, 7));
    }

    #[test]
    fn query_lists_pointers() {
        let r = query(r#"{"a":[{"b":1},{"b":2}]}"#, "$.a[*].b").unwrap();
        assert_eq!(
            r.matches,
            vec![("/a/0/b".into(), "1".into()), ("/a/1/b".into(), "2".into())]
        );
        assert_eq!(r.output, "[\n  1,\n  2\n]");
    }

    #[test]
    fn large_documents_are_fast() {
        // About 5 MB of JSON: every action is pure Rust on the data.
        let mut s = String::from("[");
        for i in 0..60_000 {
            if i > 0 {
                s.push(',');
            }
            s.push_str(&format!(r#"{{"id":{i},"name":"item number {i}","tags":["a","b"],"price":{i}.25,"meta":null}}"#));
        }
        s.push(']');
        assert!(s.len() > 4_000_000);
        let start = std::time::Instant::now();
        let out = run(Action::SortKeys, &s).unwrap();
        let q = query(&s, "$..price").unwrap();
        assert_eq!(q.matches.len(), 60_000);
        assert!(out.len() > s.len());
        // Generous bound so debug builds on slow CI pass; release is far faster.
        assert!(start.elapsed().as_secs() < 30, "took {:?}", start.elapsed());
    }
}
