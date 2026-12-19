//! Presets: named instruction sets. A few read-only starters ship with the
//! app; the user's own are saved as JSON and can be exported and imported.

use crate::InstructionSet;
use cooltools_core::{AppError, storage};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const SCHEMA: u32 = 1;
/// Imported files bigger than this are refused.
pub const MAX_IMPORT_BYTES: u64 = 2 * 1024 * 1024;
const MAX_NAME: usize = 80;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Preset {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, skip_serializing)]
    pub builtin: bool,
    pub set: InstructionSet,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PresetFile {
    pub schema: u32,
    pub presets: Vec<Preset>,
}

pub fn builtins() -> Vec<Preset> {
    let p = |id: &str, name: &str, description: &str, global: &str| Preset {
        id: id.into(),
        name: name.into(),
        description: description.into(),
        builtin: true,
        set: InstructionSet {
            global: global.into(),
            ..Default::default()
        },
    };
    vec![
        p(
            "builtin-small-diffs",
            "Small, careful changes",
            "Keep edits focused and easy to review.",
            "- Make the smallest change that solves the task.\n- Don't reformat or refactor code you weren't asked to touch.\n- Explain what you changed and why in a few lines.",
        ),
        p(
            "builtin-test-first",
            "Test first",
            "Write or update a failing test before changing code.",
            "- Before changing behaviour, add or update a test that shows the problem.\n- Run the relevant tests after every change and report the result honestly.\n- Never delete or weaken a test to make it pass.",
        ),
        p(
            "builtin-ask-first",
            "Ask before big moves",
            "Stop and ask before risky or wide changes.",
            "- Ask before deleting files, changing dependencies or editing more than a few files.\n- If a requirement is unclear, ask one short question instead of guessing.\n- Never commit secrets or credentials.",
        ),
    ]
}

pub fn presets_file(data_dir: &Path) -> PathBuf {
    data_dir.join("agentsync").join("presets.json")
}

/// The user's presets (built-ins are not stored).
pub fn load(path: &Path) -> Vec<Preset> {
    storage::load_json::<PresetFile>(path)
        .map(|l| l.into_value().presets)
        .unwrap_or_default()
}

pub fn save(path: &Path, presets: &[Preset]) -> Result<(), AppError> {
    let user: Vec<Preset> = presets.iter().filter(|p| !p.builtin).cloned().collect();
    storage::save_json(
        path,
        &PresetFile {
            schema: SCHEMA,
            presets: user,
        },
    )
}

/// A new id that doesn't clash with existing ones.
pub fn new_id(existing: &[Preset], name: &str) -> String {
    let base: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect::<String>()
        .trim_matches('-')
        .chars()
        .take(40)
        .collect();
    let base = if base.is_empty() {
        "preset".to_string()
    } else {
        base
    };
    (1..)
        .map(|n| {
            if n == 1 {
                base.clone()
            } else {
                format!("{base}-{n}")
            }
        })
        .find(|id| !existing.iter().any(|p| &p.id == id))
        .unwrap_or(base)
}

/// Validates and cleans a preset from an untrusted file (FR-AS-026).
fn validate(mut p: Preset) -> Result<Preset, AppError> {
    p.name = p
        .name
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_NAME)
        .collect();
    if p.name.is_empty() {
        return Err(AppError::invalid("A preset in the file has no name"));
    }
    p.description = p
        .description
        .chars()
        .filter(|c| !c.is_control())
        .take(300)
        .collect();
    p.builtin = false;
    Ok(p)
}

/// Reads presets exported by this app. Names are cleaned and ids are made
/// unique against `existing`.
pub fn import(path: &Path, existing: &[Preset]) -> Result<Vec<Preset>, AppError> {
    let meta = std::fs::metadata(path).map_err(|e| AppError::io("open the file", &e))?;
    if meta.len() > MAX_IMPORT_BYTES {
        return Err(AppError::invalid(
            "The file is too large to be a presets file",
        ));
    }
    let text = std::fs::read_to_string(path).map_err(|e| AppError::io("read the file", &e))?;
    let file: PresetFile = serde_json::from_str(&text)
        .map_err(|e| AppError::invalid(format!("This isn't a Cool Tools presets file: {e}")))?;
    if file.schema != SCHEMA {
        return Err(AppError::invalid(format!(
            "This presets file is version {}, and this app reads version {SCHEMA}",
            file.schema
        )));
    }
    let mut all: Vec<Preset> = existing.to_vec();
    let mut added = Vec::new();
    for p in file.presets {
        let mut p = validate(p)?;
        p.id = new_id(&all, &p.name);
        all.push(p.clone());
        added.push(p);
    }
    Ok(added)
}

pub fn export(path: &Path, presets: &[Preset]) -> Result<(), AppError> {
    let list: Vec<Preset> = presets
        .iter()
        .map(|p| Preset {
            builtin: false,
            ..p.clone()
        })
        .collect();
    storage::save_json(
        path,
        &PresetFile {
            schema: SCHEMA,
            presets: list,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins_are_not_saved() {
        let d = tempfile::tempdir().unwrap();
        let f = presets_file(d.path());
        let mut all = builtins();
        all.push(Preset {
            id: "mine".into(),
            name: "Mine".into(),
            description: String::new(),
            builtin: false,
            set: InstructionSet::default(),
        });
        save(&f, &all).unwrap();
        let back = load(&f);
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].id, "mine");
    }

    #[test]
    fn export_then_import_makes_unique_ids_and_cleans_names() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("out.json");
        let p = Preset {
            id: "x".into(),
            name: "  Team\u{7} rules ".into(),
            description: String::new(),
            builtin: true,
            set: InstructionSet {
                global: "g".into(),
                ..Default::default()
            },
        };
        export(&f, std::slice::from_ref(&p)).unwrap();
        let existing = vec![Preset {
            id: "team-rules".into(),
            ..p.clone()
        }];
        let added = import(&f, &existing).unwrap();
        assert_eq!(added[0].name, "Team rules");
        assert_eq!(added[0].id, "team-rules-2");
        assert!(!added[0].builtin);
        assert_eq!(added[0].set.global, "g");
    }

    #[test]
    fn bad_files_are_refused() {
        let d = tempfile::tempdir().unwrap();
        let f = d.path().join("bad.json");
        std::fs::write(&f, "{not json").unwrap();
        assert!(import(&f, &[]).is_err());
        std::fs::write(&f, r#"{"schema":9,"presets":[]}"#).unwrap();
        assert!(import(&f, &[]).unwrap_err().message.contains("version 9"));
    }
}
