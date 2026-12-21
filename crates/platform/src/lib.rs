//! Operating-system services behind small safe functions. All `unsafe` code
//! in Cool Tools lives in this crate (NFR-005), in the `windows_*` modules, and
//! every block carries a safety comment. On other systems the functions
//! return an `unsupported` error so tool logic still builds and tests run.

pub mod clipboard;
pub mod clock;
pub mod desktop;
pub mod dialogs;
pub mod dirs;
pub mod procnet;
pub mod secure;
pub mod shell;

#[cfg(target_os = "linux")]
mod procnet_linux;
#[cfg(windows)]
mod windows_desktop;
#[cfg(windows)]
mod windows_impl;
#[cfg(windows)]
mod windows_procnet;
#[cfg(windows)]
mod windows_secure;
