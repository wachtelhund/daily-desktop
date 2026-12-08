//! Background runtime: sync worker, update checker, control socket.
//!
//! Nothing here runs on the UI thread. Workers own their own `Store`
//! connection (WAL allows concurrent readers + one writer), persist first,
//! then send a [`Bus`] message that the UI subscription forwards.

use chrono::Utc;
use daily_agentlink::{ControlHandler, Request, Response, UpdateAction};
use daily_core::{
    AiContext, AiEngine, CalendarSource, Error, GithubSource, MailSource, Result, SourceKind,
    SourceState, SourceStatus, SyncEvent,
};
use daily_store::Store;
use daily_updater::{UpdateSource, UpdateState};
use serde_json::json;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

/// How often sources re-sync in the background.
pub const SYNC_INTERVAL: Duration = Duration::from_secs(5 * 60);

/// Messages from background threads to the UI.
#[derive(Debug, Clone)]
pub enum Bus {
    Sync(SyncEvent),
    Update(UpdateState),
    /// An agent talked to the control socket (drives the first-run screen).
    AgentContact,
}

/// Which sources a sync pass runs.
#[derive(Debug, Clone, Copy)]
pub enum SyncRequest {
    All,
    One(SourceKind),
}

/// `DAILY_FIXTURES=1` makes every source serve fictional demo data.
pub fn fixtures_mode() -> bool {
    std::env::var("DAILY_FIXTURES").is_ok_and(|v| v == "1")
}

/// `~/.daily/daily.sock` (follows `DAILY_HOME`).
pub fn socket_path() -> PathBuf {
    daily_agentlink::socket_path()
}

// ---------------------------------------------------------------------------
// Sources
// ---------------------------------------------------------------------------

pub struct Sources {
    pub mail: Box<dyn MailSource>,
    pub calendar: Box<dyn CalendarSource>,
    pub github: Box<dyn GithubSource>,
    pub ai: Box<dyn AiEngine>,
}

impl Sources {
    pub fn new(fixtures: bool) -> Self {
        if fixtures {
            Self {
                mail: Box::new(daily_mail::FixtureMail),
                calendar: Box::new(daily_calendar::FixtureCalendar),
                github: Box::new(daily_github::FixtureGithub),
                ai: Box::new(daily_ai::FixtureAi),
            }
        } else {
            Self {
                mail: Box::new(daily_mail::LocalMail::discover()),
                calendar: Box::new(daily_calendar::EventKitCalendar),
                github: Box::new(daily_github::GhCli::default()),
                ai: Box::new(daily_ai::ClaudeCli::default()),
            }
        }
    }
}

fn state_for(e: &Error) -> SourceState {
    match e {
        Error::PermissionDenied { permission, .. } => SourceState::NeedsPermission {
            permission: *permission,
        },
        other => SourceState::Error {
            message: other.to_string(),
        },
    }
}

/// Run one sync pass. Persists to `store`, emits through `emit`.
/// Shared by the app's worker and the CLI (`daily sync` without a running app).
pub fn sync_once(
    store: &mut Store,
    src: &Sources,
    req: SyncRequest,
    emit: &dyn Fn(SyncEvent),
) -> Result<()> {
    let statuses = store.source_statuses()?;
    let wanted = |k: SourceKind| match req {
        SyncRequest::All => true,
        SyncRequest::One(x) => x == k,
    };
    for mut status in statuses.into_iter().filter(|s| s.enabled && wanted(s.kind)) {
        status.state = SourceState::Syncing;
        emit(SyncEvent::SourceStatus(status.clone()));
        let outcome: Result<u32> = match status.kind {
            SourceKind::Mail => src.mail.recent(200).and_then(|v| {
                store.put_mail(&v)?;
                let n = v.len() as u32;
                emit(SyncEvent::Mail(v));
                Ok(n)
            }),
            SourceKind::Calendar => {
                let w = daily_calendar::today_and_tomorrow(chrono::Local::now());
                let w = daily_core::Window {
                    from: w.from,
                    to: w.from + chrono::Duration::days(7),
                };
                src.calendar.events(w).and_then(|v| {
                    store.put_events(&v)?;
                    let n = v.len() as u32;
                    emit(SyncEvent::Events(v));
                    Ok(n)
                })
            }
            SourceKind::Github => src.github.pull_requests().and_then(|prs| {
                let issues = src.github.issues()?;
                store.put_pull_requests(&prs)?;
                store.put_issues(&issues)?;
                let n = (prs.len() + issues.len()) as u32;
                emit(SyncEvent::PullRequests(prs));
                emit(SyncEvent::Issues(issues));
                Ok(n)
            }),
            SourceKind::Ai => {
                let snap = store.load_snapshot()?;
                let insights = src.ai.prioritize(
                    &snap
                        .mail
                        .iter()
                        .filter(|m| m.needs_reply)
                        .take(20)
                        .cloned()
                        .collect::<Vec<_>>(),
                );
                insights.and_then(|ins| {
                    store.put_insights(&ins)?;
                    let n = ins.len() as u32;
                    emit(SyncEvent::Insights(ins));
                    let ctx = AiContext {
                        mail: &snap.mail,
                        events: &snap.events,
                        pull_requests: &snap.pull_requests,
                        issues: &snap.issues,
                        now: Some(Utc::now()),
                    };
                    let brief = src.ai.brief(&ctx)?;
                    store.put_brief(&brief)?;
                    emit(SyncEvent::Brief(brief));
                    Ok(n)
                })
            }
        };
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
    }
    Ok(())
}

pub fn set_source(store: &Store, kind: SourceKind, enabled: bool) -> Result<SourceStatus> {
    let mut s = store
        .source_statuses()?
        .into_iter()
        .find(|s| s.kind == kind)
        .unwrap_or_else(|| SourceStatus::off(kind));
    s.enabled = enabled;
    if !enabled {
        s.state = SourceState::Off;
    } else if s.state == SourceState::Off {
        s.state = SourceState::Syncing;
    }
    store.put_source_status(&s)?;
    Ok(s)
}

pub fn status_json(
    store: &Store,
    update: &UpdateState,
    app_running: bool,
) -> Result<serde_json::Value> {
    let sources = store.source_statuses()?;
    let setup_complete = store.setup_complete()?;
    let mut v = json!({
        "version": daily_updater::CURRENT_VERSION,
        "app_running": app_running,
        "setup_complete": setup_complete,
        "fixtures": fixtures_mode(),
        "data_dir": tilde(&daily_store::data_dir()),
        "sources": sources,
        "update": update,
    });
    crate::link::augment_status(&mut v, &sources, setup_complete);
    Ok(v)
}

/// Show paths under the home directory as `~/…` (never print absolute home paths).
pub fn tilde(p: &std::path::Path) -> String {
    match std::env::var_os("HOME")
        .and_then(|h| p.strip_prefix(h).ok().map(|r| r.display().to_string()))
    {
        Some(rest) => format!("~/{rest}"),
        None => p.display().to_string(),
    }
}

// ---------------------------------------------------------------------------
// Process-wide bus (the iced subscription takes a plain fn pointer)
// ---------------------------------------------------------------------------

static BUS_RX: OnceLock<Mutex<Option<Receiver<Bus>>>> = OnceLock::new();

/// Take the UI end of the bus (once).
pub fn take_bus() -> Option<Receiver<Bus>> {
    BUS_RX.get()?.lock().ok()?.take()
}

/// Handles the UI keeps to talk to the background runtime.
#[derive(Clone)]
pub struct Handles {
    pub sync: Sender<SyncRequest>,
    pub update: Sender<UpdateAction>,
}

/// Start all background threads. Cheap (thread spawns only); called once in boot.
pub fn start() -> Handles {
    let (bus_tx, bus_rx) = channel::<Bus>();
    let _ = BUS_RX.set(Mutex::new(Some(bus_rx)));
    let (sync_tx, sync_rx) = channel::<SyncRequest>();
    let (upd_tx, upd_rx) = channel::<UpdateAction>();
    let update_state = Arc::new(Mutex::new(UpdateState::Idle));

    // Sync worker.
    {
        let bus = bus_tx.clone();
        let _ = std::thread::Builder::new()
            .name("daily-sync".into())
            .spawn(move || {
                let Ok(mut store) = Store::open(&daily_store::default_path()) else {
                    return;
                };
                let sources = Sources::new(fixtures_mode());
                let emit = |e: SyncEvent| {
                    let _ = bus.send(Bus::Sync(e));
                };
                let mut req = SyncRequest::All;
                loop {
                    let _ = sync_once(&mut store, &sources, req, &emit);
                    req = match sync_rx.recv_timeout(SYNC_INTERVAL) {
                        Ok(r) => r,
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => SyncRequest::All,
                        Err(_) => return,
                    };
                }
            });
    }

    // Update checker: after the first frame, then every CHECK_INTERVAL.
    {
        let bus = bus_tx.clone();
        let state = update_state.clone();
        let _ = std::thread::Builder::new()
            .name("daily-update".into())
            .spawn(move || {
                std::thread::sleep(Duration::from_secs(2));
                let _ = daily_updater::write_health_marker(
                    &daily_store::data_dir(),
                    &daily_updater::current_version(),
                );
                let source = daily_updater::GithubReleases::default();
                let set = |s: UpdateState| {
                    if let Ok(mut g) = state.lock() {
                        *g = s.clone();
                    }
                    let _ = bus.send(Bus::Update(s));
                };
                loop {
                    set(check_update(&source));
                    match upd_rx.recv_timeout(daily_updater::CHECK_INTERVAL) {
                        Ok(UpdateAction::Check | UpdateAction::Status)
                        | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                        Ok(UpdateAction::Install | UpdateAction::Rollback) => {
                            set(UpdateState::Failed {
                                message: "install/rollback not implemented yet".into(),
                            })
                        }
                        Err(_) => return,
                    }
                }
            });
    }

    // Control socket for the `daily` CLI / agent.
    let handles = Handles {
        sync: sync_tx,
        update: upd_tx,
    };
    if let Ok(store) = Store::open(&daily_store::default_path()) {
        let handler = Control {
            store: Mutex::new(store),
            bus: Mutex::new(bus_tx),
            handles: handles.clone(),
            update: update_state,
        };
        let _ = daily_agentlink::serve(&socket_path(), Arc::new(handler));
    }
    handles
}

pub fn check_update(source: &dyn UpdateSource) -> UpdateState {
    match daily_updater::check(source, &daily_updater::current_version()) {
        Ok(Some(r)) => UpdateState::Available { version: r.version },
        Ok(None) => UpdateState::UpToDate {
            checked: Utc::now().to_rfc3339(),
        },
        Err(e) => UpdateState::Failed {
            message: e.to_string(),
        },
    }
}

struct Control {
    store: Mutex<Store>,
    bus: Mutex<Sender<Bus>>,
    handles: Handles,
    update: Arc<Mutex<UpdateState>>,
}

impl Control {
    fn emit(&self, e: SyncEvent) {
        if let Ok(b) = self.bus.lock() {
            let _ = b.send(Bus::Sync(e));
        }
    }

    fn sources(&self) -> Result<Vec<SourceStatus>> {
        self.store
            .lock()
            .map_err(|_| Error::Storage("lock poisoned".into()))?
            .source_statuses()
    }

    fn run(&self, req: Request) -> Result<serde_json::Value> {
        // Requests that probe or open things: do not hold the store lock while they run.
        match req {
            Request::TestSource { source } => {
                return crate::link::test_source_json(source, &self.sources()?);
            }
            Request::Permissions => {
                return Ok(crate::link::permissions_json(&self.sources()?, true));
            }
            Request::RequestPermission { permission } => {
                let sync = self.handles.sync.clone();
                let queue = move || {
                    let _ = sync.send(SyncRequest::One(SourceKind::Calendar));
                };
                return crate::link::request_permission(permission, &self.sources()?, Some(&queue));
            }
            _ => {}
        }
        let store = self
            .store
            .lock()
            .map_err(|_| Error::Storage("lock poisoned".into()))?;
        let update = self
            .update
            .lock()
            .map(|g| g.clone())
            .unwrap_or(UpdateState::Idle);
        match req {
            Request::Status => status_json(&store, &update, true),
            Request::Sources => Ok(serde_json::to_value(store.source_statuses()?)?),
            Request::SetSource { source, enabled } => {
                let s = set_source(&store, source, enabled)?;
                self.emit(SyncEvent::SourceStatus(s.clone()));
                if enabled {
                    let _ = self.handles.sync.send(SyncRequest::One(source));
                }
                Ok(serde_json::to_value(s)?)
            }
            Request::Sync { source } => {
                let _ = self
                    .handles
                    .sync
                    .send(source.map_or(SyncRequest::All, SyncRequest::One));
                Ok(json!({ "queued": true }))
            }
            Request::SetupComplete => {
                store.set_setup_complete(true)?;
                self.emit(SyncEvent::SetupChanged { complete: true });
                let _ = self.handles.sync.send(SyncRequest::All);
                Ok(json!({ "setup_complete": true }))
            }
            Request::Update { action } => {
                let _ = self.handles.update.send(action);
                Ok(json!({ "update": update, "action": action }))
            }
            Request::TestSource { .. }
            | Request::Permissions
            | Request::RequestPermission { .. } => {
                Err(Error::Command("internal: request routed twice".into()))
            }
        }
    }
}

impl ControlHandler for Control {
    fn handle(&self, req: Request) -> Response {
        if let Ok(b) = self.bus.lock() {
            let _ = b.send(Bus::AgentContact);
        }
        match self.run(req) {
            Ok(v) => Response::ok(v),
            Err(e) => Response::err(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn sync_once_runs_only_enabled_sources() {
        let mut store = Store::open_in_memory().unwrap();
        set_source(&store, SourceKind::Github, true).unwrap();
        let events = RefCell::new(Vec::new());
        sync_once(&mut store, &Sources::new(true), SyncRequest::All, &|e| {
            events.borrow_mut().push(e)
        })
        .unwrap();
        let snap = store.load_snapshot().unwrap();
        assert!(snap.mail.is_empty());
        assert_eq!(
            snap.pull_requests.len(),
            daily_core::fixtures::pull_requests().len()
        );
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
    fn ai_sync_writes_insights_and_brief() {
        let mut store = Store::open_in_memory().unwrap();
        for k in SourceKind::ALL {
            set_source(&store, k, true).unwrap();
        }
        // Calendar fixtures are filtered to "this week", so they may be empty; that is fine.
        sync_once(&mut store, &Sources::new(true), SyncRequest::All, &|_| {}).unwrap();
        let snap = store.load_snapshot().unwrap();
        assert!(!snap.mail.is_empty());
        assert!(snap.brief.is_some());
        assert!(!snap.insights.is_empty());
    }

    #[test]
    fn failing_source_reports_error_state() {
        let mut store = Store::open_in_memory().unwrap();
        set_source(&store, SourceKind::Calendar, true).unwrap();
        let src = Sources::new(false); // EventKit stub -> NotConfigured
        sync_once(
            &mut store,
            &src,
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

    #[test]
    fn status_json_has_version_and_sources() {
        let store = Store::open_in_memory().unwrap();
        let v = status_json(&store, &UpdateState::Idle, false).unwrap();
        assert_eq!(v["version"], daily_updater::CURRENT_VERSION);
        assert_eq!(
            v["sources"].as_array().unwrap().len(),
            SourceKind::ALL.len()
        );
    }
}
