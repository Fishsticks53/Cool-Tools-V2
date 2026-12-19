//! Typed errors with a stable code and a human message (FR-X-002).

use std::fmt;

/// Stable error codes. The UI maps these to plain-language text; the code
/// itself is only shown under a "Details" disclosure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ErrorCode {
    Io,
    NotFound,
    PermissionDenied,
    InvalidInput,
    Corrupt,
    TooLarge,
    PathEscape,
    Unsupported,
    Cancelled,
    /// Another operation on the same item is running.
    Busy,
    Internal,
}

impl ErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::Io => "io_error",
            ErrorCode::NotFound => "not_found",
            ErrorCode::PermissionDenied => "permission_denied",
            ErrorCode::InvalidInput => "invalid_input",
            ErrorCode::Corrupt => "corrupt_data",
            ErrorCode::TooLarge => "too_large",
            ErrorCode::PathEscape => "path_escape",
            ErrorCode::Unsupported => "unsupported",
            ErrorCode::Cancelled => "cancelled",
            ErrorCode::Busy => "busy",
            ErrorCode::Internal => "internal_error",
        }
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// An error that is safe to show to the user.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct AppError {
    pub code: ErrorCode,
    pub message: String,
}

impl AppError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::InvalidInput, message)
    }

    pub fn unsupported(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::Unsupported, message)
    }

    /// Wraps an I/O error with a short description of what was being done.
    /// The raw OS text is kept because it helps (for example "Access is denied").
    pub fn io(action: &str, err: &std::io::Error) -> Self {
        let code = match err.kind() {
            std::io::ErrorKind::NotFound => ErrorCode::NotFound,
            std::io::ErrorKind::PermissionDenied => ErrorCode::PermissionDenied,
            _ => ErrorCode::Io,
        };
        Self::new(code, format!("Couldn't {action}: {err}"))
    }
}

pub type Result<T> = std::result::Result<T, AppError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn io_errors_map_to_stable_codes() {
        let e = std::io::Error::from(std::io::ErrorKind::NotFound);
        assert_eq!(AppError::io("read the file", &e).code, ErrorCode::NotFound);
        let e = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
        assert_eq!(
            AppError::io("read the file", &e).code,
            ErrorCode::PermissionDenied
        );
    }

    #[test]
    fn display_is_the_human_message() {
        let e = AppError::invalid("Pick a folder first");
        assert_eq!(e.to_string(), "Pick a folder first");
        assert_eq!(e.code.as_str(), "invalid_input");
    }
}
