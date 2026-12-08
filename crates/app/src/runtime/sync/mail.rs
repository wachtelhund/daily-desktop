//! Mail sync task. Owner: dd-mail (source internals live in `crates/mail`).
//!
//! Streaming: the first run, and every [`FULL_EVERY`] after it, is a full
//! inbox refresh (`replace`; picks up read/flag changes and deletions). In
//! between, every [`INTERVAL`] only messages newer than the ROWID cursor are
//! fetched, `upsert`ed and merged into the list the UI shows. Errors (e.g.
//! missing Full Disk Access) leave the cursor and the cached list untouched
//! and become the source status.

use super::{Ctx, SyncTask};
use daily_core::{MailItem, MailSource, Result, SourceKind, SyncEvent};
use daily_mail::{FixtureMail, LocalMail, MailCursor};
use std::collections::HashSet;
use std::time::{Duration, Instant};

/// Newest inbox messages kept in sync.
pub const LIMIT: usize = 500;
/// Cadence of the cheap incremental check.
const INTERVAL: Duration = Duration::from_secs(30);
/// Cadence of the full refresh.
const FULL_EVERY: Duration = Duration::from_secs(600);

/// What the task needs from a mail source: a page of inbox messages newer
/// than `cursor` (all recent ones for `None`), newest first, plus the next
/// cursor.
pub(crate) trait Inbox: Send {
    fn fetch(
        &self,
        cursor: Option<MailCursor>,
        limit: usize,
    ) -> Result<(Vec<MailItem>, MailCursor)>;
}

impl Inbox for LocalMail {
    fn fetch(&self, c: Option<MailCursor>, limit: usize) -> Result<(Vec<MailItem>, MailCursor)> {
        self.recent_since(c, limit)
    }
}

impl Inbox for FixtureMail {
    fn fetch(&self, _: Option<MailCursor>, limit: usize) -> Result<(Vec<MailItem>, MailCursor)> {
        // No cursor: every fetch is a full result.
        Ok((self.recent(limit)?, MailCursor::default()))
    }
}

pub(crate) struct MailTask<S> {
    source: S,
    cursor: Option<MailCursor>,
    last_full: Option<Instant>,
    /// The inbox as last emitted (newest first).
    items: Vec<MailItem>,
}

pub fn task(fixtures: bool) -> Box<dyn SyncTask> {
    if fixtures {
        Box::new(MailTask::new(FixtureMail))
    } else {
        Box::new(MailTask::new(LocalMail::discover()))
    }
}

impl<S: Inbox> MailTask<S> {
    pub(crate) fn new(source: S) -> Self {
        Self {
            source,
            cursor: None,
            last_full: None,
            items: Vec::new(),
        }
    }

    fn full_due(&self) -> bool {
        self.cursor.is_none() || self.last_full.is_none_or(|t| t.elapsed() >= FULL_EVERY)
    }

    fn full(&mut self, ctx: &mut Ctx<'_>) -> Result<u32> {
        let (v, cursor) = self.source.fetch(None, LIMIT)?;
        ctx.store.put_mail(&v)?;
        self.items = v;
        self.cursor = Some(cursor);
        self.last_full = Some(Instant::now());
        (ctx.emit)(SyncEvent::Mail(self.items.clone()));
        Ok(self.items.len() as u32)
    }

    fn incremental(&mut self, ctx: &mut Ctx<'_>) -> Result<u32> {
        let (new, cursor) = self.source.fetch(self.cursor, LIMIT)?;
        if new.is_empty() {
            self.cursor = Some(cursor);
            return Ok(self.items.len() as u32);
        }
        let changed = merge(&mut self.items, new, LIMIT);
        ctx.store.upsert(&changed)?;
        self.cursor = Some(cursor);
        (ctx.emit)(SyncEvent::Mail(self.items.clone()));
        Ok(self.items.len() as u32)
    }
}

/// Merge `new` (newest first) into `items`. Older messages of a thread that
/// got a new message no longer need a reply. Returns every row that changed
/// (new ones and updated old ones) for the store.
fn merge(items: &mut Vec<MailItem>, new: Vec<MailItem>, limit: usize) -> Vec<MailItem> {
    let new_ids: HashSet<&str> = new.iter().map(|m| m.id.as_str()).collect();
    let threads: HashSet<&str> = new.iter().filter_map(|m| m.thread_id.as_deref()).collect();
    let mut changed = new.clone();
    let mut old: Vec<MailItem> = items
        .drain(..)
        .filter(|m| !new_ids.contains(m.id.as_str()))
        .collect();
    for m in &mut old {
        if m.needs_reply && m.thread_id.as_deref().is_some_and(|t| threads.contains(t)) {
            m.needs_reply = false;
            changed.push(m.clone());
        }
    }
    *items = new;
    items.extend(old);
    items.sort_by_key(|m| std::cmp::Reverse(m.received));
    items.truncate(limit);
    changed
}

impl<S: Inbox + 'static> SyncTask for MailTask<S> {
    fn kind(&self) -> SourceKind {
        SourceKind::Mail
    }

    fn interval(&self) -> Duration {
        INTERVAL
    }

    fn run(&mut self, ctx: &mut Ctx<'_>) -> Result<u32> {
        if self.full_due() {
            self.full(ctx)
        } else {
            self.incremental(ctx)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::set_source;
    use crate::runtime::sync::{SyncRequest, run_pass};
    use chrono::{TimeZone, Utc};
    use daily_core::{Error, Permission, SourceState};
    use daily_store::Store;
    use std::cell::RefCell;
    use std::sync::{Arc, Mutex};

    fn mail(id: i64, thread: &str, needs_reply: bool) -> MailItem {
        MailItem {
            id: id.to_string(),
            thread_id: Some(thread.into()),
            from_name: "Ada".into(),
            from_addr: "ada@example.com".into(),
            subject: format!("Subject {id}"),
            snippet: String::new(),
            received: Utc.timestamp_opt(1_765_000_000 + id * 60, 0).unwrap(),
            unread: true,
            flagged: false,
            needs_reply,
            mailbox: "INBOX".into(),
        }
    }

    type MakeErr = fn() -> Error;

    /// Fake store of rows keyed by ROWID, plus an optional forced error.
    #[derive(Clone, Default)]
    struct Fake {
        rows: Arc<Mutex<Vec<MailItem>>>,
        fail: Arc<Mutex<Option<MakeErr>>>,
        calls: Arc<Mutex<Vec<Option<i64>>>>,
    }

    impl Inbox for Fake {
        fn fetch(
            &self,
            c: Option<MailCursor>,
            limit: usize,
        ) -> Result<(Vec<MailItem>, MailCursor)> {
            self.calls.lock().unwrap().push(c.map(|c| c.0));
            if let Some(f) = *self.fail.lock().unwrap() {
                return Err(f());
            }
            let rows = self.rows.lock().unwrap();
            let after = c.map_or(0, |c| c.0);
            let max = rows.iter().map(|m| m.id.parse::<i64>().unwrap()).max();
            let mut v: Vec<_> = rows
                .iter()
                .filter(|m| m.id.parse::<i64>().unwrap() > after)
                .cloned()
                .collect();
            v.sort_by_key(|m| std::cmp::Reverse(m.received));
            v.truncate(limit);
            Ok((v, MailCursor(max.unwrap_or(after))))
        }
    }

    fn mail_status(store: &Store) -> daily_core::SourceStatus {
        store
            .source_statuses()
            .unwrap()
            .into_iter()
            .find(|s| s.kind == SourceKind::Mail)
            .unwrap()
    }

    #[test]
    fn full_then_incremental_store_first() {
        let fake = Fake::default();
        *fake.rows.lock().unwrap() = vec![mail(1, "a", true), mail(2, "b", true)];
        let mut store = Store::open_in_memory().unwrap();
        set_source(&store, SourceKind::Mail, true).unwrap();
        let mut task = MailTask::new(fake.clone());
        let events = RefCell::new(Vec::new());
        let emit = |e| events.borrow_mut().push(e);

        // 1st run: full refresh.
        assert_eq!(
            task.run(&mut Ctx {
                store: &mut store,
                emit: &emit
            })
            .unwrap(),
            2
        );
        assert_eq!(store.count(daily_store::Collection::Mail).unwrap(), 2);

        // Nothing new: no write, no event, cursor unchanged.
        assert_eq!(
            task.run(&mut Ctx {
                store: &mut store,
                emit: &emit
            })
            .unwrap(),
            2
        );
        assert_eq!(events.borrow().len(), 1);

        // A reply arrives in thread "a": upserted, merged, old one cleared.
        fake.rows.lock().unwrap().push(mail(3, "a", true));
        assert_eq!(
            task.run(&mut Ctx {
                store: &mut store,
                emit: &emit
            })
            .unwrap(),
            3
        );
        assert_eq!(*fake.calls.lock().unwrap(), [None, Some(2), Some(2)]);
        let ev = events.borrow();
        let SyncEvent::Mail(v) = ev.last().unwrap() else {
            panic!("expected mail event")
        };
        let ids: Vec<_> = v.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["3", "2", "1"]);
        assert!(v[0].needs_reply && v[1].needs_reply && !v[2].needs_reply);

        // The store saw the same thing (persisted before the event).
        let snap = store.load_snapshot().unwrap();
        assert_eq!(snap.mail.len(), 3);
        let old = snap.mail.iter().find(|m| m.id == "1").unwrap();
        assert!(!old.needs_reply);
    }

    #[test]
    fn permission_error_keeps_cache_and_reports_status() {
        let fake = Fake::default();
        *fake.rows.lock().unwrap() = vec![mail(1, "a", true)];
        let mut store = Store::open_in_memory().unwrap();
        set_source(&store, SourceKind::Mail, true).unwrap();
        let mut tasks: Vec<Box<dyn SyncTask>> = vec![Box::new(MailTask::new(fake.clone()))];
        run_pass(&mut store, &mut tasks, SyncRequest::All, &|_| {}).unwrap();
        assert_eq!(mail_status(&store).state, SourceState::Ok);

        *fake.fail.lock().unwrap() = Some(|| Error::PermissionDenied {
            permission: Permission::FullDiskAccess,
            binary: "Daily.app".into(),
        });
        run_pass(&mut store, &mut tasks, SyncRequest::All, &|_| {}).unwrap();
        assert_eq!(
            mail_status(&store).state,
            SourceState::PermissionNeeded {
                permission: Permission::FullDiskAccess,
                binary: "Daily.app".into()
            }
        );
        assert_eq!(store.load_snapshot().unwrap().mail.len(), 1, "cache kept");

        // Permission granted again: next run resumes from the same cursor.
        *fake.fail.lock().unwrap() = None;
        run_pass(&mut store, &mut tasks, SyncRequest::All, &|_| {}).unwrap();
        assert_eq!(mail_status(&store).state, SourceState::Ok);
        assert_eq!(*fake.calls.lock().unwrap(), [None, Some(1), Some(1)]);
    }

    #[test]
    fn missing_store_is_an_error_status() {
        let fake = Fake::default();
        *fake.fail.lock().unwrap() = Some(|| Error::NotConfigured(SourceKind::Mail));
        let mut store = Store::open_in_memory().unwrap();
        set_source(&store, SourceKind::Mail, true).unwrap();
        let mut tasks: Vec<Box<dyn SyncTask>> = vec![Box::new(MailTask::new(fake))];
        run_pass(&mut store, &mut tasks, SyncRequest::All, &|_| {}).unwrap();
        assert!(matches!(
            mail_status(&store).state,
            SourceState::Error { message } if message.contains("not configured")
        ));
    }

    #[test]
    fn merge_dedupes_sorts_and_bounds() {
        let mut items = vec![mail(2, "b", true), mail(1, "a", true)];
        let changed = merge(&mut items, vec![mail(3, "a", true), mail(2, "b", false)], 2);
        let ids: Vec<_> = items.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["3", "2"]);
        assert!(!items[1].needs_reply, "updated row wins");
        let ch: Vec<_> = changed.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ch, ["3", "2", "1"]);
    }

    #[test]
    fn fixtures_are_full_results() {
        let mut store = Store::open_in_memory().unwrap();
        let mut t = MailTask::new(FixtureMail);
        let n = t
            .run(&mut Ctx {
                store: &mut store,
                emit: &|_| {},
            })
            .unwrap();
        assert_eq!(n as usize, daily_core::fixtures::mail().len());
    }
}
