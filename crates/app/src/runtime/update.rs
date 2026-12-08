//! Self-update thread. Owner: dd-update (logic in `crates/updater`).
//! Starts after the first frame: writes the launch-health marker, checks for a
//! release, then re-checks every `CHECK_INTERVAL` or on request.

use super::Bus;
use chrono::Utc;
use daily_agentlink::UpdateAction;
use daily_updater::{UpdateSource, UpdateState};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};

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

pub(super) fn run(
    requests: &Receiver<UpdateAction>,
    state: &Arc<Mutex<UpdateState>>,
    bus: &Sender<Bus>,
) {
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
        match requests.recv_timeout(daily_updater::CHECK_INTERVAL) {
            Ok(UpdateAction::Check | UpdateAction::Status) | Err(RecvTimeoutError::Timeout) => {}
            Ok(UpdateAction::Install | UpdateAction::Rollback) => set(UpdateState::Failed {
                message: "install/rollback not implemented yet".into(),
            }),
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}
