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

/// Opens a local `http://` address in the default browser. Only loopback
/// addresses built by Cool Tools are accepted (PortPilot's "Open in
/// browser").
pub fn open_local_url(url: &str) -> Result<()> {
    let rest = url.strip_prefix("http://").unwrap_or("");
    let host_end = rest.find('/').unwrap_or(rest.len());
    let host = &rest[..host_end];
    let local = host.starts_with("127.0.0.1:")
        || host.starts_with("localhost:")
        || host.starts_with("[::1]:");
    let safe_chars = url
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/:.[]-_".contains(c));
    if !local || !safe_chars {
        return Err(AppError::invalid(
            "Only local addresses can be opened from Cool Tools.",
        ));
    }
    #[cfg(windows)]
    let program = "explorer.exe";
    #[cfg(target_os = "macos")]
    let program = "open";
    #[cfg(all(unix, not(target_os = "macos")))]
    let program = "xdg-open";
    std::process::Command::new(program)
        .arg(url)
        .spawn()
        .map(|_| ())
        .map_err(|e| AppError::io("open the browser", &e))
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

#[cfg(test)]
mod tests {
    #[test]
    fn only_local_urls_open() {
        for bad in [
            "https://127.0.0.1:3000/",
            "http://example.com:80/",
            "http://127.0.0.1.evil.com/",
            "http://127.0.0.1:3000/?a=b&c",
            "file:///C:/Windows",
            "http://127.0.0.1:3000/\" calc",
        ] {
            assert!(super::open_local_url(bad).is_err(), "{bad}");
        }
    }
}
