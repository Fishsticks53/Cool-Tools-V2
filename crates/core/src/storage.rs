//! Atomic file writes and JSON settings storage with corrupt-file backup.

use crate::error::{AppError, ErrorCode, Result};
use serde::{Serialize, de::DeserializeOwned};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Writes `bytes` to `path` atomically: a sibling temp file is written and
/// flushed to disk, then renamed over the target. Readers never see a
/// half-written file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir).map_err(|e| AppError::io("create the folder", &e))?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| AppError::invalid("The file name is not valid"))?;
    let tmp = dir.join(format!(".{file_name}.{}.tmp", std::process::id()));
    let result = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(AppError::io("save the file", &e));
    }
    Ok(())
}

/// Outcome of loading a JSON file.
#[derive(Debug)]
pub enum Loaded<T> {
    /// The file parsed.
    Ok(T),
    /// The file did not exist; defaults are used.
    Missing(T),
    /// The file was unreadable as JSON; it was moved aside to `backup` and
    /// defaults are used.
    Recovered { value: T, backup: PathBuf },
}

impl<T> Loaded<T> {
    pub fn into_value(self) -> T {
        match self {
            Loaded::Ok(v) | Loaded::Missing(v) | Loaded::Recovered { value: v, .. } => v,
        }
    }
}

/// Loads JSON from `path`. A missing file gives `T::default()`. A corrupt
/// file is renamed to `<name>.corrupt-<n>` so nothing is lost, and defaults
/// are returned.
pub fn load_json<T: DeserializeOwned + Default>(path: &Path) -> Result<Loaded<T>> {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Loaded::Missing(T::default()));
        }
        Err(e) => return Err(AppError::io("read the settings", &e)),
    };
    match serde_json::from_slice::<T>(&bytes) {
        Ok(v) => Ok(Loaded::Ok(v)),
        Err(_) => {
            let backup = (1..)
                .map(|n| path.with_extension(format!("corrupt-{n}")))
                .find(|p| !p.exists())
                .ok_or_else(|| AppError::new(ErrorCode::Internal, "No backup name free"))?;
            std::fs::rename(path, &backup)
                .map_err(|e| AppError::io("move the damaged settings file aside", &e))?;
            Ok(Loaded::Recovered {
                value: T::default(),
                backup,
            })
        }
    }
}

/// Saves `value` as pretty JSON (with a trailing newline) atomically.
pub fn save_json<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let mut text = serde_json::to_string_pretty(value).map_err(|e| {
        AppError::new(
            ErrorCode::Internal,
            format!("Couldn't encode settings: {e}"),
        )
    })?;
    text.push('\n');
    write_atomic(path, text.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
    struct Cfg {
        theme: String,
        count: u32,
    }

    #[test]
    fn round_trip_and_missing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nested/settings.json");
        assert!(matches!(
            load_json::<Cfg>(&path).unwrap(),
            Loaded::Missing(_)
        ));
        let cfg = Cfg {
            theme: "dark".into(),
            count: 3,
        };
        save_json(&path, &cfg).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.ends_with("}\n"));
        assert_eq!(load_json::<Cfg>(&path).unwrap().into_value(), cfg);
    }

    #[test]
    fn corrupt_file_is_backed_up_not_lost() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, b"{not json").unwrap();
        match load_json::<Cfg>(&path).unwrap() {
            Loaded::Recovered { value, backup } => {
                assert_eq!(value, Cfg::default());
                assert_eq!(std::fs::read(&backup).unwrap(), b"{not json");
                assert!(!path.exists());
            }
            other => panic!("expected recovery, got {other:?}"),
        }
    }

    #[test]
    fn atomic_write_replaces_and_leaves_no_temp() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.txt");
        write_atomic(&path, b"one").unwrap();
        write_atomic(&path, b"two").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        let names: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names.len(), 1);
    }
}
