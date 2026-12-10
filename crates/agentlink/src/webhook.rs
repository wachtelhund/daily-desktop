//! The user's agent, outgoing side: `~/.nod/agent.json`, the webhook secret, request bodies
//! and their signature. Delivery (outbox, retries, curl) lives in the app (`app/src/agent.rs`).
//!
//! Contract (brief v0.3.0):
//! - `~/.nod/agent.json`: `{"webhook_url": "https://...", "agent_name"?: "..."}`. Missing =
//!   agent features show a "Connect your agent" hint; nothing breaks.
//! - `~/.nod/agent-webhook-secret`: 64 hex chars (32 random bytes), created on first use with
//!   mode 600 in a 700 directory. Never printed or logged; status only says it is present.
//! - Every request is an HTTPS POST with `Content-Type: application/json` and
//!   `X-Daily-Signature: t=<unix seconds>,v1=<hex HMAC-SHA256(key, "<t>.<raw body>")>`, where the
//!   key is the secret file's text (the 64 hex characters, trimmed).

use daily_core::matters::MatterRef;
use daily_core::{AgentItem, AgentKind, Error, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

pub const AGENT_JSON: &str = "agent.json";
pub const SECRET_FILE: &str = "agent-webhook-secret";
pub const SCHEMA: &str = "v1";
/// The name shown in pending states when `agent_name` is not set.
pub const DEFAULT_AGENT_NAME: &str = "your agent";
/// Longest prompt/instruction/edited text sent to the agent.
pub const MAX_TEXT: usize = 32 * 1024;
/// Most mail ids in one mark request.
pub const MAX_MARK_IDS: usize = 500;

/// `~/.nod/agent.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentConfig {
    pub webhook_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_name: Option<String>,
}

impl AgentConfig {
    pub fn agent_name(&self) -> &str {
        self.agent_name
            .as_deref()
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .unwrap_or(DEFAULT_AGENT_NAME)
    }

    /// The URL is https, or http to this machine only (local mock servers, local agents).
    pub fn check(&self) -> Result<()> {
        check_url(&self.webhook_url)
    }

    /// `true` when the URL is plain http to loopback (curl must then allow http).
    pub fn is_loopback_http(&self) -> bool {
        loopback_http(&self.webhook_url)
    }
}

fn loopback_http(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = host.rsplit_once(':').map_or(host, |(h, port)| {
        if port.chars().all(|c| c.is_ascii_digit()) {
            h
        } else {
            host
        }
    });
    matches!(host, "127.0.0.1" | "localhost" | "[::1]")
}

fn check_url(url: &str) -> Result<()> {
    let ok_scheme = url.starts_with("https://") || loopback_http(url);
    let ok_chars = !url.chars().any(|c| c.is_whitespace() || c.is_control());
    if ok_scheme && ok_chars && url.len() <= 2048 && url.len() > "https://".len() {
        Ok(())
    } else {
        Err(Error::Parse(
            "agent.json: webhook_url must be an https:// URL (http only to localhost)".into(),
        ))
    }
}

/// Read `agent.json` from `dir`. `Ok(None)` when it does not exist.
pub fn load_config(dir: &Path) -> Result<Option<AgentConfig>> {
    let p = dir.join(AGENT_JSON);
    let text = match std::fs::read_to_string(&p) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    // Never echo the file (the URL may carry a token): only say what is wrong.
    let cfg: AgentConfig = serde_json::from_str(&text).map_err(|e| {
        Error::Parse(format!(
            "agent.json is not valid (line {}, column {}): expected {{\"webhook_url\": \"https://...\", \"agent_name\"?: \"...\"}}",
            e.line(),
            e.column()
        ))
    })?;
    cfg.check()?;
    Ok(Some(cfg))
}

/// The webhook secret. Never printed: `Debug` is redacted.
#[derive(Clone, PartialEq, Eq)]
pub struct Secret(String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Secret(<redacted>)")
    }
}

impl Secret {
    #[cfg(test)]
    pub fn for_tests(s: &str) -> Self {
        Self(s.into())
    }

    /// `t=<t>,v1=<hex>` for `body` at unix time `t`.
    pub fn signature(&self, t: i64, body: &[u8]) -> String {
        let mut msg = format!("{t}.").into_bytes();
        msg.extend_from_slice(body);
        format!("t={t},v1={}", hex(&hmac_sha256(self.0.as_bytes(), &msg)))
    }

    /// Check a signature header (for tests and local receivers).
    pub fn verify(&self, header: &str, body: &[u8]) -> bool {
        let mut t = None;
        let mut v1 = None;
        for part in header.split(',') {
            match part.split_once('=') {
                Some(("t", x)) => t = x.parse::<i64>().ok(),
                Some(("v1", x)) => v1 = Some(x),
                _ => {}
            }
        }
        match (t, v1) {
            (Some(t), Some(v1)) => {
                let want = self.signature(t, body);
                let want = want.rsplit_once("v1=").map_or("", |(_, h)| h);
                // Constant-time compare.
                want.len() == v1.len()
                    && want
                        .bytes()
                        .zip(v1.bytes())
                        .fold(0u8, |acc, (a, b)| acc | (a ^ b))
                        == 0
            }
            _ => false,
        }
    }
}

pub fn secret_path(dir: &Path) -> PathBuf {
    dir.join(SECRET_FILE)
}

/// Is there a secret (without reading it)?
pub fn secret_present(dir: &Path) -> bool {
    secret_path(dir).is_file()
}

/// Read the secret, creating it on first use (dir 700, file 600, 32 random bytes as hex).
pub fn load_or_create_secret(dir: &Path) -> Result<Secret> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let p = secret_path(dir);
    match std::fs::read_to_string(&p) {
        Ok(s) if is_valid_secret(s.trim()) => return Ok(Secret(s.trim().to_owned())),
        Ok(_) => {
            return Err(Error::Parse(format!(
                "{SECRET_FILE} is malformed: delete it to generate a new one (and update the agent)"
            )));
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    let secret = hex(&random_bytes::<32>()?);
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&p)?;
    f.write_all(secret.as_bytes())?;
    f.write_all(b"\n")?;
    Ok(Secret(secret))
}

fn is_valid_secret(s: &str) -> bool {
    s.len() >= 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn random_bytes<const N: usize>() -> Result<[u8; N]> {
    use std::io::Read;
    let mut b = [0u8; N];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
    Ok(b)
}

/// A random UUID v4.
pub fn new_request_id() -> Result<String> {
    let mut b = random_bytes::<16>()?;
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h = hex(&b);
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    ))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// HMAC-SHA256 (RFC 2104).
pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut k = [0u8; BLOCK];
    if key.len() > BLOCK {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; BLOCK];
    let mut opad = [0x5cu8; BLOCK];
    for i in 0..BLOCK {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let inner = Sha256::new()
        .chain_update(ipad)
        .chain_update(msg)
        .finalize();
    Sha256::new()
        .chain_update(opad)
        .chain_update(inner)
        .finalize()
        .into()
}

// ---------------------------------------------------------------------------
// Request bodies
// ---------------------------------------------------------------------------

/// `approve`: run one action of a fix proposal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Approve {
    pub action_id: String,
    /// The action's `kind`, as the agent defined it (legacy: its `type`).
    #[serde(default)]
    pub kind: String,
    /// The action's `params`, exactly as the agent sent them (`null` if it sent none).
    #[serde(default)]
    pub params: Option<serde_json::Value>,
    /// Final field values by `name` (`{}` when the action has no fields).
    #[serde(default)]
    pub inputs: serde_json::Map<String, serde_json::Value>,
    /// The matter the action belongs to (`null` when none).
    #[serde(default)]
    pub matter_id: Option<String>,
    /// The fix/act/do_it request that proposed it; `null` for a matter action.
    #[serde(default)]
    pub request_id: Option<String>,
    /// The full stored action object (as the agent sent it), so this agent run can execute it
    /// without seeing the proposal. `null` when Nod does not have it.
    #[serde(default)]
    pub action: Option<serde_json::Value>,
    /// Legacy actions only: the edited body (also in `inputs.body`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited_text: Option<String>,
    /// v0.10.4: the fields the user edited before approving, by `name`, with the user's text
    /// (the same values are in `inputs`). Use them verbatim. Omitted when nothing was edited.
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub edited_fields: serde_json::Map<String, serde_json::Value>,
    /// v0.10.4: the same in plain words, for agents that read the request as text. Only with
    /// `edited_fields`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// Largest `approve.action` (the agent's own action object, incl. `exec`).
pub const MAX_APPROVE_ACTION: usize = 128 * 1024;

/// `dismiss`: drop a proposal (no `action_id`) or one action of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dismiss {
    /// One action; absent = the whole proposal (`request_id` needed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_id: Option<String>,
    #[serde(default)]
    pub request_id: Option<String>,
    #[serde(default)]
    pub matter_id: Option<String>,
    /// The user's short "why not" (<= 500 chars); omitted when empty.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
}

/// Longest dismiss comment.
pub const MAX_DISMISS_COMMENT: usize = 500;
/// Most `previous_dismissed` entries on a request.
pub const MAX_PREVIOUS_DISMISSED: usize = 20;

/// One action the user dismissed on the matter (`previous_dismissed[]` on do_it / matter act),
/// so the agent proposes something new instead of the same thing again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreviousDismissed {
    /// The request that proposed it.
    pub proposal_id: String,
    pub action_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
}

/// Most `params.step_ids` on a do_it request.
pub const MAX_STEP_IDS: usize = 100;

/// Request parameters (`params`): on do_it, the steps to do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestParams {
    /// do_it: the ids of the steps the user wants done (the selected ones, or every step not
    /// done yet when none was selected). Steps marked done are never in it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub step_ids: Vec<String>,
}

/// The JSON body POSTed to the webhook.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequestBody {
    pub schema: String,
    pub request_id: String,
    pub kind: AgentKind,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mail_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mail_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<AgentItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instruction: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approve: Option<Approve>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dismiss: Option<Dismiss>,
    /// `do_it` / `step_done` / `step_undone`: the matter (and step).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matter: Option<MatterRef>,
    /// Human title, as the activity tray shows it ("Drafting reply to ...").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// `sync`: what to refresh (`"all"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// `act` on a matter: the matter (= `item.id`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matter_id: Option<String>,
    /// `act` on a matter: the last <= 20 turns before this message, oldest first (`[]` on the
    /// first message). The new message is only in `prompt`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<Vec<daily_core::matters::Turn>>,
    /// act/ask/do_it/fix on a matter: its decisions and facts (newest 50 each, newest last).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<daily_core::matters::Memory>,
    /// do_it / act on a matter: actions dismissed on that matter in the last 7 days (max 20,
    /// newest last); omitted when none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_dismissed: Option<Vec<PreviousDismissed>>,
    /// Settings > Behavior (v0.8.0), on every request Nod sends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferences: Option<daily_core::preferences::Preferences>,
    /// do_it: `{"step_ids": [...]}`; omitted when there are no steps to name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<RequestParams>,
}

/// Longest request title.
pub const MAX_TITLE: usize = 200;

impl RequestBody {
    pub fn new(request_id: String, kind: AgentKind) -> Self {
        Self {
            schema: SCHEMA.into(),
            request_id,
            kind,
            mail_ids: Vec::new(),
            mail_id: None,
            thread_id: None,
            item: None,
            prompt: None,
            instruction: None,
            approve: None,
            dismiss: None,
            matter: None,
            title: None,
            scope: None,
            matter_id: None,
            thread: None,
            memory: None,
            previous_dismissed: None,
            preferences: None,
            params: None,
        }
    }

    /// The fields each kind needs, and nothing that belongs to another kind.
    pub fn validate(&self) -> Result<()> {
        let bad = |m: &str| Err(Error::Parse(format!("{} request: {m}", self.kind.as_str())));
        let text_ok = |t: &Option<String>| t.as_ref().is_none_or(|t| t.len() <= MAX_TEXT);
        if self.schema != SCHEMA {
            return bad("schema must be v1");
        }
        if self.request_id.is_empty() {
            return bad("request_id is empty");
        }
        if !text_ok(&self.prompt) || !text_ok(&self.instruction) {
            return bad("text too long");
        }
        let marks = !self.mail_ids.is_empty();
        let draft =
            self.mail_id.is_some() || self.thread_id.is_some() || self.instruction.is_some();
        let (approve, dismiss) = (self.approve.is_some(), self.dismiss.is_some());
        if self
            .title
            .as_ref()
            .is_some_and(|t| t.chars().count() > MAX_TITLE)
        {
            return bad("title too long");
        }
        let matter = self.matter.is_some();
        let matter_ok = |step: bool| {
            self.matter.as_ref().is_some_and(|m| {
                !m.id.is_empty() && (!step || m.step_id.as_deref().is_some_and(|s| !s.is_empty()))
            })
        };
        if matter
            && !matches!(
                self.kind,
                AgentKind::DoIt | AgentKind::StepDone | AgentKind::StepUndone
            )
        {
            return bad("matter is only for do_it, step_done and step_undone");
        }
        if self.scope.is_some() && self.kind != AgentKind::Sync {
            return bad("scope is only for sync");
        }
        // The matter a request concerns: act/ask/fix on a matter item, do_it's matter.
        let concerns = match self.kind {
            AgentKind::Act | AgentKind::Ask | AgentKind::Fix => self
                .item
                .as_ref()
                .filter(|i| i.kind == daily_core::AgentItemType::Matter)
                .map(|i| i.id.as_str()),
            AgentKind::DoIt => self.matter.as_ref().map(|m| m.id.as_str()),
            _ => None,
        };
        if concerns.is_some() {
            if self.matter_id.as_deref() != concerns {
                return bad("matter_id must equal the matter's id (item.id or matter.id)");
            }
            let Some(m) = &self.memory else {
                return bad("memory is required on a request about a matter");
            };
            let max = daily_core::matters::MEMORY_SEND_MAX;
            if m.decisions.len() > max || m.facts.len() > max {
                return bad("memory has at most 50 decisions and 50 facts");
            }
        } else if self.matter_id.is_some() || self.memory.is_some() {
            return bad("matter_id and memory are only for act/ask/do_it/fix on a matter");
        }
        if concerns.is_some() && self.kind == AgentKind::Act {
            let Some(t) = &self.thread else {
                return bad("thread is required on a matter act ([] on the first message)");
            };
            if t.len() > daily_core::matters::THREAD_SEND_MAX {
                return bad("thread has at most 20 turns");
            }
            if t.iter()
                .any(|x| x.text.chars().count() > daily_core::matters::TURN_TEXT_MAX + 1)
            {
                return bad("a thread turn is longer than 4000 characters");
            }
        } else if self.thread.is_some() {
            return bad("thread is only for act on a matter");
        }
        if let Some(p) = &self.params {
            if self.kind != AgentKind::DoIt {
                return bad("params is only for do_it");
            }
            if p.step_ids.is_empty() || p.step_ids.len() > MAX_STEP_IDS {
                return bad("params.step_ids: 1 to 100 step ids (omit params when none)");
            }
            if p.step_ids.iter().any(|id| id.trim().is_empty()) {
                return bad("params.step_ids: empty step id");
            }
        }
        if let Some(p) = &self.previous_dismissed {
            let ok_kind =
                self.kind == AgentKind::DoIt || (self.kind == AgentKind::Act && concerns.is_some());
            if !ok_kind {
                return bad("previous_dismissed is only for do_it and act on a matter");
            }
            if p.is_empty() || p.len() > MAX_PREVIOUS_DISMISSED {
                return bad("previous_dismissed: 1 to 20 entries (omit it when none)");
            }
        }
        match self.kind {
            AgentKind::Sync => {
                if self.scope.as_deref() != Some("all") {
                    return bad("scope must be \"all\"");
                }
                if marks
                    || draft
                    || approve
                    || dismiss
                    || matter
                    || self.item.is_some()
                    || self.prompt.is_some()
                {
                    return bad("only scope and title");
                }
            }
            AgentKind::DoIt => {
                if !matter_ok(false) {
                    return bad("matter {id, step_id?} is required");
                }
                if marks || draft || approve || dismiss || self.item.is_some() {
                    return bad("only matter and prompt");
                }
            }
            AgentKind::StepDone | AgentKind::StepUndone => {
                if !matter_ok(true) {
                    return bad("matter {id, step_id} is required");
                }
                if marks
                    || draft
                    || approve
                    || dismiss
                    || self.item.is_some()
                    || self.prompt.is_some()
                {
                    return bad("only matter");
                }
            }
            AgentKind::MarkRead | AgentKind::MarkUnread => {
                if !marks || self.mail_ids.len() > MAX_MARK_IDS {
                    return bad("mail_ids must list 1 to 500 ids");
                }
                if draft || approve || dismiss || self.item.is_some() || self.prompt.is_some() {
                    return bad("only mail_ids");
                }
            }
            AgentKind::DraftReply => {
                if self.mail_id.as_deref().is_none_or(str::is_empty) {
                    return bad("mail_id is required");
                }
                if marks || approve || dismiss || self.prompt.is_some() {
                    return bad("only mail_id, thread_id, instruction, item");
                }
            }
            AgentKind::Ask => {
                if self.prompt.as_deref().is_none_or(|p| p.trim().is_empty()) {
                    return bad("prompt is required");
                }
                if marks || draft || approve || dismiss {
                    return bad("only prompt and item");
                }
            }
            AgentKind::Act => {
                if self.item.is_none() {
                    return bad("item is required");
                }
                if self.prompt.as_deref().is_none_or(|p| p.trim().is_empty()) {
                    return bad("prompt is required (what the user typed)");
                }
                if marks || draft || approve || dismiss {
                    return bad("only item and prompt");
                }
            }
            AgentKind::Fix => {
                if self.item.is_none() {
                    return bad("item is required");
                }
                if marks || draft || approve || dismiss {
                    return bad("only item and prompt");
                }
            }
            AgentKind::Approve => {
                let Some(a) = &self.approve else {
                    return bad("approve is required");
                };
                if a.action_id.is_empty() {
                    return bad("approve needs action_id");
                }
                if a.request_id.as_deref().is_none_or(str::is_empty)
                    && a.matter_id.as_deref().is_none_or(str::is_empty)
                {
                    return bad(
                        "approve needs request_id (a proposal) or matter_id (a matter action)",
                    );
                }
                if a.inputs.values().any(|v| !v.is_string()) {
                    return bad("approve.inputs values are strings");
                }
                if a.params.as_ref().is_some_and(|p| !p.is_object()) {
                    return bad("approve.params must be the action's params object");
                }
                if a.edited_text.as_ref().is_some_and(|t| t.len() > MAX_TEXT) {
                    return bad("edited_text too long");
                }
                if a.edited_fields
                    .iter()
                    .any(|(k, v)| !v.is_string() || a.inputs.get(k) != Some(v))
                {
                    return bad("approve.edited_fields: strings, each equal to its inputs value");
                }
                if a.note.is_some() && a.edited_fields.is_empty() {
                    return bad("approve.note is only sent with edited_fields");
                }
                if a.note.as_ref().is_some_and(|t| t.len() > MAX_TEXT) {
                    return bad("approve.note too long");
                }
                if let Some(x) = &a.action
                    && (!x.is_object()
                        || serde_json::to_vec(x).map_or(usize::MAX, |b| b.len())
                            > MAX_APPROVE_ACTION)
                {
                    return bad("approve.action must be the stored action object");
                }
                if marks || draft || dismiss || self.item.is_some() || self.prompt.is_some() {
                    return bad("only approve");
                }
            }
            AgentKind::Dismiss => {
                let Some(d) = &self.dismiss else {
                    return bad("dismiss is required");
                };
                let req = d.request_id.as_deref().is_some_and(|r| !r.is_empty());
                let matter = d.matter_id.as_deref().is_some_and(|m| !m.is_empty());
                if !req && !(matter && d.action_id.is_some()) {
                    return bad("dismiss needs request_id, or matter_id and action_id");
                }
                if d.comment
                    .as_ref()
                    .is_some_and(|c| c.trim().is_empty() || c.chars().count() > MAX_DISMISS_COMMENT)
                {
                    return bad("dismiss.comment: 1 to 500 characters (omit it when empty)");
                }
                if marks || draft || approve || self.item.is_some() || self.prompt.is_some() {
                    return bad("only dismiss");
                }
            }
        }
        Ok(())
    }

    /// The exact bytes that are signed and sent.
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(self)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use daily_core::AgentItemType;

    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    fn temp_dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "daily-webhook-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn step_ids_are_for_do_it_only_and_never_empty() {
        let mut b = RequestBody::new("r1".into(), AgentKind::DoIt);
        b.matter = Some(MatterRef {
            id: "m1".into(),
            step_id: None,
        });
        b.matter_id = Some("m1".into());
        b.memory = Some(daily_core::matters::Memory {
            decisions: vec![],
            facts: vec![],
        });
        b.params = Some(RequestParams {
            step_ids: vec!["s1".into(), "s3".into()],
        });
        assert!(b.validate().is_ok(), "{:?}", b.validate());
        let json = serde_json::to_value(&b).unwrap();
        assert_eq!(json["params"]["step_ids"][1], "s3");
        b.params = Some(RequestParams { step_ids: vec![] });
        assert!(b.validate().is_err());
        b.params = Some(RequestParams {
            step_ids: vec![" ".into()],
        });
        assert!(b.validate().is_err());
        let mut ask = RequestBody::new("r2".into(), AgentKind::Ask);
        ask.prompt = Some("Why?".into());
        ask.params = Some(RequestParams {
            step_ids: vec!["s1".into()],
        });
        assert!(ask.validate().is_err());
    }

    #[test]
    fn hmac_matches_rfc4231() {
        // RFC 4231 test case 2.
        let mac = hmac_sha256(b"Jefe", b"what do ya want for nothing?");
        assert_eq!(
            hex(&mac),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        // Test case 6: a key longer than the block.
        let mac = hmac_sha256(
            &[0xaa; 131],
            b"Test Using Larger Than Block-Size Key - Hash Key First",
        );
        assert_eq!(
            hex(&mac),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn signature_header_signs_time_and_body() {
        let s =
            Secret::for_tests("00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff");
        let h = s.signature(1_765_000_000, br#"{"a":1}"#);
        assert!(h.starts_with("t=1765000000,v1="));
        assert_eq!(h.len(), "t=1765000000,v1=".len() + 64);
        assert!(s.verify(&h, br#"{"a":1}"#));
        assert!(!s.verify(&h, br#"{"a":2}"#));
        assert!(!s.verify(&h.replace("t=1765000000", "t=1765000001"), br#"{"a":1}"#));
        assert!(format!("{s:?}").contains("redacted"));
    }

    #[test]
    fn secret_is_created_once_and_private() {
        use std::os::unix::fs::PermissionsExt;
        let d = temp_dir().join("home");
        assert!(!secret_present(&d));
        let a = load_or_create_secret(&d).unwrap();
        let b = load_or_create_secret(&d).unwrap();
        assert_eq!(a, b);
        assert!(secret_present(&d));
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&secret_path(&d)), 0o600);
        assert_eq!(mode(&d), 0o700);
        let text = std::fs::read_to_string(secret_path(&d)).unwrap();
        assert_eq!(text.trim().len(), 64);
        std::fs::write(secret_path(&d), "nope").unwrap();
        assert!(load_or_create_secret(&d).is_err());
        let _ = std::fs::remove_dir_all(d.parent().unwrap());
    }

    #[test]
    fn config_is_strict_and_optional() {
        let d = temp_dir();
        assert_eq!(load_config(&d).unwrap(), None);
        std::fs::write(
            d.join(AGENT_JSON),
            r#"{"webhook_url":"https://example.invalid/hook"}"#,
        )
        .unwrap();
        let c = load_config(&d).unwrap().unwrap();
        assert_eq!(c.agent_name(), DEFAULT_AGENT_NAME);
        std::fs::write(
            d.join(AGENT_JSON),
            r#"{"webhook_url":"https://example.invalid/hook","agent_name":"Ada"}"#,
        )
        .unwrap();
        assert_eq!(load_config(&d).unwrap().unwrap().agent_name(), "Ada");
        for bad in [
            r#"{"webhook_url":"http://example.invalid/hook"}"#,
            r#"{"webhook_url":"https://example.invalid/hook","token":"x"}"#,
            r#"{"agent_name":"Ada"}"#,
            "not json",
        ] {
            std::fs::write(d.join(AGENT_JSON), bad).unwrap();
            let e = load_config(&d).unwrap_err().to_string();
            assert!(
                !e.contains("example.invalid"),
                "errors never echo the URL: {e}"
            );
        }
        for ok in [
            "http://127.0.0.1:8765/hook",
            "http://localhost/x",
            "https://a.example.invalid",
        ] {
            assert!(check_url(ok).is_ok(), "{ok}");
        }
        assert!(check_url("http://127.0.0.1.example.invalid/").is_err());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn request_ids_are_uuid_v4() {
        let a = new_request_id().unwrap();
        assert_eq!(a.len(), 36);
        assert_eq!(&a[14..15], "4");
        assert!("89ab".contains(&a[19..20]));
        assert_ne!(a, new_request_id().unwrap());
    }

    #[test]
    fn bodies_carry_exactly_their_kinds_fields() {
        let id = || "r1".to_owned();
        let mut b = RequestBody::new(id(), AgentKind::MarkRead);
        assert!(b.validate().is_err());
        b.mail_ids = vec!["m1".into(), "m2".into()];
        b.validate().unwrap();
        assert_eq!(
            String::from_utf8(b.to_bytes().unwrap()).unwrap(),
            r#"{"schema":"v1","request_id":"r1","kind":"mark_read","mail_ids":["m1","m2"]}"#
        );
        b.prompt = Some("x".into());
        assert!(b.validate().is_err());

        let mut f = RequestBody::new(id(), AgentKind::Fix);
        assert!(f.validate().is_err());
        f.item = Some(AgentItem {
            kind: AgentItemType::Issue,
            id: "i1".into(),
        });
        f.validate().unwrap();
        let v: serde_json::Value = serde_json::from_slice(&f.to_bytes().unwrap()).unwrap();
        assert_eq!(v["item"], serde_json::json!({"type": "issue", "id": "i1"}));

        let mut a = RequestBody::new(id(), AgentKind::Approve);
        a.approve = Some(Approve {
            action_id: "a1".into(),
            kind: "reply_mail".into(),
            params: None,
            inputs: Default::default(),
            matter_id: None,
            request_id: Some("fix-1".into()),
            action: None,
            edited_text: Some("Hi".into()),
            edited_fields: Default::default(),
            note: None,
        });
        a.validate().unwrap();
        // Without a stored action the body still says so explicitly.
        let v: serde_json::Value = serde_json::from_slice(&a.to_bytes().unwrap()).unwrap();
        assert!(v["approve"]["action"].is_null());
        assert!(v["approve"].as_object().unwrap().contains_key("action"));
        let mut d = RequestBody::new(id(), AgentKind::Dismiss);
        d.dismiss = Some(Dismiss {
            action_id: None,
            request_id: Some("fix-1".into()),
            matter_id: None,
            comment: None,
        });
        d.validate().unwrap();
        let mut r = RequestBody::new(id(), AgentKind::DraftReply);
        r.mail_id = Some("m1".into());
        r.thread_id = Some("t1".into());
        r.validate().unwrap();
        let mut act = RequestBody::new(id(), AgentKind::Act);
        act.item = Some(AgentItem {
            kind: AgentItemType::Arc,
            id: "proj-1".into(),
        });
        assert!(act.validate().is_err(), "act needs what the user typed");
        act.prompt = Some("Ask the installer for a new date".into());
        act.validate().unwrap();
        act.mail_ids = vec!["m1".into()];
        assert!(act.validate().is_err());
        let mut q = RequestBody::new(id(), AgentKind::Ask);
        q.prompt = Some("  ".into());
        assert!(q.validate().is_err());
        // Unknown fields are rejected when reading a body back.
        assert!(
            serde_json::from_str::<RequestBody>(
                r#"{"schema":"v1","request_id":"r","kind":"ask","prompt":"x","extra":1}"#
            )
            .is_err()
        );
    }
}
