//! Cancellable, line-streaming subprocess runner for `claude -p`.
//!
//! Like `daily_core::process::run` (hard timeout, pipes drained on threads) but
//! it also hands each stdout line to a callback as it arrives (stream-json) and
//! stops early when a [`CancelToken`] fires.

use crate::error::{AiError, AiResult};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Cheap shared cancel flag. Cancelling kills the running `claude` process.
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

/// Keep at most this much stderr (we only ever show its first line).
const STDERR_CAP: usize = 16 * 1024;
const POLL: Duration = Duration::from_millis(10);

/// What the process produced.
pub(crate) struct Output {
    pub stdout: String,
    pub stderr: String,
    pub success: bool,
    pub status: String,
}

/// Run `cmd` with `stdin`, calling `on_line` for each stdout line as it arrives.
/// A missing binary is [`AiError::SetupNeeded`].
pub(crate) fn exec(
    mut cmd: Command,
    stdin: &[u8],
    timeout: Duration,
    cancel: &CancelToken,
    on_line: &mut dyn FnMut(&str),
) -> AiResult<Output> {
    if cancel.is_cancelled() {
        return Err(AiError::Cancelled);
    }
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied
            ) =>
        {
            return Err(AiError::CLAUDE);
        }
        Err(e) => return Err(e.into()),
    };

    // stdin on its own thread: a large prompt must not deadlock against a
    // child that writes before it has read everything.
    let input = stdin.to_vec();
    let mut pipe = child.stdin.take().expect("piped stdin");
    let in_t = std::thread::spawn(move || {
        let _ = pipe.write_all(&input);
        // Dropping `pipe` closes stdin so the CLI starts.
    });

    let out = child.stdout.take().expect("piped stdout");
    let (tx, rx) = mpsc::channel::<String>();
    let out_t = std::thread::spawn(move || {
        let mut r = BufReader::new(out);
        let mut line = String::new();
        loop {
            line.clear();
            match r.read_line(&mut line) {
                Ok(0) | Err(_) => break,
                Ok(_) => {
                    if tx.send(std::mem::take(&mut line)).is_err() {
                        break;
                    }
                }
            }
        }
    });
    let err = child.stderr.take().expect("piped stderr");
    let err_t = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = err.take(STDERR_CAP as u64).read_to_end(&mut b);
        String::from_utf8_lossy(&b).into_owned()
    });

    let deadline = Instant::now() + timeout;
    let mut stdout = String::new();
    let mut take = |line: String, stdout: &mut String| {
        on_line(line.trim_end_matches(['\n', '\r']));
        stdout.push_str(&line);
    };

    let status = loop {
        match rx.recv_timeout(POLL) {
            Ok(line) => take(line, &mut stdout),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => std::thread::sleep(POLL),
        }
        if let Some(status) = child.try_wait()? {
            break status;
        }
        let stop = if cancel.is_cancelled() {
            Some(AiError::Cancelled)
        } else if Instant::now() >= deadline {
            Some(AiError::Timeout(timeout))
        } else {
            None
        };
        if let Some(e) = stop {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
    };

    // Drain what is left; bounded in case a grandchild keeps the pipe open.
    let drain_until = Instant::now() + Duration::from_secs(2).min(timeout);
    loop {
        match rx.recv_timeout(POLL) {
            Ok(line) => take(line, &mut stdout),
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() >= drain_until => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    // Not joined: a grandchild holding stdin open must not hang us.
    drop(in_t);
    if out_t.is_finished() {
        let _ = out_t.join();
    }
    while !err_t.is_finished() && Instant::now() < drain_until {
        std::thread::sleep(POLL);
    }
    let stderr = if err_t.is_finished() {
        err_t.join().unwrap_or_default()
    } else {
        String::new()
    };
    Ok(Output {
        stdout,
        stderr,
        success: status.success(),
        status: status.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sh(script: &str) -> Command {
        let mut c = Command::new("sh");
        c.args(["-c", script]);
        c
    }

    #[test]
    fn streams_lines_and_feeds_stdin() {
        let mut lines = Vec::new();
        let out = exec(
            sh("cat; echo; echo two"),
            b"one",
            Duration::from_secs(5),
            &CancelToken::new(),
            &mut |l| lines.push(l.to_owned()),
        )
        .unwrap();
        assert!(out.success);
        assert_eq!(lines, ["one", "two"]);
        assert_eq!(out.stdout, "one\ntwo\n");
    }

    #[test]
    fn timeout_kills() {
        let t = Instant::now();
        let e = exec(
            sh("sleep 5"),
            b"",
            Duration::from_millis(100),
            &CancelToken::new(),
            &mut |_| {},
        )
        .err()
        .unwrap();
        assert!(matches!(e, AiError::Timeout(_)));
        assert!(t.elapsed() < Duration::from_secs(3));
    }

    #[test]
    fn cancel_kills() {
        let c = CancelToken::new();
        let c2 = c.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            c2.cancel();
        });
        let e = exec(sh("sleep 5"), b"", Duration::from_secs(10), &c, &mut |_| {})
            .err()
            .unwrap();
        assert_eq!(e, AiError::Cancelled);
    }

    #[test]
    fn missing_binary_is_setup_needed() {
        let e = exec(
            Command::new("/nonexistent/daily-test/claude"),
            b"",
            Duration::from_secs(1),
            &CancelToken::new(),
            &mut |_| {},
        )
        .err()
        .unwrap();
        assert!(e.is_setup_needed());
    }

    #[test]
    fn failure_keeps_stderr() {
        let out = exec(
            sh("echo boom >&2; exit 3"),
            b"",
            Duration::from_secs(5),
            &CancelToken::new(),
            &mut |_| {},
        )
        .unwrap();
        assert!(!out.success);
        assert!(out.stderr.contains("boom"));
    }
}
