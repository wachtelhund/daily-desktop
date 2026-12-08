//! Background sync: one [`SyncTask`] per source, run by one scheduler thread.
//!
//! Integration seam: each source owns exactly one file here
//! (`mail.rs`, `calendar.rs`, `github.rs`, `ai.rs`) with a `task(fixtures)`
//! constructor. A source branch changes only its own file (plus its crate).
//!
//! Contract for a task's `run`:
//! 1. call the (blocking) source; never touch UI state;
//! 2. persist to `ctx.store` first (`replace` for full results, `upsert` for
//!    incremental batches);
//! 3. then `ctx.emit(SyncEvent::…)` so the UI patches its snapshot;
//! 4. return the item count. Errors become the source's status
//!    (`Error` / `PermissionNeeded` / `SetupNeeded`); cached data stays on screen.

mod ai;
mod calendar;
mod github;
mod mail;

use chrono::Utc;
use daily_core::{Error, Result, SourceKind, SourceState, SyncEvent};
use daily_store::{Changes, Store};
use std::collections::HashMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

/// Which sources to sync now (from the CLI, the agent or the UI).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncRequest {
    All,
    One(SourceKind),
}

/// What a task gets for one run.
pub struct Ctx<'a> {
    pub store: &'a mut Store,
    pub emit: &'a dyn Fn(SyncEvent),
}

pub trait SyncTask: Send {
    fn kind(&self) -> SourceKind;
    /// Background cadence while the app runs.
    fn interval(&self) -> Duration;
    /// Cheap check before a *scheduled* run (forced runs skip it); e.g. AI
    /// only runs when its inputs changed.
    fn wants_run(&mut self) -> bool {
        true
    }
    /// One sync. See the module docs for the contract.
    fn run(&mut self, ctx: &mut Ctx<'_>) -> Result<u32>;
}

/// All tasks, in run order (AI last: it reads what the others wrote).
/// `changes` lets tasks react to writes (the AI task listens for new input).
pub fn tasks(fixtures: bool, changes: Option<&Changes>) -> Vec<Box<dyn SyncTask>> {
    vec![
        mail::task(fixtures),
        calendar::task(fixtures),
        github::task(fixtures),
        ai::task(fixtures, changes),
    ]
}

fn state_for(e: &Error) -> SourceState {
    let mut s = SourceState::from_error(e);
    // Stored and printed: never keep an absolute home path in it.
    if let SourceState::PermissionNeeded { binary, .. } = &mut s
        && let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty())
    {
        *binary = binary.replace(&*home.to_string_lossy(), "~");
    }
    s
}

/// Run one task if its source is enabled; persist and emit its status.
fn run_task(store: &mut Store, task: &mut dyn SyncTask, emit: &dyn Fn(SyncEvent)) -> Result<()> {
    let Some(mut status) = store
        .source_statuses()?
        .into_iter()
        .find(|s| s.kind == task.kind() && s.enabled)
    else {
        return Ok(());
    };
    status.state = SourceState::Syncing;
    emit(SyncEvent::SourceStatus(status.clone()));
    let outcome = task.run(&mut Ctx { store, emit });
    match outcome {
        Ok(n) => {
            status.state = SourceState::Ok;
            status.item_count = n;
            status.last_sync = Some(Utc::now());
        }
        Err(e) => status.state = state_for(&e),
    }
    store.put_source_status(&status)?;
    emit(SyncEvent::SourceStatus(status));
    Ok(())
}

/// One pass over the requested sources (used by the CLI when the app is not
/// running, and by tests). Forced: `wants_run` is not consulted.
pub fn run_pass(
    store: &mut Store,
    tasks: &mut [Box<dyn SyncTask>],
    req: SyncRequest,
    emit: &dyn Fn(SyncEvent),
) -> Result<()> {
    for t in tasks.iter_mut() {
        if req == SyncRequest::All || req == SyncRequest::One(t.kind()) {
            run_task(store, t.as_mut(), emit)?;
        }
    }
    Ok(())
}

/// The scheduler loop (runs on the `daily-sync` thread until `requests` closes).
/// Every task is due at start; afterwards each runs on its own interval or
/// when requested. Requests that pile up during a pass are coalesced.
pub fn run_scheduler(
    store: &mut Store,
    mut tasks: Vec<Box<dyn SyncTask>>,
    requests: &Receiver<SyncRequest>,
    emit: &dyn Fn(SyncEvent),
) {
    let start = Instant::now();
    let mut due: HashMap<SourceKind, Instant> = tasks.iter().map(|t| (t.kind(), start)).collect();
    let mut forced: Vec<SourceKind> = Vec::new();
    loop {
        let now = Instant::now();
        for t in tasks.iter_mut() {
            let k = t.kind();
            let is_forced = forced.contains(&k);
            if is_forced || (due[&k] <= now && t.wants_run()) {
                let _ = run_task(store, t.as_mut(), emit);
            }
            if is_forced || due[&k] <= now {
                due.insert(k, Instant::now() + t.interval());
            }
        }
        forced.clear();
        let next = due
            .values()
            .min()
            .copied()
            .unwrap_or(now + Duration::from_secs(60));
        let wait = next.saturating_duration_since(Instant::now());
        let mut push = |r: SyncRequest| match r {
            SyncRequest::All => forced.extend(tasks.iter().map(|t| t.kind())),
            SyncRequest::One(k) => forced.push(k),
        };
        match requests.recv_timeout(wait) {
            Ok(r) => {
                push(r);
                while let Ok(r) = requests.try_recv() {
                    push(r);
                }
                forced.sort_by_key(|k| *k as u8);
                forced.dedup();
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::set_source;
    use daily_core::fixtures;
    use std::cell::RefCell;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    #[test]
    fn pass_runs_only_enabled_sources() {
        let mut store = Store::open_in_memory().unwrap();
        set_source(&store, SourceKind::Github, true).unwrap();
        let events = RefCell::new(Vec::new());
        run_pass(&mut store, &mut tasks(true, None), SyncRequest::All, &|e| {
            events.borrow_mut().push(e)
        })
        .unwrap();
        let snap = store
            .load_snapshot_at(fixtures::now(), &Default::default())
            .unwrap();
        assert!(snap.mail.is_empty());
        assert_eq!(snap.pull_requests.len(), fixtures::pull_requests().len());
        let gh = snap
            .sources
            .iter()
            .find(|s| s.kind == SourceKind::Github)
            .unwrap();
        assert_eq!(gh.state, SourceState::Ok);
        assert!(
            events
                .borrow()
                .iter()
                .any(|e| matches!(e, SyncEvent::PullRequests(_)))
        );
    }

    #[test]
    fn ai_writes_insights_and_brief() {
        let mut store = Store::open_in_memory().unwrap();
        for k in SourceKind::ALL {
            set_source(&store, k, true).unwrap();
        }
        run_pass(
            &mut store,
            &mut tasks(true, None),
            SyncRequest::All,
            &|_| {},
        )
        .unwrap();
        let snap = store
            .load_snapshot_at(fixtures::now(), &Default::default())
            .unwrap();
        assert!(!snap.mail.is_empty());
        assert!(snap.brief.is_some());
        assert!(!snap.insights.is_empty());
    }

    #[test]
    fn failing_source_reports_error_state() {
        let mut store = Store::open_in_memory().unwrap();
        set_source(&store, SourceKind::Calendar, true).unwrap();
        // Real calendar stub (EventKit not wired yet) -> error status, no panic.
        run_pass(
            &mut store,
            &mut tasks(false, None),
            SyncRequest::One(SourceKind::Calendar),
            &|_| {},
        )
        .unwrap();
        let cal = store
            .source_statuses()
            .unwrap()
            .into_iter()
            .find(|s| s.kind == SourceKind::Calendar)
            .unwrap();
        assert!(matches!(cal.state, SourceState::Error { .. }));
    }

    struct Counting {
        kind: SourceKind,
        runs: Arc<AtomicU32>,
        wants: bool,
    }

    impl SyncTask for Counting {
        fn kind(&self) -> SourceKind {
            self.kind
        }
        fn interval(&self) -> Duration {
            Duration::from_secs(3600)
        }
        fn wants_run(&mut self) -> bool {
            self.wants
        }
        fn run(&mut self, _: &mut Ctx<'_>) -> Result<u32> {
            self.runs.fetch_add(1, Ordering::SeqCst);
            Ok(0)
        }
    }

    #[test]
    fn scheduler_runs_due_then_requested_and_respects_wants_run() {
        let mut store = Store::open_in_memory().unwrap();
        set_source(&store, SourceKind::Mail, true).unwrap();
        set_source(&store, SourceKind::Ai, true).unwrap();
        let mail = Arc::new(AtomicU32::new(0));
        let ai = Arc::new(AtomicU32::new(0));
        let tasks: Vec<Box<dyn SyncTask>> = vec![
            Box::new(Counting {
                kind: SourceKind::Mail,
                runs: mail.clone(),
                wants: true,
            }),
            Box::new(Counting {
                kind: SourceKind::Ai,
                runs: ai.clone(),
                wants: false,
            }),
        ];
        let (tx, rx) = std::sync::mpsc::channel();
        // Two requests for the same source coalesce into one run; then close.
        tx.send(SyncRequest::One(SourceKind::Mail)).unwrap();
        tx.send(SyncRequest::One(SourceKind::Mail)).unwrap();
        tx.send(SyncRequest::One(SourceKind::Ai)).unwrap();
        drop(tx);
        run_scheduler(&mut store, tasks, &rx, &|_| {});
        // Mail: initial due run + one coalesced forced run.
        assert_eq!(mail.load(Ordering::SeqCst), 2);
        // AI: scheduled run skipped (wants_run = false); forced run executes.
        assert_eq!(ai.load(Ordering::SeqCst), 1);
    }
}
