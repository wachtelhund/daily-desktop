//! Tests against a tiny fabricated Mail store (Envelope Index + .emlx) built
//! in a temporary directory. No real mailbox is ever touched.

use super::*;
use rusqlite::Connection;

const T: i64 = 1_765_000_000;

struct Fake {
    home: PathBuf,
}

impl Fake {
    fn index(&self) -> PathBuf {
        self.home.join("Library/Mail/V10/MailData/Envelope Index")
    }
    fn vroot(&self) -> PathBuf {
        self.home.join("Library/Mail/V10")
    }
    fn mail(&self) -> LocalMail {
        LocalMail {
            home: self.home.clone(),
            envelope_index: None,
            applescript_fallback: false,
        }
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.home);
    }
}

fn emlx(rfc822: &str) -> Vec<u8> {
    let mut v = format!("{}\n", rfc822.len()).into_bytes();
    v.extend_from_slice(rfc822.as_bytes());
    v.extend_from_slice(b"<?xml version=\"1.0\"?>\n<plist version=\"1.0\"><dict/></plist>\n");
    v
}

fn write(p: PathBuf, data: &[u8]) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, data).unwrap();
}

const SCHEMA: &str = "
CREATE TABLE mailboxes (ROWID INTEGER PRIMARY KEY, url TEXT UNIQUE);
CREATE TABLE subjects (ROWID INTEGER PRIMARY KEY, subject TEXT);
CREATE TABLE addresses (ROWID INTEGER PRIMARY KEY, address TEXT, comment TEXT);
CREATE TABLE summaries (ROWID INTEGER PRIMARY KEY, summary TEXT);
CREATE TABLE messages (
  ROWID INTEGER PRIMARY KEY, message_id INTEGER, sender INTEGER, subject_prefix TEXT,
  subject INTEGER, summary INTEGER, date_sent INTEGER, date_received INTEGER,
  mailbox INTEGER, flags INTEGER, read INTEGER, flagged INTEGER, deleted INTEGER,
  conversation_id INTEGER, list_id_hash INTEGER);
INSERT INTO mailboxes VALUES
  (1, 'imap://ACCT-A/INBOX'), (2, 'imap://ACCT-A/Sent%20Messages'),
  (3, 'imap://ACCT-A/Archive'), (4, 'ews://ACCT-B/Inkorgen'); -- english-check: allow-swedish-fixture (Swedish Mail mailbox name)
INSERT INTO addresses VALUES
  (1, 'me@example.com', 'Me'), (2, 'ada@example.com', 'Ada Lind'),
  (3, 'news@example.com', 'Newsletter'), (4, 'bob@example.org', NULL);
INSERT INTO subjects VALUES (1, 'Lunch on Friday?'), (2, 'Weekly news'),
  (3, 'Invoice'), (4, 'Quote'), (5, 'Archived'), (6, 'Meeting');
INSERT INTO summaries VALUES (1, 'Hi!   Shall we meet
on Friday?'), (2, 'New this week');
";

/// (rowid, sender, prefix, subject, summary, date, mailbox, read, flagged, deleted, conv, list)
type MsgRow = (
    i64,
    i64,
    &'static str,
    i64,
    Option<i64>,
    i64,
    i64,
    i64,
    i64,
    i64,
    i64,
    i64,
);

/// Build the fake store.
fn fake(name: &str) -> Fake {
    let home =
        std::env::temp_dir().join(format!("daily-mail-fixture-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let f = Fake { home };
    std::fs::create_dir_all(f.index().parent().unwrap()).unwrap();
    let c = Connection::open(f.index()).unwrap();
    c.execute_batch(SCHEMA).unwrap();
    let rows: &[MsgRow] = &[
        (10, 2, "", 1, Some(1), T, 1, 0, 0, 0, 100, 0),
        (11, 1, "Re: ", 1, None, T + 100, 2, 1, 0, 0, 100, 0),
        (12, 2, "Re: ", 1, None, T + 200, 1, 0, 0, 0, 100, 0),
        (13, 3, "", 2, Some(2), T + 300, 4, 0, 0, 0, 101, 77),
        (14, 4, "", 3, None, T + 400, 1, 1, 1, 1, 102, 0),
        (15, 4, "", 4, None, T + 50, 1, 1, 0, 0, 103, 0),
        (16, 1, "Re: ", 4, None, T + 60, 2, 1, 0, 0, 103, 0),
        (17, 2, "", 5, None, T + 500, 3, 0, 0, 0, 105, 0),
        (1500, 4, "", 6, None, T + 600, 1, 0, 1, 0, 104, 0),
    ];
    for r in rows {
        c.execute(
            "INSERT INTO messages (ROWID, sender, subject_prefix, subject, summary, date_received,
               mailbox, read, flagged, deleted, conversation_id, list_id_hash)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            rusqlite::params![r.0, r.1, r.2, r.3, r.4, r.5, r.6, r.7, r.8, r.9, r.10, r.11],
        )
        .unwrap();
    }
    drop(c);

    let inbox = f.vroot().join("ACCT-A/INBOX.mbox/STORE-1/Data");
    write(
        inbox.join("Messages/12.emlx"),
        &emlx(
            "From: Ada Lind <ada@example.com>\r\nSubject: Re: Lunch\r\n\
             Content-Type: text/plain; charset=utf-8\r\n\r\nFriday works!\r\n\r\n\r\n/Ada\r\n",
        ),
    );
    write(
        inbox.join("1/Messages/1500.partial.emlx"),
        &emlx(
            "From: bob@example.org\r\nSubject: Meeting\r\nContent-Type: text/html\r\n\r\n\
             <html><body><p>Meet <b>at 10</b>?</p></body></html>\r\n",
        ),
    );
    // Off the computed path: found by the bounded walk.
    write(
        f.vroot().join("ACCT-B/Inkorgen.mbox/old/layout/13.emlx"), // english-check: allow-swedish-fixture (Swedish Mail mailbox name)
        &emlx("Subject: N\r\n\r\nNews in text\r\n"),
    );
    f
}

fn ids(v: &[MailItem]) -> Vec<&str> {
    v.iter().map(|m| m.id.as_str()).collect()
}

#[test]
fn fixture_recent_is_sorted_and_limited() {
    let v = FixtureMail.recent(2).unwrap();
    assert_eq!(v.len(), 2);
    assert!(v[0].received >= v[1].received);
    assert!(FixtureMail.body(&v[0].id).is_ok());
}

#[test]
fn finds_newest_envelope_index() {
    let home = std::env::temp_dir().join(format!("daily-mail-test-{}", std::process::id()));
    for v in ["V9", "V10", "Vx"] {
        let d = home.join("Library/Mail").join(v).join("MailData");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("Envelope Index"), b"").unwrap();
    }
    let p = find_envelope_index(&home).unwrap();
    assert!(p.to_string_lossy().contains("/V10/"));
    let _ = std::fs::remove_dir_all(home);
}

#[test]
fn missing_store_is_setup_needed() {
    let m = LocalMail {
        home: std::env::temp_dir().join("daily-mail-no-such-home"),
        envelope_index: None,
        applescript_fallback: false,
    };
    assert!(matches!(
        m.recent(10),
        Err(Error::SetupNeeded { ref tool, .. }) if tool == "mail"
    ));
}

#[test]
fn lists_inbox_newest_first() {
    let f = fake("list");
    let v = f.mail().recent(50).unwrap();
    // 14 is deleted, 11/16 are in Sent, 17 is archived.
    assert_eq!(ids(&v), ["1500", "13", "12", "15", "10"]);

    let m12 = &v[2];
    assert_eq!(m12.subject, "Re: Lunch on Friday?");
    assert_eq!(m12.from_name, "Ada Lind");
    assert_eq!(m12.from_addr, "ada@example.com");
    assert_eq!(m12.thread_id.as_deref(), Some("100"));
    assert_eq!(m12.received.timestamp(), T + 200);
    assert!(m12.unread && !m12.flagged);
    assert_eq!(m12.mailbox, "INBOX");

    assert_eq!(v[4].snippet, "Hi! Shall we meet on Friday?");
    assert_eq!(v[1].mailbox, "Inkorgen"); // english-check: allow-swedish-fixture (Swedish Mail mailbox name)
    assert_eq!(v[0].from_name, "bob");
    assert!(v[0].flagged);
    assert!(!v[3].unread);

    assert_eq!(ids(&f.mail().recent(2).unwrap()), ["1500", "13"]);
}

#[test]
fn needs_reply_heuristic() {
    let f = fake("reply");
    let v = f.mail().recent(50).unwrap();
    let nr = |id: &str| v.iter().find(|m| m.id == id).unwrap().needs_reply;
    assert!(nr("12"), "latest inbound after my reply");
    assert!(!nr("10"), "older message in the same thread");
    assert!(!nr("13"), "mailing list");
    assert!(!nr("15"), "already replied");
    assert!(nr("1500"));
}

#[test]
fn incremental_by_rowid() {
    let f = fake("incr");
    let m = f.mail();
    let (all, cur) = m.recent_since(None, 50).unwrap();
    assert_eq!(all.len(), 5);
    assert_eq!(cur, MailCursor(1500));
    let (new, cur2) = m.recent_since(Some(MailCursor(13)), 50).unwrap();
    assert_eq!(ids(&new), ["1500", "15"]);
    assert_eq!(cur2, MailCursor(1500));
    let (none, cur3) = m.recent_since(Some(cur2), 50).unwrap();
    assert!(none.is_empty());
    assert_eq!(cur3, cur2);
}

#[test]
fn sees_mail_still_in_the_wal() {
    let f = fake("wal");
    let w = Connection::open(f.index()).unwrap();
    w.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
        .unwrap();
    w.execute(
        "INSERT INTO messages (ROWID, sender, subject, date_received, mailbox, read, flagged,
           deleted, conversation_id, list_id_hash) VALUES (1600, 2, 3, ?1, 1, 0, 0, 0, 106, 0)",
        [T + 700],
    )
    .unwrap();
    // The writer stays open, like Mail, so the row lives only in the WAL.
    assert!(sibling_exists(&f.index(), "-wal"));
    let v = f.mail().recent(1).unwrap();
    assert_eq!(ids(&v), ["1600"]);
    assert_eq!(v[0].subject, "Invoice");
    drop(w);
}

fn sibling_exists(p: &Path, suffix: &str) -> bool {
    let mut s = p.as_os_str().to_owned();
    s.push(suffix);
    Path::new(&s).is_file()
}

#[test]
fn threads_oldest_first() {
    let f = fake("thread");
    let t = f.mail().thread("100").unwrap();
    assert_eq!(ids(&t), ["10", "11", "12"]);
    assert_eq!(t[1].mailbox, "Sent Messages");
    assert_eq!(
        t.iter().map(|m| m.needs_reply).collect::<Vec<_>>(),
        [false, false, true]
    );
    assert!(f.mail().thread("x").is_err());
}

#[test]
fn bodies_from_emlx() {
    let f = fake("body");
    let m = f.mail();
    assert_eq!(m.body("12").unwrap(), "Friday works!\n\n/Ada");
    assert_eq!(m.body("1500").unwrap(), "Meet at 10?");
    assert_eq!(m.body("13").unwrap(), "News in text");
    // Not downloaded: falls back to Mail's stored summary.
    assert_eq!(m.body("10").unwrap(), "Hi!   Shall we meet\non Friday?");
    assert!(matches!(m.body("999"), Err(Error::Parse(_))));
    assert!(matches!(m.body("abc"), Err(Error::Parse(_))));
}

#[test]
fn explicit_index_path() {
    let f = fake("explicit");
    let m = LocalMail::at(f.index());
    assert_eq!(m.recent(50).unwrap().len(), 5);
    assert_eq!(m.body("12").unwrap(), "Friday works!\n\n/Ada");
}

#[cfg(unix)]
#[test]
fn unreadable_store_needs_full_disk_access() {
    use std::os::unix::fs::PermissionsExt;
    let f = fake("perm");
    let mail_dir = f.home.join("Library/Mail");
    std::fs::set_permissions(&mail_dir, std::fs::Permissions::from_mode(0o000)).unwrap();
    let readable = std::fs::read_dir(&mail_dir).is_ok(); // true when run as root
    let r = f.mail().recent(10);
    let b = f.mail().body("12");
    std::fs::set_permissions(&mail_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    if readable {
        return;
    }
    for e in [r.unwrap_err(), b.unwrap_err()] {
        match e {
            Error::PermissionDenied { permission, binary } => {
                assert_eq!(permission, Permission::FullDiskAccess);
                assert!(!binary.is_empty());
            }
            other => panic!("expected PermissionDenied, got {other:?}"),
        }
    }
}

#[test]
fn old_schema_without_optional_columns() {
    let home = std::env::temp_dir().join(format!("daily-mail-old-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let idx = home.join("Envelope Index");
    let c = Connection::open(&idx).unwrap();
    c.execute_batch(
        "CREATE TABLE mailboxes (ROWID INTEGER PRIMARY KEY, url TEXT);
         CREATE TABLE addresses (ROWID INTEGER PRIMARY KEY, address TEXT, comment TEXT);
         CREATE TABLE messages (ROWID INTEGER PRIMARY KEY, sender INTEGER, subject TEXT,
           date_received INTEGER, mailbox INTEGER);
         INSERT INTO mailboxes VALUES (1, 'imap://X/INBOX');
         INSERT INTO addresses VALUES (1, 'x@example.com', '');
         INSERT INTO messages VALUES (1, 1, 'Old', 1700000000, 1);",
    )
    .unwrap();
    drop(c);
    let v = LocalMail::at(idx).recent(5).unwrap();
    let _ = std::fs::remove_dir_all(&home);
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].subject, "Old");
    assert_eq!(v[0].from_name, "x");
    assert!(!v[0].unread && v[0].thread_id.is_none() && v[0].needs_reply);
}
