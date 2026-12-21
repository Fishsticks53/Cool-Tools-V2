//! PortPilot (SRS 3.5): who is using each port, which project it belongs
//! to, and ending it safely. The operating system is reached through the
//! [`System`] trait so the logic is tested with fakes; [`OsSystem`] is the
//! real one.

pub mod actions;
pub mod cmdline;
pub mod docker;
pub mod probe;
pub mod project;
pub mod scope;
pub mod settings;
pub mod snapshot;

use cooltools_core::error::Result;
pub use cooltools_platform::procnet::{
    Field, KillOutcome, ProcDetails, ProcEntry, ProcIdentity, Proto, Socket, SocketState, same_run,
};

/// The operating-system calls PortPilot needs.
pub trait System {
    fn sockets(&self) -> Result<Vec<Socket>>;
    fn processes(&self) -> Result<Vec<ProcEntry>>;
    fn identity(&self, pid: u32) -> Result<Option<ProcIdentity>>;
    fn details(&self, pid: u32) -> ProcDetails;
    fn end_process(&self, expected: &ProcIdentity) -> Result<KillOutcome>;
}

/// The real system.
pub struct OsSystem;

impl System for OsSystem {
    fn sockets(&self) -> Result<Vec<Socket>> {
        cooltools_platform::procnet::sockets()
    }
    fn processes(&self) -> Result<Vec<ProcEntry>> {
        cooltools_platform::procnet::processes()
    }
    fn identity(&self, pid: u32) -> Result<Option<ProcIdentity>> {
        cooltools_platform::procnet::identity(pid)
    }
    fn details(&self, pid: u32) -> ProcDetails {
        cooltools_platform::procnet::details(pid)
    }
    fn end_process(&self, expected: &ProcIdentity) -> Result<KillOutcome> {
        cooltools_platform::procnet::end_process(expected)
    }
}

#[cfg(test)]
pub(crate) mod fake;
