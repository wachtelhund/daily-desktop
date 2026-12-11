//! The user's agent: Nod's AI features (reply drafts, "Fix", "Let AI fix it", ask) and
//! read/unread sync go to the user's own agent over a signed webhook. Owner: dd-link.
//!
//! App API (for the views):
//! - [`request`] queues a request in the persistent outbox and returns its `request_id`;
//! - [`mark`] queues read/unread marks (coalesced, last wins, sent in batches every ~5 s);
//! - [`pending`] tells where a request is (queued, delivered, retrying, answered) and carries
//!   the agent's result once `nod ingest agent` delivered it;
//! - [`agent_name`] / [`configured`] for "<agent_name> is drafting…" and "Connect your agent".
//!
//! Live updates arrive on the bus as `SyncEvent::AgentRequest` (delivery state) and
//! `SyncEvent::AgentResult` (the answer, merged over earlier pushes).
//!
//! The worker thread ([`run`]) delivers due requests: HTTPS POST with the signature header
//! (`daily_agentlink::webhook`), 2xx = delivered, otherwise exponential backoff capped at
//! 5 minutes. Without `~/.nod/agent.json` requests wait (state `not_configured`) and go out
//! as soon as it appears. The URL and the secret never reach logs, errors or argv.

// The request API is called by the views (mail reader, Fix cards, AI panel) on the UI branches.
#![allow(
    dead_code,
    reason = "app API for the views; used once the UI branches land"
)]

use chrono::{DateTime, Utc};
use daily_agentlink::webhook::{self, AgentConfig, RequestBody};
use daily_connection::{Connection, SecretStore, transport::Header};
use daily_core::matters::{
    ActivityCounts, ActivityEntry, ActivityState, Matter, MatterRef, MatterState,
};
use daily_core::{
    AgentDelivery, AgentItem, AgentItemType, AgentKind, AgentResult, Error, Result, SyncEvent,
};
use daily_store::{OutboxEntry, Store};
use serde_json::{Value, json};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

/// Marks are sent at most this often (seconds).
pub const MARK_FLUSH_SECS: i64 = 5;
/// A mark waits this long for more marks before a flush (seconds).
const MARK_SETTLE_SECS: i64 = 1;
/// First retry delay; doubles per failed attempt up to [`MAX_BACKOFF_SECS`].
const FIRST_BACKOFF_SECS: i64 = 5;
pub const MAX_BACKOFF_SECS: i64 = 300;
/// Delivered requests are kept this long (for `pending` and status), then pruned.
const KEEP_DELIVERED_SECS: i64 = 7 * 24 * 3600;

/// A request the views make.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// A free question, or "Let AI fix it" from the AI panel.
    Ask {
        prompt: String,
        item: Option<AgentItem>,
    },
    /// Draft a reply to a mail (optionally following what the user typed).
    DraftReply {
        mail_id: String,
        thread_id: Option<String>,
        instruction: Option<String>,
    },
    /// "Fix" on any item: the agent answers with a proposal.
    Fix {
        item: AgentItem,
        prompt: Option<String>,
    },
    /// "Act" on any item: what the user typed; answered with a proposal like `fix`.
    Act { item: AgentItem, prompt: String },
    /// "Sync now" (use [`sync_now`]: it enforces one at a time and the 2-minute spacing).
    Sync,
    /// "Do it for me" on a matter (`step_id: None`) or one of its steps.
    DoIt {
        matter: MatterRef,
        prompt: Option<String>,
        /// The steps to do (selected, or all not done); empty = none named.
        step_ids: Vec<String>,
    },
    /// Approve one action of a proposal (`request_id` = the fix request).
    Approve {
        request_id: String,
        action_id: String,
        edited_text: Option<String>,
    },
    /// Dismiss a proposal (`action_id: None`) or one action, with the user's optional "why not".
    Dismiss {
        request_id: String,
        action_id: Option<String>,
        comment: Option<String>,
    },
    /// Approve an agent-defined action (v0.5.3) of a proposal or a matter, with the final field
    /// values by name (missing ones keep the action's own `value`).
    ApproveAction {
        owner: ActionOwner,
        action_id: String,
        inputs: std::collections::BTreeMap<String, String>,
    },
    /// Dismiss one action of a matter (optional comment).
    DismissMatterAction {
        matter_id: String,
        action_id: String,
        comment: Option<String>,
    },
    /// "Ask for changes" on a proposal (v0.10.10): an `act` on `item` asking for a revised
    /// proposal; the prompt carries the original proposal and the instruction (see
    /// [`crate::revise`]). The proposal is marked superseded, not dismissed.
    AskChanges {
        item: AgentItem,
        owner: ActionOwner,
        action_id: String,
        instruction: String,
    },
}

/// Where an action lives: the proposal of a fix/act/do_it request, or a matter's `actions[]`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ActionOwner {
    Request(String),
    Matter(String),
}

impl Request {
    pub fn kind(&self) -> AgentKind {
        match self {
            Self::Ask { .. } => AgentKind::Ask,
            Self::DraftReply { .. } => AgentKind::DraftReply,
            Self::Fix { .. } => AgentKind::Fix,
            Self::Act { .. } | Self::AskChanges { .. } => AgentKind::Act,
            Self::DoIt { .. } => AgentKind::DoIt,
            Self::Sync => AgentKind::Sync,
            Self::Approve { .. } | Self::ApproveAction { .. } => AgentKind::Approve,
            Self::Dismiss { .. } | Self::DismissMatterAction { .. } => AgentKind::Dismiss,
        }
    }

    pub(crate) fn into_body(self, request_id: String) -> RequestBody {
        let mut b = RequestBody::new(request_id, self.kind());
        match self {
            Self::Ask { prompt, item } => {
                b.prompt = Some(prompt);
                b.item = item;
            }
            Self::DraftReply {
                mail_id,
                thread_id,
                instruction,
            } => {
                b.mail_id = Some(mail_id);
                b.thread_id = thread_id;
                b.instruction = instruction.filter(|i| !i.trim().is_empty());
            }
            Self::Fix { item, prompt } => {
                b.item = Some(item);
                b.prompt = prompt.filter(|p| !p.trim().is_empty());
            }
            Self::Act { item, prompt } => {
                b.item = Some(item);
                b.prompt = Some(prompt);
            }
            // The full prompt (with the proposal) is written by `request_in`.
            Self::AskChanges {
                item, instruction, ..
            } => {
                b.item = Some(item);
                b.prompt = Some(instruction);
            }
            Self::Sync => b.scope = Some("all".into()),
            Self::DoIt {
                matter,
                prompt,
                step_ids,
            } => {
                b.matter = Some(matter);
                b.prompt = prompt.filter(|p| !p.trim().is_empty());
                b.params = (!step_ids.is_empty()).then_some(webhook::RequestParams { step_ids });
            }
            Self::Approve {
                request_id,
                action_id,
                edited_text,
            } => {
                // kind, params, inputs, matter_id and action are filled in from the stored action
                // by `request_in`.
                b.approve = Some(webhook::Approve {
                    action_id,
                    kind: String::new(),
                    params: None,
                    inputs: Default::default(),
                    matter_id: None,
                    request_id: Some(request_id),
                    action: None,
                    edited_text,
                    edited_fields: Default::default(),
                    note: None,
                });
            }
            Self::ApproveAction {
                owner,
                action_id,
                inputs,
            } => {
                let (request_id, matter_id) = match owner {
                    ActionOwner::Request(r) => (Some(r), None),
                    ActionOwner::Matter(m) => (None, Some(m)),
                };
                b.approve = Some(webhook::Approve {
                    action_id,
                    kind: String::new(),
                    params: None,
                    inputs: inputs
                        .into_iter()
                        .map(|(k, v)| (k, Value::String(v)))
                        .collect(),
                    matter_id,
                    request_id,
                    action: None,
                    edited_text: None,
                    edited_fields: Default::default(),
                    note: None,
                });
            }
            Self::Dismiss {
                request_id,
                action_id,
                comment,
            } => {
                b.dismiss = Some(webhook::Dismiss {
                    action_id,
                    request_id: Some(request_id),
                    matter_id: None,
                    comment: clean_comment(comment),
                });
            }
            Self::DismissMatterAction {
                matter_id,
                action_id,
                comment,
            } => {
                b.dismiss = Some(webhook::Dismiss {
                    action_id: Some(action_id),
                    request_id: None,
                    matter_id: Some(matter_id),
                    comment: clean_comment(comment),
                });
            }
        }
        b
    }
}

/// Where a request is, and the agent's answer once it arrived.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub request_id: String,
    pub kind: AgentKind,
    pub created_at: DateTime<Utc>,
    pub delivery: AgentDelivery,
    pub result: Option<AgentResult>,
}

// ---------------------------------------------------------------------------
// Config
// ---------------------------------------------------------------------------

/// `~/.nod` (or `NOD_HOME`, or the old `DAILY_HOME`).
pub fn dir() -> PathBuf {
    daily_agentlink::setup_dir()
}

/// The agent config, if present and valid.
pub fn config() -> Option<AgentConfig> {
    connection().map(|c| c.agent_config())
}

/// The connection (URL, name, auth mode; the secret is in the Keychain). Owner: daily-update.
pub fn connection() -> Option<Connection> {
    daily_connection::load(&dir()).ok().flatten()
}

/// Where the connection secret is kept: the Keychain (an in-memory store in unit tests).
pub fn secret_store() -> Box<dyn SecretStore> {
    #[cfg(test)]
    return Box::new(daily_connection::MemoryStore::default());
    #[cfg(not(test))]
    {
        // Debug builds only: scripts/connection-e2e.sh points this at a stub `security`.
        #[cfg(debug_assertions)]
        if let Some(p) = std::env::var_os("NOD_SECURITY_BIN") {
            return Box::new(daily_connection::SecurityCli {
                program: p.into(),
                ..Default::default()
            });
        }
        Box::new(daily_connection::SecurityCli::default())
    }
}

/// Is an agent configured? (Otherwise the views show "Connect your agent".)
pub fn configured() -> bool {
    config().is_some()
}

/// The webhook is set up and can sign: a valid `agent.json` in the Nod home (`~/.nod`, or
/// `NOD_HOME`) and its secret in the Keychain (or a 0.5.x secret file not migrated yet). A
/// Keychain that cannot be asked right now (locked) counts as configured: the connection exists.
pub fn webhook_configured_in(dir: &std::path::Path, secrets: &dyn SecretStore) -> bool {
    use daily_connection::SecretState as S;
    daily_connection::load(dir).ok().flatten().is_some()
        && matches!(
            daily_connection::secret_state(dir, secrets),
            S::Keychain | S::FileMigrationPending | S::KeychainUnavailable
        )
}

/// [`webhook_configured_in`] for the app (Nod home + the Keychain).
pub fn webhook_configured() -> bool {
    webhook_configured_in(&dir(), secret_store().as_ref())
}

/// The agent's display name ("your agent" when not set).
pub fn agent_name() -> String {
    config().map_or_else(
        || webhook::DEFAULT_AGENT_NAME.to_owned(),
        |c| c.agent_name().to_owned(),
    )
}

// ---------------------------------------------------------------------------
// The API the views call
// ---------------------------------------------------------------------------

static WAKE: OnceLock<Mutex<Option<Sender<()>>>> = OnceLock::new();

/// Nudge the worker (a new request, or a mark to flush).
fn wake() {
    if let Some(m) = WAKE.get()
        && let Ok(g) = m.lock()
        && let Some(tx) = g.as_ref()
    {
        let _ = tx.send(());
    }
}

fn open() -> Result<Store> {
    Store::open(&daily_store::default_path())
}

/// Queue a request for the agent; returns its `request_id` at once (delivery is async).
pub fn request(req: Request) -> Result<String> {
    let id = request_in(&open()?, req, Utc::now())?;
    wake();
    Ok(id)
}

/// Queue read (`true`) or unread marks. Coalesced per mail (last wins) and sent in batches.
pub fn mark(mail_ids: &[String], read: bool) -> Result<()> {
    mark_in(&open()?, mail_ids, read, Utc::now())?;
    wake();
    Ok(())
}

/// Where a request is, with the result when it arrived. `None` for unknown ids.
pub fn pending(request_id: &str) -> Option<Pending> {
    pending_in(&open().ok()?, request_id, configured())
}

pub fn request_in(store: &Store, req: Request, now: DateTime<Utc>) -> Result<String> {
    let id = webhook::new_request_id()?;
    let kind = req.kind();
    let title = title_for(store, &req);
    let revise = crate::revise::Ask::of(&req);
    let mut body = req.into_body(id.clone());
    if let Some(r) = &revise {
        body.prompt = Some(r.prompt(store));
    }
    body.title = Some(title.clone());
    if let Some(a) = body.approve.as_mut() {
        fill_approve(store, a)?;
    }
    // A dismiss names the matter of what it dismisses, and tells the matter's chat.
    let mut dismiss_turn = None;
    if let Some(d) = body.dismiss.as_mut() {
        if d.matter_id.is_none()
            && let Some(rid) = &d.request_id
        {
            d.matter_id = stored_result(store, rid)
                .and_then(|r| r.matter_id)
                .or_else(|| {
                    store
                        .outbox_get(rid)
                        .ok()
                        .flatten()
                        .and_then(|e| matter_of(&e))
                });
        }
        if let (Some(m), Some(aid)) = (&d.matter_id, &d.action_id) {
            let owner = owner_of(d.request_id.as_ref(), d.matter_id.as_ref());
            let label = owner
                .and_then(|o| find_action(store, &o, aid))
                .map_or_else(|| aid.clone(), |a| a.label);
            let text = match &d.comment {
                Some(c) => format!("Dismissed \"{label}\": {c}"),
                None => format!("Dismissed \"{label}\""),
            };
            dismiss_turn = Some((m.clone(), text));
        }
    }
    // A request about a matter carries its memory; act on a matter is a chat and also sends
    // the conversation so far (the new message only in prompt).
    let concerns = match kind {
        AgentKind::Act | AgentKind::Ask | AgentKind::Fix => body
            .item
            .as_ref()
            .filter(|i| i.kind == AgentItemType::Matter)
            .map(|i| i.id.clone()),
        AgentKind::DoIt => body.matter.as_ref().map(|m| m.id.clone()),
        _ => None,
    };
    if let Some(m) = &concerns {
        body.matter_id = Some(m.clone());
        body.memory = Some(crate::memory::memory_for_request(m)?);
        if kind == AgentKind::Act {
            body.thread = Some(crate::memory::thread_for_request(m)?);
        }
        if matches!(kind, AgentKind::Act | AgentKind::DoIt) {
            let p = previous_dismissed(store, m, now);
            body.previous_dismissed = (!p.is_empty()).then_some(p);
        }
    }
    let matter_act = concerns.filter(|_| kind == AgentKind::Act);
    // The user's side of the turn: the message (act) or what was asked for (do_it).
    let user_turn = match (&matter_act, &body.matter) {
        (Some(m), _) if revise.is_some() => Some((
            m.clone(),
            revise.as_ref().map(|r| r.turn()).unwrap_or_default(),
        )),
        (Some(m), _) => Some((m.clone(), body.prompt.clone().unwrap_or_default())),
        (None, Some(m)) if kind == AgentKind::DoIt => Some((
            m.id.clone(),
            match &body.prompt {
                Some(p) => format!("{title}\n{p}"),
                None => title.clone(),
            },
        )),
        _ => None,
    };
    let optimistic_body =
        matches!(kind, AgentKind::Approve | AgentKind::Dismiss).then(|| body.clone());
    push_body(store, &id, kind, body, title, now)?;
    if let Some((m, text)) = user_turn.or(dismiss_turn) {
        crate::memory::add_user(&m, &id, &text, now)?;
    }
    if let Some(b) = optimistic_body {
        optimistic(store, &b, now)?;
    }
    if let Some(r) = &revise {
        r.supersede(store, now)?;
    }
    Ok(id)
}

/// Send the next message of a matter's Act chat. Returns the request id; the thread
/// ([`thread`]) has the user turn at once and the agent turn as results arrive
/// (re-read it on `SyncEvent::AgentResult` / `AgentRequest`).
pub fn send_act(matter_id: &str, text: &str) -> Result<String> {
    request(Request::Act {
        item: AgentItem {
            kind: AgentItemType::Matter,
            id: matter_id.to_owned(),
        },
        prompt: text.to_owned(),
    })
}

/// The chat of a matter, oldest first.
pub fn thread(matter_id: &str) -> Vec<daily_core::matters::Turn> {
    crate::memory::thread(matter_id)
}

/// The decisions and facts of a matter (all, newest last). Edit them with
/// `crate::memory::{add_decision, add_fact, edit_decision, edit_fact, delete}`.
pub fn memory(matter_id: &str) -> Result<daily_core::matters::Memory> {
    crate::memory::memory(matter_id)
}

/// Keep the matter's chat in step with a result of an act/do_it on it (best effort: the chat is
/// a view of the result, never a reason to reject it).
pub fn note_thread(r: &AgentResult) {
    if matches!(r.kind, AgentKind::Act | AgentKind::DoIt)
        && let Some(m) = r.matter_id.as_deref()
    {
        let _ = crate::memory::upsert_agent(m, r);
    }
}

pub(crate) fn push_body(
    store: &Store,
    id: &str,
    kind: AgentKind,
    body: RequestBody,
    title: String,
    now: DateTime<Utc>,
) -> Result<()> {
    let mut body = body;
    body.preferences = Some(crate::preferences::load());
    body.validate()?;
    store.outbox_push(&OutboxEntry {
        request_id: id.to_owned(),
        kind: kind.as_str().to_owned(),
        body: String::from_utf8(body.to_bytes()?).map_err(|e| Error::Parse(e.to_string()))?,
        created_at: now.timestamp(),
        attempts: 0,
        next_attempt_at: now.timestamp(),
        delivered_at: None,
        last_error: None,
        title,
        seen_at: None,
    })?;
    Ok(())
}

/// A dismiss comment: trimmed, at most 500 characters, `None` when empty.
fn clean_comment(c: Option<String>) -> Option<String> {
    c.map(|c| {
        c.trim()
            .chars()
            .take(webhook::MAX_DISMISS_COMMENT)
            .collect::<String>()
    })
    .filter(|c| !c.is_empty())
}

/// Actions the user dismissed on `matter_id` in the last 7 days (newest last, at most 20), with
/// their comments: sent as `previous_dismissed` so the agent proposes something new.
pub fn previous_dismissed(
    store: &Store,
    matter_id: &str,
    now: DateTime<Utc>,
) -> Vec<webhook::PreviousDismissed> {
    let Ok(recent) = store.outbox_recent(now.timestamp() - 7 * 24 * 3600, 500) else {
        return Vec::new();
    };
    // (proposal, action) -> (when dismissed, comment), from the dismiss requests.
    type Said = (i64, Option<String>);
    let mut said: std::collections::HashMap<(String, String), Said> = Default::default();
    let mut whole: std::collections::HashMap<String, Said> = Default::default();
    for e in &recent {
        let Some(d) = serde_json::from_str::<RequestBody>(&e.body)
            .ok()
            .and_then(|b| b.dismiss)
        else {
            continue;
        };
        let Some(rid) = d.request_id else { continue };
        match d.action_id {
            Some(a) => {
                said.insert((rid, a), (e.created_at, d.comment));
            }
            None => {
                whole.insert(rid, (e.created_at, d.comment));
            }
        }
    }
    let mut out: Vec<(i64, webhook::PreviousDismissed)> = Vec::new();
    for e in &recent {
        if !kind_of(e).is_some_and(AgentKind::proposes) {
            continue;
        }
        let Some(r) = stored_result(store, &e.request_id) else {
            continue;
        };
        if r.matter_id.clone().or_else(|| matter_of(e)).as_deref() != Some(matter_id) {
            continue;
        }
        for a in r.proposal.iter().flat_map(|p| &p.actions) {
            if a.status != daily_core::ActionStatus::Dismissed {
                continue;
            }
            let (at, comment) = said
                .get(&(e.request_id.clone(), a.action_id.clone()))
                .or_else(|| whole.get(&e.request_id))
                .cloned()
                .unwrap_or((r.received_at.timestamp(), None));
            out.push((
                at,
                webhook::PreviousDismissed {
                    proposal_id: e.request_id.clone(),
                    action_id: a.action_id.clone(),
                    comment,
                },
            ));
        }
    }
    out.sort_by_key(|x| x.0);
    let skip = out.len().saturating_sub(webhook::MAX_PREVIOUS_DISMISSED);
    out.into_iter().skip(skip).map(|x| x.1).collect()
}

/// An action by owner and id (legacy ones normalized).
pub fn find_action(
    store: &Store,
    owner: &ActionOwner,
    action_id: &str,
) -> Option<daily_core::ProposalAction> {
    let list = match owner {
        ActionOwner::Request(r) => stored_result(store, r)?.proposal?.actions,
        ActionOwner::Matter(m) => {
            store
                .get_many::<daily_core::matters::Matter>(&[m.as_str()])
                .ok()?
                .pop()?
                .actions
        }
    };
    list.into_iter().find(|a| a.action_id == action_id)
}

/// The full action object for `approve.action`: what the agent sent, verbatim (incl. `params`
/// or `exec`, minus status/link/error). For results stored before Nod kept that, the typed
/// fields.
pub fn action_object(a: &daily_core::ProposalAction) -> Option<Value> {
    if let Some(w) = a.wire.as_ref().filter(|w| w.len() > 1) {
        return Some(Value::Object(w.clone()));
    }
    let mut v = serde_json::to_value(a).ok()?;
    let o = v.as_object_mut()?;
    for k in [
        "status",
        "link",
        "error",
        "error_code",
        "wire",
        "reply_guard",
        "changes_asked",
    ] {
        o.remove(k);
    }
    Some(v)
}

/// The stored action as `approve.action` (`None`, sent as `null`, when unknown).
pub fn stored_action(store: &Store, request_id: &str, action_id: &str) -> Option<Value> {
    action_object(&find_action(
        store,
        &ActionOwner::Request(request_id.to_owned()),
        action_id,
    )?)
}

/// Complete an approve body from the stored action: `kind`, `params` (unchanged), `inputs`
/// (the fields' values, overridden by what the user typed; legacy `edited_text` is the body),
/// `matter_id` and `action`. Refuses a legacy reply the user already sent ("Already replied")
/// and an empty required field.
fn fill_approve(store: &Store, a: &mut webhook::Approve) -> Result<()> {
    let owner = match (&a.request_id, &a.matter_id) {
        (Some(r), _) => ActionOwner::Request(r.clone()),
        (None, Some(m)) => ActionOwner::Matter(m.clone()),
        (None, None) => return Err(Error::Command("Nothing to approve.".into())),
    };
    if let ActionOwner::Request(rid) = &owner
        && let Some(mut r) = stored_result(store, rid)
    {
        apply_reply_guards(store, &crate::providers::mail_me(store), &mut r);
        let guard = r.proposal.as_ref().and_then(|p| {
            p.actions
                .iter()
                .find(|x| x.action_id == a.action_id)
                .and_then(|x| x.reply_guard)
        });
        if let Some(g) = guard {
            return Err(Error::Command(format!("Already replied: {}", g.reason())));
        }
        if a.matter_id.is_none() {
            a.matter_id = r.matter_id.or_else(|| {
                store
                    .outbox_get(rid)
                    .ok()
                    .flatten()
                    .and_then(|e| matter_of(&e))
            });
        }
    }
    let Some(x) = find_action(store, &owner, &a.action_id) else {
        if matches!(owner, ActionOwner::Matter(_)) {
            return Err(Error::Command(
                "That action is no longer on the matter.".into(),
            ));
        }
        return Ok(());
    };
    a.kind = x.kind.clone();
    a.params = x.params.clone();
    let mut inputs = x.default_inputs();
    if let Some(t) = &a.edited_text {
        inputs.insert("body".into(), Value::String(t.clone()));
    }
    for (k, v) in std::mem::take(&mut a.inputs) {
        inputs.insert(k, v);
    }
    inputs.retain(|k, _| x.fields.iter().any(|f| &f.name == k));
    for f in x.fields.iter().filter(|f| f.required) {
        if inputs
            .get(&f.name)
            .and_then(Value::as_str)
            .is_none_or(|v| v.trim().is_empty())
        {
            return Err(Error::Command(format!("Fill in {} first.", f.label)));
        }
    }
    if x.legacy_type.is_some() {
        // Legacy agents read the edited body from edited_text.
        let body = inputs.get("body").and_then(Value::as_str);
        if a.edited_text.is_none() && body.is_some() && body != x.editable_text.as_deref() {
            a.edited_text = body.map(str::to_owned);
        }
    } else {
        a.edited_text = None;
    }
    (a.edited_fields, a.note) = edited_fields(&x, &inputs);
    a.inputs = inputs;
    a.action = action_object(&x);
    Ok(())
}

/// v0.10.4: the inputs the user changed from the agent's draft (`approve.edited_fields`), and
/// the same in plain words (`approve.note`). Both empty when nothing was edited, so an
/// unedited approve is unchanged.
fn edited_fields(
    x: &daily_core::ProposalAction,
    inputs: &serde_json::Map<String, Value>,
) -> (serde_json::Map<String, Value>, Option<String>) {
    let mut edited = serde_json::Map::new();
    let mut names = Vec::new();
    for f in &x.fields {
        if let Some(v) = inputs.get(&f.name)
            && v.as_str() != Some(f.value.as_str())
        {
            edited.insert(f.name.clone(), v.clone());
            let label = if f.label.trim().is_empty() {
                &f.name
            } else {
                &f.label
            };
            names.push(format!("{label} ({})", f.name));
        }
    }
    let note = (!names.is_empty()).then(|| {
        format!(
            "The user edited {} before approving. Use the text in approve.edited_fields \
             verbatim (the same as in approve.inputs), not your original draft.",
            names.join(", ")
        )
    });
    (edited, note)
}

// ---------------------------------------------------------------------------
// Reply dedupe guard (v0.4.0): never propose a reply the user already sent
// ---------------------------------------------------------------------------

/// The newest known message of the thread a reply/send action is about: `exec.thread_id`, else
/// the thread of the action's target mail or the request's mail.
fn thread_latest(
    store: &Store,
    r: &AgentResult,
    a: &daily_core::ProposalAction,
) -> Option<daily_core::MailItem> {
    let mail_ref = |it: &Option<AgentItem>| {
        it.as_ref()
            .filter(|i| i.kind == AgentItemType::Mail)
            .map(|i| i.id.clone())
    };
    let mail = mail_ref(&a.target)
        .or_else(|| mail_ref(&r.item))
        .and_then(|id| {
            store
                .get_many::<daily_core::MailItem>(&[id.as_str()])
                .ok()?
                .pop()
        });
    let thread = a
        .exec
        .as_ref()
        .and_then(|e| e.get("thread_id"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| mail.as_ref().and_then(|m| m.thread_id.clone()));
    let latest = thread.and_then(|t| store.latest_in_thread(&t).ok().flatten());
    match (latest, mail) {
        (Some(l), Some(m)) => Some(if m.received > l.received { m } else { l }),
        (l, m) => l.or(m),
    }
}

/// Recompute "Already replied" on the proposed reply/send actions of `r` (`me` = the user's
/// addresses). Returns whether anything changed.
pub fn apply_reply_guards(store: &Store, me: &[String], r: &mut AgentResult) -> bool {
    let Some(p) = r.proposal.as_ref() else {
        return false;
    };
    let at = p.proposed_at.unwrap_or(r.received_at);
    let guards: Vec<Option<daily_core::ReplyGuard>> = p
        .actions
        .iter()
        .map(|a| {
            // The legacy "Already replied" guard: legacy reply/send mail actions only.
            if a.legacy_type
                .is_some_and(daily_core::ProposalActionType::replies)
                && a.status == daily_core::ActionStatus::Proposed
            {
                daily_core::ReplyGuard::check(thread_latest(store, r, a).as_ref(), me, at)
            } else {
                a.reply_guard
            }
        })
        .collect();
    let mut changed = false;
    if let Some(p) = r.proposal.as_mut() {
        for (a, g) in p.actions.iter_mut().zip(guards) {
            if a.reply_guard != g {
                a.reply_guard = g;
                changed = true;
            }
        }
    }
    changed
}

/// Recheck the last week's proposals after new mail (or a new "me" list): store and return the
/// results whose guard changed, and record them as an agent push so the open app hears it.
pub fn refresh_reply_guards(store: &Store, now: DateTime<Utc>) -> Result<Vec<AgentResult>> {
    let me = crate::providers::mail_me(store);
    let mut out = Vec::new();
    for j in store.agent_results_since(now.timestamp() - 7 * 24 * 3600)? {
        let Ok(mut r) = serde_json::from_str::<AgentResult>(&j) else {
            continue;
        };
        if r.proposal.is_none() {
            continue;
        }
        if apply_reply_guards(store, &me, &mut r) {
            store.put_agent_result(
                &r.request_id,
                &serde_json::to_string(&r)?,
                r.received_at.timestamp(),
            )?;
            out.push(r);
        }
    }
    if !out.is_empty() {
        // pid 0: never "ours", so the open app's watcher re-reads these results whichever
        // process changed them (re-emitting a result is idempotent).
        let push = crate::ingest::AgentPush {
            at: now,
            writer_pid: 0,
            request_ids: out.iter().map(|r| r.request_id.clone()).collect(),
        };
        store.set_kv(
            crate::ingest::AGENT_PUSH_KEY,
            &serde_json::to_string(&push)?,
        )?;
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// "Sync now" (v0.4.1): ask the agent to refresh everything it feeds Nod
// ---------------------------------------------------------------------------

/// The title of every sync request.
pub const SYNC_TITLE: &str = "Syncing everything";
/// At most one sync request per this many seconds (persisted across restarts).
pub const SYNC_MIN_INTERVAL_SECS: i64 = 120;
/// A sync the agent never answered stops blocking new ones after this long, and shows as
/// "No answer" (v0.8.0: 2 minutes, the button's timeout; was 30 min).
pub const SYNC_STALE_SECS: i64 = 120;
/// kv: the last sync request `{request_id, at}`.
const SYNC_KEY: &str = "agent.sync.last";

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct LastSync {
    request_id: String,
    at: DateTime<Utc>,
}

/// Why [`sync_now`] did not send a new request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncRefused {
    /// A sync is still running (no done/failed result yet): `request_id` started at `since`.
    InFlight {
        request_id: String,
        since: DateTime<Utc>,
    },
    /// The last sync started less than 2 minutes ago; try again at `retry_at`.
    TooSoon {
        request_id: String,
        since: DateTime<Utc>,
        retry_at: DateTime<Utc>,
    },
    /// The store or the request could not be written.
    Error(String),
}

impl std::fmt::Display for SyncRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InFlight { since, .. } => write!(f, "a sync is already running (since {since})"),
            Self::TooSoon { retry_at, .. } => {
                write!(f, "synced moments ago; try again at {retry_at}")
            }
            Self::Error(e) => write!(f, "{e}"),
        }
    }
}

impl From<Error> for SyncRefused {
    fn from(e: Error) -> Self {
        Self::Error(e.to_string())
    }
}

/// Is a sync request still running at `now` (delivered or not, no done/failed result yet)?
fn sync_in_flight(store: &Store, last: &LastSync, now: DateTime<Utc>) -> bool {
    if (now - last.at).num_seconds() >= SYNC_STALE_SECS {
        return false;
    }
    if store.outbox_get(&last.request_id).ok().flatten().is_none() {
        return false;
    }
    !stored_result(store, &last.request_id).is_some_and(|r| r.status.is_final())
}

/// [`sync_now`] on `store` at `now`.
pub fn sync_now_in(store: &Store, now: DateTime<Utc>) -> std::result::Result<String, SyncRefused> {
    let last: Option<LastSync> = store
        .get_kv(SYNC_KEY)?
        .and_then(|j| serde_json::from_str(&j).ok());
    if let Some(l) = &last {
        if sync_in_flight(store, l, now) {
            return Err(SyncRefused::InFlight {
                request_id: l.request_id.clone(),
                since: l.at,
            });
        }
        let retry_at = l.at + chrono::Duration::seconds(SYNC_MIN_INTERVAL_SECS);
        if now < retry_at {
            return Err(SyncRefused::TooSoon {
                request_id: l.request_id.clone(),
                since: l.at,
                retry_at,
            });
        }
    }
    let id = request_in(store, Request::Sync, now)?;
    store.set_kv(
        SYNC_KEY,
        &serde_json::to_string(&LastSync {
            request_id: id.clone(),
            at: now,
        })
        .map_err(Error::from)?,
    )?;
    Ok(id)
}

/// "Sync now": send `{kind: "sync", scope: "all"}` to the agent. At most one in flight and at
/// most one per [`SYNC_MIN_INTERVAL_SECS`]; the activity entry stays running until the agent
/// reports done or failed.
pub fn sync_now() -> std::result::Result<String, SyncRefused> {
    let id = sync_now_in(&open()?, Utc::now())?;
    wake();
    Ok(id)
}

// ---------------------------------------------------------------------------
// v0.5.0 bugs: live action states from both sources, optimistic approve/dismiss,
// matter progress, reopen-existing, sync state, visible ingest warnings
// ---------------------------------------------------------------------------

/// Record changed results so the open app re-reads them whichever process wrote them
/// (pid 0 is never "ours"; re-emitting a result is idempotent).
pub(crate) fn announce(store: &Store, ids: Vec<String>, now: DateTime<Utc>) -> Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let push = crate::ingest::AgentPush {
        at: now,
        writer_pid: 0,
        request_ids: ids,
    };
    store.set_kv(
        crate::ingest::AGENT_PUSH_KEY,
        &serde_json::to_string(&push)?,
    )?;
    Ok(())
}

/// What a local status change touched.
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(
    clippy::large_enum_variant,
    reason = "short-lived, one per approve/dismiss result"
)]
pub enum Moved {
    /// A proposal (stored with its result).
    Result(AgentResult),
    /// A matter's own actions.
    Matter(Box<daily_core::matters::Matter>),
}

/// The owner of the action an approve/dismiss body is about.
fn owner_of(request_id: Option<&String>, matter_id: Option<&String>) -> Option<ActionOwner> {
    match (request_id, matter_id) {
        (Some(r), _) => Some(ActionOwner::Request(r.clone())),
        (None, Some(m)) => Some(ActionOwner::Matter(m.clone())),
        _ => None,
    }
}

/// Set actions of `owner` (`action_id: None` = every action) with `f(current) -> Option<new>`.
/// Stores the proposal or matter and returns it if anything changed.
pub(crate) fn update_actions(
    store: &Store,
    owner: &ActionOwner,
    action_id: Option<&str>,
    now: DateTime<Utc>,
    f: impl Fn(&daily_core::ProposalAction) -> Option<daily_core::ProposalAction>,
) -> Result<Option<Moved>> {
    let apply = |list: &mut Vec<daily_core::ProposalAction>| {
        let mut changed = false;
        for a in list.iter_mut() {
            if action_id.is_some_and(|id| id != a.action_id) {
                continue;
            }
            if let Some(n) = f(a)
                && n != *a
            {
                *a = n;
                changed = true;
            }
        }
        changed
    };
    match owner {
        ActionOwner::Request(request_id) => {
            let Some(mut r) = stored_result(store, request_id) else {
                return Ok(None);
            };
            let Some(p) = r.proposal.as_mut() else {
                return Ok(None);
            };
            if !apply(&mut p.actions) {
                return Ok(None);
            }
            store.put_agent_result(
                request_id,
                &serde_json::to_string(&r)?,
                r.received_at.timestamp(),
            )?;
            Ok(Some(Moved::Result(r)))
        }
        ActionOwner::Matter(matter_id) => {
            let Some(mut m) = store
                .get_many::<daily_core::matters::Matter>(&[matter_id.as_str()])?
                .pop()
            else {
                return Ok(None);
            };
            if !apply(&mut m.actions) {
                return Ok(None);
            }
            store.upsert_shared(std::slice::from_ref(&m))?;
            announce_matters(store, now)?;
            let mut v = vec![m];
            store.apply_step_ticks(&mut v)?;
            Ok(v.pop().map(|m| Moved::Matter(Box::new(m))))
        }
    }
}

/// Tell the app's watcher that matters changed (re-read by every process).
fn announce_matters(store: &Store, now: DateTime<Utc>) -> Result<()> {
    store.set_kv(
        crate::ingest::MATTERS_PUSH_KEY,
        &serde_json::to_string(&crate::ingest::MattersPush {
            at: now,
            writer_pid: 0,
            total: store.count(daily_store::Collection::Matters)?,
        })?,
    )
}

/// Approve / Dismiss pressed: show it at once (persisted), on a proposal or a matter action.
/// Approve sets the action `approved` (from proposed or failed); Dismiss sets it, or every
/// proposed action, `dismissed`. A later agent status wins, except nothing goes back to `proposed`.
fn optimistic(store: &Store, body: &RequestBody, now: DateTime<Utc>) -> Result<()> {
    use daily_core::ActionStatus as A;
    let changed = if let Some(a) = &body.approve {
        let Some(owner) = owner_of(a.request_id.as_ref(), a.matter_id.as_ref()) else {
            return Ok(());
        };
        update_actions(store, &owner, Some(&a.action_id), now, |x| {
            matches!(x.status, A::Proposed | A::Failed).then(|| {
                let mut x = x.clone();
                x.status = A::Approved;
                x.error = None;
                x.error_code = None;
                x
            })
        })?
    } else if let Some(d) = &body.dismiss {
        let Some(owner) = owner_of(d.request_id.as_ref(), d.matter_id.as_ref()) else {
            return Ok(());
        };
        update_actions(store, &owner, d.action_id.as_deref(), now, |x| {
            (x.status == A::Proposed || (d.action_id.is_some() && x.status == A::Failed)).then(
                || {
                    let mut x = x.clone();
                    x.status = A::Dismissed;
                    x
                },
            )
        })?
    } else {
        None
    };
    if let Some(Moved::Result(r)) = changed {
        note_thread(&r);
        announce(store, vec![r.request_id], now)?;
    }
    Ok(())
}

/// The result of an `approve` / `dismiss` request also moves the action it was about (the
/// agent may report on either request id), in a proposal or on a matter. Returns what changed.
pub fn propagate(
    store: &Store,
    sent: &OutboxEntry,
    r: &AgentResult,
    now: DateTime<Utc>,
) -> Result<Option<Moved>> {
    use daily_core::{ActionStatus as A, ResultStatus as S};
    let Ok(body) = serde_json::from_str::<RequestBody>(&sent.body) else {
        return Ok(None);
    };
    if let Some(a) = &body.approve {
        let Some(owner) = owner_of(a.request_id.as_ref(), a.matter_id.as_ref()) else {
            return Ok(None);
        };
        return update_actions(store, &owner, Some(&a.action_id), now, |x| {
            if x.status.is_terminal() && x.status != A::Failed {
                return None;
            }
            let mut x = x.clone();
            match r.status {
                S::Done | S::Ok => {
                    // Legacy mail actions report "sent"; agent-defined ones say so themselves.
                    x.status = if x.legacy_sends_mail() {
                        A::Sent
                    } else {
                        A::Done
                    };
                    if x.link.is_none() {
                        x.link = r.link.clone();
                    }
                    x.error = None;
                    x.error_code = None;
                }
                S::Failed | S::Error => {
                    x.status = A::Failed;
                    x.error = r.error.clone().or(x.error);
                    x.error_code = r.error_code.clone().or(x.error_code);
                }
                S::Pending | S::Running if x.status == A::Approved => x.status = A::Running,
                _ => return None,
            }
            Some(x)
        });
    }
    if let Some(d) = &body.dismiss
        && matches!(r.status, S::Done | S::Ok)
    {
        let Some(owner) = owner_of(d.request_id.as_ref(), d.matter_id.as_ref()) else {
            return Ok(None);
        };
        return update_actions(store, &owner, d.action_id.as_deref(), now, |x| {
            (!x.status.is_terminal() && !x.status.in_motion()).then(|| {
                let mut x = x.clone();
                x.status = A::Dismissed;
                x
            })
        });
    }
    Ok(None)
}

/// Did an action reach done/sent between `prev` and `now`?
pub fn newly_done(prev: Option<&AgentResult>, now: &AgentResult) -> bool {
    use daily_core::ActionStatus as A;
    let done = |s: A| matches!(s, A::Done | A::Sent);
    let before = |id: &str| {
        prev.and_then(|p| p.proposal.as_ref())
            .and_then(|p| p.actions.iter().find(|a| a.action_id == id))
            .is_some_and(|a| done(a.status))
    };
    now.proposal.as_ref().is_some_and(|p| {
        p.actions
            .iter()
            .any(|a| done(a.status) && !before(&a.action_id))
    })
}

/// The matter a request concerns; for approve/dismiss, the one of the proposal they answer.
pub fn origin_matter(store: &Store, sent: &OutboxEntry) -> Option<String> {
    matter_of(sent).or_else(|| {
        let b: RequestBody = serde_json::from_str(&sent.body).ok()?;
        let (orig, matter) = match (b.approve, b.dismiss) {
            (Some(a), _) => (a.request_id, a.matter_id),
            (None, Some(d)) => (d.request_id, d.matter_id),
            _ => return None,
        };
        matter.or_else(|| {
            let orig = orig?;
            stored_result(store, &orig)
                .and_then(|r| r.matter_id)
                .or_else(|| matter_of(&store.outbox_get(&orig).ok()??))
        })
    })
}

/// An action of a matter's request got done: tick the step (`step_id` from the result, else
/// the request's `matter.step_id`) locally, or else mark the matter updated just now. Returns
/// the matter as it now reads (local ticks applied).
pub fn advance_matter(
    store: &Store,
    sent: &OutboxEntry,
    matter_id: Option<&str>,
    step_id: Option<&str>,
    now: DateTime<Utc>,
) -> Result<Option<Matter>> {
    let body: Option<RequestBody> = serde_json::from_str(&sent.body).ok();
    // An approve's matter is the one of the proposal it approved.
    let orig_body = body
        .as_ref()
        .and_then(|b| b.approve.as_ref().and_then(|a| a.request_id.clone()))
        .and_then(|id| store.outbox_get(&id).ok().flatten())
        .and_then(|e| serde_json::from_str::<RequestBody>(&e.body).ok());
    let req_matter = body
        .as_ref()
        .and_then(|b| b.matter.clone())
        .or_else(|| orig_body.as_ref().and_then(|b| b.matter.clone()));
    let Some(mid) = matter_id
        .map(str::to_owned)
        .or_else(|| req_matter.as_ref().map(|m| m.id.clone()))
        .or_else(|| {
            body.as_ref()
                .and_then(|b| b.item.clone())
                .filter(|i| i.kind == AgentItemType::Matter)
                .map(|i| i.id)
        })
    else {
        return Ok(None);
    };
    let Some(mut m) = store.get_many::<Matter>(&[mid.as_str()])?.pop() else {
        return Ok(None);
    };
    let step = step_id
        .map(str::to_owned)
        .or_else(|| req_matter.filter(|r| r.id == mid).and_then(|r| r.step_id));
    let step_given = step.is_some();
    match step.filter(|s| m.next_steps.iter().any(|x| &x.id == s)) {
        Some(s) => store.set_step_done(&mid, &s, true, now.timestamp())?,
        None => {
            m.updated_at = now;
            store.upsert_shared(std::slice::from_ref(&m))?;
        }
    }
    let mut v = vec![m];
    store.apply_step_ticks(&mut v)?;
    // An approve that completed the matter closes it (closed stays closed).
    if body.as_ref().is_some_and(|b| b.approve.is_some()) {
        let whole = !step_given
            && orig_body
                .as_ref()
                .is_some_and(|b| b.kind == AgentKind::DoIt);
        if let Some(closed) = close_if_complete(store, &mid, ClosedBy::Approve, whole, now)? {
            v = vec![closed];
        }
    }
    store.set_kv(
        crate::ingest::MATTERS_PUSH_KEY,
        &serde_json::to_string(&crate::ingest::MattersPush {
            at: now,
            writer_pid: 0,
            total: store.count(daily_store::Collection::Matters)?,
        })?,
    )?;
    Ok(v.pop())
}

/// kv: the latest rejected or ignored agent results (shown in the activity tray, never silent).
const WARN_KEY: &str = "agent.ingest_warnings";
const MAX_WARNINGS: usize = 50;

/// A result Nod could not take (invalid payload, unknown request, wrong kind).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct IngestWarning {
    pub at: DateTime<Utc>,
    /// The request it was about, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    pub message: String,
}

/// Keep `ws` (newest last), dropping entries older than a day and beyond [`MAX_WARNINGS`].
pub fn record_warnings(store: &Store, ws: Vec<IngestWarning>, now: DateTime<Utc>) -> Result<()> {
    if ws.is_empty() {
        return Ok(());
    }
    let mut all = ingest_warnings_in(store, now);
    all.extend(ws);
    let skip = all.len().saturating_sub(MAX_WARNINGS);
    let all: Vec<_> = all.into_iter().skip(skip).collect();
    store.set_kv(WARN_KEY, &serde_json::to_string(&all)?)?;
    Ok(())
}

/// Warnings of the last 24 h, oldest first.
pub fn ingest_warnings_in(store: &Store, now: DateTime<Utc>) -> Vec<IngestWarning> {
    let from = now - chrono::Duration::hours(ACTIVITY_KEEP_HOURS);
    store
        .get_kv(WARN_KEY)
        .ok()
        .flatten()
        .and_then(|j| serde_json::from_str::<Vec<IngestWarning>>(&j).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|w| w.at >= from)
        .collect()
}

/// Rejected / ignored agent results of the last 24 h (the tray shows them).
pub fn ingest_warnings() -> Vec<IngestWarning> {
    open()
        .map(|s| ingest_warnings_in(&s, Utc::now()))
        .unwrap_or_default()
}

/// What "Fix" / "Act" / "Do it for me" is about, to find an earlier request for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    Item(AgentItem),
    Matter(MatterRef),
}

/// The request to show when the user reopens Fix / Act / Do it for me on the same item or
/// matter (+ step): the newest one that is unresolved, or resolved within the last 24 h.
/// `None` = start a new request. "Run again" uses [`retry`] / a new request explicitly.
pub fn existing_request_in(
    store: &Store,
    kind: AgentKind,
    target: &Target,
    now: DateTime<Utc>,
) -> Option<String> {
    let recent = store
        .outbox_recent(now.timestamp() - 7 * 24 * 3600, 500)
        .ok()?;
    for e in recent {
        if kind_of(&e) != Some(kind) {
            continue;
        }
        let Ok(b) = serde_json::from_str::<RequestBody>(&e.body) else {
            continue;
        };
        let same = match target {
            Target::Item(i) => b.item.as_ref() == Some(i),
            Target::Matter(m) => b.matter.as_ref() == Some(m),
        };
        if !same {
            continue;
        }
        // Only an unresolved request is shown again: one whose actions are all dismissed, done
        // or failed is resolved, and a new Do it for me must start a new request.
        let r = stored_result(store, &e.request_id);
        if !activity_state(&e, r.as_ref()).is_finished() {
            return Some(e.request_id);
        }
    }
    None
}

/// [`existing_request_in`] on the app's store.
pub fn existing_request(kind: AgentKind, target: &Target) -> Option<String> {
    existing_request_in(&open().ok()?, kind, target, Utc::now())
}

/// "Sync now" as the button and the tray show it (survives restarts: built from the store).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncState {
    /// Never synced (or not in the last 24 h).
    Idle,
    /// Sent; no done/failed result yet. Elapsed = now - `since`.
    Running {
        request_id: String,
        since: DateTime<Utc>,
    },
    /// "Synced" at `at`.
    Done {
        request_id: String,
        at: DateTime<Utc>,
    },
    /// Failed (or no answer within [`SYNC_STALE_SECS`]): show the error and a retry.
    Failed {
        request_id: String,
        at: DateTime<Utc>,
        error: String,
    },
}

/// [`sync_state`] on `store` at `now`.
pub fn sync_state_in(store: &Store, now: DateTime<Utc>) -> SyncState {
    let Some(l) = store
        .get_kv(SYNC_KEY)
        .ok()
        .flatten()
        .and_then(|j| serde_json::from_str::<LastSync>(&j).ok())
    else {
        return SyncState::Idle;
    };
    let id = l.request_id.clone();
    match stored_result(store, &l.request_id) {
        Some(r) if r.status.is_failure() => SyncState::Failed {
            request_id: id,
            at: r.received_at,
            error: r
                .error
                .unwrap_or_else(|| "The agent could not finish the sync.".into()),
        },
        Some(r) if r.status.is_final() => SyncState::Done {
            request_id: id,
            at: r.received_at,
        },
        _ if (now - l.at).num_seconds() >= SYNC_STALE_SECS => SyncState::Failed {
            request_id: id,
            at: l.at + chrono::Duration::seconds(SYNC_STALE_SECS),
            error: "No answer from your agent.".into(),
        },
        _ => SyncState::Running {
            request_id: id,
            since: l.at,
        },
    }
}

/// The state of "Sync now" for the button and the tray.
pub fn sync_state() -> SyncState {
    open()
        .map(|s| sync_state_in(&s, Utc::now()))
        .unwrap_or(SyncState::Idle)
}

/// kv: `agent.retry.<old request id>` = the request that re-ran it.
const RETRY_KEY: &str = "agent.retry.";

/// The fix/act/do_it request behind `request_id` (itself, or the proposal an approve/dismiss
/// was about).
fn original_of(store: &Store, request_id: &str) -> Result<OutboxEntry> {
    let e = store
        .outbox_get(request_id)?
        .ok_or_else(|| Error::Parse(format!("unknown request {request_id}")))?;
    let kind = kind_of(&e).ok_or_else(|| Error::Parse("unknown request kind".into()))?;
    if kind.proposes() {
        return Ok(e);
    }
    let b: RequestBody = serde_json::from_str(&e.body)?;
    let orig = b
        .approve
        .and_then(|a| a.request_id)
        .or(b.dismiss.and_then(|d| d.request_id))
        .ok_or_else(|| Error::Parse(format!("{} requests cannot be run again", kind.as_str())))?;
    let o = store
        .outbox_get(&orig)?
        .ok_or_else(|| Error::Parse("the original request is no longer known".into()))?;
    if kind_of(&o).is_some_and(AgentKind::proposes) {
        Ok(o)
    } else {
        Err(Error::Parse(
            "the original request cannot be run again".into(),
        ))
    }
}

/// "Run Fix again": re-send the ORIGINAL fix/act/do_it request behind `request_id` (an expired
/// approve, or the proposal itself) with the same item/matter/prompt and a new request id.
/// Returns the new request id; the activity list links old -> new (`retried_as`).
pub fn retry_in(store: &Store, request_id: &str, now: DateTime<Utc>) -> Result<String> {
    let orig = original_of(store, request_id)?;
    let kind = kind_of(&orig).ok_or_else(|| Error::Parse("unknown request kind".into()))?;
    let mut body: RequestBody = serde_json::from_str(&orig.body)?;
    let id = webhook::new_request_id()?;
    body.request_id = id.clone();
    let title = if orig.title.is_empty() {
        kind.as_str().replace('_', " ")
    } else {
        orig.title.clone()
    };
    body.title = Some(title.clone());
    push_body(store, &id, kind, body, title, now)?;
    for old in [request_id, orig.request_id.as_str()] {
        store.set_kv(&format!("{RETRY_KEY}{old}"), &id)?;
    }
    Ok(id)
}

/// [`retry_in`] on the app's store; wakes the delivery worker.
pub fn retry(request_id: &str) -> Result<String> {
    let id = retry_in(&open()?, request_id, Utc::now())?;
    wake();
    Ok(id)
}

// ---------------------------------------------------------------------------
// Titles (v0.4.0): every request carries a human title for the activity tray
// ---------------------------------------------------------------------------

/// The first `n` words of `s`, capitalised, with "…" when cut.
fn first_words(s: &str, n: usize) -> String {
    let words: Vec<&str> = s.split_whitespace().collect();
    let mut out = words.iter().take(n).copied().collect::<Vec<_>>().join(" ");
    let out_trim = out.trim_end_matches(['.', ',', ':', ';']).to_owned();
    out = out_trim;
    if let Some(c) = out.chars().next() {
        out = c.to_uppercase().chain(out.chars().skip(1)).collect();
    }
    if words.len() > n {
        out.push('…');
    }
    out
}

fn clip(s: &str, n: usize) -> String {
    let t: String = s.chars().take(n).collect();
    if s.chars().count() > n {
        format!("{}…", t.trim_end())
    } else {
        t
    }
}

/// The title of an item Nod knows (mail subject, event/PR/issue title, Arc name, matter title).
pub fn item_title(store: &Store, item: &AgentItem) -> Option<String> {
    use daily_core::{ArcItem, CalendarEvent, Issue, MailItem, PullRequest};
    let id = [item.id.as_str()];
    let t = match item.kind {
        AgentItemType::Mail => store
            .get_many::<MailItem>(&id)
            .ok()?
            .pop()
            .map(|m| m.subject),
        AgentItemType::Event => store
            .get_many::<CalendarEvent>(&id)
            .ok()?
            .pop()
            .map(|e| e.title),
        AgentItemType::Pr => store
            .get_many::<PullRequest>(&id)
            .ok()?
            .pop()
            .map(|p| p.title),
        AgentItemType::Issue => store.get_many::<Issue>(&id).ok()?.pop().map(|i| i.title),
        AgentItemType::Arc => store.get_many::<ArcItem>(&id).ok()?.pop().map(|a| a.name),
        AgentItemType::Matter => store.get_many::<Matter>(&id).ok()?.pop().map(|m| m.title),
    };
    t.filter(|t| !t.trim().is_empty())
}

fn matter_and_step(store: &Store, m: &MatterRef) -> (Option<String>, Option<String>) {
    let matter = store
        .get_many::<Matter>(&[m.id.as_str()])
        .ok()
        .and_then(|mut v| v.pop());
    let step = m.step_id.as_ref().and_then(|sid| {
        matter
            .as_ref()?
            .next_steps
            .iter()
            .find(|s| &s.id == sid)
            .map(|s| s.text.clone())
    });
    (matter.map(|m| m.title), step)
}

pub(crate) fn stored_result(store: &Store, request_id: &str) -> Option<AgentResult> {
    store
        .agent_result(request_id)
        .ok()
        .flatten()
        .and_then(|j| serde_json::from_str(&j).ok())
}

/// The human title of a request, from its kind, the item or matter title and the prompt.
pub fn title_for(store: &Store, req: &Request) -> String {
    const MAX: usize = 120;
    let of_item = |it: &AgentItem| {
        item_title(store, it).unwrap_or_else(|| match it.kind {
            AgentItemType::Mail => "a mail".into(),
            AgentItemType::Event => "an event".into(),
            AgentItemType::Pr => "a pull request".into(),
            AgentItemType::Issue => "an issue".into(),
            AgentItemType::Arc => "an Arc item".into(),
            AgentItemType::Matter => "a matter".into(),
        })
    };
    let t = match req {
        Request::DraftReply { mail_id, .. } => {
            let from = store
                .get_many::<daily_core::MailItem>(&[mail_id.as_str()])
                .ok()
                .and_then(|mut v| v.pop())
                .map(|m| {
                    if m.from_name.trim().is_empty() {
                        m.from_addr
                    } else {
                        m.from_name
                    }
                });
            match from {
                Some(f) => format!("Drafting reply to {f}"),
                None => "Drafting a reply".into(),
            }
        }
        Request::Ask { prompt, item } => match item {
            Some(it) => format!("{} · {}", first_words(prompt, 8), of_item(it)),
            None => format!("Asking: {}", first_words(prompt, 8)),
        },
        Request::Fix { item, .. } => format!("Fixing: {}", of_item(item)),
        Request::Sync => SYNC_TITLE.to_owned(),
        Request::Act { item, prompt } => {
            format!("{} · {}", first_words(prompt, 8), of_item(item))
        }
        Request::AskChanges {
            item, instruction, ..
        } => format!(
            "Changes asked: {} · {}",
            first_words(instruction, 8),
            of_item(item)
        ),
        Request::DoIt { matter, .. } => {
            let (title, step) = matter_and_step(store, matter);
            match (step, title) {
                (Some(s), _) => format!("Do it for me: {}", first_words(&s, 10)),
                (None, Some(t)) => format!("Do it for me: {t}"),
                (None, None) => "Do it for me".into(),
            }
        }
        Request::Approve {
            request_id,
            action_id,
            ..
        } => {
            let action = stored_result(store, request_id).and_then(|r| {
                r.proposal?
                    .actions
                    .into_iter()
                    .find(|a| &a.action_id == action_id)
                    .map(|a| a.label)
            });
            match action {
                Some(a) => format!("Approved: {a}"),
                None => "Approved an action".into(),
            }
        }
        Request::Dismiss { request_id, .. } => {
            let what = store
                .outbox_get(request_id)
                .ok()
                .flatten()
                .map(|e| e.title)
                .filter(|t| !t.is_empty());
            match what {
                Some(t) => format!("Dismissed: {t}"),
                None => "Dismissed a proposal".into(),
            }
        }
        Request::ApproveAction {
            owner, action_id, ..
        } => match find_action(store, owner, action_id) {
            Some(a) => format!("Approved: {}", a.label),
            None => "Approved an action".into(),
        },
        Request::DismissMatterAction {
            matter_id,
            action_id,
            ..
        } => match find_action(store, &ActionOwner::Matter(matter_id.clone()), action_id) {
            Some(a) => format!("Dismissed: {}", a.label),
            None => "Dismissed an action".into(),
        },
    };
    clip(&t, MAX)
}

// ---------------------------------------------------------------------------
// Activity (v0.4.0): every request with a title and a state, across restarts
// ---------------------------------------------------------------------------

/// Finished requests stay in the activity list this long.
pub const ACTIVITY_KEEP_HOURS: i64 = 24;

/// The activity state of a request from its delivery and the agent's latest result.
pub fn activity_state(e: &OutboxEntry, r: Option<&AgentResult>) -> ActivityState {
    let kind = kind_of(e);
    let Some(r) = r else {
        return match (e.delivered_at.is_some(), kind) {
            // A delivered sync runs until the agent reports done or failed.
            (true, Some(AgentKind::Sync)) => ActivityState::Running,
            (true, _) => ActivityState::Sent,
            (false, _) => ActivityState::Queued,
        };
    };
    result_state(r)
}

/// The activity state a result alone gives (the tray applies the same rule to live results,
/// so a row never changes group when the persisted list is reloaded).
pub fn result_state(r: &AgentResult) -> ActivityState {
    use daily_core::ResultStatus as S;
    if r.status.is_failure() {
        return ActivityState::Failed;
    }
    // A proposal decides by its actions, whatever the request-level status says.
    if let Some(p) = r.proposal.as_ref().filter(|p| !p.actions.is_empty()) {
        let waiting = |a: &&daily_core::ProposalAction| {
            a.status == daily_core::ActionStatus::Proposed && a.reply_guard.is_none()
        };
        if p.actions.iter().any(|a| waiting(&a)) {
            return ActivityState::NeedsYou;
        }
        // A guarded ("Already replied") action can never be approved: it counts as finished.
        if p.actions
            .iter()
            .all(|a| a.status.is_terminal() || a.status == daily_core::ActionStatus::Proposed)
        {
            return ActivityState::Done;
        }
        return ActivityState::Running;
    }
    match r.status {
        S::Pending | S::Running => ActivityState::Running,
        S::NeedsYou => ActivityState::NeedsYou,
        S::Done | S::Ok => ActivityState::Done,
        S::Failed | S::Error => ActivityState::Failed,
    }
}

/// Every request worth showing at `now`, newest first: everything in flight or needing the user,
/// plus what finished in the last 24 h. Read marks and step ticks are not listed.
pub fn activity_in(store: &Store, now: DateTime<Utc>) -> Result<Vec<ActivityEntry>> {
    let since = now.timestamp() - 7 * 24 * 3600;
    let keep_from = now - chrono::Duration::hours(ACTIVITY_KEEP_HOURS);
    let mut out = Vec::new();
    let recent = store.outbox_recent(since, 500)?;
    let warnings = ingest_warnings_in(store, now);
    let dismissed = id_set(store, DISMISSED_KEY)?;
    let answered = id_set(store, ANSWERED_KEY)?;
    // Per row: its result's (received_at, status), for "Answered later".
    let mut results: Vec<Option<(DateTime<Utc>, daily_core::ResultStatus)>> = Vec::new();
    // new request id -> the request it re-ran (the original fix/act/do_it wins over an approve).
    let mut retry_of: std::collections::HashMap<String, String> = Default::default();
    for e in &recent {
        if let Some(new) = store.get_kv(&format!("{RETRY_KEY}{}", e.request_id))?
            && (kind_of(e).is_some_and(AgentKind::proposes) || !retry_of.contains_key(&new))
        {
            retry_of.insert(new, e.request_id.clone());
        }
    }
    for e in recent {
        let Some(kind) = kind_of(&e) else { continue };
        if kind.is_bookkeeping() || dismissed.contains_key(&e.request_id) {
            continue;
        }
        let r = stored_result(store, &e.request_id);
        // A warning is stale once a later result for the request was accepted.
        let answered_at = r.as_ref().map(|x| x.received_at);
        let body: Option<RequestBody> = serde_json::from_str(&e.body).ok();
        // An approve the agent answered only through the proposal's action status.
        let approved = body
            .as_ref()
            .and_then(|b| b.approve.as_ref())
            .and_then(|a| {
                let owner = owner_of(a.request_id.as_ref(), a.matter_id.as_ref())?;
                find_action(store, &owner, &a.action_id).map(|x| (x, owner))
            });
        let mut state = activity_state(&e, r.as_ref());
        let mut action_failed_at = None;
        if r.is_none()
            && let Some((x, orig)) = &approved
            && e.delivered_at.is_some()
        {
            use daily_core::ActionStatus as A;
            let at = match orig {
                ActionOwner::Request(o) => stored_result(store, o).map(|r| r.received_at),
                ActionOwner::Matter(_) => None,
            };
            match x.status {
                A::Approved | A::Running | A::Sending => state = ActivityState::Running,
                A::Done | A::Sent => {
                    state = ActivityState::Done;
                    action_failed_at = at;
                }
                A::Failed => {
                    state = ActivityState::Failed;
                    action_failed_at = at;
                }
                A::Proposed | A::Dismissed | A::Superseded => {}
            }
        }
        let expired = r.as_ref().is_some_and(|r| r.is_expired())
            || approved.as_ref().is_some_and(|(x, _)| {
                x.status == daily_core::ActionStatus::Failed
                    && daily_core::is_expired_error(x.error_code.as_deref(), x.error.as_deref())
            });
        let finished_at = r
            .as_ref()
            .filter(|_| state.is_finished() || state == ActivityState::NeedsYou)
            .map(|r| r.received_at)
            .or(action_failed_at);
        if state.is_finished() && finished_at.is_some_and(|f| f < keep_from) {
            continue;
        }
        let item = item_of(&e);
        let matter_id = r
            .as_ref()
            .and_then(|r| r.matter_id.clone())
            .or_else(|| {
                body.as_ref()
                    .and_then(|b| b.matter.as_ref().map(|m| m.id.clone()))
            })
            .or_else(|| {
                item.as_ref()
                    .filter(|i| i.kind == AgentItemType::Matter)
                    .map(|i| i.id.clone())
            });
        let link = r.as_ref().and_then(|r| {
            r.link.clone().or_else(|| {
                r.proposal
                    .as_ref()?
                    .actions
                    .iter()
                    .rev()
                    .find_map(|a| a.link.clone())
            })
        });
        let summary = r.as_ref().and_then(|r| {
            r.summary
                .clone()
                .or_else(|| r.proposal.as_ref().map(|p| p.summary.clone()))
                .or_else(|| r.error.clone())
                .filter(|s| !s.is_empty())
        });
        let seen = match (finished_at, e.seen_at) {
            (Some(f), Some(s)) => s >= f.timestamp(),
            (None, _) => true,
            (Some(_), None) => false,
        };
        let target = row_target(store, &e, kind, body.as_ref(), &matter_id, &item);
        results.push(r.as_ref().map(|r| (r.received_at, r.status)));
        out.push(ActivityEntry {
            request_id: e.request_id.clone(),
            title: if e.title.is_empty() {
                kind.as_str().replace('_', " ")
            } else {
                e.title.clone()
            },
            kind,
            created_at: ts(e.created_at),
            state,
            finished_at,
            delivery_error: e.last_error.clone().filter(|_| e.delivered_at.is_none()),
            link,
            summary,
            item,
            matter_id,
            has_proposal: r.as_ref().is_some_and(|r| r.proposal.is_some()),
            seen,
            expired,
            retried_as: store.get_kv(&format!("{RETRY_KEY}{}", e.request_id))?,
            retry_of: retry_of.remove(&e.request_id),
            warning: warnings
                .iter()
                .rev()
                .find(|w| w.request_id.as_deref() == Some(e.request_id.as_str()))
                .filter(|w| answered_at.is_none_or(|t| t <= w.at))
                .map(|w| w.message.clone()),
            answered_later: false,
            target,
        });
    }
    answer_later(&mut out, &results, &answered);
    Ok(out)
}

/// Needs-you rows that were answered later become done ("Answered later", seen, not counted):
/// (a) the same request later finished (flagged on ingest), or (b) a later act/ask/do_it/fix
/// result on the same matter arrived with done/ok/needs_you. Derived on every read, so rows
/// stuck in stores from older versions clear at startup too.
fn answer_later(
    out: &mut [ActivityEntry],
    results: &[Option<(DateTime<Utc>, daily_core::ResultStatus)>],
    answered: &std::collections::HashMap<String, i64>,
) {
    use daily_core::ResultStatus as S;
    // matter -> (received_at, request_id) of each answering result.
    let mut by_matter: std::collections::HashMap<&str, Vec<(DateTime<Utc>, &str)>> =
        Default::default();
    for (e, r) in out.iter().zip(results) {
        if let (Some(m), Some((at, st))) = (&e.matter_id, r)
            && matches!(
                e.kind,
                AgentKind::Act | AgentKind::Ask | AgentKind::DoIt | AgentKind::Fix
            )
            && matches!(st, S::Done | S::Ok | S::NeedsYou)
        {
            by_matter
                .entry(m.as_str())
                .or_default()
                .push((*at, e.request_id.as_str()));
        }
    }
    let later: Vec<bool> = out
        .iter()
        .zip(results)
        .map(|(e, r)| {
            if e.state != ActivityState::NeedsYou {
                return false;
            }
            if answered.contains_key(&e.request_id) {
                return true;
            }
            let (Some(m), Some((at, _))) = (&e.matter_id, r) else {
                return false;
            };
            by_matter
                .get(m.as_str())
                .is_some_and(|v| v.iter().any(|(t, id)| t > at && *id != e.request_id))
        })
        .collect();
    for (e, l) in out.iter_mut().zip(later) {
        if l {
            e.state = ActivityState::Done;
            e.answered_later = true;
            e.seen = true;
        }
    }
}

/// What a row opens: matter requests the matter's chat (at this request), item requests the
/// item's card, approve/dismiss the card of the request they answered, sync the sync health.
fn row_target(
    store: &Store,
    e: &OutboxEntry,
    kind: AgentKind,
    body: Option<&RequestBody>,
    matter_id: &Option<String>,
    item: &Option<AgentItem>,
) -> daily_core::matters::RowTarget {
    use daily_core::matters::RowTarget as T;
    let of = |id: &str, matter: Option<String>, item: Option<AgentItem>| match (matter, item) {
        (Some(m), _) => T::MatterChat {
            matter_id: m,
            request_id: Some(id.to_owned()),
        },
        (None, Some(i)) => T::Item {
            item: i,
            request_id: id.to_owned(),
        },
        (None, None) => T::Request {
            request_id: id.to_owned(),
        },
    };
    match kind {
        AgentKind::Sync => T::SyncHealth,
        AgentKind::Approve | AgentKind::Dismiss => {
            let (orig, matter) = match body {
                Some(b) => match (&b.approve, &b.dismiss) {
                    (Some(a), _) => (a.request_id.clone(), a.matter_id.clone()),
                    (None, Some(d)) => (d.request_id.clone(), d.matter_id.clone()),
                    _ => (None, None),
                },
                None => (None, None),
            };
            match orig.and_then(|o| store.outbox_get(&o).ok().flatten()) {
                Some(o) => {
                    let m = stored_result(store, &o.request_id)
                        .and_then(|r| r.matter_id)
                        .or_else(|| matter_of(&o));
                    of(&o.request_id, m, item_of(&o))
                }
                None => match matter {
                    Some(m) => T::MatterChat {
                        matter_id: m,
                        request_id: None,
                    },
                    None => T::Request {
                        request_id: e.request_id.clone(),
                    },
                },
            }
        }
        _ => of(&e.request_id, matter_id.clone(), item.clone()),
    }
}

/// kv: rows the user dismissed from the tray (request id -> unix time). Local only.
const DISMISSED_KEY: &str = "agent.dismissed_rows";
/// kv: needs-you requests the agent later finished (request id -> unix time).
const ANSWERED_KEY: &str = "agent.answered";
/// Ids are kept a little longer than the activity list looks back (7 days).
const ID_SET_DAYS: i64 = 8;

fn id_set(store: &Store, key: &str) -> Result<std::collections::HashMap<String, i64>> {
    Ok(store
        .get_kv(key)?
        .and_then(|j| serde_json::from_str(&j).ok())
        .unwrap_or_default())
}

fn add_ids(store: &Store, key: &str, ids: &[String], now: DateTime<Utc>) -> Result<()> {
    let mut m = id_set(store, key)?;
    let cutoff = now.timestamp() - ID_SET_DAYS * 24 * 3600;
    m.retain(|_, t| *t >= cutoff);
    for id in ids {
        m.insert(id.clone(), now.timestamp());
    }
    store.set_kv(key, &serde_json::to_string(&m)?)
}

/// Record `id` in the id set at kv `key` (v0.10.8: proactive proposals).
pub(crate) fn add_id(store: &Store, key: &str, id: &str, now: DateTime<Utc>) -> Result<()> {
    add_ids(store, key, &[id.to_owned()], now)
}

/// Whether `id` is in the id set at kv `key`.
pub(crate) fn has_id(store: &Store, key: &str, id: &str) -> bool {
    id_set(store, key).is_ok_and(|m| m.contains_key(id))
}

/// Whether the user hid request `id`'s Activity row.
pub(crate) fn row_dismissed(store: &Store, id: &str) -> bool {
    has_id(store, DISMISSED_KEY, id)
}

/// The agent finished a request that needed the user: its row becomes "Answered later".
pub fn note_answered(store: &Store, request_id: &str, now: DateTime<Utc>) -> Result<()> {
    add_ids(store, ANSWERED_KEY, &[request_id.to_owned()], now)
}

/// Hide rows from the tray (local bookkeeping, persisted; the badge follows). A row whose
/// proposal still has proposed actions also sends the usual `dismiss` request for them (its
/// own row is hidden too). Returns the ids of the dismiss requests sent.
pub fn dismiss_rows_in(store: &Store, ids: &[String], now: DateTime<Utc>) -> Result<Vec<String>> {
    let mut hide = ids.to_vec();
    let mut sent = Vec::new();
    for id in ids {
        let open = stored_result(store, id)
            .and_then(|r| r.proposal)
            .is_some_and(|p| {
                p.actions
                    .iter()
                    .any(|a| a.status == daily_core::ActionStatus::Proposed)
            });
        if open {
            let d = request_in(
                store,
                Request::Dismiss {
                    request_id: id.clone(),
                    action_id: None,
                    comment: None,
                },
                now,
            )?;
            hide.push(d.clone());
            sent.push(d);
        }
    }
    add_ids(store, DISMISSED_KEY, &hide, now)?;
    announce(store, hide, now)?;
    Ok(sent)
}

/// Dismiss one row (see [`dismiss_rows_in`]).
pub fn dismiss_row(request_id: &str) -> Result<()> {
    let sent = dismiss_rows_in(&open()?, &[request_id.to_owned()], Utc::now())?;
    if !sent.is_empty() {
        wake();
    }
    Ok(())
}

/// "Clear finished": hide every done/failed row, "Answered later" included (local only).
/// Returns how many.
pub fn clear_finished_in(store: &Store, now: DateTime<Utc>) -> Result<usize> {
    let ids: Vec<String> = activity_in(store, now)?
        .into_iter()
        .filter(|e| e.state.is_finished())
        .map(|e| e.request_id)
        .collect();
    add_ids(store, DISMISSED_KEY, &ids, now)?;
    announce(store, ids.clone(), now)?;
    Ok(ids.len())
}

pub fn clear_finished() -> Result<usize> {
    clear_finished_in(&open()?, Utc::now())
}

/// The activity list for the views (newest first).
pub fn activity() -> Vec<ActivityEntry> {
    open()
        .and_then(|s| activity_in(&s, Utc::now()))
        .unwrap_or_default()
}

/// Counts for the tray pill and the dock badge (`unseen` = finished + needs_you not seen yet).
pub fn activity_counts() -> ActivityCounts {
    ActivityCounts::of(&activity())
}

/// The user opened the tray (`None`: all) or one entry: they are seen now.
pub fn mark_seen(request_ids: Option<&[String]>) -> Result<()> {
    open()?.outbox_mark_seen(request_ids, Utc::now().timestamp())?;
    Ok(())
}

/// Tick or untick a matter's next step: local at once, sent to the agent in a batch. Ticking
/// the last open step closes the matter (it stays closed across agent pushes).
pub fn tick_step(matter_id: &str, step_id: &str, done: bool) -> Result<()> {
    tick_step_in(&open()?, matter_id, step_id, done, Utc::now())?;
    wake();
    Ok(())
}

/// [`tick_step`] on `store` at `now`.
pub fn tick_step_in(
    store: &Store,
    matter_id: &str,
    step_id: &str,
    done: bool,
    now: DateTime<Utc>,
) -> Result<()> {
    store.tick_step(matter_id, step_id, done, now.timestamp())?;
    if done {
        close_if_complete(store, matter_id, ClosedBy::Steps, false, now)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// "Closed stays closed" (v0.8.0): a matter the user closed keeps its closed state across
// agent pushes (replace and merge) until the agent reopens it explicitly.
// ---------------------------------------------------------------------------

/// kv: matter id -> [`Closed`].
const CLOSED_KEY: &str = "matters.closed";
/// Closed records are kept this long after the close (then the matter is long gone).
const CLOSED_KEEP_DAYS: i64 = 90;

/// Why a matter counts as closed by the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClosedBy {
    /// Closed/resolved in Nod.
    User,
    /// Every next step ticked done.
    Steps,
    /// An approve (or Do it for me) that completed it.
    Approve,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Closed {
    pub at: DateTime<Utc>,
    pub by: ClosedBy,
}

pub fn closed_matters(store: &Store) -> Result<std::collections::BTreeMap<String, Closed>> {
    Ok(store
        .get_kv(CLOSED_KEY)?
        .and_then(|j| serde_json::from_str(&j).ok())
        .unwrap_or_default())
}

fn put_closed(store: &Store, m: &std::collections::BTreeMap<String, Closed>) -> Result<()> {
    store.set_kv(CLOSED_KEY, &serde_json::to_string(m)?)
}

/// Show a matter as closed now (state done, fading 24 h from the close).
fn show_closed(store: &Store, id: &str, now: DateTime<Utc>) -> Result<Option<Matter>> {
    let Some(mut m) = store.get_many::<Matter>(&[id])?.pop() else {
        return Ok(None);
    };
    m.state = MatterState::Done;
    m.updated_at = now;
    store.upsert_shared(std::slice::from_ref(&m))?;
    let mut v = vec![m];
    store.apply_step_ticks(&mut v)?;
    Ok(v.pop())
}

/// Close a matter (the user's choice, or a completion). Returns the matter as now shown.
pub fn close_matter_in(
    store: &Store,
    id: &str,
    by: ClosedBy,
    now: DateTime<Utc>,
) -> Result<Option<Matter>> {
    let mut m = closed_matters(store)?;
    m.retain(|_, c| (now - c.at).num_days() < CLOSED_KEEP_DAYS);
    m.insert(id.to_owned(), Closed { at: now, by });
    put_closed(store, &m)?;
    show_closed(store, id, now)
}

/// "Close" / "Resolve" in Nod.
pub fn close_matter(id: &str) -> Result<Option<Matter>> {
    close_matter_in(&open()?, id, ClosedBy::User, Utc::now())
}

/// Undo of the user's own close (v0.10.4, the 5 s Undo toast): forget the close record and
/// show the matter in its state from before (`state`, `updated_at`), keeping any content the
/// agent pushed meanwhile. Resolving sends nothing to the agent (it reads the close from the
/// store), so this is the whole revert. Returns the matter as now shown.
pub fn reopen_matter_in(
    store: &Store,
    id: &str,
    state: MatterState,
    updated_at: DateTime<Utc>,
) -> Result<Option<Matter>> {
    let mut closed = closed_matters(store)?;
    if closed.remove(id).is_some() {
        put_closed(store, &closed)?;
    }
    let Some(mut m) = store.get_many::<Matter>(&[id])?.pop() else {
        return Ok(None);
    };
    m.state = state;
    m.updated_at = updated_at;
    store.upsert_shared(std::slice::from_ref(&m))?;
    let mut v = vec![m];
    store.apply_step_ticks(&mut v)?;
    Ok(v.pop())
}

/// [`reopen_matter_in`] on the app's store.
pub fn reopen_matter(
    id: &str,
    state: MatterState,
    updated_at: DateTime<Utc>,
) -> Result<Option<Matter>> {
    reopen_matter_in(&open()?, id, state, updated_at)
}

/// Close `id` when it has next steps and all of them are done (a matter without steps: when
/// `whole`, i.e. an approve finished a Do it for me on the whole matter).
fn close_if_complete(
    store: &Store,
    id: &str,
    by: ClosedBy,
    whole: bool,
    now: DateTime<Utc>,
) -> Result<Option<Matter>> {
    let mut v = store.get_many::<Matter>(&[id])?;
    store.apply_step_ticks(&mut v)?;
    let Some(m) = v.pop() else { return Ok(None) };
    let complete = if m.next_steps.is_empty() {
        whole
    } else {
        m.next_steps.iter().all(|s| s.done)
    };
    if !complete || closed_matters(store)?.contains_key(id) {
        return Ok(None);
    }
    close_matter_in(store, id, by, now)
}

/// Apply the closed state to a matters push (replace or merge): a closed matter stays closed
/// (state done, its close time) unless the push reopens it (`reopen: true` or a status
/// starting with "Reopened:"). Its other content updates silently. Returns the ids kept
/// closed and the ids reopened.
pub fn keep_closed(
    store: &Store,
    b: &mut daily_agentlink::ingest::MattersBatch,
) -> Result<(Vec<String>, Vec<String>)> {
    let mut closed = closed_matters(store)?;
    if closed.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let (mut kept, mut reopened) = (Vec::new(), Vec::new());
    let reopen_ids: Vec<String> = b
        .items
        .iter()
        .filter(|m| closed.contains_key(&m.id) && daily_agentlink::ingest::reopens(b, m))
        .map(|m| m.id.clone())
        .collect();
    for m in &mut b.items {
        let Some(c) = closed.get(&m.id) else { continue };
        if reopen_ids.contains(&m.id) {
            reopened.push(m.id.clone());
        } else {
            m.state = MatterState::Done;
            m.updated_at = c.at;
            kept.push(m.id.clone());
        }
    }
    if !reopened.is_empty() {
        for id in &reopened {
            closed.remove(id);
        }
        put_closed(store, &closed)?;
    }
    Ok((kept, reopened))
}

/// The matter a request was about: `matter.id` (do_it, steps) or a matter `item` (act).
pub fn matter_of(e: &OutboxEntry) -> Option<String> {
    let b: RequestBody = serde_json::from_str(&e.body).ok()?;
    b.matter.map(|m| m.id).or_else(|| {
        b.item
            .filter(|i| i.kind == AgentItemType::Matter)
            .map(|i| i.id)
    })
}

/// A matter with the user's local step ticks applied (for detail views).
pub fn matter(id: &str) -> Option<Matter> {
    let store = open().ok()?;
    let mut m = store.get_many::<Matter>(&[id]).ok()?;
    store.apply_step_ticks(&mut m).ok()?;
    m.pop()
}

pub fn mark_in(store: &Store, mail_ids: &[String], read: bool, now: DateTime<Utc>) -> Result<()> {
    for id in mail_ids.iter().filter(|i| !i.is_empty()) {
        store.queue_mark(id, read, now.timestamp())?;
    }
    Ok(())
}

fn ts(t: i64) -> DateTime<Utc> {
    DateTime::from_timestamp(t, 0).unwrap_or_default()
}

fn kind_of(e: &OutboxEntry) -> Option<AgentKind> {
    AgentKind::ALL.into_iter().find(|k| k.as_str() == e.kind)
}

fn delivery_of(e: &OutboxEntry, configured: bool) -> AgentDelivery {
    match (e.delivered_at, &e.last_error) {
        (Some(_), _) => AgentDelivery::Delivered,
        (None, Some(err)) if e.attempts > 0 => AgentDelivery::Retrying {
            attempts: e.attempts,
            next_attempt: ts(e.next_attempt_at),
            error: err.clone(),
        },
        _ if !configured => AgentDelivery::NotConfigured,
        _ => AgentDelivery::Queued,
    }
}

pub fn pending_in(store: &Store, request_id: &str, configured: bool) -> Option<Pending> {
    let e = store.outbox_get(request_id).ok()??;
    let result: Option<AgentResult> = store
        .agent_result(request_id)
        .ok()
        .flatten()
        .and_then(|j| serde_json::from_str(&j).ok());
    let delivery = match &result {
        Some(r) if r.status.is_final() => AgentDelivery::Answered,
        _ => delivery_of(&e, configured),
    };
    Some(Pending {
        request_id: e.request_id.clone(),
        kind: kind_of(&e)?,
        created_at: ts(e.created_at),
        delivery,
        result,
    })
}

/// The item a sent request was about (`item`, or the mail of a draft request).
pub fn item_of(e: &OutboxEntry) -> Option<AgentItem> {
    let b: RequestBody = serde_json::from_str(&e.body).ok()?;
    b.item.or_else(|| {
        b.mail_id.map(|id| AgentItem {
            kind: AgentItemType::Mail,
            id,
        })
    })
}

// ---------------------------------------------------------------------------
// Delivery
// ---------------------------------------------------------------------------

/// Sends one body with its auth headers; `Ok(http status)` or `Err(reason)` (never the URL).
pub type SendFn = daily_connection::transport::SendFn;

/// POST through the system curl (URL and headers on stdin, body in a private temp file).
pub fn curl_send(
    cfg: &AgentConfig,
    body: &[u8],
    headers: &[Header],
) -> std::result::Result<u16, String> {
    daily_connection::transport::curl_send(cfg, body, headers)
}

fn backoff(attempts: u32) -> i64 {
    let n = attempts.saturating_sub(1).min(16);
    (FIRST_BACKOFF_SECS << n).min(MAX_BACKOFF_SECS)
}

/// The delivery loop's state (one per app).
pub struct Worker {
    send: Box<SendFn>,
    secrets: Box<dyn SecretStore>,
    last_flush: i64,
    last_step_flush: i64,
    /// Requests already reported as waiting for a config (reported once).
    told_unconfigured: HashSet<String>,
}

impl Worker {
    pub fn new(send: Box<SendFn>) -> Self {
        Self {
            send,
            secrets: secret_store(),
            last_flush: 0,
            last_step_flush: 0,
            told_unconfigured: HashSet::new(),
        }
    }

    /// Turn queued marks into mark_read / mark_unread requests (500 ids each).
    /// Turn queued step ticks into `step_done` / `step_undone` requests, at most every
    /// [`MARK_FLUSH_SECS`] (last tick per step wins).
    fn flush_steps(&mut self, store: &mut Store, now: i64, emit: &dyn Fn(SyncEvent)) -> Result<()> {
        let Some(since) = store.step_marks_since()? else {
            return Ok(());
        };
        if now - self.last_step_flush < MARK_FLUSH_SECS || now - since < MARK_SETTLE_SECS {
            return Ok(());
        }
        let titles: std::collections::HashMap<String, String> = store
            .matters()?
            .into_iter()
            .flat_map(|m| {
                m.next_steps
                    .into_iter()
                    .map(move |s| (format!("{}\u{0}{}", m.id, s.id), s.text))
            })
            .collect();
        let entries = store.take_step_marks(|marks| {
            let mut out = Vec::new();
            for (matter, step, done) in marks {
                let kind = if *done {
                    AgentKind::StepDone
                } else {
                    AgentKind::StepUndone
                };
                let id = webhook::new_request_id()?;
                let mut b = RequestBody::new(id.clone(), kind);
                b.matter = Some(MatterRef {
                    id: matter.clone(),
                    step_id: Some(step.clone()),
                });
                let text = titles
                    .get(&format!("{matter}\u{0}{step}"))
                    .map(|t| first_words(t, 8))
                    .unwrap_or_else(|| "a step".into());
                let title = clip(
                    &format!("{}: {text}", if *done { "Done" } else { "Not done" }),
                    120,
                );
                b.title = Some(title.clone());
                b.preferences = Some(crate::preferences::load());
                b.validate()?;
                out.push(OutboxEntry {
                    request_id: id,
                    kind: kind.as_str().to_owned(),
                    body: String::from_utf8(b.to_bytes()?)
                        .map_err(|e| Error::Parse(e.to_string()))?,
                    created_at: now,
                    attempts: 0,
                    next_attempt_at: now,
                    delivered_at: None,
                    last_error: None,
                    title,
                    seen_at: None,
                });
            }
            Ok(out)
        })?;
        self.last_step_flush = now;
        for e in entries {
            if let Some(kind) = kind_of(&e) {
                emit(SyncEvent::AgentRequest {
                    request_id: e.request_id,
                    kind,
                    state: AgentDelivery::Queued,
                });
            }
        }
        Ok(())
    }

    fn flush_marks(&mut self, store: &mut Store, now: i64, emit: &dyn Fn(SyncEvent)) -> Result<()> {
        let Some(since) = store.marks_since()? else {
            return Ok(());
        };
        if now - self.last_flush < MARK_FLUSH_SECS || now - since < MARK_SETTLE_SECS {
            return Ok(());
        }
        let entries = store.take_marks(|marks| {
            let mut out = Vec::new();
            for (read, kind) in [(true, AgentKind::MarkRead), (false, AgentKind::MarkUnread)] {
                let ids: Vec<String> = marks
                    .iter()
                    .filter(|(_, r)| *r == read)
                    .map(|(id, _)| id.clone())
                    .collect();
                for chunk in ids.chunks(webhook::MAX_MARK_IDS) {
                    let id = webhook::new_request_id()?;
                    let mut b = RequestBody::new(id.clone(), kind);
                    b.mail_ids = chunk.to_vec();
                    let title = format!(
                        "Marking {} mail{} {}",
                        chunk.len(),
                        if chunk.len() == 1 { "" } else { "s" },
                        if read { "read" } else { "unread" }
                    );
                    b.title = Some(title.clone());
                    b.preferences = Some(crate::preferences::load());
                    b.validate()?;
                    out.push(OutboxEntry {
                        request_id: id,
                        kind: kind.as_str().to_owned(),
                        body: String::from_utf8(b.to_bytes()?)
                            .map_err(|e| Error::Parse(e.to_string()))?,
                        created_at: now,
                        attempts: 0,
                        next_attempt_at: now,
                        delivered_at: None,
                        last_error: None,
                        title,
                        seen_at: None,
                    });
                }
            }
            Ok(out)
        })?;
        self.last_flush = now;
        for e in entries {
            if let Some(kind) = kind_of(&e) {
                emit(SyncEvent::AgentRequest {
                    request_id: e.request_id,
                    kind,
                    state: AgentDelivery::Queued,
                });
            }
        }
        Ok(())
    }

    /// One round: flush marks, deliver what is due. Returns how long to sleep at most.
    pub fn step(
        &mut self,
        store: &mut Store,
        cfg: Option<&Connection>,
        secret_dir: &Path,
        now: DateTime<Utc>,
        emit: &dyn Fn(SyncEvent),
    ) -> Result<Duration> {
        let t = now.timestamp();
        self.flush_marks(store, t, emit)?;
        self.flush_steps(store, t, emit)?;
        let due = store.outbox_due(t, 25)?;
        // Connected but no secret (Keychain item gone): requests wait as if unconfigured.
        let ready = match cfg {
            Some(c) if due.is_empty() => Some((c, None)),
            Some(c) => daily_connection::load_secret(secret_dir, self.secrets.as_ref())?
                .map(|s| (c, Some(s))),
            None => None,
        };
        let Some((conn, secret)) = ready else {
            for e in &due {
                if self.told_unconfigured.insert(e.request_id.clone())
                    && let Some(kind) = kind_of(e)
                {
                    emit(SyncEvent::AgentRequest {
                        request_id: e.request_id.clone(),
                        kind,
                        state: AgentDelivery::NotConfigured,
                    });
                }
            }
            return Ok(Duration::from_secs(5));
        };
        if let Some(secret) = secret {
            let cfg = conn.agent_config();
            for e in due {
                let Some(kind) = kind_of(&e) else { continue };
                let headers = daily_connection::auth_headers(
                    &conn.auth,
                    &secret,
                    Utc::now().timestamp(),
                    e.body.as_bytes(),
                );
                let outcome = (self.send)(&cfg, e.body.as_bytes(), &headers);
                let now = Utc::now().timestamp();
                match outcome {
                    Ok(code) if (200..300).contains(&code) => {
                        store.outbox_delivered(&e.request_id, now)?;
                        note_delivery(store, ts(now), Some(code), None)?;
                        emit(SyncEvent::AgentRequest {
                            request_id: e.request_id,
                            kind,
                            state: AgentDelivery::Delivered,
                        });
                    }
                    other => {
                        let http = other.as_ref().ok().copied();
                        let error = match other {
                            Ok(code) => format!("the webhook answered HTTP {code}"),
                            Err(e) => e,
                        };
                        note_delivery(store, ts(now), http, Some(&error))?;
                        let next = now + backoff(e.attempts + 1);
                        let attempts = store.outbox_failed(&e.request_id, next, &error)?;
                        emit(SyncEvent::AgentRequest {
                            request_id: e.request_id,
                            kind,
                            state: AgentDelivery::Retrying {
                                attempts,
                                next_attempt: ts(next),
                                error,
                            },
                        });
                    }
                }
            }
        }
        store.outbox_prune(t - KEEP_DELIVERED_SECS)?;
        let mut wait = 30;
        if let Some(next) = store.outbox_next_due()? {
            wait = wait.min((next - Utc::now().timestamp()).max(0));
        }
        if store.marks_since()?.is_some() {
            wait = wait.min((self.last_flush + MARK_FLUSH_SECS - t).max(MARK_SETTLE_SECS));
        }
        if store.step_marks_since()?.is_some() {
            wait = wait.min((self.last_step_flush + MARK_FLUSH_SECS - t).max(MARK_SETTLE_SECS));
        }
        Ok(Duration::from_millis((wait as u64 * 1000).max(200)))
    }
}

/// The worker thread: runs for the app's lifetime.
pub fn run(mut store: Store, emit: &dyn Fn(SyncEvent)) {
    let (tx, rx): (Sender<()>, Receiver<()>) = std::sync::mpsc::channel();
    if let Ok(mut g) = WAKE.get_or_init(|| Mutex::new(None)).lock() {
        *g = Some(tx);
    }
    // 0.5.x plaintext secret -> Keychain (retried on every start until it moves).
    if let daily_connection::Migration::Pending { reason } =
        daily_connection::migrate(&dir(), secret_store().as_ref())
    {
        eprintln!("nod: agent secret stays in its file for now ({reason})");
    }
    let mut worker = Worker::new(Box::new(curl_send));
    let mut was_configured = false;
    loop {
        let cfg = connection();
        if cfg.is_some() && !was_configured {
            // An agent was just connected: what waited goes out now.
            let _ = store.outbox_retry_all(Utc::now().timestamp());
        }
        was_configured = cfg.is_some();
        let wait = worker
            .step(&mut store, cfg.as_ref(), &dir(), Utc::now(), emit)
            .unwrap_or(Duration::from_secs(10));
        let _ = rx.recv_timeout(wait);
    }
}

/// `nod agent test`: send one signed `ask` ping now and report the HTTP result. The entry is
/// parked out of the app worker's reach first, so it is sent exactly once (by this call).
pub fn test_delivery(store: &Store) -> Result<Value> {
    let Some(conn) = daily_connection::load(&dir())? else {
        return Ok(json!({
            "delivered": false,
            "error": "no agent connected: run `nod agent connect`",
        }));
    };
    let now = Utc::now();
    let id = request_in(
        store,
        Request::Ask {
            prompt: "Nod connection test: no action needed. Answer with `nod ingest agent` (status ok) to confirm the round trip.".into(),
            item: None,
        },
        now,
    )?;
    let parked = now.timestamp() + 3600;
    store.outbox_failed(&id, parked, "connection test")?;
    let e = store
        .outbox_get(&id)?
        .ok_or_else(|| Error::Storage("test request vanished".into()))?;
    let Some(secret) = daily_connection::load_secret(&dir(), secret_store().as_ref())? else {
        return Ok(json!({ "delivered": false, "request_id": id,
                          "error": "no secret: run `nod agent connect`" }));
    };
    let headers = daily_connection::auth_headers(
        &conn.auth,
        &secret,
        Utc::now().timestamp(),
        e.body.as_bytes(),
    );
    Ok(
        match curl_send(&conn.agent_config(), e.body.as_bytes(), &headers) {
            Ok(code) if (200..300).contains(&code) => {
                store.outbox_delivered(&id, Utc::now().timestamp())?;
                note_delivery(store, Utc::now(), Some(code), None)?;
                json!({ "delivered": true, "http": code, "request_id": id })
            }
            Ok(code) => json!({ "delivered": false, "http": code, "request_id": id,
                            "error": format!("the webhook answered HTTP {code}") }),
            Err(err) => json!({ "delivered": false, "request_id": id, "error": err }),
        },
    )
}

// ---------------------------------------------------------------------------
// Status (`nod agent status|outbox`): counts and presence only
// ---------------------------------------------------------------------------

pub fn status_json(store: &Store) -> Result<Value> {
    let d = dir();
    let cfg = daily_connection::load(&d).map(|c| c.map(|c| c.agent_config()));
    let c = store.outbox_counts()?;
    let conn = daily_connection::status_json(&d, secret_store().as_ref());
    let mut v = json!({
        "configured": matches!(cfg, Ok(Some(_))),
        "config": match &cfg {
            Ok(Some(_)) => "present".to_owned(),
            Ok(None) => "missing: run `nod agent connect` (or connect in Settings > Agent)".to_owned(),
            Err(e) => format!("invalid: {e}"),
        },
        "agent_name": cfg.ok().flatten().map_or_else(|| webhook::DEFAULT_AGENT_NAME.to_owned(), |c| c.agent_name().to_owned()),
        "outbox": outbox_json(&c),
        "last_delivery": c.last_delivery.map(ts),
    });
    for k in ["connected", "auth", "header_name", "secret_state", "secret"] {
        v[k] = conn[k].clone();
    }
    v["pairing"] = crate::connect::pair_status().unwrap_or_default();
    // Settings > Agent status card (v0.8.0): host only, last answered, last delivery.
    v["card"] = serde_json::to_value(connection_status_in(store, &d, secret_store().as_ref())?)?;
    Ok(v)
}

// ---------------------------------------------------------------------------
// Connection status card (v0.8.0): last answered, last delivery, ping answers
// ---------------------------------------------------------------------------

/// kv: the last delivery attempt (any request or ping): ok, when, HTTP status, error.
const LAST_DELIVERY_KEY: &str = "agent.last_delivery";
/// kv: when the agent last answered (any accepted result, ping answers included).
const LAST_ANSWERED_KEY: &str = "agent.last_answered";
/// kv: ping request ids Nod sent (id -> unix time), so their answers are accepted.
const PINGS_KEY: &str = "agent.pings";

/// The outcome of the last delivery attempt.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct LastDelivery {
    pub ok: bool,
    pub at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http: Option<u16>,
    /// Why it failed (never the URL or a header).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Remember a delivery attempt (`error: None` = delivered).
pub fn note_delivery(
    store: &Store,
    at: DateTime<Utc>,
    http: Option<u16>,
    error: Option<&str>,
) -> Result<()> {
    let d = LastDelivery {
        ok: error.is_none(),
        at,
        http,
        error: error.map(str::to_owned),
    };
    store.set_kv(LAST_DELIVERY_KEY, &serde_json::to_string(&d)?)
}

/// The agent answered (a result or a ping answer was accepted).
pub fn note_answered_at(store: &Store, at: DateTime<Utc>) -> Result<()> {
    store.set_kv(LAST_ANSWERED_KEY, &at.to_rfc3339())
}

/// What the Settings > Agent status card shows. Presence and times only: the URL is reduced
/// to its host, and no secret or header ever appears.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ConnectionStatus {
    pub connected: bool,
    pub agent_name: String,
    /// The webhook URL's host only.
    pub host: Option<String>,
    /// The last result (or ping answer) received from the agent.
    pub last_answered: Option<DateTime<Utc>>,
    /// The last delivery attempt (ok, or failed with its error).
    pub last_delivery: Option<LastDelivery>,
    pub pending: usize,
    pub retrying: usize,
}

/// The host of a URL (`https://user@host:8443/x` -> `host`), never the rest.
fn url_host(url: &str) -> Option<String> {
    let rest = url.split_once("://").map_or(url, |x| x.1);
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority.rsplit('@').next()?;
    let host = if let Some(v6) = host.strip_prefix('[') {
        v6.split(']').next()?
    } else {
        host.split(':').next()?
    };
    (!host.is_empty()).then(|| host.to_owned())
}

pub fn connection_status_in(
    store: &Store,
    dir: &std::path::Path,
    secrets: &dyn SecretStore,
) -> Result<ConnectionStatus> {
    let conn = daily_connection::load(dir).ok().flatten();
    let c = store.outbox_counts()?;
    Ok(ConnectionStatus {
        connected: webhook_configured_in(dir, secrets),
        agent_name: conn.as_ref().map_or_else(
            || webhook::DEFAULT_AGENT_NAME.to_owned(),
            Connection::display_name,
        ),
        host: conn.as_ref().and_then(|c| url_host(&c.webhook_url)),
        last_answered: store
            .get_kv(LAST_ANSWERED_KEY)?
            .and_then(|s| DateTime::parse_from_rfc3339(&s).ok())
            .map(|t| t.with_timezone(&Utc)),
        last_delivery: store
            .get_kv(LAST_DELIVERY_KEY)?
            .and_then(|s| serde_json::from_str(&s).ok()),
        pending: c.pending,
        retrying: c.retrying,
    })
}

/// [`connection_status_in`] for the app (Nod home + the Keychain).
pub fn connection_status() -> Result<ConnectionStatus> {
    connection_status_in(&open()?, &dir(), secret_store().as_ref())
}

/// Send a connection test now ("Test connection", pairing): carries the preferences; the ping
/// id is remembered so the agent's answer is accepted, and the outcome is the last delivery.
pub fn ping_now(
    store: &Store,
    c: &Connection,
    secret: &daily_connection::SecretValue,
    send: &daily_connection::transport::Sender<'_>,
) -> Result<daily_connection::PingResult> {
    let prefs = serde_json::to_value(crate::preferences::load())?;
    let now = Utc::now();
    let r = daily_connection::ping_with(c, secret, send, now.timestamp(), Some(&prefs))?;
    if let Some(id) = &r.request_id {
        add_ids(store, PINGS_KEY, std::slice::from_ref(id), now)?;
    }
    note_delivery(store, now, r.http, r.error.as_deref())?;
    Ok(r)
}

/// [`ping_now`] on the app's store (unit tests never open the real store: there it only pings).
pub fn ping_recorded(
    c: &Connection,
    secret: &daily_connection::SecretValue,
    send: &daily_connection::transport::Sender<'_>,
) -> Result<daily_connection::PingResult> {
    #[cfg(not(test))]
    if let Ok(store) = open() {
        return ping_now(&store, c, secret, send);
    }
    let prefs = serde_json::to_value(crate::preferences::load())?;
    daily_connection::ping_with(c, secret, send, Utc::now().timestamp(), Some(&prefs))
}

/// Accept the agent's answers to pings Nod sent (unknown ids: a warning). Returns how many.
pub fn accept_pings(
    store: &Store,
    pings: &[daily_agentlink::ingest::PingAnswer],
    now: DateTime<Utc>,
    warnings: &mut Vec<String>,
) -> Result<usize> {
    let sent = id_set(store, PINGS_KEY)?;
    let mut n = 0;
    for p in pings {
        if sent.contains_key(&p.request_id) {
            n += 1;
        } else {
            warnings.push(format!(
                "{}: unknown ping (not sent by this Nod); ignored",
                p.request_id
            ));
        }
    }
    if n > 0 {
        note_answered_at(store, now)?;
    }
    Ok(n)
}

pub fn outbox_json(c: &daily_store::OutboxCounts) -> Value {
    json!({
        "pending": c.pending,
        "retrying": c.retrying,
        "delivered": c.delivered,
        "marks_waiting": c.marks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;

    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    fn temp_dir() -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "daily-agent-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&d).unwrap();
        // A 0.5.x-style secret file: unit tests sign with it (their Keychain is in memory).
        webhook::load_or_create_secret(&d).unwrap();
        d
    }

    /// `(signature header, body)` of each request the mock received.
    type Received = Arc<Mutex<Vec<(String, Vec<u8>)>>>;

    /// A localhost webhook: answers each request with the next status in `codes`.
    struct Mock {
        url: String,
        got: Received,
    }

    fn mock(codes: Vec<u16>) -> Mock {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://127.0.0.1:{}/hook", l.local_addr().unwrap().port());
        let got = Arc::new(Mutex::new(Vec::new()));
        let g = got.clone();
        std::thread::spawn(move || {
            for code in codes {
                let Ok((mut s, _)) = l.accept() else { return };
                let mut r = BufReader::new(s.try_clone().unwrap());
                let (mut len, mut sig) = (0usize, String::new());
                loop {
                    let mut line = String::new();
                    r.read_line(&mut line).unwrap();
                    let l = line.trim_end();
                    if l.is_empty() {
                        break;
                    }
                    let lower = l.to_ascii_lowercase();
                    if let Some(v) = lower.strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap();
                    }
                    if lower.starts_with("x-daily-signature:") {
                        sig = l["x-daily-signature:".len()..].trim().to_owned();
                    }
                }
                let mut body = vec![0; len];
                r.read_exact(&mut body).unwrap();
                g.lock().unwrap().push((sig, body));
                let _ = write!(
                    s,
                    "HTTP/1.1 {code} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
            }
        });
        Mock { url, got }
    }

    fn cfg(url: &str) -> Connection {
        Connection {
            webhook_url: url.into(),
            agent_name: Some("Ada".into()),
            auth: daily_connection::AuthMode::Hmac,
        }
    }

    fn fix() -> Request {
        Request::Fix {
            item: AgentItem {
                kind: AgentItemType::Pr,
                id: "pr-1".into(),
            },
            prompt: None,
        }
    }

    #[test]
    fn requests_are_signed_delivered_and_answered() {
        let d = temp_dir();
        let m = mock(vec![200]);
        let mut store = Store::open(&d.join("cache.db")).unwrap();
        let now = Utc::now();
        let id = request_in(&store, fix(), now).unwrap();
        assert_eq!(
            pending_in(&store, &id, true).unwrap().delivery,
            AgentDelivery::Queued
        );

        let events = std::cell::RefCell::new(Vec::new());
        let mut w = Worker::new(Box::new(curl_send));
        w.step(&mut store, Some(&cfg(&m.url)), &d, now, &|e| {
            events.borrow_mut().push(e)
        })
        .unwrap();
        let got = m.got.lock().unwrap().clone();
        assert_eq!(got.len(), 1);
        let (sig, body) = &got[0];
        let secret = webhook::load_or_create_secret(&d).unwrap();
        assert!(
            secret.verify(sig, body),
            "signature verifies with the secret file"
        );
        let v: Value = serde_json::from_slice(body).unwrap();
        assert_eq!(v["kind"], "fix");
        assert_eq!(v["request_id"], id.as_str());
        assert_eq!(v["item"], json!({"type": "pr", "id": "pr-1"}));
        assert!(matches!(
            &events.borrow()[0],
            SyncEvent::AgentRequest {
                state: AgentDelivery::Delivered,
                ..
            }
        ));
        assert_eq!(
            pending_in(&store, &id, true).unwrap().delivery,
            AgentDelivery::Delivered
        );

        // The agent answers via `nod ingest agent`.
        let mut ans = daily_agentlink::ingest::sample_agent();
        ans["items"][0]["request_id"] = json!(id);
        let ev = std::cell::RefCell::new(Vec::new());
        let out = crate::ingest::ingest_agent(&store, &ans, &|e| ev.borrow_mut().push(e)).unwrap();
        assert_eq!(out["new"], 1);
        let p = pending_in(&store, &id, true).unwrap();
        assert_eq!(p.delivery, AgentDelivery::Answered);
        let r = p.result.unwrap();
        assert_eq!(r.proposal.unwrap().actions.len(), 1);
        assert_eq!(r.item.unwrap().id, "pr-1");
        assert!(matches!(&ev.borrow()[0], SyncEvent::AgentResult(_)));

        // Unknown request ids are ignored with a warning.
        ans["items"][0]["request_id"] = json!("not-ours");
        let out = crate::ingest::ingest_agent(&store, &ans, &|_| {}).unwrap();
        assert_eq!(out["ignored"], 1);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn failures_back_off_and_survive_a_restart() {
        let d = temp_dir();
        let db = d.join("cache.db");
        let m = mock(vec![500, 204]);
        let now = Utc::now();
        let id = {
            let mut store = Store::open(&db).unwrap();
            let id = request_in(&store, fix(), now).unwrap();
            let mut w = Worker::new(Box::new(curl_send));
            w.step(&mut store, Some(&cfg(&m.url)), &d, now, &|_| {})
                .unwrap();
            match pending_in(&store, &id, true).unwrap().delivery {
                AgentDelivery::Retrying {
                    attempts, error, ..
                } => {
                    assert_eq!(attempts, 1);
                    assert!(error.contains("HTTP 500"));
                    assert!(!error.contains("127.0.0.1"), "errors never carry the URL");
                }
                other => panic!("{other:?}"),
            }
            id
        };
        // "Restart": a new connection and worker; not due yet, then due after the backoff.
        let mut store = Store::open(&db).unwrap();
        let mut w = Worker::new(Box::new(curl_send));
        w.step(&mut store, Some(&cfg(&m.url)), &d, now, &|_| {})
            .unwrap();
        assert_eq!(m.got.lock().unwrap().len(), 1);
        store.outbox_retry_all(Utc::now().timestamp()).unwrap();
        w.step(&mut store, Some(&cfg(&m.url)), &d, Utc::now(), &|_| {})
            .unwrap();
        assert_eq!(
            pending_in(&store, &id, true).unwrap().delivery,
            AgentDelivery::Delivered
        );
        assert_eq!(backoff(1), 5);
        assert_eq!(backoff(3), 20);
        assert_eq!(backoff(30), MAX_BACKOFF_SECS);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn marks_are_coalesced_and_batched() {
        let d = temp_dir();
        let mut store = Store::open(&d.join("cache.db")).unwrap();
        let t0 = Utc::now();
        let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        mark_in(&store, &ids(&["m1", "m2", "m3"]), true, t0).unwrap();
        mark_in(&store, &ids(&["m2"]), false, t0).unwrap(); // last wins
        let sent = Arc::new(Mutex::new(Vec::new()));
        let s = sent.clone();
        let mut w = Worker::new(Box::new(move |_: &AgentConfig, b: &[u8], _: &[Header]| {
            s.lock()
                .unwrap()
                .push(serde_json::from_slice::<Value>(b).unwrap());
            Ok(200)
        }));
        let c = cfg("https://example.invalid/hook");
        // Not settled yet: nothing goes out.
        w.step(&mut store, Some(&c), &d, t0, &|_| {}).unwrap();
        assert!(sent.lock().unwrap().is_empty());
        let t1 = t0 + chrono::Duration::seconds(MARK_FLUSH_SECS + 1);
        w.step(&mut store, Some(&c), &d, t1, &|_| {}).unwrap();
        let v = sent.lock().unwrap().clone();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0]["kind"], "mark_read");
        assert_eq!(v[0]["mail_ids"], json!(["m1", "m3"]));
        assert_eq!(v[1]["kind"], "mark_unread");
        assert_eq!(v[1]["mail_ids"], json!(["m2"]));
        // Another mark right after a flush waits for the 5 s window.
        mark_in(&store, &ids(&["m4"]), true, t1).unwrap();
        w.step(
            &mut store,
            Some(&c),
            &d,
            t1 + chrono::Duration::seconds(2),
            &|_| {},
        )
        .unwrap();
        assert_eq!(sent.lock().unwrap().len(), 2);
        w.step(
            &mut store,
            Some(&c),
            &d,
            t1 + chrono::Duration::seconds(6),
            &|_| {},
        )
        .unwrap();
        assert_eq!(sent.lock().unwrap().len(), 3);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn without_a_config_requests_wait() {
        let d = temp_dir();
        let mut store = Store::open(&d.join("cache.db")).unwrap();
        let id = request_in(
            &store,
            Request::Ask {
                prompt: "What should I do next?".into(),
                item: None,
            },
            Utc::now(),
        )
        .unwrap();
        let events = std::cell::RefCell::new(Vec::new());
        let mut w = Worker::new(Box::new(|_: &AgentConfig, _: &[u8], _: &[Header]| {
            panic!("no send")
        }));
        for _ in 0..2 {
            w.step(&mut store, None, &d, Utc::now(), &|e| {
                events.borrow_mut().push(e)
            })
            .unwrap();
        }
        assert_eq!(events.borrow().len(), 1, "reported once");
        assert_eq!(
            pending_in(&store, &id, false).unwrap().delivery,
            AgentDelivery::NotConfigured
        );
        let s = status_json(&store).unwrap();
        assert_eq!(s["outbox"]["pending"], 1);
        let text = s.to_string();
        assert!(!text.contains("webhook_url\":\"http"), "{text}");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn approve_and_dismiss_bodies() {
        let d = temp_dir();
        let store = Store::open(&d.join("cache.db")).unwrap();
        let id = request_in(
            &store,
            Request::Approve {
                request_id: "fix-1".into(),
                action_id: "a1".into(),
                edited_text: Some("Hi Ada".into()),
            },
            Utc::now(),
        )
        .unwrap();
        let e = store.outbox_get(&id).unwrap().unwrap();
        let v: Value = serde_json::from_str(&e.body).unwrap();
        assert_eq!(
            v["approve"],
            // An unknown proposal: every field is still there (kind/params unknown).
            json!({"action_id": "a1", "kind": "", "params": null, "inputs": {}, "matter_id": null,
                   "request_id": "fix-1", "action": null, "edited_text": "Hi Ada"})
        );
        let r = request_in(
            &store,
            Request::Dismiss {
                request_id: "fix-1".into(),
                action_id: None,
                comment: None,
            },
            Utc::now(),
        );
        assert!(r.is_ok());
        assert!(
            request_in(
                &store,
                Request::Ask {
                    prompt: " ".into(),
                    item: None
                },
                Utc::now()
            )
            .is_err()
        );
        let id = request_in(
            &store,
            Request::Act {
                item: AgentItem {
                    kind: AgentItemType::Event,
                    id: "ev-1".into(),
                },
                prompt: "Move it to Friday".into(),
            },
            Utc::now(),
        )
        .unwrap();
        let e = store.outbox_get(&id).unwrap().unwrap();
        let v: Value = serde_json::from_str(&e.body).unwrap();
        assert_eq!(v["kind"], "act");
        assert_eq!(v["prompt"], "Move it to Friday");
        assert_eq!(v["item"], json!({"type": "event", "id": "ev-1"}));
        let _ = std::fs::remove_dir_all(d);
    }

    fn push_matters(store: &mut Store, v: Value) {
        let b = daily_agentlink::ingest::parse_matters(&v).unwrap();
        crate::ingest::apply_matters(store, b, Utc::now()).unwrap();
    }

    #[test]
    fn step_ticks_survive_pushes_and_are_batched() {
        let d = temp_dir();
        let mut store = Store::open(&d.join("cache.db")).unwrap();
        push_matters(&mut store, daily_agentlink::ingest::sample_matters());
        let t0 = Utc::now();
        store
            .tick_step("m-example-grid", "s1", true, t0.timestamp())
            .unwrap();
        store
            .tick_step("m-example-grid", "s2", true, t0.timestamp())
            .unwrap();
        store
            .tick_step("m-example-grid", "s2", false, t0.timestamp())
            .unwrap(); // last wins
        // The agent pushes again with s1 still open: the local tick is kept.
        push_matters(&mut store, daily_agentlink::ingest::sample_matters());
        let m = store.matters().unwrap().pop().unwrap();
        assert!(m.next_steps[0].done);
        assert!(!m.next_steps[1].done);
        let sent = Arc::new(Mutex::new(Vec::new()));
        let s = sent.clone();
        let mut w = Worker::new(Box::new(move |_: &AgentConfig, b: &[u8], _: &[Header]| {
            s.lock()
                .unwrap()
                .push(serde_json::from_slice::<Value>(b).unwrap());
            Ok(200)
        }));
        let c = cfg("https://example.invalid/hook");
        w.step(&mut store, Some(&c), &d, t0, &|_| {}).unwrap();
        assert!(sent.lock().unwrap().is_empty(), "settles first");
        let t1 = t0 + chrono::Duration::seconds(MARK_FLUSH_SECS + 1);
        w.step(&mut store, Some(&c), &d, t1, &|_| {}).unwrap();
        let v = sent.lock().unwrap().clone();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0]["kind"], "step_done");
        assert_eq!(
            v[0]["matter"],
            json!({"id": "m-example-grid", "step_id": "s1"})
        );
        assert_eq!(v[0]["title"], "Done: Send the signed single-line diagram");
        assert_eq!(v[1]["kind"], "step_undone");
        // Bookkeeping is not listed in the activity tray.
        assert!(activity_in(&store, t1).unwrap().is_empty());
        // A matter that disappears takes its ticks with it.
        push_matters(
            &mut store,
            json!({"schema": "v1", "mode": "replace", "items": []}),
        );
        assert!(store.matters().unwrap().is_empty());
        push_matters(&mut store, daily_agentlink::ingest::sample_matters());
        assert!(!store.matters().unwrap()[0].next_steps[0].done);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn titles_and_activity_states() {
        let d = temp_dir();
        let mut store = Store::open(&d.join("cache.db")).unwrap();
        push_matters(&mut store, daily_agentlink::ingest::sample_matters());
        let t0 = Utc::now() - chrono::Duration::minutes(10);
        let mref = |step: Option<&str>| MatterRef {
            id: "m-example-grid".into(),
            step_id: step.map(Into::into),
        };
        let a = request_in(
            &store,
            Request::DoIt {
                matter: mref(None),
                prompt: None,
                step_ids: Vec::new(),
            },
            t0,
        )
        .unwrap();
        let b = request_in(
            &store,
            Request::DoIt {
                matter: mref(Some("s1")),
                prompt: Some("  ".into()),
                step_ids: Vec::new(),
            },
            t0,
        )
        .unwrap();
        let c = request_in(
            &store,
            Request::Act {
                item: AgentItem {
                    kind: AgentItemType::Matter,
                    id: "m-example-grid".into(),
                },
                prompt: "ask the installer for a new date please, before friday".into(),
            },
            t0,
        )
        .unwrap();
        let ask = request_in(
            &store,
            Request::Ask {
                prompt: "what is waiting on me".into(),
                item: None,
            },
            t0,
        )
        .unwrap();
        let body = |id: &str| -> Value {
            serde_json::from_str(&store.outbox_get(id).unwrap().unwrap().body).unwrap()
        };
        assert_eq!(
            body(&a)["title"],
            "Do it for me: Example Street depot: grid connection"
        );
        assert_eq!(body(&a)["matter"], json!({"id": "m-example-grid"}));
        assert!(body(&b).get("prompt").is_none());
        assert_eq!(
            body(&b)["title"],
            "Do it for me: Send the signed single-line diagram"
        );
        assert_eq!(
            body(&c)["title"],
            "Ask the installer for a new date please… · Example Street depot: grid connection"
        );
        assert_eq!(body(&ask)["title"], "Asking: What is waiting on me");

        let state = |id: &str, now| {
            activity_in(&store, now)
                .unwrap()
                .into_iter()
                .find(|e| e.request_id == id)
                .map(|e| (e.state, e.seen))
        };
        assert_eq!(state(&a, Utc::now()), Some((ActivityState::Queued, true)));
        store.outbox_delivered(&a, t0.timestamp()).unwrap();
        store.outbox_delivered(&c, t0.timestamp()).unwrap();
        assert_eq!(state(&a, Utc::now()), Some((ActivityState::Sent, true)));

        let push = |id: &str, kind: &str, status: &str, extra: Value, at| {
            let mut item = json!({"request_id": id, "kind": kind, "status": status});
            for (k, v) in extra.as_object().unwrap() {
                item[k] = v.clone();
            }
            let b = daily_agentlink::ingest::parse_agent(&json!({"schema": "v1", "items": [item]}))
                .unwrap();
            crate::ingest::apply_agent(&store, b, at).unwrap();
        };
        let t1 = t0 + chrono::Duration::minutes(1);
        push(&a, "do_it", "running", json!({}), t1);
        assert_eq!(state(&a, Utc::now()), Some((ActivityState::Running, true)));
        push(
            &a,
            "do_it",
            "needs_you",
            json!({"summary": "Which date suits you?"}),
            t1,
        );
        assert_eq!(
            state(&a, Utc::now()),
            Some((ActivityState::NeedsYou, false))
        );
        // A proposal waiting for approval needs the user too.
        push(
            &c,
            "act",
            "done",
            json!({"proposal": {"summary": "Ask for a date", "actions": [{
                "action_id": "a1", "type": "send_mail", "title": "Send", "preview": "Mail the installer",
                "to": [{"email": "installer@example.invalid"}], "editable_text": "Hi"}]}}),
            t1,
        );
        let all = activity_in(&store, Utc::now()).unwrap();
        let ce = all.iter().find(|e| e.request_id == c).unwrap();
        assert_eq!(ce.state, ActivityState::NeedsYou);
        assert!(ce.has_proposal);
        assert_eq!(ce.matter_id.as_deref(), Some("m-example-grid"));
        let counts = ActivityCounts::of(&all);
        assert_eq!((counts.needs_you, counts.queued, counts.unseen), (2, 2, 2));

        // Seen in the tray; a later result makes it unseen again.
        store
            .outbox_mark_seen(Some(std::slice::from_ref(&a)), t1.timestamp() + 1)
            .unwrap();
        assert_eq!(state(&a, Utc::now()), Some((ActivityState::NeedsYou, true)));
        let t2 = t1 + chrono::Duration::minutes(1);
        push(
            &a,
            "do_it",
            "done",
            json!({"summary": "Sent", "link": "https://mail.example.invalid/t/1"}),
            t2,
        );
        let ae = activity_in(&store, Utc::now())
            .unwrap()
            .into_iter()
            .find(|e| e.request_id == a)
            .unwrap();
        assert_eq!((ae.state, ae.seen), (ActivityState::Done, false));
        assert_eq!(ae.matter_id.as_deref(), Some("m-example-grid"));
        assert_eq!(ae.link.as_deref(), Some("https://mail.example.invalid/t/1"));
        assert_eq!(ae.summary.as_deref(), Some("Sent"));
        assert_eq!(ae.finished_at, Some(t2));
        // Finished items leave the list after 24 h; in-flight ones stay.
        let later = t2 + chrono::Duration::hours(25);
        assert_eq!(state(&a, later), None);
        assert_eq!(state(&b, later).map(|s| s.0), Some(ActivityState::Queued));
        store
            .outbox_mark_seen(None, Utc::now().timestamp() + 5)
            .unwrap();
        assert_eq!(
            ActivityCounts::of(&activity_in(&store, Utc::now()).unwrap()).unseen,
            0
        );
        let _ = std::fs::remove_dir_all(d);
    }

    fn agent_push(store: &Store, items: Value, at: DateTime<Utc>) {
        let b =
            daily_agentlink::ingest::parse_agent(&json!({"schema": "v1", "items": items})).unwrap();
        crate::ingest::apply_agent(store, b, at).unwrap();
    }

    #[test]
    fn approve_carries_the_verbatim_action_and_expired_proposals_can_rerun() {
        let d = temp_dir();
        let store = Store::open(&d.join("cache.db")).unwrap();
        let t0 = Utc::now() - chrono::Duration::minutes(5);
        let item = AgentItem {
            kind: AgentItemType::Mail,
            id: "mail-1".into(),
        };
        let fix = request_in(
            &store,
            Request::Fix {
                item: item.clone(),
                prompt: Some("sort out the delivery".into()),
            },
            t0,
        )
        .unwrap();
        let action = json!({
            "action_id": "a1",
            "type": "reply_mail",
            "title": "Reply with the date",
            "preview": "Reply to the supplier: Thursday works.",
            "editable_text": "Thursday works.",
            "to": [{"name": "Sam Example", "email": "sam@example.invalid"}],
            "subject": "Re: Delivery date?",
            "exec": {"thread_id": "thr-9", "message_id": "msg-3",
                     "arc": {"entity": "site", "id": "site-77", "note": {"text": "Booked", "tags": ["x"]}}}
        });
        let mut proposed = action.clone();
        proposed["status"] = json!("proposed");
        agent_push(
            &store,
            json!([{"request_id": fix, "kind": "fix", "status": "done",
                    "proposal": {"summary": "Reply", "actions": [proposed]}}]),
            t0,
        );
        // A later status-only update keeps the stored action.
        agent_push(
            &store,
            json!([{"request_id": fix, "kind": "fix", "status": "done",
                    "proposal": {"actions": [{"action_id": "a1", "status": "proposed", "link": "https://mail.example.invalid/t/9"}]}}]),
            t0,
        );
        let approve = |action_id: &str| {
            request_in(
                &store,
                Request::Approve {
                    request_id: fix.clone(),
                    action_id: action_id.into(),
                    edited_text: Some("Thursday 10:00 works.".into()),
                },
                t0,
            )
            .unwrap()
        };
        let ap = approve("a1");
        let body: Value =
            serde_json::from_str(&store.outbox_get(&ap).unwrap().unwrap().body).unwrap();
        assert_eq!(body["approve"]["action"], action, "verbatim, incl. exec");
        assert_eq!(body["approve"]["request_id"], json!(fix));
        assert_eq!(body["approve"]["edited_text"], "Thursday 10:00 works.");
        assert_eq!(body["title"], "Approved: Reply with the date");
        // Unknown action: still sent, with action null.
        let unknown = approve("a9");
        let body: Value =
            serde_json::from_str(&store.outbox_get(&unknown).unwrap().unwrap().body).unwrap();
        assert!(body["approve"]["action"].is_null());

        // The agent reports the approved action failed: the proposal expired.
        store.outbox_delivered(&ap, t0.timestamp()).unwrap();
        let t1 = t0 + chrono::Duration::minutes(1);
        agent_push(
            &store,
            json!([{"request_id": fix, "kind": "fix", "status": "done",
                    "proposal": {"actions": [{"action_id": "a1", "status": "failed",
                        "error": "I can no longer see this proposal", "error_code": "proposal_expired"}]}}]),
            t1,
        );
        let find = |id: &str| {
            activity_in(&store, Utc::now())
                .unwrap()
                .into_iter()
                .find(|e| e.request_id == id)
                .unwrap()
        };
        let e = find(&ap);
        assert_eq!(e.state, ActivityState::Failed);
        assert!(e.expired);
        assert!(!find(&unknown).expired);

        // "Run Fix again": the original kind, item and prompt under a new id.
        let again = retry_in(&store, &ap, t1).unwrap();
        assert_ne!(again, fix);
        let b: Value =
            serde_json::from_str(&store.outbox_get(&again).unwrap().unwrap().body).unwrap();
        let o: Value =
            serde_json::from_str(&store.outbox_get(&fix).unwrap().unwrap().body).unwrap();
        assert_eq!(b["kind"], "fix");
        assert_eq!(b["item"], json!({"type": "mail", "id": "mail-1"}));
        assert_eq!(b["prompt"], o["prompt"]);
        assert_eq!(b["title"], o["title"]);
        assert_eq!(b["request_id"], json!(again));
        assert_eq!(find(&ap).retried_as.as_deref(), Some(again.as_str()));
        assert_eq!(find(&fix).retried_as.as_deref(), Some(again.as_str()));
        assert_eq!(find(&again).retry_of.as_deref(), Some(fix.as_str()));
        assert_eq!(find(&again).state, ActivityState::Queued);

        // The other signal: the approve's own result fails with the error text.
        let act = request_in(
            &store,
            Request::Act {
                item: item.clone(),
                prompt: "ask for a new date".into(),
            },
            t1,
        )
        .unwrap();
        agent_push(
            &store,
            json!([{"request_id": act, "kind": "act", "status": "done",
                    "proposal": {"summary": "Ask", "actions": [action]}}]),
            t1,
        );
        let ap2 = request_in(
            &store,
            Request::Approve {
                request_id: act.clone(),
                action_id: "a1".into(),
                edited_text: None,
            },
            t1,
        )
        .unwrap();
        agent_push(
            &store,
            json!([{"request_id": ap2, "kind": "approve", "status": "failed",
                    "error": "Proposal expired. Run it again."}]),
            t1,
        );
        assert!(find(&ap2).expired);
        let again2 = retry_in(&store, &ap2, t1).unwrap();
        let b: Value =
            serde_json::from_str(&store.outbox_get(&again2).unwrap().unwrap().body).unwrap();
        assert_eq!(b["kind"], "act");
        assert_eq!(b["prompt"], "ask for a new date");
        assert_eq!(b["item"], json!({"type": "mail", "id": "mail-1"}));
        // Only fix/act/do_it (or an approve/dismiss of one) can be re-run.
        let ask = request_in(
            &store,
            Request::Ask {
                prompt: "hi".into(),
                item: None,
            },
            t1,
        )
        .unwrap();
        assert!(retry_in(&store, &ask, t1).is_err());
        let _ = std::fs::remove_dir_all(d);
    }

    fn push_mail(store: &mut Store, items: Value, at: DateTime<Utc>) -> Vec<SyncEvent> {
        let b = daily_agentlink::ingest::parse_mail(
            &json!({"schema": "v1", "source": "gmail", "mode": "merge", "items": items}),
        )
        .unwrap();
        crate::ingest::apply_mail(store, b, at).unwrap().1
    }

    fn msg(id: &str, from: &str, date: DateTime<Utc>) -> Value {
        json!({"id": id, "thread_id": "thr-1", "from": {"email": from},
               "subject": "Delivery date?", "snippet": "When?", "date": date.to_rfc3339(),
               "unread": false})
    }

    fn guard_of(store: &Store, id: &str, action: &str) -> Option<daily_core::ReplyGuard> {
        stored_result(store, id)?
            .proposal?
            .actions
            .into_iter()
            .find(|a| a.action_id == action)?
            .reply_guard
    }

    #[test]
    fn proposed_replies_are_blocked_once_the_user_replied() {
        let d = temp_dir();
        let mut store = Store::open(&d.join("cache.db")).unwrap();
        assert!(crate::providers::set_mail_me(&store, &["not an address".into()]).is_err());
        assert_eq!(
            crate::providers::set_mail_me(
                &store,
                &["You@Example.invalid".into(), "you@example.invalid".into()]
            )
            .unwrap(),
            1
        );
        let t0 = Utc::now() - chrono::Duration::hours(2);
        push_mail(
            &mut store,
            json!([msg("m1", "sam@example.invalid", t0)]),
            t0,
        );
        let fix = request_in(
            &store,
            Request::Fix {
                item: AgentItem {
                    kind: AgentItemType::Mail,
                    id: "m1".into(),
                },
                prompt: None,
            },
            t0,
        )
        .unwrap();
        let t1 = t0 + chrono::Duration::minutes(10);
        agent_push(
            &store,
            json!([{"request_id": fix, "kind": "fix", "status": "done", "proposal": {
            "summary": "Reply and forward",
            "actions": [
                {"action_id": "reply", "type": "reply_mail", "title": "Reply", "preview": "Reply: Thursday",
                 "to": [{"email": "sam@example.invalid"}], "editable_text": "Thursday."},
                {"action_id": "fwd", "type": "forward_mail", "title": "Forward", "preview": "To Ada",
                 "to": [{"email": "ada@example.invalid"}]}
            ]}}]),
            t1,
        );
        assert_eq!(guard_of(&store, &fix, "reply"), None);
        let state = |store: &Store| {
            activity_in(store, Utc::now())
                .unwrap()
                .into_iter()
                .find(|e| e.request_id == fix)
                .unwrap()
                .state
        };
        assert_eq!(state(&store), ActivityState::NeedsYou);

        // The user replies from their own mail client; the agent pushes the sent message.
        let t2 = t1 + chrono::Duration::minutes(5);
        let ev = push_mail(
            &mut store,
            json!([msg("m2", "YOU@example.invalid", t2)]),
            t2,
        );
        let changed: Vec<&AgentResult> = ev
            .iter()
            .filter_map(|e| match e {
                SyncEvent::AgentResult(r) => Some(r),
                _ => None,
            })
            .collect();
        assert_eq!(changed.len(), 1);
        assert_eq!(
            guard_of(&store, &fix, "reply"),
            Some(daily_core::ReplyGuard::RepliedByYou)
        );
        assert_eq!(
            guard_of(&store, &fix, "fwd"),
            None,
            "forwards are not replies"
        );
        // The forward still waits for the user.
        assert_eq!(state(&store), ActivityState::NeedsYou);
        let err = request_in(
            &store,
            Request::Approve {
                request_id: fix.clone(),
                action_id: "reply".into(),
                edited_text: None,
            },
            t2,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("Already replied"), "{err}");
        assert!(
            request_in(
                &store,
                Request::Approve {
                    request_id: fix.clone(),
                    action_id: "fwd".into(),
                    edited_text: None,
                },
                t2,
            )
            .is_ok()
        );

        // A second proposal (send_mail via exec.thread_id) made before a newer incoming message.
        let act = request_in(
            &store,
            Request::Act {
                item: AgentItem {
                    kind: AgentItemType::Event,
                    id: "ev-1".into(),
                },
                prompt: "tell sam".into(),
            },
            t2,
        )
        .unwrap();
        let t3 = t2 + chrono::Duration::minutes(1);
        agent_push(
            &store,
            json!([{"request_id": act, "kind": "act", "status": "done", "proposal": {
                "summary": "Mail Sam",
                "actions": [{"action_id": "s", "type": "send_mail", "title": "Send", "preview": "Mail Sam",
                    "to": [{"email": "sam@example.invalid"}], "editable_text": "Hi", "exec": {"thread_id": "thr-1"}}]}}]),
            t3,
        );
        // The thread's latest message is already the user's own.
        assert_eq!(
            guard_of(&store, &act, "s"),
            Some(daily_core::ReplyGuard::RepliedByYou)
        );
        // Without the "me" list only a newer message blocks it.
        crate::providers::set_mail_me(&store, &[]).unwrap();
        refresh_reply_guards(&store, t3).unwrap();
        assert_eq!(guard_of(&store, &act, "s"), None);
        let t4 = t3 + chrono::Duration::minutes(1);
        push_mail(
            &mut store,
            json!([msg("m3", "sam@example.invalid", t4)]),
            t4,
        );
        assert_eq!(
            guard_of(&store, &act, "s"),
            Some(daily_core::ReplyGuard::NewerMessage)
        );
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn sync_now_one_at_a_time_and_spaced() {
        let d = temp_dir();
        let db = d.join("cache.db");
        let t0 = Utc::now() - chrono::Duration::hours(1);
        let secs = chrono::Duration::seconds;
        let (id, store) = {
            let store = Store::open(&db).unwrap();
            let id = sync_now_in(&store, t0).unwrap();
            (id, store)
        };
        let body: Value =
            serde_json::from_str(&store.outbox_get(&id).unwrap().unwrap().body).unwrap();
        assert_eq!(
            body,
            json!({"schema": "v1", "request_id": id, "kind": "sync",
                   "title": "Syncing everything", "scope": "all",
                   "preferences": crate::preferences::load()})
        );
        let state = |store: &Store, at| {
            activity_in(store, at)
                .unwrap()
                .into_iter()
                .find(|e| e.request_id == id)
                .map(|e| e.state)
        };
        assert_eq!(state(&store, t0), Some(ActivityState::Queued));
        // In flight, also after a restart.
        drop(store);
        let store = Store::open(&db).unwrap();
        assert_eq!(
            sync_now_in(&store, t0 + secs(5)),
            Err(SyncRefused::InFlight {
                request_id: id.clone(),
                since: t0
            })
        );
        store.outbox_delivered(&id, t0.timestamp()).unwrap();
        assert_eq!(state(&store, t0), Some(ActivityState::Running));
        for status in ["pending", "running"] {
            agent_push(
                &store,
                json!([{"request_id": id, "kind": "sync", "status": status}]),
                t0 + secs(30),
            );
            assert_eq!(state(&store, t0 + secs(30)), Some(ActivityState::Running));
            assert!(matches!(
                sync_now_in(&store, t0 + secs(100)),
                Err(SyncRefused::InFlight { .. })
            ));
        }
        agent_push(
            &store,
            json!([{"request_id": id, "kind": "sync", "status": "done", "summary": "Mail, calendar and matters refreshed"}]),
            t0 + secs(60),
        );
        assert_eq!(state(&store, t0 + secs(60)), Some(ActivityState::Done));
        // Done, but at most one per 2 minutes.
        assert_eq!(
            sync_now_in(&store, t0 + secs(90)),
            Err(SyncRefused::TooSoon {
                request_id: id.clone(),
                since: t0,
                retry_at: t0 + secs(SYNC_MIN_INTERVAL_SECS)
            })
        );
        let id2 = sync_now_in(&store, t0 + secs(SYNC_MIN_INTERVAL_SECS)).unwrap();
        assert_ne!(id2, id);
        // A failed sync ends it too.
        agent_push(
            &store,
            json!([{"request_id": id2, "kind": "sync", "status": "failed", "error": "Mail connector offline"}]),
            t0 + secs(150),
        );
        let id3 = sync_now_in(&store, t0 + secs(2 * SYNC_MIN_INTERVAL_SECS + 1)).unwrap();
        // One the agent never answers stops blocking after SYNC_STALE_SECS.
        let later = t0 + secs(2 * SYNC_MIN_INTERVAL_SECS + 1);
        assert!(matches!(
            sync_now_in(&store, later + secs(SYNC_STALE_SECS - 1)),
            Err(SyncRefused::InFlight { .. })
        ));
        assert_ne!(
            sync_now_in(&store, later + secs(SYNC_STALE_SECS)).unwrap(),
            id3
        );
        // Sync bodies are exact: no other fields, scope only "all" and only for sync.
        let mut b = RequestBody::new("r".into(), AgentKind::Sync);
        assert!(b.validate().is_err());
        b.scope = Some("mail".into());
        assert!(b.validate().is_err());
        b.scope = Some("all".into());
        b.validate().unwrap();
        b.prompt = Some("x".into());
        assert!(b.validate().is_err());
        let mut a = RequestBody::new("r".into(), AgentKind::Ask);
        a.prompt = Some("x".into());
        a.scope = Some("all".into());
        assert!(a.validate().is_err());
        let _ = std::fs::remove_dir_all(d);
    }

    /// The real case (structure only, fabricated names): Do it for me -> proposal of 3 actions,
    /// approve a2 + a3, dismiss a1, results arrive per action on the original request and on
    /// the approve/dismiss requests. The tray must end "done" and the card must show
    /// dismissed / sent / done.
    #[test]
    fn replay_do_it_with_three_actions() {
        use daily_core::ActionStatus as A;
        let d = temp_dir();
        let mut store = Store::open(&d.join("cache.db")).unwrap();
        let t0 = Utc::now() - chrono::Duration::minutes(30);
        let at = |m: i64| t0 + chrono::Duration::minutes(m);
        // The agent pushes the matter in MERGE mode.
        push_matters(
            &mut store,
            json!({"schema": "v1", "mode": "merge", "items": [{
                "id": "m-example-fuse", "title": "Example site: fuse upgrade", "status": "Waiting on the grid operator",
                "state": "waiting", "priority": 1, "updated_at": t0.to_rfc3339(),
                "next_steps": [{"id": "s1", "text": "Order the meter change"}, {"id": "s2", "text": "Book the electrician"}],
                "do_it": {"label": "Do it for me", "preview": "Mail the grid operator and note it in Arc"}}]}),
        );
        let matter = MatterRef {
            id: "m-example-fuse".into(),
            step_id: None,
        };
        let a = request_in(
            &store,
            Request::DoIt {
                matter: matter.clone(),
                prompt: None,
                step_ids: Vec::new(),
            },
            at(0),
        )
        .unwrap();
        store.outbox_delivered(&a, at(0).timestamp()).unwrap();
        let state = |store: &Store, id: &str| {
            activity_in(store, Utc::now())
                .unwrap()
                .into_iter()
                .find(|e| e.request_id == id)
                .unwrap()
        };
        agent_push(
            &store,
            json!([{"request_id": a, "kind": "do_it", "status": "running"}]),
            at(1),
        );
        assert_eq!(state(&store, &a).state, ActivityState::Running);
        agent_push(
            &store,
            json!([{"request_id": a, "kind": "do_it", "status": "needs_you", "matter_id": "m-example-fuse",
                "proposal": {"summary": "Three steps", "actions": [
                    {"action_id": "a1", "type": "reply_mail", "title": "Reply to the installer", "preview": "Reply",
                     "to": [{"email": "installer@example.invalid"}], "editable_text": "Thanks", "status": "proposed"},
                    {"action_id": "a2", "type": "send_mail", "title": "Mail the grid operator", "preview": "Send",
                     "to": [{"email": "grid@example.invalid"}], "editable_text": "Hello", "status": "proposed",
                     "exec": {"subject": "Fuse upgrade"}},
                    {"action_id": "a3", "type": "arc_note", "title": "Note in Arc", "preview": "Add a note",
                     "status": "proposed", "exec": {"entity": "site", "id": "site-1", "note": "Requested"}}]}}]),
            at(2),
        );
        assert_eq!(state(&store, &a).state, ActivityState::NeedsYou);
        // Reopening Do it for me on the same matter shows this request.
        assert_eq!(
            existing_request_in(
                &store,
                AgentKind::DoIt,
                &Target::Matter(matter.clone()),
                at(3)
            ),
            Some(a.clone())
        );
        let approve = |id: &str| {
            request_in(
                &store,
                Request::Approve {
                    request_id: a.clone(),
                    action_id: id.into(),
                    edited_text: None,
                },
                at(4),
            )
            .unwrap()
        };
        let b2 = approve("a2");
        let b3 = approve("a3");
        let dm = request_in(
            &store,
            Request::Dismiss {
                request_id: a.clone(),
                action_id: Some("a1".into()),
                comment: None,
            },
            at(4),
        )
        .unwrap();
        let actions = |store: &Store| -> Vec<(String, A, Option<String>)> {
            stored_result(store, &a)
                .unwrap()
                .proposal
                .unwrap()
                .actions
                .into_iter()
                .map(|x| (x.action_id, x.status, x.link))
                .collect()
        };
        // Optimistic, before the agent says anything.
        let s: Vec<A> = actions(&store).into_iter().map(|x| x.1).collect();
        assert_eq!(s, [A::Dismissed, A::Approved, A::Approved]);
        assert_eq!(state(&store, &a).state, ActivityState::Running);
        for id in [&b2, &b3, &dm] {
            store.outbox_delivered(id, at(4).timestamp()).unwrap();
        }
        // Per-action upserts on the original request; the request-level status stays needs_you,
        // and the agent re-pushes a1 as proposed (it never saw the dismiss).
        agent_push(
            &store,
            json!([{"request_id": a, "kind": "do_it", "status": "needs_you",
                "proposal": {"actions": [{"action_id": "a1", "status": "proposed"},
                                         {"action_id": "a2", "status": "sending"}]}}]),
            at(5),
        );
        assert_eq!(actions(&store)[0].1, A::Dismissed, "never back to proposed");
        assert_eq!(actions(&store)[1].1, A::Sending);
        agent_push(
            &store,
            json!([{"request_id": a, "kind": "do_it", "status": "needs_you",
                "proposal": {"actions": [{"action_id": "a2", "status": "sent", "link": "https://mail.example.invalid/t/2"}]}}]),
            at(6),
        );
        // a3 is only reported through its approve request; it completes step s1.
        agent_push(
            &store,
            json!([{"request_id": b3, "kind": "approve", "status": "done", "link": "https://arc.example.invalid/site-1",
                    "matter_id": "m-example-fuse", "step_id": "s1"}]),
            at(7),
        );
        agent_push(
            &store,
            json!([{"request_id": b2, "kind": "approve", "status": "done"}]),
            at(7),
        );
        agent_push(
            &store,
            json!([{"request_id": dm, "kind": "dismiss", "status": "ok"}]),
            at(7),
        );
        let final_actions = actions(&store);
        assert_eq!(
            final_actions,
            [
                ("a1".into(), A::Dismissed, None),
                (
                    "a2".into(),
                    A::Sent,
                    Some("https://mail.example.invalid/t/2".into())
                ),
                (
                    "a3".into(),
                    A::Done,
                    Some("https://arc.example.invalid/site-1".into())
                ),
            ]
        );
        assert_eq!(state(&store, &a).state, ActivityState::Done);
        for id in [&b2, &b3, &dm] {
            assert_eq!(state(&store, id).state, ActivityState::Done, "{id}");
        }
        // Matter progress: s1 ticked locally (the agent did it), s2 untouched; no request queued.
        let m = store.matters().unwrap().pop().unwrap();
        assert!(m.next_steps[0].done && !m.next_steps[1].done);
        assert!(m.updated_at > t0, "the sent mail marked the matter updated");
        assert!(store.step_marks_since().unwrap().is_none());
        // Resolved (every action sent/done/dismissed): reopening starts a new request.
        assert_eq!(
            existing_request_in(
                &store,
                AgentKind::DoIt,
                &Target::Matter(matter.clone()),
                at(60)
            ),
            None
        );
        assert_eq!(
            existing_request_in(
                &store,
                AgentKind::DoIt,
                &Target::Matter(matter),
                at(7) + chrono::Duration::hours(25)
            ),
            None
        );
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn rejected_results_are_visible() {
        let d = temp_dir();
        let store = Store::open(&d.join("cache.db")).unwrap();
        let t0 = Utc::now();
        let ask = request_in(
            &store,
            Request::Ask {
                prompt: "status?".into(),
                item: None,
            },
            t0,
        )
        .unwrap();
        // Wrong kind: ignored with a warning on that request.
        agent_push(
            &store,
            json!([{"request_id": ask, "kind": "fix", "status": "done"}]),
            t0,
        );
        // Invalid payload: rejected, also shown on the request it named.
        let bad = json!({"schema": "v1", "items": [{"request_id": ask, "kind": "ask", "status": "finished"}]});
        assert!(crate::ingest::ingest_agent(&store, &bad, &|_| {}).is_err());
        let e = activity_in(&store, Utc::now())
            .unwrap()
            .into_iter()
            .find(|e| e.request_id == ask)
            .unwrap();
        assert!(
            e.warning.as_deref().is_some_and(|w| w.contains("rejected")),
            "{e:?}"
        );
        assert_eq!(ingest_warnings_in(&store, Utc::now()).len(), 2);
        assert_eq!(ActivityCounts::of(&[e]).warnings, 1);
        // Every documented value parses, at both levels.
        for s in [
            "pending",
            "running",
            "needs_you",
            "done",
            "ok",
            "failed",
            "error",
            "sent",
            "sending",
            "dismissed",
        ] {
            let v = json!({"schema": "v1", "items": [{"request_id": "r", "kind": "fix", "status": s,
                "proposal": {"actions": [{"action_id": "a", "status": s}]}}]});
            assert!(daily_agentlink::ingest::parse_agent(&v).is_ok(), "{s}");
        }
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn sync_state_for_the_button_and_tray() {
        let d = temp_dir();
        let db = d.join("cache.db");
        let store = Store::open(&db).unwrap();
        let t0 = Utc::now() - chrono::Duration::hours(1);
        let secs = chrono::Duration::seconds;
        assert_eq!(sync_state_in(&store, t0), SyncState::Idle);
        let id = sync_now_in(&store, t0).unwrap();
        assert_eq!(
            sync_state_in(&store, t0 + secs(10)),
            SyncState::Running {
                request_id: id.clone(),
                since: t0
            }
        );
        agent_push(
            &store,
            json!([{"request_id": id, "kind": "sync", "status": "running"}]),
            t0 + secs(5),
        );
        drop(store);
        let store = Store::open(&db).unwrap(); // survives a restart
        assert!(matches!(
            sync_state_in(&store, t0 + secs(100)),
            SyncState::Running { .. }
        ));
        // A running answer does not extend the timeout: no final result in 2 minutes.
        assert!(matches!(
            sync_state_in(&store, t0 + secs(SYNC_STALE_SECS)),
            SyncState::Failed { .. }
        ));
        agent_push(
            &store,
            json!([{"request_id": id, "kind": "sync", "status": "done"}]),
            t0 + secs(300),
        );
        assert_eq!(
            sync_state_in(&store, t0 + secs(301)),
            SyncState::Done {
                request_id: id,
                at: t0 + secs(300)
            }
        );
        let id2 = sync_now_in(&store, t0 + secs(400)).unwrap();
        agent_push(
            &store,
            json!([{"request_id": id2, "kind": "sync", "status": "failed", "error": "Mail connector offline"}]),
            t0 + secs(420),
        );
        assert!(matches!(
            sync_state_in(&store, t0 + secs(421)),
            SyncState::Failed { ref error, .. } if error == "Mail connector offline"
        ));
        // No answer at all: failed after SYNC_STALE_SECS, with a retry.
        let id3 = sync_now_in(&store, t0 + secs(600)).unwrap();
        assert!(matches!(
            sync_state_in(&store, t0 + secs(600 + SYNC_STALE_SECS)),
            SyncState::Failed { ref request_id, .. } if *request_id == id3
        ));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn matters_merge_upserts_and_deletes() {
        let d = temp_dir();
        let mut store = Store::open(&d.join("cache.db")).unwrap();
        push_matters(&mut store, daily_agentlink::ingest::sample_matters());
        let mut extra = daily_agentlink::ingest::sample_matters()["items"][0].clone();
        extra["id"] = json!("m-two");
        extra["status"] = json!("Second");
        push_matters(
            &mut store,
            json!({"schema": "v1", "mode": "merge", "items": [extra]}),
        );
        assert_eq!(store.matters().unwrap().len(), 2);
        let mut upd = daily_agentlink::ingest::sample_matters()["items"][0].clone();
        upd["status"] = json!("Connection date confirmed");
        push_matters(
            &mut store,
            json!({"schema": "v1", "mode": "merge", "items": [upd], "deleted": ["m-two"]}),
        );
        let v = store.matters().unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].status, "Connection date confirmed");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn act_chat_thread_on_a_matter() {
        use daily_core::matters::{Turn, TurnRole};
        use std::os::unix::fs::PermissionsExt;
        let d = temp_dir();
        crate::memory::set_path_for_tests(Some(d.join("nod").join("memory.sqlite")));
        let mut store = Store::open(&d.join("cache.db")).unwrap();
        push_matters(&mut store, daily_agentlink::ingest::sample_matters());
        let mid = "m-example-grid";
        let t0 = Utc::now() - chrono::Duration::hours(2);
        let at = |m: i64| t0 + chrono::Duration::minutes(m);
        let act = |text: &str, when| {
            request_in(
                &store,
                Request::Act {
                    item: AgentItem {
                        kind: AgentItemType::Matter,
                        id: mid.into(),
                    },
                    prompt: text.into(),
                },
                when,
            )
            .unwrap()
        };
        let body = |id: &str| -> Value {
            serde_json::from_str(&store.outbox_get(id).unwrap().unwrap().body).unwrap()
        };
        // First message: thread [] (present), matter_id = item.id, the message only in prompt.
        let r1 = act("Ask Sam for the meter number", at(0));
        let b = body(&r1);
        assert_eq!(b["kind"], "act");
        assert_eq!(b["schema"], "v1");
        assert_eq!(b["item"], json!({"type": "matter", "id": mid}));
        assert_eq!(b["matter_id"], mid);
        assert_eq!(b["thread"], json!([]));
        assert_eq!(b["memory"], json!({"decisions": [], "facts": []}));
        assert_eq!(b["prompt"], "Ask Sam for the meter number");
        // The agent works, then answers with a summary and a proposal.
        agent_push(
            &store,
            json!([{"request_id": r1, "kind": "act", "status": "running"}]),
            at(1),
        );
        assert_eq!(
            crate::memory::thread(mid).len(),
            1,
            "no agent turn while it only runs"
        );
        agent_push(
            &store,
            json!([{"request_id": r1, "kind": "act", "status": "done", "summary": "Drafted a mail to Sam.",
                "proposal": {"summary": "Mail Sam", "actions": [{"action_id": "a1", "type": "send_mail",
                    "title": "Ask for the meter number", "preview": "Send", "to": [{"email": "sam@example.invalid"}],
                    "editable_text": "Hi Sam", "status": "proposed"}]}}]),
            at(2),
        );
        let ap = request_in(
            &store,
            Request::Approve {
                request_id: r1.clone(),
                action_id: "a1".into(),
                edited_text: None,
            },
            at(3),
        )
        .unwrap();
        agent_push(
            &store,
            json!([{"request_id": ap, "kind": "approve", "status": "done"}]),
            at(4),
        );
        let t = crate::memory::thread(mid);
        assert_eq!(
            t.len(),
            2,
            "the agent turn is upserted, not appended: {t:?}"
        );
        assert_eq!(t[0].role, TurnRole::User);
        assert_eq!(t[1].role, TurnRole::Agent);
        assert_eq!(t[1].request_id, r1);
        assert_eq!(
            t[1].text,
            "Drafted a mail to Sam.\n[a1 send_mail: sent] Ask for the meter number"
        );
        // Second message carries both turns, oldest first, and not itself.
        let r2 = act("Thanks. Also book the electrician", at(5));
        let th: Vec<Turn> = serde_json::from_value(body(&r2)["thread"].clone()).unwrap();
        assert_eq!(th, t);
        // Do it for me on the same matter shows up as a turn too.
        request_in(
            &store,
            Request::DoIt {
                matter: MatterRef {
                    id: mid.into(),
                    step_id: None,
                },
                prompt: None,
                step_ids: Vec::new(),
            },
            at(6),
        )
        .unwrap();
        assert!(
            crate::memory::thread(mid)
                .last()
                .unwrap()
                .text
                .starts_with("Do it for me")
        );
        // A long message is cut to 4000 characters in later requests (stored whole).
        act(&"x".repeat(5000), at(7));
        let rl = act("right after the long one", at(8));
        let th: Vec<Turn> = serde_json::from_value(body(&rl)["thread"].clone()).unwrap();
        let sent_long = &th.last().unwrap().text;
        assert_eq!(
            sent_long.chars().count(),
            4001,
            "4000 characters plus the ellipsis"
        );
        assert!(sent_long.ends_with('…') && sent_long.starts_with("xxxx"));
        for i in 0..20 {
            act(&format!("message {i}"), at(10 + i));
        }
        let before = crate::memory::thread(mid);
        let rn = act("the newest message", at(40));
        let th: Vec<Turn> = serde_json::from_value(body(&rn)["thread"].clone()).unwrap();
        assert_eq!(th.len(), 20);
        assert_eq!(
            th,
            before[before.len() - 20..].to_vec(),
            "the last 20 before the new one"
        );
        assert!(th.iter().all(|x| x.text != "the newest message"));
        assert_eq!(th.last().unwrap().text, "message 19");
        let all = crate::memory::thread(mid);
        let long = all.iter().find(|x| x.text.starts_with("xxx")).unwrap();
        assert_eq!(long.text.chars().count(), 5000, "stored whole");
        // Permissions: dir 0700, the database (and its WAL files) 0600.
        let dir = d.join("nod");
        assert_eq!(
            std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        for e in std::fs::read_dir(&dir).unwrap() {
            let e = e.unwrap();
            assert!(e.file_name().to_string_lossy().starts_with("memory.sqlite"));
            assert_eq!(
                e.metadata().unwrap().permissions().mode() & 0o777,
                0o600,
                "{:?}",
                e.file_name()
            );
        }
        // Survives a restart: a new store, same thread.
        drop(store);
        let store = Store::open(&d.join("cache.db")).unwrap();
        assert_eq!(crate::memory::thread(mid), all);
        // Act on a non-matter item: no thread fields.
        let plain = request_in(
            &store,
            Request::Act {
                item: AgentItem {
                    kind: AgentItemType::Mail,
                    id: "mail-1".into(),
                },
                prompt: "archive it".into(),
            },
            at(50),
        )
        .unwrap();
        let b: Value =
            serde_json::from_str(&store.outbox_get(&plain).unwrap().unwrap().body).unwrap();
        assert!(b.get("thread").is_none() && b.get("matter_id").is_none());
        crate::memory::set_path_for_tests(None);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn thread_cap_and_cut() {
        let d = temp_dir();
        crate::memory::set_path_for_tests(Some(d.join("memory.sqlite")));
        let now = Utc::now();
        for i in 0..205 {
            crate::memory::add_user("m-cap", &format!("r{i}"), "hi", now).unwrap();
        }
        let t = crate::memory::thread("m-cap");
        assert_eq!(t.len(), crate::memory::MAX_TURNS);
        assert_eq!(t[0].request_id, "r5");
        assert_eq!(
            crate::memory::thread_for_request("m-cap").unwrap().len(),
            20
        );
        assert!(crate::memory::thread("m-other").is_empty());
        // Validation: a matter act needs thread, matter_id and memory; others may not carry them.
        let mut b = RequestBody::new("r".into(), AgentKind::Act);
        b.item = Some(AgentItem {
            kind: AgentItemType::Matter,
            id: "m-1".into(),
        });
        b.prompt = Some("hi".into());
        assert!(b.validate().is_err());
        b.matter_id = Some("m-1".into());
        b.thread = Some(Vec::new());
        assert!(b.validate().is_err(), "memory is required");
        b.memory = Some(Default::default());
        b.validate().unwrap();
        b.matter_id = Some("m-2".into());
        assert!(b.validate().is_err());
        let mut f = RequestBody::new("r".into(), AgentKind::Ask);
        f.prompt = Some("x".into());
        f.thread = Some(Vec::new());
        assert!(f.validate().is_err());
        f.thread = None;
        f.memory = Some(Default::default());
        assert!(f.validate().is_err(), "memory only with a matter");
        // The module never prints its texts.
        let src = include_str!("memory.rs");
        let store_src = include_str!("../../store/src/memory.rs");
        for s in [src, store_src] {
            assert!(!s.contains("println!") && !s.contains("eprintln!") && !s.contains("log::"));
            assert!(!s.contains("tracing::"));
        }
        crate::memory::set_path_for_tests(None);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn memory_on_requests_and_from_results() {
        use daily_core::matters::{Memory, MemorySource};
        let d = temp_dir();
        let db_path = d.join("nod").join("memory.sqlite");
        crate::memory::set_path_for_tests(Some(db_path.clone()));
        let mut store = Store::open(&d.join("cache.db")).unwrap();
        push_matters(&mut store, daily_agentlink::ingest::sample_matters());
        let mid = "m-example-grid";
        let t0 = Utc::now() - chrono::Duration::hours(1);
        let at = |m: i64| t0 + chrono::Duration::minutes(m);
        let body = |id: &str| -> Value {
            serde_json::from_str(&store.outbox_get(id).unwrap().unwrap().body).unwrap()
        };
        let on_matter = AgentItem {
            kind: AgentItemType::Matter,
            id: mid.into(),
        };
        // ask / fix / do_it about a matter: matter_id + memory (empty), no thread.
        let ask = request_in(
            &store,
            Request::Ask {
                prompt: "where are we?".into(),
                item: Some(on_matter.clone()),
            },
            at(0),
        )
        .unwrap();
        let b = body(&ask);
        assert_eq!(b["matter_id"], mid);
        assert_eq!(b["memory"], json!({"decisions": [], "facts": []}));
        assert!(b.get("thread").is_none());
        let fix = request_in(
            &store,
            Request::Fix {
                item: on_matter.clone(),
                prompt: None,
            },
            at(0),
        )
        .unwrap();
        assert_eq!(body(&fix)["memory"], json!({"decisions": [], "facts": []}));
        // Without a matter: neither field.
        let plain = request_in(
            &store,
            Request::Fix {
                item: AgentItem {
                    kind: AgentItemType::Mail,
                    id: "mail-1".into(),
                },
                prompt: None,
            },
            at(0),
        )
        .unwrap();
        let b = body(&plain);
        assert!(b.get("memory").is_none() && b.get("matter_id").is_none());
        // The agent answers the ask with memory_add: two decisions (one a duplicate), facts with
        // a key, a bad entry (warned, the rest kept) and an unknown field (ignored).
        agent_push(
            &store,
            json!([{"request_id": ask, "kind": "ask", "status": "done", "summary": "On track.",
                "memory_add": {
                    "decisions": [{"text": "Go with two meters per site"}, {"text": "Go with two meters per site"},
                                  {"text": "Use the example installer", "mood": "calm"}],
                    "facts": [{"key": "Meter-ID", "text": "meter-0001"}, {"text": ""},
                              {"key": "Contact", "text": "Sam is the site owner"}]}}]),
            at(1),
        );
        let m = crate::memory::memory(mid).unwrap();
        assert_eq!(m.decisions.len(), 2, "identical text deduped");
        assert_eq!(m.facts.len(), 2, "the empty fact skipped");
        let d0 = &m.decisions[0];
        assert!(d0.id.starts_with("d-") && d0.id.len() > 30);
        assert_eq!(d0.source, MemorySource::Agent);
        assert_eq!(d0.request_id.as_deref(), Some(ask.as_str()));
        assert_eq!(d0.ts.timestamp(), at(1).timestamp());
        assert!(m.facts[0].id.starts_with("f-"));
        assert!(
            ingest_warnings_in(&store, Utc::now())
                .iter()
                .any(|w| w.message.contains("facts[1].text")),
            "the bad entry is a warning"
        );
        // Same key replaces (keeps the id); memory_remove deletes; via the request's matter
        // (the result has no matter_id; the fix was on the matter).
        let meter_id = m.facts[0].id.clone();
        let contact_id = m.facts[1].id.clone();
        agent_push(
            &store,
            json!([{"request_id": fix, "kind": "fix", "status": "done",
                "memory_add": {"facts": [{"key": "Meter-ID", "text": "meter-0002"}]},
                "memory_remove": [contact_id, 42]}]),
            at(2),
        );
        let m = crate::memory::memory(mid).unwrap();
        assert_eq!(m.facts.len(), 1);
        assert_eq!(m.facts[0].id, meter_id);
        assert_eq!(m.facts[0].text, "meter-0002");
        assert_eq!(m.facts[0].request_id.as_deref(), Some(fix.as_str()));
        // Upsert by id; a memory_add on a result without any matter is a warning.
        let did = m.decisions[1].id.clone();
        agent_push(
            &store,
            json!([{"request_id": ask, "kind": "ask", "status": "done",
                "memory_add": {"decisions": [{"id": did, "text": "Use the second installer"}]}}]),
            at(3),
        );
        agent_push(
            &store,
            json!([{"request_id": plain, "kind": "fix", "status": "done",
                "memory_add": {"decisions": [{"text": "orphan"}]}}]),
            at(3),
        );
        let m = crate::memory::memory(mid).unwrap();
        assert_eq!(m.decisions.len(), 2);
        assert_eq!(
            m.decisions[1].text, "Use the second installer",
            "newest last"
        );
        // The next act carries it, newest last.
        let r = request_in(
            &store,
            Request::Act {
                item: on_matter.clone(),
                prompt: "next?".into(),
            },
            at(4),
        )
        .unwrap();
        let sent: Memory = serde_json::from_value(body(&r)["memory"].clone()).unwrap();
        assert_eq!(sent, m);
        // The user's own edits.
        let mine = crate::memory::add_fact(mid, Some("Budget"), "Under 20k").unwrap();
        crate::memory::edit_fact(&mine, Some("Budget"), "Under 25k").unwrap();
        crate::memory::delete(&m.decisions[0].id).unwrap();
        let rev = crate::memory::revision();
        let m = crate::memory::memory(mid).unwrap();
        assert_eq!(m.decisions.len(), 1);
        let f = m.facts.iter().find(|f| f.id == mine).unwrap();
        assert_eq!(
            (f.source, f.request_id.as_deref(), f.text.as_str()),
            (MemorySource::User, None, "Under 25k")
        );
        assert!(crate::memory::add_decision(mid, "  ").is_err());
        // Survives a restart (a fresh connection), and the cap of 50 newest on requests.
        drop(store);
        let store = Store::open(&d.join("cache.db")).unwrap();
        assert_eq!(crate::memory::memory(mid).unwrap(), m);
        assert_eq!(crate::memory::revision(), rev);
        for i in 0..60 {
            crate::memory::add_decision(mid, &format!("decision {i}")).unwrap();
        }
        let r = request_in(
            &store,
            Request::Act {
                item: on_matter,
                prompt: "and now?".into(),
            },
            at(5),
        )
        .unwrap();
        let b: Value = serde_json::from_str(&store.outbox_get(&r).unwrap().unwrap().body).unwrap();
        let ds = b["memory"]["decisions"].as_array().unwrap();
        assert_eq!(ds.len(), 50);
        assert_eq!(ds.last().unwrap()["text"], "decision 59");
        assert_eq!(b["memory"]["facts"].as_array().unwrap().len(), 2);
        let mode = |p: &std::path::Path| {
            use std::os::unix::fs::PermissionsExt;
            std::fs::metadata(p).unwrap().permissions().mode() & 0o777
        };
        assert_eq!(mode(db_path.parent().unwrap()), 0o700);
        assert_eq!(mode(&db_path), 0o600);
        crate::memory::set_path_for_tests(None);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn ingest_memory_file_merges() {
        let d = temp_dir();
        crate::memory::set_path_for_tests(Some(d.join("memory.sqlite")));
        let file = json!({"schema": 1, "source": "agent", "mode": "merge", "matters": [
            {"matter_id": "m-not-pushed-yet",
             "decisions": [{"text": "Two meters per site"}],
             "facts": [{"key": "Meter-ID", "text": "meter-0001 (from the example label)"}],
             "remove": []},
            {"matter_id": "m-second", "facts": [{"text": "no key", "extra": true}, {"id": 7, "text": "bad id"}]}]});
        let b = daily_agentlink::ingest::parse_memory(&file).unwrap();
        assert_eq!(b.warnings.len(), 1, "{:?}", b.warnings);
        assert!(
            b.warnings[0].starts_with("matters[1].facts[1].id"),
            "{:?}",
            b.warnings
        );
        let v = crate::memory::apply_batch(&b, Utc::now()).unwrap();
        assert_eq!(
            (v["matters"].as_u64(), v["added"].as_u64()),
            (Some(2), Some(3))
        );
        // Again, plus a new value for the key and a removal: merged, not duplicated.
        let fid = crate::memory::memory("m-second").unwrap().facts[0]
            .id
            .clone();
        let again = json!({"schema": 1, "mode": "merge", "matters": [
            {"matter_id": "m-not-pushed-yet", "decisions": [{"text": "Two meters per site"}],
             "facts": [{"key": "Meter-ID", "text": "meter-0002"}]},
            {"matter_id": "m-second", "remove": [fid]}]});
        let v = crate::memory::apply_batch(
            &daily_agentlink::ingest::parse_memory(&again).unwrap(),
            Utc::now(),
        )
        .unwrap();
        assert_eq!(
            (
                v["added"].as_u64(),
                v["replaced"].as_u64(),
                v["duplicates"].as_u64(),
                v["removed"].as_u64()
            ),
            (Some(0), Some(1), Some(1), Some(1))
        );
        let m = crate::memory::memory("m-not-pushed-yet").unwrap();
        assert_eq!((m.decisions.len(), m.facts.len()), (1, 1));
        assert_eq!(m.facts[0].text, "meter-0002");
        assert!(crate::memory::memory("m-second").unwrap().facts.is_empty());
        // The CLI output is counts only.
        let out = serde_json::to_string(&v).unwrap();
        assert!(!out.contains("meter-") && !out.contains("Two meters"));
        // The envelope is strict.
        for bad in [
            json!({"schema": 2, "matters": []}),
            json!({"schema": 1, "mode": "replace", "matters": []}),
            json!({"schema": 1, "matters": [{"decisions": []}]}),
            json!({"schema": 1}),
        ] {
            assert!(
                daily_agentlink::ingest::parse_memory(&bad).is_err(),
                "{bad}"
            );
        }
        crate::memory::set_path_for_tests(None);
        let _ = std::fs::remove_dir_all(d);
    }

    /// The params as the agent wrote them: unsorted keys, nesting, non-ASCII, numbers.
    const PARAMS: &str = r#"{"thread_id":"18c-example","to":["sam@example.invalid"],"subject":"Re: Café meter (€5)","z":1,"a":{"y":2.5,"b":[true,null]}}"#;

    fn new_action_json() -> Value {
        json!({"id": "a1", "label": "Reply to Sam with the meter number", "kind": "mail.reply",
               "description": "Replies in the thread \"Café meter\" to sam@example.invalid.",
               "params": serde_json::from_str::<Value>(PARAMS).unwrap(),
               "fields": [{"name": "body", "label": "Message", "type": "textarea",
                           "value": "Hi Sam, ...", "required": true}],
               "confirm_text": "Approve & send", "danger": false,
               "status": "proposed", "link": null, "error": null, "error_code": null})
    }

    /// v0.10.4: an approve with the agent's own text is byte-identical to before (no
    /// `edited_fields`, no `note`); an edited one names exactly the edited fields.
    #[test]
    fn approve_names_only_edited_fields() {
        let approve = |inputs: &[(&str, &str)]| {
            let d = temp_dir();
            let store = Store::open(&d.join("cache.db")).unwrap();
            let t0 = Utc::now() - chrono::Duration::minutes(10);
            let f = request_in(
                &store,
                Request::Fix {
                    item: AgentItem {
                        kind: AgentItemType::Mail,
                        id: "mail-1".into(),
                    },
                    prompt: None,
                },
                t0,
            )
            .unwrap();
            let mut a = new_action_json();
            a["fields"] = json!([
                {"name": "subject", "label": "Subject", "value": "Re: Meter"},
                {"name": "body", "label": "Message", "type": "textarea", "value": "Hi Sam, ..."}
            ]);
            agent_push(
                &store,
                json!([{"request_id": f, "kind": "fix", "status": "done",
                        "proposal": {"summary": "Reply", "actions": [a]}}]),
                t0,
            );
            let ap = request_in(
                &store,
                Request::ApproveAction {
                    owner: ActionOwner::Request(f),
                    action_id: "a1".into(),
                    inputs: inputs
                        .iter()
                        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                        .collect(),
                },
                t0,
            )
            .unwrap();
            store.outbox_get(&ap).unwrap().unwrap().body
        };
        let plain = approve(&[("subject", "Re: Meter"), ("body", "Hi Sam, ...")]);
        assert!(!plain.contains("edited_fields") && !plain.contains("\"note\""));
        let v: Value = serde_json::from_str(&plain).unwrap();
        assert_eq!(
            v["approve"]["inputs"],
            json!({"subject": "Re: Meter", "body": "Hi Sam, ..."})
        );
        let edited = approve(&[("subject", "Re: Meter"), ("body", "Hi Sam, it is 0001.")]);
        let v: Value = serde_json::from_str(&edited).unwrap();
        assert_eq!(
            v["approve"]["edited_fields"],
            json!({"body": "Hi Sam, it is 0001."})
        );
        assert_eq!(v["approve"]["inputs"]["body"], "Hi Sam, it is 0001.");
        let note = v["approve"]["note"].as_str().unwrap();
        assert!(note.contains("Message (body)") && !note.contains("Subject"));
        // The body validates against the v1 contract (the outbox checked it).
        let b: daily_agentlink::webhook::RequestBody = serde_json::from_str(&edited).unwrap();
        b.validate().unwrap();
    }

    #[test]
    fn agent_defined_action_round_trip() {
        let d = temp_dir();
        let store = Store::open(&d.join("cache.db")).unwrap();
        let t0 = Utc::now() - chrono::Duration::minutes(10);
        let f = request_in(
            &store,
            Request::Fix {
                item: AgentItem {
                    kind: AgentItemType::Mail,
                    id: "mail-1".into(),
                },
                prompt: None,
            },
            t0,
        )
        .unwrap();
        let danger = json!({"id": "a2", "label": "Delete the old draft", "kind": "mail.delete",
                            "danger": true, "params": {"draft_id": "d-9"}});
        agent_push(
            &store,
            json!([{"request_id": f, "kind": "fix", "status": "done",
                    "proposal": {"summary": "Reply", "actions": [new_action_json(), danger]}}]),
            t0,
        );
        let r = stored_result(&store, &f).unwrap();
        let a = &r.proposal.as_ref().unwrap().actions[0];
        assert_eq!(
            (a.action_id.as_str(), a.kind.as_str()),
            ("a1", "mail.reply")
        );
        assert_eq!(a.label, "Reply to Sam with the meter number");
        assert_eq!(a.confirm_label(), "Approve & send");
        assert_eq!(a.fields.len(), 1);
        assert!(a.fields[0].required && a.fields[0].kind == daily_core::FieldType::Textarea);
        assert_eq!(
            (a.title.as_str(), a.legacy_type),
            (a.label.as_str(), None),
            "mirrored"
        );
        let b = &r.proposal.as_ref().unwrap().actions[1];
        assert!(b.danger && b.fields.is_empty() && b.confirm_label() == "Approve");
        // A required field may not be empty.
        let empty = request_in(
            &store,
            Request::ApproveAction {
                owner: ActionOwner::Request(f.clone()),
                action_id: "a1".into(),
                inputs: [("body".to_owned(), " ".to_owned())].into(),
            },
            t0,
        );
        assert!(empty.unwrap_err().to_string().contains("Fill in Message"));
        let ap = request_in(
            &store,
            Request::ApproveAction {
                owner: ActionOwner::Request(f.clone()),
                action_id: "a1".into(),
                inputs: [
                    ("body".to_owned(), "Hi Sam, it is 0001.".to_owned()),
                    ("not_a_field".to_owned(), "x".to_owned()),
                ]
                .into(),
            },
            t0,
        )
        .unwrap();
        let raw = store.outbox_get(&ap).unwrap().unwrap().body;
        assert!(
            raw.contains(&format!("\"params\":{PARAMS}")),
            "params byte-identical: {raw}"
        );
        let v: Value = serde_json::from_str(&raw).unwrap();
        let ap_body = v["approve"].as_object().unwrap();
        assert_eq!(
            ap_body.keys().collect::<Vec<_>>(),
            [
                "action_id",
                "kind",
                "params",
                "inputs",
                "matter_id",
                "request_id",
                "action",
                "edited_fields",
                "note"
            ]
        );
        // v0.10.4: the body differs from the agent's draft, so it is named as edited.
        assert_eq!(
            v["approve"]["edited_fields"],
            json!({"body": "Hi Sam, it is 0001."})
        );
        assert!(
            v["approve"]["note"]
                .as_str()
                .is_some_and(|n| n.contains("Message (body)") && n.contains("verbatim"))
        );
        assert_eq!(v["approve"]["kind"], "mail.reply");
        assert_eq!(
            v["approve"]["inputs"],
            json!({"body": "Hi Sam, it is 0001."})
        );
        assert_eq!(v["approve"]["request_id"], json!(f));
        assert_eq!(v["approve"]["matter_id"], Value::Null);
        let mut sent = new_action_json();
        for k in ["status", "link", "error", "error_code"] {
            sent.as_object_mut().unwrap().remove(k);
        }
        assert_eq!(
            v["approve"]["action"], sent,
            "the full action as the agent sent it"
        );
        assert!(
            raw.contains(&serde_json::to_string(&sent).unwrap()),
            "in its own order"
        );
        // Optimistic, then status updates by `id` only: approved -> running -> sent + link.
        let st = |s: &Store| stored_result(s, &f).unwrap().proposal.unwrap().actions[0].clone();
        assert_eq!(st(&store).status, daily_core::ActionStatus::Approved);
        for (s, link) in [
            ("running", None),
            ("sent", Some("https://mail.example.invalid/t/1")),
        ] {
            agent_push(
                &store,
                json!([{"request_id": f, "kind": "fix", "status": "done",
                        "proposal": {"actions": [{"id": "a1", "status": s, "link": link}]}}]),
                t0,
            );
        }
        let a = st(&store);
        assert_eq!(a.status, daily_core::ActionStatus::Sent);
        assert_eq!(a.link.as_deref(), Some("https://mail.example.invalid/t/1"));
        assert_eq!(
            a.label, "Reply to Sam with the meter number",
            "definition kept"
        );
        // An approve result alone means done for an agent-defined action (no "sent" guess).
        let ap2 = request_in(
            &store,
            Request::ApproveAction {
                owner: ActionOwner::Request(f.clone()),
                action_id: "a2".into(),
                inputs: Default::default(),
            },
            t0,
        )
        .unwrap();
        let v: Value =
            serde_json::from_str(&store.outbox_get(&ap2).unwrap().unwrap().body).unwrap();
        assert_eq!(v["approve"]["inputs"], json!({}));
        store.outbox_delivered(&ap2, t0.timestamp()).unwrap();
        agent_push(
            &store,
            json!([{"request_id": ap2, "kind": "approve", "status": "done"}]),
            t0,
        );
        let b = stored_result(&store, &f).unwrap().proposal.unwrap().actions[1].clone();
        assert_eq!(b.status, daily_core::ActionStatus::Done);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn legacy_actions_are_normalized() {
        use daily_core::{ProposalAction, ProposalActionType as T};
        let types = [
            (T::ForwardMail, "forward_mail", true),
            (T::ReplyMail, "reply_mail", true),
            (T::SendMail, "send_mail", true),
            (T::StartAgents, "start_agents", false),
            (T::ArcNote, "arc_note", false),
            (T::CalendarReply, "calendar_reply", false),
            (T::Other, "other", false),
        ];
        for (t, name, mail) in types {
            let v = json!({"action_id": "x1", "type": name, "title": "Do it", "preview": "Exactly this",
                "to": [{"name": "Sam Example", "email": "sam@example.invalid"}], "cc": [{"email": "bo@example.invalid"}],
                "subject": "Re: Meter", "target": {"type": "mail", "id": "mail-1"},
                "editable_text": "Hi Sam", "exec": {"z": 1, "a": 2}, "status": "proposed"});
            // Stored by an older version: read back normalized.
            let a: ProposalAction = serde_json::from_value(
                json!({"summary": "", "actions": [v]})["actions"][0].clone(),
            )
            .map(|mut a: ProposalAction| {
                a.normalize();
                a
            })
            .unwrap();
            assert_eq!(a.legacy_type, Some(t));
            assert_eq!(
                (a.action_id.as_str(), a.kind.as_str(), a.label.as_str()),
                ("x1", name, "Do it")
            );
            assert_eq!(
                a.description.as_deref(),
                Some(
                    "Exactly this\nTo: Sam Example <sam@example.invalid>\nCc: bo@example.invalid\nTarget: mail mail-1"
                )
            );
            assert_eq!(a.params, Some(json!({"z": 1, "a": 2})));
            let names: Vec<&str> = a.fields.iter().map(|f| f.name.as_str()).collect();
            assert_eq!(names, ["subject", "body"]);
            assert!(a.fields[1].required, "the legacy body is required");
            assert_eq!(
                a.fields[0].value, "Re: Meter",
                "the subject is the field, not repeated"
            );
            assert_eq!(
                (a.fields[1].value.as_str(), a.fields[1].kind),
                ("Hi Sam", daily_core::FieldType::Textarea)
            );
            assert_eq!(
                a.confirm_label(),
                if mail { "Approve & send" } else { "Approve" },
                "{name}"
            );
            assert!(!a.danger);
            let mut again = a.clone();
            again.normalize();
            assert_eq!(again, a, "idempotent");
        }
        // Through a whole stored proposal, as an older Nod wrote it (no new keys at all).
        let old = json!({"request_id": "r-old", "kind": "fix", "status": "done", "received_at": "2026-12-01T08:00:00Z",
            "proposal": {"summary": "s", "actions": [{"action_id": "a1", "type": "arc_note", "title": "Note",
                "preview": "Adds a note", "status": "proposed", "exec": {"id": "site-1"}}]}});
        let r: AgentResult = serde_json::from_value(old).unwrap();
        let a = &r.proposal.unwrap().actions[0];
        assert_eq!((a.kind.as_str(), a.label.as_str()), ("arc_note", "Note"));
        assert_eq!(a.params, Some(json!({"id": "site-1"})));
    }

    #[test]
    fn legacy_approve_carries_both_shapes() {
        let d = temp_dir();
        let store = Store::open(&d.join("cache.db")).unwrap();
        let t0 = Utc::now();
        let f = request_in(
            &store,
            Request::Fix {
                item: AgentItem {
                    kind: AgentItemType::Mail,
                    id: "mail-1".into(),
                },
                prompt: None,
            },
            t0,
        )
        .unwrap();
        agent_push(
            &store,
            json!([{"request_id": f, "kind": "fix", "status": "done", "proposal": {"summary": "s", "actions": [
                {"action_id": "a1", "type": "send_mail", "title": "Mail Sam", "preview": "A new mail",
                 "to": [{"email": "sam@example.invalid"}], "subject": "Meter", "editable_text": "Hi Sam",
                 "exec": {"b": 1, "a": 2}, "status": "proposed"}]}}]),
            t0,
        );
        let ap = request_in(
            &store,
            Request::Approve {
                request_id: f.clone(),
                action_id: "a1".into(),
                edited_text: Some("Hi Sam, edited".into()),
            },
            t0,
        )
        .unwrap();
        let v: Value = serde_json::from_str(&store.outbox_get(&ap).unwrap().unwrap().body).unwrap();
        let a = &v["approve"];
        assert_eq!(a["kind"], "send_mail");
        assert_eq!(a["params"], json!({"b": 1, "a": 2}));
        assert_eq!(
            a["inputs"],
            json!({"subject": "Meter", "body": "Hi Sam, edited"})
        );
        assert_eq!(a["edited_text"], "Hi Sam, edited");
        assert_eq!(a["action"]["exec"], json!({"b": 1, "a": 2}));
        assert_eq!(a["action"]["type"], "send_mail");
        // Mixed keys are refused (a warning), the rest of the result kept.
        agent_push(
            &store,
            json!([{"request_id": f, "kind": "fix", "status": "done", "summary": "kept",
                    "proposal": {"actions": [{"id": "a9", "action_id": "a9", "label": "x", "kind": "k"}]}}]),
            t0,
        );
        let r = stored_result(&store, &f).unwrap();
        assert_eq!(r.summary.as_deref(), Some("kept"));
        assert_eq!(r.proposal.unwrap().actions.len(), 1);
        assert!(
            ingest_warnings_in(&store, Utc::now())
                .iter()
                .any(|w| w.message.contains("mixes legacy"))
        );
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn matter_level_actions() {
        use daily_core::ActionStatus as A;
        let d = temp_dir();
        let mut store = Store::open(&d.join("cache.db")).unwrap();
        let t0 = Utc::now() - chrono::Duration::minutes(5);
        let mut m = daily_agentlink::ingest::sample_matters()["items"][0].clone();
        let mid = m["id"].as_str().unwrap().to_owned();
        m["actions"] = json!([new_action_json(),
            {"id": "a2", "label": "Book the electrician", "kind": "calendar.book",
             "fields": [{"name": "when", "label": "When", "value": "Thursday 10:00"}]},
            {"id": "a3", "label": "Bad", "kind": "Has Spaces"}]);
        let out = crate::ingest::apply_matters(
            &mut store,
            daily_agentlink::ingest::parse_matters(
                &json!({"schema": "v1", "mode": "merge", "items": [m.clone()]}),
            )
            .unwrap(),
            t0,
        )
        .unwrap()
        .0;
        assert!(
            out["warnings"][0]
                .as_str()
                .unwrap()
                .contains("items[0].actions[2].kind"),
            "{out}"
        );
        let acts = |s: &Store| {
            s.get_many::<daily_core::matters::Matter>(&[mid.as_str()])
                .unwrap()
                .pop()
                .unwrap()
                .actions
        };
        assert_eq!(acts(&store).len(), 2, "the bad one skipped, the rest kept");
        // Approve a matter action: no request_id, the matter's id, inputs from the fields.
        let ap = request_in(
            &store,
            Request::ApproveAction {
                owner: ActionOwner::Matter(mid.clone()),
                action_id: "a2".into(),
                inputs: Default::default(),
            },
            t0,
        )
        .unwrap();
        let v: Value = serde_json::from_str(&store.outbox_get(&ap).unwrap().unwrap().body).unwrap();
        assert_eq!(v["title"], "Approved: Book the electrician");
        assert_eq!(v["approve"]["request_id"], Value::Null);
        assert_eq!(v["approve"]["matter_id"], json!(mid));
        assert_eq!(v["approve"]["kind"], "calendar.book");
        assert_eq!(v["approve"]["inputs"], json!({"when": "Thursday 10:00"}));
        assert_eq!(v["approve"]["params"], Value::Null);
        assert_eq!(
            acts(&store)[1].status,
            A::Approved,
            "optimistic, persisted on the matter"
        );
        // Its result moves the matter's action; a matter push by id updates the other one.
        store.outbox_delivered(&ap, t0.timestamp()).unwrap();
        agent_push(
            &store,
            json!([{"request_id": ap, "kind": "approve", "status": "done",
                                    "link": "https://cal.example.invalid/e/1"}]),
            t0,
        );
        assert_eq!(acts(&store)[1].status, A::Done);
        assert_eq!(
            acts(&store)[1].link.as_deref(),
            Some("https://cal.example.invalid/e/1")
        );
        m["actions"] = json!([{"id": "a1", "status": "failed", "error": "Mailbox offline", "error_code": "mail_offline"}]);
        crate::ingest::apply_matters(
            &mut store,
            daily_agentlink::ingest::parse_matters(
                &json!({"schema": "v1", "mode": "merge", "items": [m.clone()]}),
            )
            .unwrap(),
            t0,
        )
        .unwrap();
        let a = acts(&store);
        assert_eq!(a.len(), 2);
        assert_eq!(
            (a[0].status, a[0].error_code.as_deref()),
            (A::Failed, Some("mail_offline"))
        );
        assert_eq!(
            a[0].params,
            Some(serde_json::from_str::<Value>(PARAMS).unwrap())
        );
        // A push without `actions` keeps them; dismiss a matter action.
        m.as_object_mut().unwrap().remove("actions");
        crate::ingest::apply_matters(
            &mut store,
            daily_agentlink::ingest::parse_matters(
                &json!({"schema": "v1", "mode": "merge", "items": [m]}),
            )
            .unwrap(),
            t0,
        )
        .unwrap();
        assert_eq!(acts(&store).len(), 2);
        let dm = request_in(
            &store,
            Request::DismissMatterAction {
                matter_id: mid.clone(),
                action_id: "a1".into(),
                comment: None,
            },
            t0,
        )
        .unwrap();
        let v: Value = serde_json::from_str(&store.outbox_get(&dm).unwrap().unwrap().body).unwrap();
        assert_eq!(
            v["dismiss"],
            json!({"action_id": "a1", "request_id": null, "matter_id": mid})
        );
        assert_eq!(acts(&store)[0].status, A::Dismissed);
        // Unknown matter action: refused.
        assert!(
            request_in(
                &store,
                Request::ApproveAction {
                    owner: ActionOwner::Matter(mid),
                    action_id: "nope".into(),
                    inputs: Default::default(),
                },
                t0,
            )
            .is_err()
        );
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn action_limits_are_warnings() {
        let warn = |a: Value| -> String {
            let v = json!({"schema": "v1", "items": [{"request_id": "r", "kind": "fix", "status": "done",
                "summary": "kept", "proposal": {"actions": [a, {"id": "ok", "label": "Fine", "kind": "x"}]}}]});
            let b = daily_agentlink::ingest::parse_agent(&v).unwrap();
            assert_eq!(b.items[0].summary.as_deref(), Some("kept"));
            assert_eq!(
                b.items[0].proposal_actions.as_ref().unwrap().len(),
                1,
                "the good one kept"
            );
            b.items[0].item_warnings.join("\n")
        };
        let base = || json!({"id": "a1", "label": "L", "kind": "k"});
        let with = |k: &str, v: Value| {
            let mut a = base();
            a[k] = v;
            a
        };
        assert!(warn(with("label", json!("x".repeat(121)))).contains(".label"));
        assert!(warn(with("kind", json!("Mail Reply"))).contains(".kind"));
        assert!(warn(with("kind", json!("k".repeat(65)))).contains(".kind"));
        assert!(warn(with("description", json!("d".repeat(2001)))).contains(".description"));
        assert!(warn(with("params", json!([1]))).contains(".params"));
        assert!(warn(with("params", json!({"x": "y".repeat(33 * 1024)}))).contains(".params"));
        let six: Vec<Value> = (0..6)
            .map(|i| json!({"name": format!("f{i}"), "label": "F"}))
            .collect();
        assert!(warn(with("fields", json!(six))).contains("at most 5"));
        assert!(warn(with("fields", json!([{"name": "a", "type": "html"}]))).contains(".type"));
        assert!(warn(with("fields", json!([{"name": "a"}, {"name": "a"}]))).contains(".name"));
        assert!(warn(with("danger", json!("yes"))).contains(".danger"));
        assert!(warn(with("link", json!("http://x.example.invalid"))).contains(".link"));
        assert!(warn(json!({"label": "no id", "kind": "k"})).contains(".id"));
        assert!(warn(json!([1])).contains("must be an object"));
        // Unknown fields are ignored with a note; the action is kept.
        let v = json!({"schema": "v1", "items": [{"request_id": "r", "kind": "fix", "status": "done",
            "proposal": {"actions": [with("colour", json!("red"))]}}]});
        let b = daily_agentlink::ingest::parse_agent(&v).unwrap();
        assert_eq!(b.items[0].proposal_actions.as_ref().unwrap().len(), 1);
        assert!(b.items[0].item_warnings[0].contains("colour: unknown field"));
    }

    /// The tray case (fabricated ids): an act on a matter ends needs_you; later act/ask/do_it
    /// results on the same matter end done. The old row must become "Answered later" and stop
    /// counting, also after a restart; rows can be dismissed locally and stay dismissed.
    #[test]
    fn replay_needs_you_answered_later_and_dismiss() {
        use daily_core::matters::RowTarget;
        let d = temp_dir();
        crate::memory::set_path_for_tests(Some(d.join("memory.sqlite")));
        let db = d.join("cache.db");
        let mut store = Store::open(&db).unwrap();
        push_matters(&mut store, daily_agentlink::ingest::sample_matters());
        let mid = "m-example-grid";
        let on = AgentItem {
            kind: AgentItemType::Matter,
            id: mid.into(),
        };
        let t0 = Utc::now() - chrono::Duration::hours(2);
        let at = |m: i64| t0 + chrono::Duration::minutes(m);
        let act = |store: &Store, text: &str, when| {
            request_in(
                store,
                Request::Act {
                    item: on.clone(),
                    prompt: text.into(),
                },
                when,
            )
            .unwrap()
        };
        let entry = |s: &Store, id: &str, now| {
            activity_in(s, now)
                .unwrap()
                .into_iter()
                .find(|e| e.request_id == id)
        };
        // The stuck one: needs_you with a proposed action.
        let first = act(&store, "Ask the customer for the account details", at(0));
        agent_push(
            &store,
            json!([{"request_id": first, "kind": "act", "status": "needs_you", "matter_id": mid,
                "proposal": {"summary": "s", "actions": [{"id": "a1", "label": "Reply to the customer",
                    "kind": "mail.reply", "fields": [{"name": "body", "value": "Hi"}]}]}}]),
            at(1),
        );
        let e = entry(&store, &first, at(2)).unwrap();
        assert_eq!(e.state, ActivityState::NeedsYou);
        assert_eq!(
            e.target,
            RowTarget::MatterChat {
                matter_id: mid.into(),
                request_id: Some(first.clone())
            }
        );
        let feed = crate::notify::feed_of(&activity_in(&store, at(2)).unwrap());
        assert_eq!(feed.needs_you, 1);
        // Later requests on the same matter all end done.
        let later_act = act(&store, "Use the old meter number", at(10));
        let ask = request_in(
            &store,
            Request::Ask {
                prompt: "where are we?".into(),
                item: Some(on.clone()),
            },
            at(11),
        )
        .unwrap();
        let doit = request_in(
            &store,
            Request::DoIt {
                matter: MatterRef {
                    id: mid.into(),
                    step_id: None,
                },
                prompt: None,
                step_ids: Vec::new(),
            },
            at(12),
        )
        .unwrap();
        for (id, kind) in [(&later_act, "act"), (&ask, "ask"), (&doit, "do_it")] {
            agent_push(
                &store,
                json!([{"request_id": id, "kind": kind, "status": "done", "matter_id": mid, "summary": "Done."}]),
                at(20),
            );
        }
        let check = |s: &Store| {
            let list = activity_in(s, at(30)).unwrap();
            let e = list.iter().find(|e| e.request_id == first).unwrap();
            assert_eq!(e.state, ActivityState::Done);
            assert!(e.answered_later && e.seen);
            let c = ActivityCounts::of(&list);
            assert_eq!(c.needs_you, 0);
            let f = crate::notify::feed_of(&list);
            assert_eq!(
                daily_notify::badge_count(f.unseen_finished, f.needs_you),
                3,
                "only the three new done rows count, not the answered one"
            );
        };
        check(&store);
        drop(store);
        let store = Store::open(&db).unwrap(); // startup: derived again from the store
        check(&store);
        // (a) The same request finishes later: a needs_you fix with a proposed action, then done.
        let fix = request_in(
            &store,
            Request::Fix {
                item: AgentItem {
                    kind: AgentItemType::Mail,
                    id: "mail-1".into(),
                },
                prompt: None,
            },
            at(40),
        )
        .unwrap();
        let prop = json!({"summary": "s", "actions": [{"id": "b1", "label": "Archive", "kind": "mail.archive"}]});
        agent_push(
            &store,
            json!([{"request_id": fix, "kind": "fix", "status": "needs_you", "proposal": prop}]),
            at(41),
        );
        assert_eq!(
            entry(&store, &fix, at(42)).unwrap().state,
            ActivityState::NeedsYou
        );
        agent_push(
            &store,
            json!([{"request_id": fix, "kind": "fix", "status": "done"}]),
            at(43),
        );
        let e = entry(&store, &fix, at(44)).unwrap();
        assert!(e.answered_later && e.state == ActivityState::Done);
        assert_eq!(
            e.target,
            RowTarget::Item {
                item: AgentItem {
                    kind: AgentItemType::Mail,
                    id: "mail-1".into()
                },
                request_id: fix.clone()
            }
        );
        // An old failed approve (of a fix) can be dismissed: local only, no request sent.
        let ap = request_in(
            &store,
            Request::ApproveAction {
                owner: ActionOwner::Request(fix.clone()),
                action_id: "b1".into(),
                inputs: Default::default(),
            },
            at(45),
        )
        .unwrap();
        store.outbox_delivered(&ap, at(45).timestamp()).unwrap();
        agent_push(
            &store,
            json!([{"request_id": ap, "kind": "approve", "status": "failed", "error": "No access"}]),
            at(46),
        );
        let e = entry(&store, &ap, at(47)).unwrap();
        assert_eq!(e.state, ActivityState::Failed);
        assert_eq!(
            e.target,
            RowTarget::Item {
                item: AgentItem {
                    kind: AgentItemType::Mail,
                    id: "mail-1".into()
                },
                request_id: fix.clone()
            },
            "opens the fix it approved"
        );
        let outbox = |s: &Store| s.outbox_recent(0, 1000).unwrap().len();
        let n = outbox(&store);
        assert!(
            dismiss_rows_in(&store, std::slice::from_ref(&ap), at(48))
                .unwrap()
                .is_empty()
        );
        assert_eq!(outbox(&store), n, "no webhook for a plain dismiss");
        assert!(entry(&store, &ap, at(49)).is_none());
        let before = ActivityCounts::of(&activity_in(&store, at(49)).unwrap()).failed;
        assert_eq!(before, 0);
        // A row with proposed actions also sends the usual dismiss for them (that row hidden too).
        let open = act(&store, "Draft the offer", at(50));
        agent_push(
            &store,
            json!([{"request_id": open, "kind": "act", "status": "done",
                "proposal": {"summary": "s", "actions": [{"id": "c1", "label": "Send the offer", "kind": "mail.send"}]}}]),
            at(51),
        );
        let sent = dismiss_rows_in(&store, std::slice::from_ref(&open), at(52)).unwrap();
        assert_eq!(sent.len(), 1);
        let v: Value =
            serde_json::from_str(&store.outbox_get(&sent[0]).unwrap().unwrap().body).unwrap();
        assert_eq!(v["dismiss"]["request_id"], json!(open));
        assert!(
            entry(&store, &open, at(53)).is_none() && entry(&store, &sent[0], at(53)).is_none()
        );
        // Persisted across a restart; Clear finished hides the done rows (needs_you stays).
        drop(store);
        let store = Store::open(&db).unwrap();
        assert!(entry(&store, &ap, at(54)).is_none());
        let still = act(&store, "One more question", at(55));
        agent_push(
            &store,
            json!([{"request_id": still, "kind": "act", "status": "needs_you", "summary": "Which site?"}]),
            at(56),
        );
        let cleared = clear_finished_in(&store, at(57)).unwrap();
        assert!(cleared >= 5, "{cleared}");
        let left = activity_in(&store, at(58)).unwrap();
        assert_eq!(
            left.iter()
                .map(|e| e.request_id.as_str())
                .collect::<Vec<_>>(),
            [still.as_str()]
        );
        // Targets for the other row kinds.
        let free = request_in(
            &store,
            Request::Ask {
                prompt: "hello".into(),
                item: None,
            },
            at(59),
        )
        .unwrap();
        assert_eq!(
            entry(&store, &free, at(60)).unwrap().target,
            RowTarget::Request {
                request_id: free.clone()
            }
        );
        let sync = sync_now_in(&store, at(61)).unwrap();
        assert_eq!(
            entry(&store, &sync, at(62)).unwrap().target,
            RowTarget::SyncHealth
        );
        crate::memory::set_path_for_tests(None);
        let _ = std::fs::remove_dir_all(d);
    }

    /// The dismiss case (fabricated ids): a proposal on a matter, Dismiss with a comment; then
    /// Do it for me, the Act chat and Approve on other actions all work, nothing reuses the
    /// resolved request, and the new do_it carries previous_dismissed.
    #[test]
    fn replay_dismiss_does_not_lock_the_matter() {
        let d = temp_dir();
        crate::memory::set_path_for_tests(Some(d.join("memory.sqlite")));
        let mut store = Store::open(&d.join("cache.db")).unwrap();
        push_matters(&mut store, daily_agentlink::ingest::sample_matters());
        let mid = "m-example-grid";
        let mref = MatterRef {
            id: mid.into(),
            step_id: None,
        };
        let t0 = Utc::now() - chrono::Duration::hours(1);
        let at = |m: i64| t0 + chrono::Duration::minutes(m);
        let body = |s: &Store, id: &str| -> Value {
            serde_json::from_str(&s.outbox_get(id).unwrap().unwrap().body).unwrap()
        };
        let doit = |s: &Store, when| {
            request_in(
                s,
                Request::DoIt {
                    matter: mref.clone(),
                    prompt: None,
                    step_ids: Vec::new(),
                },
                when,
            )
            .unwrap()
        };
        let d1 = doit(&store, at(0));
        assert!(
            body(&store, &d1).get("previous_dismissed").is_none(),
            "omitted when none"
        );
        agent_push(
            &store,
            json!([{"request_id": d1, "kind": "do_it", "status": "done", "matter_id": mid,
                "proposal": {"summary": "Two steps", "actions": [
                    {"id": "a1", "label": "Reply to the customer asking for account details", "kind": "mail.reply"},
                    {"id": "a2", "label": "Note it in Arc", "kind": "arc.note"},
                    {"id": "a3", "label": "Book a call", "kind": "calendar.book"}]}}]),
            at(1),
        );
        assert_eq!(
            existing_request_in(
                &store,
                AgentKind::DoIt,
                &Target::Matter(mref.clone()),
                at(2)
            ),
            Some(d1.clone())
        );
        let dm = request_in(
            &store,
            Request::Dismiss {
                request_id: d1.clone(),
                action_id: Some("a1".into()),
                comment: Some("  Already called him  ".into()),
            },
            at(3),
        )
        .unwrap();
        assert_eq!(
            body(&store, &dm)["dismiss"],
            json!({"action_id": "a1", "request_id": d1, "matter_id": mid, "comment": "Already called him"})
        );
        let dm2 = request_in(
            &store,
            Request::Dismiss {
                request_id: d1.clone(),
                action_id: Some("a2".into()),
                comment: Some("   ".into()),
            },
            at(4),
        )
        .unwrap();
        assert!(
            body(&store, &dm2)["dismiss"].get("comment").is_none(),
            "empty comment omitted"
        );
        let turns: Vec<String> = crate::memory::thread(mid)
            .into_iter()
            .map(|t| t.text)
            .collect();
        assert!(turns.contains(&"Dismissed \"Reply to the customer asking for account details\": Already called him".to_owned()), "{turns:?}");
        assert!(turns.contains(&"Dismissed \"Note it in Arc\"".to_owned()));
        // Approve on another action still works; once all are resolved, nothing is reused.
        let ap = request_in(
            &store,
            Request::ApproveAction {
                owner: ActionOwner::Request(d1.clone()),
                action_id: "a3".into(),
                inputs: Default::default(),
            },
            at(5),
        )
        .unwrap();
        store.outbox_delivered(&ap, at(5).timestamp()).unwrap();
        agent_push(
            &store,
            json!([{"request_id": ap, "kind": "approve", "status": "done"}]),
            at(6),
        );
        assert_eq!(
            existing_request_in(
                &store,
                AgentKind::DoIt,
                &Target::Matter(mref.clone()),
                at(7)
            ),
            None
        );
        // A new Do it for me: a NEW request telling the agent what was dismissed (newest last).
        let d2 = doit(&store, at(8));
        assert_ne!(d2, d1);
        assert_eq!(
            body(&store, &d2)["previous_dismissed"],
            json!([{"proposal_id": d1, "action_id": "a1", "comment": "Already called him"},
                   {"proposal_id": d1, "action_id": "a2"}])
        );
        // The Act chat works and carries it too; an ask does not.
        let a = request_in(
            &store,
            Request::Act {
                item: AgentItem {
                    kind: AgentItemType::Matter,
                    id: mid.into(),
                },
                prompt: "Try another way".into(),
            },
            at(9),
        )
        .unwrap();
        assert_eq!(
            body(&store, &a)["previous_dismissed"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        let q = request_in(
            &store,
            Request::Ask {
                prompt: "status?".into(),
                item: Some(AgentItem {
                    kind: AgentItemType::Matter,
                    id: mid.into(),
                }),
            },
            at(10),
        )
        .unwrap();
        assert!(body(&store, &q).get("previous_dismissed").is_none());
        // Validation.
        let mut b = RequestBody::new("r".into(), AgentKind::Dismiss);
        b.dismiss = Some(webhook::Dismiss {
            action_id: Some("a1".into()),
            request_id: Some("r0".into()),
            matter_id: None,
            comment: Some("x".repeat(501)),
        });
        assert!(b.validate().is_err());
        let mut b = RequestBody::new("r".into(), AgentKind::Ask);
        b.prompt = Some("x".into());
        b.previous_dismissed = Some(vec![webhook::PreviousDismissed {
            proposal_id: "p".into(),
            action_id: "a".into(),
            comment: None,
        }]);
        assert!(b.validate().is_err());
        crate::memory::set_path_for_tests(None);
        let _ = std::fs::remove_dir_all(d);
    }

    /// First run on a fresh install: no `~/.daily`, only the Nod home. The flag follows the
    /// resolved home and the Keychain, never `$HOME/agent.json` or `~/.daily`.
    #[test]
    fn webhook_configured_uses_the_nod_home_and_keychain() {
        use daily_connection::{AuthMode, Connection, MemoryStore, SecretStore as _};
        let home = temp_dir();
        let nod = home.join(".nod");
        let keychain = MemoryStore::default();
        assert!(!home.join(".daily").exists());
        assert!(!webhook_configured_in(&nod, &keychain), "nothing yet");
        let c = Connection {
            webhook_url: "https://agent.example.invalid/hook".into(),
            agent_name: None,
            auth: AuthMode::Hmac,
        };
        daily_connection::save(&nod, &c).unwrap();
        assert!(!webhook_configured_in(&nod, &keychain), "no secret yet");
        keychain
            .set(&daily_connection::generate_hmac_secret().unwrap())
            .unwrap();
        assert!(
            webhook_configured_in(&nod, &keychain),
            "agent.json + Keychain secret"
        );
        assert!(
            !home.join(".daily").exists(),
            "nothing created under ~/.daily"
        );
        keychain.set_unavailable(true);
        assert!(
            webhook_configured_in(&nod, &keychain),
            "a locked Keychain still counts"
        );
        // The old place alone does not count (it is migrated at startup, not read here).
        let other = temp_dir();
        std::fs::create_dir_all(other.join(".daily")).unwrap();
        daily_connection::save(&other.join(".daily"), &c).unwrap();
        assert!(!webhook_configured_in(
            &other.join(".nod"),
            &MemoryStore::default()
        ));
        let _ = std::fs::remove_dir_all(home);
        let _ = std::fs::remove_dir_all(other);
    }

    /// v0.8.0: every queued request carries the saved `preferences` (exact object); a ping
    /// answer is accepted (no tray row) and counts as "last answered"; deliveries feed the card.
    #[test]
    fn preferences_ping_answers_and_status_card() {
        let d = temp_dir();
        crate::preferences::set_path_for_tests(Some(d.join("preferences.json")));
        let mut p = daily_core::preferences::Preferences {
            instructions: "Keep replies short.".into(),
            language: "sv".into(),
            ..Default::default()
        };
        p.mute.domains = vec!["newsletter.example.invalid".into()];
        p.quiet_hours.enabled = true;
        let saved = crate::preferences::save(p).unwrap();
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(d.join("preferences.json"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
        assert_eq!(crate::preferences::load(), saved);

        // Queued requests (ask, fix, ...) and the delivery outcome.
        let m = mock(vec![200, 503]);
        let mut store = Store::open(&d.join("cache.db")).unwrap();
        let now = Utc::now();
        let a = request_in(&store, fix(), now).unwrap();
        let mut w = Worker::new(Box::new(curl_send));
        w.step(&mut store, Some(&cfg(&m.url)), &d, now, &|_| {})
            .unwrap();
        let body: Value = serde_json::from_slice(&m.got.lock().unwrap()[0].1).unwrap();
        assert_eq!(body["request_id"], a.as_str());
        assert_eq!(body["preferences"], serde_json::to_value(&saved).unwrap());
        assert_eq!(body["preferences"]["language"], "sv");
        assert_eq!(body["preferences"]["confirm"]["policy"], "always");
        let s =
            connection_status_in(&store, &d, &daily_connection::MemoryStore::default()).unwrap();
        assert!(s.last_delivery.as_ref().unwrap().ok);
        assert_eq!(s.last_answered, None);

        // A ping through the same webhook: failed (503) -> last delivery failed with its error.
        let secret =
            daily_connection::SecretValue::new("0123456789abcdef0123456789abcdef").unwrap();
        daily_connection::save(&d, &cfg(&m.url)).unwrap();
        let r = ping_now(&store, &cfg(&m.url), &secret, &curl_send).unwrap();
        assert!(!r.ok);
        let ping_id = r.request_id.clone().unwrap();
        let s =
            connection_status_in(&store, &d, &daily_connection::MemoryStore::default()).unwrap();
        let ld = s.last_delivery.unwrap();
        assert_eq!((ld.ok, ld.http), (false, Some(503)));
        assert_eq!(ld.error.as_deref(), Some("the webhook answered HTTP 503"));
        assert_eq!(s.agent_name, "Ada");
        assert_eq!(s.host.as_deref(), Some("127.0.0.1"));
        let ping_body: Value = serde_json::from_slice(&m.got.lock().unwrap()[1].1).unwrap();
        assert_eq!(ping_body["kind"], "ping");
        assert_eq!(ping_body["preferences"]["language"], "sv");

        // The agent answers the ping: accepted, no tray row, last answered set.
        let before = store.outbox_counts().unwrap();
        let ans = json!({"schema": "v1", "source": "agent",
            "items": [{"request_id": ping_id, "kind": "ping", "status": "ok"}]});
        let ev = std::cell::RefCell::new(Vec::new());
        let out = crate::ingest::ingest_agent(&store, &ans, &|e| ev.borrow_mut().push(e)).unwrap();
        assert_eq!(out["pings"], 1);
        assert_eq!(
            (out["new"].clone(), out["ignored"].clone()),
            (json!(0), json!(0))
        );
        assert!(
            ev.borrow()
                .iter()
                .all(|e| !matches!(e, SyncEvent::AgentResult(_)))
        );
        assert_eq!(store.outbox_counts().unwrap(), before);
        let s =
            connection_status_in(&store, &d, &daily_connection::MemoryStore::default()).unwrap();
        assert!(s.last_answered.is_some());

        // A ping Nod never sent: ignored with a warning, never an error.
        let ans = json!({"schema": "v1", "source": "agent",
            "items": [{"request_id": "not-ours", "kind": "ping", "status": "done"}]});
        let out = crate::ingest::ingest_agent(&store, &ans, &|_| {}).unwrap();
        assert_eq!(out["pings"], 0);
        assert!(out.to_string().contains("unknown ping"));
        // A ping answer without a status is rejected.
        let bad = json!({"schema": "v1", "source": "agent",
            "items": [{"request_id": ping_id, "kind": "ping"}]});
        assert!(crate::ingest::ingest_agent(&store, &bad, &|_| {}).is_err());
        crate::preferences::set_path_for_tests(None);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn url_host_only() {
        for (u, h) in [
            (
                "https://agent.example.invalid/hook?t=x",
                Some("agent.example.invalid"),
            ),
            (
                "https://user:pw@agent.example.invalid:8443/x",
                Some("agent.example.invalid"),
            ),
            ("http://[::1]:9/x", Some("::1")),
            ("https://", None),
        ] {
            assert_eq!(url_host(u).as_deref(), h, "{u}");
        }
    }

    /// v0.8.0 "closed stays closed": the agent pushes a closed matter as active again.
    fn matter_push(mode: &str, status: &str, reopen: Option<bool>) -> Value {
        let mut m = json!({"id": "m-closed", "title": "Example depot: meter swap", "status": status,
            "state": "active", "priority": 1, "updated_at": Utc::now().to_rfc3339(),
            "next_steps": [{"id": "s1", "text": "Confirm the date"}, {"id": "s2", "text": "Send the photos"}]});
        if let Some(r) = reopen {
            m["reopen"] = json!(r);
        }
        json!({"schema": "v1", "mode": mode, "items": [m]})
    }

    fn push_out(store: &mut Store, v: Value) -> Value {
        let b = daily_agentlink::ingest::parse_matters(&v).unwrap();
        crate::ingest::apply_matters(store, b, Utc::now())
            .unwrap()
            .0
    }

    fn state_of(store: &Store) -> MatterState {
        store
            .get_many::<Matter>(&["m-closed"])
            .unwrap()
            .pop()
            .unwrap()
            .state
    }

    #[test]
    fn closed_stays_closed_in_replace_and_merge_pushes() {
        let d = temp_dir();
        let mut store = Store::open(&d.join("cache.db")).unwrap();
        push_out(
            &mut store,
            matter_push("replace", "Waiting on the installer", None),
        );
        assert_eq!(state_of(&store), MatterState::Active);
        let t = Utc::now() - chrono::Duration::minutes(10);
        let shown = close_matter_in(&store, "m-closed", ClosedBy::User, t)
            .unwrap()
            .unwrap();
        assert_eq!(shown.state, MatterState::Done);
        // Replace push, active again: stays closed; content updates silently.
        let out = push_out(
            &mut store,
            matter_push("replace", "Installer replied", None),
        );
        assert_eq!(out["kept_closed"], json!(["m-closed"]));
        let m = store
            .get_many::<Matter>(&["m-closed"])
            .unwrap()
            .pop()
            .unwrap();
        assert_eq!(
            (m.state, m.status.as_str()),
            (MatterState::Done, "Installer replied")
        );
        assert_eq!(m.updated_at, t, "fades from the close, not from the push");
        // Merge push, active again: stays closed.
        let out = push_out(
            &mut store,
            matter_push("merge", "Still open upstream", None),
        );
        assert_eq!(
            (out["kept_closed"].clone(), state_of(&store)),
            (json!(["m-closed"]), MatterState::Done)
        );
        // Dropped by a replace, then pushed again: still closed, and never "new" (no notification).
        push_out(
            &mut store,
            json!({"schema": "v1", "mode": "replace", "items": []}),
        );
        let out = push_out(&mut store, matter_push("merge", "Back again", None));
        assert_eq!(
            (out["new"].clone(), state_of(&store)),
            (json!(0), MatterState::Done)
        );
        // `reopen: false` is not a reopen.
        push_out(&mut store, matter_push("merge", "x", Some(false)));
        assert_eq!(state_of(&store), MatterState::Done);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn closed_by_steps_or_approve_stays_closed() {
        // All steps ticked done by the user.
        let d = temp_dir();
        let mut store = Store::open(&d.join("cache.db")).unwrap();
        push_out(&mut store, matter_push("replace", "Two things left", None));
        tick_step_in(&store, "m-closed", "s1", true, Utc::now()).unwrap();
        assert_eq!(state_of(&store), MatterState::Active, "one step left");
        tick_step_in(&store, "m-closed", "s2", true, Utc::now()).unwrap();
        assert_eq!(state_of(&store), MatterState::Done);
        assert_eq!(
            closed_matters(&store).unwrap()["m-closed"].by,
            ClosedBy::Steps
        );
        push_out(&mut store, matter_push("replace", "Two things left", None));
        assert_eq!(state_of(&store), MatterState::Done);
        let _ = std::fs::remove_dir_all(d);

        // An approve that completed the matter (its last open step).
        let d = temp_dir();
        let mut store = Store::open(&d.join("cache.db")).unwrap();
        push_out(&mut store, matter_push("replace", "Two things left", None));
        tick_step_in(&store, "m-closed", "s1", true, Utc::now()).unwrap();
        let t0 = Utc::now();
        let a = request_in(
            &store,
            Request::DoIt {
                matter: MatterRef {
                    id: "m-closed".into(),
                    step_id: Some("s2".into()),
                },
                prompt: None,
                step_ids: Vec::new(),
            },
            t0,
        )
        .unwrap();
        agent_push(
            &store,
            json!([{"request_id": a, "kind": "do_it", "status": "needs_you", "matter_id": "m-closed",
                "proposal": {"summary": "Send them", "actions": [
                    {"action_id": "a1", "type": "send_mail", "title": "Mail the photos", "preview": "Send",
                     "to": [{"email": "installer@example.invalid"}], "editable_text": "Photos attached",
                     "status": "proposed", "exec": {"subject": "Photos"}}]}}]),
            t0,
        );
        let ap = request_in(
            &store,
            Request::Approve {
                request_id: a.clone(),
                action_id: "a1".into(),
                edited_text: None,
            },
            t0,
        )
        .unwrap();
        assert_eq!(state_of(&store), MatterState::Active);
        agent_push(
            &store,
            json!([{"request_id": ap, "kind": "approve", "status": "done",
                    "matter_id": "m-closed", "step_id": "s2"}]),
            t0,
        );
        assert_eq!(state_of(&store), MatterState::Done);
        assert_eq!(
            closed_matters(&store).unwrap()["m-closed"].by,
            ClosedBy::Approve
        );
        push_out(&mut store, matter_push("merge", "Two things left", None));
        assert_eq!(state_of(&store), MatterState::Done);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn only_reopen_or_a_reopened_status_reopens() {
        for (status, reopen) in [
            ("Waiting on the installer", Some(true)),
            ("Reopened: new mail 12:01", None),
        ] {
            let d = temp_dir();
            let mut store = Store::open(&d.join("cache.db")).unwrap();
            push_out(&mut store, matter_push("replace", "Open", None));
            close_matter_in(&store, "m-closed", ClosedBy::User, Utc::now()).unwrap();
            let out = push_out(&mut store, matter_push("merge", status, reopen));
            assert_eq!(out["reopened"], json!(["m-closed"]), "{status}");
            assert_eq!(state_of(&store), MatterState::Active, "{status}");
            assert!(closed_matters(&store).unwrap().is_empty());
            // Open again: later plain pushes stay open.
            push_out(&mut store, matter_push("replace", "Open", None));
            assert_eq!(state_of(&store), MatterState::Active);
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// v0.8.2: a result without `status` is shown (derived), noted only in the ingest output;
    /// a row's old warning goes once a later result for it is accepted.
    #[test]
    fn statusless_results_show_and_old_warnings_age_out() {
        let d = temp_dir();
        let store = Store::open(&d.join("cache.db")).unwrap();
        let t0 = Utc::now() - chrono::Duration::minutes(5);
        let id = request_in(&store, fix(), t0).unwrap();
        store.outbox_delivered(&id, t0.timestamp()).unwrap();
        let row = |store: &Store| {
            activity_in(store, Utc::now())
                .unwrap()
                .into_iter()
                .find(|e| e.request_id == id)
                .unwrap()
        };
        // A wrong kind: ignored, with a warning on the row.
        let out = crate::ingest::ingest_agent(
            &store,
            &json!({"schema": "v1", "items": [{"request_id": id, "kind": "ask", "status": "done", "summary": "x"}]}),
            &|_| {},
        )
        .unwrap();
        assert_eq!(out["ignored"], 1);
        assert!(row(&store).warning.is_some());
        // The colleague's case: no status, a proposal, and kind/request_id at the top level too.
        let out = crate::ingest::ingest_agent(
            &store,
            &json!({"schema": "v1", "source": "agent", "kind": "fix", "request_id": id,
                "items": [{"request_id": id, "kind": "fix", "summary": "One reply to approve",
                    "proposal": {"summary": "Reply", "actions": [
                        {"action_id": "a1", "type": "reply_mail", "title": "Reply to Ada", "preview": "Thanks",
                         "to": [{"email": "ada@example.invalid"}], "editable_text": "Thanks", "status": "proposed"}]}}]}),
            &|_| {},
        )
        .unwrap();
        assert_eq!(out["new"], 1);
        let w = out["warnings"].to_string();
        assert!(w.contains("status missing") && w.contains("`kind`"), "{w}");
        let r = row(&store);
        assert_eq!(r.state, ActivityState::NeedsYou);
        assert_eq!(
            r.warning, None,
            "accepted later: the old warning is gone; notes never show"
        );
        assert!(
            ingest_warnings_in(&store, Utc::now())
                .iter()
                .all(|w| !w.message.contains("status missing"))
        );
        let _ = std::fs::remove_dir_all(d);
    }
}
