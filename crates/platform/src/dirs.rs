//! Per-user folders (SRS 1.4).

use std::path::PathBuf;

/// `%LOCALAPPDATA%\CoolTools` on Windows; `$XDG_DATA_HOME/cooltools` or
/// `~/.local/share/cooltools` elsewhere (development only).
pub fn data_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(base) = std::env::var_os("LOCALAPPDATA") {
            return PathBuf::from(base).join("CoolTools");
        }
    }
    if let Some(base) = std::env::var_os("XDG_DATA_HOME") {
        return PathBuf::from(base).join("cooltools");
    }
    home_dir()
        .map(|h| h.join(".local").join("share").join("cooltools"))
        .unwrap_or_else(|| std::env::temp_dir().join("cooltools"))
}

/// Default outputs folder: `Documents\CoolTools\outputs`.
pub fn default_outputs_dir() -> PathBuf {
    home_dir()
        .map(|h| h.join("Documents").join("CoolTools").join("outputs"))
        .unwrap_or_else(|| data_dir().join("outputs"))
}

/// Where settings are stored.
pub fn settings_file() -> PathBuf {
    data_dir().join("settings.json")
}

fn home_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    let var = "USERPROFILE";
    #[cfg(not(windows))]
    let var = "HOME";
    std::env::var_os(var).map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    #[test]
    fn folders_are_named_for_the_app() {
        let d = super::data_dir();
        let name = d.file_name().unwrap().to_string_lossy().to_lowercase();
        assert_eq!(name, "cooltools");
        assert!(super::default_outputs_dir().ends_with("outputs"));
        assert!(super::settings_file().ends_with("settings.json"));
    }
}
