//! Opening folders and files in Explorer. Uses a fixed argument vector, no
//! shell string (SEC-003).

use cooltools_core::{AppError, error::Result};
use std::path::Path;

/// Opens `dir` in Windows Explorer.
pub fn open_folder(dir: &Path) -> Result<()> {
    if !dir.is_dir() {
        return Err(AppError::new(
            cooltools_core::ErrorCode::NotFound,
            format!("The folder {} doesn't exist", dir.display()),
        ));
    }
    #[cfg(windows)]
    let program = "explorer.exe";
    #[cfg(target_os = "macos")]
    let program = "open";
    #[cfg(all(unix, not(target_os = "macos")))]
    let program = "xdg-open";
    std::process::Command::new(program)
        .arg(dir)
        .spawn()
        .map(|_| ())
        .map_err(|e| AppError::io("open the folder", &e))
}

/// Opens Explorer with `file` selected.
pub fn reveal_file(file: &Path) -> Result<()> {
    #[cfg(windows)]
    {
        let mut arg = std::ffi::OsString::from("/select,");
        arg.push(file.as_os_str());
        std::process::Command::new("explorer.exe")
            .arg(arg)
            .spawn()
            .map(|_| ())
            .map_err(|e| AppError::io("open the folder", &e))
    }
    #[cfg(not(windows))]
    {
        open_folder(file.parent().unwrap_or(Path::new(".")))
    }
}

/// Opens a terminal in `dir`: Windows Terminal when installed, otherwise a
/// Command Prompt window.
pub fn open_terminal(dir: &Path) -> Result<()> {
    if !dir.is_dir() {
        return Err(AppError::new(
            cooltools_core::ErrorCode::NotFound,
            format!("The folder {} doesn't exist", dir.display()),
        ));
    }
    #[cfg(windows)]
    {
        let wt = std::process::Command::new("wt.exe")
            .arg("-d")
            .arg(dir)
            .spawn();
        if wt.is_ok() {
            return Ok(());
        }
        std::process::Command::new("cmd.exe")
            .args(["/c", "start", "", "/D"])
            .arg(dir)
            .arg("cmd.exe")
            .spawn()
            .map(|_| ())
            .map_err(|e| AppError::io("open a terminal", &e))
    }
    #[cfg(not(windows))]
    {
        Err(AppError::unsupported(
            "Opening a terminal is only supported on Windows.",
        ))
    }
}
