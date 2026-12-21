//! Sockets and processes for PortPilot (FR-PP-001, FR-PP-002, FR-PP-005).
//!
//! Windows uses the IP Helper tables and process handles; Linux reads
//! `/proc` (development and CI only). Every process field is reported on
//! its own as available, denied or unavailable, so one missing permission
//! never hides the rest. Nothing here asks for elevation (SEC-005).

use cooltools_core::error::Result;
use std::net::SocketAddr;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Proto {
    Tcp,
    Udp,
}

impl Proto {
    pub fn as_str(self) -> &'static str {
        match self {
            Proto::Tcp => "TCP",
            Proto::Udp => "UDP",
        }
    }
}

/// TCP connection state. UDP sockets have no state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SocketState {
    Listen,
    Established,
    /// Opening or closing (SYN_SENT, TIME_WAIT, CLOSE_WAIT and so on).
    Other,
    /// UDP.
    None,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Socket {
    pub proto: Proto,
    pub local: SocketAddr,
    pub remote: Option<SocketAddr>,
    pub state: SocketState,
    /// `None` when the owner could not be read (another user's process on Linux).
    pub pid: Option<u32>,
}

/// One entry of the system process list. Readable for every process
/// without special rights.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcEntry {
    pub pid: u32,
    pub parent_pid: u32,
    pub name: String,
    pub threads: u32,
}

/// A process field that may be readable, hidden by permissions, or not
/// available at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Field<T> {
    Ok(T),
    Denied,
    Unavailable,
}

impl<T> Field<T> {
    pub fn ok(&self) -> Option<&T> {
        match self {
            Field::Ok(v) => Some(v),
            _ => None,
        }
    }

    pub fn is_ok(&self) -> bool {
        matches!(self, Field::Ok(_))
    }
}

/// What identifies one particular process run: a PID can be reused once the
/// process exits, so the start time and executable travel with it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ProcIdentity {
    pub pid: u32,
    /// Start time, milliseconds since the Unix epoch.
    pub started_ms: u64,
    pub exe: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcDetails {
    pub exe: Field<PathBuf>,
    pub command_line: Field<String>,
    pub cwd: Field<PathBuf>,
    pub user: Field<String>,
    pub started_ms: Field<u64>,
    /// User plus kernel CPU time used so far.
    pub cpu_ms: Field<u64>,
    pub rss_bytes: Field<u64>,
}

impl ProcDetails {
    fn filled(denied: bool) -> Self {
        fn f<T>(denied: bool) -> Field<T> {
            if denied {
                Field::Denied
            } else {
                Field::Unavailable
            }
        }
        ProcDetails {
            exe: f(denied),
            command_line: f(denied),
            cwd: f(denied),
            user: f(denied),
            started_ms: f(denied),
            cpu_ms: f(denied),
            rss_bytes: f(denied),
        }
    }

    /// Every field unavailable (the process has gone).
    pub fn gone() -> Self {
        Self::filled(false)
    }

    /// Every field hidden by permissions.
    pub fn denied() -> Self {
        Self::filled(true)
    }
}

/// Outcome of ending a process after checking it is still the same run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KillOutcome {
    Ended,
    /// It had already exited (or the PID no longer exists).
    AlreadyExited,
    /// The PID now belongs to a different process run; nothing was ended.
    Stale,
}

/// All TCP and UDP sockets, IPv4 and IPv6.
pub fn sockets() -> Result<Vec<Socket>> {
    #[cfg(windows)]
    {
        crate::windows_procnet::sockets()
    }
    #[cfg(target_os = "linux")]
    {
        crate::procnet_linux::sockets()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        Err(unsupported())
    }
}

/// The system process list.
pub fn processes() -> Result<Vec<ProcEntry>> {
    #[cfg(windows)]
    {
        crate::windows_procnet::processes()
    }
    #[cfg(target_os = "linux")]
    {
        crate::procnet_linux::processes()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        Err(unsupported())
    }
}

/// The identity of the process now running under `pid`; `Ok(None)` when no
/// such process exists, an error with `PermissionDenied` when it cannot be
/// opened.
pub fn identity(pid: u32) -> Result<Option<ProcIdentity>> {
    #[cfg(windows)]
    {
        crate::windows_procnet::identity(pid)
    }
    #[cfg(target_os = "linux")]
    {
        crate::procnet_linux::identity(pid)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = pid;
        Err(unsupported())
    }
}

/// Everything readable about `pid`, field by field. Environment variables
/// are never read (FR-PP-008).
pub fn details(pid: u32) -> ProcDetails {
    #[cfg(windows)]
    {
        crate::windows_procnet::details(pid)
    }
    #[cfg(target_os = "linux")]
    {
        crate::procnet_linux::details(pid)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = pid;
        ProcDetails::gone()
    }
}

/// Ends `expected.pid` only if it is still the same run (same start time
/// and, when both are known, the same executable). On Windows the check and
/// the termination use one process handle, so the PID cannot be reused in
/// between.
pub fn end_process(expected: &ProcIdentity) -> Result<KillOutcome> {
    #[cfg(windows)]
    {
        crate::windows_procnet::end_process(expected)
    }
    #[cfg(target_os = "linux")]
    {
        crate::procnet_linux::end_process(expected)
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = expected;
        Err(unsupported())
    }
}

/// True when Cool Tools runs with administrator rights.
pub fn is_elevated() -> bool {
    #[cfg(windows)]
    {
        crate::windows_procnet::is_elevated()
    }
    #[cfg(target_os = "linux")]
    {
        crate::procnet_linux::is_elevated()
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        false
    }
}

/// Executable paths compare case-insensitively on Windows, with either slash.
pub fn same_exe(a: &std::path::Path, b: &std::path::Path) -> bool {
    let norm = |p: &std::path::Path| {
        let s = p.to_string_lossy().replace('\\', "/");
        if cfg!(windows) { s.to_lowercase() } else { s }
    };
    norm(a) == norm(b)
}

/// The identity check shared by both systems.
pub fn same_run(current: &ProcIdentity, expected: &ProcIdentity) -> bool {
    if current.started_ms != expected.started_ms {
        return false;
    }
    match (&current.exe, &expected.exe) {
        (Some(a), Some(b)) => same_exe(a, b),
        _ => true,
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn unsupported() -> cooltools_core::AppError {
    cooltools_core::AppError::unsupported("PortPilot supports Windows only")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_match_needs_same_start_and_exe() {
        let a = ProcIdentity {
            pid: 7,
            started_ms: 1000,
            exe: Some(PathBuf::from("/usr/bin/node")),
        };
        assert!(same_run(&a, &a.clone()));
        let later = ProcIdentity {
            started_ms: 2000,
            ..a.clone()
        };
        assert!(!same_run(&later, &a));
        let other = ProcIdentity {
            exe: Some(PathBuf::from("/usr/bin/python")),
            ..a.clone()
        };
        assert!(!same_run(&other, &a));
        let unknown = ProcIdentity {
            exe: None,
            ..a.clone()
        };
        assert!(same_run(&unknown, &a));
    }

    #[test]
    fn details_helpers() {
        assert_eq!(ProcDetails::denied().cwd, Field::Denied);
        assert_eq!(ProcDetails::gone().exe, Field::Unavailable);
    }

    /// The real operating system: a socket we open shows up with our PID,
    /// and our own process can be read in full.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn real_sockets_and_own_process() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let udp = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let uport = udp.local_addr().unwrap().port();
        let me = std::process::id();
        let all = sockets().unwrap();
        let tcp = all
            .iter()
            .find(|s| s.proto == Proto::Tcp && s.local.port() == port)
            .expect("our listener is listed");
        assert_eq!(tcp.state, SocketState::Listen);
        assert_eq!(tcp.pid, Some(me));
        assert!(tcp.local.ip().is_loopback());
        let u = all
            .iter()
            .find(|s| s.proto == Proto::Udp && s.local.port() == uport)
            .expect("our UDP socket is listed");
        assert_eq!(u.pid, Some(me));
        assert_eq!(u.state, SocketState::None);

        let list = processes().unwrap();
        assert!(list.iter().any(|p| p.pid == me));

        let id = identity(me).unwrap().expect("we exist");
        let exe = std::env::current_exe().unwrap();
        let exe = exe.canonicalize().unwrap_or(exe);
        let got = id.exe.clone().unwrap();
        let got = got.canonicalize().unwrap_or(got);
        assert!(same_exe(&got, &exe), "{got:?} vs {exe:?}");
        let d = details(me);
        assert!(d.exe.is_ok());
        assert!(d.command_line.is_ok());
        assert!(d.cwd.is_ok());
        assert!(d.rss_bytes.ok().copied().unwrap_or(0) > 0);
        assert_eq!(d.started_ms.ok().copied(), Some(id.started_ms));
        let cwd = d.cwd.ok().unwrap().canonicalize().unwrap();
        assert_eq!(
            cwd,
            std::env::current_dir().unwrap().canonicalize().unwrap()
        );
        assert_eq!(identity(u32::MAX - 3).unwrap(), None);
    }

    /// Ends a real child process, and refuses when the start time is wrong.
    #[cfg(any(windows, target_os = "linux"))]
    #[test]
    fn real_end_process_checks_identity() {
        #[cfg(windows)]
        let mut child = std::process::Command::new("ping")
            .args(["-n", "60", "127.0.0.1"])
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        #[cfg(not(windows))]
        let mut child = std::process::Command::new("sleep")
            .arg("60")
            .spawn()
            .unwrap();
        let pid = child.id();
        let id = identity(pid).unwrap().expect("child exists");
        let wrong = ProcIdentity {
            started_ms: id.started_ms + 5000,
            ..id.clone()
        };
        assert_eq!(end_process(&wrong).unwrap(), KillOutcome::Stale);
        assert_eq!(end_process(&id).unwrap(), KillOutcome::Ended);
        let _ = child.wait();
        assert_eq!(end_process(&id).unwrap(), KillOutcome::AlreadyExited);
    }
}
