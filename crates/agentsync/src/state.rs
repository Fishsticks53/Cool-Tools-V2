//! What the app last wrote into each file, so later edits made outside the
//! app can be noticed (drift). Stored as JSON in the app's data folder.

use cooltools_core::storage;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncState {
    pub schema: u32,
    /// Target file path -> fingerprint of the block content the app wrote.
    pub written: BTreeMap<String, String>,
}

impl SyncState {
    pub fn load(path: &Path) -> SyncState {
        storage::load_json::<SyncState>(path)
            .map(|l| l.into_value())
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> cooltools_core::error::Result<()> {
        let mut s = self.clone();
        s.schema = 1;
        storage::save_json(path, &s)
    }

    pub fn key(target: &Path) -> String {
        target.to_string_lossy().replace('\\', "/")
    }

    pub fn last_written(&self, target: &Path) -> Option<&str> {
        self.written.get(&Self::key(target)).map(String::as_str)
    }

    pub fn record(&mut self, target: &Path, fingerprint: String) {
        self.written.insert(Self::key(target), fingerprint);
    }
}

pub fn state_file(data_dir: &Path) -> PathBuf {
    data_dir.join("agentsync").join("state.json")
}
