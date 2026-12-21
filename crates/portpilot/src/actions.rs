//! End process and End process tree (FR-PP-005). A process is never ended
//! by PID alone: its start time (and executable, when known) must still
//! match what the user saw, checked again right before ending it.

use crate::{KillOutcome, ProcIdentity, System, same_run};
use cooltools_core::error::Result;
use std::collections::{HashMap, HashSet};

/// Ends one process if it is still the run the user selected.
pub fn end_process(sys: &dyn System, expected: &ProcIdentity) -> Result<KillOutcome> {
    sys.end_process(expected)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeResult {
    /// What happened to the selected process itself.
    pub root: Option<KillOutcome>,
    pub ended: Vec<u32>,
    pub already_exited: Vec<u32>,
    /// Children that changed identity before they could be ended.
    pub stale: Vec<u32>,
    /// Processes Windows didn't allow ending, with the reason.
    pub failed: Vec<(u32, String)>,
}

impl TreeResult {
    pub fn summary(&self, name: &str, pid: u32) -> String {
        let children = self.ended.iter().filter(|p| **p != pid).count();
        match self.root {
            Some(KillOutcome::Stale) => format!(
                "Nothing was ended: PID {pid} now belongs to a different process. Refresh and check again."
            ),
            _ if !self.failed.is_empty() => format!(
                "Ended {} of {} processes. Windows didn't allow ending {}.",
                self.ended.len(),
                self.ended.len() + self.failed.len(),
                self.failed
                    .iter()
                    .map(|(p, _)| format!("PID {p}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Some(KillOutcome::AlreadyExited) if children == 0 => {
                format!("{name} (PID {pid}) had already exited.")
            }
            _ => match children {
                0 => format!("Ended {name} (PID {pid})."),
                1 => format!("Ended {name} (PID {pid}) and 1 child process."),
                n => format!("Ended {name} (PID {pid}) and {n} child processes."),
            },
        }
    }
}

/// Ends the process's descendants, deepest first, then the process.
pub fn end_tree(sys: &dyn System, root: &ProcIdentity) -> Result<TreeResult> {
    let mut result = TreeResult {
        root: None,
        ended: Vec::new(),
        already_exited: Vec::new(),
        stale: Vec::new(),
        failed: Vec::new(),
    };
    match sys.identity(root.pid)? {
        None => {
            result.root = Some(KillOutcome::AlreadyExited);
            result.already_exited.push(root.pid);
            return Ok(result);
        }
        Some(current) if !same_run(&current, root) => {
            result.root = Some(KillOutcome::Stale);
            return Ok(result);
        }
        Some(_) => {}
    }

    let list = sys.processes()?;
    let mut children: HashMap<u32, Vec<u32>> = HashMap::new();
    for p in &list {
        if p.pid != p.parent_pid {
            children.entry(p.parent_pid).or_default().push(p.pid);
        }
    }
    // Collect descendants deepest first. A child counts only if it started
    // after its parent: Windows keeps the parent PID of orphans, and that
    // PID may since have been reused by an unrelated process.
    let mut order: Vec<ProcIdentity> = Vec::new();
    let mut seen = HashSet::from([root.pid]);
    fn walk(
        sys: &dyn System,
        parent: &ProcIdentity,
        children: &HashMap<u32, Vec<u32>>,
        seen: &mut HashSet<u32>,
        order: &mut Vec<ProcIdentity>,
        failed: &mut Vec<(u32, String)>,
    ) {
        let Some(kids) = children.get(&parent.pid) else {
            return;
        };
        for &pid in kids {
            if !seen.insert(pid) {
                continue;
            }
            match sys.identity(pid) {
                Ok(Some(id)) if id.started_ms >= parent.started_ms => {
                    walk(sys, &id, children, seen, order, failed);
                    order.push(id);
                }
                Ok(_) => {}
                Err(e) => failed.push((pid, e.message)),
            }
        }
    }
    walk(
        sys,
        root,
        &children,
        &mut seen,
        &mut order,
        &mut result.failed,
    );

    for id in order.iter().chain(std::iter::once(root)) {
        match sys.end_process(id) {
            Ok(KillOutcome::Ended) => result.ended.push(id.pid),
            Ok(KillOutcome::AlreadyExited) => result.already_exited.push(id.pid),
            Ok(KillOutcome::Stale) => result.stale.push(id.pid),
            Err(e) => result.failed.push((id.pid, e.message)),
        }
    }
    let r = root.pid;
    result.root = if result.ended.contains(&r) {
        Some(KillOutcome::Ended)
    } else if result.stale.contains(&r) {
        Some(KillOutcome::Stale)
    } else if result.already_exited.contains(&r) {
        Some(KillOutcome::AlreadyExited)
    } else {
        None
    };
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::FakeSystem;

    #[test]
    fn single_end_rejects_a_reused_pid() {
        let mut sys = FakeSystem::default();
        sys.add(10, 1, "node", 100);
        let seen = sys.id(10);
        // The process exits and the PID is reused by something else.
        sys.procs.borrow_mut().get_mut(&10).unwrap().started_ms = 200;
        assert_eq!(end_process(&sys, &seen).unwrap(), KillOutcome::Stale);
        assert!(sys.ended.borrow().is_empty());
        let now = sys.id(10);
        assert_eq!(end_process(&sys, &now).unwrap(), KillOutcome::Ended);
        assert_eq!(end_process(&sys, &now).unwrap(), KillOutcome::AlreadyExited);
    }

    #[test]
    fn tree_ends_children_first_and_skips_unrelated_reuse() {
        let mut sys = FakeSystem::default();
        sys.add(10, 1, "npm", 100);
        sys.add(11, 10, "node", 110);
        sys.add(12, 11, "esbuild", 120);
        sys.add(13, 10, "node", 130);
        // Started before PID 10 existed: an orphan of an older PID 10.
        sys.add(14, 10, "unrelated", 50);
        let root = sys.id(10);
        let r = end_tree(&sys, &root).unwrap();
        assert_eq!(*sys.ended.borrow(), [12, 11, 13, 10]);
        assert_eq!(r.root, Some(KillOutcome::Ended));
        assert!(sys.procs.borrow().contains_key(&14));
        assert_eq!(
            r.summary("npm", 10),
            "Ended npm (PID 10) and 3 child processes."
        );
    }

    #[test]
    fn tree_stops_when_root_changed() {
        let mut sys = FakeSystem::default();
        sys.add(10, 1, "npm", 100);
        sys.add(11, 10, "node", 110);
        let mut root = sys.id(10);
        root.started_ms = 5;
        let r = end_tree(&sys, &root).unwrap();
        assert_eq!(r.root, Some(KillOutcome::Stale));
        assert!(sys.ended.borrow().is_empty());
        assert!(r.summary("npm", 10).starts_with("Nothing was ended"));
    }

    #[test]
    fn tree_reports_processes_that_could_not_be_ended() {
        let mut sys = FakeSystem::default();
        sys.add(10, 1, "npm", 100);
        sys.add(11, 10, "service", 110).protected = true;
        let root = sys.id(10);
        let r = end_tree(&sys, &root).unwrap();
        assert_eq!(r.ended, [10]);
        assert_eq!(r.failed.len(), 1);
        assert_eq!(r.failed[0].0, 11);
        assert!(r.summary("npm", 10).contains("didn't allow ending PID 11"));
    }

    #[test]
    fn tree_on_exited_root() {
        let mut sys = FakeSystem::default();
        sys.add(10, 1, "npm", 100);
        let root = sys.id(10);
        sys.procs.borrow_mut().remove(&10);
        let r = end_tree(&sys, &root).unwrap();
        assert_eq!(r.root, Some(KillOutcome::AlreadyExited));
        assert_eq!(r.summary("npm", 10), "npm (PID 10) had already exited.");
    }
}
