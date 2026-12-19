//! The `git` command line with fixed arguments, no prompts and timeouts.
//! Git Credential Manager handles sign-in; the app never stores credentials.

use cooltools_core::process::{self, Spec};
use cooltools_core::{AppError, ErrorCode};
use std::path::Path;
use std::time::Duration;

pub struct GitOutput {
    pub ok: bool,
    pub stdout: String,
    pub tail: Vec<String>,
    pub timed_out: bool,
}

pub fn run(root: &Path, args: &[&str], timeout_s: u64) -> Result<GitOutput, AppError> {
    let mut spec = Spec::new("git", args, root, Duration::from_secs(timeout_s));
    spec.env = &[("GIT_TERMINAL_PROMPT", "0"), ("GIT_OPTIONAL_LOCKS", "0")];
    let o = process::run(&spec).map_err(|e| {
        if e.code == ErrorCode::NotFound {
            AppError::new(
                ErrorCode::NotFound,
                "Git isn't installed or isn't on PATH. Install Git for Windows and try again.",
            )
        } else {
            e
        }
    })?;
    Ok(GitOutput {
        ok: o.success(),
        stdout: o.stdout.trim_end_matches(['\n', '\r']).to_string(),
        tail: o.tail,
        timed_out: o.timed_out,
    })
}

/// Like [`run`] but returns stdout, or `None` on failure.
pub fn query(root: &Path, args: &[&str]) -> Option<String> {
    run(root, args, 15).ok().filter(|o| o.ok).map(|o| o.stdout)
}

/// The last meaningful error line, for messages.
pub fn error_line(tail: &[String]) -> String {
    tail.iter()
        .rev()
        .find(|l| l.starts_with("fatal:") || l.starts_with("error:"))
        .or_else(|| tail.iter().rev().find(|l| !l.trim().is_empty()))
        .map(|l| l.chars().take(300).collect())
        .unwrap_or_default()
}

/// True when a failure looks like a sign-in problem.
pub fn is_auth_error(tail: &[String]) -> bool {
    tail.iter().any(|l| {
        let l = l.to_lowercase();
        l.contains("authentication failed")
            || l.contains("could not read username")
            || l.contains("permission denied (publickey)")
            || l.contains("terminal prompts disabled")
            || l.contains("403")
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Dirty,
    RemoteUnavailable,
    UpToDate,
    Behind,
    Ahead,
    Diverged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    pub branch: Option<String>,
    pub head: String,
    pub remote_head: Option<String>,
    pub ahead: u32,
    pub behind: u32,
    pub changed_files: usize,
    pub class: Class,
}

/// Reads the repository state without changing anything.
pub fn status(root: &Path, remote: &str, branch: Option<&str>) -> Result<Status, AppError> {
    let head = query(root, &["rev-parse", "HEAD"])
        .ok_or_else(|| AppError::invalid("This folder isn't a Git repository with any commits."))?;
    let current = query(root, &["branch", "--show-current"]).filter(|b| !b.is_empty());
    let branch = branch.map(str::to_string).or(current.clone());
    let remote_head = branch
        .as_ref()
        .and_then(|b| {
            query(
                root,
                &[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("refs/remotes/{remote}/{b}"),
                ],
            )
        })
        .filter(|s| !s.is_empty());
    let porcelain = query(root, &["status", "--porcelain=v1"]).unwrap_or_default();
    let changed_files = porcelain.lines().filter(|l| !l.is_empty()).count();
    let (ahead, behind) = match &remote_head {
        Some(rh) => query(
            root,
            &[
                "rev-list",
                "--left-right",
                "--count",
                &format!("{head}...{rh}"),
            ],
        )
        .and_then(|s| {
            let mut it = s.split_whitespace().map(|n| n.parse::<u32>().unwrap_or(0));
            Some((it.next()?, it.next()?))
        })
        .unwrap_or((0, 0)),
        None => (0, 0),
    };
    let class = if changed_files > 0 {
        Class::Dirty
    } else if remote_head.is_none() {
        Class::RemoteUnavailable
    } else if ahead == 0 && behind == 0 {
        Class::UpToDate
    } else if ahead == 0 {
        Class::Behind
    } else if behind == 0 {
        Class::Ahead
    } else {
        Class::Diverged
    };
    Ok(Status {
        branch: current,
        head,
        remote_head,
        ahead,
        behind,
        changed_files,
        class,
    })
}

pub fn remotes(root: &Path) -> Vec<String> {
    query(root, &["remote"])
        .map(|s| s.lines().map(str::to_string).collect())
        .unwrap_or_default()
}

pub fn remote_url(root: &Path, remote: &str) -> Option<String> {
    query(root, &["remote", "get-url", remote])
}

/// Accepts `https://…`, `ssh://…` and `user@host:path` clone URLs only.
pub fn validate_clone_url(url: &str) -> Result<(), AppError> {
    let u = url.trim();
    let ok = (u.starts_with("https://") && u.len() > 8)
        || (u.starts_with("ssh://") && u.len() > 6)
        || (!u.contains("://")
            && u.split_once('@')
                .is_some_and(|(user, rest)| !user.is_empty() && rest.contains(':')));
    let bad_chars = u.chars().any(|c| c.is_whitespace() || c.is_control()) || u.starts_with('-');
    if ok && !bad_chars {
        Ok(())
    } else {
        Err(AppError::invalid(
            "Use an https:// or SSH link to the repository (for example https://github.com/owner/repo.git).",
        ))
    }
}

/// The folder name git would use for a clone URL.
pub fn clone_dir_name(url: &str) -> String {
    let last = url
        .trim()
        .trim_end_matches('/')
        .rsplit(['/', ':'])
        .next()
        .unwrap_or("repo");
    let name = last.strip_suffix(".git").unwrap_or(last);
    let clean: String = name
        .chars()
        .filter(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
        .collect();
    if clean.is_empty() || clean.starts_with('.') {
        "repo".into()
    } else {
        clean
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clone_urls() {
        for ok in [
            "https://github.com/a/b.git",
            "ssh://git@host/a/b",
            "git@github.com:a/b.git",
        ] {
            assert!(validate_clone_url(ok).is_ok(), "{ok}");
        }
        for bad in [
            "file:///etc",
            "http://x/y",
            "-uhoh",
            "https://a b",
            "git@host",
            "ext::sh -c x",
        ] {
            assert!(validate_clone_url(bad).is_err(), "{bad}");
        }
        assert_eq!(
            clone_dir_name("https://github.com/a/my-repo.git"),
            "my-repo"
        );
        assert_eq!(clone_dir_name("git@github.com:a/b"), "b");
    }

    #[test]
    fn error_lines() {
        let tail = vec![
            "remote: hi".to_string(),
            "fatal: Authentication failed for 'x'".to_string(),
        ];
        assert!(error_line(&tail).starts_with("fatal:"));
        assert!(is_auth_error(&tail));
    }
}
