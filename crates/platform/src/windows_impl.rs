//! Windows API calls. Every `unsafe` block below calls documented Win32/COM
//! functions with arguments that satisfy their contracts, as noted inline.

use crate::dialogs::{Filter, Owner};
use cooltools_core::{AppError, ErrorCode, error::Result};
use std::path::PathBuf;
use windows::Win32::Foundation::{HANDLE, HGLOBAL, HWND};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoCreateInstance,
    CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_ALLOWMULTISELECT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR,
    FOS_OVERWRITEPROMPT, FOS_PATHMUSTEXIST, FOS_PICKFOLDERS, FileOpenDialog, FileSaveDialog,
    IFileDialog, IFileOpenDialog, IFileSaveDialog, IShellItem, SIGDN_FILESYSPATH,
};
use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
use windows::core::{HRESULT, HSTRING, PCWSTR};

/// HRESULT_FROM_WIN32(ERROR_CANCELLED): the user closed the dialog.
const CANCELLED: HRESULT = HRESULT(0x800704C7_u32 as i32);

fn com_err(action: &str, e: &windows::core::Error) -> AppError {
    AppError::new(ErrorCode::Io, format!("Couldn't {action}: {}", e.message()))
}

pub(crate) fn foreground_window() -> Owner {
    // SAFETY: GetForegroundWindow has no preconditions and returns a handle
    // value (possibly null); we only store it as an integer.
    let hwnd = unsafe { GetForegroundWindow() };
    Owner(hwnd.0 as isize)
}

/// Initialises COM (single-threaded apartment) for the current thread and
/// uninitialises it on drop.
struct ComGuard;

impl ComGuard {
    fn new() -> Result<Self> {
        // SAFETY: called on a worker thread we own; the reserved pointer must be None.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        if hr.is_err() {
            return Err(AppError::new(
                ErrorCode::Internal,
                format!("Couldn't start the Windows dialog system: {}", hr.message()),
            ));
        }
        Ok(ComGuard)
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        // SAFETY: balances the successful CoInitializeEx in `new` on the same thread.
        unsafe { CoUninitialize() };
    }
}

/// UTF-16 buffers for filter specs; must outlive the dialog call.
struct FilterSpecs {
    _bufs: Vec<(Vec<u16>, Vec<u16>)>,
    specs: Vec<COMDLG_FILTERSPEC>,
}

fn filter_specs(filters: &[Filter]) -> FilterSpecs {
    let wide = |s: &str| {
        s.encode_utf16()
            .chain(std::iter::once(0))
            .collect::<Vec<u16>>()
    };
    let bufs: Vec<(Vec<u16>, Vec<u16>)> = filters
        .iter()
        .map(|f| (wide(&f.name), wide(&f.pattern)))
        .collect();
    let specs = bufs
        .iter()
        .map(|(n, p)| COMDLG_FILTERSPEC {
            pszName: PCWSTR(n.as_ptr()),
            pszSpec: PCWSTR(p.as_ptr()),
        })
        .collect();
    FilterSpecs { _bufs: bufs, specs }
}

fn item_path(item: &IShellItem) -> Result<PathBuf> {
    // SAFETY: `item` is a valid shell item returned by the dialog.
    let pwstr = unsafe { item.GetDisplayName(SIGDN_FILESYSPATH) }
        .map_err(|e| com_err("read the chosen path", &e))?;
    // SAFETY: GetDisplayName returned a valid NUL-terminated string that we
    // own and must free with CoTaskMemFree exactly once.
    let text = unsafe { pwstr.to_string() };
    // SAFETY: pointer allocated by the shell with CoTaskMemAlloc.
    unsafe { CoTaskMemFree(Some(pwstr.0 as *const _)) };
    text.map(PathBuf::from)
        .map_err(|_| AppError::new(ErrorCode::Io, "The chosen path isn't valid text"))
}

fn show(dialog: &IFileDialog, owner: Owner) -> Result<bool> {
    let hwnd = (owner.0 != 0).then_some(HWND(owner.0 as *mut _));
    // SAFETY: the dialog is a live COM object; the owner is either None or a
    // window handle captured moments ago (Windows tolerates a stale handle).
    match unsafe { dialog.Show(hwnd) } {
        Ok(()) => Ok(true),
        Err(e) if e.code() == CANCELLED => Ok(false),
        Err(e) => Err(com_err("show the dialog", &e)),
    }
}

pub(crate) fn open_dialog(
    owner: Owner,
    title: &str,
    filters: &[Filter],
    folders: bool,
) -> Result<Option<PathBuf>> {
    let _com = ComGuard::new()?;
    // SAFETY: COM is initialised on this thread; FileOpenDialog is the
    // documented CLSID for IFileOpenDialog.
    let dialog: IFileOpenDialog =
        unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }
            .map_err(|e| com_err("open the dialog", &e))?;
    let specs = filter_specs(filters);
    // SAFETY: valid dialog; option flags and strings are well-formed and the
    // filter buffers live until after Show returns.
    unsafe {
        let mut opts = dialog
            .GetOptions()
            .map_err(|e| com_err("set up the dialog", &e))?;
        opts |= FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR;
        opts |= if folders {
            FOS_PICKFOLDERS
        } else {
            FOS_FILEMUSTEXIST
        };
        dialog
            .SetOptions(opts)
            .map_err(|e| com_err("set up the dialog", &e))?;
        dialog
            .SetTitle(&HSTRING::from(title))
            .map_err(|e| com_err("set up the dialog", &e))?;
        if !folders && !specs.specs.is_empty() {
            dialog
                .SetFileTypes(&specs.specs)
                .map_err(|e| com_err("set up the dialog", &e))?;
        }
    }
    if !show(&dialog, owner)? {
        return Ok(None);
    }
    // SAFETY: Show succeeded, so GetResult returns the chosen item.
    let item = unsafe { dialog.GetResult() }.map_err(|e| com_err("read the choice", &e))?;
    item_path(&item).map(Some)
}

/// Lets the user pick several files at once.
pub(crate) fn open_files_dialog(
    owner: Owner,
    title: &str,
    filters: &[Filter],
) -> Result<Vec<PathBuf>> {
    let _com = ComGuard::new()?;
    // SAFETY: as in `open_dialog`.
    let dialog: IFileOpenDialog =
        unsafe { CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) }
            .map_err(|e| com_err("open the dialog", &e))?;
    let specs = filter_specs(filters);
    // SAFETY: valid dialog; flags and strings well-formed; filter buffers
    // live until after Show returns.
    unsafe {
        let mut opts = dialog
            .GetOptions()
            .map_err(|e| com_err("set up the dialog", &e))?;
        opts |= FOS_FORCEFILESYSTEM
            | FOS_PATHMUSTEXIST
            | FOS_NOCHANGEDIR
            | FOS_FILEMUSTEXIST
            | FOS_ALLOWMULTISELECT;
        dialog
            .SetOptions(opts)
            .map_err(|e| com_err("set up the dialog", &e))?;
        dialog
            .SetTitle(&HSTRING::from(title))
            .map_err(|e| com_err("set up the dialog", &e))?;
        if !specs.specs.is_empty() {
            dialog
                .SetFileTypes(&specs.specs)
                .map_err(|e| com_err("set up the dialog", &e))?;
        }
    }
    if !show(&dialog, owner)? {
        return Ok(Vec::new());
    }
    // SAFETY: Show succeeded, so GetResults returns the chosen items; each
    // index is below GetCount.
    let items = unsafe { dialog.GetResults() }.map_err(|e| com_err("read the choice", &e))?;
    let n = unsafe { items.GetCount() }.map_err(|e| com_err("read the choice", &e))?;
    let mut out = Vec::new();
    for i in 0..n {
        // SAFETY: i < n.
        let item = unsafe { items.GetItemAt(i) }.map_err(|e| com_err("read the choice", &e))?;
        out.push(item_path(&item)?);
    }
    Ok(out)
}

pub(crate) fn save_dialog(
    owner: Owner,
    title: &str,
    default_name: &str,
    filters: &[Filter],
) -> Result<Option<PathBuf>> {
    let _com = ComGuard::new()?;
    // SAFETY: as above, with the documented CLSID for IFileSaveDialog.
    let dialog: IFileSaveDialog =
        unsafe { CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER) }
            .map_err(|e| com_err("open the dialog", &e))?;
    let specs = filter_specs(filters);
    // SAFETY: valid dialog; strings are converted to owned HSTRINGs that live
    // for the duration of each call; filter buffers outlive Show.
    unsafe {
        let mut opts = dialog
            .GetOptions()
            .map_err(|e| com_err("set up the dialog", &e))?;
        opts |= FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | FOS_NOCHANGEDIR | FOS_OVERWRITEPROMPT;
        dialog
            .SetOptions(opts)
            .map_err(|e| com_err("set up the dialog", &e))?;
        dialog
            .SetTitle(&HSTRING::from(title))
            .map_err(|e| com_err("set up the dialog", &e))?;
        dialog
            .SetFileName(&HSTRING::from(default_name))
            .map_err(|e| com_err("set up the dialog", &e))?;
        if !specs.specs.is_empty() {
            dialog
                .SetFileTypes(&specs.specs)
                .map_err(|e| com_err("set up the dialog", &e))?;
            if let Some(ext) = filters.first().and_then(|f| f.pattern.rsplit('.').next())
                && ext != "*"
            {
                dialog
                    .SetDefaultExtension(&HSTRING::from(ext))
                    .map_err(|e| com_err("set up the dialog", &e))?;
            }
        }
    }
    if !show(&dialog, owner)? {
        return Ok(None);
    }
    // SAFETY: Show succeeded, so GetResult returns the chosen item.
    let item = unsafe { dialog.GetResult() }.map_err(|e| com_err("read the choice", &e))?;
    item_path(&item).map(Some)
}

pub(crate) fn set_clipboard_text(text: &str) -> Result<()> {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len() * 2;
    // SAFETY: standard clipboard sequence. The clipboard is opened with no
    // owner window and always closed. The global block is allocated with
    // GMEM_MOVEABLE, locked, filled with exactly `bytes` bytes, unlocked,
    // and then owned by the system once SetClipboardData succeeds.
    unsafe {
        OpenClipboard(None).map_err(|e| com_err("open the clipboard", &e))?;
        let result = (|| -> Result<()> {
            EmptyClipboard().map_err(|e| com_err("clear the clipboard", &e))?;
            let hmem: HGLOBAL =
                GlobalAlloc(GMEM_MOVEABLE, bytes).map_err(|e| com_err("copy", &e))?;
            let ptr = GlobalLock(hmem) as *mut u16;
            if ptr.is_null() {
                return Err(AppError::new(
                    ErrorCode::Internal,
                    "Couldn't copy: out of memory",
                ));
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
            let _ = GlobalUnlock(hmem);
            SetClipboardData(u32::from(CF_UNICODETEXT.0), Some(HANDLE(hmem.0)))
                .map_err(|e| com_err("copy", &e))?;
            Ok(())
        })();
        let _ = CloseClipboard();
        result
    }
}

pub(crate) fn local_time() -> crate::clock::LocalTime {
    // SAFETY: GetLocalTime has no preconditions and returns a plain struct.
    let t = unsafe { GetLocalTime() };
    crate::clock::LocalTime {
        year: u32::from(t.wYear),
        month: u32::from(t.wMonth),
        day: u32::from(t.wDay),
        weekday: u32::from(t.wDayOfWeek),
        hour: u32::from(t.wHour),
        minute: u32::from(t.wMinute),
    }
}
