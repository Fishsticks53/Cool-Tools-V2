//! Point-in-time view of listening ports and their processes (FR-PP-001 to
//! FR-PP-004). A [`Collector`] keeps caches between refreshes: process
//! details and project attribution are read once per process run (PID plus
//! start time), not on every refresh.

use crate::docker::{DockerCache, Published};
use crate::project::{Attributor, Project};
use crate::scope::{Scope, classify};
use crate::{ProcDetails, ProcEntry, ProcIdentity, Proto, Socket, SocketState, System, cmdline};
use cooltools_core::error::Result;
use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::time::Instant;

/// How much of a process could be read (FR-PP-008: degrade, never elevate).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    Full,
    /// Some details are hidden (typically the working folder).
    Partial,
    /// The process could not be opened at all.
    Denied,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcInfo {
    pub pid: u32,
    pub name: String,
    pub identity: Option<ProcIdentity>,
    pub access: Access,
    pub project: Option<Project>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockerLink {
    pub container: String,
    pub image: String,
    pub compose_project: Option<String>,
    pub compose_service: Option<String>,
    pub mappings: Vec<String>,
}

impl DockerLink {
    /// "shop/db" for Compose services, else the container name.
    pub fn label(&self) -> String {
        match (&self.compose_project, &self.compose_service) {
            (Some(p), Some(s)) => format!("{p}/{s}"),
            _ => self.container.clone(),
        }
    }
}

/// A listening TCP socket or a bound UDP socket.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub proto: Proto,
    pub local: SocketAddr,
    pub scope: Scope,
    pub pid: Option<u32>,
    pub docker: Option<DockerLink>,
}

impl Binding {
    /// A stable key for keeping the selection across refreshes.
    pub fn key(&self) -> String {
        format!(
            "{}|{}|{}",
            self.proto.as_str(),
            self.local,
            self.pid.map(|p| p.to_string()).unwrap_or_default()
        )
    }

    /// The loopback address to reach this socket from this PC, if any.
    pub fn loopback_url(&self) -> Option<String> {
        if self.proto != Proto::Tcp {
            return None;
        }
        let port = self.local.port();
        match (self.scope, self.local) {
            (Scope::Loopback | Scope::Wildcard, SocketAddr::V4(_)) => {
                Some(format!("http://127.0.0.1:{port}/"))
            }
            (Scope::Loopback | Scope::Wildcard, SocketAddr::V6(_)) => {
                Some(format!("http://[::1]:{port}/"))
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    /// Listening TCP and bound UDP sockets, sorted by protocol, port, address.
    pub bindings: Vec<Binding>,
    /// Other TCP sockets (connections), for a process's detail view.
    pub connections: Vec<Socket>,
    pub processes: HashMap<u32, ProcInfo>,
    /// The whole process list, for children.
    pub all_processes: Vec<ProcEntry>,
    pub docker_available: bool,
}

impl Snapshot {
    pub fn process(&self, pid: Option<u32>) -> Option<&ProcInfo> {
        self.processes.get(&pid?)
    }

    /// Everything bound to `port` (FR-PP-007, "who is using 5173?").
    pub fn users_of(&self, port: u16) -> Vec<&Binding> {
        self.bindings
            .iter()
            .filter(|b| b.local.port() == port)
            .collect()
    }

    pub fn children(&self, pid: u32) -> Vec<&ProcEntry> {
        self.all_processes
            .iter()
            .filter(|p| p.parent_pid == pid && p.pid != pid)
            .collect()
    }

    /// All descendants, deepest first, as shown before "End process tree".
    pub fn descendants(&self, pid: u32) -> Vec<&ProcEntry> {
        let mut out = Vec::new();
        let mut seen = HashSet::from([pid]);
        fn walk<'a>(
            s: &'a Snapshot,
            pid: u32,
            seen: &mut HashSet<u32>,
            out: &mut Vec<&'a ProcEntry>,
        ) {
            for c in s.children(pid) {
                if seen.insert(c.pid) {
                    walk(s, c.pid, seen, out);
                    out.push(c);
                }
            }
        }
        walk(self, pid, &mut seen, &mut out);
        out
    }

    pub fn connections_of(&self, pid: u32) -> Vec<&Socket> {
        self.connections
            .iter()
            .filter(|s| s.pid == Some(pid))
            .collect()
    }

    /// Bindings whose process could not be read.
    pub fn hidden_count(&self) -> usize {
        self.bindings
            .iter()
            .filter(|b| {
                self.process(b.pid)
                    .map(|p| p.access != Access::Full)
                    .unwrap_or(true)
            })
            .count()
    }
}

struct Meta {
    identity: ProcIdentity,
    access: Access,
    project: Option<Project>,
}

/// Details of one process for the detail panel.
#[derive(Debug, Clone)]
pub struct Inspection {
    pub identity: Option<ProcIdentity>,
    pub details: ProcDetails,
    /// Percent of the whole machine since the previous inspection.
    pub cpu_percent: Option<f64>,
}

pub struct Collector {
    attributor: Attributor,
    meta: HashMap<u32, Meta>,
    docker: DockerCache,
    docker_fetch: fn() -> Option<Vec<Published>>,
    cpu: HashMap<(u32, u64), (u64, Instant)>,
}

impl Default for Collector {
    fn default() -> Self {
        Self::new(crate::docker::fetch)
    }
}

fn access_of(d: &ProcDetails) -> Access {
    if d.exe.is_ok() && d.cwd.is_ok() && d.command_line.is_ok() {
        Access::Full
    } else {
        Access::Partial
    }
}

impl Collector {
    pub fn new(docker_fetch: fn() -> Option<Vec<Published>>) -> Self {
        Collector {
            attributor: Attributor::new(),
            meta: HashMap::new(),
            docker: DockerCache::default(),
            docker_fetch,
            cpu: HashMap::new(),
        }
    }

    fn info(&mut self, sys: &dyn System, pid: u32, name: String) -> ProcInfo {
        let identity = match sys.identity(pid) {
            Ok(Some(id)) => id,
            Ok(None) | Err(_) => {
                self.meta.remove(&pid);
                return ProcInfo {
                    pid,
                    name,
                    identity: None,
                    access: Access::Denied,
                    project: None,
                };
            }
        };
        let cached = self
            .meta
            .get(&pid)
            .is_some_and(|m| m.identity.started_ms == identity.started_ms);
        if !cached {
            let d = sys.details(pid);
            let args = d
                .command_line
                .ok()
                .map(|c| cmdline::split(c))
                .unwrap_or_default();
            let project = self.attributor.attribute(
                d.cwd.ok().map(|p| p.as_path()),
                &args,
                d.exe.ok().map(|p| p.as_path()),
            );
            self.meta.insert(
                pid,
                Meta {
                    identity: identity.clone(),
                    access: access_of(&d),
                    project,
                },
            );
        }
        let m = &self.meta[&pid];
        ProcInfo {
            pid,
            name,
            identity: Some(m.identity.clone()),
            access: m.access,
            project: m.project.clone(),
        }
    }

    /// Takes a fresh snapshot.
    pub fn collect(&mut self, sys: &dyn System) -> Result<Snapshot> {
        let sockets = sys.sockets()?;
        let all_processes = sys.processes().unwrap_or_default();
        let names: HashMap<u32, &str> = all_processes
            .iter()
            .map(|p| (p.pid, p.name.as_str()))
            .collect();

        let mut bindings = Vec::new();
        let mut connections = Vec::new();
        for s in sockets {
            let listening = s.proto == Proto::Udp || s.state == SocketState::Listen;
            if !listening {
                connections.push(s);
                continue;
            }
            bindings.push(Binding {
                proto: s.proto,
                local: s.local,
                scope: classify(s.local.ip()),
                pid: s.pid,
                docker: None,
            });
        }
        bindings.sort_by(|a, b| {
            (a.proto, a.local.port(), a.local.ip(), a.pid).cmp(&(
                b.proto,
                b.local.port(),
                b.local.ip(),
                b.pid,
            ))
        });
        bindings.dedup();

        let pids: Vec<u32> = {
            let mut v: Vec<u32> = bindings.iter().filter_map(|b| b.pid).collect();
            v.sort_unstable();
            v.dedup();
            v
        };
        let mut processes = HashMap::new();
        for pid in pids {
            let name = names
                .get(&pid)
                .map(|n| n.to_string())
                .unwrap_or_else(|| format!("PID {pid}"));
            processes.insert(pid, self.info(sys, pid, name));
        }
        self.meta.retain(|pid, _| processes.contains_key(pid));

        let fetch = self.docker_fetch;
        let published = self.docker.get(fetch);
        let docker_available = published.is_some();
        if let Some(published) = published {
            for b in &mut bindings {
                let hits: Vec<&Published> = published
                    .iter()
                    .filter(|p| p.host_port == b.local.port() && p.proto == b.proto)
                    .collect();
                if let Some(first) = hits.first() {
                    let mut mappings: Vec<String> = hits.iter().map(|p| p.mapping()).collect();
                    mappings.dedup();
                    b.docker = Some(DockerLink {
                        container: first.container.clone(),
                        image: first.image.clone(),
                        compose_project: first.compose_project.clone(),
                        compose_service: first.compose_service.clone(),
                        mappings,
                    });
                }
            }
        }

        Ok(Snapshot {
            bindings,
            connections,
            processes,
            all_processes,
            docker_available,
        })
    }

    /// Reads one process in full for the detail panel.
    pub fn inspect(&mut self, sys: &dyn System, pid: u32) -> Inspection {
        let identity = sys.identity(pid).ok().flatten();
        let details = sys.details(pid);
        let mut cpu_percent = None;
        if let (Some(id), Some(cpu)) = (&identity, details.cpu_ms.ok().copied()) {
            let now = Instant::now();
            let key = (pid, id.started_ms);
            if let Some((prev, at)) = self.cpu.get(&key) {
                let wall = now.duration_since(*at).as_millis() as f64;
                let cores = std::thread::available_parallelism()
                    .map(|n| n.get())
                    .unwrap_or(1) as f64;
                if wall >= 200.0 {
                    let used = cpu.saturating_sub(*prev) as f64;
                    cpu_percent = Some((used / wall / cores * 100.0).clamp(0.0, 100.0));
                }
            }
            if self.cpu.len() > 256 {
                self.cpu.clear();
            }
            if cpu_percent.is_some() || !self.cpu.contains_key(&key) {
                self.cpu.insert(key, (cpu, now));
            }
        }
        Inspection {
            identity,
            details,
            cpu_percent,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::FakeSystem;

    fn no_docker() -> Option<Vec<Published>> {
        None
    }

    fn with_docker() -> Option<Vec<Published>> {
        Some(crate::docker::parse_ps(
            r#"{"ID":"abc","Image":"postgres:16","Labels":"com.docker.compose.project=shop,com.docker.compose.service=db","Names":"shop-db-1","Ports":"0.0.0.0:5432->5432/tcp"}"#,
        ))
    }

    #[test]
    fn builds_sorted_bindings_with_projects_and_access() {
        let t = tempfile::tempdir().unwrap();
        let app = t.path().join("web");
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(app.join("package.json"), r#"{"name":"web"}"#).unwrap();

        let mut sys = FakeSystem::default();
        sys.add(100, 1, "node.exe", 1000).cwd = Some(app.clone());
        sys.add(200, 1, "svchost.exe", 500).denied = true;
        sys.add(300, 1, "python.exe", 2000); // cwd hidden
        sys.listen(Proto::Tcp, "0.0.0.0:5173", Some(100));
        sys.listen(Proto::Tcp, "[::]:5173", Some(100));
        sys.listen(Proto::Udp, "0.0.0.0:5353", Some(200));
        sys.listen(Proto::Tcp, "127.0.0.1:8000", Some(300));
        sys.listen(Proto::Tcp, "127.0.0.1:9", None);
        sys.sockets.push(Socket {
            proto: Proto::Tcp,
            local: "127.0.0.1:50000".parse().unwrap(),
            remote: Some("127.0.0.1:5173".parse().unwrap()),
            state: SocketState::Established,
            pid: Some(100),
        });

        let mut c = Collector::new(no_docker);
        let s = c.collect(&sys).unwrap();
        let ports: Vec<(Proto, u16)> = s
            .bindings
            .iter()
            .map(|b| (b.proto, b.local.port()))
            .collect();
        assert_eq!(
            ports,
            [
                (Proto::Tcp, 9),
                (Proto::Tcp, 5173),
                (Proto::Tcp, 5173),
                (Proto::Tcp, 8000),
                (Proto::Udp, 5353)
            ]
        );
        assert_eq!(s.connections.len(), 1);
        assert_eq!(s.connections_of(100).len(), 1);
        let node = &s.processes[&100];
        assert_eq!(node.access, Access::Full);
        assert_eq!(node.project.as_ref().unwrap().name, "web");
        assert_eq!(s.processes[&200].access, Access::Denied);
        assert_eq!(s.processes[&200].name, "svchost.exe");
        assert_eq!(s.processes[&300].access, Access::Partial);
        assert_eq!(s.hidden_count(), 3); // no-pid, denied and partial
        assert_eq!(s.users_of(5173).len(), 2);
        assert!(!s.docker_available);
        assert_eq!(s.bindings[1].scope, Scope::Wildcard);
        assert_eq!(
            s.bindings[1].loopback_url().as_deref(),
            Some("http://127.0.0.1:5173/")
        );
        assert_eq!(
            s.bindings[2].loopback_url().as_deref(),
            Some("http://[::1]:5173/")
        );
        assert_eq!(s.bindings[4].loopback_url(), None);
    }

    #[test]
    fn details_are_read_once_per_process_run() {
        let mut sys = FakeSystem::default();
        sys.add(100, 1, "node.exe", 1000);
        sys.listen(Proto::Tcp, "127.0.0.1:3000", Some(100));
        let mut c = Collector::new(no_docker);
        c.collect(&sys).unwrap();
        c.collect(&sys).unwrap();
        assert_eq!(*sys.details_calls.borrow(), 1);
        // Same PID, new process run: read again.
        sys.procs.borrow_mut().get_mut(&100).unwrap().started_ms = 9999;
        c.collect(&sys).unwrap();
        assert_eq!(*sys.details_calls.borrow(), 2);
    }

    #[test]
    fn docker_ports_are_linked() {
        let mut sys = FakeSystem::default();
        sys.add(50, 1, "com.docker.backend.exe", 10);
        sys.listen(Proto::Tcp, "0.0.0.0:5432", Some(50));
        sys.listen(Proto::Udp, "0.0.0.0:5432", Some(50));
        let mut c = Collector::new(with_docker);
        let s = c.collect(&sys).unwrap();
        assert!(s.docker_available);
        let d = s.bindings[0].docker.as_ref().unwrap();
        assert_eq!(d.label(), "shop/db");
        assert_eq!(d.image, "postgres:16");
        assert!(s.bindings[1].docker.is_none());
    }

    #[test]
    fn descendants_are_deepest_first() {
        let mut sys = FakeSystem::default();
        sys.add(10, 1, "npm", 1);
        sys.add(11, 10, "node", 2);
        sys.add(12, 11, "esbuild", 3);
        sys.add(13, 10, "node", 4);
        sys.listen(Proto::Tcp, "127.0.0.1:3000", Some(11));
        let s = Collector::new(no_docker).collect(&sys).unwrap();
        let d: Vec<u32> = s.descendants(10).iter().map(|p| p.pid).collect();
        assert_eq!(d, [12, 11, 13]);
        assert_eq!(s.children(10).len(), 2);
    }

    #[test]
    fn cpu_percent_needs_two_samples() {
        let mut sys = FakeSystem::default();
        sys.add(10, 1, "node", 1);
        let mut c = Collector::new(no_docker);
        let first = c.inspect(&sys, 10);
        assert!(first.cpu_percent.is_none());
        assert!(first.identity.is_some());
        assert!(first.details.user.is_ok());
    }
}
