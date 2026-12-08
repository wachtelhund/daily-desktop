//! Local cache: SQLite in WAL mode under `~/Library/Application Support/Daily/`.
//!
//! The store is the UI's first source of truth: at startup the app calls
//! [`Store::load_snapshot`] (one read transaction, a few ms) so the first frame
//! shows cached data. Background workers write fresh data here *before*
//! emitting a `SyncEvent`, so a crash never loses what the UI showed.
//!
//! Items are stored as JSON documents keyed by id: schema changes to domain
//! types do not need SQL migrations, and loading is one sequential scan.
//! Use one `Store` per thread (rusqlite connections are not `Sync`); WAL lets
//! readers and the writer run concurrently.

use daily_core::{
    Brief, CalendarEvent, Error, Insight, Issue, ItemRef, MailItem, PullRequest, Result, Snapshot,
    SourceKind, SourceStatus,
};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};
use std::path::{Path, PathBuf};

/// Current schema version (`PRAGMA user_version`).
pub const SCHEMA_VERSION: i64 = 1;

const MIGRATIONS: &[&str] = &[
    // v1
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
];

const KEY_SETUP: &str = "setup_complete";
const KEY_BRIEF: &str = "brief";

/// Collections stored in the `items` table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Collection {
    Mail,
    Events,
    PullRequests,
    Issues,
    Insights,
}

impl Collection {
    fn as_str(self) -> &'static str {
        match self {
            Self::Mail => "mail",
            Self::Events => "event",
            Self::PullRequests => "pr",
            Self::Issues => "issue",
            Self::Insights => "insight",
        }
    }
}

fn st(e: rusqlite::Error) -> Error {
    Error::Storage(e.to_string())
}

/// Default database location.
pub fn default_path() -> PathBuf {
    data_dir().join("daily.sqlite")
}

/// `~/Library/Application Support/Daily` (overridable with `DAILY_DATA_DIR`).
pub fn data_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("DAILY_DATA_DIR") {
        return PathBuf::from(dir);
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    home.join("Library/Application Support/Daily")
}

pub struct Store {
    conn: Connection,
}

impl Store {
    /// Open (creating if needed) and migrate.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE
                | OpenFlags::SQLITE_OPEN_CREATE
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(st)?;
        Self::init(conn, true)
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory().map_err(st)?, false)
    }

    fn init(conn: Connection, wal: bool) -> Result<Self> {
        if wal {
            conn.pragma_update(None, "journal_mode", "WAL")
                .map_err(st)?;
        }
        conn.pragma_update(None, "synchronous", "NORMAL")
            .map_err(st)?;
        conn.busy_timeout(std::time::Duration::from_secs(2))
            .map_err(st)?;
        let mut store = Self { conn };
        store.migrate()?;
        Ok(store)
    }

    fn migrate(&mut self) -> Result<()> {
        let version: i64 = self
            .conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(st)?;
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(version as usize) {
            let tx = self.conn.transaction().map_err(st)?;
            tx.execute_batch(sql).map_err(st)?;
            tx.pragma_update(None, "user_version", (i + 1) as i64)
                .map_err(st)?;
            tx.commit().map_err(st)?;
        }
        Ok(())
    }

    pub fn schema_version(&self) -> Result<i64> {
        self.conn
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(st)
    }

    // -- key/value ---------------------------------------------------------

    pub fn get_kv(&self, key: &str) -> Result<Option<String>> {
        self.conn
            .query_row("SELECT value FROM kv WHERE key = ?1", [key], |r| r.get(0))
            .optional()
            .map_err(st)
    }

    pub fn set_kv(&self, key: &str, value: &str) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO kv(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )
            .map(|_| ())
            .map_err(st)
    }

    pub fn setup_complete(&self) -> Result<bool> {
        Ok(self.get_kv(KEY_SETUP)?.as_deref() == Some("1"))
    }

    pub fn set_setup_complete(&self, done: bool) -> Result<()> {
        self.set_kv(KEY_SETUP, if done { "1" } else { "0" })
    }

    // -- items -------------------------------------------------------------

    /// Replace a whole collection atomically (a full sync result).
    fn replace<T: Serialize>(
        &mut self,
        c: Collection,
        items: &[T],
        id: impl Fn(&T) -> &str,
        sort: impl Fn(&T) -> i64,
    ) -> Result<()> {
        let tx = self.conn.transaction().map_err(st)?;
        tx.execute("DELETE FROM items WHERE kind = ?1", [c.as_str()])
            .map_err(st)?;
        {
            let mut ins = tx
                .prepare_cached("INSERT OR REPLACE INTO items(kind, id, sort_key, json) VALUES (?1, ?2, ?3, ?4)")
                .map_err(st)?;
            for it in items {
                let json = serde_json::to_string(it)?;
                ins.execute(params![c.as_str(), id(it), sort(it), json])
                    .map_err(st)?;
            }
        }
        tx.commit().map_err(st)
    }

    fn load<T: DeserializeOwned>(&self, c: Collection) -> Result<Vec<T>> {
        let mut stmt = self
            .conn
            .prepare_cached("SELECT json FROM items WHERE kind = ?1 ORDER BY sort_key DESC")
            .map_err(st)?;
        let rows = stmt
            .query_map([c.as_str()], |r| r.get::<_, String>(0))
            .map_err(st)?;
        let mut out = Vec::new();
        for json in rows {
            out.push(serde_json::from_str(&json.map_err(st)?)?);
        }
        Ok(out)
    }

    pub fn put_mail(&mut self, v: &[MailItem]) -> Result<()> {
        self.replace(Collection::Mail, v, |m| &m.id, |m| m.received.timestamp())
    }

    /// Events sort ascending by start: stored with a negated key.
    pub fn put_events(&mut self, v: &[CalendarEvent]) -> Result<()> {
        self.replace(Collection::Events, v, |e| &e.id, |e| -e.start.timestamp())
    }

    pub fn put_pull_requests(&mut self, v: &[PullRequest]) -> Result<()> {
        self.replace(
            Collection::PullRequests,
            v,
            |p| &p.id,
            |p| p.updated.timestamp(),
        )
    }

    pub fn put_issues(&mut self, v: &[Issue]) -> Result<()> {
        self.replace(Collection::Issues, v, |i| &i.id, |i| i.updated.timestamp())
    }

    /// Upsert insights (they accumulate; they are not a full sync result).
    pub fn put_insights(&mut self, v: &[Insight]) -> Result<()> {
        let tx = self.conn.transaction().map_err(st)?;
        {
            let mut ins = tx
                .prepare_cached("INSERT OR REPLACE INTO items(kind, id, sort_key, json) VALUES (?1, ?2, ?3, ?4)")
                .map_err(st)?;
            for i in v {
                let key = serde_json::to_string(&i.item)?;
                ins.execute(params![
                    Collection::Insights.as_str(),
                    key,
                    i.created.timestamp(),
                    serde_json::to_string(i)?
                ])
                .map_err(st)?;
            }
        }
        tx.commit().map_err(st)
    }

    pub fn insight(&self, item: &ItemRef) -> Result<Option<Insight>> {
        let key = serde_json::to_string(item)?;
        let json: Option<String> = self
            .conn
            .query_row(
                "SELECT json FROM items WHERE kind = ?1 AND id = ?2",
                params![Collection::Insights.as_str(), key],
                |r| r.get(0),
            )
            .optional()
            .map_err(st)?;
        json.map(|j| serde_json::from_str(&j).map_err(Error::from))
            .transpose()
    }

    pub fn put_brief(&self, b: &Brief) -> Result<()> {
        self.set_kv(KEY_BRIEF, &serde_json::to_string(b)?)
    }

    pub fn brief(&self) -> Result<Option<Brief>> {
        self.get_kv(KEY_BRIEF)?
            .map(|j| serde_json::from_str(&j).map_err(Error::from))
            .transpose()
    }

    // -- sources -----------------------------------------------------------

    pub fn put_source_status(&self, s: &SourceStatus) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO sources(kind, json) VALUES (?1, ?2) ON CONFLICT(kind) DO UPDATE SET json = excluded.json",
                params![s.kind.as_str(), serde_json::to_string(s)?],
            )
            .map(|_| ())
            .map_err(st)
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
        let rows = stmt.query_map([], |r| r.get::<_, String>(0)).map_err(st)?;
        for json in rows {
            let s: SourceStatus = serde_json::from_str(&json.map_err(st)?)?;
            if let Some(slot) = out.iter_mut().find(|x| x.kind == s.kind) {
                *slot = s;
            }
        }
        Ok(out)
    }

    // -- instant load ------------------------------------------------------

    /// Everything the first frame needs, in one read transaction.
    pub fn load_snapshot(&self) -> Result<Snapshot> {
        self.conn.execute_batch("BEGIN DEFERRED").map_err(st)?;
        let result = (|| {
            Ok(Snapshot {
                setup_complete: self.setup_complete()?,
                mail: self.load(Collection::Mail)?,
                events: self.load(Collection::Events)?,
                pull_requests: self.load(Collection::PullRequests)?,
                issues: self.load(Collection::Issues)?,
                insights: self.load(Collection::Insights)?,
                brief: self.brief()?,
                sources: self.source_statuses()?,
            })
        })();
        self.conn.execute_batch("COMMIT").map_err(st)?;
        result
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

#[cfg(test)]
mod tests {
    use super::*;
    use daily_core::{SourceState, fixtures};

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
        let back = s.load_snapshot().unwrap();
        assert!(back.setup_complete);
        assert_eq!(back.mail.len(), fx.mail.len());
        // newest mail first
        assert!(back.mail.windows(2).all(|w| w[0].received >= w[1].received));
        // events ascending by start
        assert!(back.events.windows(2).all(|w| w[0].start <= w[1].start));
        assert_eq!(back.pull_requests.len(), fx.pull_requests.len());
        assert_eq!(back.issues, fx.issues);
        assert_eq!(back.brief, fx.brief);
        assert_eq!(back.insights.len(), fx.insights.len());
        assert!(s.insight(&fx.insights[0].item).unwrap().is_some());
    }

    #[test]
    fn replace_is_a_full_sync() {
        let mut s = Store::open_in_memory().unwrap();
        s.put_mail(&fixtures::mail()).unwrap();
        s.put_mail(&fixtures::mail()[..1]).unwrap();
        assert_eq!(s.load_snapshot().unwrap().mail.len(), 1);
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
}
