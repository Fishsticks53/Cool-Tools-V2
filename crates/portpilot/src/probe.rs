//! Loopback probe (FR-PP-006): asks a local port whether it answers HTTP.
//! Only loopback targets are allowed, checked after name resolution and
//! again on every redirect, so the probe can't reach the network. Requests
//! carry no cookies or credentials. HTTPS is not decrypted: only that the
//! port accepts connections is checked.

use cooltools_core::{AppError, error::Result};
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

/// Windows retries a refused loopback connection for about 2 seconds
/// before reporting it, so the limit sits above that.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
const READ_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_REDIRECTS: u32 = 3;
const MAX_HEADER_BYTES: usize = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Http {
        status: u16,
        reason: String,
        content_type: Option<String>,
        server: Option<String>,
    },
    /// HTTPS: the port accepted a connection; TLS was not checked.
    Accepts,
    Refused,
    TimedOut,
    /// It answered, but not with HTTP.
    NotHttp,
    /// A redirect pointed away from this PC and was not followed.
    LeftLoopback(String),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeResult {
    /// The address finally asked.
    pub url: String,
    pub outcome: Outcome,
    pub latency_ms: u64,
    pub redirects: u32,
}

impl ProbeResult {
    pub fn summary(&self) -> String {
        let hops = match self.redirects {
            0 => String::new(),
            1 => " after 1 redirect".into(),
            n => format!(" after {n} redirects"),
        };
        match &self.outcome {
            Outcome::Http {
                status,
                reason,
                content_type,
                server,
            } => {
                let mut s = format!("HTTP {status} {reason}{hops} · {} ms", self.latency_ms);
                if let Some(ct) = content_type {
                    s.push_str(&format!(" · {}", ct.split(';').next().unwrap_or(ct).trim()));
                }
                if let Some(sv) = server {
                    s.push_str(&format!(" · {sv}"));
                }
                s
            }
            Outcome::Accepts => format!(
                "Accepts connections ({} ms). HTTPS isn't checked further.",
                self.latency_ms
            ),
            Outcome::Refused => "Not answering: the connection was refused.".into(),
            Outcome::TimedOut => "Not answering: no reply in time.".into(),
            Outcome::NotHttp => "Something is listening, but it doesn't speak HTTP.".into(),
            Outcome::LeftLoopback(to) => {
                format!("It redirects to {to}, which isn't on this PC, so the probe stopped.")
            }
            Outcome::Failed(why) => format!("The probe failed: {why}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Target {
    https: bool,
    host: String,
    port: u16,
    path: String,
}

impl Target {
    fn url(&self) -> String {
        format!(
            "{}://{}:{}{}",
            if self.https { "https" } else { "http" },
            self.host,
            self.port,
            self.path
        )
    }
}

/// Parses `http(s)://host[:port][/path]` where host is `localhost`, an IP
/// address or `[IPv6]`. User names, passwords and other hosts are refused.
pub(crate) fn parse(url: &str) -> Result<Target> {
    let bad = || AppError::invalid("Only http:// or https:// addresses on this PC can be probed.");
    let (https, rest) = if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else {
        return Err(bad());
    };
    let (authority, path) = match rest.find(['/', '?', '#']) {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    if authority.contains('@') || authority.is_empty() {
        return Err(bad());
    }
    let (host, port) = if let Some(r) = authority.strip_prefix('[') {
        let end = r.find(']').ok_or_else(bad)?;
        let host = &r[..end];
        let after = &r[end + 1..];
        let port = match after.strip_prefix(':') {
            Some(p) => Some(p),
            None if after.is_empty() => None,
            None => return Err(bad()),
        };
        (format!("[{host}]"), port)
    } else {
        match authority.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), Some(p)),
            None => (authority.to_string(), None),
        }
    };
    let port = match port {
        Some(p) => p.parse::<u16>().ok().filter(|p| *p > 0).ok_or_else(bad)?,
        None if https => 443,
        None => 80,
    };
    let path = if path.starts_with('/') {
        path.split('#').next().unwrap_or("/").to_string()
    } else {
        format!("/{}", path.split('#').next().unwrap_or(""))
    };
    if path.chars().any(|c| c.is_control() || c == ' ') {
        return Err(bad());
    }
    Ok(Target {
        https,
        host: host.to_lowercase(),
        port,
        path,
    })
}

/// Resolves the target and checks every address is loopback.
fn resolve(t: &Target) -> Result<Vec<SocketAddr>> {
    let not_local = || {
        AppError::invalid(format!(
            "{} isn't an address on this PC, so it wasn't probed.",
            t.host
        ))
    };
    let host = t.host.trim_matches(|c| c == '[' || c == ']');
    let addrs: Vec<SocketAddr> = if let Ok(ip) = host.parse::<IpAddr>() {
        vec![SocketAddr::new(ip, t.port)]
    } else if host == "localhost" {
        (host, t.port)
            .to_socket_addrs()
            .map_err(|e| AppError::io("look up localhost", &e))?
            .collect()
    } else {
        return Err(not_local());
    };
    if addrs.is_empty() || !addrs.iter().all(|a| a.ip().is_loopback()) {
        return Err(not_local());
    }
    Ok(addrs)
}

fn header(head: &str, name: &str) -> Option<String> {
    head.lines().skip(1).find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim()
            .eq_ignore_ascii_case(name)
            .then(|| v.trim().chars().take(120).collect())
    })
}

enum Hop {
    Done(Outcome),
    Redirect(String),
}

fn one_request(t: &Target, addrs: &[SocketAddr]) -> Hop {
    let mut last = Outcome::Refused;
    let mut stream = None;
    for a in addrs {
        match TcpStream::connect_timeout(a, CONNECT_TIMEOUT) {
            Ok(s) => {
                stream = Some(s);
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => last = Outcome::TimedOut,
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => {}
            Err(e) => last = Outcome::Failed(e.to_string()),
        }
    }
    let Some(mut s) = stream else {
        return Hop::Done(last);
    };
    if t.https {
        return Hop::Done(Outcome::Accepts);
    }
    let _ = s.set_read_timeout(Some(READ_TIMEOUT));
    let _ = s.set_write_timeout(Some(READ_TIMEOUT));
    let host = if t.port == 80 {
        t.host.clone()
    } else {
        format!("{}:{}", t.host, t.port)
    };
    let req = format!(
        "GET {} HTTP/1.1\r\nHost: {host}\r\nUser-Agent: CoolTools-PortPilot\r\nAccept: */*\r\nConnection: close\r\n\r\n",
        t.path
    );
    if let Err(e) = s.write_all(req.as_bytes()) {
        return Hop::Done(Outcome::Failed(e.to_string()));
    }
    let deadline = Instant::now() + READ_TIMEOUT;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 2048];
    loop {
        if buf.windows(4).any(|w| w == b"\r\n\r\n") || buf.len() >= MAX_HEADER_BYTES {
            break;
        }
        if Instant::now() > deadline {
            return Hop::Done(if buf.is_empty() {
                Outcome::TimedOut
            } else {
                Outcome::NotHttp
            });
        }
        match s.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                return Hop::Done(if buf.is_empty() {
                    Outcome::TimedOut
                } else {
                    Outcome::NotHttp
                });
            }
            Err(e) => return Hop::Done(Outcome::Failed(e.to_string())),
        }
    }
    let head = String::from_utf8_lossy(&buf);
    let mut first = head.lines().next().unwrap_or("").splitn(3, ' ');
    let (Some(ver), Some(code)) = (first.next(), first.next()) else {
        return Hop::Done(Outcome::NotHttp);
    };
    let Some(status) = ver
        .starts_with("HTTP/")
        .then(|| code.parse::<u16>().ok())
        .flatten()
    else {
        return Hop::Done(Outcome::NotHttp);
    };
    let reason = first.next().unwrap_or("").trim().to_string();
    if (300..400).contains(&status)
        && let Some(loc) = header(&head, "Location")
    {
        return Hop::Redirect(loc);
    }
    Hop::Done(Outcome::Http {
        status,
        reason,
        content_type: header(&head, "Content-Type"),
        server: header(&head, "Server"),
    })
}

/// Probes `url`. An error means the target was refused before connecting.
pub fn probe(url: &str) -> Result<ProbeResult> {
    let mut target = parse(url)?;
    let mut addrs = resolve(&target)?;
    let start = Instant::now();
    let mut redirects = 0;
    loop {
        match one_request(&target, &addrs) {
            Hop::Done(outcome) => {
                return Ok(ProbeResult {
                    url: target.url(),
                    outcome,
                    latency_ms: start.elapsed().as_millis() as u64,
                    redirects,
                });
            }
            Hop::Redirect(loc) => {
                let next = if loc.starts_with('/') {
                    Ok(Target {
                        path: loc.clone(),
                        ..target.clone()
                    })
                } else {
                    parse(&loc)
                };
                let next = next.and_then(|n| resolve(&n).map(|a| (n, a)));
                let Ok((next, next_addrs)) = next else {
                    let shown: String = loc.chars().take(80).collect();
                    return Ok(ProbeResult {
                        url: target.url(),
                        outcome: Outcome::LeftLoopback(shown),
                        latency_ms: start.elapsed().as_millis() as u64,
                        redirects,
                    });
                };
                if redirects >= MAX_REDIRECTS {
                    return Ok(ProbeResult {
                        url: target.url(),
                        outcome: Outcome::Failed("too many redirects".into()),
                        latency_ms: start.elapsed().as_millis() as u64,
                        redirects,
                    });
                }
                redirects += 1;
                target = next;
                addrs = next_addrs;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// Serves the given raw responses, one per connection.
    fn serve(responses: Vec<String>) -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for r in responses {
                let (mut s, _) = l.accept().unwrap();
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf);
                let r = r.replace("{port}", &port.to_string());
                let _ = s.write_all(r.as_bytes());
            }
        });
        port
    }

    #[test]
    fn parses_targets() {
        let t = parse("http://127.0.0.1:5173/app?x=1#top").unwrap();
        assert_eq!(
            (t.host.as_str(), t.port, t.path.as_str()),
            ("127.0.0.1", 5173, "/app?x=1")
        );
        let t = parse("https://[::1]:8443").unwrap();
        assert!(t.https);
        assert_eq!(
            (t.host.as_str(), t.port, t.path.as_str()),
            ("[::1]", 8443, "/")
        );
        assert_eq!(parse("http://localhost").unwrap().port, 80);
        for bad in [
            "ftp://127.0.0.1/",
            "http://user:pw@127.0.0.1:80/",
            "http://127.0.0.1:99999/",
            "http://[::1/",
            "http://127.0.0.1:80/a b",
            "127.0.0.1:80",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn refuses_anything_off_this_pc() {
        for url in [
            "http://10.0.0.5:80/",
            "http://192.168.1.1/",
            "http://0.0.0.0:3000/",
            "http://example.com/",
            "http://127.0.0.1.nip.io/",
            "http://[::]:80/",
        ] {
            assert!(probe(url).is_err(), "{url}");
        }
    }

    #[test]
    fn reads_status_and_headers() {
        let port = serve(vec![
            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nServer: vite\r\n\r\n<html>".into(),
        ]);
        let r = probe(&format!("http://127.0.0.1:{port}/")).unwrap();
        match &r.outcome {
            Outcome::Http {
                status,
                content_type,
                server,
                ..
            } => {
                assert_eq!(*status, 200);
                assert_eq!(content_type.as_deref(), Some("text/html; charset=utf-8"));
                assert_eq!(server.as_deref(), Some("vite"));
            }
            o => panic!("{o:?}"),
        }
        assert!(r.summary().starts_with("HTTP 200 OK · "));
        assert!(r.summary().ends_with("text/html · vite"));
    }

    #[test]
    fn follows_local_redirects_only() {
        let port = serve(vec![
            "HTTP/1.1 302 Found\r\nLocation: /login\r\n\r\n".into(),
            "HTTP/1.1 301 Moved\r\nLocation: http://localhost:{port}/home\r\n\r\n".into(),
            "HTTP/1.1 204 No Content\r\n\r\n".into(),
        ]);
        let r = probe(&format!("http://127.0.0.1:{port}/")).unwrap();
        assert_eq!(r.redirects, 2);
        assert!(r.url.ends_with("/home"), "{}", r.url);
        assert!(matches!(r.outcome, Outcome::Http { status: 204, .. }));

        let port = serve(vec![
            "HTTP/1.1 302 Found\r\nLocation: http://example.com/steal\r\n\r\n".into(),
        ]);
        let r = probe(&format!("http://127.0.0.1:{port}/")).unwrap();
        assert_eq!(
            r.outcome,
            Outcome::LeftLoopback("http://example.com/steal".into())
        );
    }

    #[test]
    fn closed_ports_and_non_http() {
        let port = {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let r = probe(&format!("http://127.0.0.1:{port}/")).unwrap();
        assert_eq!(r.outcome, Outcome::Refused);

        let port = serve(vec!["SSH-2.0-OpenSSH_9.6\r\n\r\n".into()]);
        let r = probe(&format!("http://127.0.0.1:{port}/")).unwrap();
        assert_eq!(r.outcome, Outcome::NotHttp);

        let port = serve(vec![String::new()]);
        let r = probe(&format!("https://127.0.0.1:{port}/")).unwrap();
        assert_eq!(r.outcome, Outcome::Accepts);
    }
}
