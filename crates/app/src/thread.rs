//! Per-matter Act chat history (v0.5.2): `~/.nod/threads/<safe matter_id>.json` (dir 0700,
//! files 0600, atomic writes; follows `NOD_HOME`). A JSON array of turns, oldest first, at most
//! [`MAX_TURNS`]. Turn texts are the user's and the agent's words: never logged or printed.
//!
//! - A user turn is added when a matter `act` (or `do_it`) request is queued.
//! - The agent turn for the same `request_id` is upserted from results: the summary (or error)
//!   plus one line per proposal action, `[<action_id> <type>: <status>] <title>`, rewritten as
//!   statuses move.

#![allow(
    dead_code,
    reason = "app API for the Act chat view; used once the UI branch lands"
)]

use chrono::{DateTime, Utc};
use daily_core::matters::{THREAD_SEND_MAX, TURN_TEXT_MAX, Turn, TurnRole};
use daily_core::{AgentResult, Result};
use std::cell::RefCell;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// Most turns kept per matter.
pub const MAX_TURNS: usize = 200;

thread_local! {
    /// Tests point each test thread at its own directory.
    static DIR: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// Where threads live: `<NOD_HOME or ~/.nod>/threads` (tests: a private temp dir).
pub fn dir() -> PathBuf {
    if let Some(d) = DIR.with(|d| d.borrow().clone()) {
        return d;
    }
    if cfg!(test) {
        return std::env::temp_dir().join(format!("nod-test-threads-{}", std::process::id()));
    }
    daily_agentlink::setup::setup_dir().join("threads")
}

/// Use `d` for threads on this thread (tests).
pub fn set_dir_for_tests(d: Option<PathBuf>) {
    DIR.with(|x| *x.borrow_mut() = d);
}

/// A file name for any matter id: `[A-Za-z0-9._-]` kept, every other byte as `%XX`
/// (so distinct ids never share a file), at most 200 bytes plus `.json`.
pub fn file_name(matter_id: &str) -> String {
    let mut s = String::new();
    for b in matter_id.bytes() {
        if b.is_ascii_alphanumeric() || b"-_".contains(&b) || (b == b'.' && !s.is_empty()) {
            s.push(b as char);
        } else {
            s.push_str(&format!("%{b:02X}"));
        }
    }
    s.truncate(200);
    format!("{s}.json")
}

fn path(matter_id: &str) -> PathBuf {
    dir().join(file_name(matter_id))
}

/// The thread of a matter, oldest first (`[]` if none).
pub fn thread(matter_id: &str) -> Vec<Turn> {
    std::fs::read(path(matter_id))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn ensure_dir(d: &Path) -> Result<()> {
    std::fs::create_dir_all(d)?;
    std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700))?;
    Ok(())
}

/// Write the whole thread atomically (temp file 0600 in the same dir, then rename).
fn save(matter_id: &str, turns: &[Turn]) -> Result<()> {
    let d = dir();
    ensure_dir(&d)?;
    let skip = turns.len().saturating_sub(MAX_TURNS);
    let body = serde_json::to_vec_pretty(&turns[skip..])?;
    let target = path(matter_id);
    let tmp = d.join(format!(
        ".{}.{}.tmp",
        file_name(matter_id),
        std::process::id()
    ));
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    f.write_all(&body)?;
    f.sync_all()?;
    drop(f);
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    std::fs::rename(&tmp, &target)?;
    Ok(())
}

/// Add the user's message.
pub fn add_user(matter_id: &str, request_id: &str, text: &str, at: DateTime<Utc>) -> Result<()> {
    let mut t = thread(matter_id);
    t.push(Turn {
        role: TurnRole::User,
        text: text.to_owned(),
        ts: at,
        request_id: request_id.to_owned(),
    });
    save(matter_id, &t)
}

/// What the chat shows for a result: the summary (or error) and one line per action.
pub fn agent_text(r: &AgentResult) -> String {
    let mut lines: Vec<String> = Vec::new();
    if let Some(s) = r.summary.as_deref().or(r.error.as_deref()) {
        let s = s.trim();
        if !s.is_empty() {
            lines.push(s.to_owned());
        }
    }
    for a in r.proposal.iter().flat_map(|p| &p.actions) {
        let kind = serde_json::to_value(a.kind)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default();
        let status = serde_json::to_value(a.status)
            .ok()
            .and_then(|v| v.as_str().map(str::to_owned))
            .unwrap_or_default();
        lines.push(format!("[{} {kind}: {status}] {}", a.action_id, a.title));
    }
    lines.join("\n")
}

/// Upsert the agent turn for `r` (by `request_id`) in its matter's thread. No text yet (still
/// running, nothing said) = no turn. Returns whether the thread changed.
pub fn upsert_agent(matter_id: &str, r: &AgentResult) -> Result<bool> {
    let text = agent_text(r);
    if text.is_empty() {
        return Ok(false);
    }
    let mut t = thread(matter_id);
    match t
        .iter_mut()
        .find(|x| x.role == TurnRole::Agent && x.request_id == r.request_id)
    {
        Some(x) if x.text == text => return Ok(false),
        Some(x) => x.text = text,
        None => t.push(Turn {
            role: TurnRole::Agent,
            text,
            ts: r.received_at,
            request_id: r.request_id.clone(),
        }),
    }
    save(matter_id, &t)?;
    Ok(true)
}

/// Cut to [`TURN_TEXT_MAX`] characters, with "…" when cut.
pub fn cut(text: &str) -> String {
    if text.chars().count() <= TURN_TEXT_MAX {
        return text.to_owned();
    }
    let mut s: String = text.chars().take(TURN_TEXT_MAX).collect();
    s.push('…');
    s
}

/// The `thread` for a new request: the last <= 20 turns, oldest first, texts cut.
pub fn for_request(matter_id: &str) -> Vec<Turn> {
    let t = thread(matter_id);
    let skip = t.len().saturating_sub(THREAD_SEND_MAX);
    t.into_iter()
        .skip(skip)
        .map(|mut x| {
            x.text = cut(&x.text);
            x
        })
        .collect()
}
