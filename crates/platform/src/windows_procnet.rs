//! Windows sockets and processes for PortPilot. Every `unsafe` block calls a
//! documented Win32 or NT function with buffers sized as the function asks,
//! as noted inline. Handles are closed by [`Owned`] on every path.

use crate::procnet::{
    Field, KillOutcome, ProcDetails, ProcEntry, ProcIdentity, Proto, Socket, SocketState, same_run,
};
use cooltools_core::{AppError, ErrorCode, error::Result};
use std::ffi::c_void;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV6};
use std::path::PathBuf;
use windows::Wdk::System::Threading::{
    NtQueryInformationProcess, ProcessBasicInformation, ProcessCommandLineInformation,
};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_INSUFFICIENT_BUFFER, ERROR_INVALID_PARAMETER, FILETIME,
    HANDLE, NO_ERROR, STILL_ACTIVE,
};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, GetExtendedUdpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID,
    MIB_UDP6ROW_OWNER_PID, MIB_UDPROW_OWNER_PID, TCP_TABLE_OWNER_PID_ALL, UDP_TABLE_OWNER_PID,
};
use windows::Win32::Security::{
    GetTokenInformation, LookupAccountSidW, SID_NAME_USE, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER,
    TokenElevation, TokenUser,
};
use windows::Win32::System::Diagnostics::Debug::ReadProcessMemory;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetExitCodeProcess, GetProcessTimes, IsWow64Process, OpenProcess,
    OpenProcessToken, PROCESS_ACCESS_RIGHTS, PROCESS_BASIC_INFORMATION, PROCESS_NAME_WIN32,
    PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
    PROCESS_TERMINATE, PROCESS_VM_READ, QueryFullProcessImageNameW, TerminateProcess,
    WaitForSingleObject,
};
use windows::core::{BOOL, PCWSTR, PWSTR};

const AF_INET: u32 = 2;
const AF_INET6: u32 = 23;
const MIB_TCP_STATE_LISTEN: u32 = 2;
const MIB_TCP_STATE_ESTAB: u32 = 5;
/// 100-ns intervals between 1601-01-01 and 1970-01-01, in milliseconds.
const EPOCH_DIFF_MS: u64 = 11_644_473_600_000;

/// A process or token handle closed on drop.
struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_invalid() {
            // SAFETY: the handle came from a successful Open*/Create* call and
            // is closed exactly once, here.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }
}

enum OpenError {
    NotFound,
    Denied,
    Other(windows::core::Error),
}

fn open(pid: u32, access: PROCESS_ACCESS_RIGHTS) -> std::result::Result<Owned, OpenError> {
    // The System Idle Process (0) and System (4) never open.
    if pid == 0 || pid == 4 {
        return Err(OpenError::Denied);
    }
    // SAFETY: OpenProcess takes plain values and returns a new handle or an error.
    match unsafe { OpenProcess(access, false, pid) } {
        Ok(h) => Ok(Owned(h)),
        Err(e) if e.code() == ERROR_INVALID_PARAMETER.to_hresult() => Err(OpenError::NotFound),
        Err(e) if e.code() == ERROR_ACCESS_DENIED.to_hresult() => Err(OpenError::Denied),
        Err(e) => Err(OpenError::Other(e)),
    }
}

fn denied_error() -> AppError {
    AppError::new(
        ErrorCode::PermissionDenied,
        "Windows didn't allow access to this process. It may belong to another user or to the system.",
    )
}

/// Reads one IP Helper table, growing the buffer until it fits.
fn read_table(fetch: impl Fn(Option<*mut c_void>, &mut u32) -> u32) -> Result<Vec<u8>> {
    let mut size = 0u32;
    // u64 elements keep the rows aligned.
    let mut buf: Vec<u64> = Vec::new();
    for _ in 0..8 {
        let ptr = (!buf.is_empty()).then(|| buf.as_mut_ptr().cast::<c_void>());
        let rc = fetch(ptr, &mut size);
        if rc == NO_ERROR.0 && !buf.is_empty() {
            let len = (size as usize).min(buf.len() * 8);
            // SAFETY: the buffer holds buf.len() * 8 initialised bytes; we view
            // the first `len` of them as bytes.
            let bytes =
                unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), len) }.to_vec();
            return Ok(bytes);
        }
        if rc == ERROR_INSUFFICIENT_BUFFER.0 || (rc == NO_ERROR.0 && buf.is_empty()) {
            // Leave room for sockets opened between the two calls.
            let want = size as usize + 4096;
            buf = vec![0u64; want.div_ceil(8)];
            size = (buf.len() * 8) as u32;
            continue;
        }
        return Err(AppError::new(
            ErrorCode::Io,
            format!("Couldn't read the Windows socket table (error {rc})."),
        ));
    }
    Err(AppError::new(
        ErrorCode::Busy,
        "The socket table kept changing while it was read. Try again.",
    ))
}

/// The rows after the table's 4-byte entry count.
fn rows<T: Copy>(bytes: &[u8]) -> Vec<T> {
    if bytes.len() < 4 {
        return Vec::new();
    }
    let n = u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    let size = std::mem::size_of::<T>();
    let fit = (bytes.len() - 4) / size;
    (0..n.min(fit))
        .map(|i| {
            // SAFETY: row i lies inside `bytes` (checked by `fit`); the read is
            // unaligned-safe and T is a plain-old-data IP Helper row.
            unsafe { std::ptr::read_unaligned(bytes.as_ptr().add(4 + i * size).cast::<T>()) }
        })
        .collect()
}

fn port(raw: u32) -> u16 {
    u16::from_be((raw & 0xffff) as u16)
}

fn v4(raw: u32, p: u32) -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::from(raw.to_ne_bytes())), port(p))
}

fn v6(raw: [u8; 16], scope: u32, p: u32) -> SocketAddr {
    SocketAddr::V6(SocketAddrV6::new(Ipv6Addr::from(raw), port(p), 0, scope))
}

fn tcp_state(s: u32) -> SocketState {
    match s {
        MIB_TCP_STATE_LISTEN => SocketState::Listen,
        MIB_TCP_STATE_ESTAB => SocketState::Established,
        _ => SocketState::Other,
    }
}

fn remote_of(addr: SocketAddr, state: SocketState) -> Option<SocketAddr> {
    (state != SocketState::Listen && (addr.port() != 0 || !addr.ip().is_unspecified()))
        .then_some(addr)
}

pub fn sockets() -> Result<Vec<Socket>> {
    let mut out = Vec::new();
    let tcp = |af: u32| {
        read_table(|ptr, size| {
            // SAFETY: `ptr` is None (size query) or points to `*size` writable bytes.
            unsafe { GetExtendedTcpTable(ptr, size, false, af, TCP_TABLE_OWNER_PID_ALL, 0) }
        })
    };
    let udp = |af: u32| {
        read_table(|ptr, size| {
            // SAFETY: as above.
            unsafe { GetExtendedUdpTable(ptr, size, false, af, UDP_TABLE_OWNER_PID, 0) }
        })
    };
    for r in rows::<MIB_TCPROW_OWNER_PID>(&tcp(AF_INET)?) {
        let state = tcp_state(r.dwState);
        out.push(Socket {
            proto: Proto::Tcp,
            local: v4(r.dwLocalAddr, r.dwLocalPort),
            remote: remote_of(v4(r.dwRemoteAddr, r.dwRemotePort), state),
            state,
            pid: Some(r.dwOwningPid),
        });
    }
    for r in rows::<MIB_TCP6ROW_OWNER_PID>(&tcp(AF_INET6)?) {
        let state = tcp_state(r.dwState);
        out.push(Socket {
            proto: Proto::Tcp,
            local: v6(r.ucLocalAddr, r.dwLocalScopeId, r.dwLocalPort),
            remote: remote_of(v6(r.ucRemoteAddr, r.dwRemoteScopeId, r.dwRemotePort), state),
            state,
            pid: Some(r.dwOwningPid),
        });
    }
    for r in rows::<MIB_UDPROW_OWNER_PID>(&udp(AF_INET)?) {
        out.push(Socket {
            proto: Proto::Udp,
            local: v4(r.dwLocalAddr, r.dwLocalPort),
            remote: None,
            state: SocketState::None,
            pid: Some(r.dwOwningPid),
        });
    }
    for r in rows::<MIB_UDP6ROW_OWNER_PID>(&udp(AF_INET6)?) {
        out.push(Socket {
            proto: Proto::Udp,
            local: v6(r.ucLocalAddr, r.dwLocalScopeId, r.dwLocalPort),
            remote: None,
            state: SocketState::None,
            pid: Some(r.dwOwningPid),
        });
    }
    Ok(out)
}

fn wide_to_string(w: &[u16]) -> String {
    let end = w.iter().position(|c| *c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..end])
}

pub fn processes() -> Result<Vec<ProcEntry>> {
    // SAFETY: plain flags; returns a snapshot handle we own.
    let snap = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.map_err(|e| {
        AppError::new(
            ErrorCode::Io,
            format!("Couldn't list processes: {}", e.message()),
        )
    })?;
    let snap = Owned(snap);
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut out = Vec::new();
    // SAFETY: `entry` is a properly sized PROCESSENTRY32W with dwSize set.
    let mut ok = unsafe { Process32FirstW(snap.0, &mut entry) }.is_ok();
    while ok {
        out.push(ProcEntry {
            pid: entry.th32ProcessID,
            parent_pid: entry.th32ParentProcessID,
            name: wide_to_string(&entry.szExeFile),
            threads: entry.cntThreads,
        });
        // SAFETY: as above, same snapshot.
        ok = unsafe { Process32NextW(snap.0, &mut entry) }.is_ok();
    }
    Ok(out)
}

fn still_running(h: &Owned) -> bool {
    let mut code = 0u32;
    // SAFETY: valid handle with query rights; `code` is a writable u32.
    unsafe { GetExitCodeProcess(h.0, &mut code) }.is_ok() && code == STILL_ACTIVE.0 as u32
}

fn filetime_ms(ft: FILETIME) -> u64 {
    ((u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime)) / 10_000
}

/// Start time (Unix ms) and CPU time (ms).
fn times(h: &Owned) -> Option<(u64, u64)> {
    let (mut c, mut e, mut k, mut u) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: valid handle; four writable FILETIME structs.
    unsafe { GetProcessTimes(h.0, &mut c, &mut e, &mut k, &mut u) }.ok()?;
    Some((
        filetime_ms(c).saturating_sub(EPOCH_DIFF_MS),
        filetime_ms(k) + filetime_ms(u),
    ))
}

fn image_path(h: &Owned) -> Option<PathBuf> {
    let mut buf = vec![0u16; 32_768];
    let mut len = buf.len() as u32;
    // SAFETY: `buf` has `len` writable UTF-16 units; `len` is updated to the length written.
    unsafe {
        QueryFullProcessImageNameW(h.0, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
    }
    .ok()?;
    Some(PathBuf::from(String::from_utf16_lossy(
        &buf[..len as usize],
    )))
}

fn identity_of(pid: u32, h: &Owned) -> Option<ProcIdentity> {
    let (started_ms, _) = times(h)?;
    Some(ProcIdentity {
        pid,
        started_ms,
        exe: image_path(h),
    })
}

pub fn identity(pid: u32) -> Result<Option<ProcIdentity>> {
    let h = match open(pid, PROCESS_QUERY_LIMITED_INFORMATION) {
        Ok(h) => h,
        Err(OpenError::NotFound) => return Ok(None),
        Err(OpenError::Denied) => return Err(denied_error()),
        Err(OpenError::Other(e)) => {
            return Err(AppError::new(
                ErrorCode::Io,
                format!("Couldn't read process {pid}: {}", e.message()),
            ));
        }
    };
    if !still_running(&h) {
        return Ok(None);
    }
    identity_of(pid, &h).map(Some).ok_or_else(denied_error)
}

fn command_line(h: &Owned) -> Field<String> {
    let mut needed = 0u32;
    let mut probe = [0u64; 4];
    // SAFETY: the first call passes a small writable buffer and receives the
    // required length; the status is expected to be "length mismatch".
    let st = unsafe {
        NtQueryInformationProcess(
            h.0,
            ProcessCommandLineInformation,
            probe.as_mut_ptr().cast(),
            std::mem::size_of_val(&probe) as u32,
            &mut needed,
        )
    };
    let status = st.0 as u32;
    if status == 0xC000_0022 {
        return Field::Denied; // STATUS_ACCESS_DENIED
    }
    if needed == 0 {
        return if st.is_ok() {
            Field::Ok(String::new())
        } else {
            Field::Unavailable
        };
    }
    let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
    let cap = (buf.len() * 8) as u32;
    // SAFETY: `buf` has `cap` writable bytes, at least the length Windows asked for.
    let st = unsafe {
        NtQueryInformationProcess(
            h.0,
            ProcessCommandLineInformation,
            buf.as_mut_ptr().cast(),
            cap,
            &mut needed,
        )
    };
    if st.0 as u32 == 0xC000_0022 {
        return Field::Denied;
    }
    if st.is_err() {
        return Field::Unavailable;
    }
    // The buffer starts with a UNICODE_STRING whose text follows in the same buffer.
    let base = buf.as_ptr() as usize;
    let bytes_len = buf.len() * 8;
    // SAFETY: the buffer is at least 16 bytes and 8-byte aligned; Length is the first u16.
    let len = unsafe { *(buf.as_ptr().cast::<u16>()) } as usize;
    // SAFETY: the Buffer pointer sits at offset 8 on 64-bit Windows.
    let ptr = unsafe { *(buf.as_ptr().cast::<u8>().add(8).cast::<usize>()) };
    if ptr < base || ptr + len > base + bytes_len || !len.is_multiple_of(2) {
        return Field::Unavailable;
    }
    // SAFETY: the text range was checked to lie inside `buf`.
    let text = unsafe { std::slice::from_raw_parts(ptr as *const u16, len / 2) };
    Field::Ok(String::from_utf16_lossy(text))
}

fn read_remote(h: &Owned, addr: usize, out: &mut [u8]) -> bool {
    // SAFETY: `out` is writable for its length; ReadProcessMemory copies from
    // the other process and fails cleanly on a bad address.
    unsafe {
        ReadProcessMemory(
            h.0,
            addr as *const c_void,
            out.as_mut_ptr().cast(),
            out.len(),
            None,
        )
    }
    .is_ok()
}

/// The working directory, read from the process parameters block. Needs
/// query and memory-read rights; 32-bit processes are reported unavailable.
fn current_dir(pid: u32) -> Field<PathBuf> {
    if !cfg!(target_pointer_width = "64") {
        return Field::Unavailable;
    }
    let h = match open(pid, PROCESS_QUERY_INFORMATION | PROCESS_VM_READ) {
        Ok(h) => h,
        Err(OpenError::Denied) => return Field::Denied,
        Err(_) => return Field::Unavailable,
    };
    let mut wow = BOOL(0);
    // SAFETY: valid handle; `wow` is a writable BOOL.
    if unsafe { IsWow64Process(h.0, &mut wow) }.is_err() || wow.as_bool() {
        return Field::Unavailable;
    }
    let mut pbi = PROCESS_BASIC_INFORMATION::default();
    let mut got = 0u32;
    // SAFETY: `pbi` is a writable PROCESS_BASIC_INFORMATION of the size passed.
    let st = unsafe {
        NtQueryInformationProcess(
            h.0,
            ProcessBasicInformation,
            (&mut pbi as *mut PROCESS_BASIC_INFORMATION).cast(),
            std::mem::size_of::<PROCESS_BASIC_INFORMATION>() as u32,
            &mut got,
        )
    };
    if st.is_err() || pbi.PebBaseAddress.is_null() {
        return Field::Unavailable;
    }
    // x64 layout: PEB.ProcessParameters at 0x20; RTL_USER_PROCESS_PARAMETERS.
    // CurrentDirectory.DosPath (a UNICODE_STRING) at 0x38.
    let mut word = [0u8; 8];
    if !read_remote(&h, pbi.PebBaseAddress as usize + 0x20, &mut word) {
        return Field::Unavailable;
    }
    let params = usize::from_ne_bytes(word);
    let mut ustr = [0u8; 16];
    if params == 0 || !read_remote(&h, params + 0x38, &mut ustr) {
        return Field::Unavailable;
    }
    let len = u16::from_ne_bytes([ustr[0], ustr[1]]) as usize;
    let mut ptr_bytes = [0u8; 8];
    ptr_bytes.copy_from_slice(&ustr[8..16]);
    let ptr = usize::from_ne_bytes(ptr_bytes);
    if len == 0 || ptr == 0 || len > 65_534 {
        return Field::Unavailable;
    }
    let mut raw = vec![0u8; len];
    if !read_remote(&h, ptr, &mut raw) {
        return Field::Unavailable;
    }
    let units: Vec<u16> = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| u16::from_ne_bytes(*c))
        .collect();
    let mut s = String::from_utf16_lossy(&units);
    // "C:\project\" -> "C:\project", but keep "C:\".
    if s.ends_with('\\') && s.len() > 3 {
        s.pop();
    }
    Field::Ok(PathBuf::from(s))
}

fn user_of(h: &Owned) -> Field<String> {
    let mut tok = HANDLE::default();
    // SAFETY: valid process handle; `tok` receives a new token handle.
    if let Err(e) = unsafe { OpenProcessToken(h.0, TOKEN_QUERY, &mut tok) } {
        return if e.code() == ERROR_ACCESS_DENIED.to_hresult() {
            Field::Denied
        } else {
            Field::Unavailable
        };
    }
    let tok = Owned(tok);
    let mut need = 0u32;
    // SAFETY: size query with no buffer; fails with "insufficient buffer" and sets `need`.
    let _ = unsafe { GetTokenInformation(tok.0, TokenUser, None, 0, &mut need) };
    if need == 0 {
        return Field::Unavailable;
    }
    let mut buf = vec![0u64; (need as usize).div_ceil(8)];
    // SAFETY: `buf` holds at least `need` writable, 8-byte-aligned bytes.
    if unsafe {
        GetTokenInformation(
            tok.0,
            TokenUser,
            Some(buf.as_mut_ptr().cast()),
            (buf.len() * 8) as u32,
            &mut need,
        )
    }
    .is_err()
    {
        return Field::Unavailable;
    }
    // SAFETY: the buffer now starts with a TOKEN_USER filled in by Windows.
    let sid = unsafe { (*(buf.as_ptr().cast::<TOKEN_USER>())).User.Sid };
    let (mut n, mut d) = (256u32, 256u32);
    let mut name = vec![0u16; n as usize];
    let mut domain = vec![0u16; d as usize];
    let mut use_ = SID_NAME_USE::default();
    // SAFETY: `name` and `domain` are writable for `n` and `d` UTF-16 units;
    // the SID points into `buf`, which outlives the call.
    let r = unsafe {
        LookupAccountSidW(
            PCWSTR::null(),
            sid,
            Some(PWSTR(name.as_mut_ptr())),
            &mut n,
            Some(PWSTR(domain.as_mut_ptr())),
            &mut d,
            &mut use_,
        )
    };
    if r.is_err() {
        return Field::Unavailable;
    }
    let name = wide_to_string(&name);
    let domain = wide_to_string(&domain);
    Field::Ok(if domain.is_empty() {
        name
    } else {
        format!("{domain}\\{name}")
    })
}

fn rss(h: &Owned) -> Field<u64> {
    let mut m = PROCESS_MEMORY_COUNTERS {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    // SAFETY: `m` is a writable PROCESS_MEMORY_COUNTERS of the size passed.
    match unsafe { GetProcessMemoryInfo(h.0, &mut m, m.cb) } {
        Ok(()) => Field::Ok(m.WorkingSetSize as u64),
        Err(_) => Field::Unavailable,
    }
}

pub fn details(pid: u32) -> ProcDetails {
    let h = match open(pid, PROCESS_QUERY_LIMITED_INFORMATION) {
        Ok(h) => h,
        Err(OpenError::NotFound) => return ProcDetails::gone(),
        Err(_) => return ProcDetails::denied(),
    };
    if !still_running(&h) {
        return ProcDetails::gone();
    }
    let t = times(&h);
    ProcDetails {
        exe: image_path(&h).map_or(Field::Denied, Field::Ok),
        command_line: command_line(&h),
        cwd: current_dir(pid),
        user: user_of(&h),
        started_ms: t.map_or(Field::Denied, |(s, _)| Field::Ok(s)),
        cpu_ms: t.map_or(Field::Denied, |(_, c)| Field::Ok(c)),
        rss_bytes: rss(&h),
    }
}

pub fn end_process(expected: &ProcIdentity) -> Result<KillOutcome> {
    let access = PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
    let h = match open(expected.pid, access) {
        Ok(h) => h,
        Err(OpenError::NotFound) => return Ok(KillOutcome::AlreadyExited),
        Err(OpenError::Denied) => {
            return Err(AppError::new(
                ErrorCode::PermissionDenied,
                "Windows didn't allow ending this process. It may belong to another user or to the system; Cool Tools never asks for administrator rights.",
            ));
        }
        Err(OpenError::Other(e)) => {
            return Err(AppError::new(
                ErrorCode::Io,
                format!("Couldn't open the process: {}", e.message()),
            ));
        }
    };
    if !still_running(&h) {
        return Ok(KillOutcome::AlreadyExited);
    }
    // Checked through the same handle we terminate with, so the PID can't
    // be reused in between.
    match identity_of(expected.pid, &h) {
        Some(current) if same_run(&current, expected) => {}
        Some(_) => return Ok(KillOutcome::Stale),
        None => return Err(denied_error()),
    }
    // SAFETY: valid handle opened with PROCESS_TERMINATE.
    if let Err(e) = unsafe { TerminateProcess(h.0, 1) } {
        if !still_running(&h) {
            return Ok(KillOutcome::AlreadyExited);
        }
        return Err(AppError::new(
            ErrorCode::PermissionDenied,
            format!("Windows didn't end the process: {}", e.message()),
        ));
    }
    // SAFETY: valid handle opened with SYNCHRONIZE; waits at most 5 s.
    let _ = unsafe { WaitForSingleObject(h.0, 5000) };
    Ok(KillOutcome::Ended)
}

pub fn is_elevated() -> bool {
    let mut tok = HANDLE::default();
    // SAFETY: the pseudo-handle for our own process needs no closing; `tok`
    // receives a new token handle.
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) }.is_err() {
        return false;
    }
    let tok = Owned(tok);
    let mut el = TOKEN_ELEVATION::default();
    let mut got = 0u32;
    // SAFETY: `el` is a writable TOKEN_ELEVATION of the size passed.
    unsafe {
        GetTokenInformation(
            tok.0,
            TokenElevation,
            Some((&mut el as *mut TOKEN_ELEVATION).cast()),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut got,
        )
    }
    .is_ok()
        && el.TokenIsElevated != 0
}
