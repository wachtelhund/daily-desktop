//! Per-matter memory (v0.5.2): `~/.nod/memory.sqlite` (dir 0700, file 0600, WAL). Chat turns,
//! decisions and facts, keyed by `matter_id`. Memory may exist for a matter not (yet) pushed.
//! Texts are the user's and the agent's words: this module never logs them.

use crate::st;
use chrono::{DateTime, SecondsFormat, Utc};
use daily_core::Result;
use daily_core::format::MessageFormat;
use daily_core::matters::{
    Decision, Fact, MEMORY_KEY_MAX, MEMORY_TEXT_MAX, Memory, MemorySource, Turn, TurnRole,
};
use rusqlite::{Connection, OptionalExtension, params};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

const MIGRATIONS: &[&str] = &[
    "CREATE TABLE turns (
         seq INTEGER PRIMARY KEY AUTOINCREMENT,
         matter_id TEXT NOT NULL,
         role TEXT NOT NULL,
         text TEXT NOT NULL,
         ts TEXT NOT NULL,
         request_id TEXT NOT NULL
     );
     CREATE INDEX turns_by_matter ON turns(matter_id, seq);
     CREATE UNIQUE INDEX turns_agent ON turns(matter_id, request_id) WHERE role = 'agent';
     CREATE TABLE decisions (
         id TEXT PRIMARY KEY,
         matter_id TEXT NOT NULL,
         text TEXT NOT NULL,
         ts TEXT NOT NULL,
         source TEXT NOT NULL,
         request_id TEXT,
         seq INTEGER NOT NULL
     );
     CREATE INDEX decisions_by_matter ON decisions(matter_id, ts, seq);
     CREATE TABLE facts (
         id TEXT PRIMARY KEY,
         matter_id TEXT NOT NULL,
         key TEXT,
         text TEXT NOT NULL,
         ts TEXT NOT NULL,
         source TEXT NOT NULL,
         request_id TEXT,
         seq INTEGER NOT NULL
     );
     CREATE INDEX facts_by_matter ON facts(matter_id, ts, seq);
     CREATE TABLE meta (k TEXT PRIMARY KEY, v INTEGER NOT NULL);
     INSERT INTO meta(k, v) VALUES ('revision', 0), ('seq', 0);",
    // v0.8.2: how a turn's text reads (markdown | text | html).
    "ALTER TABLE turns ADD COLUMN format TEXT NOT NULL DEFAULT 'markdown';",
];

fn format_str(f: MessageFormat) -> &'static str {
    match f {
        MessageFormat::Markdown => "markdown",
        MessageFormat::Text => "text",
        MessageFormat::Html => "html",
    }
}

/// What an add did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Added {
    /// A new entry with this id.
    New(String),
    /// An existing entry (same id, or a fact with the same key) was replaced.
    Replaced(String),
    /// A decision with identical text already exists in the matter.
    Duplicate(String),
}

impl Added {
    pub fn id(&self) -> &str {
        match self {
            Self::New(i) | Self::Replaced(i) | Self::Duplicate(i) => i,
        }
    }
}

fn ts_str(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn ts_parse(s: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(s)
        .map(|t| t.with_timezone(&Utc))
        .unwrap_or_default()
}

fn src_str(s: MemorySource) -> &'static str {
    match s {
        MemorySource::User => "user",
        MemorySource::Agent => "agent",
    }
}

fn src_parse(s: &str) -> MemorySource {
    if s == "user" {
        MemorySource::User
    } else {
        MemorySource::Agent
    }
}

fn clip(s: &str, n: usize) -> String {
    s.trim().chars().take(n).collect()
}

/// The memory database.
pub struct MemoryDb {
    conn: Connection,
}

impl MemoryDb {
    /// Open (or create) `path`: parent dir 0700, the database file (and its WAL files) 0600.
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(d) = path.parent() {
            std::fs::create_dir_all(d)?;
            std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700))?;
        }
        let conn = Connection::open(path).map_err(st)?;
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(st)?;
        // Switching a fresh file to WAL ignores the busy timeout when another opener holds
        // it: retry briefly (app + CLI may open a new file at the same moment).
        let mut tries = 0;
        while let Err(e) = conn.pragma_update(None, "journal_mode", "WAL") {
            let busy = matches!(
                e.sqlite_error_code(),
                Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
            );
            tries += 1;
            if !busy || tries >= 250 {
                return Err(st(e));
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let mut db = Self { conn };
        db.migrate()?;
        for suffix in ["", "-wal", "-shm"] {
            let p = std::path::PathBuf::from(format!("{}{suffix}", path.display()));
            if p.exists() {
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600))?;
            }
        }
        Ok(db)
    }

    /// Bring the schema up to date. The version is read inside a write-locked (IMMEDIATE)
    /// transaction: two processes (app + `nod` CLI) opening a fresh file at once must not
    /// both run the same migration ("table turns already exists").
    fn migrate(&mut self) -> Result<()> {
        let tx = self
            .conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(st)?;
        let v: i64 = tx
            .pragma_query_value(None, "user_version", |r| r.get(0))
            .map_err(st)?;
        for (i, m) in MIGRATIONS.iter().enumerate().skip(v.max(0) as usize) {
            tx.execute_batch(m).map_err(st)?;
            tx.pragma_update(None, "user_version", (i + 1) as i64)
                .map_err(st)?;
        }
        tx.commit().map_err(st)?;
        Ok(())
    }

    fn bump(&self) -> Result<()> {
        self.conn
            .execute("UPDATE meta SET v = v + 1 WHERE k = 'revision'", [])
            .map_err(st)?;
        Ok(())
    }

    fn next_seq(&self) -> Result<i64> {
        self.conn
            .query_row(
                "UPDATE meta SET v = v + 1 WHERE k = 'seq' RETURNING v",
                [],
                |r| r.get(0),
            )
            .map_err(st)
    }

    /// Bumped on every change: views compare it to know when to re-read.
    pub fn revision(&self) -> Result<i64> {
        self.conn
            .query_row("SELECT v FROM meta WHERE k = 'revision'", [], |r| r.get(0))
            .map_err(st)
    }

    // --- turns ---------------------------------------------------------------

    /// The chat of a matter, oldest first.
    pub fn turns(&self, matter_id: &str) -> Result<Vec<Turn>> {
        let mut q = self
            .conn
            .prepare_cached(
                "SELECT role, text, ts, request_id, format FROM turns WHERE matter_id = ?1 ORDER BY seq",
            )
            .map_err(st)?;
        let rows = q
            .query_map([matter_id], |r| {
                let role: String = r.get(0)?;
                let ts: String = r.get(2)?;
                Ok(Turn {
                    role: if role == "agent" {
                        TurnRole::Agent
                    } else {
                        TurnRole::User
                    },
                    text: r.get(1)?,
                    ts: ts_parse(&ts),
                    request_id: r.get(3)?,
                    format: MessageFormat::parse(&r.get::<_, String>(4)?).unwrap_or_default(),
                })
            })
            .map_err(st)?;
        rows.collect::<rusqlite::Result<_>>().map_err(st)
    }

    /// Keep at most `keep` turns of a matter (the newest).
    fn prune_turns(&self, matter_id: &str, keep: usize) -> Result<()> {
        self.conn
            .execute(
                "DELETE FROM turns WHERE matter_id = ?1 AND seq NOT IN
                     (SELECT seq FROM turns WHERE matter_id = ?1 ORDER BY seq DESC LIMIT ?2)",
                params![matter_id, keep as i64],
            )
            .map_err(st)?;
        Ok(())
    }

    /// Append the user's turn.
    pub fn add_user_turn(
        &self,
        matter_id: &str,
        request_id: &str,
        text: &str,
        ts: DateTime<Utc>,
        keep: usize,
    ) -> Result<()> {
        self.conn
            .execute(
                "INSERT INTO turns(matter_id, role, text, ts, request_id, format) VALUES (?1, 'user', ?2, ?3, ?4, 'text')",
                params![matter_id, text, ts_str(ts), request_id],
            )
            .map_err(st)?;
        self.prune_turns(matter_id, keep)?;
        self.bump()
    }

    /// Insert or rewrite the agent's turn for `request_id` (its place in the chat stays).
    /// Returns whether anything changed.
    #[allow(clippy::too_many_arguments, reason = "one row's columns")]
    pub fn upsert_agent_turn(
        &self,
        matter_id: &str,
        request_id: &str,
        text: &str,
        format: MessageFormat,
        ts: DateTime<Utc>,
        keep: usize,
    ) -> Result<bool> {
        let fmt = format_str(format);
        let old: Option<(String, String)> = self
            .conn
            .query_row(
                "SELECT text, format FROM turns WHERE matter_id = ?1 AND request_id = ?2 AND role = 'agent'",
                params![matter_id, request_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(st)?;
        match old {
            Some((o, f)) if o == text && f == fmt => return Ok(false),
            Some(_) => {
                self.conn
                    .execute(
                        "UPDATE turns SET text = ?3, format = ?4 WHERE matter_id = ?1 AND request_id = ?2 AND role = 'agent'",
                        params![matter_id, request_id, text, fmt],
                    )
                    .map_err(st)?;
            }
            None => {
                self.conn
                    .execute(
                        "INSERT INTO turns(matter_id, role, text, ts, request_id, format) VALUES (?1, 'agent', ?2, ?3, ?4, ?5)",
                        params![matter_id, text, ts_str(ts), request_id, fmt],
                    )
                    .map_err(st)?;
                self.prune_turns(matter_id, keep)?;
            }
        }
        self.bump()?;
        Ok(true)
    }

    // --- decisions and facts -------------------------------------------------------

    /// The newest `limit` decisions and facts of a matter (each), newest last; `None` = all.
    pub fn memory(&self, matter_id: &str, limit: Option<usize>) -> Result<Memory> {
        let lim = limit.map_or(-1, |l| l as i64);
        let mut q = self
            .conn
            .prepare_cached(
                "SELECT * FROM (SELECT id, text, ts, source, request_id, seq FROM decisions
                     WHERE matter_id = ?1 ORDER BY ts DESC, seq DESC LIMIT ?2)
                 ORDER BY ts, seq",
            )
            .map_err(st)?;
        let decisions = q
            .query_map(params![matter_id, lim], |r| {
                let ts: String = r.get(2)?;
                let src: String = r.get(3)?;
                Ok(Decision {
                    id: r.get(0)?,
                    text: r.get(1)?,
                    ts: ts_parse(&ts),
                    source: src_parse(&src),
                    request_id: r.get(4)?,
                })
            })
            .map_err(st)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(st)?;
        let mut q = self
            .conn
            .prepare_cached(
                "SELECT * FROM (SELECT id, key, text, ts, source, request_id, seq FROM facts
                     WHERE matter_id = ?1 ORDER BY ts DESC, seq DESC LIMIT ?2)
                 ORDER BY ts, seq",
            )
            .map_err(st)?;
        let facts = q
            .query_map(params![matter_id, lim], |r| {
                let ts: String = r.get(3)?;
                let src: String = r.get(4)?;
                Ok(Fact {
                    id: r.get(0)?,
                    key: r.get(1)?,
                    text: r.get(2)?,
                    ts: ts_parse(&ts),
                    source: src_parse(&src),
                    request_id: r.get(5)?,
                })
            })
            .map_err(st)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(st)?;
        Ok(Memory { decisions, facts })
    }

    /// The matter an entry belongs to.
    pub fn matter_of(&self, id: &str) -> Result<Option<String>> {
        let table = if id.starts_with("f-") {
            "facts"
        } else {
            "decisions"
        };
        self.conn
            .query_row(
                &format!("SELECT matter_id FROM {table} WHERE id = ?1"),
                [id],
                |r| r.get(0),
            )
            .optional()
            .map_err(st)
    }

    /// Add or update a decision. With `id`: upsert that entry. Without: a new entry `fresh_id`,
    /// unless a decision with identical text exists in the matter (deduped).
    #[allow(clippy::too_many_arguments, reason = "one row's columns")]
    pub fn put_decision(
        &self,
        matter_id: &str,
        id: Option<&str>,
        fresh_id: &str,
        text: &str,
        ts: DateTime<Utc>,
        source: MemorySource,
        request_id: Option<&str>,
    ) -> Result<Added> {
        let text = clip(text, MEMORY_TEXT_MAX);
        if id.is_none()
            && let Some(dup) = self
                .conn
                .query_row(
                    "SELECT id FROM decisions WHERE matter_id = ?1 AND text = ?2",
                    params![matter_id, text],
                    |r| r.get::<_, String>(0),
                )
                .optional()
                .map_err(st)?
        {
            return Ok(Added::Duplicate(dup));
        }
        let id = id.unwrap_or(fresh_id);
        let existed: bool = self
            .conn
            .query_row("SELECT 1 FROM decisions WHERE id = ?1", [id], |_| Ok(()))
            .optional()
            .map_err(st)?
            .is_some();
        let seq = self.next_seq()?;
        self.conn
            .execute(
                "INSERT INTO decisions(id, matter_id, text, ts, source, request_id, seq)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(id) DO UPDATE SET matter_id = excluded.matter_id, text = excluded.text,
                     ts = excluded.ts, source = excluded.source, request_id = excluded.request_id,
                     seq = excluded.seq",
                params![
                    id,
                    matter_id,
                    text,
                    ts_str(ts),
                    src_str(source),
                    request_id,
                    seq
                ],
            )
            .map_err(st)?;
        self.bump()?;
        Ok(if existed {
            Added::Replaced(id.to_owned())
        } else {
            Added::New(id.to_owned())
        })
    }

    /// Add or update a fact. With `id`: upsert that entry. Without: a fact with the same `key`
    /// in the matter is replaced (keeping its id), else a new entry `fresh_id`. Either way no
    /// other fact keeps the same key.
    #[allow(clippy::too_many_arguments, reason = "one row's columns")]
    pub fn put_fact(
        &self,
        matter_id: &str,
        id: Option<&str>,
        fresh_id: &str,
        key: Option<&str>,
        text: &str,
        ts: DateTime<Utc>,
        source: MemorySource,
        request_id: Option<&str>,
    ) -> Result<Added> {
        let text = clip(text, MEMORY_TEXT_MAX);
        let key = key
            .map(|k| clip(k, MEMORY_KEY_MAX))
            .filter(|k| !k.is_empty());
        let same_key: Option<String> = match &key {
            Some(k) => self
                .conn
                .query_row(
                    "SELECT id FROM facts WHERE matter_id = ?1 AND key = ?2 ORDER BY seq DESC LIMIT 1",
                    params![matter_id, k],
                    |r| r.get(0),
                )
                .optional()
                .map_err(st)?,
            None => None,
        };
        let id = id
            .map(str::to_owned)
            .or(same_key)
            .unwrap_or_else(|| fresh_id.to_owned());
        let existed: bool = self
            .conn
            .query_row("SELECT 1 FROM facts WHERE id = ?1", [&id], |_| Ok(()))
            .optional()
            .map_err(st)?
            .is_some();
        if let Some(k) = &key {
            self.conn
                .execute(
                    "DELETE FROM facts WHERE matter_id = ?1 AND key = ?2 AND id <> ?3",
                    params![matter_id, k, id],
                )
                .map_err(st)?;
        }
        let seq = self.next_seq()?;
        self.conn
            .execute(
                "INSERT INTO facts(id, matter_id, key, text, ts, source, request_id, seq)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(id) DO UPDATE SET matter_id = excluded.matter_id, key = excluded.key,
                     text = excluded.text, ts = excluded.ts, source = excluded.source,
                     request_id = excluded.request_id, seq = excluded.seq",
                params![
                    id,
                    matter_id,
                    key,
                    text,
                    ts_str(ts),
                    src_str(source),
                    request_id,
                    seq
                ],
            )
            .map_err(st)?;
        self.bump()?;
        Ok(if existed {
            Added::Replaced(id)
        } else {
            Added::New(id)
        })
    }

    /// Delete entries by id (`matter_id` limits it to one matter). Returns how many went.
    pub fn remove(&self, matter_id: Option<&str>, ids: &[String]) -> Result<usize> {
        let mut n = 0;
        for id in ids {
            for table in ["decisions", "facts"] {
                n += match matter_id {
                    Some(m) => self.conn.execute(
                        &format!("DELETE FROM {table} WHERE id = ?1 AND matter_id = ?2"),
                        params![id, m],
                    ),
                    None => self
                        .conn
                        .execute(&format!("DELETE FROM {table} WHERE id = ?1"), [id]),
                }
                .map_err(st)?;
            }
        }
        if n > 0 {
            self.bump()?;
        }
        Ok(n)
    }
}

#[cfg(test)]
mod race_tests {
    use super::*;

    /// Two openers of a fresh file at once (app + CLI) both succeed.
    #[test]
    fn concurrent_first_open_migrates_once() {
        for round in 0..20 {
            let dir = std::env::temp_dir()
                .join(format!("nod-memory-race-{}-{round}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let path = dir.join("memory.sqlite");
            let hs: Vec<_> = (0..4)
                .map(|_| {
                    let p = path.clone();
                    std::thread::spawn(move || MemoryDb::open(&p).map(|_| ()))
                })
                .collect();
            for h in hs {
                h.join().unwrap().unwrap();
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// v0.8.2: turns carry their format; a 0.8.1 file gains the column (old turns: markdown).
    #[test]
    fn turn_format_and_upgrade_from_v1() {
        use rusqlite::Connection;
        let dir = std::env::temp_dir().join(format!("nod-memory-fmt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("memory.sqlite");
        {
            let c = Connection::open(&path).unwrap();
            c.execute_batch(MIGRATIONS[0]).unwrap();
            c.pragma_update(None, "user_version", 1).unwrap();
            c.execute(
                "INSERT INTO turns(matter_id, role, text, ts, request_id) VALUES ('m', 'agent', 'old', '2026-12-01T10:00:00Z', 'r0')",
                [],
            )
            .unwrap();
        }
        let db = MemoryDb::open(&path).unwrap();
        let ts = chrono::Utc::now();
        db.add_user_turn("m", "r1", "*not markdown*", ts, 50)
            .unwrap();
        assert!(
            db.upsert_agent_turn("m", "r1", "<p>Hi</p>", MessageFormat::Html, ts, 50)
                .unwrap()
        );
        // Same text, new format: a change.
        assert!(
            db.upsert_agent_turn("m", "r1", "<p>Hi</p>", MessageFormat::Text, ts, 50)
                .unwrap()
        );
        assert!(
            !db.upsert_agent_turn("m", "r1", "<p>Hi</p>", MessageFormat::Text, ts, 50)
                .unwrap()
        );
        let f: Vec<MessageFormat> = db
            .turns("m")
            .unwrap()
            .into_iter()
            .map(|t| t.format)
            .collect();
        assert_eq!(
            f,
            [
                MessageFormat::Markdown,
                MessageFormat::Text,
                MessageFormat::Text
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
