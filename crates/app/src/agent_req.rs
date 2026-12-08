//! The mail page's requests to the user's agent (signed webhook + outbox).
//!
//! One seam for the UI: [`request`] hands a request to the outbox and returns
//! its `request_id`; the agent's answer comes back later through
//! `daily ingest agent` and reaches the UI as [`crate::ui::Message::AgentDrafted`].
//! The outbox, batching of mark_read/unread and the webhook client live in
//! daily-link; until its API is merged, requests are only recorded here (see
//! [`sent`]) so the UI flow and its tests are complete.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Req {
    MarkRead(Vec<String>),
    MarkUnread(Vec<String>),
    DraftReply {
        mail_id: String,
        thread_id: Option<String>,
        instruction: Option<String>,
    },
}

static SENT: Mutex<Vec<(String, Req)>> = Mutex::new(Vec::new());
static SEQ: AtomicU64 = AtomicU64::new(0);

/// A random UUID v4 (falls back to a time-based id if no randomness is available).
fn new_id() -> String {
    daily_agentlink::webhook::new_request_id().unwrap_or_else(|_| {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let t = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        format!("local-{t:x}-{n}")
    })
}

/// Queue a request for the user's agent; returns its `request_id`.
pub fn request(r: Req) -> String {
    let id = new_id();
    if let Ok(mut v) = SENT.lock() {
        v.push((id.clone(), r));
    }
    id
}

/// Requests made so far (newest last). For tests and the status line.
pub fn sent() -> Vec<(String, Req)> {
    SENT.lock().map(|v| v.clone()).unwrap_or_default()
}

/// The agent's display name (`agent_name` in `~/.daily/agent.json`), or the
/// default ("your agent") when there is no config. Tests (and the snapshot
/// renderer, which runs as a test) never read the real config.
pub fn agent_name() -> String {
    if cfg!(test) {
        return "your agent".into();
    }
    let dir = daily_agentlink::setup::setup_dir();
    match daily_agentlink::webhook::load_config(&dir) {
        Ok(Some(c)) => c.agent_name().to_owned(),
        _ => "your agent".into(),
    }
}

/// Whether `~/.daily/agent.json` exists (else the UI shows "Connect your agent").
pub fn configured() -> bool {
    !cfg!(test)
        && daily_agentlink::webhook::load_config(&daily_agentlink::setup::setup_dir())
            .is_ok_and(|c| c.is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_uuid_v4_shaped_and_unique() {
        let a = request(Req::MarkRead(vec!["m1".into()]));
        let b = request(Req::MarkRead(vec!["m1".into()]));
        assert_ne!(a, b);
        assert_eq!(a.len(), 36);
        assert_eq!(&a[14..15], "4");
        assert!(matches!(&a[19..20], "8" | "9" | "a" | "b"), "{a}");
        assert!(sent().iter().any(|(id, _)| *id == a));
    }
}
