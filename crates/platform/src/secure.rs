//! Security services for Key Vault (SRS 3.4): system random numbers, DPAPI
//! protection of the master key, Windows Hello verification, a
//! workstation-lock check, and a clipboard copy kept out of clipboard
//! history and cloud sync.

#[cfg(not(windows))]
use cooltools_core::AppError;
use cooltools_core::error::Result;

/// Fills `buf` from the operating system's secure random generator.
pub fn random_bytes(buf: &mut [u8]) -> Result<()> {
    #[cfg(windows)]
    {
        crate::windows_secure::random_bytes(buf)
    }
    #[cfg(not(windows))]
    {
        use std::io::Read;
        std::fs::File::open("/dev/urandom")
            .and_then(|mut f| f.read_exact(buf))
            .map_err(|e| AppError::io("read random numbers", &e))
    }
}

/// Encrypts `data` for the current Windows user (DPAPI, no UI).
pub fn protect(data: &[u8]) -> Result<Vec<u8>> {
    #[cfg(windows)]
    {
        crate::windows_secure::protect(data)
    }
    #[cfg(not(windows))]
    {
        let _ = data;
        Err(AppError::unsupported("DPAPI is only available on Windows"))
    }
}

/// Decrypts data protected by [`protect`] for the same Windows user.
/// The caller should wipe the result after use.
pub fn unprotect(data: &[u8]) -> Result<Vec<u8>> {
    #[cfg(windows)]
    {
        crate::windows_secure::unprotect(data)
    }
    #[cfg(not(windows))]
    {
        let _ = data;
        Err(AppError::unsupported("DPAPI is only available on Windows"))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelloStatus {
    Available,
    NoDevice,
    NotSetUp,
    DisabledByPolicy,
    Busy,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HelloResult {
    Verified,
    Canceled,
    NoDevice,
    NotSetUp,
    DisabledByPolicy,
    Busy,
    RetriesExhausted,
    Unknown,
}

/// Whether Windows Hello can verify the user on this PC.
pub fn hello_status() -> HelloStatus {
    #[cfg(windows)]
    {
        crate::windows_secure::hello_status()
    }
    #[cfg(not(windows))]
    {
        HelloStatus::NoDevice
    }
}

/// Asks the user to verify with Windows Hello (PIN, face or fingerprint),
/// with the prompt attached to `owner`. Blocks until they answer, so call
/// it from a worker thread.
pub fn hello_verify(owner: crate::dialogs::Owner, message: &str) -> Result<HelloResult> {
    #[cfg(windows)]
    {
        crate::windows_secure::hello_verify(owner, message)
    }
    #[cfg(not(windows))]
    {
        let _ = (owner, message);
        Err(AppError::unsupported(
            "Windows Hello is only available on Windows",
        ))
    }
}

/// True while the Windows session is locked (or the secure desktop shows).
pub fn workstation_locked() -> bool {
    #[cfg(windows)]
    {
        crate::windows_secure::workstation_locked()
    }
    #[cfg(not(windows))]
    {
        false
    }
}

/// Copies a secret: marked so clipboard history, cloud clipboard and
/// clipboard monitors skip it (FR-KV-007).
pub fn copy_secret(text: &str) -> Result<()> {
    #[cfg(windows)]
    {
        crate::windows_secure::copy_secret(text)
    }
    #[cfg(not(windows))]
    {
        let _ = text;
        Err(AppError::unsupported(
            "The clipboard is only available on Windows",
        ))
    }
}

/// Empties the clipboard only if it still holds exactly `text`. Returns
/// whether it was cleared.
pub fn clear_clipboard_if(text: &str) -> Result<bool> {
    #[cfg(windows)]
    {
        crate::windows_secure::clear_clipboard_if(text)
    }
    #[cfg(not(windows))]
    {
        let _ = text;
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn random_bytes_vary() {
        let mut a = [0u8; 32];
        let mut b = [0u8; 32];
        super::random_bytes(&mut a).unwrap();
        super::random_bytes(&mut b).unwrap();
        assert_ne!(a, b);
        assert_ne!(a, [0u8; 32]);
    }

    #[cfg(windows)]
    #[test]
    fn dpapi_round_trip() {
        let secret = b"cool tools master key test";
        let blob = super::protect(secret).unwrap();
        assert!(!blob.windows(secret.len()).any(|w| w == secret));
        assert_eq!(super::unprotect(&blob).unwrap(), secret);
        let mut bad = blob.clone();
        let n = bad.len();
        bad[n - 5] ^= 0xff;
        assert!(super::unprotect(&bad).is_err());
    }
}
