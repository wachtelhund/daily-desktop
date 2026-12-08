//! Live refresh for pushes written by another process. Owner: dd-link.
//!
//! A push that reaches the open app over the socket emits its per-item events right away
//! (`crate::ingest`). A push can also be written straight to the cache by another process:
//! `daily ingest` falls back to the store when the app does not answer in time, or an agent
//! runs a second CLI. The store's change hub only reaches connections in this process, so this
//! watcher polls the push statistics (two small kv rows) and, for a push whose
//! `writer_pid` is not ours, emits the same events the socket path would: `Removed`, then
//! `MailUpserted` / `EventsUpserted` with the ids the UI has not seen, then the source status.

use crate::providers::{self, IngestStats};
use daily_core::{Feed, Result, SourceKind, SyncEvent};
use daily_store::{Collection, Store};
use std::collections::{HashMap, HashSet};
use std::time::Duration;

/// How often the watcher looks; the open app shows foreign pushes within this plus a frame.
pub const POLL: Duration = Duration::from_millis(400);

const FEEDS: [SourceKind; 3] = [SourceKind::Mail, SourceKind::Calendar, SourceKind::Arc];

pub struct Watcher {
    pid: u32,
    /// The last `daily ingest agent` seen (kv `agent.last_push`).
    agent_push: Option<String>,
    /// The last `daily ingest matters` seen (kv `matters.last_push`) and the matter ids then.
    matters_push: Option<String>,
    matter_ids: HashSet<String>,
    seen: HashMap<SourceKind, Option<IngestStats>>,
    ids: HashMap<SourceKind, HashSet<String>>,
}

fn collection(kind: SourceKind) -> Collection {
    match kind {
        SourceKind::Mail => Collection::Mail,
        SourceKind::Arc => Collection::Arc,
        _ => Collection::Events,
    }
}

impl Watcher {
    /// Start from what the cache holds now (the UI loaded the same on startup).
    pub fn new(store: &Store, pid: u32) -> Result<Self> {
        let mut w = Self {
            pid,
            agent_push: store.get_kv(crate::ingest::AGENT_PUSH_KEY)?,
            matters_push: store.get_kv(crate::ingest::MATTERS_PUSH_KEY)?,
            matter_ids: store.ids(Collection::Matters)?.into_iter().collect(),
            seen: HashMap::new(),
            ids: HashMap::new(),
        };
        for k in FEEDS {
            w.seen.insert(k, providers::stats(store, k));
            w.ids
                .insert(k, store.ids(collection(k))?.into_iter().collect());
        }
        Ok(w)
    }

    /// One look. Returns the events to send to the UI (empty when nothing foreign happened).
    pub fn poll(&mut self, store: &Store) -> Result<Vec<SyncEvent>> {
        let mut out = Vec::new();
        let push = store.get_kv(crate::ingest::AGENT_PUSH_KEY)?;
        if push != self.agent_push {
            self.agent_push = push.clone();
            let p: Option<crate::ingest::AgentPush> =
                push.and_then(|j| serde_json::from_str(&j).ok());
            if let Some(p) = p.filter(|p| p.writer_pid != self.pid) {
                for id in p.request_ids {
                    let r: Option<daily_core::AgentResult> = store
                        .agent_result(&id)?
                        .and_then(|j| serde_json::from_str(&j).ok());
                    if let Some(r) = r {
                        out.push(SyncEvent::AgentResult(r));
                    }
                }
            }
        }
        let mpush = store.get_kv(crate::ingest::MATTERS_PUSH_KEY)?;
        if mpush != self.matters_push {
            self.matters_push = mpush.clone();
            let current: HashSet<String> = store.ids(Collection::Matters)?.into_iter().collect();
            let known = std::mem::replace(&mut self.matter_ids, current.clone());
            let p: Option<crate::ingest::MattersPush> =
                mpush.and_then(|j| serde_json::from_str(&j).ok());
            if p.is_some_and(|p| p.writer_pid != self.pid) {
                let mut gone: Vec<String> = known.difference(&current).cloned().collect();
                if !gone.is_empty() {
                    gone.sort();
                    out.push(SyncEvent::Removed {
                        feed: Feed::Matters,
                        ids: gone,
                    });
                }
                let items = store.matters()?;
                let new = items
                    .iter()
                    .map(|m| m.id.clone())
                    .filter(|id| !known.contains(id))
                    .collect();
                out.push(SyncEvent::MattersUpserted { items, new });
            }
        }
        for k in FEEDS {
            let now = providers::stats(store, k);
            if self.seen.get(&k) == Some(&now) {
                continue;
            }
            let foreign = now.as_ref().is_some_and(|s| s.writer_pid != Some(self.pid));
            self.seen.insert(k, now);
            let current: HashSet<String> = store.ids(collection(k))?.into_iter().collect();
            let known = self.ids.insert(k, current.clone()).unwrap_or_default();
            if foreign {
                out.extend(refresh(store, k, &known, &current)?);
            }
        }
        Ok(out)
    }
}

/// The events that bring the UI from `known` to the cache's current state.
fn refresh(
    store: &Store,
    kind: SourceKind,
    known: &HashSet<String>,
    current: &HashSet<String>,
) -> Result<Vec<SyncEvent>> {
    let mut out = Vec::new();
    let feed = match kind {
        SourceKind::Mail => Feed::Mail,
        SourceKind::Arc => Feed::Arc,
        _ => Feed::Events,
    };
    let mut gone: Vec<String> = known.difference(current).cloned().collect();
    if !gone.is_empty() {
        gone.sort();
        out.push(SyncEvent::Removed { feed, ids: gone });
    }
    let snap = store.load_snapshot()?;
    let is_new = |id: &String| !known.contains(id);
    match kind {
        SourceKind::Mail => {
            let new = snap
                .mail
                .iter()
                .map(|m| m.id.clone())
                .filter(is_new)
                .collect();
            out.push(SyncEvent::MailUpserted {
                items: snap.mail,
                new,
            });
        }
        SourceKind::Arc => {
            let new = snap
                .arc
                .iter()
                .map(|a| a.id.clone())
                .filter(is_new)
                .collect();
            out.push(SyncEvent::ArcUpserted {
                items: snap.arc,
                new,
            });
        }
        _ => {
            let new = snap
                .events
                .iter()
                .map(|e| e.id.clone())
                .filter(is_new)
                .collect();
            out.push(SyncEvent::EventsUpserted {
                items: snap.events,
                new,
            });
        }
    }
    if let Some(s) = store
        .source_statuses()?
        .into_iter()
        .find(|s| s.kind == kind)
    {
        out.push(SyncEvent::SourceStatus(s));
    }
    Ok(out)
}

/// The watcher thread: runs for the app's lifetime.
pub fn run(store: Store, emit: &dyn Fn(SyncEvent)) {
    let Ok(mut w) = Watcher::new(&store, std::process::id()) else {
        return;
    };
    loop {
        std::thread::sleep(POLL);
        if let Ok(events) = w.poll(&store) {
            events.into_iter().for_each(emit);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use daily_agentlink::ingest::sample_mail;
    use serde_json::json;

    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    fn temp_db() -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!(
            "daily-watch-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&d).unwrap();
        d.join("cache.db")
    }

    /// Regression (layout-02x F): a push written by another connection, as `daily ingest`
    /// does when it falls back to the store, reaches the open app as per-item events.
    #[test]
    fn foreign_push_reaches_the_open_app() {
        let db = temp_db();
        let app_store = Store::open(&db).unwrap();
        let mut w = Watcher::new(&app_store, 1).unwrap();
        assert!(w.poll(&app_store).unwrap().is_empty());

        // "Another process": its own connection, its own pid in the stats.
        let mut cli = Store::open(&db).unwrap();
        crate::ingest::ingest(&mut cli, SourceKind::Mail, &sample_mail(), &|_| {}).unwrap();
        let ev = w.poll(&app_store).unwrap();
        let new = ev.iter().find_map(|e| match e {
            SyncEvent::MailUpserted { items, new } => Some((items.len(), new.clone())),
            _ => None,
        });
        let (n, new) = new.expect("mail upsert for the foreign push");
        assert!(n >= 1 && new.len() == 1, "{new:?}");
        assert!(
            ev.iter()
                .any(|e| matches!(e, SyncEvent::SourceStatus(s) if s.kind == SourceKind::Mail))
        );

        // The UI ends up showing the pushed items.
        let mut snap = app_store.load_snapshot().unwrap();
        snap.mail.clear();
        ev.into_iter().for_each(|e| snap.apply(e));
        assert!(new.iter().all(|id| snap.mail.iter().any(|m| &m.id == id)));

        // Nothing new: nothing emitted. A tombstone: removed by id.
        assert!(w.poll(&app_store).unwrap().is_empty());
        let gone = new[0].clone();
        let del = json!({"schema": "v1", "items": [], "deleted": [gone]});
        crate::ingest::ingest(&mut cli, SourceKind::Mail, &del, &|_| {}).unwrap();
        let ev = w.poll(&app_store).unwrap();
        assert!(matches!(&ev[0], SyncEvent::Removed { feed: Feed::Mail, ids } if ids == &[gone]));
        let _ = std::fs::remove_dir_all(db.parent().unwrap());
    }

    /// A push in this process already emitted its events: the watcher only catches up.
    #[test]
    fn own_pushes_are_not_emitted_twice() {
        let db = temp_db();
        let mut store = Store::open(&db).unwrap();
        let mut w = Watcher::new(&store, std::process::id()).unwrap();
        crate::ingest::ingest(&mut store, SourceKind::Mail, &sample_mail(), &|_| {}).unwrap();
        assert!(w.poll(&store).unwrap().is_empty());
        assert_eq!(w.ids[&SourceKind::Mail].len(), 1);
        let _ = std::fs::remove_dir_all(db.parent().unwrap());
    }
}
