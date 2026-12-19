//! Saved repositories and their run history.

use serde::{Deserialize, Serialize};

/// Runs kept per repository (FR-SP-010).
pub const MAX_RUNS: usize = 20;
/// Output lines kept per step (BR-SP-009).
pub const TAIL_LINES: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Command {
    pub label: String,
    /// One line, run as `cmd /d /s /c <line>` on Windows (FR-SP-011).
    pub line: String,
    /// Folder relative to the repository root ("." for the root).
    #[serde(default = "dot")]
    pub cwd: String,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default = "default_timeout")]
    pub timeout_s: u64,
}

fn dot() -> String {
    ".".into()
}
fn yes() -> bool {
    true
}
fn default_timeout() -> u64 {
    900
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum Schedule {
    Off,
    Daily { hour: u8, minute: u8 },
    EveryNHours { hours: u8 },
}

impl Default for Schedule {
    /// Daily schedule on by default (BR-SP-007).
    fn default() -> Self {
        Schedule::Daily {
            hour: 8,
            minute: 30,
        }
    }
}

impl Schedule {
    pub fn describe(&self) -> String {
        match self {
            Schedule::Off => "Off".into(),
            Schedule::Daily { hour, minute } => format!("Daily at {hour:02}:{minute:02}"),
            Schedule::EveryNHours { hours } => format!("Every {hours} hours"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    Updated,
    UpToDate,
    Skipped,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    Ok,
    Failed,
    TimedOut,
    Skipped,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub name: String,
    pub status: StepStatus,
    #[serde(default)]
    pub seconds: f64,
    #[serde(default)]
    pub output: Vec<String>,
}

/// What a skipped or failed run needs from the user (FR-SP-008).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fix {
    None,
    OpenFolder,
    OpenTerminal,
    Retry,
    SignIn,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Run {
    /// "manual" or "schedule".
    pub trigger: String,
    pub status: RunStatus,
    pub message: String,
    pub fix: Fix,
    /// Unix seconds.
    pub started: i64,
    pub finished: i64,
    #[serde(default)]
    pub before: Option<String>,
    #[serde(default)]
    pub after: Option<String>,
    /// Up to 20 commit subjects pulled in.
    #[serde(default)]
    pub commits: Vec<String>,
    #[serde(default)]
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Repo {
    pub id: String,
    pub name: String,
    pub root: String,
    #[serde(default = "origin")]
    pub remote: String,
    /// The branch to follow; `None` follows whatever is checked out.
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub commands: Vec<Command>,
    #[serde(default)]
    pub schedule: Schedule,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// When the schedule was last changed (unix seconds).
    #[serde(default)]
    pub schedule_since: Option<i64>,
    /// When the last scheduled run happened (unix seconds).
    #[serde(default)]
    pub last_scheduled: Option<i64>,
    #[serde(default)]
    pub runs: Vec<Run>,
}

fn origin() -> String {
    "origin".into()
}

impl Repo {
    pub fn last_run(&self) -> Option<&Run> {
        self.runs.last()
    }

    pub fn push_run(&mut self, run: Run) {
        self.runs.push(run);
        let extra = self.runs.len().saturating_sub(MAX_RUNS);
        self.runs.drain(..extra);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_are_capped() {
        let mut r = Repo {
            id: "a".into(),
            name: "a".into(),
            root: "/a".into(),
            remote: "origin".into(),
            branch: None,
            commands: vec![],
            schedule: Schedule::default(),
            enabled: true,
            schedule_since: None,
            last_scheduled: None,
            runs: vec![],
        };
        for i in 0..25 {
            r.push_run(Run {
                trigger: "manual".into(),
                status: RunStatus::UpToDate,
                message: i.to_string(),
                fix: Fix::None,
                started: i,
                finished: i,
                before: None,
                after: None,
                commits: vec![],
                steps: vec![],
            });
        }
        assert_eq!(r.runs.len(), MAX_RUNS);
        assert_eq!(r.runs[0].message, "5");
    }

    #[test]
    fn schedule_round_trips_and_describes() {
        let s: Schedule = serde_json::from_str(r#"{"mode":"every_n_hours","hours":6}"#).unwrap();
        assert_eq!(s, Schedule::EveryNHours { hours: 6 });
        assert_eq!(Schedule::default().describe(), "Daily at 08:30");
    }
}
