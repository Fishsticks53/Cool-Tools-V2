//! Native file and folder dialogs (FR-X-003): the Windows `IFileOpenDialog`
//! and `IFileSaveDialog`, called directly (owner decision: no extra crate).
//!
//! Each call blocks until the dialog closes, so call it from a worker
//! thread, never the UI thread. `Ok(None)` means the user cancelled; callers
//! must keep their current state in that case.

use cooltools_core::error::Result;
use std::path::PathBuf;

/// A file-type filter such as `("JSON files", "*.json")`.
#[derive(Debug, Clone)]
pub struct Filter {
    pub name: String,
    pub pattern: String,
}

impl Filter {
    pub fn new(name: &str, pattern: &str) -> Self {
        Self {
            name: name.into(),
            pattern: pattern.into(),
        }
    }
}

/// The window that should own the dialog, captured on the UI thread with
/// [`foreground_owner`] and passed to the worker.
#[derive(Debug, Clone, Copy, Default)]
pub struct Owner(pub isize);

/// Captures the current foreground window (our window, since the user just
/// clicked a button in it) so the dialog opens on top of it.
pub fn foreground_owner() -> Owner {
    #[cfg(windows)]
    {
        crate::windows_impl::foreground_window()
    }
    #[cfg(not(windows))]
    {
        Owner(0)
    }
}

pub fn pick_folder(owner: Owner, title: &str) -> Result<Option<PathBuf>> {
    #[cfg(windows)]
    {
        crate::windows_impl::open_dialog(owner, title, &[], true)
    }
    #[cfg(not(windows))]
    {
        let _ = (owner, title);
        Err(unsupported())
    }
}

pub fn pick_file(owner: Owner, title: &str, filters: &[Filter]) -> Result<Option<PathBuf>> {
    #[cfg(windows)]
    {
        crate::windows_impl::open_dialog(owner, title, filters, false)
    }
    #[cfg(not(windows))]
    {
        let _ = (owner, title, filters);
        Err(unsupported())
    }
}

/// Several files at once; an empty list when the dialog was cancelled.
pub fn pick_files(owner: Owner, title: &str, filters: &[Filter]) -> Result<Vec<PathBuf>> {
    #[cfg(windows)]
    {
        crate::windows_impl::open_files_dialog(owner, title, filters)
    }
    #[cfg(not(windows))]
    {
        let _ = (owner, title, filters);
        Err(unsupported())
    }
}

pub fn save_file(
    owner: Owner,
    title: &str,
    default_name: &str,
    filters: &[Filter],
) -> Result<Option<PathBuf>> {
    #[cfg(windows)]
    {
        crate::windows_impl::save_dialog(owner, title, default_name, filters)
    }
    #[cfg(not(windows))]
    {
        let _ = (owner, title, default_name, filters);
        Err(unsupported())
    }
}

#[cfg(not(windows))]
fn unsupported() -> cooltools_core::AppError {
    cooltools_core::AppError::unsupported("File dialogs are only available on Windows")
}
