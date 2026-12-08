//! Read-only access to Mail's `Envelope Index` SQLite database.
//!
//! Mail keeps the index open in WAL mode. We never open the live file for
//! writing and never take a lock Mail could wait on:
//!
//! * [`Envelope::snapshot`] copies `Envelope Index` and its `-wal` into a
//!   private temporary directory and opens the copy. On APFS `std::fs::copy`
//!   is a copy-on-write clone, so this is O(1) even for a large index, and it
//!   sees mail that is still only in the WAL.
//! * [`Envelope::immutable`] opens the live file with `?immutable=1&mode=ro`
//!   (no locks, no WAL). Used for cheap point lookups and as a fallback.
//!
//! All list queries are single batched statements; schema differences between
//! Mail versions are detected once per open with `PRAGMA table_info`.

use crate::text;
use chrono::{TimeZone, Utc};
use daily_core::{Error, MailItem, Result};
use rusqlite::{Connection, OpenFlags, OptionalExtension};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const SNIPPET_CHARS: usize = 200;

/// An open (copied or immutable) Envelope Index.
pub struct Envelope {
    conn: Connection,
    schema: Schema,
    _tmp: Option<TempDir>,
}

/// Which optional tables/columns this Mail version has.
#[derive(Debug, Default, Clone)]
struct Schema {
    subjects_table: bool,
    summaries_table: bool,
    summary: bool,
    subject_prefix: bool,
    read: bool,
    flagged: bool,
    deleted: bool,
    conversation: bool,
    list_id: bool,
}

/// Classified mailboxes, by ROWID.
#[derive(Debug, Default, Clone)]
pub struct Mailboxes {
    pub inbox: Vec<i64>,
    pub sent: Vec<i64>,
}

impl Envelope {
    /// Open a private copy (index + WAL). Lock-free and sees fresh mail.
    pub fn snapshot(index: &Path) -> Result<Self> {
        let tmp = TempDir::new()?;
        let dst = tmp.0.join("Envelope Index");
        std::fs::copy(index, &dst)?;
        let wal = sibling(index, "-wal");
        if wal.is_file() {
            std::fs::copy(&wal, sibling(&dst, "-wal"))?;
        }
        let conn = Connection::open_with_flags(
            &dst,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(db)?;
        Self::finish(conn, Some(tmp))
    }

    /// Open the live file read-only and immutable (no locks, WAL ignored).
    pub fn immutable(index: &Path) -> Result<Self> {
        // Surface TCC/permission errors as io errors before SQLite hides them.
        std::fs::File::open(index)?;
        let uri = format!(
            "file:{}?mode=ro&immutable=1",
            text::percent_encode_path(&index.to_string_lossy())
        );
        let conn = Connection::open_with_flags(
            uri,
            OpenFlags::SQLITE_OPEN_READ_ONLY
                | OpenFlags::SQLITE_OPEN_URI
                | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )
        .map_err(db)?;
        Self::finish(conn, None)
    }

    fn finish(conn: Connection, tmp: Option<TempDir>) -> Result<Self> {
        conn.execute_batch("PRAGMA query_only = 1;").map_err(db)?;
        let cols = columns(&conn, "messages")?;
        for need in ["sender", "subject", "date_received", "mailbox"] {
            if !cols.contains(need) {
                return Err(Error::Parse(format!(
                    "unsupported Envelope Index: messages.{need} missing"
                )));
            }
        }
        let tables = tables(&conn)?;
        let schema = Schema {
            subjects_table: tables.contains("subjects"),
            summaries_table: tables.contains("summaries"),
            summary: cols.contains("summary"),
            subject_prefix: cols.contains("subject_prefix"),
            read: cols.contains("read"),
            flagged: cols.contains("flagged"),
            deleted: cols.contains("deleted"),
            conversation: cols.contains("conversation_id"),
            list_id: cols.contains("list_id_hash"),
        };
        Ok(Self {
            conn,
            schema,
            _tmp: tmp,
        })
    }

    pub fn mailboxes(&self) -> Result<Mailboxes> {
        let mut st = self
            .conn
            .prepare("SELECT ROWID, url FROM mailboxes")
            .map_err(db)?;
        let rows = st
            .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
            .map_err(db)?;
        let mut m = Mailboxes::default();
        for row in rows {
            let (id, url) = row.map_err(db)?;
            if text::is_inbox(&url) {
                m.inbox.push(id);
            } else if text::is_sent(&url) {
                m.sent.push(id);
            }
        }
        Ok(m)
    }

    /// Highest message ROWID: the cursor for incremental sync.
    pub fn max_rowid(&self) -> Result<i64> {
        self.conn
            .query_row("SELECT IFNULL(MAX(ROWID), 0) FROM messages", [], |r| {
                r.get(0)
            })
            .map_err(db)
    }

    /// Sender address ids the user sends from (senders found in Sent boxes).
    fn own_senders(&self, sent: &[i64]) -> Result<Vec<i64>> {
        if sent.is_empty() {
            return Ok(Vec::new());
        }
        let sql = format!(
            "SELECT DISTINCT sender FROM messages WHERE mailbox IN ({}) AND sender IS NOT NULL LIMIT 64",
            id_list(sent)
        );
        let mut st = self.conn.prepare(&sql).map_err(db)?;
        let rows = st.query_map([], |r| r.get::<_, i64>(0)).map_err(db)?;
        rows.collect::<std::result::Result<_, _>>().map_err(db)
    }

    /// Inbox messages with ROWID > `after`, newest first, at most `limit`.
    pub fn inbox(&self, after: i64, limit: usize) -> Result<Vec<MailItem>> {
        let boxes = self.mailboxes()?;
        if boxes.inbox.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let own = self.own_senders(&boxes.sent)?;
        let filter = format!("m.mailbox IN ({}) AND m.ROWID > ?1", id_list(&boxes.inbox));
        self.select(&filter, &own, Some(after), "DESC", limit)
    }

    /// All messages in a conversation (any mailbox), oldest first.
    pub fn thread(&self, thread_id: &str) -> Result<Vec<MailItem>> {
        if !self.schema.conversation {
            return Ok(Vec::new());
        }
        let cid: i64 = thread_id
            .parse()
            .map_err(|_| Error::Parse(format!("bad thread id: {thread_id}")))?;
        let boxes = self.mailboxes()?;
        let own = self.own_senders(&boxes.sent)?;
        let filter = format!("m.conversation_id = {cid}");
        let mut v = self.select(&filter, &own, None, "ASC", 500)?;
        // In a thread "needs reply" only makes sense for its newest message.
        let last = v.len().saturating_sub(1);
        for (i, m) in v.iter_mut().enumerate() {
            m.needs_reply &= i == last;
        }
        Ok(v)
    }

    /// Mailbox URL and summary for one message.
    pub fn locate(&self, rowid: i64) -> Result<Option<(String, Option<String>)>> {
        let summary = if self.schema.summary && self.schema.summaries_table {
            "(SELECT summary FROM summaries WHERE ROWID = m.summary)"
        } else {
            "NULL"
        };
        let sql = format!(
            "SELECT mb.url, {summary} FROM messages m JOIN mailboxes mb ON mb.ROWID = m.mailbox WHERE m.ROWID = ?1"
        );
        self.conn
            .query_row(&sql, [rowid], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()
            .map_err(db)
    }

    fn select(
        &self,
        filter: &str,
        own: &[i64],
        after: Option<i64>,
        order: &str,
        limit: usize,
    ) -> Result<Vec<MailItem>> {
        let s = &self.schema;
        let subject = if s.subjects_table {
            "su.subject"
        } else {
            "CAST(m.subject AS TEXT)"
        };
        let subject_join = if s.subjects_table {
            "LEFT JOIN subjects su ON su.ROWID = m.subject"
        } else {
            ""
        };
        let prefix = if s.subject_prefix {
            "m.subject_prefix"
        } else {
            "NULL"
        };
        let (summary, summary_join) = if s.summary && s.summaries_table {
            (
                "sm.summary",
                "LEFT JOIN summaries sm ON sm.ROWID = m.summary",
            )
        } else {
            ("NULL", "")
        };
        let read = if s.read { "m.read" } else { "1" };
        let flagged = if s.flagged { "m.flagged" } else { "0" };
        let conv = if s.conversation {
            "m.conversation_id"
        } else {
            "0"
        };
        let list = if s.list_id {
            "IFNULL(m.list_id_hash, 0)"
        } else {
            "0"
        };
        let not_deleted = if s.deleted { "AND m.deleted = 0" } else { "" };
        let own_list = id_list(own);
        let (own_last, own_join) = if s.conversation && !own.is_empty() {
            let deleted = if s.deleted { "AND deleted = 0" } else { "" };
            (
                "o.d",
                format!(
                    "LEFT JOIN (SELECT conversation_id AS cid, MAX(date_received) AS d FROM messages \
                     WHERE sender IN ({own_list}) AND conversation_id != 0 {deleted} \
                     GROUP BY conversation_id) o ON o.cid = m.conversation_id"
                ),
            )
        } else {
            ("NULL", String::new())
        };
        let sql = format!(
            "SELECT m.ROWID, {subject}, {prefix}, a.address, a.comment, {summary}, \
                    m.date_received, {read}, {flagged}, {conv}, mb.url, {own_last}, {list}, \
                    m.sender IN ({own_list}) \
             FROM messages m \
             JOIN mailboxes mb ON mb.ROWID = m.mailbox \
             LEFT JOIN addresses a ON a.ROWID = m.sender \
             {subject_join} {summary_join} {own_join} \
             WHERE {filter} {not_deleted} \
             ORDER BY m.date_received {order}, m.ROWID {order} \
             LIMIT {limit}"
        );
        let mut st = self.conn.prepare(&sql).map_err(db)?;
        let map = |r: &rusqlite::Row<'_>| -> rusqlite::Result<Row> {
            Ok(Row {
                rowid: r.get(0)?,
                subject: r.get(1)?,
                prefix: r.get(2)?,
                address: r.get(3)?,
                name: r.get(4)?,
                summary: r.get(5)?,
                date: r.get::<_, Option<i64>>(6)?.unwrap_or(0),
                read: r.get::<_, Option<i64>>(7)?.unwrap_or(1) != 0,
                flagged: r.get::<_, Option<i64>>(8)?.unwrap_or(0) != 0,
                conv: r.get::<_, Option<i64>>(9)?.unwrap_or(0),
                url: r.get(10)?,
                own_last: r.get(11)?,
                list: r.get::<_, Option<i64>>(12)?.unwrap_or(0) != 0,
                from_me: r.get::<_, Option<i64>>(13)?.unwrap_or(0) != 0,
            })
        };
        let rows = match after {
            Some(a) => st.query_map([a], map),
            None => st.query_map([], map),
        }
        .map_err(db)?;
        // Only newest-first listings can tell "latest in thread" row by row.
        let mut seen_threads = HashSet::new();
        let newest_first = order == "DESC";
        let mut out = Vec::with_capacity(limit.min(1024));
        for row in rows {
            let row = row.map_err(db)?;
            out.push(row.into_item(newest_first.then_some(&mut seen_threads)));
        }
        Ok(out)
    }
}

struct Row {
    rowid: i64,
    subject: Option<String>,
    prefix: Option<String>,
    address: Option<String>,
    name: Option<String>,
    summary: Option<String>,
    date: i64,
    read: bool,
    flagged: bool,
    conv: i64,
    url: String,
    own_last: Option<i64>,
    list: bool,
    from_me: bool,
}

impl Row {
    /// `seen` holds threads already emitted when rows arrive newest first, so
    /// the first row of a thread is its latest message; `None` skips the check.
    fn into_item(self, seen: Option<&mut HashSet<i64>>) -> MailItem {
        let latest_in_thread = self.conv == 0 || seen.is_none_or(|s| s.insert(self.conv));
        let replied_after = self.own_last.is_some_and(|d| d >= self.date);
        let needs_reply = latest_in_thread && !replied_after && !self.from_me && !self.list;
        let subject = match (self.prefix.as_deref(), self.subject) {
            (Some(p), Some(s)) if !p.is_empty() => format!("{p}{s}"),
            (_, Some(s)) => s,
            (_, None) => String::new(),
        };
        let addr = self.address.unwrap_or_default();
        let from_name = match self.name {
            Some(n) if !n.trim().is_empty() => n.trim().trim_matches('"').to_owned(),
            _ => addr.split('@').next().unwrap_or_default().to_owned(),
        };
        MailItem {
            id: self.rowid.to_string(),
            thread_id: (self.conv != 0).then(|| self.conv.to_string()),
            from_name,
            from_addr: addr,
            subject,
            snippet: text::snippet(self.summary.as_deref().unwrap_or(""), SNIPPET_CHARS),
            received: Utc.timestamp_opt(self.date, 0).single().unwrap_or_default(),
            unread: !self.read,
            flagged: self.flagged,
            needs_reply,
            mailbox: text::mailbox_name(&self.url),
        }
    }
}

fn db(e: rusqlite::Error) -> Error {
    Error::Storage(format!("Envelope Index: {e}"))
}

fn id_list(ids: &[i64]) -> String {
    if ids.is_empty() {
        return "NULL".into();
    }
    ids.iter().map(i64::to_string).collect::<Vec<_>>().join(",")
}

fn columns(conn: &Connection, table: &str) -> Result<HashSet<String>> {
    let mut st = conn
        .prepare(&format!("PRAGMA table_info({table})"))
        .map_err(db)?;
    let rows = st.query_map([], |r| r.get::<_, String>(1)).map_err(db)?;
    rows.collect::<std::result::Result<_, _>>().map_err(db)
}

fn tables(conn: &Connection) -> Result<HashSet<String>> {
    let mut st = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
        .map_err(db)?;
    let rows = st.query_map([], |r| r.get::<_, String>(0)).map_err(db)?;
    rows.collect::<std::result::Result<_, _>>().map_err(db)
}

fn sibling(p: &Path, suffix: &str) -> PathBuf {
    let mut s = p.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

/// A private temporary directory, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Result<Self> {
        static N: AtomicU64 = AtomicU64::new(0);
        let p = std::env::temp_dir().join(format!(
            "daily-mail-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700))?;
        }
        Ok(Self(p))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
