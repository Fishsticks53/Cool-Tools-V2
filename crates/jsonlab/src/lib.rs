//! JSONLab logic: a lossless JSON model, parsing with exact error positions,
//! formatting, transforms, RFC 6901 flatten/unflatten, a zero-eval JSONPath
//! engine, YAML/TOML conversion, structural diff and type generators.
//!
//! Numbers are kept exactly as written (the owner chose exact numbers), so
//! `1.10`, `1e400` and 30-digit integers survive Format, Sort and Diff
//! unchanged. No dynamic evaluation of any kind happens here.

pub mod actions;
pub mod convert;
pub mod diff;
pub mod format;
pub mod generate;
pub mod jsonpath;
pub mod parse;
pub mod pointer;
pub mod transform;
pub mod value;

pub use parse::{ParseError, parse};
pub use value::{Number, Value};
