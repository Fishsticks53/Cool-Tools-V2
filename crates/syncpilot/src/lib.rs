//! SyncPilot: keep followed repositories up to date safely (SRS 3.7).
//! Fetch, then fast-forward only. Never stash, reset, rebase or force.

pub mod discover;
pub mod git;
pub mod model;
pub mod schedule;
pub mod store;
pub mod update;

pub use model::{Command, Repo, Run, RunStatus, Schedule, Step, StepStatus};
