//! Shared building blocks for every Cool Tools crate: typed errors, atomic
//! JSON storage and path containment checks. No UI and no Windows APIs here.

pub mod error;
pub mod paths;
pub mod process;
pub mod storage;

pub use error::{AppError, ErrorCode};
