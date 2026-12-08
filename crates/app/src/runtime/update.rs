//! Self-update thread. Owner: dd-update (logic in `crates/updater`).
//! Starts after the first frame (see `spawn`): writes the launch-health
//! marker, checks and stages releases, then re-checks every `CHECK_INTERVAL`
//! or on request. Install = swap, start the watchdog, exit.

use super::Bus;
use chrono::Utc;
use daily_agentlink::UpdateAction;
use daily_updater::{Action, UpdateState, Updater};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// No user input for this long before a staged update may auto-restart
/// (only with `DAILY_UPDATE_AUTO_RESTART=1`).
pub const IDLE_RESTART: Duration = Duration::from_secs(10 * 60);

static LAST_INPUT: AtomicU64 = AtomicU64::new(0);

fn mono_secs() -> u64 {
    static T0: OnceLock<Instant> = OnceLock::new();
    T0.get_or_init(Instant::now).elapsed().as_secs()
}

/// The UI calls this on every user-driven message.
pub fn note_user_input() {
    LAST_INPUT.store(mono_secs(), Ordering::Relaxed);
}

fn user_idle() -> bool {
    mono_secs().saturating_sub(LAST_INPUT.load(Ordering::Relaxed)) >= IDLE_RESTART.as_secs()
}

/// A user-requested check (`daily update check` with no app running).
/// Rate limits and network trouble are not failures: the check is deferred
/// (backoff persisted) and reported as `deferred`.
pub fn check_update(updater: &Updater) -> serde_json::Value {
    let state = match updater.check(true) {
        Ok(Some(r)) => UpdateState::Available { version: r.version },
        Ok(None) => UpdateState::UpToDate {
            checked: Utc::now().to_rfc3339(),
        },
        Err(e) if e.is_transient() => {
            return serde_json::json!({ "state": "deferred", "reason": e.to_string(),
                "next_check_in_secs": updater.secs_until_due() });
        }
        Err(e) => UpdateState::Failed {
            message: e.to_string(),
        },
    };
    serde_json::to_value(state).unwrap_or_default()
}

pub(super) fn run(
    requests: Receiver<UpdateAction>,
    state: &Arc<Mutex<UpdateState>>,
    bus: &Sender<Bus>,
) {
    note_user_input();
    let mut updater = Updater::from_env(daily_store::data_dir());
    let (tx, rx) = channel::<Action>();
    // Bridge control actions; `status` needs no work.
    let _ = std::thread::Builder::new()
        .name("daily-update-ctl".into())
        .spawn(move || {
            for a in requests {
                let a = match a {
                    UpdateAction::Check => Action::Check,
                    UpdateAction::Install => Action::Install,
                    UpdateAction::Rollback => Action::Rollback,
                    UpdateAction::Status => continue,
                };
                if tx.send(a).is_err() {
                    return;
                }
            }
        });
    let set = |s: UpdateState| {
        if let Ok(mut g) = state.lock() {
            *g = s.clone();
        }
        let _ = bus.send(Bus::Update(s));
    };
    updater.run(&rx, &set, &user_idle, &|| {
        // Let in-flight control replies reach the CLI first.
        std::thread::sleep(Duration::from_millis(300));
        std::process::exit(0)
    });
}
