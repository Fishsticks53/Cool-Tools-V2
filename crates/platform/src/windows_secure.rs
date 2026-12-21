//! Windows security calls for Key Vault. Every `unsafe` block calls a
//! documented Win32 function with buffers it owns, as noted inline.

use crate::dialogs::Owner;
use crate::secure::{HelloResult, HelloStatus};
use cooltools_core::{AppError, ErrorCode, error::Result};
use windows::Foundation::IAsyncOperation;
use windows::Security::Credentials::UI::{
    UserConsentVerificationResult, UserConsentVerifier, UserConsentVerifierAvailability,
};
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HLOCAL, HWND, LocalFree};
use windows::Win32::Security::Cryptography::{
    BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom, CRYPT_INTEGER_BLOB,
    CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW,
    SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::System::StationsAndDesktops::{
    CloseDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_SWITCHDESKTOP, OpenInputDesktop, SwitchDesktop,
};
use windows::Win32::System::WinRT::IUserConsentVerifierInterop;
use windows::core::{HSTRING, PCWSTR, w};

fn err(action: &str, e: &windows::core::Error) -> AppError {
    AppError::new(ErrorCode::Io, format!("Couldn't {action}: {}", e.message()))
}

pub fn random_bytes(buf: &mut [u8]) -> Result<()> {
    // SAFETY: `buf` is a writable slice; the system-preferred RNG needs no handle.
    let st = unsafe { BCryptGenRandom(None, buf, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    if st.is_ok() {
        Ok(())
    } else {
        Err(AppError::new(
            ErrorCode::Internal,
            format!(
                "Windows couldn't produce random numbers (status {:#x})",
                st.0
            ),
        ))
    }
}

/// Copies a DPAPI output blob and frees it.
fn take_blob(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    if out.pbData.is_null() {
        return Vec::new();
    }
    // SAFETY: DPAPI returned `cbData` bytes at `pbData`, allocated with LocalAlloc.
    let v = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize) }.to_vec();
    // SAFETY: frees the LocalAlloc block exactly once, after copying it.
    unsafe {
        // Wipe first: the block may hold the decrypted key.
        std::ptr::write_bytes(out.pbData, 0, out.cbData as usize);
        let _ = LocalFree(Some(HLOCAL(out.pbData.cast())));
    }
    v
}

pub fn protect(data: &[u8]) -> Result<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_ptr().cast_mut(),
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: `input` points at `data`, which DPAPI only reads; `out` receives a
    // LocalAlloc block that `take_blob` frees.
    unsafe {
        CryptProtectData(
            &input,
            w!("Cool Tools Key Vault"),
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
    }
    .map_err(|e| err("protect the vault key", &e))?;
    Ok(take_blob(out))
}

pub fn unprotect(data: &[u8]) -> Result<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len() as u32,
        pbData: data.as_ptr().cast_mut(),
    };
    let mut out = CRYPT_INTEGER_BLOB::default();
    // SAFETY: as in `protect`.
    unsafe {
        CryptUnprotectData(
            &input,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
    }
    .map_err(|_| {
        AppError::new(
            ErrorCode::Corrupt,
            "The vault key couldn't be unlocked. It only opens for the Windows user who created it.",
        )
    })?;
    Ok(take_blob(out))
}

pub fn hello_status() -> HelloStatus {
    let Ok(op) = UserConsentVerifier::CheckAvailabilityAsync() else {
        return HelloStatus::Unknown;
    };
    match op.join() {
        Ok(UserConsentVerifierAvailability::Available) => HelloStatus::Available,
        Ok(UserConsentVerifierAvailability::DeviceNotPresent) => HelloStatus::NoDevice,
        Ok(UserConsentVerifierAvailability::NotConfiguredForUser) => HelloStatus::NotSetUp,
        Ok(UserConsentVerifierAvailability::DisabledByPolicy) => HelloStatus::DisabledByPolicy,
        Ok(UserConsentVerifierAvailability::DeviceBusy) => HelloStatus::Busy,
        _ => HelloStatus::Unknown,
    }
}

pub fn hello_verify(owner: Owner, message: &str) -> Result<HelloResult> {
    let interop = windows::core::factory::<UserConsentVerifier, IUserConsentVerifierInterop>()
        .map_err(|e| err("start Windows Hello", &e))?;
    let hwnd = HWND(owner.0 as *mut core::ffi::c_void);
    // SAFETY: `hwnd` is the app's own window (or null); the message is an HSTRING.
    let op: IAsyncOperation<UserConsentVerificationResult> =
        unsafe { interop.RequestVerificationForWindowAsync(hwnd, &HSTRING::from(message)) }
            .map_err(|e| err("start Windows Hello", &e))?;
    let r = op.join().map_err(|e| err("finish Windows Hello", &e))?;
    Ok(match r {
        UserConsentVerificationResult::Verified => HelloResult::Verified,
        UserConsentVerificationResult::Canceled => HelloResult::Canceled,
        UserConsentVerificationResult::DeviceNotPresent => HelloResult::NoDevice,
        UserConsentVerificationResult::NotConfiguredForUser => HelloResult::NotSetUp,
        UserConsentVerificationResult::DisabledByPolicy => HelloResult::DisabledByPolicy,
        UserConsentVerificationResult::DeviceBusy => HelloResult::Busy,
        UserConsentVerificationResult::RetriesExhausted => HelloResult::RetriesExhausted,
        _ => HelloResult::Unknown,
    })
}

pub fn workstation_locked() -> bool {
    // SAFETY: opens the input desktop with switch rights; the handle is closed below.
    match unsafe { OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_SWITCHDESKTOP) } {
        Ok(desk) => {
            // Switching to the current input desktop fails while it is the
            // lock screen or another secure desktop.
            // SAFETY: valid desktop handle from OpenInputDesktop.
            let switched = unsafe { SwitchDesktop(desk) }.is_ok();
            // SAFETY: closes the handle opened above, once.
            let _ = unsafe { CloseDesktop(desk) };
            !switched
        }
        Err(_) => true,
    }
}

/// Places a global memory block with `bytes` on the clipboard as `format`.
/// Must be called with the clipboard open.
unsafe fn put(format: u32, bytes: &[u8]) -> Result<()> {
    // SAFETY (caller): the clipboard is open. The block is allocated, filled
    // with exactly `bytes`, unlocked, and owned by the system once set.
    unsafe {
        let hmem: HGLOBAL =
            GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)).map_err(|e| err("copy", &e))?;
        let ptr = GlobalLock(hmem) as *mut u8;
        if ptr.is_null() {
            return Err(AppError::new(
                ErrorCode::Internal,
                "Couldn't copy: out of memory",
            ));
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
        let _ = GlobalUnlock(hmem);
        SetClipboardData(format, Some(HANDLE(hmem.0))).map_err(|e| err("copy", &e))?;
        Ok(())
    }
}

pub fn copy_secret(text: &str) -> Result<()> {
    let mut wide: Vec<u8> = Vec::with_capacity(text.len() * 2 + 2);
    for u in text.encode_utf16().chain(std::iter::once(0)) {
        wide.extend_from_slice(&u.to_le_bytes());
    }
    let zero = 0u32.to_le_bytes();
    // SAFETY: the clipboard is opened with no owner window and always closed.
    let r = unsafe {
        OpenClipboard(None).map_err(|e| err("open the clipboard", &e))?;
        let r = (|| -> Result<()> {
            EmptyClipboard().map_err(|e| err("clear the clipboard", &e))?;
            put(u32::from(CF_UNICODETEXT.0), &wide)?;
            for name in [
                w!("ExcludeClipboardContentFromMonitorProcessing"),
                w!("CanIncludeInClipboardHistory"),
                w!("CanUploadToCloudClipboard"),
            ] {
                let f = RegisterClipboardFormatW(PCWSTR(name.as_ptr()));
                if f != 0 {
                    put(f, &zero)?;
                }
            }
            Ok(())
        })();
        let _ = CloseClipboard();
        r
    };
    // Wipe our copy of the UTF-16 text.
    wide.iter_mut().for_each(|b| *b = 0);
    r
}

pub fn clear_clipboard_if(text: &str) -> Result<bool> {
    let want: Vec<u16> = text.encode_utf16().collect();
    // SAFETY: the clipboard is opened with no owner and always closed; the
    // text block is only read while locked, within its reported size.
    unsafe {
        OpenClipboard(None).map_err(|e| err("open the clipboard", &e))?;
        let r = (|| -> Result<bool> {
            let Ok(h) = GetClipboardData(u32::from(CF_UNICODETEXT.0)) else {
                return Ok(false);
            };
            let hg = HGLOBAL(h.0);
            let ptr = GlobalLock(hg) as *const u16;
            if ptr.is_null() {
                return Ok(false);
            }
            let units = GlobalSize(hg) / 2;
            let have = std::slice::from_raw_parts(ptr, units);
            let end = have.iter().position(|c| *c == 0).unwrap_or(have.len());
            let same = have[..end] == want[..];
            let _ = GlobalUnlock(hg);
            if same {
                EmptyClipboard().map_err(|e| err("clear the clipboard", &e))?;
            }
            Ok(same)
        })();
        let _ = CloseClipboard();
        r
    }
}
