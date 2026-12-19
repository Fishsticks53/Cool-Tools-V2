//! CodePack: deterministic, read-only packing of a project folder into
//! Markdown bundles for an AI assistant (SRS 3.1).
//!
//! The scanned project is never written to. Ignored directories are pruned
//! before descending (FR-CP-007), and output for a fixed input is
//! byte-identical across runs (BR-CP-001). No LLM is ever called.

pub mod bundle;
pub mod export;
pub mod git;
pub mod manifest;
pub mod scan;
pub mod security;

use std::sync::atomic::{AtomicBool, Ordering};

/// User options (defaults match the previous version).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Options {
    pub include_lockfiles: bool,
    pub max_file_bytes: u64,
    pub bundle_target_chars: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            include_lockfiles: true,
            max_file_bytes: 1_048_576,
            bundle_target_chars: 250_000,
        }
    }
}

/// Why a file or folder was left out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Category {
    Sensitive,
    Binary,
    TooLarge,
    Ignored,
    Unreadable,
}

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Category::Sensitive => "sensitive",
            Category::Binary => "binary",
            Category::TooLarge => "too large",
            Category::Ignored => "ignored",
            Category::Unreadable => "unreadable",
        }
    }
}

/// One omitted file, or one pruned directory (path ends with `/`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Omission {
    pub path: String,
    pub category: Category,
    pub reason: String,
}

/// Progress reports and cancellation for long scans.
pub struct Control<'a> {
    pub cancel: &'a AtomicBool,
    pub progress: &'a (dyn Fn(Progress) + Sync),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    Scanning { files_seen: usize },
    Bundling { done: usize, total: usize },
    Writing,
}

impl Control<'_> {
    pub(crate) fn check(&self) -> Result<(), cooltools_core::AppError> {
        if self.cancel.load(Ordering::Relaxed) {
            Err(cooltools_core::AppError::new(
                cooltools_core::ErrorCode::Cancelled,
                "Cancelled",
            ))
        } else {
            Ok(())
        }
    }
}

/// A control that never cancels and ignores progress (tests, simple calls).
pub fn no_control<R>(f: impl FnOnce(&Control) -> R) -> R {
    let cancel = AtomicBool::new(false);
    let progress = |_p: Progress| {};
    f(&Control {
        cancel: &cancel,
        progress: &progress,
    })
}
