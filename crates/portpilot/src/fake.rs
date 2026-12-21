//! An in-memory system for tests.

use crate::{
    Field, KillOutcome, ProcDetails, ProcEntry, ProcIdentity, Proto, Socket, SocketState, System,
};
use cooltools_core::{AppError, ErrorCode, error::Result};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Clone)]
pub struct FakeProc {
    pub entry: ProcEntry,
    pub started_ms: u64,
    pub exe: Option<PathBuf>,
    pub cwd: Option<PathBuf>,
    pub cmd: String,
    pub denied: bool,
    pub protected: bool,
}

#[derive(Default)]
pub struct FakeSystem {
    pub sockets: Vec<Socket>,
    pub procs: RefCell<HashMap<u32, FakeProc>>,
    pub ended: RefCell<Vec<u32>>,
    pub details_calls: RefCell<usize>,
}

impl FakeSystem {
    pub fn add(&mut self, pid: u32, ppid: u32, name: &str, started_ms: u64) -> &mut FakeProc {
        self.procs.get_mut().insert(
            pid,
            FakeProc {
                entry: ProcEntry {
                    pid,
                    parent_pid: ppid,
                    name: name.into(),
                    threads: 1,
                },
                started_ms,
                exe: Some(PathBuf::from(format!("/apps/{name}"))),
                cwd: None,
                cmd: name.into(),
                denied: false,
                protected: false,
            },
        );
        self.procs.get_mut().get_mut(&pid).unwrap()
    }

    pub fn listen(&mut self, proto: Proto, addr: &str, pid: Option<u32>) {
        self.sockets.push(Socket {
            proto,
            local: addr.parse().unwrap(),
            remote: None,
            state: if proto == Proto::Tcp {
                SocketState::Listen
            } else {
                SocketState::None
            },
            pid,
        });
    }

    pub fn id(&self, pid: u32) -> ProcIdentity {
        let p = &self.procs.borrow()[&pid];
        ProcIdentity {
            pid,
            started_ms: p.started_ms,
            exe: p.exe.clone(),
        }
    }
}

impl System for FakeSystem {
    fn sockets(&self) -> Result<Vec<Socket>> {
        Ok(self.sockets.clone())
    }
    fn processes(&self) -> Result<Vec<ProcEntry>> {
        let mut v: Vec<ProcEntry> = self
            .procs
            .borrow()
            .values()
            .map(|p| p.entry.clone())
            .collect();
        v.sort_by_key(|e| e.pid);
        Ok(v)
    }
    fn identity(&self, pid: u32) -> Result<Option<ProcIdentity>> {
        match self.procs.borrow().get(&pid) {
            None => Ok(None),
            Some(p) if p.denied => Err(AppError::new(ErrorCode::PermissionDenied, "denied")),
            Some(p) => Ok(Some(ProcIdentity {
                pid,
                started_ms: p.started_ms,
                exe: p.exe.clone(),
            })),
        }
    }
    fn details(&self, pid: u32) -> ProcDetails {
        *self.details_calls.borrow_mut() += 1;
        match self.procs.borrow().get(&pid) {
            None => ProcDetails::gone(),
            Some(p) if p.denied => ProcDetails::denied(),
            Some(p) => ProcDetails {
                exe: p.exe.clone().map_or(Field::Denied, Field::Ok),
                command_line: Field::Ok(p.cmd.clone()),
                cwd: p.cwd.clone().map_or(Field::Denied, Field::Ok),
                user: Field::Ok("me".into()),
                started_ms: Field::Ok(p.started_ms),
                cpu_ms: Field::Ok(1000),
                rss_bytes: Field::Ok(50 * 1024 * 1024),
            },
        }
    }
    fn end_process(&self, expected: &ProcIdentity) -> Result<KillOutcome> {
        let mut procs = self.procs.borrow_mut();
        let Some(p) = procs.get(&expected.pid) else {
            return Ok(KillOutcome::AlreadyExited);
        };
        if p.started_ms != expected.started_ms {
            return Ok(KillOutcome::Stale);
        }
        if p.protected {
            return Err(AppError::new(ErrorCode::PermissionDenied, "protected"));
        }
        procs.remove(&expected.pid);
        self.ended.borrow_mut().push(expected.pid);
        Ok(KillOutcome::Ended)
    }
}
