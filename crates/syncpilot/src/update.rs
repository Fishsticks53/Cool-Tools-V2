//! The update algorithm (FR-SP-004/005/006/008): fetch, then fast-forward
//! only, then the repository's commands in order. It never stashes, resets,
//! rebases or forces; anything that would need that is skipped with a
//! plain-language reason and the action that fixes it.

use crate::git::{self, Class};
use crate::model::{Command, Fix, Repo, Run, RunStatus, Step, StepStatus, TAIL_LINES};
use cooltools_core::process::{self, Spec};
use cooltools_core::{AppError, ErrorCode, paths};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const FETCH_TIMEOUT_S: u64 = 120;
const MERGE_TIMEOUT_S: u64 = 120;
const CLONE_TIMEOUT_S: u64 = 600;

static LOCKS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Held while a repository is updating; a second update of the same
/// repository is refused until it drops (FR-SP-006).
pub struct Lock {
    id: String,
}

impl Lock {
    pub fn acquire(id: &str) -> Result<Lock, AppError> {
        let mut held = LOCKS.lock().unwrap_or_else(|e| e.into_inner());
        if held.iter().any(|h| h == id) {
            return Err(AppError::new(
                ErrorCode::Busy,
                "This repository is already updating.",
            ));
        }
        held.push(id.to_string());
        Ok(Lock { id: id.to_string() })
    }

    pub fn is_held(id: &str) -> bool {
        LOCKS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|h| h == id)
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let mut held = LOCKS.lock().unwrap_or_else(|e| e.into_inner());
        held.retain(|h| h != &self.id);
    }
}

pub fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

struct Builder {
    run: Run,
}

impl Builder {
    fn new(trigger: &str) -> Self {
        let now = unix_now();
        Self {
            run: Run {
                trigger: trigger.into(),
                status: RunStatus::UpToDate,
                message: String::new(),
                fix: Fix::None,
                started: now,
                finished: now,
                before: None,
                after: None,
                commits: vec![],
                steps: vec![],
            },
        }
    }

    fn step(&mut self, name: &str, status: StepStatus, started: Instant, output: Vec<String>) {
        let seconds = (started.elapsed().as_secs_f64() * 10.0).round() / 10.0;
        self.run.steps.push(Step {
            name: name.into(),
            status,
            seconds,
            output,
        });
    }

    fn finish(mut self, status: RunStatus, message: impl Into<String>, fix: Fix) -> Run {
        self.run.status = status;
        self.run.message = message.into();
        self.run.fix = fix;
        self.run.finished = unix_now();
        self.run
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Updates one repository. Returns `Err` only when it is already updating;
/// every other outcome is a recorded [`Run`].
pub fn update(repo: &Repo, trigger: &str) -> Result<Run, AppError> {
    let _lock = Lock::acquire(&repo.id)?;
    Ok(update_locked(repo, trigger))
}

fn update_locked(repo: &Repo, trigger: &str) -> Run {
    let mut b = Builder::new(trigger);
    let root = PathBuf::from(&repo.root);
    if !root.join(".git").exists() {
        return b.finish(
            RunStatus::Failed,
            "The folder is missing or is no longer a Git repository.",
            Fix::OpenFolder,
        );
    }
    let Some(head) = git::query(&root, &["rev-parse", "HEAD"]) else {
        return b.finish(
            RunStatus::Failed,
            "Git couldn't read this repository. It may have no commits yet.",
            Fix::OpenTerminal,
        );
    };
    b.run.before = Some(head.clone());

    let current = git::query(&root, &["branch", "--show-current"]).filter(|s| !s.is_empty());
    let Some(current) = current else {
        return b.finish(
            RunStatus::Skipped,
            "Skipped: no branch is checked out (detached HEAD). Check out a branch, then update.",
            Fix::OpenTerminal,
        );
    };
    let branch = repo.branch.clone().unwrap_or_else(|| current.clone());
    if branch != current {
        return b.finish(RunStatus::Skipped, format!("Skipped: {current} is checked out, but SyncPilot follows {branch}. Switch back to {branch} to update."), Fix::OpenTerminal);
    }

    // Fetch.
    let t = Instant::now();
    match git::run(
        &root,
        &["fetch", "--prune", "--", &repo.remote],
        FETCH_TIMEOUT_S,
    ) {
        Err(e) => {
            b.step("Fetch", StepStatus::Failed, t, vec![e.message.clone()]);
            return b.finish(RunStatus::Failed, e.message, Fix::Retry);
        }
        Ok(o) if o.timed_out => {
            b.step("Fetch", StepStatus::TimedOut, t, o.tail);
            return b.finish(
                RunStatus::Failed,
                "Fetching took longer than 2 minutes. Check your connection and try again.",
                Fix::Retry,
            );
        }
        Ok(o) if !o.ok => {
            let auth = git::is_auth_error(&o.tail);
            let line = git::error_line(&o.tail);
            b.step("Fetch", StepStatus::Failed, t, o.tail);
            return if auth {
                b.finish(RunStatus::Failed, format!("Git couldn't sign in to {}. Open a terminal here and run git fetch once to sign in, then update again.", repo.remote), Fix::SignIn)
            } else {
                b.finish(
                    RunStatus::Failed,
                    format!("Couldn't fetch from {}: {line}", repo.remote),
                    Fix::Retry,
                )
            };
        }
        Ok(o) => b.step("Fetch", StepStatus::Ok, t, o.tail),
    }

    let status = match git::status(&root, &repo.remote, Some(&branch)) {
        Ok(s) => s,
        Err(e) => return b.finish(RunStatus::Failed, e.message, Fix::OpenTerminal),
    };
    match status.class {
        Class::Dirty => {
            return b.finish(
                RunStatus::Skipped,
                format!(
                    "Skipped: {} uncommitted. Commit or stash them yourself, then update.",
                    plural(status.changed_files, "file is", "files are")
                ),
                Fix::OpenFolder,
            );
        }
        Class::RemoteUnavailable => {
            return b.finish(
                RunStatus::Skipped,
                format!("Skipped: {} has no branch named {branch}.", repo.remote),
                Fix::OpenTerminal,
            );
        }
        Class::Ahead => {
            return b.finish(
                RunStatus::Skipped,
                format!(
                    "Skipped: you have {} that aren't pushed yet.",
                    plural(status.ahead as usize, "local commit", "local commits")
                ),
                Fix::OpenTerminal,
            );
        }
        Class::Diverged => {
            return b.finish(
                RunStatus::Skipped,
                format!(
                    "Skipped: your branch and {}/{branch} have both changed ({} here, {} there). Merge or rebase it yourself.",
                    repo.remote,
                    plural(status.ahead as usize, "commit", "commits"),
                    plural(status.behind as usize, "commit", "commits")
                ),
                Fix::OpenTerminal,
            );
        }
        Class::UpToDate => {
            b.run.after = Some(head);
            return b.finish(RunStatus::UpToDate, "Already up to date.", Fix::None);
        }
        Class::Behind => {}
    }
    let Some(remote_head) = status.remote_head else {
        return b.finish(
            RunStatus::Failed,
            "Couldn't read the remote branch.",
            Fix::Retry,
        );
    };

    b.run.commits = git::query(
        &root,
        &[
            "log",
            "--format=%s",
            "-n",
            "20",
            &format!("{head}..{remote_head}"),
        ],
    )
    .map(|s| s.lines().map(str::to_string).collect())
    .unwrap_or_default();

    // Fast-forward only.
    let t = Instant::now();
    match git::run(
        &root,
        &["merge", "--ff-only", &remote_head],
        MERGE_TIMEOUT_S,
    ) {
        Ok(o) if o.ok => b.step("Fast-forward", StepStatus::Ok, t, o.tail),
        Ok(o) => {
            let line = git::error_line(&o.tail);
            let st = if o.timed_out {
                StepStatus::TimedOut
            } else {
                StepStatus::Failed
            };
            b.step("Fast-forward", st, t, o.tail);
            return b.finish(
                RunStatus::Failed,
                format!("Couldn't fast-forward: {line}"),
                Fix::OpenTerminal,
            );
        }
        Err(e) => {
            b.step(
                "Fast-forward",
                StepStatus::Failed,
                t,
                vec![e.message.clone()],
            );
            return b.finish(RunStatus::Failed, e.message, Fix::OpenTerminal);
        }
    }
    b.run.after = git::query(&root, &["rev-parse", "HEAD"]);
    let pulled = format!(
        "Pulled {}",
        plural(status.behind as usize, "commit", "commits")
    );

    // Commands, in order; stop at the first failure.
    let mut failed: Option<String> = None;
    for c in repo.commands.iter().filter(|c| c.enabled) {
        if failed.is_some() {
            b.run.steps.push(Step {
                name: c.label.clone(),
                status: StepStatus::Skipped,
                seconds: 0.0,
                output: vec![],
            });
            continue;
        }
        let t = Instant::now();
        let (st, out) = run_command(&root, c);
        if st != StepStatus::Ok {
            failed = Some(if st == StepStatus::TimedOut {
                format!(
                    "{pulled}, but \u{201c}{}\u{201d} took longer than {} and was stopped.",
                    c.label,
                    duration_words(c.timeout_s)
                )
            } else {
                format!(
                    "{pulled}, but \u{201c}{}\u{201d} failed. The rest were skipped.",
                    c.label
                )
            });
        }
        b.step(&c.label, st, t, out);
    }
    match failed {
        Some(msg) => b.finish(RunStatus::Failed, msg, Fix::OpenTerminal),
        None => b.finish(RunStatus::Updated, format!("{pulled}."), Fix::None),
    }
}

fn duration_words(s: u64) -> String {
    if s >= 60 && s.is_multiple_of(60) {
        plural((s / 60) as usize, "minute", "minutes")
    } else {
        plural(s as usize, "second", "seconds")
    }
}

/// Inherited variables a command still gets in its clean environment:
/// what a shell needs to find programs, plus the approved location
/// variables (FR-SP-011).
#[cfg(windows)]
const KEEP: &[&str] = &[
    "PATH",
    "PATHEXT",
    "SYSTEMROOT",
    "SYSTEMDRIVE",
    "WINDIR",
    "COMSPEC",
    "TEMP",
    "TMP",
    "USERPROFILE",
    "USERNAME",
    "HOMEDRIVE",
    "HOMEPATH",
    "PROGRAMFILES",
    "PROGRAMFILES(X86)",
    "COMMONPROGRAMFILES",
    "NUMBER_OF_PROCESSORS",
    "PROCESSOR_ARCHITECTURE",
    "OS",
    "APPDATA",
    "LOCALAPPDATA",
    "PROGRAMDATA",
];
#[cfg(not(windows))]
const KEEP: &[&str] = &["PATH", "HOME", "USER", "LANG", "TMPDIR", "SHELL"];

fn kept_env() -> Vec<String> {
    let mut keep: Vec<String> = KEEP.iter().map(|s| s.to_string()).collect();
    keep.extend(
        std::env::vars_os()
            .filter_map(|(k, _)| k.into_string().ok())
            .filter(|k| k.to_ascii_uppercase().starts_with("DOCKER_")),
    );
    keep
}

/// Runs one command line. The line is never parsed by the app; it goes to
/// the shell as one argument (FR-SP-011).
pub fn run_command(root: &Path, c: &Command) -> (StepStatus, Vec<String>) {
    let cwd = match paths::contained_join(root, Path::new(&c.cwd)) {
        Ok(p) if p.is_dir() => p,
        Ok(p) => {
            return (
                StepStatus::Failed,
                vec![format!("The folder {} doesn't exist.", p.display())],
            );
        }
        Err(e) => return (StepStatus::Failed, vec![e.message]),
    };
    let keep_owned = kept_env();
    let keep: Vec<&str> = keep_owned.iter().map(String::as_str).collect();
    #[cfg(windows)]
    let (program, args, raw) = ("cmd", &["/d", "/s", "/c"][..], format!("\"{}\"", c.line));
    #[cfg(not(windows))]
    let (program, args, raw) = ("sh", &["-c"][..], c.line.clone());
    let mut spec = Spec::new(program, args, &cwd, Duration::from_secs(c.timeout_s.max(1)));
    spec.raw_arg = Some(&raw);
    spec.clean_env_keep = Some(&keep);
    spec.tail_lines = TAIL_LINES;
    spec.max_stdout = 64 * 1024;
    match process::run(&spec) {
        Ok(o) if o.timed_out => (StepStatus::TimedOut, o.tail),
        Ok(o) if o.success() => (StepStatus::Ok, o.tail),
        Ok(o) => {
            let mut tail = o.tail;
            if let Some(code) = o.code {
                tail.push(format!("(exit code {code})"));
            }
            (StepStatus::Failed, tail)
        }
        Err(e) => (StepStatus::Failed, vec![e.message]),
    }
}

/// Clones `url` into a new folder under `parent` (FR-SP-003) and returns it.
pub fn clone(url: &str, parent: &Path) -> Result<PathBuf, AppError> {
    git::validate_clone_url(url)?;
    if !parent.is_dir() {
        return Err(AppError::new(
            ErrorCode::NotFound,
            "Choose an existing folder to clone into.",
        ));
    }
    let target = parent.join(git::clone_dir_name(url));
    if target.exists() {
        return Err(AppError::invalid(format!(
            "{} already exists. Choose another folder or add the existing one instead.",
            target.display()
        )));
    }
    let target_s = target.display().to_string();
    let o = git::run(
        parent,
        &[
            "-c",
            "protocol.ext.allow=never",
            "-c",
            "protocol.file.allow=never",
            "clone",
            "--",
            url.trim(),
            &target_s,
        ],
        CLONE_TIMEOUT_S,
    )?;
    if o.ok {
        return Ok(target);
    }
    // Git removes a failed clone's folder itself; leave anything else alone.
    if o.timed_out {
        Err(AppError::new(
            ErrorCode::Io,
            "Cloning took longer than 10 minutes and was stopped.",
        ))
    } else if git::is_auth_error(&o.tail) {
        Err(AppError::new(
            ErrorCode::PermissionDenied,
            "Git couldn't sign in. Check that you have access to the repository; Git Credential Manager will ask you to sign in when you clone from a terminal once.",
        ))
    } else {
        Err(AppError::new(
            ErrorCode::Io,
            format!("Couldn't clone: {}", git::error_line(&o.tail)),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Schedule;
    use std::process::Command as Proc;

    fn g(dir: &Path, args: &[&str]) {
        let st = Proc::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "init.defaultBranch=main",
                "-c",
                "protocol.file.allow=always",
            ])
            .args(args)
            .current_dir(dir)
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .unwrap();
        assert!(
            st.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&st.stderr)
        );
    }

    fn commit(dir: &Path, file: &str, text: &str) {
        std::fs::write(dir.join(file), text).unwrap();
        g(dir, &["add", "."]);
        g(dir, &["commit", "-q", "-m", &format!("edit {file}")]);
    }

    /// A bare remote, an upstream working copy and a local clone.
    fn setup() -> (tempfile::TempDir, PathBuf, PathBuf) {
        let t = tempfile::tempdir().unwrap();
        let bare = t.path().join("remote.git");
        let up = t.path().join("up");
        let local = t.path().join("local");
        std::fs::create_dir_all(&bare).unwrap();
        g(&bare, &["init", "-q", "--bare", "-b", "main"]);
        std::fs::create_dir_all(&up).unwrap();
        g(&up, &["init", "-q", "-b", "main"]);
        commit(&up, "a.txt", "1");
        g(&up, &["remote", "add", "origin", bare.to_str().unwrap()]);
        g(&up, &["push", "-q", "origin", "main"]);
        g(
            t.path(),
            &[
                "clone",
                "-q",
                bare.to_str().unwrap(),
                local.to_str().unwrap(),
            ],
        );
        (t, up, local)
    }

    fn repo(local: &Path, commands: Vec<Command>) -> Repo {
        Repo {
            id: local.display().to_string(),
            name: "local".into(),
            root: local.display().to_string(),
            remote: "origin".into(),
            branch: Some("main".into()),
            commands,
            schedule: Schedule::Off,
            enabled: true,
            schedule_since: None,
            last_scheduled: None,
            runs: vec![],
        }
    }

    fn cmd(label: &str, line: &str) -> Command {
        Command {
            label: label.into(),
            line: line.into(),
            cwd: ".".into(),
            enabled: true,
            timeout_s: 30,
        }
    }

    #[test]
    fn up_to_date_then_fast_forward_and_commands() {
        let (_t, up, local) = setup();
        let r = repo(
            &local,
            vec![
                cmd("Say hi", "echo hi > out.txt"),
                cmd("Fail", "exit 3"),
                cmd("Never", "echo no > never.txt"),
            ],
        );
        let run = update(&r, "manual").unwrap();
        assert_eq!(run.status, RunStatus::UpToDate, "{}", run.message);
        assert!(run.steps.iter().all(|s| s.name == "Fetch"));

        commit(&up, "a.txt", "2");
        commit(&up, "b.txt", "x");
        g(&up, &["push", "-q", "origin", "main"]);
        let run = update(&r, "manual").unwrap();
        assert_eq!(run.status, RunStatus::Failed, "{}", run.message);
        assert!(
            run.message.starts_with("Pulled 2 commits, but"),
            "{}",
            run.message
        );
        assert_eq!(run.commits, vec!["edit b.txt", "edit a.txt"]);
        assert_eq!(std::fs::read_to_string(local.join("a.txt")).unwrap(), "2");
        let names: Vec<_> = run
            .steps
            .iter()
            .map(|s| (s.name.as_str(), s.status))
            .collect();
        assert_eq!(
            names,
            vec![
                ("Fetch", StepStatus::Ok),
                ("Fast-forward", StepStatus::Ok),
                ("Say hi", StepStatus::Ok),
                ("Fail", StepStatus::Failed),
                ("Never", StepStatus::Skipped)
            ]
        );
        assert!(
            run.steps[3]
                .output
                .iter()
                .any(|l| l.contains("exit code 3"))
        );
        assert!(local.join("out.txt").exists());
        assert!(!local.join("never.txt").exists());
        assert_ne!(run.before, run.after);
    }

    #[test]
    fn dirty_ahead_wrong_branch_and_detached_are_skipped() {
        let (_t, up, local) = setup();
        commit(&up, "a.txt", "2");
        g(&up, &["push", "-q", "origin", "main"]);

        std::fs::write(local.join("a.txt"), "local edit").unwrap();
        let run = update(&repo(&local, vec![]), "manual").unwrap();
        assert_eq!(
            (run.status, run.fix),
            (RunStatus::Skipped, Fix::OpenFolder),
            "{}",
            run.message
        );
        assert_eq!(
            std::fs::read_to_string(local.join("a.txt")).unwrap(),
            "local edit"
        );
        g(&local, &["checkout", "-q", "--", "a.txt"]);

        commit(&local, "mine.txt", "m");
        let run = update(&repo(&local, vec![]), "manual").unwrap();
        assert_eq!(run.status, RunStatus::Skipped);
        assert!(run.message.contains("both changed"), "{}", run.message);

        g(&local, &["checkout", "-q", "-b", "other"]);
        let run = update(&repo(&local, vec![]), "manual").unwrap();
        assert!(
            run.message.contains("Switch back to main"),
            "{}",
            run.message
        );

        g(&local, &["checkout", "-q", "--detach"]);
        let run = update(&repo(&local, vec![]), "manual").unwrap();
        assert!(run.message.contains("detached"), "{}", run.message);
    }

    #[test]
    fn lock_refuses_a_second_update() {
        let l = Lock::acquire("same").unwrap();
        assert!(Lock::is_held("same"));
        assert_eq!(
            Lock::acquire("same").err().map(|e| e.code),
            Some(ErrorCode::Busy)
        );
        drop(l);
        assert!(Lock::acquire("same").is_ok());
    }

    #[test]
    fn command_folder_must_stay_inside_the_repository() {
        let t = tempfile::tempdir().unwrap();
        let mut c = cmd("Escape", "echo hi");
        c.cwd = "../..".into();
        assert_eq!(run_command(t.path(), &c).0, StepStatus::Failed);
    }

    #[test]
    fn clean_environment_drops_other_variables() {
        let t = tempfile::tempdir().unwrap();
        // Cargo sets CARGO_PKG_NAME for the test process; commands don't inherit it.
        let line = if cfg!(windows) { "set" } else { "env" };
        let (st, out) = run_command(t.path(), &cmd("Env", line));
        assert_eq!(st, StepStatus::Ok);
        assert!(
            !out.iter().any(|l| l.starts_with("CARGO_PKG_NAME=")),
            "{out:?}"
        );
    }

    #[test]
    fn clone_validates_and_refuses_existing_folders() {
        let (t, _up, _local) = setup();
        assert!(clone("file:///etc", t.path()).is_err());
        // An existing folder name is refused before git runs.
        std::fs::create_dir_all(t.path().join("repo")).unwrap();
        assert!(
            clone("https://example.invalid/owner/repo.git", t.path())
                .unwrap_err()
                .message
                .contains("already exists")
        );
    }
}
