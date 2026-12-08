//! AI task: prioritises mail and writes the brief through `claude -p`
//! (`crates/ai`). Owner: dd-ai.
//!
//! - **Never blocks the scheduler** in the app: with a change feed (the running
//!   app) jobs go to a [`daily_ai::AiRunner`] on its own threads; `run` only
//!   submits and, on later cheap passes, persists finished results (store
//!   first, then the UI event). Without one (`daily sync` from the CLI when the
//!   app is not running) jobs run inline so the one-shot pass has results.
//! - **Incremental**: only mail without an insight is prioritised (newest and
//!   needs-reply first, [`PRIORITIZE_MAX`] per run; the rest follows on the
//!   next passes). The brief is regenerated when its inputs changed, at most
//!   every [`BRIEF_MIN_AGE`].
//! - Runs only when inputs changed (mail, events, PRs, issues), so an idle day
//!   costs no `claude` calls. Its own writes do not re-trigger it.
//! - Matters first: once the user's agent has pushed matters (the "Ongoing"
//!   home), the agent owns the matter-level view, so this task no longer
//!   generates the local brief (text + matter-level priorities). Per-item
//!   badges and insights continue; they serve the Sources views.
//! - A missing or logged-out `claude` becomes the source status
//!   the source state `setup_needed` (tool `claude`, with a one-line fix),
//!   which `daily status` shows to the agent.
//! - Answers are cached in the store's kv table, a few per job kind (bounded).

use super::{Ctx, SyncTask};
use chrono::{DateTime, Utc};
use daily_ai::{
    AiCache, AiError, AiRunner, ClaudeCli, Context, FixtureAi, Job, JobEvent, JobHandle, JobOutput,
    RunCtl,
};
use daily_ai::{event_inputs, mail_inputs};
use daily_core::{Error, ItemRef, MailItem, Result, Snapshot, SourceKind, SyncEvent};
use daily_store::{Change, Changes, Collection, Store};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Mail sent to prioritisation per run.
pub const PRIORITIZE_MAX: usize = 20;
/// The brief is not regenerated more often than this.
pub const BRIEF_MIN_AGE: chrono::TimeDelta = chrono::TimeDelta::minutes(10);
/// Defaults when `DAILY_AI_MODEL` / `DAILY_AI_FAST_MODEL` are unset.
pub const DEFAULT_MODEL: &str = "sonnet";
pub const DEFAULT_FAST_MODEL: &str = "haiku";
/// Concurrent `claude` processes in the app.
const CONCURRENCY: usize = 2;
const IDLE_INTERVAL: Duration = Duration::from_secs(60);
/// How often finished background jobs are collected.
const POLL_INTERVAL: Duration = Duration::from_secs(1);
/// Source status message when the CLI is missing or not logged in.
pub const SETUP_HINT: &str =
    "install Claude Code, run `claude` once and sign in, then run `daily sync ai`";
/// Cached answers kept per job kind.
const CACHE_PER_JOB: usize = 16;

enum Engine {
    Fixture,
    /// Inline (CLI one-shot pass, tests).
    Blocking(ClaudeCli),
    /// Background queue (the app).
    Background(AiRunner),
}

struct Pending {
    handle: JobHandle,
    outcome: Option<std::result::Result<JobOutput, AiError>>,
}

struct AiTask {
    engine: Engine,
    changes: Option<Receiver<Change>>,
    /// Inputs changed since the last plan.
    input_dirty: bool,
    /// The brief should be regenerated once it is old enough.
    brief_stale: bool,
    last_brief: Option<DateTime<Utc>>,
    /// More unprioritised mail is waiting for the next batch.
    more_mail: bool,
    pending: Vec<Pending>,
    /// Agent matters exist: no local brief (see the module docs).
    matters: bool,
    matters_probe: MattersProbe,
}

/// Do agent-pushed matters exist? Checked once per run, on the sync thread.
type MattersProbe = Box<dyn Fn(&Store) -> bool + Send>;

/// Any agent-pushed matter in the store (done ones included: while the agent
/// keeps a matter list, it owns the home view). Errors count as "none".
fn matters_present(store: &Store) -> bool {
    store.count(Collection::Matters).is_ok_and(|n| n > 0)
}

pub fn task(fixtures: bool, changes: Option<&Changes>) -> Box<dyn SyncTask> {
    let engine = if fixtures {
        Engine::Fixture
    } else {
        let cli = claude_cli().with_cache(Arc::new(StoreCache::default()));
        if changes.is_some() {
            Engine::Background(AiRunner::new(cli, CONCURRENCY, None))
        } else {
            Engine::Blocking(cli)
        }
    };
    Box::new(AiTask::new(engine, changes))
}

/// The real CLI with Daily's model defaults (env vars win).
pub(crate) fn claude_cli() -> ClaudeCli {
    let mut cli = ClaudeCli::default();
    cli.model.get_or_insert_with(|| DEFAULT_MODEL.into());
    cli.fast_model
        .get_or_insert_with(|| DEFAULT_FAST_MODEL.into());
    cli
}

/// AI errors as the source status shows them.
fn to_core(e: AiError) -> Error {
    match e {
        AiError::SetupNeeded { tool } => Error::SetupNeeded {
            tool: tool.into(),
            hint: SETUP_HINT.into(),
        },
        other => other.into(),
    }
}

/// Mail that has no insight yet: needs-reply first, then newest.
fn unprioritized(snap: &Snapshot) -> Vec<MailItem> {
    let mut v: Vec<&MailItem> = snap
        .mail
        .iter()
        .filter(|m| snap.insight_for(&ItemRef::Mail(m.id.clone())).is_none())
        .collect();
    v.sort_by(|a, b| {
        b.needs_reply
            .cmp(&a.needs_reply)
            .then(b.received.cmp(&a.received))
    });
    v.into_iter().cloned().collect()
}

fn brief_old_enough(last: Option<DateTime<Utc>>, now: DateTime<Utc>) -> bool {
    last.is_none_or(|t| now - t >= BRIEF_MIN_AGE)
}

impl AiTask {
    fn new(engine: Engine, changes: Option<&Changes>) -> Self {
        Self {
            engine,
            changes: changes.map(Changes::subscribe),
            input_dirty: true,
            brief_stale: false,
            last_brief: None,
            more_mail: false,
            pending: Vec::new(),
            matters: false,
            matters_probe: Box::new(matters_present),
        }
    }

    #[cfg(test)]
    fn with_matters_probe(mut self, probe: impl Fn(&Store) -> bool + Send + 'static) -> Self {
        self.matters_probe = Box::new(probe);
        self
    }

    /// Move finished job results out of their channels (non-blocking).
    fn poll_pending(&mut self) {
        for p in self.pending.iter_mut().filter(|p| p.outcome.is_none()) {
            while let Ok(ev) = p.handle.events().try_recv() {
                match ev {
                    JobEvent::Done(o) => p.outcome = Some(Ok(o)),
                    JobEvent::Failed(e) => p.outcome = Some(Err(e)),
                    _ => {}
                }
            }
        }
    }

    /// Jobs for this run, given the current snapshot.
    fn plan(&mut self, snap: &Snapshot, now: DateTime<Utc>) -> Vec<Job> {
        let mut jobs = Vec::new();
        let todo = unprioritized(snap);
        self.more_mail = todo.len() > PRIORITIZE_MAX;
        if !todo.is_empty() {
            jobs.push(Job::Prioritize {
                mail: mail_inputs(&todo[..todo.len().min(PRIORITIZE_MAX)]),
            });
        }
        if self.input_dirty {
            self.brief_stale = true;
            self.input_dirty = false;
        }
        self.last_brief = snap.brief.as_ref().map(|b| b.created).or(self.last_brief);
        if self.matters {
            // The agent's matters are the home view; no local brief while they exist.
            self.brief_stale = false;
        } else if self.brief_stale && brief_old_enough(self.last_brief, now) {
            self.brief_stale = false;
            jobs.push(Job::DayOverview {
                ctx: Context {
                    mail: mail_inputs(&snap.mail),
                    events: event_inputs(&snap.events),
                    pull_requests: snap.pull_requests.clone(),
                    issues: snap.issues.clone(),
                    now,
                },
            });
        }
        jobs
    }

    /// Store first, then tell the UI.
    fn persist(&mut self, ctx: &mut Ctx<'_>, out: JobOutput) -> Result<()> {
        match out {
            JobOutput::Priorities(v) => {
                let now = Utc::now();
                let insights: Vec<_> = v.into_iter().map(|p| p.into_insight(now)).collect();
                if !insights.is_empty() {
                    ctx.store.put_insights(&insights)?;
                    (ctx.emit)(SyncEvent::Insights(insights));
                }
            }
            // Matters arrived while the brief was being written: drop it.
            JobOutput::Overview(_) if self.matters => {}
            JobOutput::Overview(b) => {
                ctx.store.put_brief(&b)?;
                self.last_brief = Some(b.created);
                (ctx.emit)(SyncEvent::Brief(b));
            }
            // The sync task only plans the two jobs above.
            _ => {}
        }
        Ok(())
    }

    /// Record one outcome; returns the error, if any, for the status.
    fn settle(
        &mut self,
        ctx: &mut Ctx<'_>,
        kind_prioritize: bool,
        r: std::result::Result<JobOutput, AiError>,
    ) -> Option<Error> {
        match r {
            Ok(o) => self.persist(ctx, o).err(),
            Err(e) => {
                // Do not spin on more batches after a failure; the next input
                // change retries.
                if kind_prioritize {
                    self.more_mail = false;
                }
                Some(to_core(e))
            }
        }
    }
}

impl SyncTask for AiTask {
    fn kind(&self) -> SourceKind {
        SourceKind::Ai
    }

    /// Fast while background jobs are out, otherwise a cheap check a minute.
    fn interval(&self) -> Duration {
        if self.pending.is_empty() {
            IDLE_INTERVAL
        } else {
            POLL_INTERVAL
        }
    }

    fn wants_run(&mut self) -> bool {
        if let Some(rx) = &self.changes {
            for c in rx.try_iter() {
                if let Change::Items { collection, .. } = c
                    && matches!(
                        collection,
                        Collection::Mail
                            | Collection::Events
                            | Collection::PullRequests
                            | Collection::Issues
                            // Matters pushed or cleared: re-check whether a local brief is wanted.
                            | Collection::Matters
                    )
                {
                    self.input_dirty = true;
                }
            }
        }
        self.poll_pending();
        if !self.pending.is_empty() {
            return self.pending.iter().any(|p| p.outcome.is_some());
        }
        self.input_dirty
            || self.more_mail
            || (self.brief_stale && brief_old_enough(self.last_brief, Utc::now()))
    }

    fn run(&mut self, ctx: &mut Ctx<'_>) -> Result<u32> {
        let mut first_err: Option<Error> = None;
        self.matters = (self.matters_probe)(ctx.store);

        // 1. Collect finished background jobs.
        self.poll_pending();
        let (done, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.pending)
            .into_iter()
            .partition(|p| p.outcome.is_some());
        self.pending = waiting;
        for p in done {
            let is_prio = p.handle.kind() == daily_ai::JobKind::Prioritize;
            if let Some(e) = p.outcome.and_then(|r| self.settle(ctx, is_prio, r)) {
                first_err.get_or_insert(e);
            }
        }

        // 2. Plan new work once the previous round is finished.
        if self.pending.is_empty() {
            let snap = ctx.store.load_snapshot()?;
            let jobs = self.plan(&snap, Utc::now());
            for job in jobs {
                let is_prio = matches!(job, Job::Prioritize { .. });
                let r = match &self.engine {
                    Engine::Fixture => Ok(FixtureAi.output(&job)),
                    Engine::Blocking(cli) => cli.run(&job, &mut RunCtl::default()),
                    Engine::Background(runner) => {
                        self.pending.push(Pending {
                            handle: runner.submit(job),
                            outcome: None,
                        });
                        continue;
                    }
                };
                if let Some(e) = self.settle(ctx, is_prio, r) {
                    first_err.get_or_insert(e);
                }
            }
        }

        match first_err {
            Some(e) => Err(e),
            None => Ok(ctx.store.count(Collection::Insights)? as u32),
        }
    }
}

// ---------------------------------------------------------------------------
// Store-backed answer cache
// ---------------------------------------------------------------------------

/// [`AiCache`] over the store's kv table: one kv row per job kind holding the
/// [`CACHE_PER_JOB`] most recent `(key, answer)` pairs, so it never grows.
/// Opens its own connection on first use (it is called from AI worker threads).
#[derive(Default)]
struct StoreCache(Mutex<Option<Store>>);

impl StoreCache {
    #[cfg(test)]
    fn with_store(store: Store) -> Self {
        Self(Mutex::new(Some(store)))
    }

    /// `ai:v1:<job>:<hash>` -> `ai_cache:<job>`.
    fn slot(key: &str) -> String {
        format!("ai_cache:{}", key.split(':').nth(2).unwrap_or("other"))
    }

    fn with<R>(&self, f: impl FnOnce(&Store) -> Option<R>) -> Option<R> {
        let mut g = self.0.lock().ok()?;
        if g.is_none() {
            *g = Store::open(&daily_store::default_path()).ok();
        }
        f(g.as_ref()?)
    }

    fn entries(s: &Store, slot: &str) -> Vec<(String, String)> {
        s.get_kv(slot)
            .ok()
            .flatten()
            .and_then(|j| serde_json::from_str(&j).ok())
            .unwrap_or_default()
    }
}

impl AiCache for StoreCache {
    fn get(&self, key: &str) -> Option<String> {
        self.with(|s| {
            Self::entries(s, &Self::slot(key))
                .into_iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v)
        })
    }

    fn put(&self, key: &str, value: &str) {
        self.with(|s| {
            let slot = Self::slot(key);
            let mut v = Self::entries(s, &slot);
            v.retain(|(k, _)| k != key);
            v.insert(0, (key.to_owned(), value.to_owned()));
            v.truncate(CACHE_PER_JOB);
            let json = serde_json::to_string(&v).ok()?;
            s.set_kv(&slot, &json).ok()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::set_source;
    use crate::runtime::sync::{SyncRequest, run_pass};
    use daily_core::{SourceState, fixtures};
    use serde_json::json;
    use std::cell::RefCell;
    use std::ffi::OsString;
    use std::os::unix::fs::PermissionsExt;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Instant;

    fn run_once(
        t: &mut dyn SyncTask,
        store: &mut Store,
        events: &RefCell<Vec<SyncEvent>>,
    ) -> Result<u32> {
        t.run(&mut Ctx {
            store,
            emit: &|e| events.borrow_mut().push(e),
        })
    }

    #[test]
    fn reruns_only_after_input_changes() {
        let hub = Changes::new();
        let mut t = task(true, Some(&hub));
        let mut store = Store::open_in_memory().unwrap().with_changes(hub.clone());
        store.put_mail(&fixtures::mail()).unwrap();
        assert!(t.wants_run(), "dirty at start");
        let ev = RefCell::new(Vec::new());
        run_once(t.as_mut(), &mut store, &ev).unwrap();
        assert!(
            !t.wants_run(),
            "own writes (insights/brief) do not re-trigger"
        );
        store.put_mail(&fixtures::mail()).unwrap();
        assert!(t.wants_run(), "new mail triggers a run");
    }

    #[test]
    fn prioritises_only_new_mail_in_batches() {
        let mut snap = Snapshot::default();
        for i in 0..(PRIORITIZE_MAX + 5) {
            let mut m = fixtures::mail().remove(0);
            m.id = format!("m{i}");
            m.needs_reply = i == 7;
            m.received = fixtures::now() - chrono::TimeDelta::minutes(i as i64);
            snap.mail.push(m);
        }
        snap.insights.push(daily_core::Insight {
            item: ItemRef::Mail("m0".into()),
            priority: daily_core::Priority::Low,
            why: String::new(),
            draft: None,
            created: fixtures::now(),
        });
        let todo = unprioritized(&snap);
        assert_eq!(todo.len(), PRIORITIZE_MAX + 4, "m0 already has an insight");
        assert_eq!(todo[0].id, "m7", "needs-reply first");
        assert_eq!(todo[1].id, "m1", "then newest");

        let mut t = AiTask::new(Engine::Fixture, None);
        let jobs = t.plan(&snap, fixtures::now());
        assert!(matches!(&jobs[0], Job::Prioritize { mail } if mail.len() == PRIORITIZE_MAX));
        assert!(matches!(jobs[1], Job::DayOverview { .. }));
        assert!(t.more_mail && t.wants_run(), "the rest follows next pass");
    }

    /// The UI animates new arrivals: an incremental pass emits insights for
    /// exactly the new mail ids (stable ids, nothing re-sent).
    #[test]
    fn insight_events_carry_only_new_ids() {
        let mut store = Store::open_in_memory().unwrap();
        store.put_mail(&fixtures::mail()).unwrap();
        let mut t = AiTask::new(Engine::Fixture, None);
        let events = RefCell::new(Vec::new());
        run_once(&mut t, &mut store, &events).unwrap();

        let mut fresh = fixtures::mail().remove(0);
        fresh.id = "fixture-mail-new".into();
        let mut all = fixtures::mail();
        all.push(fresh);
        store.put_mail(&all).unwrap();
        t.input_dirty = true;
        events.borrow_mut().clear();
        run_once(&mut t, &mut store, &events).unwrap();
        let ids: Vec<ItemRef> = events
            .borrow()
            .iter()
            .filter_map(|e| match e {
                SyncEvent::Insights(v) => Some(v.iter().map(|i| i.item.clone())),
                _ => None,
            })
            .flatten()
            .collect();
        assert_eq!(ids, [ItemRef::Mail("fixture-mail-new".into())]);
    }

    /// Agent matters are the home view: no local brief (nor its matter-level
    /// priorities) while they exist; per-item badges continue.
    #[test]
    fn no_local_brief_while_agent_matters_exist() {
        let present = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let probe = present.clone();
        let mut store = Store::open_in_memory().unwrap();
        store.put_mail(&fixtures::mail()).unwrap();
        let mut t = AiTask::new(Engine::Fixture, None)
            .with_matters_probe(move |_| probe.load(Ordering::Relaxed));
        let events = RefCell::new(Vec::new());
        run_once(&mut t, &mut store, &events).unwrap();
        assert!(store.brief().unwrap().is_none(), "no brief with matters");
        assert!(
            !events
                .borrow()
                .iter()
                .any(|e| matches!(e, SyncEvent::Brief(_)))
        );
        assert_eq!(
            store.count(Collection::Insights).unwrap(),
            fixtures::mail().len(),
            "per-item badges continue"
        );
        assert!(!t.wants_run(), "no brief pending while matters exist");

        // Matters gone (e.g. agent disconnected): the local brief comes back.
        present.store(false, Ordering::Relaxed);
        t.input_dirty = true;
        run_once(&mut t, &mut store, &events).unwrap();
        assert!(store.brief().unwrap().is_some());
    }

    /// The real probe reads the matters collection.
    #[test]
    fn probe_reads_the_matters_store() {
        let mut store = Store::open_in_memory().unwrap();
        assert!(!matters_present(&store));
        let m: daily_core::matters::Matter = serde_json::from_value(serde_json::json!({
            "id": "m-test",
            "title": "Fabricated matter",
            "status": "Waiting on a reply",
            "state": "waiting",
            "priority": 1,
            "updated_at": "2026-12-08T08:00:00Z"
        }))
        .unwrap();
        store.upsert(&[m]).unwrap();
        assert!(matters_present(&store));
    }

    /// A brief already being written when matters arrive is thrown away.
    #[test]
    fn in_flight_brief_is_dropped_when_matters_arrive() {
        let mut store = Store::open_in_memory().unwrap();
        let mut t = AiTask::new(Engine::Fixture, None).with_matters_probe(|_| true);
        t.matters = true;
        let events = RefCell::new(Vec::new());
        let mut ctx = Ctx {
            store: &mut store,
            emit: &|e| events.borrow_mut().push(e),
        };
        t.persist(&mut ctx, JobOutput::Overview(fixtures::brief()))
            .unwrap();
        assert!(store.brief().unwrap().is_none());
        assert!(events.borrow().is_empty());
    }

    #[test]
    fn brief_is_throttled() {
        let now = fixtures::now();
        let snap = Snapshot {
            brief: Some(daily_core::Brief {
                created: now - chrono::TimeDelta::minutes(2),
                ..fixtures::brief()
            }),
            ..Snapshot::default()
        };
        let mut t = AiTask::new(Engine::Fixture, None);
        assert!(
            t.plan(&snap, now).is_empty(),
            "fresh brief, no mail: nothing to do"
        );
        assert!(t.brief_stale, "remembered for later");
        let later = now + BRIEF_MIN_AGE;
        assert!(matches!(
            t.plan(&snap, later)[..],
            [Job::DayOverview { .. }]
        ));
        assert!(!t.brief_stale);
    }

    // -- fake `claude` ------------------------------------------------------

    /// A fake `claude` that answers prioritisation or the brief depending on
    /// the prompt, counts calls, and can be made slow.
    struct Fake {
        dir: PathBuf,
    }

    impl Fake {
        fn new(delay: &str) -> Self {
            static SEQ: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "daily-app-ai-{}-{}",
                std::process::id(),
                SEQ.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).unwrap();
            let items: Vec<_> = fixtures::mail()
                .iter()
                .map(|m| json!({"id": m.id, "score": 80, "priority": "high", "why": "Test"}))
                .collect();
            let env = |text: String| {
                json!({"type":"result","subtype":"success","is_error":false,"result":text})
                    .to_string()
            };
            std::fs::write(dir.join("prio"), env(json!({ "items": items }).to_string())).unwrap();
            std::fs::write(
                dir.join("brief"),
                env(r#"{"text":"Fake brief.","priorities":[]}"#.into()),
            )
            .unwrap();
            let script = format!(
                "#!/bin/sh\nD='{}'\nn=$(cat \"$D/count\" 2>/dev/null || echo 0); echo $((n+1)) > \"$D/count\"\n\
                 {delay}\nif grep -q 'Rate how important' ; then cat \"$D/prio\"; else cat \"$D/brief\"; fi\n",
                dir.display()
            );
            let p = dir.join("claude");
            std::fs::write(&p, script).unwrap();
            std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
            Self { dir }
        }

        fn cli(&self) -> ClaudeCli {
            let mut path = OsString::from(&self.dir);
            path.push(":/usr/bin:/bin");
            ClaudeCli {
                bin: "claude".into(),
                search_path: Some(path),
                model: Some("sonnet".into()),
                fast_model: Some("haiku".into()),
                ..ClaudeCli::default()
            }
        }

        fn calls(&self) -> u32 {
            std::fs::read_to_string(self.dir.join("count"))
                .ok()
                .and_then(|s| s.trim().parse().ok())
                .unwrap_or(0)
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn store_with_mail() -> Store {
        let mut store = Store::open_in_memory().unwrap();
        store.put_mail(&fixtures::mail()).unwrap();
        set_source(&store, SourceKind::Ai, true).unwrap();
        store
    }

    #[test]
    fn blocking_pass_persists_then_emits() {
        let fake = Fake::new("");
        let mut store = store_with_mail();
        let mut tasks: Vec<Box<dyn SyncTask>> =
            vec![Box::new(AiTask::new(Engine::Blocking(fake.cli()), None))];
        let events = RefCell::new(Vec::new());
        run_pass(
            &mut store,
            &mut tasks,
            SyncRequest::One(SourceKind::Ai),
            &|e| events.borrow_mut().push(e),
        )
        .unwrap();
        assert_eq!(fake.calls(), 2, "one prioritisation + one brief");
        assert_eq!(
            store.count(Collection::Insights).unwrap(),
            fixtures::mail().len()
        );
        assert_eq!(store.brief().unwrap().unwrap().text, "Fake brief.");
        let ev = events.borrow();
        assert!(
            ev.iter()
                .any(|e| matches!(e, SyncEvent::Insights(v) if v.len() == fixtures::mail().len()))
        );
        assert!(ev.iter().any(|e| matches!(e, SyncEvent::Brief(_))));
        let ai = store
            .source_statuses()
            .unwrap()
            .into_iter()
            .find(|s| s.kind == SourceKind::Ai)
            .unwrap();
        assert_eq!(ai.state, SourceState::Ok);
        drop(ev);

        // Second pass: every mail has an insight and the brief is fresh -> no calls.
        run_pass(
            &mut store,
            &mut tasks,
            SyncRequest::One(SourceKind::Ai),
            &|_| {},
        )
        .unwrap();
        assert_eq!(fake.calls(), 2);
    }

    #[test]
    fn missing_claude_is_setup_needed_status() {
        let mut cli = Fake::new("").cli();
        cli.search_path = Some(OsString::from("/nonexistent-daily-test"));
        let mut store = store_with_mail();
        let mut tasks: Vec<Box<dyn SyncTask>> =
            vec![Box::new(AiTask::new(Engine::Blocking(cli), None))];
        run_pass(&mut store, &mut tasks, SyncRequest::All, &|_| {}).unwrap();
        let ai = store
            .source_statuses()
            .unwrap()
            .into_iter()
            .find(|s| s.kind == SourceKind::Ai)
            .unwrap();
        match &ai.state {
            SourceState::SetupNeeded { tool, hint } => {
                assert_eq!(tool, "claude");
                assert_eq!(hint, SETUP_HINT);
            }
            s => panic!("{s:?}"),
        }
        assert!(ai.state.needs_action());
        // Shown to the agent by `daily status`.
        let status =
            crate::runtime::status_json(&store, &daily_updater::UpdateState::Idle, false).unwrap();
        let status = status.to_string();
        assert!(
            status.contains("setup_needed") && status.contains(SETUP_HINT),
            "{status}"
        );
    }

    #[test]
    fn background_run_returns_at_once_and_collects_later() {
        let fake = Fake::new("sleep 0.3");
        let hub = Changes::new();
        let mut store = store_with_mail().with_changes(hub.clone());
        let mut t = AiTask::new(
            Engine::Background(AiRunner::new(fake.cli(), CONCURRENCY, None)),
            Some(&hub),
        );
        let events = RefCell::new(Vec::new());
        assert!(t.wants_run());
        let started = Instant::now();
        run_once(&mut t, &mut store, &events).unwrap();
        assert!(
            started.elapsed() < Duration::from_millis(250),
            "run must not wait for claude"
        );
        assert_eq!(t.pending.len(), 2);
        assert_eq!(t.interval(), POLL_INTERVAL);
        assert_eq!(store.count(Collection::Insights).unwrap(), 0);

        let deadline = Instant::now() + Duration::from_secs(10);
        while store.brief().unwrap().is_none() || store.count(Collection::Insights).unwrap() == 0 {
            assert!(Instant::now() < deadline, "background jobs did not finish");
            if t.wants_run() {
                run_once(&mut t, &mut store, &events).unwrap();
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(
            store.count(Collection::Insights).unwrap(),
            fixtures::mail().len()
        );
        assert!(t.pending.is_empty());
        assert!(!t.wants_run(), "own writes do not re-trigger");
        assert_eq!(t.interval(), IDLE_INTERVAL);
    }

    #[test]
    fn store_cache_is_bounded_per_job() {
        let cache = StoreCache::with_store(Store::open_in_memory().unwrap());
        for i in 0..(CACHE_PER_JOB + 4) {
            cache.put(&format!("ai:v1:prioritize:{i}"), &format!("svar {i}"));
        }
        cache.put("ai:v1:day_overview:x", "brief");
        assert_eq!(cache.get("ai:v1:prioritize:0"), None, "oldest evicted");
        let last = CACHE_PER_JOB + 3;
        assert_eq!(
            cache.get(&format!("ai:v1:prioritize:{last}")).as_deref(),
            Some(&*format!("svar {last}"))
        );
        assert_eq!(cache.get("ai:v1:day_overview:x").as_deref(), Some("brief"));
    }
}
