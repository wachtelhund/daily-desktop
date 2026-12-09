//! Background runtime: sync scheduler, update checker, control socket.
//!
//! Nothing here runs on the UI thread, and nothing starts work before the
//! first frame (threads block on `startup::wait_first_frame`). Each worker
//! owns its own `Store` connection (WAL: concurrent readers + one writer),
//! persists first, then sends a [`Bus`] message the UI subscription forwards.
//!
//! Integration seams (one file per owner, so branches land without conflicts):
//! - `sync/{mail,calendar,github,ai}.rs`: one `SyncTask` per source;
//! - `control.rs`: the agent/CLI socket handler (dd-link);
//! - `update.rs`: the self-update thread (dd-update).

pub(crate) mod control;
pub mod sync;
pub mod update;
mod watch;

use daily_agentlink::UpdateAction;
use daily_core::{Result, SourceKind, SourceState, SourceStatus, SyncEvent};
use daily_store::{Changes, Store};
use daily_updater::UpdateState;
use serde_json::json;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

pub use sync::SyncRequest;

/// Workers start at the first frame, or after this long if no frame comes
/// (e.g. the window opened hidden).
pub const FIRST_FRAME_MAX_WAIT: Duration = Duration::from_secs(3);

/// Messages from background threads to the UI.
#[derive(Debug, Clone)]
#[allow(
    clippy::large_enum_variant,
    reason = "a few messages per second at most; boxing SyncEvent would change every UI match"
)]
pub enum Bus {
    Sync(SyncEvent),
    Update(UpdateState),
    /// An agent talked to the control socket (drives the first-run screen).
    AgentContact,
}

/// `DAILY_FIXTURES=1` makes every source serve fictional demo data.
pub fn fixtures_mode() -> bool {
    std::env::var("DAILY_FIXTURES").is_ok_and(|v| v == "1")
}

/// `~/.nod/nod.sock` (follows `DAILY_HOME`).
pub fn socket_path() -> PathBuf {
    daily_agentlink::socket_path()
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

/// `{"gh": "/opt/homebrew/bin/gh", "claude": "~/.local/bin/claude", "git": …}`.
pub fn tools_json() -> serde_json::Value {
    use daily_core::tools;
    let mut m = serde_json::Map::new();
    for name in ["gh", "claude", "git"] {
        m.insert(
            name.into(),
            tools::resolve(name)
                .map(|p| json!(tools::display(&p)))
                .unwrap_or(serde_json::Value::Null),
        );
    }
    serde_json::Value::Object(m)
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
        // Generic: what the agent declared (or, before it did, what this install derived).
        "declared_sources": store.declared_sources()?,
        "agent_declared": store.agent_declared()?,
        "update": update,
        // Resolved CLI paths (`null` = not found), as the sources see them.
        "tools": tools_json(),
        "notifications": crate::notify::status_json(store).unwrap_or_default(),
    });
    crate::link::augment_status(&mut v, store, &sources, setup_complete);
    Ok(v)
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

fn open_store(changes: &Changes) -> Result<Store> {
    Ok(Store::open(&daily_store::default_path())?.with_changes(changes.clone()))
}

fn spawn(name: &str, f: impl FnOnce() + Send + 'static) {
    let _ = std::thread::Builder::new()
        .name(name.into())
        .spawn(move || {
            crate::startup::set_qos(crate::startup::Qos::Utility);
            crate::startup::wait_first_frame(FIRST_FRAME_MAX_WAIT);
            f()
        });
}

/// Start all background threads. Only spawns threads (each waits for the
/// first frame before doing anything); called once from `boot`.
pub fn start() -> Handles {
    let (bus_tx, bus_rx) = channel::<Bus>();
    let _ = BUS_RX.set(Mutex::new(Some(bus_rx)));
    let (sync_tx, sync_rx) = channel::<SyncRequest>();
    let (upd_tx, upd_rx) = channel::<UpdateAction>();
    let update_state = Arc::new(Mutex::new(UpdateState::Idle));
    // Every store connection in this process reports writes here.
    let changes = Changes::new();
    let handles = Handles {
        sync: sync_tx,
        update: upd_tx,
    };

    // Benchmarks measure the UI alone: no source sync, no update checks
    // (and so no real mailbox, calendar or network access).
    let bench = crate::startup::bench();
    if !bench {
        let bus = bus_tx.clone();
        let changes = changes.clone();
        spawn("daily-sync", move || {
            let Ok(mut store) = open_store(&changes) else {
                return;
            };
            let tasks = sync::tasks(fixtures_mode(), Some(&changes));
            let emit = |e: SyncEvent| {
                let _ = bus.send(Bus::Sync(e));
            };
            sync::run_scheduler(&mut store, tasks, &sync_rx, &emit);
        });
    }
    if !bench {
        // Requests to the user's agent: outbox delivery over the signed webhook.
        let bus = bus_tx.clone();
        let changes = changes.clone();
        spawn("daily-agent", move || {
            if let Ok(store) = open_store(&changes) {
                crate::agent::run(store, &|e| {
                    let _ = bus.send(Bus::Sync(e));
                });
            }
        });
    }
    if !bench {
        // Pushes written by another process (see watch.rs); its own connection, no hub.
        let bus = bus_tx.clone();
        spawn("daily-watch", move || {
            if let Ok(store) = Store::open(&daily_store::default_path()) {
                watch::run(store, &|e| {
                    let _ = bus.send(Bus::Sync(e));
                });
            }
        });
    }
    // Desktop notifications + dock badge for agent requests (see crate::notify).
    crate::notify::init(bench || fixtures_mode());
    if !bench && !fixtures_mode() {
        spawn("daily-notify", move || {
            if let Ok(store) = Store::open(&daily_store::default_path()) {
                crate::notify::run(store);
            }
        });
    }
    // DAILY_NO_UPDATE_CHECK=1: no release checks (tests/CI). Checks are paced
    // and backed off by the updater itself (see crates/updater/src/worker.rs).
    if !bench && std::env::var_os("DAILY_NO_UPDATE_CHECK").is_none() {
        let bus = bus_tx.clone();
        let state = update_state.clone();
        spawn("daily-update", move || update::run(upd_rx, &state, &bus));
    }
    {
        let handles = handles.clone();
        spawn("daily-control-init", move || {
            if let Ok(store) = open_store(&changes) {
                control::serve(store, bus_tx, handles, update_state);
            }
        });
    }
    handles
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn set_source_toggles_state() {
        let store = Store::open_in_memory().unwrap();
        let s = set_source(&store, SourceKind::Mail, true).unwrap();
        assert!(s.enabled && s.state == SourceState::Syncing);
        let s = set_source(&store, SourceKind::Mail, false).unwrap();
        assert!(!s.enabled && s.state == SourceState::Off);
    }
}
