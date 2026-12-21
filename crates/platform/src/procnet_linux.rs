//! `/proc` reader for PortPilot on Linux. Linux is a development and CI
//! target only, so a few values are assumed rather than queried: 100 clock
//! ticks per second and the `kill` program for ending a process.

use crate::procnet::{
    Field, KillOutcome, ProcDetails, ProcEntry, ProcIdentity, Proto, Socket, SocketState,
};
use cooltools_core::{AppError, ErrorCode, error::Result};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::PathBuf;

const TICKS_PER_SECOND: u64 = 100;

fn parse_addr(hex: &str) -> Option<SocketAddr> {
    let (ip, port) = hex.split_once(':')?;
    let port = u16::from_str_radix(port, 16).ok()?;
    let ip = match ip.len() {
        8 => IpAddr::V4(Ipv4Addr::from(
            u32::from_str_radix(ip, 16).ok()?.to_le_bytes(),
        )),
        32 => {
            let mut bytes = [0u8; 16];
            for i in 0..4 {
                let word = u32::from_str_radix(&ip[i * 8..i * 8 + 8], 16).ok()?;
                bytes[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
            }
            IpAddr::V6(Ipv6Addr::from(bytes))
        }
        _ => return None,
    };
    Some(SocketAddr::new(ip, port))
}

/// Parses one `/proc/net/{tcp,udp}[6]` table into sockets and their inodes.
fn parse_table(text: &str, proto: Proto) -> Vec<(Socket, u64)> {
    let mut out = Vec::new();
    for line in text.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 10 {
            continue;
        }
        let (Some(local), Some(remote)) = (parse_addr(cols[1]), parse_addr(cols[2])) else {
            continue;
        };
        let state = match (proto, cols[3]) {
            (Proto::Udp, _) => SocketState::None,
            (Proto::Tcp, "0A") => SocketState::Listen,
            (Proto::Tcp, "01") => SocketState::Established,
            _ => SocketState::Other,
        };
        let remote = (remote.port() != 0 || !remote.ip().is_unspecified()).then_some(remote);
        let inode = cols[9].parse().unwrap_or(0);
        out.push((
            Socket {
                proto,
                local,
                remote,
                state,
                pid: None,
            },
            inode,
        ));
    }
    out
}

fn pids() -> Vec<u32> {
    let Ok(rd) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    rd.flatten()
        .filter_map(|e| e.file_name().to_str()?.parse().ok())
        .collect()
}

/// Socket inode to owning PID, for the processes whose descriptors we may read.
fn socket_owners() -> HashMap<u64, u32> {
    let mut map = HashMap::new();
    for pid in pids() {
        let Ok(rd) = std::fs::read_dir(format!("/proc/{pid}/fd")) else {
            continue;
        };
        for fd in rd.flatten() {
            if let Ok(target) = std::fs::read_link(fd.path()) {
                let t = target.to_string_lossy();
                if let Some(inode) = t
                    .strip_prefix("socket:[")
                    .and_then(|r| r.strip_suffix(']'))
                    .and_then(|n| n.parse().ok())
                {
                    map.entry(inode).or_insert(pid);
                }
            }
        }
    }
    map
}

pub fn sockets() -> Result<Vec<Socket>> {
    let mut rows = Vec::new();
    for (file, proto) in [
        ("tcp", Proto::Tcp),
        ("tcp6", Proto::Tcp),
        ("udp", Proto::Udp),
        ("udp6", Proto::Udp),
    ] {
        match std::fs::read_to_string(format!("/proc/net/{file}")) {
            Ok(text) => rows.extend(parse_table(&text, proto)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(AppError::io("read the socket table", &e)),
        }
    }
    let owners = socket_owners();
    Ok(rows
        .into_iter()
        .map(|(mut s, inode)| {
            s.pid = owners.get(&inode).copied();
            s
        })
        .collect())
}

struct Stat {
    state: char,
    parent_pid: u32,
    cpu_ticks: u64,
    threads: u32,
    start_ticks: u64,
    comm: String,
}

fn parse_stat(text: &str) -> Option<Stat> {
    let open = text.find('(')?;
    let close = text.rfind(')')?;
    let comm = text.get(open + 1..close)?.to_string();
    let rest: Vec<&str> = text.get(close + 1..)?.split_whitespace().collect();
    let num = |i: usize| rest.get(i).and_then(|v| v.parse::<u64>().ok());
    Some(Stat {
        state: rest.first()?.chars().next()?,
        parent_pid: num(1)? as u32,
        cpu_ticks: num(11)? + num(12)?,
        threads: num(17)? as u32,
        start_ticks: num(19)?,
        comm,
    })
}

fn read_stat(pid: u32) -> std::io::Result<Stat> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/stat"))?;
    parse_stat(&text).ok_or_else(|| std::io::Error::other("unreadable stat"))
}

fn boot_time_ms() -> u64 {
    std::fs::read_to_string("/proc/stat")
        .ok()
        .and_then(|t| {
            t.lines()
                .find_map(|l| l.strip_prefix("btime ")?.trim().parse::<u64>().ok())
        })
        .unwrap_or(0)
        * 1000
}

fn started_ms(st: &Stat) -> u64 {
    boot_time_ms() + st.start_ticks * 1000 / TICKS_PER_SECOND
}

fn field<T>(r: std::io::Result<T>) -> Field<T> {
    match r {
        Ok(v) => Field::Ok(v),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Field::Denied,
        Err(_) => Field::Unavailable,
    }
}

fn exe_of(pid: u32) -> std::io::Result<PathBuf> {
    let p = std::fs::read_link(format!("/proc/{pid}/exe"))?;
    // A replaced binary reads as "/path (deleted)".
    let s = p.to_string_lossy();
    Ok(s.strip_suffix(" (deleted)").map(PathBuf::from).unwrap_or(p))
}

pub fn processes() -> Result<Vec<ProcEntry>> {
    Ok(pids()
        .into_iter()
        .filter_map(|pid| {
            let st = read_stat(pid).ok()?;
            let name = exe_of(pid)
                .ok()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                .unwrap_or(st.comm.clone());
            Some(ProcEntry {
                pid,
                parent_pid: st.parent_pid,
                name,
                threads: st.threads,
            })
        })
        .collect())
}

pub fn identity(pid: u32) -> Result<Option<ProcIdentity>> {
    match read_stat(pid) {
        Ok(st) if st.state == 'Z' || st.state == 'X' => Ok(None),
        Ok(st) => Ok(Some(ProcIdentity {
            pid,
            started_ms: started_ms(&st),
            exe: exe_of(pid).ok(),
        })),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(AppError::io("read the process", &e)),
    }
}

fn user_name(uid: u32) -> Option<String> {
    let passwd = std::fs::read_to_string("/etc/passwd").ok()?;
    passwd.lines().find_map(|l| {
        let mut it = l.split(':');
        let name = it.next()?;
        it.next()?;
        (it.next()?.parse::<u32>().ok()? == uid).then(|| name.to_string())
    })
}

fn status_value(pid: u32, key: &str) -> std::io::Result<String> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/status"))?;
    text.lines()
        .find_map(|l| l.strip_prefix(key).map(|v| v.trim().to_string()))
        .ok_or_else(|| std::io::Error::other("missing"))
}

pub fn details(pid: u32) -> ProcDetails {
    let Ok(st) = read_stat(pid) else {
        return ProcDetails::gone();
    };
    let command_line = std::fs::read(format!("/proc/{pid}/cmdline")).map(|raw| {
        raw.split(|b| *b == 0)
            .filter(|a| !a.is_empty())
            .map(|a| {
                let s = String::from_utf8_lossy(a);
                if s.contains(' ') {
                    format!("\"{s}\"")
                } else {
                    s.into_owned()
                }
            })
            .collect::<Vec<_>>()
            .join(" ")
    });
    let user = status_value(pid, "Uid:").and_then(|v| {
        let uid: u32 = v
            .split_whitespace()
            .next()
            .and_then(|x| x.parse().ok())
            .ok_or_else(|| std::io::Error::other("bad uid"))?;
        Ok(user_name(uid).unwrap_or_else(|| uid.to_string()))
    });
    let rss = status_value(pid, "VmRSS:").and_then(|v| {
        v.split_whitespace()
            .next()
            .and_then(|kb| kb.parse::<u64>().ok())
            .map(|kb| kb * 1024)
            .ok_or_else(|| std::io::Error::other("bad rss"))
    });
    ProcDetails {
        exe: field(exe_of(pid)),
        command_line: field(command_line),
        cwd: field(std::fs::read_link(format!("/proc/{pid}/cwd"))),
        user: field(user),
        started_ms: Field::Ok(started_ms(&st)),
        cpu_ms: Field::Ok(st.cpu_ticks * 1000 / TICKS_PER_SECOND),
        rss_bytes: match rss {
            Ok(v) => Field::Ok(v),
            // Kernel threads have no VmRSS line.
            Err(_) => Field::Unavailable,
        },
    }
}

pub fn end_process(expected: &ProcIdentity) -> Result<KillOutcome> {
    let current = match identity(expected.pid)? {
        None => return Ok(KillOutcome::AlreadyExited),
        Some(c) => c,
    };
    if !crate::procnet::same_run(&current, expected) {
        return Ok(KillOutcome::Stale);
    }
    let out = std::process::Command::new("kill")
        .args(["-KILL", &expected.pid.to_string()])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .output()
        .map_err(|e| AppError::io("end the process", &e))?;
    if out.status.success() {
        return Ok(KillOutcome::Ended);
    }
    if identity(expected.pid)?.is_none() {
        return Ok(KillOutcome::AlreadyExited);
    }
    Err(AppError::new(
        ErrorCode::PermissionDenied,
        "The system didn't allow ending this process. It may belong to another user.",
    ))
}

pub fn is_elevated() -> bool {
    status_value(std::process::id(), "Uid:")
        .ok()
        .and_then(|v| v.split_whitespace().nth(1).map(|e| e == "0"))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ipv4_and_ipv6_rows() {
        let v4 = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n   0: 0100007F:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 4242 1 0 100 0 0 10 0\n   1: 0100007F:D431 0100007F:1F90 01 00000000:00000000 00:00000000 00000000  1000        0 4243 1 0 100 0 0 10 0\n";
        let rows = parse_table(v4, Proto::Tcp);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].0.local, "127.0.0.1:8080".parse().unwrap());
        assert_eq!(rows[0].0.state, SocketState::Listen);
        assert_eq!(rows[0].0.remote, None);
        assert_eq!(rows[0].1, 4242);
        assert_eq!(rows[1].0.state, SocketState::Established);
        assert_eq!(rows[1].0.remote, Some("127.0.0.1:8080".parse().unwrap()));

        let v6 = "header\n   0: 00000000000000000000000001000000:1F40 00000000000000000000000000000000:0000 07 00000000:00000000 00:00000000 00000000  1000        0 99 2 0\n";
        let rows = parse_table(v6, Proto::Udp);
        assert_eq!(rows[0].0.local, "[::1]:8000".parse().unwrap());
        assert_eq!(rows[0].0.state, SocketState::None);
    }

    #[test]
    fn parses_stat_with_spaces_in_the_name() {
        let st = parse_stat("42 (my (odd) app) S 1 42 42 0 -1 4194560 100 0 0 0 250 50 0 0 20 0 7 0 12345 1000 200 18446744073709551615").unwrap();
        assert_eq!(st.comm, "my (odd) app");
        assert_eq!(st.parent_pid, 1);
        assert_eq!(st.cpu_ticks, 300);
        assert_eq!(st.threads, 7);
        assert_eq!(st.start_ticks, 12345);
        assert_eq!(st.state, 'S');
    }
}
