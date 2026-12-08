//! Agent/CLI control socket handler. Owner: dd-link (protocol in
//! `crates/agentlink`). Runs on the socket threads, never touches UI state:
//! it writes the store and forwards to the UI through the bus.

use super::{Bus, Handles, SyncRequest, set_source, status_json};
use daily_agentlink::{ControlHandler, Request, Response};
use daily_core::{Error, Result, SyncEvent};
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

    fn run(&self, req: Request) -> Result<serde_json::Value> {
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
                // Build the reply before queueing: install/rollback may end
                // this process shortly after.
                let details = daily_updater::Updater::from_env(daily_store::data_dir()).status();
                let _ = self.handles.update.send(action);
                Ok(json!({ "update": update, "action": action, "details": details }))
            }
        }
    }
}

impl ControlHandler for Control {
    fn handle(&self, req: Request) -> Response {
        match self.run(req) {
            Ok(v) => Response::ok(v),
            Err(e) => Response::err(e.to_string()),
        }
    }
}
