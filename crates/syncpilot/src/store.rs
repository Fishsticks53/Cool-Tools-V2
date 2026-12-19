//! Saved repositories, as JSON in the app's data folder.

use crate::model::Repo;
use cooltools_core::{AppError, storage};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StoreFile {
    pub schema: u32,
    pub repos: Vec<Repo>,
}

pub fn store_file(data_dir: &Path) -> PathBuf {
    data_dir.join("syncpilot").join("repos.json")
}

pub fn load(path: &Path) -> Result<(Vec<Repo>, Option<PathBuf>), AppError> {
    Ok(match storage::load_json::<StoreFile>(path)? {
        storage::Loaded::Recovered { value, backup } => (value.repos, Some(backup)),
        l => (l.into_value().repos, None),
    })
}

pub fn save(path: &Path, repos: &[Repo]) -> Result<(), AppError> {
    storage::save_json(
        path,
        &StoreFile {
            schema: 1,
            repos: repos.to_vec(),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discover::suggest_repo;

    #[test]
    fn round_trips_and_recovers_from_corruption() {
        let t = tempfile::tempdir().unwrap();
        let path = store_file(t.path());
        assert_eq!(load(&path).unwrap(), (vec![], None));
        let r = suggest_repo(t.path(), &[]);
        save(&path, std::slice::from_ref(&r)).unwrap();
        assert_eq!(load(&path).unwrap().0, vec![r]);
        std::fs::write(&path, "{ not json").unwrap();
        let (repos, backup) = load(&path).unwrap();
        assert!(repos.is_empty());
        assert!(backup.is_some_and(|b| b.exists()));
    }
}
