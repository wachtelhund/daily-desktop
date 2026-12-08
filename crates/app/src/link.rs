//! Glue between the agent link (`daily-agentlink`) and the app: the control requests that are
//! more than a store read/write. Shared by the socket handler (app running) and the CLI fallback
//! (app not running). Runs on worker / CLI threads only, never on the UI thread.

use daily_agentlink::permissions::{self, Grant};
use daily_agentlink::state;
use daily_core::{Permission, Result, SourceKind, SourceStatus};
use serde_json::{Value, json};
use std::path::PathBuf;

fn exe() -> PathBuf {
    std::env::current_exe().unwrap_or_else(|_| PathBuf::from("daily"))
}

/// Fields `daily status` adds for the agent: `ready`, `progress`, `next_steps`, `permissions`.
pub fn augment_status(v: &mut Value, sources: &[SourceStatus], setup_complete: bool) {
    let (green, total) = state::progress(sources);
    let cli = daily_agentlink::current_cli();
    if let Some(o) = v.as_object_mut() {
        o.insert("ready".into(), json!(green == total));
        o.insert("checklist".into(), json!(checklist(sources)));
        o.insert("progress".into(), json!(format!("{green}/{total}")));
        o.insert(
            "next_steps".into(),
            json!(state::next_steps(sources, setup_complete, &cli)),
        );
        o.insert(
            "permissions".into(),
            json!(permissions::check(
                &daily_agentlink::setup::home_dir(),
                &exe(),
                sources
            )),
        );
        o.insert(
            "socket".into(),
            json!(daily_agentlink::tilde(&daily_agentlink::socket_path())),
        );
    }
}

/// One row per source for the agent and the first-run screen: plain English and Swedish.
pub fn checklist(sources: &[SourceStatus]) -> Vec<Value> {
    SourceKind::ALL
        .iter()
        .map(|k| {
            let st = sources.iter().find(|s| s.kind == *k);
            let enabled = st.is_some_and(|s| s.enabled);
            let state = st
                .filter(|s| s.enabled)
                .map_or(daily_core::SourceState::Off, |s| s.state.clone());
            json!({
                "source": k,
                "enabled": enabled,
                "green": st.is_some_and(state::is_green),
                "needs_action": state.needs_action(),
                "en": if enabled { state.describe_en() } else { "not enabled yet".to_owned() },
                "sv": if enabled { state.describe_sv() } else { "inte påslagen än".to_owned() },
            })
        })
        .collect()
}

pub fn permissions_json(sources: &[SourceStatus], app_running: bool) -> Value {
    json!({
        "probed_by": if app_running { "app" } else { "cli" },
        "permissions": permissions::check(&daily_agentlink::setup::home_dir(), &exe(), sources),
    })
}

pub fn test_source_json(kind: SourceKind, sources: &[SourceStatus]) -> Result<Value> {
    let r = permissions::test_source(
        kind,
        &daily_agentlink::setup::home_dir(),
        sources,
        &permissions::command_succeeds,
    );
    Ok(serde_json::to_value(r)?)
}

/// What `permissions.request` does. Calendar: the app asks through EventKit on the next calendar
/// sync (`queue_calendar_sync`); System Settings opens only once access was denied. Full Disk
/// Access and Automation have no prompt API, so their System Settings pane opens.
pub fn request_permission(
    p: Permission,
    sources: &[SourceStatus],
    queue_calendar_sync: Option<&dyn Fn()>,
) -> Result<Value> {
    let home = daily_agentlink::setup::home_dir();
    let status = permissions::check(&home, &exe(), sources)
        .into_iter()
        .find(|s| s.permission == p);
    let grant = status.as_ref().map_or(Grant::Unknown, |s| s.grant);
    let binary = permissions::responsible_binary(&exe());
    let mut queued = false;
    let mut opened = false;
    if grant != Grant::Granted {
        match (p, queue_calendar_sync) {
            (Permission::Calendar, Some(q)) if grant == Grant::Unknown => {
                q();
                queued = true;
            }
            _ => {
                permissions::open_settings(p)?;
                opened = true;
            }
        }
    }
    let ask_user = match (grant, queued, opened) {
        (Grant::Granted, ..) => format!("{p} is already granted."),
        (_, true, _) => format!(
            "macOS will show a {p} prompt for {binary}; ask the user to click Allow, then run `daily status`."
        ),
        _ => format!(
            "System Settings is open at {p}. Ask the user to turn on {binary} there (add it with + if it is missing), then restart Daily and run `daily status`."
        ),
    };
    Ok(json!({
        "permission": p,
        "grant": grant,
        "binary": binary,
        "queued_sync": queued,
        "opened_settings": opened,
        "ask_user": ask_user,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_gets_agent_fields() {
        let sources: Vec<SourceStatus> = SourceKind::ALL.map(SourceStatus::off).to_vec();
        let mut v = json!({ "version": "x" });
        augment_status(&mut v, &sources, false);
        assert_eq!(v["ready"], false);
        assert_eq!(v["progress"], "0/4");
        assert_eq!(v["next_steps"].as_array().unwrap().len(), 5);
        assert_eq!(v["permissions"].as_array().unwrap().len(), 3);
        assert_eq!(v["checklist"].as_array().unwrap().len(), 4);
        assert_eq!(v["checklist"][0]["en"], "not enabled yet");
        assert!(v["socket"].as_str().unwrap().ends_with("daily.sock"));
    }

    #[test]
    fn calendar_request_queues_a_sync_in_the_app() {
        let sources: Vec<SourceStatus> = SourceKind::ALL.map(SourceStatus::off).to_vec();
        let hit = std::cell::Cell::new(false);
        let q = || hit.set(true);
        let v = request_permission(Permission::Calendar, &sources, Some(&q)).unwrap();
        assert!(hit.get());
        assert_eq!(v["queued_sync"], true);
        assert_eq!(v["opened_settings"], false);
        assert!(v["ask_user"].as_str().unwrap().contains("Allow"));
    }
}
