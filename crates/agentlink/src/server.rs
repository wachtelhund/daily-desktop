//! The localhost-only control socket: a unix domain socket, mode 0600, in a 0700 directory.
//! There is no TCP listener and no network access.

use crate::protocol::{Request, Response, handle_line};
use daily_core::{Error, Result};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

pub const SOCKET_NAME: &str = "daily.sock";

/// Idle connections are dropped after this long.
const READ_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a live app gets to answer the liveness ping before its socket counts as stale.
const LIVENESS_TIMEOUT: Duration = Duration::from_secs(1);
/// A single request line larger than this is refused.
const MAX_LINE: usize = crate::ingest::MAX_PAYLOAD_BYTES + 64 * 1024;

/// `~/.daily/daily.sock` (follows `DAILY_HOME`).
pub fn socket_path() -> PathBuf {
    crate::setup::setup_dir().join(SOCKET_NAME)
}

/// Implemented by the app; called on the socket thread, so it must not touch UI state directly
/// (forward to the UI through a channel instead).
pub trait ControlHandler: Send + Sync + 'static {
    fn handle(&self, req: Request) -> Response;
}

impl<F: Fn(Request) -> Response + Send + Sync + 'static> ControlHandler for F {
    fn handle(&self, req: Request) -> Response {
        self(req)
    }
}

/// Create `dir` owner-only (0700) if it does not exist yet. An existing directory is left as is.
pub fn ensure_private_dir(dir: &Path) -> Result<()> {
    if !dir.exists() {
        std::fs::create_dir_all(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Bind the control socket (owner-only, mode 0600) and serve on a background thread.
pub fn serve(path: &Path, handler: Arc<dyn ControlHandler>) -> Result<std::thread::JoinHandle<()>> {
    if let Some(dir) = path.parent() {
        ensure_private_dir(dir)?;
    }
    // A stale socket from a crashed run: remove it only if nobody answers. Accepting a connection
    // is not enough: a listener fd briefly inherited by a forking child still accepts, so ask.
    if path.exists() {
        if request(path, &Request::Status, LIVENESS_TIMEOUT).is_ok() {
            return Err(Error::Command("another Daily instance is running".into()));
        }
        std::fs::remove_file(path)?;
    }
    let listener = UnixListener::bind(path)?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    Ok(std::thread::Builder::new()
        .name("daily-control".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let h = handler.clone();
                let _ = std::thread::Builder::new()
                    .name("daily-control-conn".into())
                    .spawn(move || {
                        let _ = handle_conn(stream, &*h);
                    });
            }
        })?)
}

fn handle_conn(stream: UnixStream, handler: &dyn ControlHandler) -> std::io::Result<()> {
    stream.set_read_timeout(Some(READ_TIMEOUT))?;
    let mut writer = stream.try_clone()?;
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    loop {
        line.clear();
        let n = (&mut reader)
            .take(MAX_LINE as u64 + 1)
            .read_line(&mut line)?;
        if n == 0 {
            return Ok(());
        }
        if n > MAX_LINE {
            let mut out = serde_json::to_vec(&Response::err("request too large"))?;
            out.push(b'\n');
            writer.write_all(&out)?;
            return Ok(());
        }
        if line.trim().is_empty() {
            continue;
        }
        if let Some(reply) = handle_line(line.trim(), &|r| handler.handle(r)) {
            let mut out = serde_json::to_vec(&reply)?;
            out.push(b'\n');
            writer.write_all(&out)?;
        }
    }
}

/// Send one request to a running app (command framing).
pub fn request(path: &Path, req: &Request, timeout: Duration) -> Result<Response> {
    let mut s = UnixStream::connect(path)?;
    s.set_read_timeout(Some(timeout))?;
    s.set_write_timeout(Some(timeout))?;
    let mut line = serde_json::to_vec(req)?;
    line.push(b'\n');
    s.write_all(&line)?;
    let mut buf = String::new();
    BufReader::new(s).read_line(&mut buf)?;
    Ok(serde_json::from_str(&buf)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tmp(name: &str) -> PathBuf {
        // Keep socket paths short (unix socket path limit ~104 bytes).
        // Unique per run as well as per process: other worktrees run these tests concurrently.
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.subsec_nanos());
        PathBuf::from(format!("/tmp/dl-{}-{nanos:x}-{name}", std::process::id()))
    }

    #[test]
    fn socket_roundtrip_and_permissions() {
        let dir = tmp("sock");
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join(SOCKET_NAME);
        let handler: Arc<dyn ControlHandler> = Arc::new(|req: Request| match req {
            Request::Status => Response::ok(json!({"setup_complete": false})),
            _ => Response::err("nope"),
        });
        serve(&path, handler.clone()).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let dmode = std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(dmode, 0o700);

        let r = request(&path, &Request::Status, Duration::from_secs(2)).unwrap();
        assert!(r.ok);
        assert_eq!(r.data["setup_complete"], false);
        let r = request(&path, &Request::Sources, Duration::from_secs(2)).unwrap();
        assert!(!r.ok);

        // JSON-RPC over the same socket, several requests on one connection.
        let mut s = UnixStream::connect(&path).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        s.write_all(
            b"{\"jsonrpc\":\"2.0\",\"method\":\"status\"}\n{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"status\"}\n{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"sources.list\"}\n",
        )
        .unwrap();
        let mut rd = BufReader::new(s);
        let mut l = String::new();
        rd.read_line(&mut l).unwrap();
        let v: serde_json::Value = serde_json::from_str(&l).unwrap();
        assert_eq!(v["id"], 1, "the notification must not get a reply");
        assert_eq!(v["result"]["setup_complete"], false);
        l.clear();
        rd.read_line(&mut l).unwrap();
        let v: serde_json::Value = serde_json::from_str(&l).unwrap();
        assert_eq!(v["id"], 2);
        assert_eq!(v["error"]["message"], "nope");

        // A second server refuses while the first answers.
        assert!(serve(&path, handler).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn stale_socket_is_replaced() {
        let dir = tmp("stale");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(SOCKET_NAME);
        // Bind and drop: leaves a socket file nobody listens on.
        drop(UnixListener::bind(&path).unwrap());
        assert!(path.exists());
        let handler: Arc<dyn ControlHandler> = Arc::new(|_: Request| Response::ok(json!(1)));
        if let Err(e) = serve(&path, handler) {
            panic!("serve over a stale socket: {e}");
        }
        let r = request(&path, &Request::Status, Duration::from_secs(2)).unwrap();
        assert_eq!(r.data, json!(1));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn oversized_line_is_refused() {
        let dir = tmp("big");
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join(SOCKET_NAME);
        let handler: Arc<dyn ControlHandler> = Arc::new(|_: Request| Response::ok(json!(1)));
        serve(&path, handler).unwrap();
        let mut s = UnixStream::connect(&path).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let mut big = vec![b' '; MAX_LINE + 10];
        big.push(b'\n');
        let _ = s.write_all(&big);
        let mut l = String::new();
        BufReader::new(s).read_line(&mut l).unwrap();
        assert!(l.contains("too large"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
