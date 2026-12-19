//! Plain-text clipboard.

use cooltools_core::error::Result;

/// Puts `text` on the clipboard as Unicode text.
pub fn set_text(text: &str) -> Result<()> {
    #[cfg(windows)]
    {
        crate::windows_impl::set_clipboard_text(text)
    }
    #[cfg(not(windows))]
    {
        let _ = text;
        Err(cooltools_core::AppError::unsupported(
            "The clipboard is only available on Windows",
        ))
    }
}
