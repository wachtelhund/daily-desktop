//! Applies a validated agent-bridge batch (`daily_agentlink::ingest`) to the cache and reports
//! what changed as per-item [`SyncEvent`]s: `Removed` first, then `MailUpserted` /
//! `EventsUpserted` whose `new` ids let the UI animate arrivals. Writes go through the store,
//! so the change hub wakes the AI task at once. Shared by the socket handler and the CLI.

use crate::providers::{self, IngestStats};
use chrono::{DateTime, Utc};
use daily_agentlink::ingest::{self, EventBatch, MailBatch, Meta, Mode};
use daily_core::{
    CalendarEvent, Error, Feed, ProviderId, Result, SourceKind, SourceState, SourceStatus,
    SyncEvent,
};
use daily_store::{Collection, Store};
use serde_json::{Value, json};
use std::collections::HashSet;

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
            "{kind} uses the {p} provider; switch with `daily sources enable {kind} --provider agent-bridge` before pushing"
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

fn meta_pairs(c: Collection, meta: &[(String, Meta)]) -> Result<Vec<(String, String)>> {
    meta.iter()
        .filter(|(_, m)| *m != Meta::default())
        .map(|(id, m)| Ok((providers::meta_key(c, id), serde_json::to_string(m)?)))
        .collect()
}

/// Apply a mail batch. Returns the outcome and the events for the UI.
pub fn apply_mail(
    store: &mut Store,
    b: MailBatch,
    now: DateTime<Utc>,
) -> Result<(Outcome, Vec<SyncEvent>)> {
    check_provider(store, SourceKind::Mail)?;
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
    pairs.extend(meta_pairs(Collection::Mail, &b.meta)?);
    store.set_kv_many(&pairs)?;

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
    if !b.items.is_empty() {
        events.push(SyncEvent::MailUpserted {
            items: b.items,
            new,
        });
    }
    events.push(SyncEvent::SourceStatus(status));
    Ok((o, events))
}

/// Apply a calendar batch. `replace` with a window only replaces events overlapping it.
pub fn apply_events(
    store: &mut Store,
    b: EventBatch,
    now: DateTime<Utc>,
) -> Result<(Outcome, Vec<SyncEvent>)> {
    check_provider(store, SourceKind::Calendar)?;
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
    store.set_kv_many(&meta_pairs(Collection::Events, &b.meta)?)?;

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
    events.push(SyncEvent::SourceStatus(status));
    Ok((o, events))
}

/// Validate and apply a raw payload for `kind` (mail or calendar).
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
}
