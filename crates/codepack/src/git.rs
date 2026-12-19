//! Read-only Git state for the manifest. Only `rev-parse`, `branch
//! --show-current` and `status --porcelain` run, with `GIT_OPTIONAL_LOCKS=0`
//! so `git status` doesn't refresh (write) the index of the scanned project.

use serde::Serialize;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct GitState {
    pub captured: bool,
    pub is_git_repo: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit_short: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub working_tree_clean: Option<bool>,
    pub modified: Vec<String>,
    pub added: Vec<String>,
    pub deleted: Vec<String>,
    pub untracked: Vec<String>,
    pub staged: Vec<String>,
}

fn run_git(args: &[&str], cwd: &Path) -> Option<String> {
    let mut cmd = Command::new("git");
    cmd.args(args)
        .current_dir(cwd)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().ok()?;
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let mut out = String::new();
                if let Some(mut s) = child.stdout.take() {
                    use std::io::Read;
                    let _ = s.read_to_string(&mut out);
                }
                return status
                    .success()
                    .then(|| out.trim_end_matches(['\n', '\r']).to_string());
            }
            Ok(None) if start.elapsed() > Duration::from_secs(5) => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(10)),
            Err(_) => return None,
        }
    }
}

/// Captures branch, commit and working-tree state. Never fails: anything
/// that can't be read is reported as not captured.
pub fn capture(root: &Path) -> GitState {
    if run_git(&["rev-parse", "--is-inside-work-tree"], root).as_deref() != Some("true") {
        return GitState::default();
    }
    let commit = run_git(&["rev-parse", "HEAD"], root);
    let branch = run_git(&["branch", "--show-current"], root).filter(|b| !b.is_empty());
    let status = run_git(&["status", "--porcelain=v1"], root);
    let (Some(commit), Some(status)) = (commit, status) else {
        return GitState {
            is_git_repo: true,
            ..GitState::default()
        };
    };
    let mut s = GitState {
        captured: true,
        is_git_repo: true,
        branch,
        commit_short: Some(commit.chars().take(7).collect()),
        commit: Some(commit),
        working_tree_clean: Some(status.is_empty()),
        ..GitState::default()
    };
    for line in status.lines() {
        let b = line.as_bytes();
        if b.len() < 4 {
            continue;
        }
        let (x, y, path) = (b[0], b[1], line[3..].to_string());
        if x == b'?' && y == b'?' {
            s.untracked.push(path);
            continue;
        }
        if x != b' ' && x != b'?' {
            s.staged.push(path.clone());
        }
        match y {
            b'M' => s.modified.push(path),
            b'D' => s.deleted.push(path),
            _ if x == b'A' => s.added.push(path),
            _ => {}
        }
    }
    for v in [
        &mut s.modified,
        &mut s.added,
        &mut s.deleted,
        &mut s.untracked,
        &mut s.staged,
    ] {
        v.sort();
        v.dedup();
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_repo_is_not_captured() {
        let d = tempfile::tempdir().unwrap();
        let s = capture(d.path());
        assert!(!s.captured);
    }

    #[test]
    fn repo_state_is_read_without_writing() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        let git = |args: &[&str]| {
            Command::new("git")
                .args(args)
                .current_dir(p)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
        };
        if git(&["init", "-q", "-b", "main"])
            .map(|s| !s.success())
            .unwrap_or(true)
        {
            return; // git not installed on this machine
        }
        std::fs::write(p.join("a.txt"), "1").unwrap();
        let _ = git(&[
            "-c",
            "user.email=t@example.com",
            "-c",
            "user.name=t",
            "add",
            "a.txt",
        ]);
        let _ = git(&[
            "-c",
            "user.email=t@example.com",
            "-c",
            "user.name=t",
            "commit",
            "-q",
            "-m",
            "init",
        ]);
        std::fs::write(p.join("a.txt"), "2").unwrap();
        std::fs::write(p.join("new.txt"), "n").unwrap();
        let index_before = std::fs::read(p.join(".git/index")).unwrap();
        let s = capture(p);
        assert!(s.captured);
        assert_eq!(s.branch.as_deref(), Some("main"));
        assert_eq!(s.working_tree_clean, Some(false));
        assert_eq!(s.modified, ["a.txt"]);
        assert_eq!(s.untracked, ["new.txt"]);
        assert_eq!(std::fs::read(p.join(".git/index")).unwrap(), index_before);
    }
}
