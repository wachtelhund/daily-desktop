//! Calendar sync task. Owner: dd-cal (EventKit lives in `crates/calendar`).
//!
//! Live updates: the task subscribes to EventKit's change stream
//! (`EKEventStoreChangedNotification`, also sent when access is granted) and
//! the scheduler polls it every [`POLL`]: a calendar edit shows up within a few
//! seconds, and an idle check costs one `try_recv`. Without changes it still
//! re-syncs every [`FULL_EVERY`], so the window keeps moving with the clock.
//!
//! Permission: while Calendar access is undetermined the first run starts the
//! system prompt in the background and returns `PermissionDenied` (status
//! `PermissionNeeded`); the grant fires a change, which triggers the next run.

use super::{Ctx, SyncTask};
use chrono::Duration as Dur;
use daily_calendar::Changes;
use daily_core::{CalendarSource, Result, SourceKind, SyncEvent, Window};
use std::time::{Duration, Instant};

/// Synced range: from local midnight today, this many days ahead.
pub const DAYS_AHEAD: i64 = 14;
/// How often the scheduler checks the change stream.
pub const POLL: Duration = Duration::from_secs(3);
/// Re-sync at least this often even without changes.
pub const FULL_EVERY: Duration = Duration::from_secs(300);

type Subscribe = Box<dyn Fn() -> Changes + Send>;

struct CalendarTask {
    source: Box<dyn CalendarSource>,
    /// Opens the change stream; `None` for sources without one (fixtures).
    subscribe: Option<Subscribe>,
    changes: Option<Changes>,
    last_run: Option<Instant>,
}

pub fn task(fixtures: bool) -> Box<dyn SyncTask> {
    if fixtures {
        return Box::new(CalendarTask::new(
            Box::new(daily_calendar::FixtureCalendar),
            None,
        ));
    }
    real_task()
}

#[cfg(target_os = "macos")]
fn real_task() -> Box<dyn SyncTask> {
    use daily_calendar::{EventBackend, EventKitCalendar};
    Box::new(CalendarTask::new(
        Box::new(EventKitCalendar),
        Some(Box::new(|| EventKitCalendar.subscribe())),
    ))
}

#[cfg(not(target_os = "macos"))]
fn real_task() -> Box<dyn SyncTask> {
    Box::new(CalendarTask::new(
        Box::new(daily_calendar::EventKitCalendar),
        None,
    ))
}

impl CalendarTask {
    fn new(source: Box<dyn CalendarSource>, subscribe: Option<Subscribe>) -> Self {
        Self {
            source,
            subscribe,
            changes: None,
            last_run: None,
        }
    }

    /// Drain the change stream; `true` if anything changed since last check.
    fn changed(&mut self) -> bool {
        if self.changes.is_none() {
            // Subscribed lazily, by the scheduler only: a one-shot CLI pass
            // (`run_pass`) never starts the EventKit observer.
            self.changes = self.subscribe.as_ref().map(|f| f());
        }
        self.changes.as_ref().is_some_and(Changes::take)
    }
}

impl SyncTask for CalendarTask {
    fn kind(&self) -> SourceKind {
        SourceKind::Calendar
    }

    /// Checked often when a change stream exists; `wants_run` makes most checks free.
    fn interval(&self) -> Duration {
        if self.subscribe.is_some() {
            POLL
        } else {
            FULL_EVERY
        }
    }

    fn wants_run(&mut self) -> bool {
        // Always drain, so a change that arrives with a full re-sync is not
        // counted again on the next poll.
        let changed = self.changed();
        changed || self.last_run.is_none_or(|t| t.elapsed() >= FULL_EVERY)
    }

    fn run(&mut self, ctx: &mut Ctx<'_>) -> Result<u32> {
        self.last_run = Some(Instant::now());
        let today = daily_calendar::today_and_tomorrow(chrono::Local::now());
        let w = Window {
            from: today.from - Dur::days(1),
            to: today.from + Dur::days(DAYS_AHEAD),
        };
        let v = self.source.events(w)?;
        ctx.store.put_events(&v)?;
        let n = v.len() as u32;
        (ctx.emit)(SyncEvent::Events(v));
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::set_source;
    use crate::runtime::sync::{SyncRequest, run_pass};
    use daily_calendar::{Access, EventBackend, MemoryCalendar};
    use daily_core::{Permission, SourceState};
    use daily_store::Store;
    use std::sync::Arc;

    /// Never the real calendar in tests: an in-memory store behind an `Arc`
    /// so the test can change it while the task holds it.
    struct Shared(Arc<MemoryCalendar>);

    impl CalendarSource for Shared {
        fn events(&self, w: Window) -> Result<Vec<daily_core::CalendarEvent>> {
            self.0.events(w)
        }
    }

    fn memory_task(cal: &Arc<MemoryCalendar>) -> CalendarTask {
        let watch = cal.clone();
        CalendarTask::new(
            Box::new(Shared(cal.clone())),
            Some(Box::new(move || watch.subscribe())),
        )
    }

    fn calendar_state(store: &Store) -> SourceState {
        store
            .source_statuses()
            .unwrap()
            .into_iter()
            .find(|s| s.kind == SourceKind::Calendar)
            .unwrap()
            .state
    }

    #[test]
    fn denied_calendar_reports_needs_permission() {
        let mut store = Store::open_in_memory().unwrap();
        set_source(&store, SourceKind::Calendar, true).unwrap();
        let cal = Arc::new(MemoryCalendar::with_fixtures());
        cal.set_access(Access::Denied);
        let mut tasks: Vec<Box<dyn SyncTask>> = vec![Box::new(memory_task(&cal))];
        run_pass(
            &mut store,
            &mut tasks,
            SyncRequest::One(SourceKind::Calendar),
            &|_| {},
        )
        .unwrap();
        assert!(matches!(
            calendar_state(&store),
            SourceState::PermissionNeeded {
                permission: Permission::Calendar,
                ..
            }
        ));
    }

    #[test]
    fn grant_and_edits_trigger_a_run() {
        let cal = Arc::new(MemoryCalendar::with_fixtures());
        cal.set_access(Access::NotDetermined);
        let mut t = memory_task(&cal);
        assert_eq!(t.interval(), POLL);
        // First check: never ran -> run. It prompts and fails meanwhile.
        assert!(t.wants_run());
        let mut store = Store::open_in_memory().unwrap();
        assert!(
            t.run(&mut Ctx {
                store: &mut store,
                emit: &|_| {}
            })
            .is_err()
        );
        assert_eq!(cal.access_requests(), 1);
        // The simulated prompt granted access and signalled a change.
        assert!(t.wants_run(), "grant triggers a re-sync");
        t.run(&mut Ctx {
            store: &mut store,
            emit: &|_| {},
        })
        .unwrap();
        assert!(!t.wants_run(), "quiet store: no run before FULL_EVERY");
        cal.clear_events();
        assert!(t.wants_run(), "calendar edit triggers a re-sync");
    }

    #[test]
    fn fixtures_have_no_stream_and_full_interval() {
        let t = task(true);
        assert_eq!(t.interval(), FULL_EVERY);
    }
}
