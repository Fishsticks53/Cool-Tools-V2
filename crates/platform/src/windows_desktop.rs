//! Windows desktop integration. Every `unsafe` block calls a documented
//! Win32 function with handles and buffers it owns, as noted inline.

use crate::desktop::{Instance, TrayEvent};
use cooltools_core::{AppError, ErrorCode, error::Result};
use std::sync::{Mutex, OnceLock};
use windows::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, ERROR_FILE_NOT_FOUND, GetLastError, HWND, LPARAM, LRESULT, POINT,
    WAIT_OBJECT_0, WPARAM,
};
use windows::Win32::System::LibraryLoader::{GetModuleFileNameW, GetModuleHandleW};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, GetCurrentProcessId, INFINITE, OpenEventW,
    SetEvent, WaitForSingleObject,
};
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_TIP, NIIF_INFO, NIM_ADD, NIM_DELETE, NIM_MODIFY,
    NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu,
    CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow, DispatchMessageW, EnumWindows,
    GetCursorPos, GetMessageW, GetWindowTextW, GetWindowThreadProcessId, HICON, HWND_MESSAGE,
    IsIconic, LR_DEFAULTCOLOR, MF_SEPARATOR, MF_STRING, MSG, PostMessageW, PostQuitMessage,
    RegisterClassExW, SW_RESTORE, SetForegroundWindow, ShowWindow, TPM_RETURNCMD, TPM_RIGHTBUTTON,
    TrackPopupMenu, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_CLOSE, WM_DESTROY, WM_LBUTTONDBLCLK,
    WM_LBUTTONUP, WM_NULL, WM_RBUTTONUP, WNDCLASSEXW,
};
use windows::core::{HSTRING, PCWSTR, w};

const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: PCWSTR = w!("Cool Tools");
const WM_TRAY: u32 = WM_APP + 1;
const WM_NOTIFY_NOW: u32 = WM_APP + 2;
/// Sent to the callback when the user clicks a balloon (WM_USER + 5).
const NIN_BALLOONUSERCLICK: u32 = 0x0405;

fn last_error_is(code: windows::Win32::Foundation::WIN32_ERROR) -> bool {
    // SAFETY: reads the calling thread's last-error value.
    let e = unsafe { GetLastError() };
    e == code
}

pub fn claim_single_instance(on_activate: Box<dyn Fn() + Send>) -> Instance {
    let user = std::env::var("USERNAME").unwrap_or_default();
    let mutex_name = HSTRING::from(format!("Local\\CoolTools.Instance.{user}"));
    let event_name = HSTRING::from(format!("Local\\CoolTools.Activate.{user}"));
    // SAFETY: creates (or opens) a named mutex; the handle is kept for the
    // life of the process on purpose, so the name stays claimed.
    let mutex = unsafe { CreateMutexW(None, true, &mutex_name) };
    let existed = last_error_is(ERROR_ALREADY_EXISTS);
    if mutex.is_err() {
        return Instance::Primary;
    }
    if existed {
        // SAFETY: opens the first copy's event with signal rights only.
        if let Ok(ev) = unsafe { OpenEventW(EVENT_MODIFY_STATE, false, &event_name) } {
            // SAFETY: lets the first copy bring its window forward (Windows
            // only allows that for a process the foreground one names), then
            // signals its event; the handle closes when this process exits.
            let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
            let _ = unsafe { SetEvent(ev) };
        }
        return Instance::Secondary;
    }
    // SAFETY: auto-reset event owned by this process for its lifetime.
    if let Ok(ev) = unsafe { CreateEventW(None, false, false, &event_name) } {
        let ev_raw = ev.0 as isize;
        std::thread::spawn(move || {
            let ev = windows::Win32::Foundation::HANDLE(ev_raw as *mut core::ffi::c_void);
            loop {
                // SAFETY: waits on our own event handle, which is never closed.
                if unsafe { WaitForSingleObject(ev, INFINITE) } != WAIT_OBJECT_0 {
                    break;
                }
                on_activate();
            }
        });
    }
    Instance::Primary
}

struct TrayState {
    on_event: Box<dyn Fn(TrayEvent) + Send>,
    items: Vec<(u32, String)>,
    icon: isize,
    pending_notice: Option<(String, String)>,
}

static TRAY: OnceLock<Mutex<Option<TrayState>>> = OnceLock::new();

fn tray() -> &'static Mutex<Option<TrayState>> {
    TRAY.get_or_init(|| Mutex::new(None))
}

fn fill(dst: &mut [u16], s: &str) {
    let units: Vec<u16> = s.encode_utf16().take(dst.len() - 1).collect();
    dst[..units.len()].copy_from_slice(&units);
    dst[units.len()] = 0;
}

fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: 1,
        ..Default::default()
    }
}

fn show_menu(hwnd: HWND) {
    let items: Vec<(u32, String)> = tray()
        .lock()
        .ok()
        .and_then(|t| t.as_ref().map(|t| t.items.clone()))
        .unwrap_or_default();
    // SAFETY: the menu is created, shown and destroyed here; labels are
    // HSTRINGs that live across each AppendMenuW call.
    let chosen = unsafe {
        let Ok(menu) = CreatePopupMenu() else { return };
        for (id, label) in &items {
            if label.is_empty() {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
            } else {
                let _ = AppendMenuW(
                    menu,
                    MF_STRING,
                    *id as usize,
                    &HSTRING::from(label.as_str()),
                );
            }
        }
        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);
        // Required so the menu closes when clicking elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RETURNCMD | TPM_RIGHTBUTTON,
            pt.x,
            pt.y,
            None,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);
        cmd.0 as u32
    };
    if chosen != 0 {
        emit(TrayEvent::Menu(chosen));
    }
}

fn emit(e: TrayEvent) {
    if let Ok(t) = tray().lock()
        && let Some(t) = t.as_ref()
    {
        (t.on_event)(e);
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TRAY => {
            match lp.0 as u32 {
                WM_LBUTTONUP | WM_LBUTTONDBLCLK => emit(TrayEvent::Open),
                WM_RBUTTONUP => show_menu(hwnd),
                NIN_BALLOONUSERCLICK => emit(TrayEvent::NoticeClicked),
                _ => {}
            }
            LRESULT(0)
        }
        WM_NOTIFY_NOW => {
            let notice = tray()
                .lock()
                .ok()
                .and_then(|mut t| t.as_mut().and_then(|t| t.pending_notice.take()));
            if let Some((title, body)) = notice {
                let mut d = icon_data(hwnd);
                d.uFlags = NIF_INFO;
                d.dwInfoFlags = NIIF_INFO;
                fill(&mut d.szInfoTitle, &title);
                fill(&mut d.szInfo, &body);
                // SAFETY: `d` describes our existing icon.
                let _ = unsafe { Shell_NotifyIconW(NIM_MODIFY, &d) };
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            // SAFETY: destroys our own window from its own thread.
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_DESTROY => {
            let d = icon_data(hwnd);
            // SAFETY: removes our icon; ends this thread's message loop.
            unsafe {
                let _ = Shell_NotifyIconW(NIM_DELETE, &d);
                PostQuitMessage(0);
            }
            LRESULT(0)
        }
        // SAFETY: default handling for everything else.
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// The bytes of the image closest to `want` pixels in an .ico file.
pub(crate) fn ico_image(ico: &[u8], want: u32) -> Option<&[u8]> {
    let u16_at = |i: usize| Some(u16::from_le_bytes([*ico.get(i)?, *ico.get(i + 1)?]));
    let u32_at = |i: usize| {
        Some(u32::from_le_bytes([
            *ico.get(i)?,
            *ico.get(i + 1)?,
            *ico.get(i + 2)?,
            *ico.get(i + 3)?,
        ]))
    };
    if u16_at(2)? != 1 {
        return None;
    }
    let count = u16_at(4)? as usize;
    let mut best: Option<(u32, usize, usize)> = None;
    for i in 0..count {
        let e = 6 + i * 16;
        let w = match *ico.get(e)? {
            0 => 256,
            w => u32::from(w),
        };
        let size = u32_at(e + 8)? as usize;
        let off = u32_at(e + 12)? as usize;
        if off.checked_add(size)? > ico.len() {
            continue;
        }
        let score = if w >= want { w - want } else { 1000 + want - w };
        if best.is_none_or(|(s, _, _)| score < s) {
            best = Some((score, off, size));
        }
    }
    best.map(|(_, off, size)| &ico[off..off + size])
}

/// Builds the 16 px tray icon from an .ico file.
fn load_icon(ico: &[u8]) -> Option<HICON> {
    let bits = ico_image(ico, 16)?;
    // SAFETY: `bits` is one complete PNG or DIB image from the .ico file,
    // as CreateIconFromResourceEx expects.
    unsafe { CreateIconFromResourceEx(bits, true, 0x0003_0000, 16, 16, LR_DEFAULTCOLOR) }.ok()
}

pub struct TrayHandle {
    hwnd: isize,
}

impl TrayHandle {
    pub fn notify(&self, title: &str, body: &str) {
        if let Ok(mut t) = tray().lock()
            && let Some(t) = t.as_mut()
        {
            t.pending_notice = Some((title.to_string(), body.to_string()));
        }
        // SAFETY: posts to our tray window; harmless if it has gone.
        let _ = unsafe {
            PostMessageW(
                Some(HWND(self.hwnd as *mut core::ffi::c_void)),
                WM_NOTIFY_NOW,
                WPARAM(0),
                LPARAM(0),
            )
        };
    }
}

impl Drop for TrayHandle {
    fn drop(&mut self) {
        // SAFETY: asks the tray thread to remove the icon and finish.
        let _ = unsafe {
            PostMessageW(
                Some(HWND(self.hwnd as *mut core::ffi::c_void)),
                WM_CLOSE,
                WPARAM(0),
                LPARAM(0),
            )
        };
    }
}

pub fn start_tray(
    tooltip: &str,
    icon_ico: &'static [u8],
    items: &[(u32, &str)],
    on_event: Box<dyn Fn(TrayEvent) + Send>,
) -> Result<TrayHandle> {
    {
        let mut t = tray()
            .lock()
            .map_err(|_| AppError::new(ErrorCode::Internal, "tray lock"))?;
        if t.is_some() {
            return Err(AppError::new(
                ErrorCode::Busy,
                "The tray icon already exists.",
            ));
        }
        *t = Some(TrayState {
            on_event,
            items: items.iter().map(|(i, l)| (*i, l.to_string())).collect(),
            icon: 0,
            pending_notice: None,
        });
    }
    let tooltip = tooltip.to_string();
    let (tx, rx) = std::sync::mpsc::channel::<std::result::Result<isize, String>>();
    std::thread::spawn(move || {
        // SAFETY: registers a window class whose procedure is `wndproc`, then
        // creates a message-only window on this thread and runs its message
        // loop until WM_DESTROY posts quit. All handles stay on this thread.
        unsafe {
            let instance = GetModuleHandleW(PCWSTR::null()).unwrap_or_default();
            let class = w!("CoolToolsTray");
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(wndproc),
                hInstance: instance.into(),
                lpszClassName: class,
                ..Default::default()
            };
            RegisterClassExW(&wc);
            let hwnd = match CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                w!("Cool Tools"),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(instance.into()),
                None,
            ) {
                Ok(h) => h,
                Err(e) => {
                    let _ = tx.send(Err(e.message()));
                    return;
                }
            };
            let icon = load_icon(icon_ico).unwrap_or_default();
            if let Ok(mut t) = tray().lock()
                && let Some(t) = t.as_mut()
            {
                t.icon = icon.0 as isize;
            }
            let mut d = icon_data(hwnd);
            d.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
            d.uCallbackMessage = WM_TRAY;
            d.hIcon = icon;
            fill(&mut d.szTip, &tooltip);
            if !Shell_NotifyIconW(NIM_ADD, &d).as_bool() {
                let _ = DestroyWindow(hwnd);
                let _ = tx.send(Err("Windows didn't accept the tray icon".into()));
                return;
            }
            let _ = tx.send(Ok(hwnd.0 as isize));
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                DispatchMessageW(&msg);
            }
        }
        if let Ok(mut t) = tray().lock() {
            *t = None;
        }
    });
    match rx.recv_timeout(std::time::Duration::from_secs(5)) {
        Ok(Ok(hwnd)) => Ok(TrayHandle { hwnd }),
        Ok(Err(e)) => {
            if let Ok(mut t) = tray().lock() {
                *t = None;
            }
            Err(AppError::new(
                ErrorCode::Io,
                format!("Couldn't add the tray icon: {e}"),
            ))
        }
        Err(_) => Err(AppError::new(
            ErrorCode::Io,
            "The tray icon didn't start in time.",
        )),
    }
}

fn exe_command() -> Option<String> {
    let mut buf = vec![0u16; 32_768];
    // SAFETY: `buf` is writable; returns the number of units written.
    let n = unsafe { GetModuleFileNameW(None, &mut buf) } as usize;
    if n == 0 || n >= buf.len() {
        return None;
    }
    Some(format!(
        "\"{}\" --background",
        String::from_utf16_lossy(&buf[..n])
    ))
}

pub fn start_at_login() -> bool {
    let mut size = 0u32;
    // SAFETY: size query for a string value under HKCU; no buffer.
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            RUN_VALUE,
            RRF_RT_REG_SZ,
            None,
            None,
            Some(&mut size),
        )
    };
    rc.is_ok() && size > 0
}

pub fn set_start_at_login(on: bool) -> Result<()> {
    if on {
        let cmd = exe_command().ok_or_else(|| {
            AppError::new(ErrorCode::Internal, "Couldn't find the program's path.")
        })?;
        let data: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: writes a REG_SZ under HKCU from `data`, which outlives the call.
        let rc = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN_KEY,
                RUN_VALUE,
                REG_SZ.0,
                Some(data.as_ptr().cast()),
                (data.len() * 2) as u32,
            )
        };
        if rc.is_err() {
            return Err(AppError::new(
                ErrorCode::Io,
                format!("Couldn't turn on starting at sign-in (error {}).", rc.0),
            ));
        }
    } else {
        // SAFETY: deletes our value under HKCU; a missing value is fine.
        let rc = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE) };
        if rc.is_err() && rc != ERROR_FILE_NOT_FOUND {
            return Err(AppError::new(
                ErrorCode::Io,
                format!("Couldn't turn off starting at sign-in (error {}).", rc.0),
            ));
        }
    }
    Ok(())
}

/// Restores and brings forward this process's top-level window titled
/// `title`, if there is one.
pub fn focus_own_window(title: &str) {
    struct Search {
        pid: u32,
        title: Vec<u16>,
        found: Option<HWND>,
    }
    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> windows::core::BOOL {
        // SAFETY: lparam is the &mut Search passed to EnumWindows below, which
        // outlives the enumeration.
        let search = unsafe { &mut *(lparam.0 as *mut Search) };
        let mut pid = 0u32;
        // SAFETY: hwnd comes from EnumWindows; pid is a valid out pointer.
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid == search.pid {
            let mut buf = [0u16; 128];
            // SAFETY: buffer is ours and its length is passed in.
            let n = unsafe { GetWindowTextW(hwnd, &mut buf) } as usize;
            if buf[..n.min(buf.len())] == search.title[..] {
                search.found = Some(hwnd);
                return false.into();
            }
        }
        true.into()
    }
    let mut search = Search {
        // SAFETY: no arguments; returns this process's id.
        pid: unsafe { GetCurrentProcessId() },
        title: title.encode_utf16().collect(),
        found: None,
    };
    // SAFETY: the callback only touches `search`, which lives until return.
    let _ = unsafe { EnumWindows(Some(visit), LPARAM(&mut search as *mut Search as isize)) };
    if let Some(hwnd) = search.found {
        // SAFETY: hwnd is a live window of this process.
        unsafe {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }
}
