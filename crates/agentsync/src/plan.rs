//! Review and apply. A plan says, per agent, what is on disk now, what will
//! be written and whether someone edited the block outside the app. Apply
//! writes all chosen files or none: on any failure every touched file is
//! restored byte for byte (FR-AS-005).

use crate::agents::{Agent, Env, Scope, target_path};
use crate::block::{self, Parsed};
use crate::diff;
use crate::state::SyncState;
use crate::{InstructionSet, fingerprint};
use cooltools_core::{AppError, ErrorCode};
use std::path::{Path, PathBuf};

/// The seven states from the earlier version (FR-AS-004).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// The file doesn't exist yet.
    Create,
    /// Safe to write: the block is as the app left it, or there is none yet.
    UpdateSafe,
    /// The block already holds this text.
    Unchanged,
    /// The app wrote a block here before, but it has been removed.
    MissingManaged,
    /// The block was edited outside the app; the app's text hasn't changed.
    DriftTargetOnly,
    /// The block was edited outside the app and the app's text changed too.
    DriftBoth,
    /// The markers are broken; the file will not be touched.
    Conflict,
}

impl State {
    pub fn label(self) -> &'static str {
        match self {
            State::Create => "new file",
            State::UpdateSafe => "will update",
            State::Unchanged => "in sync",
            State::MissingManaged => "managed block was removed",
            State::DriftTargetOnly => "edited outside the app",
            State::DriftBoth => "edited outside the app (both changed)",
            State::Conflict => "can't update: markers broken",
        }
    }

    /// Writing over someone else's edit needs an extra confirmation.
    pub fn needs_confirmation(self) -> bool {
        matches!(self, State::DriftTargetOnly | State::DriftBoth)
    }

    pub fn writes(self) -> bool {
        !matches!(self, State::Unchanged | State::Conflict)
    }
}

/// What one agent's file looks like now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OnDisk {
    pub agent: Agent,
    pub path: PathBuf,
    /// `None` when the file doesn't exist.
    pub bytes: Option<Vec<u8>>,
    pub text: String,
    pub parsed: Parsed,
}

pub fn read_on_disk(agent: Agent, scope: &Scope, env: &Env) -> Result<OnDisk, AppError> {
    let path = target_path(agent, scope, env);
    let bytes = match std::fs::read(&path) {
        Ok(b) => Some(b),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(AppError::io(&format!("read {}", path.display()), &e)),
    };
    let text = bytes
        .as_deref()
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default();
    let parsed = block::parse(&text);
    Ok(OnDisk {
        agent,
        path,
        bytes,
        text,
        parsed,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub agent: Agent,
    pub path: PathBuf,
    pub state: State,
    pub before: Option<Vec<u8>>,
    pub after: String,
    pub new_block: String,
    pub diff: Option<Vec<diff::Line>>,
    pub note: String,
}

pub fn classify(disk: &OnDisk, desired_block: &str, last: Option<&str>) -> State {
    if disk.bytes.is_none() {
        return State::Create;
    }
    match &disk.parsed {
        Parsed::Malformed(_) => State::Conflict,
        Parsed::NoBlock => {
            if last.is_some() {
                State::MissingManaged
            } else {
                State::UpdateSafe
            }
        }
        Parsed::Block { inner, .. } => {
            let desired = desired_block.trim_end();
            if inner.trim_end() == desired {
                return State::Unchanged;
            }
            let current = fingerprint(inner.trim_end());
            match last {
                Some(l) if l == current => State::UpdateSafe,
                Some(l) if l == fingerprint(desired) => State::DriftTargetOnly,
                Some(_) => State::DriftBoth,
                None => State::DriftTargetOnly,
            }
        }
    }
}

/// Builds the plan for the chosen agents.
pub fn plan(
    set: &InstructionSet,
    agents: &[Agent],
    scope: &Scope,
    env: &Env,
    state: &SyncState,
) -> Result<Vec<Change>, AppError> {
    let mut out = Vec::new();
    for &agent in agents {
        let disk = read_on_disk(agent, scope, env)?;
        let desired = set.effective(agent);
        let st = classify(&disk, &desired, state.last_written(&disk.path));
        let (after, note) = match block::apply(&disk.text, &desired) {
            Ok(a) => (a, String::new()),
            Err(m) => (disk.text.clone(), m),
        };
        let diff = diff::lines(&disk.text, &after);
        out.push(Change {
            agent,
            path: disk.path,
            state: st,
            before: disk.bytes,
            after,
            new_block: desired.trim_end().to_string(),
            diff,
            note,
        });
    }
    Ok(out)
}

/// Writes every change whose state writes. Refuses if any file changed
/// since the plan was made, or if a drift wasn't confirmed. All-or-nothing.
pub fn apply(
    changes: &[Change],
    confirm_drift: bool,
    state: &mut SyncState,
) -> Result<usize, AppError> {
    let to_write: Vec<&Change> = changes.iter().filter(|c| c.state.writes()).collect();
    if !confirm_drift && to_write.iter().any(|c| c.state.needs_confirmation()) {
        return Err(AppError::invalid(
            "Some files were edited outside the app. Tick the box to replace those edits, or leave those agents out.",
        ));
    }
    // Freshness: the files must still be exactly what was reviewed.
    for c in &to_write {
        let now = match std::fs::read(&c.path) {
            Ok(b) => Some(b),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => return Err(AppError::io(&format!("read {}", c.path.display()), &e)),
        };
        if now != c.before {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "{} changed after you reviewed it. Review again before applying.",
                    c.path.display()
                ),
            ));
        }
    }
    let mut done: Vec<&Change> = Vec::new();
    for c in &to_write {
        if let Err(e) = write_one(&c.path, c.after.as_bytes()) {
            let rollback_problems = restore(&done);
            let mut msg = format!("Couldn't write {}: {}. ", c.path.display(), e.message);
            if rollback_problems.is_empty() {
                msg.push_str("Every file that was already written has been put back as it was.");
            } else {
                msg.push_str(&format!(
                    "Some files could not be put back: {}",
                    rollback_problems.join("; ")
                ));
            }
            return Err(AppError::new(ErrorCode::Io, msg));
        }
        done.push(c);
    }
    for c in &done {
        state.record(&c.path, fingerprint(&c.new_block));
    }
    Ok(done.len())
}

fn write_one(path: &Path, bytes: &[u8]) -> Result<(), AppError> {
    cooltools_core::storage::write_atomic(path, bytes)
}

fn restore(done: &[&Change]) -> Vec<String> {
    let mut problems = Vec::new();
    for c in done.iter().rev() {
        let r = match &c.before {
            Some(b) => write_one(&c.path, b).err().map(|e| e.message),
            None => std::fs::remove_file(&c.path).err().map(|e| e.to_string()),
        };
        if let Some(p) = r {
            problems.push(format!("{} ({p})", c.path.display()));
        }
    }
    problems
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AgentLayer, Mode};

    fn setup() -> (tempfile::TempDir, Scope, Env) {
        let d = tempfile::tempdir().unwrap();
        let scope = Scope::Project(d.path().to_path_buf());
        let env = Env {
            home: d.path().join("home"),
            codex_home: None,
        };
        (d, scope, env)
    }

    #[test]
    fn create_then_unchanged_then_drift() {
        let (_d, scope, env) = setup();
        let mut state = SyncState::default();
        let set = InstructionSet {
            global: "Be brief.".into(),
            ..Default::default()
        };
        let p = plan(&set, &Agent::ALL, &scope, &env, &state).unwrap();
        assert!(p.iter().all(|c| c.state == State::Create));
        assert_eq!(apply(&p, false, &mut state).unwrap(), 3);

        let p = plan(&set, &Agent::ALL, &scope, &env, &state).unwrap();
        assert!(p.iter().all(|c| c.state == State::Unchanged));

        // Someone edits Claude's block by hand.
        let claude = target_path(Agent::Claude, &scope, &env);
        let t = std::fs::read_to_string(&claude)
            .unwrap()
            .replace("Be brief.", "Be chatty.");
        std::fs::write(&claude, t).unwrap();
        let p = plan(&set, &[Agent::Claude], &scope, &env, &state).unwrap();
        assert_eq!(p[0].state, State::DriftTargetOnly);
        assert!(apply(&p, false, &mut state).is_err());
        let set2 = InstructionSet {
            global: "Be precise.".into(),
            ..Default::default()
        };
        let p = plan(&set2, &[Agent::Claude], &scope, &env, &state).unwrap();
        assert_eq!(p[0].state, State::DriftBoth);
        assert_eq!(apply(&p, true, &mut state).unwrap(), 1);
    }

    #[test]
    fn selected_agents_only_and_hand_text_kept() {
        let (d, scope, env) = setup();
        std::fs::write(d.path().join("AGENTS.md"), "# Team rules\nUse tabs.\n").unwrap();
        let mut state = SyncState::default();
        let mut set = InstructionSet {
            global: "G".into(),
            ..Default::default()
        };
        set.codex = AgentLayer {
            mode: Mode::Append,
            text: "Codex extra".into(),
        };
        let p = plan(&set, &[Agent::Codex], &scope, &env, &state).unwrap();
        assert_eq!(p[0].state, State::UpdateSafe);
        apply(&p, false, &mut state).unwrap();
        let t = std::fs::read_to_string(d.path().join("AGENTS.md")).unwrap();
        assert!(t.starts_with("# Team rules\nUse tabs.\n"));
        assert!(t.contains("G\n\nCodex extra"));
        assert!(
            !target_path(Agent::Claude, &scope, &env).exists(),
            "unselected agents untouched"
        );
    }

    #[test]
    fn stale_plan_is_refused() {
        let (d, scope, env) = setup();
        let mut state = SyncState::default();
        let set = InstructionSet {
            global: "x".into(),
            ..Default::default()
        };
        let p = plan(&set, &[Agent::Claude], &scope, &env, &state).unwrap();
        std::fs::write(d.path().join("CLAUDE.md"), "written meanwhile").unwrap();
        let e = apply(&p, false, &mut state).unwrap_err();
        assert!(e.message.contains("changed after you reviewed"));
        assert_eq!(
            std::fs::read_to_string(d.path().join("CLAUDE.md")).unwrap(),
            "written meanwhile"
        );
    }

    #[cfg(unix)]
    #[test]
    fn failure_rolls_back_everything() {
        use std::os::unix::fs::PermissionsExt;
        let (d, scope, env) = setup();
        std::fs::write(d.path().join("CLAUDE.md"), "original claude\n").unwrap();
        // Make Antigravity's folder unwritable so its write fails.
        let agents_dir = d.path().join(".agents");
        std::fs::create_dir_all(&agents_dir).unwrap();
        std::fs::set_permissions(&agents_dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        if std::fs::write(agents_dir.join("probe"), "x").is_ok() {
            return; // running as root: permissions aren't enforced
        }
        let mut state = SyncState::default();
        let set = InstructionSet {
            global: "new".into(),
            ..Default::default()
        };
        let p = plan(&set, &Agent::ALL, &scope, &env, &state).unwrap();
        let e = apply(&p, false, &mut state).unwrap_err();
        assert!(e.message.contains("put back"));
        assert_eq!(
            std::fs::read_to_string(d.path().join("CLAUDE.md")).unwrap(),
            "original claude\n"
        );
        assert!(!d.path().join("AGENTS.md").exists());
        assert!(state.written.is_empty());
        std::fs::set_permissions(&agents_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn broken_markers_are_left_alone() {
        let (d, scope, env) = setup();
        std::fs::write(
            d.path().join("CLAUDE.md"),
            format!("{}\nno end\n", crate::block::BEGIN),
        )
        .unwrap();
        let mut state = SyncState::default();
        let set = InstructionSet {
            global: "x".into(),
            ..Default::default()
        };
        let p = plan(&set, &[Agent::Claude], &scope, &env, &state).unwrap();
        assert_eq!(p[0].state, State::Conflict);
        assert_eq!(apply(&p, true, &mut state).unwrap(), 0);
    }
}
