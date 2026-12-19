//! Bounded child processes (FR-PP-009): fixed argument vectors, a timeout
//! that kills the whole process tree, no console window on Windows, and a
//! capped tail of the output.

use crate::error::{AppError, ErrorCode};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Output {
    /// `None` when the process was killed (timeout) or had no exit code.
    pub code: Option<i32>,
    pub timed_out: bool,
    /// The full standard output (up to `max_stdout` bytes).
    pub stdout: String,
    /// The last lines of standard output and error, interleaved.
    pub tail: Vec<String>,
}

impl Output {
    pub fn success(&self) -> bool {
        !self.timed_out && self.code == Some(0)
    }
}

pub struct Spec<'a> {
    pub program: &'a str,
    pub args: &'a [&'a str],
    pub cwd: &'a Path,
    /// Extra environment variables.
    pub env: &'a [(&'a str, &'a str)],
    /// Start from an empty environment, keeping only these inherited names.
    pub clean_env_keep: Option<&'a [&'a str]>,
    pub timeout: Duration,
    pub tail_lines: usize,
    pub max_stdout: usize,
    /// A final argument passed verbatim on Windows (no quoting added), as
    /// `cmd /s /c` expects; an ordinary argument elsewhere.
    pub raw_arg: Option<&'a str>,
}

impl<'a> Spec<'a> {
    pub fn new(program: &'a str, args: &'a [&'a str], cwd: &'a Path, timeout: Duration) -> Self {
        Self {
            program,
            args,
            cwd,
            env: &[],
            clean_env_keep: None,
            timeout,
            tail_lines: 40,
            max_stdout: 1_000_000,
            raw_arg: None,
        }
    }
}

fn push_tail(tail: &Mutex<VecDeque<String>>, line: String, cap: usize) {
    if let Ok(mut t) = tail.lock() {
        if t.len() == cap {
            t.pop_front();
        }
        t.push_back(line);
    }
}

/// Kills the process and everything it started.
fn kill_tree(child: &mut std::process::Child) {
    #[cfg(windows)]
    {
        let mut c = Command::new("taskkill");
        c.args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        hide_window(&mut c);
        let _ = c.status();
    }
    #[cfg(unix)]
    {
        // The child leads its own process group (see `run`), so -pid reaches all of it.
        let _ = Command::new("kill")
            .args(["-KILL", "--", &format!("-{}", child.id())])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(windows)]
pub fn hide_window(c: &mut Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    c.creation_flags(CREATE_NO_WINDOW);
}

#[cfg(not(windows))]
pub fn hide_window(_c: &mut Command) {}

/// Runs a process to completion or timeout.
pub fn run(spec: &Spec) -> Result<Output, AppError> {
    let mut cmd = Command::new(spec.program);
    cmd.args(spec.args)
        .current_dir(spec.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(raw) = spec.raw_arg {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.raw_arg(raw);
        }
        #[cfg(not(windows))]
        cmd.arg(raw);
    }
    if let Some(keep) = spec.clean_env_keep {
        cmd.env_clear();
        for k in keep {
            if let Some(v) = std::env::var_os(k) {
                cmd.env(k, v);
            }
        }
    }
    for (k, v) in spec.env {
        cmd.env(k, v);
    }
    hide_window(&mut cmd);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn().map_err(|e| {
        let code = if e.kind() == std::io::ErrorKind::NotFound {
            ErrorCode::NotFound
        } else {
            ErrorCode::Io
        };
        AppError::new(code, format!("Couldn't start {}: {e}", spec.program))
    })?;

    let tail = Arc::new(Mutex::new(VecDeque::with_capacity(spec.tail_lines)));
    let cap = spec.tail_lines.max(1);
    let max_out = spec.max_stdout;
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let t1 = tail.clone();
    let out_thread = std::thread::spawn(move || {
        let mut all = String::new();
        if let Some(p) = stdout_pipe {
            let mut r = BufReader::new(p);
            let mut buf = Vec::new();
            while r
                .read_until(b'\n', &mut buf)
                .map(|n| n > 0)
                .unwrap_or(false)
            {
                let line = String::from_utf8_lossy(&buf).into_owned();
                if all.len() < max_out {
                    all.push_str(&line);
                }
                push_tail(&t1, line.trim_end_matches(['\n', '\r']).to_string(), cap);
                buf.clear();
            }
        }
        all
    });
    let t2 = tail.clone();
    let err_thread = std::thread::spawn(move || {
        if let Some(p) = stderr_pipe {
            let mut r = BufReader::new(p);
            let mut buf = Vec::new();
            while r
                .read_until(b'\n', &mut buf)
                .map(|n| n > 0)
                .unwrap_or(false)
            {
                push_tail(
                    &t2,
                    String::from_utf8_lossy(&buf)
                        .trim_end_matches(['\n', '\r'])
                        .to_string(),
                    cap,
                );
                buf.clear();
            }
            let mut rest = Vec::new();
            let _ = r.read_to_end(&mut rest);
        }
    });

    let start = Instant::now();
    let (code, timed_out) = loop {
        match child.try_wait() {
            Ok(Some(status)) => break (status.code(), false),
            Ok(None) if start.elapsed() >= spec.timeout => {
                kill_tree(&mut child);
                break (None, true);
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => {
                return Err(AppError::new(
                    ErrorCode::Io,
                    format!("Lost track of {}: {e}", spec.program),
                ));
            }
        }
    };
    let stdout = out_thread.join().unwrap_or_default();
    let _ = err_thread.join();
    let tail = tail
        .lock()
        .map(|t| t.iter().cloned().collect())
        .unwrap_or_default();
    Ok(Output {
        code,
        timed_out,
        stdout,
        tail,
    })
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn captures_output_and_exit_code() {
        let d = std::env::temp_dir();
        let o = run(&Spec::new(
            "sh",
            &["-c", "echo one; echo two 1>&2; exit 3"],
            &d,
            Duration::from_secs(5),
        ))
        .unwrap();
        assert_eq!(o.code, Some(3));
        assert!(!o.success());
        assert_eq!(o.stdout, "one\n");
        assert!(o.tail.contains(&"two".to_string()));
    }

    #[test]
    fn timeout_kills_grandchildren() {
        let d = tempfile::tempdir().unwrap();
        let marker = d.path().join("marker");
        let script = format!("(sleep 2; touch {}) & sleep 30", marker.display());
        let o = run(&Spec::new(
            "sh",
            &["-c", &script],
            d.path(),
            Duration::from_millis(300),
        ))
        .unwrap();
        assert!(o.timed_out);
        std::thread::sleep(Duration::from_millis(2500));
        assert!(
            !marker.exists(),
            "the background grandchild should have been killed"
        );
    }

    #[test]
    fn tail_is_capped() {
        let d = std::env::temp_dir();
        let mut s = Spec::new(
            "sh",
            &["-c", "for i in $(seq 1 100); do echo $i; done"],
            &d,
            Duration::from_secs(5),
        );
        s.tail_lines = 5;
        let o = run(&s).unwrap();
        assert_eq!(o.tail, ["96", "97", "98", "99", "100"]);
    }

    #[test]
    fn missing_program_is_a_typed_error() {
        let d = std::env::temp_dir();
        let e = run(&Spec::new(
            "definitely-not-a-program-xyz",
            &[],
            &d,
            Duration::from_secs(1),
        ))
        .unwrap_err();
        assert_eq!(e.code, ErrorCode::NotFound);
    }
}
