//! Applies a validated agent-bridge batch (`daily_agentlink::ingest`) to the cache and reports
//! what changed as per-item [`SyncEvent`]s: `Removed` first, then `MailUpserted` /
//! `EventsUpserted` whose `new` ids let the UI animate arrivals. Writes go through the store,
//! so the change hub wakes the AI task at once. Shared by the socket handler and the CLI.

use crate::providers::{self, IngestStats};
use chrono::{DateTime, Utc};
use daily_agentlink::ingest::{
    self, AgentBatch, ArcBatch, EventBatch, MailBatch, MattersBatch, Meta, Mode,
};
use daily_core::{
    AgentKind, AgentResult, CalendarEvent, Error, Feed, ProviderId, Result, SourceKind,
    SourceState, SourceStatus, SyncEvent,
};
use daily_store::{Collection, Store};
use serde_json::{Value, json};
use std::collections::HashSet;

pub mod sources;

pub use sources::{declared_event, ingest_items, ingest_sources, sources_json};

/// Warnings returned to the agent (the rest are counted).
const MAX_WARNINGS: usize = 10;

/// What one push did. Counts only; never content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub feed: Feed,
    pub mode: Mode,
    pub source: Option<String>,
    pub received: usize,
    pub new: usize,
    pub updated: usize,
    pub deleted: usize,
    pub total: usize,
    pub warnings: Vec<String>,
}

impl Outcome {
    pub fn to_json(&self) -> Value {
        let more = self.warnings.len().saturating_sub(MAX_WARNINGS);
        json!({
            "feed": self.feed,
            "mode": self.mode,
            "source": self.source,
            "received": self.received,
            "new": self.new,
            "updated": self.updated,
            "deleted": self.deleted,
            "total": self.total,
            "warnings": self.warnings.iter().take(MAX_WARNINGS).collect::<Vec<_>>(),
            "more_warnings": more,
        })
    }
}

fn check_provider(store: &Store, kind: SourceKind) -> Result<()> {
    match providers::provider_for(store, kind)? {
        Some(ProviderId::AgentBridge) | None => Ok(()),
        Some(p) => Err(Error::Command(format!(
            "{kind} uses the {p} provider; switch with `nod sources enable {kind} --provider agent-bridge` before pushing"
        ))),
    }
}

/// Mark the source enabled and fresh after a push.
fn touch_status(
    store: &Store,
    kind: SourceKind,
    total: usize,
    now: DateTime<Utc>,
) -> Result<SourceStatus> {
    let mut s = store
        .source_statuses()?
        .into_iter()
        .find(|s| s.kind == kind)
        .unwrap_or_else(|| SourceStatus::off(kind));
    s.enabled = true;
    s.state = SourceState::Ok;
    s.item_count = total as u32;
    s.last_sync = Some(now);
    store.put_source_status(&s)?;
    Ok(s)
}

fn record(store: &Store, kind: SourceKind, o: &Outcome, now: DateTime<Utc>) -> Result<()> {
    let prev = providers::stats(store, kind);
    providers::put_stats(
        store,
        kind,
        &IngestStats {
            last_ingest: now,
            source: o
                .source
                .clone()
                .or(prev.as_ref().and_then(|p| p.source.clone())),
            batches: prev.map_or(0, |p| p.batches) + 1,
            last_received: o.received,
            last_new: o.new,
            last_deleted: o.deleted,
            total: o.total,
            writer_pid: Some(std::process::id()),
        },
    )
}

/// Extra fields to write, each merged field by field over what is stored (absent = keep).
fn meta_pairs(
    store: &Store,
    c: Collection,
    meta: &[(String, Meta)],
) -> Result<Vec<(String, String)>> {
    let mut out = Vec::new();
    for (id, m) in meta {
        let key = providers::meta_key(c, id);
        let old: Meta = store
            .get_kv(&key)?
            .and_then(|j| serde_json::from_str(&j).ok())
            .unwrap_or_default();
        let merged = m.clone().merged_over(old.clone());
        if merged != old && merged != Meta::default() {
            out.push((key, serde_json::to_string(&merged)?));
        }
    }
    Ok(out)
}

/// Existing mail that did not send `needs_reply` keeps its stored value. (Bodies need nothing:
/// a push without `body_text` writes no body, so the stored one stays.)
fn keep_mail_fields(store: &Store, b: &mut MailBatch) -> Result<()> {
    let ids: Vec<&str> = b
        .items
        .iter()
        .filter(|m| !b.needs_reply_given.contains(&m.id))
        .map(|m| m.id.as_str())
        .collect();
    let old: std::collections::HashMap<String, bool> = store
        .get_many::<daily_core::MailItem>(&ids)?
        .into_iter()
        .map(|m| (m.id, m.needs_reply))
        .collect();
    for m in &mut b.items {
        if let Some(v) = old.get(&m.id) {
            m.needs_reply = *v;
        }
    }
    Ok(())
}

/// Existing events that did not send `response` keep their stored attendance.
fn keep_event_fields(store: &Store, b: &mut EventBatch) -> Result<()> {
    let ids: Vec<&str> = b
        .items
        .iter()
        .filter(|e| !b.response_given.contains(&e.id))
        .map(|e| e.id.as_str())
        .collect();
    let old: std::collections::HashMap<String, daily_core::Attendance> = store
        .get_many::<CalendarEvent>(&ids)?
        .into_iter()
        .map(|e| (e.id, e.attendance))
        .collect();
    for e in &mut b.items {
        if let Some(v) = old.get(&e.id) {
            e.attendance = v.clone();
        }
    }
    Ok(())
}

/// Apply a mail batch. Returns the outcome and the events for the UI.
pub fn apply_mail(
    store: &mut Store,
    mut b: MailBatch,
    now: DateTime<Utc>,
) -> Result<(Outcome, Vec<SyncEvent>)> {
    check_provider(store, SourceKind::Mail)?;
    keep_mail_fields(store, &mut b)?;
    let existing: HashSet<String> = store.ids(Collection::Mail)?.into_iter().collect();
    let batch_ids: HashSet<&str> = b.items.iter().map(|m| m.id.as_str()).collect();
    let new: Vec<String> = b
        .items
        .iter()
        .filter(|m| !existing.contains(&m.id))
        .map(|m| m.id.clone())
        .collect();
    let mut removed: Vec<String> = match b.mode {
        Mode::Replace => existing
            .iter()
            .filter(|id| !batch_ids.contains(id.as_str()))
            .cloned()
            .collect(),
        Mode::Merge => b
            .deleted
            .iter()
            .filter(|id| existing.contains(*id))
            .cloned()
            .collect(),
    };
    removed.sort();
    match b.mode {
        Mode::Replace => store.replace(&b.items)?,
        Mode::Merge => {
            store.upsert(&b.items)?;
            let ids: Vec<&str> = removed.iter().map(String::as_str).collect();
            store.delete(Collection::Mail, &ids)?;
        }
    }
    // Bodies and extra fields: drop what belonged to removed items, then write the new ones.
    let mut gone: Vec<String> = removed.iter().map(|id| providers::body_key(id)).collect();
    gone.extend(
        removed
            .iter()
            .map(|id| providers::meta_key(Collection::Mail, id)),
    );
    store.delete_kv_many(&gone)?;
    let mut pairs: Vec<(String, String)> = b
        .bodies
        .into_iter()
        .map(|(id, body)| (providers::body_key(&id), body))
        .collect();
    pairs.extend(meta_pairs(store, Collection::Mail, &b.meta)?);
    store.set_kv_many(&pairs)?;
    providers::prune_bridge_kv(store, Collection::Mail)?;

    let total = store.count(Collection::Mail)?;
    let o = Outcome {
        feed: Feed::Mail,
        mode: b.mode,
        source: b.source,
        received: b.items.len(),
        new: new.len(),
        updated: b.items.len() - new.len(),
        deleted: removed.len(),
        total,
        warnings: b.warnings,
    };
    record(store, SourceKind::Mail, &o, now)?;
    let status = touch_status(store, SourceKind::Mail, total, now)?;
    let mut events = Vec::with_capacity(3);
    if !removed.is_empty() {
        events.push(SyncEvent::Removed {
            feed: Feed::Mail,
            ids: removed,
        });
    }
    let fresh_mail = !b.items.is_empty();
    if fresh_mail {
        events.push(SyncEvent::MailUpserted {
            items: b.items,
            new,
        });
    }
    // Adapters declare their source on first use (see `daily_store` registry).
    events.push(declared_event(store)?);
    events.push(SyncEvent::SourceStatus(status));
    if fresh_mail {
        // A reply the user just sent (or a newer message) blocks proposed replies on that thread.
        for r in crate::agent::refresh_reply_guards(store, now)? {
            events.push(SyncEvent::AgentResult(r));
        }
    }
    Ok((o, events))
}

/// Apply a calendar batch. `replace` with a window only replaces events overlapping it.
pub fn apply_events(
    store: &mut Store,
    mut b: EventBatch,
    now: DateTime<Utc>,
) -> Result<(Outcome, Vec<SyncEvent>)> {
    check_provider(store, SourceKind::Calendar)?;
    keep_event_fields(store, &mut b)?;
    let existing: HashSet<String> = store.ids(Collection::Events)?.into_iter().collect();
    let batch_ids: HashSet<&str> = b.items.iter().map(|e| e.id.as_str()).collect();
    let new: Vec<String> = b
        .items
        .iter()
        .filter(|e| !existing.contains(&e.id))
        .map(|e| e.id.clone())
        .collect();
    let in_scope: Vec<String> = match (b.mode, b.window) {
        (Mode::Replace, Some(w)) => store
            .events_between(w, usize::MAX)?
            .into_iter()
            .map(|e: CalendarEvent| e.id)
            .collect(),
        (Mode::Replace, None) => existing.iter().cloned().collect(),
        (Mode::Merge, _) => Vec::new(),
    };
    let mut removed: Vec<String> = in_scope
        .into_iter()
        .filter(|id| !batch_ids.contains(id.as_str()))
        .chain(
            b.deleted
                .iter()
                .filter(|id| existing.contains(*id))
                .cloned(),
        )
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    removed.sort();
    store.upsert(&b.items)?;
    let ids: Vec<&str> = removed.iter().map(String::as_str).collect();
    store.delete(Collection::Events, &ids)?;
    let gone: Vec<String> = removed
        .iter()
        .map(|id| providers::meta_key(Collection::Events, id))
        .collect();
    store.delete_kv_many(&gone)?;
    let pairs = meta_pairs(store, Collection::Events, &b.meta)?;
    store.set_kv_many(&pairs)?;
    providers::prune_bridge_kv(store, Collection::Events)?;

    let total = store.count(Collection::Events)?;
    let o = Outcome {
        feed: Feed::Events,
        mode: b.mode,
        source: b.source,
        received: b.items.len(),
        new: new.len(),
        updated: b.items.len() - new.len(),
        deleted: removed.len(),
        total,
        warnings: b.warnings,
    };
    record(store, SourceKind::Calendar, &o, now)?;
    let status = touch_status(store, SourceKind::Calendar, total, now)?;
    let mut events = Vec::with_capacity(3);
    if !removed.is_empty() {
        events.push(SyncEvent::Removed {
            feed: Feed::Events,
            ids: removed,
        });
    }
    if !b.items.is_empty() {
        events.push(SyncEvent::EventsUpserted {
            items: b.items,
            new,
        });
    }
    // Adapters declare their source on first use (see `daily_store` registry).
    events.push(declared_event(store)?);
    events.push(SyncEvent::SourceStatus(status));
    Ok((o, events))
}

/// Validate and apply a raw payload for `kind` (mail or calendar).
/// Apply an Arc batch (read-only projects and sites).
pub fn apply_arc(
    store: &mut Store,
    b: ArcBatch,
    now: DateTime<Utc>,
) -> Result<(Outcome, Vec<SyncEvent>)> {
    let existing: HashSet<String> = store.ids(Collection::Arc)?.into_iter().collect();
    let batch_ids: HashSet<&str> = b.items.iter().map(|a| a.id.as_str()).collect();
    let new: Vec<String> = b
        .items
        .iter()
        .filter(|a| !existing.contains(&a.id))
        .map(|a| a.id.clone())
        .collect();
    let mut removed: Vec<String> = match b.mode {
        Mode::Replace => existing
            .iter()
            .filter(|id| !batch_ids.contains(id.as_str()))
            .cloned()
            .collect(),
        Mode::Merge => b
            .deleted
            .iter()
            .filter(|id| existing.contains(*id))
            .cloned()
            .collect(),
    };
    removed.sort();
    match b.mode {
        Mode::Replace => store.replace(&b.items)?,
        Mode::Merge => {
            store.upsert(&b.items)?;
            let ids: Vec<&str> = removed.iter().map(String::as_str).collect();
            store.delete(Collection::Arc, &ids)?;
        }
    }
    let total = store.count(Collection::Arc)?;
    let o = Outcome {
        feed: Feed::Arc,
        mode: b.mode,
        source: b.source,
        received: b.items.len(),
        new: new.len(),
        updated: b.items.len() - new.len(),
        deleted: removed.len(),
        total,
        warnings: b.warnings,
    };
    record(store, SourceKind::Arc, &o, now)?;
    let status = touch_status(store, SourceKind::Arc, total, now)?;
    let mut events = Vec::with_capacity(3);
    if !removed.is_empty() {
        events.push(SyncEvent::Removed {
            feed: Feed::Arc,
            ids: removed,
        });
    }
    if !b.items.is_empty() {
        events.push(SyncEvent::ArcUpserted {
            items: b.items,
            new,
        });
    }
    // Adapters declare their source on first use (see `daily_store` registry).
    events.push(declared_event(store)?);
    events.push(SyncEvent::SourceStatus(status));
    Ok((o, events))
}

/// kv key recording the last matters push (so another process's push reaches the app).
pub const MATTERS_PUSH_KEY: &str = "matters.last_push";

/// What the last `nod ingest matters` wrote (see `runtime/watch.rs`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MattersPush {
    pub at: DateTime<Utc>,
    pub writer_pid: u32,
    pub total: usize,
}

/// Apply `nod ingest matters`. `replace` replaces the whole set; the user's local step ticks
/// are kept (by matter id + step id) and applied to what is emitted.
pub fn apply_matters(
    store: &mut Store,
    mut b: MattersBatch,
    now: DateTime<Utc>,
) -> Result<(Value, Vec<SyncEvent>)> {
    // A `{source_id, id}` ref without a label shows its evidence item's title.
    for src in b.items.iter_mut().flat_map(|m| m.sources.iter_mut()) {
        if let Some(sid) = src.source_id.as_deref()
            && src.label == src.reference
            && let Some(e) = store.evidence(sid, &src.reference)?
        {
            src.label = e.title.chars().take(ingest::MAX_MATTER_TITLE).collect();
        }
    }
    // Ids of the retired hand-made matters (0.10.0) stay reserved: such items are dropped
    // when the store opens, so they are ignored here, never stored.
    let retired = daily_core::matters::is_retired_id;
    b.items.retain(|m| {
        if retired(&m.id) {
            b.warnings.push(format!(
                "{}: ids starting with {:?} are reserved (Nod has no hand-made matters); \
                 ignored, use your own ids such as \"m-<slug>\"",
                m.id,
                daily_core::matters::RETIRED_ID_PREFIX
            ));
        }
        !retired(&m.id)
    });
    b.actions.retain(|id, _| !retired(id));
    // Closed stays closed (v0.8.0): matters the user closed keep their closed state.
    let (kept_closed, reopened) = crate::agent::keep_closed(store, &mut b)?;
    let existing: HashSet<String> = store.ids(Collection::Matters)?.into_iter().collect();
    let batch_ids: HashSet<&str> = b.items.iter().map(|m| m.id.as_str()).collect();
    // Never "new" (no notification) for a matter kept closed.
    let new: Vec<String> = b
        .items
        .iter()
        .filter(|m| !existing.contains(&m.id) && !kept_closed.contains(&m.id))
        .map(|m| m.id.clone())
        .collect();
    let mut removed: Vec<String> = match b.mode {
        Mode::Replace => existing
            .iter()
            .filter(|id| !batch_ids.contains(id.as_str()))
            .cloned()
            .collect(),
        Mode::Merge => b
            .deleted
            .iter()
            .filter(|id| existing.contains(*id))
            .cloned()
            .collect(),
    };
    removed.sort();
    // Matter actions: upserted by id over the stored ones (absent `actions` = keep them).
    let ids: Vec<&str> = b.items.iter().map(|m| m.id.as_str()).collect();
    // `waiting_since` (v0.10.10): the stored clock is kept for the same party.
    let mut stored: std::collections::HashMap<String, daily_core::matters::Matter> = store
        .get_many::<daily_core::matters::Matter>(&ids)?
        .into_iter()
        .map(|m| (m.id.clone(), m))
        .collect();
    for m in &mut b.items {
        let prev = stored.remove(&m.id);
        daily_core::matters::carry_waiting_since(prev.as_ref(), m, now);
        m.actions = prev.map(|p| p.actions).unwrap_or_default();
        // Superseded actions re-pushed unchanged stay superseded (v0.10.10).
        let before = m.actions.clone();
        for x in b.actions.remove(&m.id).unwrap_or_default() {
            let id = x.action_id.clone();
            if let Err(w) = ingest::upsert_action(&mut m.actions, x, ingest::MAX_MATTER_ACTIONS) {
                b.warnings
                    .push(format!("{}: action {id:?}: {w}; ignored", m.id));
            }
        }
        crate::revise::keep_superseded(&before, &mut m.actions);
    }
    match b.mode {
        Mode::Replace => store.replace(&b.items)?,
        Mode::Merge => {
            store.upsert(&b.items)?;
            let ids: Vec<&str> = removed.iter().map(String::as_str).collect();
            store.delete(Collection::Matters, &ids)?;
        }
    }
    store.prune_step_ticks()?;
    store.apply_step_ticks(&mut b.items)?;
    let total = store.count(Collection::Matters)?;
    store.set_kv(
        MATTERS_PUSH_KEY,
        &serde_json::to_string(&MattersPush {
            at: now,
            writer_pid: std::process::id(),
            total,
        })?,
    )?;
    let out = json!({
        "feed": "matters",
        "mode": b.mode,
        "received": b.items.len(),
        "new": new.len(),
        "updated": b.items.len() - new.len(),
        "deleted": removed.len(),
        "kept_closed": kept_closed,
        "reopened": reopened,
        "total": total,
        "warnings": b.warnings.iter().take(MAX_WARNINGS).collect::<Vec<_>>(),
        "more_warnings": b.warnings.len().saturating_sub(MAX_WARNINGS),
    });
    let mut events = Vec::with_capacity(2);
    if !removed.is_empty() {
        events.push(SyncEvent::Removed {
            feed: Feed::Matters,
            ids: removed,
        });
    }
    if !b.items.is_empty() {
        events.push(SyncEvent::MattersUpserted {
            items: b.items,
            new,
        });
    }
    Ok((out, events))
}

/// `nod ingest matters`, shared by the socket handler and the CLI.
pub fn ingest_matters(
    store: &mut Store,
    payload: &Value,
    emit: &dyn Fn(SyncEvent),
) -> Result<Value> {
    let b = ingest::parse_matters(payload).map_err(|e| Error::Parse(e.to_string()))?;
    let (out, events) = apply_matters(store, b, Utc::now())?;
    for e in events {
        emit(e);
    }
    Ok(out)
}

/// kv key recording the last agent-result push (so another process's push reaches the app).
pub const AGENT_PUSH_KEY: &str = "agent.last_push";

/// What the last `nod ingest agent` wrote (see `runtime/watch.rs`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct AgentPush {
    pub at: DateTime<Utc>,
    pub writer_pid: u32,
    pub request_ids: Vec<String>,
}

/// Apply `nod ingest agent`: merge each result over what Nod has for its request. Results
/// for requests Nod never made are ignored with a warning.
pub fn apply_agent(
    store: &Store,
    b: AgentBatch,
    now: DateTime<Utc>,
) -> Result<(Value, Vec<SyncEvent>)> {
    let mut warnings = b.warnings;
    let pings = crate::agent::accept_pings(store, &b.pings, now, &mut warnings)?;
    let mut rejected: Vec<crate::agent::IngestWarning> = Vec::new();
    let (mut new, mut updated, mut ignored) = (0usize, 0usize, 0usize);
    let mut memory = crate::memory::Applied::default();
    let mut events = Vec::new();
    let mut ids = Vec::new();
    for u in b.items {
        let id = u.request_id.clone();
        let sent = match store.outbox_get(&id)? {
            Some(sent) => sent,
            // v0.10.8: a proactive do_it proposal the agent made on its own.
            None => match crate::proactive::adopt(store, &u, now)? {
                Ok(sent) => sent,
                Err(skip) => {
                    warnings.push(match skip {
                        crate::proactive::Skip::Unknown => {
                            format!("{id}: unknown request_id (not sent by this Nod); ignored")
                        }
                        crate::proactive::Skip::Ignored(m) => m,
                    });
                    ignored += 1;
                    continue;
                }
            },
        };
        let warn = |m: String| crate::agent::IngestWarning {
            at: now,
            request_id: Some(id.clone()),
            message: m,
        };
        if sent.kind != u.kind.as_str() {
            let m = format!(
                "{id}: kind {:?} does not match the request ({:?}); ignored",
                u.kind.as_str(),
                sent.kind
            );
            rejected.push(warn(m.clone()));
            warnings.push(m);
            ignored += 1;
            continue;
        }
        let step_id = u.step_id.clone();
        let mut u = u;
        let mem = u.memory.take();
        for w in std::mem::take(&mut u.item_warnings) {
            let m = format!("{id}: {w}");
            rejected.push(warn(m.clone()));
            warnings.push(m);
        }
        // Tolerated (v0.8.2): in the output for the agent, never on the Activity row.
        for n in std::mem::take(&mut u.notes) {
            warnings.push(format!("{id}: {n}"));
        }
        let prev: Option<AgentResult> = store
            .agent_result(&id)?
            .and_then(|j| serde_json::from_str(&j).ok());
        // A proactive proposal the user turned down never flashes back (v0.10.8).
        if crate::proactive::dismissed(store, prev.as_ref())
            && crate::proactive::is_proactive(store, &id)
        {
            warnings.push(format!("{id}: the user dismissed this proposal; ignored"));
            ignored += 1;
            continue;
        }
        let was_new = prev.is_none();
        let before = prev.clone();
        let mut r = match ingest::merge_result(prev, u, now) {
            Ok(r) => r,
            Err(w) => {
                rejected.push(warn(format!("{w}; ignored")));
                warnings.push(format!("{w}; ignored"));
                ignored += 1;
                continue;
            }
        };
        if r.item.is_none() {
            r.item = crate::agent::item_of(&sent);
        }
        if r.matter_id.is_none() {
            r.matter_id = crate::agent::matter_of(&sent);
        }
        crate::agent::apply_reply_guards(store, &crate::providers::mail_me(store), &mut r);
        store.put_agent_result(&id, &serde_json::to_string(&r)?, now.timestamp())?;
        // A request that needed the user and is now finished: its row is "Answered later".
        if before
            .as_ref()
            .is_some_and(|b| b.status == daily_core::ResultStatus::NeedsYou)
            && r.status.is_final()
        {
            crate::agent::note_answered(store, &id, now)?;
        }
        // Memory: the result's matter, else the request's (an approve's: its proposal's).
        if let Some(c) = mem.filter(|c| !c.is_empty()) {
            let matter = r
                .matter_id
                .clone()
                .or_else(|| crate::agent::origin_matter(store, &sent));
            match matter {
                Some(m) => {
                    let db = crate::memory::open()?;
                    memory.add(crate::memory::apply_in(&db, &m, &c, now, Some(&id))?);
                }
                None => {
                    let m = format!("{id}: memory_add/memory_remove without a matter; ignored");
                    rejected.push(warn(m.clone()));
                    warnings.push(m);
                }
            }
        }
        if was_new {
            new += 1;
        } else {
            updated += 1;
        }
        crate::agent::note_answered_at(store, now)?;
        let kind = r.kind;
        let fin = r.status.is_final();
        // Matter progress: an action of this request got done/sent.
        let mut matter = None;
        if crate::agent::newly_done(before.as_ref(), &r) {
            matter = crate::agent::advance_matter(
                store,
                &sent,
                r.matter_id.as_deref(),
                step_id.as_deref(),
                now,
            )?;
        }
        // An approve/dismiss result also moves the action it was about.
        if matches!(kind, AgentKind::Approve | AgentKind::Dismiss) {
            let orig_before =
                serde_json::from_str::<daily_agentlink::webhook::RequestBody>(&sent.body)
                    .ok()
                    .and_then(|b| {
                        b.approve
                            .and_then(|a| a.request_id)
                            .or(b.dismiss.and_then(|d| d.request_id))
                    })
                    .and_then(|oid| {
                        store
                            .agent_result(&oid)
                            .ok()
                            .flatten()
                            .and_then(|j| serde_json::from_str::<AgentResult>(&j).ok())
                    });
            match crate::agent::propagate(store, &sent, &r, now)? {
                Some(crate::agent::Moved::Result(o)) => {
                    if matter.is_none() && crate::agent::newly_done(orig_before.as_ref(), &o) {
                        matter = crate::agent::advance_matter(
                            store,
                            &sent,
                            r.matter_id.as_deref().or(o.matter_id.as_deref()),
                            step_id.as_deref(),
                            now,
                        )?;
                    }
                    crate::agent::note_thread(&o);
                    ids.push(o.request_id.clone());
                    events.push(SyncEvent::AgentResult(o));
                }
                // A matter action moved: the matter is re-emitted below.
                Some(crate::agent::Moved::Matter(m)) => matter = Some(*m),
                None => {}
            }
        }
        if let Some(m) = matter {
            events.push(SyncEvent::MattersUpserted {
                items: vec![m],
                new: Vec::new(),
            });
        }
        crate::agent::note_thread(&r);
        events.push(SyncEvent::AgentResult(r));
        if fin {
            events.push(SyncEvent::AgentRequest {
                request_id: id.clone(),
                kind,
                state: daily_core::AgentDelivery::Answered,
            });
        }
        ids.push(id);
    }
    crate::agent::record_warnings(store, rejected, now)?;
    if !ids.is_empty() {
        let push = AgentPush {
            at: now,
            writer_pid: std::process::id(),
            request_ids: ids,
        };
        store.set_kv(AGENT_PUSH_KEY, &serde_json::to_string(&push)?)?;
    }
    let more = warnings.len().saturating_sub(MAX_WARNINGS);
    Ok((
        json!({
            "feed": "agent",
            "received": new + updated + ignored,
            "new": new,
            "updated": updated,
            "ignored": ignored,
            "pings": pings,
            "memory": memory.json(),
            "warnings": warnings.iter().take(MAX_WARNINGS).collect::<Vec<_>>(),
            "more_warnings": more,
        }),
        events,
    ))
}

/// `nod ingest agent`, shared by the socket handler and the CLI.
pub fn ingest_agent(store: &Store, payload: &Value, emit: &dyn Fn(SyncEvent)) -> Result<Value> {
    let b = match ingest::parse_agent(payload) {
        Ok(b) => b,
        Err(e) => {
            // Never silent: the tray shows the rejection on each request it named.
            let now = Utc::now();
            let msg = format!("A result from your agent was rejected: {e}");
            let ids: Vec<Option<String>> = payload["items"]
                .as_array()
                .map(|v| {
                    v.iter()
                        .filter_map(|i| i["request_id"].as_str().map(|s| Some(s.to_owned())))
                        .collect()
                })
                .filter(|v: &Vec<_>| !v.is_empty())
                .unwrap_or_else(|| vec![None]);
            let ws = ids
                .into_iter()
                .map(|request_id| crate::agent::IngestWarning {
                    at: now,
                    request_id,
                    message: msg.chars().take(500).collect(),
                })
                .collect();
            crate::agent::record_warnings(store, ws, now)?;
            return Err(Error::Parse(e.to_string()));
        }
    };
    let (out, events) = apply_agent(store, b, Utc::now())?;
    for e in events {
        emit(e);
    }
    Ok(out)
}

pub fn ingest(
    store: &mut Store,
    kind: SourceKind,
    payload: &Value,
    emit: &dyn Fn(SyncEvent),
) -> Result<Value> {
    let now = Utc::now();
    let (o, events) = match kind {
        SourceKind::Mail => {
            let b = ingest::parse_mail(payload).map_err(|e| Error::Parse(e.to_string()))?;
            apply_mail(store, b, now)?
        }
        SourceKind::Calendar => {
            let b = ingest::parse_events(payload).map_err(|e| Error::Parse(e.to_string()))?;
            apply_events(store, b, now)?
        }
        SourceKind::Arc => {
            let base = providers::arc_base(store);
            let b = ingest::parse_arc(payload, base.as_deref())
                .map_err(|e| Error::Parse(e.to_string()))?;
            apply_arc(store, b, now)?
        }
        other => return Err(Error::Parse(format!("{other} does not take pushed data"))),
    };
    for e in events {
        emit(e);
    }
    Ok(o.to_json())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::RefCell;

    #[test]
    fn retired_hand_made_ids_are_ignored_with_a_warning() {
        let mut store = Store::open_in_memory().unwrap();
        let mut agent = daily_agentlink::ingest::sample_matters()["items"][0].clone();
        agent["id"] = json!("m-agent");
        let mut retired = agent.clone();
        retired["id"] = json!("user-6b7c8d9e");
        let b = daily_agentlink::ingest::parse_matters(
            &json!({"schema": "v1", "mode": "replace", "items": [retired, agent]}),
        )
        .unwrap();
        let (out, _) = apply_matters(&mut store, b, Utc::now()).unwrap();
        assert_eq!(store.ids(Collection::Matters).unwrap(), ["m-agent"]);
        assert_eq!(out["received"], 1, "{out}");
        let w = out["warnings"][0].as_str().unwrap();
        assert!(
            w.starts_with("user-6b7c8d9e: ") && w.contains("reserved"),
            "{w}"
        );
    }

    #[test]
    fn waiting_since_is_kept_across_pushes_and_stored() {
        let mut store = Store::open_in_memory().unwrap();
        let push = |store: &mut Store, mode: &str, item: Value, now: DateTime<Utc>| {
            let b = daily_agentlink::ingest::parse_matters(
                &json!({"schema": "v1", "mode": mode, "items": [item]}),
            )
            .unwrap();
            apply_matters(store, b, now).unwrap();
            store
                .get_many::<daily_core::matters::Matter>(&["m-example-grid"])
                .unwrap()
                .pop()
                .unwrap()
                .waiting_since
        };
        let item = daily_agentlink::ingest::sample_matters()["items"][0].clone();
        let t0 = Utc::now() - chrono::Duration::days(5);
        let t1 = Utc::now();
        // First waiting_on: the push time.
        assert_eq!(push(&mut store, "replace", item.clone(), t0), Some(t0));
        // Reworded, both modes: kept.
        let mut reworded = item.clone();
        reworded["waiting_on"] = json!("EXAMPLE grid  co");
        reworded["status"] = json!("Still waiting");
        assert_eq!(push(&mut store, "merge", reworded.clone(), t1), Some(t0));
        assert_eq!(push(&mut store, "replace", reworded, t1), Some(t0));
        // Another party: reset.
        let mut other = item.clone();
        other["waiting_on"] = json!("Site owner");
        assert_eq!(push(&mut store, "merge", other, t1), Some(t1));
        // Cleared: gone; done: gone.
        let mut cleared = item.clone();
        cleared.as_object_mut().unwrap().remove("waiting_on");
        assert_eq!(push(&mut store, "merge", cleared, t1), None);
        assert_eq!(push(&mut store, "merge", item.clone(), t0), Some(t0));
        let mut done = item.clone();
        done["state"] = json!("done");
        assert_eq!(push(&mut store, "merge", done, t1), None);
        // The agent's own time wins.
        let mut given = item.clone();
        given["waiting_since"] = json!("2026-12-01T09:00:00Z");
        let want = "2026-12-01T09:00:00Z".parse::<DateTime<Utc>>().unwrap();
        assert_eq!(push(&mut store, "merge", given, t1), Some(want));
        // ...and stays after a push without it (same party).
        assert_eq!(push(&mut store, "merge", item.clone(), t1), Some(want));
        // A bad value is ignored with a warning, never an error.
        let mut bad = item;
        bad["waiting_since"] = json!("last week");
        let b = daily_agentlink::ingest::parse_matters(
            &json!({"schema": "v1", "mode": "merge", "items": [bad]}),
        )
        .unwrap();
        assert!(b.warnings.iter().any(|w| w.contains("waiting_since")));
        let (_, _) = apply_matters(&mut store, b, t1).unwrap();
        assert_eq!(
            store.matters().unwrap()[0].waiting_since,
            Some(want),
            "kept from the store"
        );
    }

    fn mail(id: &str, date: &str) -> Value {
        json!({"id": id, "from": {"name": "Ada Example", "email": "ada@example.com"},
               "subject": format!("Subject {id}"), "body_text": format!("Body {id}"),
               "date": date, "unread": true, "labels": ["INBOX"]})
    }

    fn push(store: &mut Store, kind: SourceKind, v: Value) -> (Value, Vec<SyncEvent>) {
        let ev = RefCell::new(Vec::new());
        let out = ingest(store, kind, &v, &|e| ev.borrow_mut().push(e)).unwrap();
        (out, ev.into_inner())
    }

    /// Addendum 2: a merge push that leaves out body_text / needs_reply (mail) or
    /// attendees_count / response (events) keeps what is stored; an explicit value replaces.
    #[test]
    fn absent_fields_keep_stored_values() {
        let mut store = Store::open_in_memory().unwrap();
        let mut m = mail("k1", "2026-12-08T09:00:00Z");
        m["needs_reply"] = json!(true);
        m["labels"] = json!(["INBOX", "IMPORTANT"]);
        push(
            &mut store,
            SourceKind::Mail,
            json!({"schema": "v1", "items": [m]}),
        );

        // Read elsewhere: the agent pushes only the flags, nothing else.
        let slim = json!({"schema": "v1", "items": [{"id": "k1", "from": "ada@example.com",
            "subject": "Subject k1", "date": "2026-12-08T09:00:00Z", "unread": false}]});
        push(&mut store, SourceKind::Mail, slim.clone());
        let got = store
            .get_many::<daily_core::MailItem>(&["k1"])
            .unwrap()
            .remove(0);
        assert!(!got.unread);
        assert!(got.needs_reply, "absent needs_reply keeps the stored true");
        assert_eq!(
            store.get_kv(&providers::body_key("k1")).unwrap().as_deref(),
            Some("Body k1"),
            "absent body_text keeps the stored body"
        );
        let meta = providers::meta(&store, Collection::Mail, "k1").unwrap();
        assert_eq!(meta.labels, ["INBOX", "IMPORTANT"]);

        // Explicit values replace.
        let mut explicit = slim;
        explicit["items"][0]["needs_reply"] = json!(false);
        explicit["items"][0]["body_text"] = json!("New body");
        push(&mut store, SourceKind::Mail, explicit);
        let got = store
            .get_many::<daily_core::MailItem>(&["k1"])
            .unwrap()
            .remove(0);
        assert!(!got.needs_reply);
        assert_eq!(
            store.get_kv(&providers::body_key("k1")).unwrap().as_deref(),
            Some("New body")
        );

        // New items without needs_reply: the default heuristic (unread from a person; not noreply).
        let fresh = json!({"schema": "v1", "items": [
            {"id": "k2", "from": "ada@example.com", "subject": "s", "date": "2026-12-08T10:00:00Z", "unread": true},
            {"id": "k3", "from": "noreply@example.com", "subject": "s", "date": "2026-12-08T10:00:00Z", "unread": true}
        ]});
        push(&mut store, SourceKind::Mail, fresh);
        let got = store
            .get_many::<daily_core::MailItem>(&["k2", "k3"])
            .unwrap();
        assert!(got[0].needs_reply && !got[1].needs_reply);

        // Events: response and attendees_count survive a push that leaves them out.
        let ev = |extra: Value| {
            let mut e = json!({"id": "e1", "calendar": "Work", "title": "Review",
                "start": "2026-12-09T10:00:00Z", "end": "2026-12-09T11:00:00Z"});
            e.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            json!({"schema": "v1", "items": [e]})
        };
        push(
            &mut store,
            SourceKind::Calendar,
            ev(json!({"response": "declined", "attendees_count": 5, "color": "#00f0ff"})),
        );
        push(
            &mut store,
            SourceKind::Calendar,
            ev(json!({"title": "Review (moved)"})),
        );
        let got = store.get_many::<CalendarEvent>(&["e1"]).unwrap().remove(0);
        assert_eq!(got.title, "Review (moved)");
        assert_eq!(got.attendance, daily_core::Attendance::Declined);
        let meta = providers::meta(&store, Collection::Events, "e1").unwrap();
        assert_eq!(
            (meta.attendees_count, meta.color.as_deref()),
            (Some(5), Some("#00f0ff"))
        );
        push(
            &mut store,
            SourceKind::Calendar,
            ev(json!({"response": "accepted", "attendees_count": 7})),
        );
        let got = store.get_many::<CalendarEvent>(&["e1"]).unwrap().remove(0);
        assert_eq!(got.attendance, daily_core::Attendance::Accepted);
        let meta = providers::meta(&store, Collection::Events, "e1").unwrap();
        assert_eq!(
            (meta.attendees_count, meta.color.as_deref()),
            (Some(7), Some("#00f0ff"))
        );
    }

    #[test]
    fn arc_pushes_upsert_replace_and_need_a_base_url() {
        let mut store = Store::open_in_memory().unwrap();
        let base = "https://arc.example.invalid/";
        let sample = ingest::sample_arc(base);
        let e = ingest(&mut store, SourceKind::Arc, &sample, &|_| {}).unwrap_err();
        assert!(e.to_string().contains("--base-url"), "{e}");
        providers::set_arc_base(&store, "https://arc.example.invalid").unwrap();
        let (out, ev) = push(&mut store, SourceKind::Arc, sample.clone());
        assert_eq!(out["new"], 2);
        assert!(matches!(&ev[0], SyncEvent::ArcUpserted { new, .. } if new.len() == 2));
        let snap = store.load_snapshot().unwrap();
        assert_eq!(snap.arc.len(), 2);
        assert_eq!(snap.arc[0].id, "proj-1042", "dated items first");
        // Same push again: idempotent. Replace with one item: the other is removed by id.
        let (out, _) = push(&mut store, SourceKind::Arc, sample.clone());
        assert_eq!(
            (out["new"].as_u64(), out["updated"].as_u64()),
            (Some(0), Some(2))
        );
        let mut one = sample;
        one["items"].as_array_mut().unwrap().truncate(1);
        let (out, ev) = push(&mut store, SourceKind::Arc, one);
        assert_eq!(out["deleted"], 1);
        assert!(
            matches!(&ev[0], SyncEvent::Removed { feed: Feed::Arc, ids } if ids == &["site-77"])
        );
        let st = store.source_statuses().unwrap();
        assert!(
            st.iter()
                .any(|s| s.kind == SourceKind::Arc && s.enabled && s.item_count == 1)
        );
        assert!(providers::set_arc_base(&store, "http://arc.example.invalid/").is_err());
    }

    #[test]
    fn mail_merge_is_idempotent_and_reports_new_ids() {
        let mut s = Store::open_in_memory().unwrap();
        let batch = json!({"schema": "v1", "source": "gmail",
            "items": [mail("a", "2026-12-08T09:00:00Z"), mail("b", "2026-12-08T10:00:00Z")]});
        let (o, ev) = push(&mut s, SourceKind::Mail, batch.clone());
        assert_eq!(
            (
                o["new"].as_u64(),
                o["updated"].as_u64(),
                o["total"].as_u64()
            ),
            (Some(2), Some(0), Some(2))
        );
        match &ev[0] {
            SyncEvent::MailUpserted { items, new } => {
                assert_eq!(items.len(), 2);
                assert_eq!(new, &["a", "b"]);
            }
            other => panic!("{other:?}"),
        }
        assert!(
            matches!(ev.last(), Some(SyncEvent::SourceStatus(st)) if st.enabled && st.state == SourceState::Ok)
        );

        // Same push again: nothing new, nothing duplicated.
        let (o, ev) = push(&mut s, SourceKind::Mail, batch);
        assert_eq!(
            (
                o["new"].as_u64(),
                o["updated"].as_u64(),
                o["total"].as_u64()
            ),
            (Some(0), Some(2), Some(2))
        );
        assert!(matches!(&ev[0], SyncEvent::MailUpserted { new, .. } if new.is_empty()));
        assert_eq!(
            s.get_kv(&providers::body_key("a")).unwrap().as_deref(),
            Some("Body a")
        );
        let m = providers::meta(&s, Collection::Mail, "a").unwrap();
        assert_eq!(m.source.as_deref(), Some("gmail"));
        assert_eq!(providers::stats(&s, SourceKind::Mail).unwrap().batches, 2);

        // Tombstone.
        let (o, ev) = push(
            &mut s,
            SourceKind::Mail,
            json!({"schema": "v1", "deleted": ["a", "zzz"]}),
        );
        assert_eq!(o["deleted"], 1);
        assert_eq!(o["total"], 1);
        assert!(matches!(&ev[0], SyncEvent::Removed { feed: Feed::Mail, ids } if ids == &["a"]));
        assert!(s.get_kv(&providers::body_key("a")).unwrap().is_none());
        assert!(providers::meta(&s, Collection::Mail, "a").is_none());
    }

    #[test]
    fn mail_replace_drops_the_rest() {
        let mut s = Store::open_in_memory().unwrap();
        push(
            &mut s,
            SourceKind::Mail,
            json!({"schema": "v1",
            "items": [mail("a", "2026-12-08T09:00:00Z"), mail("b", "2026-12-08T10:00:00Z")]}),
        );
        let (o, ev) = push(
            &mut s,
            SourceKind::Mail,
            json!({"schema": "v1", "mode": "replace",
            "items": [mail("c", "2026-12-08T11:00:00Z")]}),
        );
        assert_eq!(
            (
                o["new"].as_u64(),
                o["deleted"].as_u64(),
                o["total"].as_u64()
            ),
            (Some(1), Some(2), Some(1))
        );
        assert!(matches!(&ev[0], SyncEvent::Removed { ids, .. } if ids == &["a", "b"]));
        assert!(s.get_kv(&providers::body_key("b")).unwrap().is_none());
    }

    #[test]
    fn calendar_replace_within_window_only() {
        let mut s = Store::open_in_memory().unwrap();
        let ev = |id: &str, start: &str, end: &str| json!({"id": id, "calendar": "Work", "title": id, "start": start, "end": end});
        push(
            &mut s,
            SourceKind::Calendar,
            json!({"schema": "v1", "items": [
            ev("in", "2026-12-08T09:00:00Z", "2026-12-08T10:00:00Z"),
            ev("out", "2026-12-20T09:00:00Z", "2026-12-20T10:00:00Z")]}),
        );
        let (o, events) = push(
            &mut s,
            SourceKind::Calendar,
            json!({"schema": "v1", "mode": "replace",
            "window": {"from": "2026-12-08T00:00:00Z", "to": "2026-12-09T00:00:00Z"},
            "items": [ev("new", "2026-12-08T12:00:00Z", "2026-12-08T13:00:00Z")]}),
        );
        assert_eq!(
            (
                o["new"].as_u64(),
                o["deleted"].as_u64(),
                o["total"].as_u64()
            ),
            (Some(1), Some(1), Some(2))
        );
        assert!(
            matches!(&events[0], SyncEvent::Removed { feed: Feed::Events, ids } if ids == &["in"])
        );
        assert!(matches!(&events[1], SyncEvent::EventsUpserted { new, .. } if new == &["new"]));
        let mut ids = s.ids(Collection::Events).unwrap();
        ids.sort();
        assert_eq!(ids, ["new", "out"]);
    }

    #[test]
    fn refuses_bad_payloads_and_other_providers() {
        let mut s = Store::open_in_memory().unwrap();
        let e = ingest(
            &mut s,
            SourceKind::Mail,
            &json!({"schema": "v1", "items": [{"id": "x"}]}),
            &|_| {},
        )
        .unwrap_err();
        assert!(
            e.to_string().contains("items[0]: missing field `from`"),
            "{e}"
        );
        assert_eq!(
            s.count(Collection::Mail).unwrap(),
            0,
            "nothing written on error"
        );
        let e = ingest(
            &mut s,
            SourceKind::Github,
            &json!({"schema": "v1"}),
            &|_| {},
        )
        .unwrap_err();
        assert!(e.to_string().contains("does not take pushed data"));
        providers::set_provider(&mut s, SourceKind::Mail, ProviderId::MacosLocal).unwrap();
        let e = ingest(&mut s, SourceKind::Mail, &json!({"schema": "v1"}), &|_| {}).unwrap_err();
        assert!(e.to_string().contains("--provider agent-bridge"), "{e}");
    }

    #[test]
    fn snapshot_follows_the_events() {
        let mut s = Store::open_in_memory().unwrap();
        let mut snap = daily_core::Snapshot::default();
        let ev = RefCell::new(Vec::new());
        ingest(&mut s, SourceKind::Mail, &ingest::sample_mail(), &|e| {
            ev.borrow_mut().push(e)
        })
        .unwrap();
        for e in ev.into_inner() {
            snap.apply(e);
        }
        assert_eq!(snap.mail.len(), 1);
        assert_eq!(snap.mail[0].id, "msg-18c2f0a1");
    }

    fn kv_keys(store: &Store) -> Vec<String> {
        let mut v = store.kv_keys_with_prefix("bridge.body.").unwrap();
        v.extend(store.kv_keys_with_prefix("bridge.meta.").unwrap());
        v.sort();
        v
    }

    /// Bug hunt 1: bodies and extra fields of mail that is no longer cached (left by older
    /// versions or a provider switch) were never pruned. Ids with ':', '@', spaces, '%' and
    /// '_' must round-trip through the keys.
    #[test]
    fn mail_push_prunes_orphan_bridge_kv_with_odd_ids() {
        let mut store = Store::open_in_memory().unwrap();
        let ids = ["a:b@example.com", "with space", "100%_x", "<x@y>"];
        let items: Vec<Value> = ids
            .iter()
            .map(|id| mail(id, "2026-12-08T09:00:00Z"))
            .collect();
        push(
            &mut store,
            SourceKind::Mail,
            json!({"schema": "v1", "mode": "merge", "items": items}),
        );
        // Orphans an older version left behind.
        store
            .set_kv_many(&[
                (providers::body_key("gone:1@example.com"), "old".into()),
                (providers::meta_key(Collection::Mail, "gone 2"), "{}".into()),
                (
                    providers::meta_key(Collection::Events, "cal:ev_2026@x"),
                    "{}".into(),
                ),
            ])
            .unwrap();
        // A tombstone for one real id.
        push(
            &mut store,
            SourceKind::Mail,
            json!({"schema": "v1", "mode": "merge", "items": [], "deleted": ["with space"]}),
        );
        let keys = kv_keys(&store);
        for id in ["a:b@example.com", "100%_x", "<x@y>"] {
            assert!(keys.contains(&providers::body_key(id)), "{id}: {keys:?}");
            assert!(
                keys.contains(&providers::meta_key(Collection::Mail, id)),
                "{id}"
            );
            assert_eq!(
                store.get_kv(&providers::body_key(id)).unwrap().as_deref(),
                Some(format!("Body {id}").as_str())
            );
        }
        assert!(!keys.iter().any(|k| k.contains("with space")), "{keys:?}");
        assert!(!keys.iter().any(|k| k.contains("gone")), "{keys:?}");
        // Events are pruned by calendar pushes, not mail pushes.
        assert!(keys.iter().any(|k| k.contains("cal:ev_2026@x")));
        push(
            &mut store,
            SourceKind::Calendar,
            json!({"schema": "v1", "mode": "merge", "items": []}),
        );
        assert!(!kv_keys(&store).iter().any(|k| k.contains("cal:ev_2026@x")));
    }

    #[test]
    fn replace_and_tombstones_drop_event_meta() {
        let mut store = Store::open_in_memory().unwrap();
        let ev = |id: &str| {
            json!({"id": id, "calendar": "Work", "title": "T", "start": "2026-12-13T09:00:00Z",
                   "end": "2026-12-13T10:00:00Z", "attendees_count": 3})
        };
        push(
            &mut store,
            SourceKind::Calendar,
            json!({"schema": "v1", "mode": "merge",
                   "items": [ev("work:e1_20261213T090000Z"), ev("e2@example.com")]}),
        );
        assert_eq!(kv_keys(&store).len(), 2);
        push(
            &mut store,
            SourceKind::Calendar,
            json!({"schema": "v1", "mode": "replace", "items": [ev("e2@example.com")]}),
        );
        assert_eq!(
            kv_keys(&store),
            [providers::meta_key(Collection::Events, "e2@example.com")]
        );
    }

    /// Bug hunt 1: an all-day event pushed with end == start had zero length and fell out
    /// of the day's window (`ts_end > from`).
    #[test]
    fn all_day_event_with_inclusive_end_lasts_the_day() {
        let mut store = Store::open_in_memory().unwrap();
        push(
            &mut store,
            SourceKind::Calendar,
            json!({"schema": "v1", "items": [
                {"id": "d1", "title": "Holiday", "start": "2026-12-24T00:00:00Z",
                 "end": "2026-12-24T00:00:00Z", "all_day": true}]}),
        );
        let day = daily_core::Window {
            from: "2026-12-24T00:00:00Z".parse().unwrap(),
            to: "2026-12-25T00:00:00Z".parse().unwrap(),
        };
        let v = store.events_between(day, 10).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].end - v[0].start, chrono::Duration::days(1));
    }
}
