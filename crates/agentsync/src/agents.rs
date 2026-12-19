//! Where each agent keeps its instructions (checked against each vendor's
//! documentation on 2026-12-19):
//!
//! | Agent | User level | Project level |
//! |---|---|---|
//! | Claude Code | `~/.claude/CLAUDE.md` | `<project>/CLAUDE.md` |
//! | Codex | `$CODEX_HOME/AGENTS.md` (default `~/.codex`) | `<project>/AGENTS.md` |
//! | Antigravity | `~/.gemini/GEMINI.md` | `<project>/.agents/AGENTS.md` |
//!
//! Antigravity also reads `<project>/AGENTS.md`, which is Codex's file, so
//! its project file lives in `.agents/` to keep the two apart.

use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Agent {
    Claude,
    Codex,
    Antigravity,
}

impl Agent {
    pub const ALL: [Agent; 3] = [Agent::Claude, Agent::Codex, Agent::Antigravity];

    pub fn name(self) -> &'static str {
        match self {
            Agent::Claude => "Claude Code",
            Agent::Codex => "Codex",
            Agent::Antigravity => "Antigravity",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Agent::Claude => "claude",
            Agent::Codex => "codex",
            Agent::Antigravity => "antigravity",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    User,
    Project(PathBuf),
}

/// Folders that user-level paths depend on, so tests can use temp dirs.
#[derive(Debug, Clone)]
pub struct Env {
    pub home: PathBuf,
    pub codex_home: Option<PathBuf>,
}

impl Env {
    pub fn from_system() -> Option<Env> {
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })?;
        Some(Env {
            home: PathBuf::from(home),
            codex_home: std::env::var_os("CODEX_HOME")
                .map(PathBuf::from)
                .filter(|p| !p.as_os_str().is_empty()),
        })
    }
}

pub fn target_path(agent: Agent, scope: &Scope, env: &Env) -> PathBuf {
    match (scope, agent) {
        (Scope::User, Agent::Claude) => env.home.join(".claude").join("CLAUDE.md"),
        (Scope::User, Agent::Codex) => env
            .codex_home
            .clone()
            .unwrap_or_else(|| env.home.join(".codex"))
            .join("AGENTS.md"),
        (Scope::User, Agent::Antigravity) => env.home.join(".gemini").join("GEMINI.md"),
        (Scope::Project(root), Agent::Claude) => root.join("CLAUDE.md"),
        (Scope::Project(root), Agent::Codex) => root.join("AGENTS.md"),
        (Scope::Project(root), Agent::Antigravity) => root.join(".agents").join("AGENTS.md"),
    }
}

/// A file that, if present, takes priority over ours for that agent, so the
/// user should be told (for example Codex's `AGENTS.override.md`).
pub fn shadowing_file(agent: Agent, scope: &Scope, env: &Env) -> Option<PathBuf> {
    let target = target_path(agent, scope, env);
    let p = match agent {
        Agent::Codex => target.with_file_name("AGENTS.override.md"),
        _ => return None,
    };
    is_nonempty(&p).then_some(p)
}

fn is_nonempty(p: &Path) -> bool {
    std::fs::metadata(p)
        .map(|m| m.is_file() && m.len() > 0)
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_per_scope() {
        let env = Env {
            home: PathBuf::from("/h"),
            codex_home: None,
        };
        assert_eq!(
            target_path(Agent::Claude, &Scope::User, &env),
            PathBuf::from("/h/.claude/CLAUDE.md")
        );
        assert_eq!(
            target_path(Agent::Codex, &Scope::User, &env),
            PathBuf::from("/h/.codex/AGENTS.md")
        );
        assert_eq!(
            target_path(Agent::Antigravity, &Scope::User, &env),
            PathBuf::from("/h/.gemini/GEMINI.md")
        );
        let p = Scope::Project(PathBuf::from("/p"));
        assert_eq!(
            target_path(Agent::Codex, &p, &env),
            PathBuf::from("/p/AGENTS.md")
        );
        assert_eq!(
            target_path(Agent::Antigravity, &p, &env),
            PathBuf::from("/p/.agents/AGENTS.md")
        );
        let env = Env {
            home: PathBuf::from("/h"),
            codex_home: Some(PathBuf::from("/c")),
        };
        assert_eq!(
            target_path(Agent::Codex, &Scope::User, &env),
            PathBuf::from("/c/AGENTS.md")
        );
    }

    #[test]
    fn codex_override_is_reported() {
        let d = tempfile::tempdir().unwrap();
        let scope = Scope::Project(d.path().to_path_buf());
        let env = Env {
            home: d.path().to_path_buf(),
            codex_home: None,
        };
        assert!(shadowing_file(Agent::Codex, &scope, &env).is_none());
        std::fs::write(d.path().join("AGENTS.override.md"), "x").unwrap();
        assert!(shadowing_file(Agent::Codex, &scope, &env).is_some());
    }
}
