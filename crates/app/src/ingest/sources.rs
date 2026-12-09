//! `nod ingest sources` / `nod ingest items` (Nod >= 0.6.0): apply the agent's source
//! declaration and generic evidence items to the store, and list declared sources for
//! `nod sources` / `nod status`. Counts only in replies; never content.

use super::MAX_WARNINGS;
use chrono::{DateTime, Utc};
use daily_agentlink::ingest::{self, ItemsBatch, Mode, SourcesBatch};
use daily_core::{Error, Feed, Result, SyncEvent};
use daily_store::Store;
use serde_json::{Value, json};

fn warnings_json(v: &mut Value, w: &[String]) {
    v["warnings"] = json!(w.iter().take(MAX_WARNINGS).collect::<Vec<_>>());
    v["more_warnings"] = json!(w.len().saturating_sub(MAX_WARNINGS));
}

/// The full declared list as a UI event.
pub fn declared_event(store: &Store) -> Result<SyncEvent> {
    Ok(SyncEvent::SourcesDeclared(store.declared_sources()?))
}

/// Apply a validated source declaration.
pub fn apply_sources(
    store: &mut Store,
    b: SourcesBatch,
    _now: DateTime<Utc>,
) -> Result<(Value, Vec<SyncEvent>)> {
    let d = store.declare_sources(&b.sources, b.mode == Mode::Replace, &b.deleted)?;
    let total = store.stored_sources()?.len();
    let mut out = json!({
        "feed": "sources",
        "mode": b.mode,
        "received": b.sources.len(),
        "new": d.new.len(),
        "updated": d.updated.len(),
        "deleted": d.removed.len(),
        "evidence_removed": d.removed_evidence.len(),
        "total": total,
    });
    warnings_json(&mut out, &b.warnings);
    let mut events = Vec::with_capacity(2);
    if !d.removed_evidence.is_empty() {
        events.push(SyncEvent::Removed {
            feed: Feed::Evidence,
            ids: d.removed_evidence,
        });
    }
    events.push(declared_event(store)?);
    Ok((out, events))
}

/// `nod ingest sources`, shared by the socket handler and the CLI.
pub fn ingest_sources(
    store: &mut Store,
    payload: &Value,
    emit: &dyn Fn(SyncEvent),
) -> Result<Value> {
    let b = ingest::parse_sources(payload).map_err(|e| Error::Parse(e.to_string()))?;
    let (out, events) = apply_sources(store, b, Utc::now())?;
    events.into_iter().for_each(emit);
    Ok(out)
}

/// Apply a validated evidence push. The source must be declared.
pub fn apply_items(
    store: &mut Store,
    b: ItemsBatch,
    now: DateTime<Utc>,
) -> Result<(Value, Vec<SyncEvent>)> {
    let declared = store.declared_sources()?;
    if !declared.iter().any(|d| d.id == b.source_id) {
        let known: Vec<&str> = declared.iter().map(|d| d.id.as_str()).collect();
        return Err(Error::Parse(format!(
            "source_id {:?} is not declared; declare it first with `nod ingest sources` (declared: {})",
            b.source_id,
            if known.is_empty() {
                "none".to_owned()
            } else {
                known.join(", ")
            }
        )));
    }
    let w = store.put_evidence(&b.source_id, &b.items, b.mode == Mode::Replace, &b.deleted)?;
    store.bump_source(&b.source_id, w.total, now)?;
    let mut out = json!({
        "feed": "items",
        "source_id": b.source_id,
        "mode": b.mode,
        "received": b.items.len(),
        "new": w.new.len(),
        "updated": w.updated,
        "deleted": w.removed.len(),
        "total": w.total,
    });
    warnings_json(&mut out, &b.warnings);
    let mut events = Vec::with_capacity(3);
    if !w.removed.is_empty() {
        events.push(SyncEvent::Removed {
            feed: Feed::Evidence,
            ids: w.removed,
        });
    }
    if !b.items.is_empty() {
        events.push(SyncEvent::EvidenceUpserted {
            items: b.items,
            new: w.new,
        });
    }
    events.push(declared_event(store)?);
    Ok((out, events))
}

/// `nod ingest items`, shared by the socket handler and the CLI.
pub fn ingest_items(store: &mut Store, payload: &Value, emit: &dyn Fn(SyncEvent)) -> Result<Value> {
    let b = ingest::parse_items(payload).map_err(|e| Error::Parse(e.to_string()))?;
    let (out, events) = apply_items(store, b, Utc::now())?;
    events.into_iter().for_each(emit);
    Ok(out)
}

/// `nod sources` / `sources.list`: the declared sources, plus the local sources Nod can read
/// itself (their enabled flag and state), and whether the agent has declared yet.
pub fn sources_json(store: &Store) -> Result<Value> {
    Ok(json!({
        "sources": store.declared_sources()?,
        "agent_declared": store.agent_declared()?,
        "local": store.source_statuses()?,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use daily_core::sources::{DeclOrigin, DeclStatus};
    use daily_core::{SourceKind, SourceState, SourceStatus};

    fn sources(v: Value) -> Vec<SyncEvent> {
        let mut store = Store::open_in_memory().unwrap();
        apply_sources(&mut store, ingest::parse_sources(&v).unwrap(), Utc::now())
            .unwrap()
            .1
    }

    #[test]
    fn declare_then_push_items_bumps_counts() {
        let mut store = Store::open_in_memory().unwrap();
        let (out, ev) = apply_sources(
            &mut store,
            ingest::parse_sources(&ingest::sample_sources()).unwrap(),
            Utc::now(),
        )
        .unwrap();
        assert_eq!(
            (out["new"].as_u64(), out["total"].as_u64()),
            (Some(2), Some(2))
        );
        assert!(matches!(ev.last(), Some(SyncEvent::SourcesDeclared(v)) if v.len() == 2));

        let now = Utc::now();
        let (out, ev) = apply_items(
            &mut store,
            ingest::parse_items(&ingest::sample_items()).unwrap(),
            now,
        )
        .unwrap();
        assert_eq!(out["new"], 1);
        assert_eq!(out["total"], 1);
        assert!(ev.iter().any(
            |e| matches!(e, SyncEvent::EvidenceUpserted { new, .. } if new == &["tracker:T-123"])
        ));
        let t = store
            .declared_sources()
            .unwrap()
            .into_iter()
            .find(|d| d.id == "tracker")
            .unwrap();
        assert_eq!(t.item_count, 1);
        assert_eq!(t.synced_at, Some(now));
        // The agent's status stays.
        assert_eq!(t.status, DeclStatus::Error);
        assert!(store.evidence("tracker", "T-123").unwrap().is_some());

        // Replace with nothing: the item is removed.
        let v = json!({"schema": "v1", "source_id": "tracker", "mode": "replace", "items": []});
        let (out, ev) = apply_items(&mut store, ingest::parse_items(&v).unwrap(), now).unwrap();
        assert_eq!(
            (out["deleted"].as_u64(), out["total"].as_u64()),
            (Some(1), Some(0))
        );
        assert!(ev.iter().any(|e| matches!(e, SyncEvent::Removed { feed: Feed::Evidence, ids } if ids == &["tracker:T-123"])));
    }

    #[test]
    fn items_need_a_declared_source() {
        let mut store = Store::open_in_memory().unwrap();
        let err = apply_items(
            &mut store,
            ingest::parse_items(&ingest::sample_items()).unwrap(),
            Utc::now(),
        )
        .unwrap_err();
        assert!(err.to_string().contains("not declared"), "{err}");
    }

    #[test]
    fn replace_drops_unlisted_sources_and_their_items() {
        let mut store = Store::open_in_memory().unwrap();
        apply_sources(
            &mut store,
            ingest::parse_sources(&ingest::sample_sources()).unwrap(),
            Utc::now(),
        )
        .unwrap();
        apply_items(
            &mut store,
            ingest::parse_items(&ingest::sample_items()).unwrap(),
            Utc::now(),
        )
        .unwrap();
        let v = json!({"schema": "v1", "mode": "replace", "sources": [
            {"id": "notes", "label": "Notes", "kind": "notes", "icon": "doc"}]});
        let (out, ev) =
            apply_sources(&mut store, ingest::parse_sources(&v).unwrap(), Utc::now()).unwrap();
        assert_eq!(out["deleted"], 2);
        assert_eq!(out["evidence_removed"], 1);
        assert!(matches!(
            &ev[0],
            SyncEvent::Removed {
                feed: Feed::Evidence,
                ..
            }
        ));
        let ids: Vec<String> = store
            .declared_sources()
            .unwrap()
            .into_iter()
            .map(|d| d.id)
            .collect();
        assert_eq!(ids, ["notes"]);
        assert!(store.evidence("tracker", "T-123").unwrap().is_none());
    }

    #[test]
    fn merge_keeps_order_and_appends() {
        let mut store = Store::open_in_memory().unwrap();
        apply_sources(
            &mut store,
            ingest::parse_sources(&ingest::sample_sources()).unwrap(),
            Utc::now(),
        )
        .unwrap();
        let v = json!({"schema": "v1", "mode": "merge", "sources": [
            {"id": "notes", "label": "Notes", "kind": "notes"},
            {"id": "tracker", "label": "Tracker", "kind": "issue-tracker", "status": "ok"}],
            "deleted": ["mail"]});
        apply_sources(&mut store, ingest::parse_sources(&v).unwrap(), Utc::now()).unwrap();
        let v = store.declared_sources().unwrap();
        let ids: Vec<&str> = v.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, ["tracker", "notes"]);
        assert_eq!(v[0].status, DeclStatus::Ok);
    }

    #[test]
    fn sources_json_lists_declared_and_local() {
        let store = Store::open_in_memory().unwrap();
        let mut s = SourceStatus::off(SourceKind::Calendar);
        s.enabled = true;
        s.state = SourceState::Ok;
        store.put_source_status(&s).unwrap();
        let v = sources_json(&store).unwrap();
        assert_eq!(v["agent_declared"], false);
        assert_eq!(v["sources"][0]["id"], "calendar");
        assert_eq!(v["sources"][0]["origin"], "adapter");
        assert!(v["local"].as_array().unwrap().len() >= 4);
        let _ = DeclOrigin::Legacy;
        assert!(!sources(ingest::sample_sources()).is_empty());
    }
}
