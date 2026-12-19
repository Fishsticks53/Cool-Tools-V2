//! Operating-system services behind small safe functions. All `unsafe` code
//! in Cool Tools lives in this crate (NFR-005), in the `windows` module, and
//! every block carries a safety comment. On other systems the functions
//! return an `unsupported` error so tool logic still builds and tests run.

pub mod clipboard;
pub mod clock;
pub mod dialogs;
pub mod dirs;
pub mod shell;

#[cfg(windows)]
mod windows_impl;
