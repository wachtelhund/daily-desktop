//! Source registry and generic evidence (Nod >= 0.6.0); see `daily_core::sources`.
//!
//! Both live in the generic `items` table, so no SQL migration is needed:
//! - kind `source`: one [`DeclaredSource`] per id, `sort_key` = display order;
//! - kind `evidence`: one [`EvidenceItem`] per `source_id:id`, `ts` = its timestamp.
//!
//! Migration of a pre-0.6.0 install is read-side: until the agent has declared sources
//! (kv [`KEY_AGENT_DECLARED`]), [`Store::declared_sources`] adds a [`DeclOrigin::Legacy`]
//! entry for every built-in source that is enabled locally. The first agent declaration
//! replaces them.

use super::{Collection, Item, Store, decode, st};
use chrono::{DateTime, Utc};
use daily_core::sources::{DeclOrigin, DeclaredSource, EvidenceItem, adapter_source, evidence_key};
use daily_core::{Result, SourceKind, SourceStatus};
use rusqlite::{OptionalExtension, params};
use std::borrow::Cow;
use std::collections::HashSet;

/// kv flag: the agent has declared sources at least once (its declaration wins from then on).
pub const KEY_AGENT_DECLARED: &str = "sources.agent_declared";

impl Item for DeclaredSource {
    const COLLECTION: Collection = Collection::Sources;
    fn key(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.id)
    }
    fn ts(&self) -> i64 {
        self.synced_at.map_or(0, |t| t.timestamp())
    }
    fn sort_key(&self) -> i64 {
        i64::from(self.order)
    }
}

impl Item for EvidenceItem {
    const COLLECTION: Collection = Collection::Evidence;
    fn key(&self) -> Cow<'_, str> {
        Cow::Owned(evidence_key(&self.source_id, &self.id))
    }
    fn ts(&self) -> i64 {
        self.timestamp.map_or(0, |t| t.timestamp())
    }
}

/// What [`Store::declare_sources`] changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Declared {
    pub new: Vec<String>,
    pub updated: Vec<String>,
    /// Sources that disappeared (their evidence items were removed too).
    pub removed: Vec<String>,
    /// Keys of the evidence items removed with them.
    pub removed_evidence: Vec<String>,
}

/// What [`Store::put_evidence`] changed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EvidenceWrite {
    /// Keys not stored before.
    pub new: Vec<String>,
    pub updated: usize,
    /// Keys removed (tombstones, or a `replace` that dropped them).
    pub removed: Vec<String>,
    /// Items of the source after the write.
    pub total: usize,
}

impl Store {
    /// Sources stored in the registry (agent and adapter declarations), in display order.
    pub fn stored_sources(&self) -> Result<Vec<DeclaredSource>> {
        self.query(
            "SELECT json FROM items WHERE kind = 'source' ORDER BY sort_key, id LIMIT ?1",
            [10_000i64],
            16,
        )
    }

    fn stored_source(&self, id: &str) -> Result<Option<DeclaredSource>> {
        self.conn
            .prepare_cached("SELECT json FROM items WHERE kind = 'source' AND id = ?1")
            .map_err(st)?
            .query_row([id], decode)
            .optional()
            .map_err(st)?
            .transpose()
    }

    /// Has the agent declared sources yet?
    pub fn agent_declared(&self) -> Result<bool> {
        Ok(self.get_kv(KEY_AGENT_DECLARED)?.as_deref() == Some("1"))
    }

    /// The sources Settings and matter chips show, in display order: the registry, plus (until
    /// the agent declares) every locally enabled built-in source not in it yet.
    pub fn declared_sources(&self) -> Result<Vec<DeclaredSource>> {
        let mut out = self.stored_sources()?;
        if self.agent_declared()? {
            return Ok(out);
        }
        let mut next = out.iter().map(|d| d.order + 1).max().unwrap_or(0);
        for s in self.source_statuses()? {
            if !s.enabled {
                continue;
            }
            let Some(mut d) = DeclaredSource::for_kind(s.kind, DeclOrigin::Legacy) else {
                continue;
            };
            if out.iter().any(|x| x.id == d.id) {
                continue;
            }
            d.absorb(&s);
            d.order = next;
            next += 1;
            out.push(d);
        }
        Ok(out)
    }

    /// Apply the agent's declaration. `replace`: `list` is the full set; everything else
    /// disappears. Otherwise upsert `list` and remove `deleted`. Either way the agent's
    /// declaration wins from now on (legacy entries are no longer derived).
    pub fn declare_sources(
        &mut self,
        list: &[DeclaredSource],
        replace: bool,
        deleted: &[String],
    ) -> Result<Declared> {
        let before = self.stored_sources()?;
        let before_ids: HashSet<&str> = before.iter().map(|d| d.id.as_str()).collect();
        let listed: HashSet<&str> = list.iter().map(|d| d.id.as_str()).collect();
        let mut out = Declared::default();
        let mut next = before.iter().map(|d| d.order + 1).max().unwrap_or(0);
        let mut rows = Vec::with_capacity(list.len());
        for (i, d) in list.iter().enumerate() {
            let mut d = d.clone();
            d.origin = DeclOrigin::Agent;
            d.order = if replace {
                i as u32
            } else if let Some(old) = before.iter().find(|o| o.id == d.id) {
                old.order
            } else {
                next += 1;
                next - 1
            };
            if before_ids.contains(d.id.as_str()) {
                out.updated.push(d.id.clone());
            } else {
                out.new.push(d.id.clone());
            }
            rows.push(d);
        }
        out.removed = if replace {
            before
                .iter()
                .filter(|d| !listed.contains(d.id.as_str()))
                .map(|d| d.id.clone())
                .collect()
        } else {
            deleted
                .iter()
                .filter(|id| before_ids.contains(id.as_str()) && !listed.contains(id.as_str()))
                .cloned()
                .collect()
        };
        for id in &out.removed {
            out.removed_evidence.extend(self.evidence_keys(id)?);
        }
        let tx = self.conn.transaction().map_err(st)?;
        {
            let mut del = tx
                .prepare_cached("DELETE FROM items WHERE kind = ?1 AND id = ?2")
                .map_err(st)?;
            for id in &out.removed {
                del.execute(params![Collection::Sources.as_str(), id])
                    .map_err(st)?;
            }
            for k in &out.removed_evidence {
                del.execute(params![Collection::Evidence.as_str(), k])
                    .map_err(st)?;
            }
        }
        Self::write_rows(&tx, &rows)?;
        tx.execute(
            "INSERT INTO kv(key, value) VALUES (?1, '1') ON CONFLICT(key) DO UPDATE SET value = '1'",
            [KEY_AGENT_DECLARED],
        )
        .map_err(st)?;
        tx.commit().map_err(st)?;
        self.notify(super::Change::Items {
            collection: Collection::Sources,
            count: rows.len() + out.removed.len(),
        });
        Ok(out)
    }

    /// Keep the registry entry of a built-in source in step with its local status (called by
    /// [`Store::put_source_status`]). An enabled mail, calendar or Arc source is declared on
    /// first use ([`DeclOrigin::Adapter`]); an existing entry takes the status's health and
    /// counts; disabling removes an adapter entry (an agent's entry stays: it owns it).
    /// Returns whether the registry changed.
    pub(crate) fn sync_registry(&self, s: &SourceStatus) -> Result<bool> {
        let Some((id, ..)) = adapter_source(s.kind) else {
            return Ok(false);
        };
        match self.stored_source(id)? {
            Some(d) if !s.enabled && d.origin == DeclOrigin::Adapter => {
                self.conn
                    .prepare_cached("DELETE FROM items WHERE kind = 'source' AND id = ?1")
                    .map_err(st)?
                    .execute([id])
                    .map_err(st)?;
                Ok(true)
            }
            Some(mut d) if s.enabled => {
                let old = d.clone();
                d.absorb(s);
                let changed = d != old;
                if changed {
                    self.upsert_shared(&[d])?;
                }
                Ok(changed)
            }
            None if s.enabled
                && matches!(
                    s.kind,
                    SourceKind::Mail | SourceKind::Calendar | SourceKind::Arc
                ) =>
            {
                let Some(mut d) = DeclaredSource::for_kind(s.kind, DeclOrigin::Adapter) else {
                    return Ok(false);
                };
                d.absorb(s);
                d.order = self.next_order()?;
                self.upsert_shared(&[d])?;
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn next_order(&self) -> Result<u32> {
        let max: Option<i64> = self
            .conn
            .prepare_cached("SELECT max(sort_key) FROM items WHERE kind = 'source'")
            .map_err(st)?
            .query_row([], |r| r.get(0))
            .map_err(st)?;
        Ok(max.map_or(0, |m| m.max(-1) as u32 + 1))
    }

    /// Declare a built-in source if it is not in the registry yet (the GitHub local source,
    /// for example). Returns whether it was added.
    pub fn ensure_declared(&self, kind: SourceKind) -> Result<bool> {
        let Some(mut d) = DeclaredSource::for_kind(kind, DeclOrigin::Adapter) else {
            return Ok(false);
        };
        if self.stored_source(&d.id)?.is_some() {
            return Ok(false);
        }
        d.order = self.next_order()?;
        self.upsert_shared(&[d])?;
        Ok(true)
    }

    /// After an items push: set the source's count and sync time (status is the agent's).
    pub fn bump_source(&self, id: &str, item_count: usize, now: DateTime<Utc>) -> Result<()> {
        if let Some(mut d) = self.stored_source(id)? {
            d.item_count = u32::try_from(item_count).unwrap_or(u32::MAX);
            d.synced_at = Some(now);
            self.upsert_shared(&[d])?;
        }
        Ok(())
    }

    // -- evidence ------------------------------------------------------------

    /// Keys of every evidence item of one source.
    pub fn evidence_keys(&self, source_id: &str) -> Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT id FROM items WHERE kind = 'evidence' AND id >= ?1 AND id < ?2")
            .map_err(st)?;
        // Keys are `source_id:id`; `;` sorts right after `:`.
        let rows = stmt
            .query_map(
                params![format!("{source_id}:"), format!("{source_id};")],
                |r| r.get::<_, String>(0),
            )
            .map_err(st)?;
        rows.collect::<rusqlite::Result<_>>().map_err(st)
    }

    /// One evidence item.
    pub fn evidence(&self, source_id: &str, id: &str) -> Result<Option<EvidenceItem>> {
        self.conn
            .prepare_cached("SELECT json FROM items WHERE kind = 'evidence' AND id = ?1")
            .map_err(st)?
            .query_row([evidence_key(source_id, id)], decode)
            .optional()
            .map_err(st)?
            .transpose()
    }

    /// Newest evidence items of one source (no paging needed for Settings / lists yet).
    pub fn evidence_page(&self, source_id: &str, limit: usize) -> Result<Vec<EvidenceItem>> {
        self.query(
            "SELECT json FROM items WHERE kind = 'evidence' AND id >= ?1 AND id < ?2 ORDER BY ts DESC LIMIT ?3",
            params![
                format!("{source_id}:"),
                format!("{source_id};"),
                limit as i64
            ],
            limit.min(256),
        )
    }

    /// Write one source's evidence push in one transaction. `replace`: `items` are all of the
    /// source's items; otherwise upsert them and remove `deleted` (item ids, not keys).
    pub fn put_evidence(
        &mut self,
        source_id: &str,
        items: &[EvidenceItem],
        replace: bool,
        deleted: &[String],
    ) -> Result<EvidenceWrite> {
        let existing: HashSet<String> = self.evidence_keys(source_id)?.into_iter().collect();
        let batch: HashSet<String> = items.iter().map(EvidenceItem::key).collect();
        let mut out = EvidenceWrite::default();
        for k in items.iter().map(EvidenceItem::key) {
            if existing.contains(&k) {
                out.updated += 1;
            } else {
                out.new.push(k);
            }
        }
        out.removed = if replace {
            existing
                .iter()
                .filter(|k| !batch.contains(*k))
                .cloned()
                .collect()
        } else {
            deleted
                .iter()
                .map(|id| evidence_key(source_id, id))
                .filter(|k| existing.contains(k) && !batch.contains(k))
                .collect()
        };
        out.removed.sort();
        let tx = self.conn.transaction().map_err(st)?;
        {
            let mut del = tx
                .prepare_cached("DELETE FROM items WHERE kind = 'evidence' AND id = ?1")
                .map_err(st)?;
            for k in &out.removed {
                del.execute([k]).map_err(st)?;
            }
        }
        Self::write_rows(&tx, items)?;
        tx.commit().map_err(st)?;
        self.notify(super::Change::Items {
            collection: Collection::Evidence,
            count: items.len() + out.removed.len(),
        });
        out.total = existing.len() + out.new.len() - out.removed.len();
        Ok(out)
    }

    /// The evidence items these matters reference (for the snapshot), stored ones only.
    pub(crate) fn evidence_for_matters(
        &self,
        matters: &[daily_core::matters::Matter],
    ) -> Result<Vec<EvidenceItem>> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for s in matters.iter().flat_map(|m| &m.sources) {
            // Only new-style refs point at generic evidence; legacy refs resolve to the
            // mail/calendar/Arc/GitHub collections.
            let Some(sid) = s.source_id.as_deref() else {
                continue;
            };
            if !seen.insert((sid, s.reference.as_str())) {
                continue;
            }
            if let Some(e) = self.evidence(sid, &s.reference)? {
                out.push(e);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use daily_core::matters::{Matter, MatterSourceType, MatterState};
    use daily_core::sources::{DeclStatus, SourceIcon};
    use daily_core::{Permission, SourceState};

    fn status(kind: SourceKind, enabled: bool, n: u32, state: SourceState) -> SourceStatus {
        SourceStatus {
            enabled,
            item_count: n,
            state,
            last_sync: Some(Utc::now()),
            ..SourceStatus::off(kind)
        }
    }

    fn decl(id: &str, kind: &str) -> DeclaredSource {
        DeclaredSource {
            id: id.into(),
            label: id.to_uppercase(),
            kind: kind.into(),
            icon: SourceIcon::Dot,
            status: DeclStatus::Ok,
            item_count: 0,
            synced_at: None,
            error: None,
            url: None,
            origin: DeclOrigin::Agent,
            order: 0,
        }
    }

    /// A 0.5.x store as that version wrote it: local source statuses in the `sources` table
    /// (raw JSON, as 0.5.x serialized them; no registry rows) and a matter with legacy refs.
    fn store_0_5(path: &std::path::Path) {
        let c = rusqlite::Connection::open(path).unwrap();
        for m in crate::MIGRATIONS {
            c.execute_batch(m).unwrap();
        }
        c.pragma_update(None, "user_version", crate::MIGRATIONS.len() as i64)
            .unwrap();
        let rows = [
            (
                "mail",
                r#"{"kind":"mail","enabled":true,"state":{"state":"ok"},"last_sync":"2026-12-01T08:00:00Z","item_count":42}"#,
            ),
            (
                "calendar",
                r#"{"kind":"calendar","enabled":true,"state":{"state":"needs_permission","permission":"calendar"},"last_sync":null,"item_count":0}"#,
            ),
            (
                "github",
                r#"{"kind":"github","enabled":false,"state":{"state":"off"},"last_sync":null,"item_count":0}"#,
            ),
            (
                "ai",
                r#"{"kind":"ai","enabled":true,"state":{"state":"ok"},"last_sync":null,"item_count":3}"#,
            ),
            (
                "arc",
                r#"{"kind":"arc","enabled":true,"state":{"state":"ok"},"last_sync":"2026-12-01T08:00:00Z","item_count":5}"#,
            ),
        ];
        for (k, j) in rows {
            c.execute("INSERT INTO sources(kind, json) VALUES (?1, ?2)", [k, j])
                .unwrap();
        }
        let matter = r#"{"id":"m-1","title":"Example","status":"Waiting","state":"waiting","priority":1,
            "updated_at":"2026-12-01T08:00:00Z","sources":[
              {"type":"thread","ref":"t-1","label":"Thread"},
              {"type":"pr","ref":"example/repo#1","label":"PR 1","url":"https://example.invalid/pr/1"},
              {"type":"doc","ref":"d-1","label":"Doc"}]}"#;
        c.execute(
            "INSERT INTO items(kind, id, sort_key, json, ts, ts_end, hot) VALUES ('matter', 'm-1', 0, ?1, 0, 0, 0)",
            [matter],
        )
        .unwrap();
    }

    #[test]
    fn migrates_a_0_5_store_until_the_agent_declares() {
        let dir = std::env::temp_dir().join(format!("nod-registry-mig-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("daily.sqlite");
        store_0_5(&path);

        let mut store = Store::open(&path).unwrap();
        // Existing install: enabled built-in sources show up (AI is not an evidence source).
        let d = store.declared_sources().unwrap();
        let ids: Vec<&str> = d.iter().map(|x| x.id.as_str()).collect();
        assert_eq!(ids, ["mail", "calendar", "arc"]);
        assert!(d.iter().all(|x| x.origin == DeclOrigin::Legacy));
        assert_eq!(d[0].item_count, 42);
        assert_eq!(d[1].status, DeclStatus::Error);
        assert_eq!(d[2].kind, "projects");
        assert!(!store.agent_declared().unwrap());

        // Legacy matter refs resolve to source ids without a data migration.
        let snap = store.load_snapshot().unwrap();
        let refs: Vec<Option<&str>> = snap.matters[0]
            .sources
            .iter()
            .map(|s| s.source_id())
            .collect();
        assert_eq!(refs, [Some("mail"), Some("github"), None]);
        assert_eq!(snap.declared.len(), 3);

        // The agent declares: its list wins, legacy entries are no longer derived.
        let out = store
            .declare_sources(
                &[decl("mail", "mail"), decl("tracker", "issues")],
                true,
                &[],
            )
            .unwrap();
        assert_eq!(out.new, ["mail", "tracker"]);
        let ids: Vec<String> = store
            .declared_sources()
            .unwrap()
            .into_iter()
            .map(|x| x.id)
            .collect();
        assert_eq!(ids, ["mail", "tracker"]);
        assert!(store.agent_declared().unwrap());
        drop(store);
        // And it survives a reopen.
        let store = Store::open(&path).unwrap();
        assert_eq!(store.declared_sources().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn adapters_declare_on_first_use_and_absorb_status() {
        let store = Store::open_in_memory().unwrap();
        store
            .put_source_status(&status(SourceKind::Mail, true, 7, SourceState::Ok))
            .unwrap();
        let d = store.stored_sources().unwrap();
        assert_eq!(d.len(), 1);
        assert_eq!((d[0].origin, d[0].item_count), (DeclOrigin::Adapter, 7));
        // AI never becomes a source; GitHub is declared by its own owner, not here.
        store
            .put_source_status(&status(SourceKind::Ai, true, 1, SourceState::Ok))
            .unwrap();
        store
            .put_source_status(&status(SourceKind::Github, true, 1, SourceState::Ok))
            .unwrap();
        assert_eq!(store.stored_sources().unwrap().len(), 1);
        // A permission problem shows as an error with a readable message.
        store
            .put_source_status(&status(
                SourceKind::Mail,
                true,
                7,
                SourceState::PermissionNeeded {
                    permission: Permission::FullDiskAccess,
                    binary: String::new(),
                },
            ))
            .unwrap();
        let m = &store.stored_sources().unwrap()[0];
        assert_eq!(m.status, DeclStatus::Error);
        assert!(m.error.as_deref().unwrap().contains("Full Disk Access"));
        // Disabling removes an adapter entry.
        store
            .put_source_status(&status(SourceKind::Mail, false, 0, SourceState::Off))
            .unwrap();
        assert!(store.stored_sources().unwrap().is_empty());
        // ensure_declared adds GitHub once.
        assert!(store.ensure_declared(SourceKind::Github).unwrap());
        assert!(!store.ensure_declared(SourceKind::Github).unwrap());
    }

    #[test]
    fn agent_entries_survive_disable_and_take_local_health() {
        let mut store = Store::open_in_memory().unwrap();
        store
            .declare_sources(&[decl("calendar", "calendar")], true, &[])
            .unwrap();
        store
            .put_source_status(&status(SourceKind::Calendar, true, 9, SourceState::Ok))
            .unwrap();
        let c = &store.declared_sources().unwrap()[0];
        assert_eq!((c.origin, c.item_count), (DeclOrigin::Agent, 9));
        store
            .put_source_status(&status(SourceKind::Calendar, false, 0, SourceState::Off))
            .unwrap();
        assert_eq!(store.declared_sources().unwrap().len(), 1);
    }

    #[test]
    fn evidence_is_scoped_per_source_and_in_the_snapshot() {
        let mut store = Store::open_in_memory().unwrap();
        let item = |sid: &str, id: &str| EvidenceItem {
            source_id: sid.into(),
            id: id.into(),
            title: format!("Item {id}"),
            subtitle: None,
            url: None,
            timestamp: None,
            fields: Vec::new(),
            body: None,
        };
        store
            .put_evidence("a", &[item("a", "1"), item("a", "2")], false, &[])
            .unwrap();
        store
            .put_evidence("ab", &[item("ab", "1")], false, &[])
            .unwrap();
        assert_eq!(store.evidence_keys("a").unwrap(), ["a:1", "a:2"]);
        let w = store
            .put_evidence("a", &[item("a", "2")], false, &["1".into()])
            .unwrap();
        assert_eq!((w.removed.clone(), w.total), (vec!["a:1".to_owned()], 1));
        assert_eq!(store.evidence_keys("ab").unwrap(), ["ab:1"]);

        let m = Matter {
            suggested_actions: Vec::new(),
            rarity: Default::default(),
            id: "m".into(),
            title: "T".into(),
            status: "S".into(),
            state: MatterState::Active,
            priority: 1,
            phase: None,
            progress_permille: None,
            blocking: None,
            waiting_on: None,
            waiting_since: None,
            next_steps: Vec::new(),
            do_it: None,
            actions: Vec::new(),
            due: None,
            due_all_day: false,
            updated_at: Utc::now(),
            sources: vec![daily_core::matters::MatterSource {
                kind: MatterSourceType::Other,
                reference: "2".into(),
                label: "2".into(),
                url: None,
                source_id: Some("a".into()),
            }],
            tags: Vec::new(),
        };
        store.upsert(&[m]).unwrap();
        let snap = store.load_snapshot().unwrap();
        assert_eq!(snap.evidence.len(), 1);
        assert_eq!(
            snap.evidence_for(&snap.matters[0].sources[0])
                .unwrap()
                .title,
            "Item 2"
        );
    }
}
