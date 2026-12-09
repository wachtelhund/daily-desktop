//! Development-build helpers for end-to-end scripts (scripts/clean-e2e.sh). Owner:
//! daily-update. Release builds refuse both, so nothing here is reachable in a shipped app.

use daily_core::matters::MatterRef;
use daily_core::{Error, Result};
use serde_json::{Value, json};

fn debug_only(what: &str) -> Result<()> {
    if cfg!(debug_assertions) {
        Ok(())
    } else {
        Err(Error::Command(format!(
            "{what} is only in development builds"
        )))
    }
}

/// Queue a request to the agent as the UI would (and wake the delivery worker when this is
/// the app's process).
pub fn request(kind: &str, matter_id: String, step_id: Option<String>) -> Result<Value> {
    debug_only("dev request")?;
    let req = match kind {
        // Like "Do it for me" on one step: that step is the one asked for.
        "do_it" | "do-it" => crate::agent::Request::DoIt {
            step_ids: step_id.iter().cloned().collect(),
            matter: MatterRef {
                id: matter_id,
                step_id,
            },
            prompt: None,
        },
        other => {
            return Err(Error::Parse(format!(
                "dev request: unsupported kind {other} (do_it)"
            )));
        }
    };
    let id = crate::agent::request(req)?;
    Ok(json!({ "request_id": id }))
}

/// The app's background threads (sync, agent delivery, pushes, control socket) without a
/// window. Runs until the process is killed.
pub fn headless() -> Result<()> {
    debug_only("dev headless")?;
    crate::startup::first_frame();
    let _handles = crate::runtime::start();
    let Some(bus) = crate::runtime::take_bus() else {
        return Err(Error::Command("runtime already started".into()));
    };
    // Nothing draws: drain the bus so senders never block.
    while bus.recv().is_ok() {}
    Ok(())
}
