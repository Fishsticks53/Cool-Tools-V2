//! User settings, stored as JSON in the data folder (written atomically,
//! with a backup if the file is damaged).

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    pub schema: u32,
    /// 0 follow Windows, 1 dark, 2 light.
    pub theme_mode: u8,
    /// Where tools save results; `None` means the default folder.
    pub outputs_dir: Option<PathBuf>,
    /// What closing the window does: 0 ask, 1 keep running in the
    /// notification area, 2 quit.
    pub close_action: u8,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            schema: 1,
            theme_mode: 0,
            outputs_dir: None,
            close_action: 0,
        }
    }
}

impl AppSettings {
    pub fn outputs_dir(&self) -> PathBuf {
        self.outputs_dir
            .clone()
            .unwrap_or_else(cooltools_platform::dirs::default_outputs_dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_fields_take_defaults() {
        let s: AppSettings = serde_json::from_str(r#"{"theme_mode":2}"#).unwrap();
        assert_eq!(s.theme_mode, 2);
        assert_eq!(s.schema, 1);
        assert!(s.outputs_dir.is_none());
        assert_eq!(s.close_action, 0);
    }

    #[test]
    fn round_trips_through_storage() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let s = AppSettings {
            theme_mode: 1,
            outputs_dir: Some(PathBuf::from("C:/out")),
            ..Default::default()
        };
        cooltools_core::storage::save_json(&path, &s).unwrap();
        let back: AppSettings = cooltools_core::storage::load_json(&path)
            .unwrap()
            .into_value();
        assert_eq!(back, s);
    }
}
