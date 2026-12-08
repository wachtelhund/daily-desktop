//! First-run agent handshake and the local control interface.
//!
//! First run: the UI shows one button, "Connect your local agent". Clicking it
//! calls [`handshake`]: it writes `~/.daily/SETUP.md` (instructions for the
//! user's agent: Claude Code, Codex, ...) and copies a short prompt that
//! points at that file to the clipboard. The agent then drives the app
//! through the `daily` CLI, which talks to the running app over a unix socket
//! (owner-only permissions; no TCP, no network).
//!
//! Protocol: one JSON [`Request`] per line in, one JSON [`Response`] per line out.

use daily_core::{Error, Result, SourceKind, process};
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

pub const SOCKET_NAME: &str = "daily.sock";

/// Requests the `daily` CLI (or an agent speaking JSON directly) can send.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    /// App + sources + update status.
    Status,
    /// List sources with their state.
    Sources,
    /// Enable/disable a source (the agent does this during setup).
    SetSource { source: SourceKind, enabled: bool },
    /// Sync one source now, or all when `source` is `None`.
    Sync { source: Option<SourceKind> },
    /// The agent finished setup: leave the first-run screen.
    SetupComplete,
    /// Self-update control (`daily update check|install|status|rollback`).
    Update { action: UpdateAction },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateAction {
    Check,
    Install,
    Status,
    Rollback,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub data: serde_json::Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Response {
    pub fn ok(data: serde_json::Value) -> Self {
        Self {
            ok: true,
            data,
            error: None,
        }
    }
    pub fn err(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            data: serde_json::Value::Null,
            error: Some(msg.into()),
        }
    }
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

/// Bind the control socket (owner-only, mode 0600) and serve on a background thread.
pub fn serve(path: &Path, handler: Arc<dyn ControlHandler>) -> Result<std::thread::JoinHandle<()>> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // A stale socket from a crashed run: remove it only if nobody answers.
    if path.exists() {
        if UnixStream::connect(path).is_ok() {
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
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    let mut writer = stream.try_clone()?;
    for line in BufReader::new(stream).lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let resp = match serde_json::from_str::<Request>(&line) {
            Ok(req) => handler.handle(req),
            Err(e) => Response::err(format!("bad request: {e}")),
        };
        let mut out = serde_json::to_vec(&resp).unwrap_or_default();
        out.push(b'\n');
        writer.write_all(&out)?;
    }
    Ok(())
}

/// Send one request to a running app.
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

// ---------------------------------------------------------------------------
// Handshake
// ---------------------------------------------------------------------------

/// `~/.daily` (overridable with `DAILY_HOME`).
pub fn setup_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("DAILY_HOME") {
        return PathBuf::from(d);
    }
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join(".daily")
}

/// The full instructions an agent follows to set Daily up.
pub fn setup_markdown(cli: &str) -> String {
    format!(
        r#"# Connect Daily to this Mac

You are the user's local agent. Daily is a local macOS app; it has no logins,
API keys or OAuth. Configure its sources with the `daily` CLI, then Daily
syncs on its own. Everything stays on this machine. Read-only by default.

CLI: `{cli}`

1. `{cli} status`: see what is configured.
2. GitHub: check `gh auth status` succeeds (do not print tokens), then
   `{cli} sources enable github`.
3. AI: check `claude -p "ping" --output-format json` works, then
   `{cli} sources enable ai`.
4. Calendar: `{cli} sources enable calendar`. macOS asks the user to grant
   **Calendar** access to Daily; ask the user to click Allow.
5. Mail: Daily reads the local Mail store read-only. Ask the user to grant
   **Full Disk Access** to Daily (System Settings > Privacy & Security >
   Full Disk Access), then `{cli} sources enable mail`.
6. `{cli} sync`, then `{cli} setup --complete`.
7. Report `{cli} status` to the user.

Never bypass macOS privacy prompts; ask the user to grant them.
Never read or print secrets, tokens or keys.
"#
    )
}

/// The short prompt copied to the clipboard.
pub fn setup_prompt(setup_file: &Path) -> String {
    format!(
        "Please set up my Daily app: follow the instructions in {} step by step.",
        tilde(setup_file)
    )
}

fn tilde(p: &Path) -> String {
    match std::env::var_os("HOME") {
        Some(home) => match p.strip_prefix(&home) {
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => p.display().to_string(),
        },
        None => p.display().to_string(),
    }
}

/// Result of [`handshake`].
#[derive(Debug, Clone)]
pub struct Handshake {
    pub setup_file: PathBuf,
    pub prompt: String,
    pub copied: bool,
}

/// Write SETUP.md into `dir` and copy the prompt to the clipboard.
pub fn handshake(dir: &Path, cli: &str) -> Result<Handshake> {
    std::fs::create_dir_all(dir)?;
    let setup_file = dir.join("SETUP.md");
    std::fs::write(&setup_file, setup_markdown(cli))?;
    let prompt = setup_prompt(&setup_file);
    let copied = copy_to_clipboard(&prompt).is_ok();
    Ok(Handshake {
        setup_file,
        prompt,
        copied,
    })
}

/// Copy text with `pbcopy` (bounded).
pub fn copy_to_clipboard(text: &str) -> Result<()> {
    process::run(
        std::process::Command::new("pbcopy"),
        Some(text.as_bytes()),
        Duration::from_secs(2),
    )
    .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        // Keep socket paths short (unix socket path limit ~104 bytes).
        PathBuf::from(format!("/tmp/dl-{}-{name}", std::process::id()))
    }

    #[test]
    fn request_json_shape() {
        let j = serde_json::to_string(&Request::SetSource {
            source: SourceKind::Github,
            enabled: true,
        })
        .unwrap();
        assert_eq!(
            j,
            r#"{"cmd":"set_source","source":"github","enabled":true}"#
        );
        let r: Request = serde_json::from_str(r#"{"cmd":"update","action":"rollback"}"#).unwrap();
        assert_eq!(
            r,
            Request::Update {
                action: UpdateAction::Rollback
            }
        );
    }

    #[test]
    fn socket_roundtrip_and_permissions() {
        let dir = tmp("sock");
        let path = dir.join(SOCKET_NAME);
        let handler: Arc<dyn ControlHandler> = Arc::new(|req: Request| match req {
            Request::Status => Response::ok(serde_json::json!({"setup_complete": false})),
            _ => Response::err("nope"),
        });
        serve(&path, handler.clone()).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        let r = request(&path, &Request::Status, Duration::from_secs(2)).unwrap();
        assert!(r.ok);
        assert_eq!(r.data["setup_complete"], false);
        let r = request(&path, &Request::Sources, Duration::from_secs(2)).unwrap();
        assert!(!r.ok);
        // A second server refuses while the first answers.
        assert!(serve(&path, handler).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn handshake_writes_setup_file() {
        let dir = tmp("hs");
        let md = setup_markdown("daily");
        assert!(md.contains("daily sources enable github"));
        if let Ok(home) = std::env::var("HOME") {
            assert!(
                !md.contains(&home),
                "setup file must not embed absolute home paths"
            );
        }
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("SETUP.md"), &md).unwrap();
        let p = setup_prompt(&dir.join("SETUP.md"));
        assert!(p.contains("SETUP.md"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
