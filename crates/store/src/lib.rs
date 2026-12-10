//! Local cache: SQLite in WAL mode under `~/Library/Application Support/Nod/`.
//!
//! The store is the UI's first source of truth: at startup the app calls
//! [`Store::load_snapshot`] (one read transaction, < 5 ms even with 5k mail
//! and 2k events, see the timed test) so the first frame shows cached data.
//! Background workers write fresh data here *before* emitting a `SyncEvent`,
//! so a crash never loses what the UI showed.
//!
//! Layout: one `items` table holds every collection as JSON documents keyed by
//! `(kind, id)`, plus typed columns for what queries need: `ts` (main time:
//! received / start / updated / created), `ts_end` (event end), `hot`
//! (needs attention: mail needing reply or flagged, review-requested PRs).
//! Domain changes need no SQL migration; query needs do (append to
//! [`MIGRATIONS`], never edit an old entry).
//!
//! The snapshot is *bounded* ([`Limits`]): newest mail plus every hot mail,
//! events around today, all PRs/issues. Full lists page through
//! [`Store::mail_page`] / [`Store::events_between`].
//!
//! Use one `Store` per thread (rusqlite connections are not `Sync`); WAL lets
//! readers and the writer run concurrently. Writers in the same process can
//! share a [`Changes`] hub so listeners learn what changed after each commit.

pub mod memory;
mod registry;

pub use registry::{Declared, EvidenceWrite, KEY_AGENT_DECLARED};

use chrono::{DateTime, Duration as Dur, Utc};
use daily_core::{
    ArcItem, Brief, CalendarEvent, Error, Insight, Issue, ItemRef, MailItem, PrRole, PullRequest,
    Result, Snapshot, SourceKind, SourceStatus, Window,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, params};
use serde::{Serialize, de::DeserializeOwned};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};

/// Current schema version (`PRAGMA user_version`).
pub const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

/// Apply pending `migrations` (step i sets `user_version` = i + 1) under one `BEGIN
/// IMMEDIATE`: the version is read inside the write lock, so two processes opening a new
/// database at once (the app and a `nod` command on a clean install) cannot both migrate.
/// Before v0.8.0 they could: the late one replayed step 1, set `user_version` back to 1 over
/// the finished schema, and every later open failed on step 2 ("duplicate column name"). Such a
/// database is repaired here: each old step ran in its own transaction, so a step whose objects
/// already exist was applied in full and only its version number was lost. (`memory.sqlite`
/// has its own equivalent in `memory.rs`.)
pub(crate) fn migrate_conn(conn: &mut Connection, migrations: &[&str]) -> Result<()> {
    conn.busy_timeout(std::time::Duration::from_secs(10))
        .map_err(st)?;
    let mut tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(st)?;
    let version: i64 = tx
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .map_err(st)?;
    let latest = migrations.len() as i64;
    if version > latest {
        return Err(Error::Storage(format!(
            "database schema v{version} is newer than this build (v{latest})"
        )));
    }
    for (i, sql) in migrations.iter().enumerate().skip(version.max(0) as usize) {
        let sp = tx.savepoint().map_err(st)?;
        match sp.execute_batch(sql) {
            Ok(()) => sp.commit().map_err(st)?,
            Err(e) if step_already_applied(&e) => drop(sp), // rolls back this step only
            Err(e) => return Err(st(e)),
        }
        tx.pragma_update(None, "user_version", (i + 1) as i64)
            .map_err(st)?;
    }
    tx.commit().map_err(st)?;
    conn.busy_timeout(std::time::Duration::from_secs(2))
        .map_err(st)?;
    Ok(())
}

/// Retry `open` while SQLite reports the database locked or busy (up to 10 s): SQLite can
/// answer the WAL switch of a new database with "locked" without waiting.
pub(crate) fn open_retrying<T>(mut open: impl FnMut() -> Result<T>) -> Result<T> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        match open() {
            Err(Error::Storage(m))
                if (m.contains("locked") || m.contains("busy"))
                    && std::time::Instant::now() < deadline =>
            {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            r => return r,
        }
    }
}

/// A migration step failed because what it creates is already there (see [`migrate_conn`]).
fn step_already_applied(e: &rusqlite::Error) -> bool {
    let m = e.to_string();
    m.contains("duplicate column name") || m.contains("already exists")
}

/// Schema migrations, applied in order inside one transaction each.
pub const MIGRATIONS: &[&str] = &[
    // v1: documents + kv + source status
    "CREATE TABLE IF NOT EXISTS kv (key TEXT PRIMARY KEY, value TEXT NOT NULL);
     CREATE TABLE IF NOT EXISTS items (
         kind TEXT NOT NULL,
         id TEXT NOT NULL,
         sort_key INTEGER NOT NULL,
         json TEXT NOT NULL,
         PRIMARY KEY (kind, id)
     ) WITHOUT ROWID;
     CREATE INDEX IF NOT EXISTS items_kind_sort ON items(kind, sort_key DESC);
     CREATE TABLE IF NOT EXISTS sources (kind TEXT PRIMARY KEY, json TEXT NOT NULL);",
    // v2: typed query columns + indexes for the bounded snapshot and paging
    "ALTER TABLE items ADD COLUMN ts INTEGER NOT NULL DEFAULT 0;
     ALTER TABLE items ADD COLUMN ts_end INTEGER NOT NULL DEFAULT 0;
     ALTER TABLE items ADD COLUMN hot INTEGER NOT NULL DEFAULT 0;
     UPDATE items SET ts = abs(sort_key), ts_end = abs(sort_key);
     DROP INDEX IF EXISTS items_kind_sort;
     CREATE INDEX items_kind_ts ON items(kind, ts);
     CREATE INDEX items_kind_end ON items(kind, ts_end);
     CREATE INDEX items_hot ON items(kind, ts) WHERE hot = 1;",
    // v3: requests to the user's agent (persistent outbox), coalesced read/unread marks
    // waiting for the batch window, and the agent's results.
    "CREATE TABLE outbox (
         request_id TEXT PRIMARY KEY,
         kind TEXT NOT NULL,
         body TEXT NOT NULL,
         created_at INTEGER NOT NULL,
         attempts INTEGER NOT NULL DEFAULT 0,
         next_attempt_at INTEGER NOT NULL,
         delivered_at INTEGER,
         last_error TEXT
     );
     CREATE INDEX outbox_due ON outbox(next_attempt_at) WHERE delivered_at IS NULL;
     CREATE TABLE mail_marks (
         mail_id TEXT PRIMARY KEY,
         read INTEGER NOT NULL,
         queued_at INTEGER NOT NULL
     ) WITHOUT ROWID;
     CREATE TABLE agent_results (
         request_id TEXT PRIMARY KEY,
         json TEXT NOT NULL,
         received_at INTEGER NOT NULL
     ) WITHOUT ROWID;",
    // v4: human titles and seen state for the activity tray; local next-step ticks on matters
    // (kept across pushes by matter id + step id).
    "ALTER TABLE outbox ADD COLUMN title TEXT NOT NULL DEFAULT '';
     ALTER TABLE outbox ADD COLUMN seen_at INTEGER;
     CREATE TABLE step_marks (
         matter_id TEXT NOT NULL,
         step_id TEXT NOT NULL,
         done INTEGER NOT NULL,
         queued_at INTEGER NOT NULL,
         PRIMARY KEY (matter_id, step_id)
     ) WITHOUT ROWID;
     CREATE TABLE matter_steps (
         matter_id TEXT NOT NULL,
         step_id TEXT NOT NULL,
         done INTEGER NOT NULL,
         at INTEGER NOT NULL,
         PRIMARY KEY (matter_id, step_id)
     ) WITHOUT ROWID;",
];

const KEY_SETUP: &str = "setup_complete";
const KEY_BRIEF: &str = "brief";

/// The smallest string greater than every string starting with `prefix` (for range scans).
fn prefix_end(prefix: &str) -> String {
    let mut chars: Vec<char> = prefix.chars().collect();
    while let Some(c) = chars.pop() {
        if let Some(n) = char::from_u32(c as u32 + 1) {
            chars.push(n);
            return chars.into_iter().collect();
        }
    }
    char::MAX.to_string()
}

fn st(e: rusqlite::Error) -> Error {
    Error::Storage(e.to_string())
}

/// Default database location.
pub fn default_path() -> PathBuf {
    data_dir().join("daily.sqlite")
}

/// `~/Library/Application Support/Nod` (overridable with `NOD_DATA_DIR`; `DAILY_DATA_DIR` is
/// still honoured). Before 0.5.0 this was `.../Daily`, now a symlink to it
/// ([`daily_core::migrate`]). The database file keeps its name (`daily.sqlite`, with its WAL).
pub fn data_dir() -> PathBuf {
    if let Some(dir) =
        std::env::var_os("NOD_DATA_DIR").or_else(|| std::env::var_os("DAILY_DATA_DIR"))
    {
        return PathBuf::from(dir);
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join("Library/Application Support/Nod")
}

// ---------------------------------------------------------------------------
// Collections and the per-type row mapping
// ---------------------------------------------------------------------------

/// Collections stored in the `items` table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Collection {
    Mail,
    Events,
    PullRequests,
    Issues,
    Insights,
    Arc,
    Matters,
    /// Declared sources (registry, see `registry.rs`).
    Sources,
    /// Generic evidence items, keyed `source_id:id`.
    Evidence,
}

impl Collection {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mail => "mail",
            Self::Events => "event",
            Self::PullRequests => "pr",
            Self::Issues => "issue",
            Self::Insights => "insight",
            Self::Arc => "arc",
            Self::Matters => "matter",
            Self::Sources => "source",
            Self::Evidence => "evidence",
        }
    }
}

/// How a domain type maps onto an `items` row.
pub trait Item: Serialize + DeserializeOwned {
    const COLLECTION: Collection;
    fn key(&self) -> Cow<'_, str>;
    /// Main timestamp (unix seconds).
    fn ts(&self) -> i64;
    fn ts_end(&self) -> i64 {
        self.ts()
    }
    /// Needs attention: always included in the snapshot.
    fn hot(&self) -> bool {
        false
    }
    /// Legacy v1 ordering column (kept filled for old readers).
    fn sort_key(&self) -> i64 {
        self.ts()
    }
}

impl Item for daily_core::matters::Matter {
    const COLLECTION: Collection = Collection::Matters;
    fn key(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.id)
    }
    fn ts(&self) -> i64 {
        self.updated_at.timestamp()
    }
}

impl Item for ArcItem {
    const COLLECTION: Collection = Collection::Arc;
    fn key(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.id)
    }
    fn ts(&self) -> i64 {
        self.due.or(self.updated_at).map_or(0, |t| t.timestamp())
    }
}

impl Item for MailItem {
    const COLLECTION: Collection = Collection::Mail;
    fn key(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.id)
    }
    fn ts(&self) -> i64 {
        self.received.timestamp()
    }
    fn hot(&self) -> bool {
        self.needs_reply || self.flagged
    }
}

impl Item for CalendarEvent {
    const COLLECTION: Collection = Collection::Events;
    fn key(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.id)
    }
    fn ts(&self) -> i64 {
        self.start.timestamp()
    }
    fn ts_end(&self) -> i64 {
        self.end.timestamp()
    }
    fn sort_key(&self) -> i64 {
        -self.start.timestamp()
    }
}

impl Item for PullRequest {
    const COLLECTION: Collection = Collection::PullRequests;
    fn key(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.id)
    }
    fn ts(&self) -> i64 {
        self.updated.timestamp()
    }
    fn hot(&self) -> bool {
        self.role == PrRole::ReviewRequested
    }
}

impl Item for Issue {
    const COLLECTION: Collection = Collection::Issues;
    fn key(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.id)
    }
    fn ts(&self) -> i64 {
        self.updated.timestamp()
    }
}

/// Insights are keyed by the JSON of the item they describe.
pub fn insight_key(item: &ItemRef) -> String {
    serde_json::to_string(item).unwrap_or_default()
}

impl Item for Insight {
    const COLLECTION: Collection = Collection::Insights;
    fn key(&self) -> Cow<'_, str> {
        Cow::Owned(insight_key(&self.item))
    }
    fn ts(&self) -> i64 {
        self.created.timestamp()
    }
}

// ---------------------------------------------------------------------------
// Change notifications
// ---------------------------------------------------------------------------

/// What changed, sent after the write committed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Change {
    /// A collection was written (`count` rows upserted/replaced, or deleted).
    Items {
        collection: Collection,
        count: usize,
    },
    Brief,
    Sources,
    Setup,
}

/// In-process fan-out of [`Change`]s. Clone it into every `Store` that should
/// report (`Store::with_changes`); listeners call [`Changes::subscribe`].
/// Dropped receivers are pruned on the next notification.
#[derive(Clone, Default)]
pub struct Changes(Arc<Mutex<Vec<Sender<Change>>>>);

impl Changes {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn subscribe(&self) -> Receiver<Change> {
        let (tx, rx) = channel();
        if let Ok(mut v) = self.0.lock() {
            v.push(tx);
        }
        rx
    }

    pub fn notify(&self, c: Change) {
        if let Ok(mut v) = self.0.lock() {
            v.retain(|tx| tx.send(c).is_ok());
        }
    }
}

// ---------------------------------------------------------------------------
// Snapshot bounds
// ---------------------------------------------------------------------------

/// How much the first frame loads. Everything else is paged on demand.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Newest mail, regardless of state.
    pub mail_recent: usize,
    /// Older hot mail (needs reply / flagged) on top of `mail_recent`.
    pub mail_hot: usize,
    /// Events overlapping `[now - events_back, now + events_ahead)`.
    pub events_back: Dur,
    pub events_ahead: Dur,
    pub events_max: usize,
    pub pull_requests_max: usize,
    pub issues_max: usize,
    pub insights_max: usize,
    pub arc_max: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            mail_recent: 200,
            mail_hot: 200,
            events_back: Dur::days(1),
            events_ahead: Dur::days(14),
            events_max: 500,
            pull_requests_max: 300,
            issues_max: 300,
            insights_max: 500,
            arc_max: 2000,
        }
    }
}

// ---------------------------------------------------------------------------
// Store
// ---------------------------------------------------------------------------

pub struct Store {
    conn: Connection,
    changes: Option<Changes>,
}

fn decode<T: DeserializeOwned>(r: &rusqlite::Row<'_>) -> rusqlite::Result<Result<T>> {
    // Borrow the text straight from SQLite: no per-row String allocation.
    let s = r.get_ref(0)?.as_str()?;
    Ok(serde_json::from_str(s).map_err(Error::from))
}

impl Store {
    /// Open (creating if needed) and migrate.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        // Several processes may open a new database at once (the app and a `nod` command).
        open_retrying(|| {
            let conn = Connection::open_with_flags(
                path,
                OpenFlags::SQLITE_OPEN_READ_WRITE
                    | OpenFlags::SQLITE_OPEN_CREATE
                    | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            .map_err(st)?;
            Self::init(conn, true)
        })
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory().map_err(st)?, false)
    }

    /// Report every committed write to `changes`.
    pub fn with_changes(mut self, changes: Changes) -> Self {
        self.changes = Some(changes);
        self
    }

    fn init(conn: Connection, wal: bool) -> Result<Self> {
        // First: switching a new database to WAL needs the lock another opener may hold.
        conn.busy_timeout(std::time::Duration::from_secs(10))
            .map_err(st)?;
        if wal {
            conn.pragma_update(None, "journal_mode", "WAL")
                .map_err(st)?;
        }
        conn.pragma_update(None, "synchronous", "NORMAL")
            .map_err(st)?;
        conn.pragma_update(None, "temp_store", "MEMORY")
            .map_err(st)?;
        conn.pragma_update(None, "cache_size", -8000) // ~8 MB page cache
            .map_err(st)?;
        conn.busy_timeout(std::time::Duration::from_secs(2))
            .map_err(st)?;
        conn.set_prepared_statement_cache_capacity(32);
        let mut store = Self {
            conn,
            changes: None,
        };
        store.migrate()?;
        store.drop_retired_matters()?;
        Ok(store)
    }

    /// Drop the hand-made matters Nod 0.10.0 kept (ids starting with
    /// [`daily_core::matters::RETIRED_ID_PREFIX`]) with their step ticks: matters are
    /// agent-driven only since 0.10.1. Idempotent; an open without such rows only reads (a
    /// primary-key range probe). Not a schema step, so a rollback to 0.10.0 still opens the file.
    fn drop_retired_matters(&mut self) -> Result<()> {
        let from = daily_core::matters::RETIRED_ID_PREFIX;
        let to = prefix_end(from);
        let kind = Collection::Matters.as_str();
        let any: bool = self
            .conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM items WHERE kind = ?1 AND id >= ?2 AND id < ?3)
                 OR EXISTS(SELECT 1 FROM matter_steps WHERE matter_id >= ?2 AND matter_id < ?3)
                 OR EXISTS(SELECT 1 FROM step_marks WHERE matter_id >= ?2 AND matter_id < ?3)",
                params![kind, from, to],
                |r| r.get(0),
            )
            .map_err(st)?;
        if !any {
            return Ok(());
        }
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(st)?;
        tx.execute(
            "DELETE FROM items WHERE kind = ?1 AND id >= ?2 AND id < ?3",
            params![kind, from, to],
        )
        .map_err(st)?;
        for table in ["matter_steps", "step_marks"] {
            tx.execute(
                &format!("DELETE FROM {table} WHERE matter_id >= ?1 AND matter_id < ?2"),
                params![from, to],
            )
            .map_err(st)?;
        }
        tx.commit().map_err(st)?;
        Ok(())
    }

    fn migrate(&mut self) -> Result<()> {
        migrate_conn(&mut self.conn, MIGRATIONS)
    }

    pub fn schema_version(&self) -> Result<i64> {
        self.conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(st)
    }

    fn notify(&self, c: Change) {
        if let Some(ch) = &self.changes {
            ch.notify(c);
        }
    }

    // -- key/value ---------------------------------------------------------

    pub fn get_kv(&self, key: &str) -> Result<Option<String>> {
        self.conn
            .prepare_cached("SELECT value FROM kv WHERE key = ?1")
            .map_err(st)?
            .query_row([key], |r| r.get(0))
            .optional()
            .map_err(st)
    }

    pub fn set_kv(&self, key: &str, value: &str) -> Result<()> {
        self.conn
            .prepare_cached(
                "INSERT INTO kv(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            )
            .map_err(st)?
            .execute(params![key, value])
            .map(|_| ())
            .map_err(st)
    }

    /// Set many keys in one transaction (agent-bridge bodies and item metadata).
    pub fn set_kv_many(&mut self, pairs: &[(String, String)]) -> Result<()> {
        let tx = self.conn.transaction().map_err(st)?;
        {
            let mut ins = tx
                .prepare_cached(
                    "INSERT INTO kv(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                )
                .map_err(st)?;
            for (k, v) in pairs {
                ins.execute(params![k, v]).map_err(st)?;
            }
        }
        tx.commit().map_err(st)
    }

    /// Every kv key starting with `prefix` (a range scan on the primary key; no LIKE, so ids
    /// with `%`, `_` or any other character are matched literally).
    pub fn kv_keys_with_prefix(&self, prefix: &str) -> Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT key FROM kv WHERE key >= ?1 AND key < ?2")
            .map_err(st)?;
        let rows = stmt
            .query_map(params![prefix, prefix_end(prefix)], |r| {
                r.get::<_, String>(0)
            })
            .map_err(st)?;
        rows.collect::<rusqlite::Result<_>>().map_err(st)
    }

    /// Delete every kv key starting with `prefix`; returns how many there were.
    pub fn delete_kv_prefix(&mut self, prefix: &str) -> Result<usize> {
        self.conn
            .prepare_cached("DELETE FROM kv WHERE key >= ?1 AND key < ?2")
            .map_err(st)?
            .execute(params![prefix, prefix_end(prefix)])
            .map_err(st)
    }

    /// Delete keys in one transaction; returns how many existed.
    pub fn delete_kv_many(&mut self, keys: &[String]) -> Result<usize> {
        let tx = self.conn.transaction().map_err(st)?;
        let mut n = 0;
        {
            let mut del = tx
                .prepare_cached("DELETE FROM kv WHERE key = ?1")
                .map_err(st)?;
            for k in keys {
                n += del.execute([k]).map_err(st)?;
            }
        }
        tx.commit().map_err(st)?;
        Ok(n)
    }

    /// Ids of every row in a collection.
    pub fn ids(&self, c: Collection) -> Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT id FROM items WHERE kind = ?1")
            .map_err(st)?;
        let rows = stmt
            .query_map([c.as_str()], |r| r.get::<_, String>(0))
            .map_err(st)?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(st)
    }

    pub fn setup_complete(&self) -> Result<bool> {
        Ok(self.get_kv(KEY_SETUP)?.as_deref() == Some("1"))
    }

    pub fn set_setup_complete(&self, done: bool) -> Result<()> {
        self.set_kv(KEY_SETUP, if done { "1" } else { "0" })?;
        self.notify(Change::Setup);
        Ok(())
    }

    // -- batched writes ------------------------------------------------------

    fn write_rows<T: Item>(tx: &Transaction<'_>, items: &[T]) -> Result<()> {
        let mut ins = tx
            .prepare_cached(
                "INSERT INTO items(kind, id, sort_key, json, ts, ts_end, hot) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(kind, id) DO UPDATE SET sort_key = excluded.sort_key, json = excluded.json,
                     ts = excluded.ts, ts_end = excluded.ts_end, hot = excluded.hot",
            )
            .map_err(st)?;
        let kind = T::COLLECTION.as_str();
        let mut buf = Vec::with_capacity(512);
        for it in items {
            buf.clear();
            serde_json::to_writer(&mut buf, it)?;
            // serde_json only emits UTF-8.
            let json = std::str::from_utf8(&buf).map_err(|e| Error::Parse(e.to_string()))?;
            ins.execute(params![
                kind,
                it.key(),
                it.sort_key(),
                json,
                it.ts(),
                it.ts_end(),
                it.hot()
            ])
            .map_err(st)?;
        }
        Ok(())
    }

    /// Insert or update a batch in one transaction (incremental sync).
    /// [`Store::upsert`] for callers holding a shared reference (a few rows; one transaction).
    pub fn upsert_shared<T: Item>(&self, items: &[T]) -> Result<()> {
        let tx = rusqlite::Transaction::new_unchecked(
            &self.conn,
            rusqlite::TransactionBehavior::Immediate,
        )
        .map_err(st)?;
        Self::write_rows(&tx, items)?;
        tx.commit().map_err(st)?;
        self.notify(Change::Items {
            collection: T::COLLECTION,
            count: items.len(),
        });
        Ok(())
    }

    pub fn upsert<T: Item>(&mut self, items: &[T]) -> Result<()> {
        let tx = self.conn.transaction().map_err(st)?;
        Self::write_rows(&tx, items)?;
        tx.commit().map_err(st)?;
        self.notify(Change::Items {
            collection: T::COLLECTION,
            count: items.len(),
        });
        Ok(())
    }

    /// Replace a whole collection atomically (a full sync result).
    pub fn replace<T: Item>(&mut self, items: &[T]) -> Result<()> {
        let tx = self.conn.transaction().map_err(st)?;
        tx.prepare_cached("DELETE FROM items WHERE kind = ?1")
            .map_err(st)?
            .execute([T::COLLECTION.as_str()])
            .map_err(st)?;
        Self::write_rows(&tx, items)?;
        tx.commit().map_err(st)?;
        self.notify(Change::Items {
            collection: T::COLLECTION,
            count: items.len(),
        });
        Ok(())
    }

    /// Delete rows by id in one transaction.
    pub fn delete(&mut self, c: Collection, ids: &[&str]) -> Result<usize> {
        let tx = self.conn.transaction().map_err(st)?;
        let mut n = 0;
        {
            let mut del = tx
                .prepare_cached("DELETE FROM items WHERE kind = ?1 AND id = ?2")
                .map_err(st)?;
            for id in ids {
                n += del.execute(params![c.as_str(), id]).map_err(st)?;
            }
        }
        tx.commit().map_err(st)?;
        self.notify(Change::Items {
            collection: c,
            count: n,
        });
        Ok(n)
    }

    /// The stored items of one type with these ids (missing ids are skipped).
    pub fn get_many<T: Item>(&self, ids: &[&str]) -> Result<Vec<T>> {
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            out.extend(self.query::<T>(
                "SELECT json FROM items WHERE kind = ?1 AND id = ?2",
                params![T::COLLECTION.as_str(), id],
                1,
            )?);
        }
        Ok(out)
    }

    pub fn count(&self, c: Collection) -> Result<usize> {
        self.conn
            .prepare_cached("SELECT count(*) FROM items WHERE kind = ?1")
            .map_err(st)?
            .query_row([c.as_str()], |r| r.get::<_, i64>(0))
            .map(|n| n as usize)
            .map_err(st)
    }

    // Stable names used by the app and source branches (full-sync semantics,
    // except insights which accumulate).

    pub fn put_mail(&mut self, v: &[MailItem]) -> Result<()> {
        self.replace(v)
    }

    pub fn put_events(&mut self, v: &[CalendarEvent]) -> Result<()> {
        self.replace(v)
    }

    pub fn put_pull_requests(&mut self, v: &[PullRequest]) -> Result<()> {
        self.replace(v)
    }

    pub fn put_issues(&mut self, v: &[Issue]) -> Result<()> {
        self.replace(v)
    }

    pub fn put_insights(&mut self, v: &[Insight]) -> Result<()> {
        self.upsert(v)
    }

    pub fn insight(&self, item: &ItemRef) -> Result<Option<Insight>> {
        self.conn
            .prepare_cached("SELECT json FROM items WHERE kind = 'insight' AND id = ?1")
            .map_err(st)?
            .query_row([insight_key(item)], decode)
            .optional()
            .map_err(st)?
            .transpose()
    }

    pub fn put_brief(&self, b: &Brief) -> Result<()> {
        self.set_kv(KEY_BRIEF, &serde_json::to_string(b)?)?;
        self.notify(Change::Brief);
        Ok(())
    }

    pub fn brief(&self) -> Result<Option<Brief>> {
        self.get_kv(KEY_BRIEF)?
            .map(|j| serde_json::from_str(&j).map_err(Error::from))
            .transpose()
    }

    // -- sources -----------------------------------------------------------

    pub fn put_source_status(&self, s: &SourceStatus) -> Result<()> {
        self.conn
            .prepare_cached(
                "INSERT INTO sources(kind, json) VALUES (?1, ?2) ON CONFLICT(kind) DO UPDATE SET json = excluded.json",
            )
            .map_err(st)?
            .execute(params![s.kind.as_str(), serde_json::to_string(s)?])
            .map_err(st)?;
        self.sync_registry(s)?;
        self.notify(Change::Sources);
        Ok(())
    }

    /// Status for every known source (missing ones are `Off`).
    pub fn source_statuses(&self) -> Result<Vec<SourceStatus>> {
        let mut out: Vec<SourceStatus> = SourceKind::ALL
            .iter()
            .map(|k| SourceStatus::off(*k))
            .collect();
        let mut stmt = self
            .conn
            .prepare_cached("SELECT json FROM sources")
            .map_err(st)?;
        let rows = stmt.query_map([], decode::<SourceStatus>).map_err(st)?;
        for s in rows {
            let s = s.map_err(st)??;
            if let Some(slot) = out.iter_mut().find(|x| x.kind == s.kind) {
                *slot = s;
            }
        }
        Ok(out)
    }

    // -- reads ---------------------------------------------------------------

    fn query<T: DeserializeOwned>(
        &self,
        sql: &str,
        p: impl rusqlite::Params,
        cap: usize,
    ) -> Result<Vec<T>> {
        let mut stmt = self.conn.prepare_cached(sql).map_err(st)?;
        let mut out = Vec::with_capacity(cap.min(1024));
        for r in stmt.query_map(p, decode::<T>).map_err(st)? {
            out.push(r.map_err(st)??);
        }
        Ok(out)
    }

    /// Mail newest first, strictly older than `before` (None = from newest).
    pub fn mail_page(&self, before: Option<DateTime<Utc>>, limit: usize) -> Result<Vec<MailItem>> {
        self.query(
            "SELECT json FROM items WHERE kind = 'mail' AND ts < ?1 ORDER BY ts DESC LIMIT ?2",
            params![before.map_or(i64::MAX, |t| t.timestamp()), limit as i64],
            limit,
        )
    }

    /// Events overlapping `w`, ascending by start.
    pub fn events_between(&self, w: Window, limit: usize) -> Result<Vec<CalendarEvent>> {
        self.query(
            "SELECT json FROM items WHERE kind = 'event' AND ts_end > ?1 AND ts < ?2 ORDER BY ts ASC LIMIT ?3",
            params![w.from.timestamp(), w.to.timestamp(), limit as i64],
            limit,
        )
    }

    fn snapshot_mail(&self, l: &Limits) -> Result<Vec<MailItem>> {
        let mut stmt = self
            .conn
            .prepare_cached(
                "SELECT json, id, ts FROM items WHERE kind = 'mail' ORDER BY ts DESC LIMIT ?1",
            )
            .map_err(st)?;
        let mut out: Vec<MailItem> = Vec::with_capacity(l.mail_recent + 16);
        let mut seen: HashSet<String> = HashSet::with_capacity(l.mail_recent);
        let mut cutoff = i64::MAX;
        let mut rows = stmt.query([l.mail_recent as i64]).map_err(st)?;
        while let Some(r) = rows.next().map_err(st)? {
            out.push(decode(r).map_err(st)??);
            seen.insert(r.get(1).map_err(st)?);
            cutoff = r.get(2).map_err(st)?;
        }
        if out.len() < l.mail_recent {
            return Ok(out); // everything is already loaded
        }
        let mut hot = self
            .conn
            .prepare_cached(
                "SELECT json, id FROM items WHERE kind = 'mail' AND hot = 1 AND ts <= ?1 ORDER BY ts DESC LIMIT ?2",
            )
            .map_err(st)?;
        let mut rows = hot
            .query(params![cutoff, (l.mail_hot + seen.len()) as i64])
            .map_err(st)?;
        let mut added = 0;
        while let Some(r) = rows.next().map_err(st)? {
            let id = r
                .get_ref(1)
                .map_err(st)?
                .as_str()
                .map_err(|e| Error::Storage(e.to_string()))?;
            if seen.contains(id) {
                continue;
            }
            out.push(decode(r).map_err(st)??);
            added += 1;
            if added == l.mail_hot {
                break;
            }
        }
        Ok(out)
    }

    /// Everything the first frame needs, in one read transaction.
    pub fn load_snapshot(&self) -> Result<Snapshot> {
        self.load_snapshot_at(Utc::now(), &Limits::default())
    }

    /// [`Store::load_snapshot`] with an explicit clock and bounds.
    pub fn load_snapshot_at(&self, now: DateTime<Utc>, l: &Limits) -> Result<Snapshot> {
        self.conn.execute_batch("BEGIN DEFERRED").map_err(st)?;
        let result = (|| -> Result<Snapshot> {
            Ok(Snapshot {
                setup_complete: self.setup_complete()?,
                mail: self.snapshot_mail(l)?,
                events: self.events_between(
                    Window {
                        from: now - l.events_back,
                        to: now + l.events_ahead,
                    },
                    l.events_max,
                )?,
                pull_requests: self.query(
                    "SELECT json FROM items WHERE kind = 'pr' ORDER BY ts DESC LIMIT ?1",
                    [l.pull_requests_max as i64],
                    64,
                )?,
                issues: self.query(
                    "SELECT json FROM items WHERE kind = 'issue' ORDER BY ts DESC LIMIT ?1",
                    [l.issues_max as i64],
                    64,
                )?,
                insights: self.query(
                    "SELECT json FROM items WHERE kind = 'insight' ORDER BY ts DESC LIMIT ?1",
                    [l.insights_max as i64],
                    64,
                )?,
                brief: self.brief()?,
                sources: self.source_statuses()?,
                declared: self.declared_sources()?,
                evidence: Vec::new(),
                matters: self.matters()?,
                arc: {
                    let mut v: Vec<ArcItem> = self.query(
                        "SELECT json FROM items WHERE kind = 'arc' ORDER BY ts LIMIT ?1",
                        [l.arc_max as i64],
                        64,
                    )?;
                    daily_core::sort_arc(&mut v);
                    v
                },
            })
        })();
        self.conn.execute_batch("COMMIT").map_err(st)?;
        let mut snap = result?;
        snap.evidence = self.evidence_for_matters(&snap.matters)?;
        Ok(snap)
    }

    /// Persist a full snapshot (used for fixtures / demo seeding).
    pub fn save_snapshot(&mut self, s: &Snapshot) -> Result<()> {
        self.set_setup_complete(s.setup_complete)?;
        self.put_mail(&s.mail)?;
        self.put_events(&s.events)?;
        self.put_pull_requests(&s.pull_requests)?;
        self.put_issues(&s.issues)?;
        self.put_insights(&s.insights)?;
        if let Some(b) = &s.brief {
            self.put_brief(b)?;
        }
        for src in &s.sources {
            self.put_source_status(src)?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// The user's agent: outbox, coalesced marks, results (owner: dd-link)
// ---------------------------------------------------------------------------

/// One request to the user's agent, as stored. `body` is the exact JSON that is signed and sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxEntry {
    pub request_id: String,
    pub kind: String,
    pub body: String,
    /// Unix seconds.
    pub created_at: i64,
    pub attempts: u32,
    pub next_attempt_at: i64,
    pub delivered_at: Option<i64>,
    pub last_error: Option<String>,
    /// Human title for the activity tray ("Drafting reply to ...").
    pub title: String,
    /// When the user saw it finished (activity tray), unix seconds.
    pub seen_at: Option<i64>,
}

/// Outbox size by state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OutboxCounts {
    /// Not delivered yet (new or retrying).
    pub pending: usize,
    /// Of those, attempted at least once and failed.
    pub retrying: usize,
    pub delivered: usize,
    /// Read/unread marks waiting for the batch window.
    pub marks: usize,
    pub last_delivery: Option<i64>,
}

fn outbox_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<OutboxEntry> {
    Ok(OutboxEntry {
        request_id: r.get(0)?,
        kind: r.get(1)?,
        body: r.get(2)?,
        created_at: r.get(3)?,
        attempts: r.get::<_, i64>(4)? as u32,
        next_attempt_at: r.get(5)?,
        delivered_at: r.get(6)?,
        last_error: r.get(7)?,
        title: r.get(8)?,
        seen_at: r.get(9)?,
    })
}

const OUTBOX_COLS: &str = "request_id, kind, body, created_at, attempts, next_attempt_at, \
     delivered_at, last_error, title, seen_at";

impl Store {
    /// Queue a request (idempotent by `request_id`).
    pub fn outbox_push(&self, e: &OutboxEntry) -> Result<()> {
        self.conn
            .execute(
                "INSERT OR IGNORE INTO outbox(request_id, kind, body, created_at, attempts,
                     next_attempt_at, delivered_at, last_error, title, seen_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                params![
                    e.request_id,
                    e.kind,
                    e.body,
                    e.created_at,
                    e.attempts as i64,
                    e.next_attempt_at,
                    e.delivered_at,
                    e.last_error,
                    e.title,
                    e.seen_at
                ],
            )
            .map_err(st)?;
        Ok(())
    }

    /// Undelivered requests whose next attempt is due at `now` (unix seconds), oldest first.
    pub fn outbox_due(&self, now: i64, limit: usize) -> Result<Vec<OutboxEntry>> {
        let mut q = self
            .conn
            .prepare_cached(&format!(
                "SELECT {OUTBOX_COLS} FROM outbox
                 WHERE delivered_at IS NULL AND next_attempt_at <= ?1
                 ORDER BY next_attempt_at, created_at LIMIT ?2"
            ))
            .map_err(st)?;
        let rows = q
            .query_map(params![now, limit as i64], outbox_row)
            .map_err(st)?;
        rows.collect::<rusqlite::Result<_>>().map_err(st)
    }

    /// The earliest next attempt among undelivered requests.
    pub fn outbox_next_due(&self) -> Result<Option<i64>> {
        self.conn
            .query_row(
                "SELECT min(next_attempt_at) FROM outbox WHERE delivered_at IS NULL",
                [],
                |r| r.get(0),
            )
            .map_err(st)
    }

    pub fn outbox_get(&self, request_id: &str) -> Result<Option<OutboxEntry>> {
        self.conn
            .query_row(
                &format!("SELECT {OUTBOX_COLS} FROM outbox WHERE request_id = ?1"),
                [request_id],
                outbox_row,
            )
            .optional()
            .map_err(st)
    }

    pub fn outbox_delivered(&self, request_id: &str, at: i64) -> Result<()> {
        self.conn
            .execute(
                "UPDATE outbox SET delivered_at = ?2, attempts = attempts + 1, last_error = NULL
                 WHERE request_id = ?1",
                params![request_id, at],
            )
            .map_err(st)?;
        Ok(())
    }

    /// Record a failed attempt and when to try again.
    pub fn outbox_failed(
        &self,
        request_id: &str,
        next_attempt_at: i64,
        error: &str,
    ) -> Result<u32> {
        self.conn
            .query_row(
                "UPDATE outbox SET attempts = attempts + 1, next_attempt_at = ?2, last_error = ?3
                 WHERE request_id = ?1 RETURNING attempts",
                params![request_id, next_attempt_at, error],
                |r| r.get::<_, i64>(0),
            )
            .optional()
            .map(|a| a.unwrap_or(0) as u32)
            .map_err(st)
    }

    /// Make every undelivered request due now (an agent was just configured, or "retry").
    pub fn outbox_retry_all(&self, now: i64) -> Result<usize> {
        self.conn
            .execute(
                "UPDATE outbox SET next_attempt_at = ?1 WHERE delivered_at IS NULL",
                [now],
            )
            .map_err(st)
    }

    /// Drop delivered requests older than `before` (unix seconds).
    pub fn outbox_prune(&self, before: i64) -> Result<usize> {
        self.conn
            .execute(
                "DELETE FROM outbox WHERE delivered_at IS NOT NULL AND delivered_at < ?1",
                [before],
            )
            .map_err(st)
    }

    pub fn outbox_counts(&self) -> Result<OutboxCounts> {
        let (pending, retrying, delivered, last): (i64, i64, i64, Option<i64>) = self
            .conn
            .query_row(
                "SELECT
                     coalesce(sum(delivered_at IS NULL), 0),
                     coalesce(sum(delivered_at IS NULL AND attempts > 0), 0),
                     coalesce(sum(delivered_at IS NOT NULL), 0),
                     max(delivered_at)
                 FROM outbox",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .map_err(st)?;
        let marks: i64 = self
            .conn
            .query_row("SELECT count(*) FROM mail_marks", [], |r| r.get(0))
            .map_err(st)?;
        Ok(OutboxCounts {
            pending: pending as usize,
            retrying: retrying as usize,
            delivered: delivered as usize,
            marks: marks as usize,
            last_delivery: last,
        })
    }

    /// Queue a read (`true`) or unread mark; a later mark for the same mail replaces it.
    pub fn queue_mark(&self, mail_id: &str, read: bool, at: i64) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO mail_marks(mail_id, read, queued_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(mail_id) DO UPDATE SET read = excluded.read",
                params![mail_id, read, at],
            )
            .map_err(st)?;
        Ok(())
    }

    /// The oldest queued mark's time, if any (unix seconds).
    pub fn marks_since(&self) -> Result<Option<i64>> {
        self.conn
            .query_row("SELECT min(queued_at) FROM mail_marks", [], |r| r.get(0))
            .map_err(st)
    }

    /// Take every queued mark, `(mail_id, read)` sorted by id, and turn them into outbox entries
    /// built by `to_entries` in the same transaction (a crash loses nothing).
    pub fn take_marks(
        &mut self,
        to_entries: impl FnOnce(&[(String, bool)]) -> Result<Vec<OutboxEntry>>,
    ) -> Result<Vec<OutboxEntry>> {
        let tx = self.conn.transaction().map_err(st)?;
        let marks: Vec<(String, bool)> = {
            let mut q = tx
                .prepare("SELECT mail_id, read FROM mail_marks ORDER BY mail_id")
                .map_err(st)?;
            let rows = q
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(st)?;
            rows.collect::<rusqlite::Result<_>>().map_err(st)?
        };
        if marks.is_empty() {
            return Ok(Vec::new());
        }
        let entries = to_entries(&marks)?;
        tx.execute("DELETE FROM mail_marks", []).map_err(st)?;
        for e in &entries {
            tx.execute(
                "INSERT OR IGNORE INTO outbox(request_id, kind, body, created_at, attempts,
                     next_attempt_at, delivered_at, last_error, title)
                 VALUES (?1, ?2, ?3, ?4, 0, ?5, NULL, NULL, ?6)",
                params![
                    e.request_id,
                    e.kind,
                    e.body,
                    e.created_at,
                    e.next_attempt_at,
                    e.title
                ],
            )
            .map_err(st)?;
        }
        tx.commit().map_err(st)?;
        Ok(entries)
    }

    /// Requests created at or after `since`, plus any still undelivered; newest first.
    pub fn outbox_recent(&self, since: i64, limit: usize) -> Result<Vec<OutboxEntry>> {
        let mut q = self
            .conn
            .prepare_cached(&format!(
                "SELECT {OUTBOX_COLS} FROM outbox
                 WHERE created_at >= ?1 OR delivered_at IS NULL
                 ORDER BY created_at DESC, request_id LIMIT ?2"
            ))
            .map_err(st)?;
        let rows = q
            .query_map(params![since, limit as i64], outbox_row)
            .map_err(st)?;
        rows.collect::<rusqlite::Result<_>>().map_err(st)
    }

    /// Mark requests as seen in the activity tray (`None` = all). Returns how many changed.
    pub fn outbox_mark_seen(&self, ids: Option<&[String]>, at: i64) -> Result<usize> {
        match ids {
            None => self
                .conn
                .execute(
                    "UPDATE outbox SET seen_at = ?1 WHERE seen_at IS NULL OR seen_at < ?1",
                    [at],
                )
                .map_err(st),
            Some(ids) => {
                let mut n = 0;
                for id in ids {
                    n += self
                        .conn
                        .execute(
                            "UPDATE outbox SET seen_at = ?2
                             WHERE request_id = ?1 AND (seen_at IS NULL OR seen_at < ?2)",
                            params![id, at],
                        )
                        .map_err(st)?;
                }
                Ok(n)
            }
        }
    }

    /// Clear the seen mark (the request needs the user again, e.g. a new proposal).
    pub fn outbox_mark_unseen(&self, request_id: &str) -> Result<()> {
        self.conn
            .execute(
                "UPDATE outbox SET seen_at = NULL WHERE request_id = ?1",
                [request_id],
            )
            .map_err(st)?;
        Ok(())
    }

    /// Tick (`done`) or untick a matter's step: recorded locally at once and queued for the
    /// agent (coalesced per step, last wins).
    pub fn tick_step(&self, matter_id: &str, step_id: &str, done: bool, at: i64) -> Result<()> {
        self.set_step_done(matter_id, step_id, done, at)?;
        self.conn
            .execute(
                "INSERT INTO step_marks(matter_id, step_id, done, queued_at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(matter_id, step_id) DO UPDATE SET done = excluded.done",
                params![matter_id, step_id, done, at],
            )
            .map_err(st)?;
        Ok(())
    }

    /// The oldest queued step tick's time, if any (unix seconds).
    pub fn step_marks_since(&self) -> Result<Option<i64>> {
        self.conn
            .query_row("SELECT min(queued_at) FROM step_marks", [], |r| r.get(0))
            .map_err(st)
    }

    /// Take every queued step tick, `(matter_id, step_id, done)`, and turn them into outbox
    /// entries built by `to_entries` in the same transaction.
    pub fn take_step_marks(
        &mut self,
        to_entries: impl FnOnce(&[(String, String, bool)]) -> Result<Vec<OutboxEntry>>,
    ) -> Result<Vec<OutboxEntry>> {
        let tx = self.conn.transaction().map_err(st)?;
        let marks: Vec<(String, String, bool)> = {
            let mut q = tx
                .prepare(
                    "SELECT matter_id, step_id, done FROM step_marks ORDER BY matter_id, step_id",
                )
                .map_err(st)?;
            let rows = q
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .map_err(st)?;
            rows.collect::<rusqlite::Result<_>>().map_err(st)?
        };
        if marks.is_empty() {
            return Ok(Vec::new());
        }
        let entries = to_entries(&marks)?;
        tx.execute("DELETE FROM step_marks", []).map_err(st)?;
        for e in &entries {
            tx.execute(
                "INSERT OR IGNORE INTO outbox(request_id, kind, body, created_at, attempts,
                     next_attempt_at, delivered_at, last_error, title)
                 VALUES (?1, ?2, ?3, ?4, 0, ?5, NULL, NULL, ?6)",
                params![
                    e.request_id,
                    e.kind,
                    e.body,
                    e.created_at,
                    e.next_attempt_at,
                    e.title
                ],
            )
            .map_err(st)?;
        }
        tx.commit().map_err(st)?;
        Ok(entries)
    }

    /// Every stored matter with the local step ticks applied, in agent order.
    pub fn matters(&self) -> Result<Vec<daily_core::matters::Matter>> {
        let mut v: Vec<daily_core::matters::Matter> = self.query(
            "SELECT json FROM items WHERE kind = 'matter' LIMIT 2000",
            [],
            64,
        )?;
        self.apply_step_ticks(&mut v)?;
        daily_core::matters::sort_matters(&mut v);
        Ok(v)
    }

    /// Record a local tick on a matter's next step (kept across pushes).
    pub fn set_step_done(&self, matter_id: &str, step_id: &str, done: bool, at: i64) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO matter_steps(matter_id, step_id, done, at) VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(matter_id, step_id) DO UPDATE SET done = excluded.done, at = excluded.at",
                params![matter_id, step_id, done, at],
            )
            .map_err(st)?;
        Ok(())
    }

    /// Overwrite each step's `done` with the user's local tick, if there is one.
    pub fn apply_step_ticks(&self, v: &mut [daily_core::matters::Matter]) -> Result<()> {
        let mut q = self
            .conn
            .prepare_cached("SELECT matter_id, step_id, done FROM matter_steps")
            .map_err(st)?;
        let ticks: HashMap<(String, String), bool> = q
            .query_map([], |r| Ok(((r.get(0)?, r.get(1)?), r.get(2)?)))
            .map_err(st)?
            .collect::<rusqlite::Result<_>>()
            .map_err(st)?;
        if ticks.is_empty() {
            return Ok(());
        }
        for m in v {
            for s in &mut m.next_steps {
                if let Some(d) = ticks.get(&(m.id.clone(), s.id.clone())) {
                    s.done = *d;
                }
            }
        }
        Ok(())
    }

    /// Drop local ticks of matters that no longer exist.
    pub fn prune_step_ticks(&self) -> Result<usize> {
        self.conn
            .execute(
                "DELETE FROM matter_steps WHERE matter_id NOT IN
                     (SELECT id FROM items WHERE kind = 'matter')",
                [],
            )
            .map_err(st)
    }

    pub fn put_agent_result(&self, request_id: &str, json: &str, at: i64) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO agent_results(request_id, json, received_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(request_id) DO UPDATE SET json = excluded.json,
                     received_at = excluded.received_at",
                params![request_id, json, at],
            )
            .map_err(st)?;
        Ok(())
    }

    /// The newest known message of a mail thread (any mailbox), if any.
    pub fn latest_in_thread(&self, thread_id: &str) -> Result<Option<MailItem>> {
        let mut v: Vec<MailItem> = self.query(
            "SELECT json FROM items WHERE kind = 'mail' AND json_extract(json, '$.thread_id') = ?1
             ORDER BY ts DESC LIMIT 1",
            [thread_id],
            1,
        )?;
        Ok(v.pop())
    }

    /// Stored agent results received at or after `since` (unix seconds), as JSON.
    pub fn agent_results_since(&self, since: i64) -> Result<Vec<String>> {
        let mut q = self
            .conn
            .prepare_cached(
                "SELECT json FROM agent_results WHERE received_at >= ?1
                 ORDER BY received_at DESC LIMIT 500",
            )
            .map_err(st)?;
        let rows = q.query_map([since], |r| r.get(0)).map_err(st)?;
        rows.collect::<rusqlite::Result<_>>().map_err(st)
    }

    pub fn agent_result(&self, request_id: &str) -> Result<Option<String>> {
        self.conn
            .query_row(
                "SELECT json FROM agent_results WHERE request_id = ?1",
                [request_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(st)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use daily_core::{Attendance, Priority, SourceState, fixtures};
    use std::time::Instant;

    fn fx_snapshot(s: &Store) -> Snapshot {
        s.load_snapshot_at(fixtures::now(), &Limits::default())
            .unwrap()
    }

    #[test]
    fn empty_store_is_first_run() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.schema_version().unwrap(), SCHEMA_VERSION);
        let snap = s.load_snapshot().unwrap();
        assert!(!snap.setup_complete);
        assert!(snap.mail.is_empty());
        assert_eq!(snap.sources.len(), SourceKind::ALL.len());
        assert!(snap.sources.iter().all(|x| x.state == SourceState::Off));
    }

    #[test]
    fn snapshot_roundtrip() {
        let mut s = Store::open_in_memory().unwrap();
        let fx = fixtures::snapshot();
        s.save_snapshot(&fx).unwrap();
        let back = fx_snapshot(&s);
        assert!(back.setup_complete);
        assert_eq!(back.mail.len(), fx.mail.len());
        assert!(back.mail.windows(2).all(|w| w[0].received >= w[1].received));
        assert_eq!(back.events.len(), fx.events.len());
        assert!(back.events.windows(2).all(|w| w[0].start <= w[1].start));
        assert_eq!(back.pull_requests.len(), fx.pull_requests.len());
        assert_eq!(back.issues, fx.issues);
        assert_eq!(back.brief, fx.brief);
        assert_eq!(back.insights.len(), fx.insights.len());
        assert!(s.insight(&fx.insights[0].item).unwrap().is_some());
    }

    #[test]
    fn replace_is_a_full_sync_and_upsert_is_incremental() {
        let mut s = Store::open_in_memory().unwrap();
        let mail = fixtures::mail();
        s.put_mail(&mail).unwrap();
        s.put_mail(&mail[..1]).unwrap();
        assert_eq!(s.count(Collection::Mail).unwrap(), 1);

        let mut changed = mail[0].clone();
        changed.subject = "Changed".into();
        s.upsert(&[changed, mail[1].clone()]).unwrap();
        assert_eq!(s.count(Collection::Mail).unwrap(), 2);
        let page = s.mail_page(None, 10).unwrap();
        assert!(page.iter().any(|m| m.subject == "Changed"));

        assert_eq!(
            s.delete(Collection::Mail, &[&mail[1].id, "nope"]).unwrap(),
            1
        );
        assert_eq!(s.count(Collection::Mail).unwrap(), 1);
    }

    #[test]
    fn migrates_v1_database_in_place() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(MIGRATIONS[0]).unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();
        let m = &fixtures::mail()[0];
        conn.execute(
            "INSERT INTO items(kind, id, sort_key, json) VALUES ('mail', ?1, ?2, ?3)",
            params![
                m.id,
                m.received.timestamp(),
                serde_json::to_string(m).unwrap()
            ],
        )
        .unwrap();
        let s = Store::init(conn, false).unwrap();
        assert_eq!(s.schema_version().unwrap(), SCHEMA_VERSION);
        let page = s.mail_page(None, 10).unwrap();
        assert_eq!(page.len(), 1);
        // ts was backfilled from sort_key, so time-based paging works.
        assert!(s.mail_page(Some(m.received), 10).unwrap().is_empty());
    }

    #[test]
    fn newer_schema_is_refused() {
        let conn = Connection::open_in_memory().unwrap();
        conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
            .unwrap();
        assert!(Store::init(conn, false).is_err());
    }

    #[test]
    fn changes_are_broadcast_after_commit() {
        let hub = Changes::new();
        let rx = hub.subscribe();
        let dropped = hub.subscribe();
        drop(dropped);
        let mut s = Store::open_in_memory().unwrap().with_changes(hub.clone());
        s.put_mail(&fixtures::mail()).unwrap();
        s.put_brief(&fixtures::brief()).unwrap();
        s.set_setup_complete(true).unwrap();
        let got: Vec<Change> = rx.try_iter().collect();
        assert_eq!(
            got,
            vec![
                Change::Items {
                    collection: Collection::Mail,
                    count: fixtures::mail().len()
                },
                Change::Brief,
                Change::Setup
            ]
        );
        assert_eq!(hub.0.lock().unwrap().len(), 1, "dropped receiver pruned");
    }

    fn big_store(n_mail: usize, n_events: usize) -> Store {
        let mut s = Store::open_in_memory().unwrap();
        let now = fixtures::now();
        let base = fixtures::mail()[0].clone();
        let mail: Vec<MailItem> = (0..n_mail)
            .map(|i| MailItem {
                id: format!("m{i}"),
                subject: format!("Subject {i}"),
                received: now - Dur::minutes(i as i64 * 7),
                // Every 50th mail needs a reply, spread over the whole history.
                needs_reply: i % 50 == 0,
                ..base.clone()
            })
            .collect();
        let events: Vec<CalendarEvent> = (0..n_events)
            .map(|i| {
                let start = now - Dur::days(180) + Dur::hours(i as i64 * 4);
                CalendarEvent {
                    id: format!("e{i}"),
                    calendar: "Arbete".into(),
                    title: format!("Meeting {i}"),
                    start,
                    end: start + Dur::minutes(45),
                    all_day: false,
                    location: None,
                    video_url: None,
                    attendance: Attendance::Accepted,
                }
            })
            .collect();
        let insights: Vec<Insight> = (0..300)
            .map(|i| Insight {
                item: ItemRef::Mail(format!("m{i}")),
                priority: Priority::Normal,
                why: "Why".into(),
                draft: None,
                created: now,
            })
            .collect();
        s.put_mail(&mail).unwrap();
        s.put_events(&events).unwrap();
        s.put_pull_requests(&fixtures::pull_requests()).unwrap();
        s.put_issues(&fixtures::issues()).unwrap();
        s.put_insights(&insights).unwrap();
        s.put_brief(&fixtures::brief()).unwrap();
        s.set_setup_complete(true).unwrap();
        s
    }

    #[test]
    fn bounded_snapshot_keeps_newest_and_all_hot_mail() {
        let s = big_store(5_000, 2_000);
        let l = Limits::default();
        let snap = s.load_snapshot_at(fixtures::now(), &l).unwrap();
        let hot_total = 5_000 / 50;
        let hot_in_recent = l.mail_recent.div_ceil(50);
        assert_eq!(snap.mail.len(), l.mail_recent + hot_total - hot_in_recent);
        assert!(snap.mail.windows(2).all(|w| w[0].received >= w[1].received));
        assert_eq!(
            snap.mail.iter().filter(|m| m.needs_reply).count(),
            hot_total
        );
        // Events: only the window around "now", ascending.
        let from = fixtures::now() - l.events_back;
        let to = fixtures::now() + l.events_ahead;
        assert!(!snap.events.is_empty());
        assert!(snap.events.iter().all(|e| e.end > from && e.start < to));
        assert!(snap.events.windows(2).all(|w| w[0].start <= w[1].start));
        // Paging reaches the rest.
        let last = snap.mail[l.mail_recent - 1].received;
        let next = s.mail_page(Some(last), 50).unwrap();
        assert_eq!(next.len(), 50);
        assert!(next[0].received < last);
    }

    /// Budget: the instant-load path must stay under 5 ms with 5k mail +
    /// 2k events (median of several runs; the debug profile builds this crate
    /// optimised, see the workspace Cargo.toml).
    #[test]
    fn snapshot_under_5ms_with_5k_mail_and_2k_events() {
        let s = big_store(5_000, 2_000);
        let _ = s
            .load_snapshot_at(fixtures::now(), &Limits::default())
            .unwrap(); // warm statement cache
        let mut runs: Vec<f64> = (0..9)
            .map(|_| {
                let t = Instant::now();
                let snap = s
                    .load_snapshot_at(fixtures::now(), &Limits::default())
                    .unwrap();
                assert!(!snap.mail.is_empty());
                t.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        runs.sort_by(f64::total_cmp);
        let median = runs[runs.len() / 2];
        eprintln!("snapshot: median {median:.2} ms, min {:.2} ms", runs[0]);
        assert!(median < 5.0, "snapshot took {median:.2} ms (budget 5 ms)");
    }

    #[test]
    fn file_store_uses_wal_and_reopens() {
        let dir = std::env::temp_dir().join(format!("daily-store-test-{}", std::process::id()));
        let path = dir.join("t.sqlite");
        {
            let s = Store::open(&path).unwrap();
            s.set_setup_complete(true).unwrap();
            let mode: String = s
                .conn
                .pragma_query_value(None, "journal_mode", |r| r.get(0))
                .unwrap();
            assert_eq!(mode.to_lowercase(), "wal");
        }
        let s = Store::open(&path).unwrap();
        assert!(s.setup_complete().unwrap());
        drop(s);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn kv_batches_and_ids() {
        let mut s = Store::open_in_memory().unwrap();
        s.set_kv_many(&[("a.1".into(), "x".into()), ("a.2".into(), "y".into())])
            .unwrap();
        assert_eq!(s.get_kv("a.2").unwrap().as_deref(), Some("y"));
        assert_eq!(
            s.delete_kv_many(&["a.1".into(), "missing".into()]).unwrap(),
            1
        );
        assert!(s.get_kv("a.1").unwrap().is_none());
        s.put_mail(&daily_core::fixtures::mail()).unwrap();
        let mut ids = s.ids(Collection::Mail).unwrap();
        ids.sort();
        assert_eq!(ids.len(), daily_core::fixtures::mail().len());
    }

    #[test]
    fn repairs_a_schema_whose_version_was_set_back() {
        let d = std::env::temp_dir().join(format!("nod-store-regressed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let p = d.join("daily.sqlite");
        drop(Store::open(&p).unwrap());
        // The pre-0.8.0 race: a late opener wrote user_version = 1 over the full schema.
        Connection::open(&p)
            .unwrap()
            .pragma_update(None, "user_version", 1)
            .unwrap();
        let s = Store::open(&p).unwrap();
        assert_eq!(s.schema_version().unwrap(), SCHEMA_VERSION);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn concurrent_first_opens_migrate_once() {
        let d = std::env::temp_dir().join(format!("nod-store-race-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let p = d.join("daily.sqlite");
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let (p, b) = (p.clone(), barrier.clone());
                std::thread::spawn(move || {
                    b.wait();
                    Store::open(&p).map(|s| s.schema_version().unwrap())
                })
            })
            .collect();
        for h in handles {
            assert_eq!(h.join().unwrap().unwrap(), SCHEMA_VERSION);
        }
        assert_eq!(
            Store::open(&p).unwrap().schema_version().unwrap(),
            SCHEMA_VERSION
        );
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn concurrent_first_opens_of_the_memory_db() {
        let d = std::env::temp_dir().join(format!("nod-memdb-race-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let p = d.join("memory.sqlite");
        let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
        let handles: Vec<_> = (0..8)
            .map(|_| {
                let (p, b) = (p.clone(), barrier.clone());
                std::thread::spawn(move || {
                    b.wait();
                    crate::memory::MemoryDb::open(&p).map(|_| ())
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap().unwrap();
        }
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn kv_prefix_scan_is_literal() {
        let mut s = Store::open_in_memory().unwrap();
        s.set_kv_many(&[
            ("p.a%".into(), "1".into()),
            ("p.a_b".into(), "2".into()),
            ("p.".into(), "3".into()),
            ("p/".into(), "x".into()),
            ("pa".into(), "x".into()),
            ("q".into(), "x".into()),
        ])
        .unwrap();
        assert_eq!(
            s.kv_keys_with_prefix("p.").unwrap(),
            ["p.", "p.a%", "p.a_b"]
        );
        assert_eq!(s.kv_keys_with_prefix("p.a%").unwrap(), ["p.a%"]);
        assert_eq!(s.delete_kv_prefix("p.").unwrap(), 3);
        assert_eq!(s.kv_keys_with_prefix("p").unwrap(), ["p/", "pa"]);
    }

    #[test]
    fn hand_made_matters_from_0_10_0_are_dropped_on_open() {
        // A fabricated 0.10.0 database: one agent matter, two hand-made ones ("user-" ids,
        // no notes, a due date) with local step ticks, and the old saved "Personal" chip.
        let d = std::env::temp_dir().join(format!("nod-store-retired-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let path = d.join("daily.sqlite");
        let row = |id: &str, title: &str| {
            serde_json::json!({
                "id": id, "title": title, "status": "", "state": "active", "priority": 1,
                "next_steps": [{"id": "s1", "text": "Call", "done": false}],
                "due": "2026-12-11T00:00:00Z", "due_all_day": true,
                "updated_at": "2026-12-09T20:00:00Z", "rarity": "rare"
            })
            .to_string()
        };
        {
            let s = Store::open(&path).unwrap();
            for (id, title) in [
                ("m-1", "Agent matter"),
                ("user-6b7c8d9e", "Book a table"),
                ("user-1765310000", "Water the plants"),
            ] {
                s.conn
                    .execute(
                        "INSERT INTO items(kind, id, sort_key, json) VALUES ('matter', ?1, 1, ?2)",
                        params![id, row(id, title)],
                    )
                    .unwrap();
            }
            s.set_step_done("user-6b7c8d9e", "s1", true, 1).unwrap();
            s.set_step_done("m-1", "s1", true, 1).unwrap();
            s.set_kv("ui.home.filters", r#"{"v":1,"chips":["extra:personal"]}"#)
                .unwrap();
        }
        // Opening (as the app and `nod` do) drops them, keeps the rest, and loads.
        let s = Store::open(&path).unwrap();
        assert_eq!(s.ids(Collection::Matters).unwrap(), ["m-1"]);
        assert_eq!(s.matters().unwrap().len(), 1);
        assert!(s.load_snapshot().is_ok());
        let ticks: i64 = s
            .conn
            .query_row("SELECT count(*) FROM matter_steps", [], |r| r.get(0))
            .unwrap();
        assert_eq!(ticks, 1, "only the agent matter's tick is kept");
        assert_eq!(s.schema_version().unwrap(), SCHEMA_VERSION);
        drop(s);
        // Idempotent.
        let s = Store::open(&path).unwrap();
        assert_eq!(s.ids(Collection::Matters).unwrap(), ["m-1"]);
        drop(s);
        let _ = std::fs::remove_dir_all(d);
    }
}
