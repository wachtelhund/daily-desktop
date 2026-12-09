//! Agent/CLI control socket handler. Owner: dd-link (protocol in
//! `crates/agentlink`). Runs on the socket threads, never touches UI state:
//! it writes the store and forwards to the UI through the bus.

use super::{Bus, Handles, SyncRequest, status_json};
use daily_agentlink::{ControlHandler, Request, Response};
use daily_core::{Error, Result, SourceKind, SourceStatus, SyncEvent};
use daily_store::Store;
use daily_updater::UpdateState;
use serde_json::json;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

pub(super) fn serve(
    store: Store,
    bus: Sender<Bus>,
    handles: Handles,
    update: Arc<Mutex<UpdateState>>,
) {
    let handler = Control {
        store: Mutex::new(store),
        bus: Mutex::new(bus),
        handles,
        update,
    };
    let _ = daily_agentlink::serve(&super::socket_path(), Arc::new(handler));
}

/// The socket handler over a given store and bus, for tests that drive the real request path.
#[cfg(test)]
pub(crate) fn handler(store: Store, bus: Sender<Bus>) -> impl ControlHandler {
    let (sync, _) = std::sync::mpsc::channel();
    let (update, _) = std::sync::mpsc::channel();
    Control {
        store: Mutex::new(store),
        bus: Mutex::new(bus),
        handles: Handles { sync, update },
        update: Arc::new(Mutex::new(UpdateState::Idle)),
    }
}

struct Control {
    store: Mutex<Store>,
    bus: Mutex<Sender<Bus>>,
    handles: Handles,
    update: Arc<Mutex<UpdateState>>,
}

impl Control {
    /// `nod update check` with the app running: check right away on this
    /// socket thread and answer with the result (not the last known state).
    /// The pill updates at once; when a newer release exists the update
    /// thread is asked to download and stage it.
    fn check_now(&self) -> serde_json::Value {
        let updater = daily_updater::Updater::from_env(daily_store::data_dir());
        let result = super::update::check_update(&updater);
        if let Ok(state) = serde_json::from_value::<UpdateState>(result.clone()) {
            if matches!(state, UpdateState::Available { .. }) {
                let _ = self
                    .handles
                    .update
                    .send(daily_agentlink::UpdateAction::Check);
            }
            if let Ok(mut g) = self.update.lock() {
                *g = state.clone();
            }
            if let Ok(b) = self.bus.lock() {
                let _ = b.send(Bus::Update(state));
            }
        }
        json!({
            "app_running": true,
            "action": "check",
            "update": result,
            "details": updater.status(),
        })
    }

    /// `nod update install` with the app running: check now, answer with what will happen
    /// (`installing` = the version, or null when there is nothing newer or the check must
    /// wait), and only then queue the install. Before v0.8.1 the answer was the state from
    /// before the install ran (often "up_to_date"), which read as "nothing happened".
    fn install_now(&self) -> serde_json::Value {
        let updater = daily_updater::Updater::from_env(daily_store::data_dir());
        // Built before queueing: the install ends this process shortly after.
        let details = updater.status();
        let result = super::update::check_update(&updater);
        let v = install_reply(result, details);
        if !v["installing"].is_null() {
            let _ = self
                .handles
                .update
                .send(daily_agentlink::UpdateAction::Install);
        }
        v
    }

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
            Request::Update {
                action: daily_agentlink::UpdateAction::Check,
            } => return Ok(self.check_now()),
            Request::Update {
                action: daily_agentlink::UpdateAction::Install,
            } => return Ok(self.install_now()),
            Request::TestSource { source } => {
                let sources = self.sources()?;
                {
                    let store = self
                        .store
                        .lock()
                        .map_err(|_| Error::Storage("lock poisoned".into()))?;
                    if let Some(v) = crate::link::bridge_test(&store, source)? {
                        return Ok(v);
                    }
                }
                // Probes run subprocesses: the store lock is released by now.
                return crate::link::test_source_json(source, &sources);
            }
            Request::Permissions => {
                let sources = self.sources()?;
                let store = self
                    .store
                    .lock()
                    .map_err(|_| Error::Storage("lock poisoned".into()))?;
                return Ok(crate::link::permissions_json(&store, &sources, true));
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
        let mut store = self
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
            Request::Sources => crate::ingest::sources_json(&store),
            Request::SetSource {
                source,
                enabled,
                provider,
                base_url,
                me,
            } => {
                let (s, switched) = crate::link::configure(
                    &mut store,
                    source,
                    enabled,
                    provider,
                    base_url.as_deref(),
                    me.as_deref(),
                )?;
                if switched {
                    // The cache was cleared for the new provider.
                    match source {
                        SourceKind::Mail => self.emit(SyncEvent::Mail(Vec::new())),
                        SourceKind::Calendar => self.emit(SyncEvent::Events(Vec::new())),
                        SourceKind::Github | SourceKind::Ai | SourceKind::Arc => {}
                    }
                }
                self.emit(SyncEvent::SourceStatus(s.clone()));
                self.emit(crate::ingest::declared_event(&store)?);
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
                // Build the reply before queueing: install/rollback may end
                // this process shortly after.
                let details = daily_updater::Updater::from_env(daily_store::data_dir()).status();
                let _ = self.handles.update.send(action);
                Ok(json!({ "update": update, "action": action, "details": details }))
            }
            Request::IngestMail { batch } => {
                crate::ingest::ingest(&mut store, SourceKind::Mail, &batch, &|e| self.emit(e))
            }
            Request::IngestCalendar { batch } => {
                crate::ingest::ingest(&mut store, SourceKind::Calendar, &batch, &|e| self.emit(e))
            }
            Request::IngestArc { batch } => {
                crate::ingest::ingest(&mut store, SourceKind::Arc, &batch, &|e| self.emit(e))
            }
            Request::IngestAgent { batch } => {
                crate::ingest::ingest_agent(&store, &batch, &|e| self.emit(e))
            }
            Request::IngestMatters { batch } => {
                crate::ingest::ingest_matters(&mut store, &batch, &|e| self.emit(e))
            }
            Request::IngestSources { batch } => {
                crate::ingest::ingest_sources(&mut store, &batch, &|e| self.emit(e))
            }
            Request::IngestItems { batch } => {
                crate::ingest::ingest_items(&mut store, &batch, &|e| self.emit(e))
            }
            Request::AgentStatus => {
                let mut v = crate::agent::status_json(&store)?;
                v["app_running"] = json!(true);
                Ok(v)
            }
            Request::PairStart => crate::connect::pair_start(),
            Request::PairStatus => crate::connect::pair_status(),
            Request::DevRequest {
                kind,
                matter_id,
                step_id,
            } => crate::devtools::request(&kind, matter_id, step_id),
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
/// The reply to `update install` for a fresh check `result` (see `Control::install_now`).
pub(crate) fn install_reply(
    result: serde_json::Value,
    details: serde_json::Value,
) -> serde_json::Value {
    let installing = if result["state"] == "available" {
        result["version"].clone()
    } else {
        serde_json::Value::Null
    };
    json!({
        "app_running": true,
        "action": "install",
        "installing": installing,
        "update": result,
        "details": details,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_reply_says_what_happens() {
        let r = install_reply(json!({"state": "available", "version": "0.8.2"}), json!({}));
        assert_eq!(r["installing"], "0.8.2");
        let r = install_reply(json!({"state": "up_to_date", "checked": "x"}), json!({}));
        assert!(r["installing"].is_null());
        assert_eq!(r["update"]["state"], "up_to_date");
        let r = install_reply(
            json!({"state": "deferred", "reason": "next check in 30 s"}),
            json!({}),
        );
        assert!(r["installing"].is_null());
    }
}
