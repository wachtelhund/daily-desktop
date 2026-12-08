//! Bounded subprocess helper shared by the `gh`, `claude` and `osascript`
//! runners. Never call from the UI thread.

use crate::{Error, Result};
use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Run `cmd`, optionally feeding `stdin`, and return stdout. Kills the child
/// and returns [`Error::Timeout`] if it runs longer than `timeout`.
pub fn run(mut cmd: Command, stdin: Option<&[u8]>, timeout: Duration) -> Result<Vec<u8>> {
    cmd.stdin(if stdin.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    })
    .stdout(Stdio::piped())
    .stderr(Stdio::piped());
    let mut child = cmd.spawn()?;
    if let (Some(data), Some(mut pipe)) = (stdin, child.stdin.take()) {
        pipe.write_all(data)?;
    }
    // Drain pipes on threads so a chatty child cannot deadlock on a full pipe.
    let mut out = child.stdout.take().expect("piped stdout");
    let mut err = child.stderr.take().expect("piped stderr");
    let out_t = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = out.read_to_end(&mut b);
        b
    });
    let err_t = std::thread::spawn(move || {
        let mut b = Vec::new();
        let _ = err.read_to_end(&mut b);
        b
    });
    let start = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if start.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Timeout(timeout));
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let stdout = out_t.join().unwrap_or_default();
    let stderr = err_t.join().unwrap_or_default();
    if status.success() {
        Ok(stdout)
    } else {
        let msg = String::from_utf8_lossy(&stderr);
        let first = msg.lines().next().unwrap_or("").trim();
        Err(Error::Command(format!("{status}: {first}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn captures_stdout_and_stdin() {
        let out = run(Command::new("cat"), Some(b"hej"), Duration::from_secs(5)).unwrap();
        assert_eq!(out, b"hej");
    }

    #[test]
    fn times_out() {
        let mut c = Command::new("sleep");
        c.arg("5");
        let e = run(c, None, Duration::from_millis(100)).unwrap_err();
        assert!(matches!(e, Error::Timeout(_)));
    }

    #[test]
    fn reports_failure() {
        let mut c = Command::new("sh");
        c.args(["-c", "echo boom >&2; exit 3"]);
        let e = run(c, None, Duration::from_secs(5)).unwrap_err();
        assert!(e.to_string().contains("boom"));
    }
}
