//! Deterministic type generators (TypeScript interfaces, Pydantic v2 models).

pub mod pydantic;
pub mod typescript;

/// Ordered name → definition map where re-setting a name replaces the text
/// but keeps its first position (like a JavaScript `Map`).
#[derive(Default)]
pub(crate) struct Defs(Vec<(String, String)>);

impl Defs {
    pub(crate) fn set(&mut self, name: &str, def: String) {
        match self.0.iter_mut().find(|(n, _)| n == name) {
            Some(slot) => slot.1 = def,
            None => self.0.push((name.to_string(), def)),
        }
    }

    /// All definitions in insertion order, with `root` moved last.
    pub(crate) fn emit(self, root: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut root_def = None;
        for (n, d) in self.0 {
            if n == root {
                root_def = Some(d);
            } else {
                out.push(d);
            }
        }
        out.extend(root_def);
        out
    }
}

/// Splits on non-alphanumeric ASCII and capitalises each word.
pub(crate) fn pascal_words(name: &str) -> String {
    name.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut cs = w.chars();
            match cs.next() {
                Some(f) => f.to_ascii_uppercase().to_string() + cs.as_str(),
                None => String::new(),
            }
        })
        .collect()
}

pub(crate) fn is_plain_object(v: &crate::Value) -> bool {
    matches!(v, crate::Value::Object(_))
}

pub(crate) fn sorted_keys<'a, I: Iterator<Item = &'a String>>(keys: I) -> Vec<&'a String> {
    let mut k: Vec<&String> = keys.collect();
    k.sort_by(|a, b| crate::value::compare_keys(a, b));
    k
}

/// Sorts type names the way JavaScript's default sort does.
pub(crate) fn sort_types(mut types: Vec<String>) -> Vec<String> {
    types.sort_by(|a, b| crate::value::compare_keys(a, b));
    types.dedup();
    types
}
