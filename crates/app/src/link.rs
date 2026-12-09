//! Glue between the agent link (`daily-agentlink`) and the app: the control requests that are
//! more than a store read/write. Shared by the socket handler (app running) and the CLI fallback
//! (app not running). Runs on worker / CLI threads only, never on the UI thread.

use crate::providers;
use daily_agentlink::permissions::{self, Grant};
use daily_agentlink::state;
use daily_core::{Permission, ProviderId, Result, SourceKind, SourceState, SourceStatus};
use daily_store::Store;
use serde_json::{Value, json};
use std::path::PathBuf;

fn exe() -> PathBuf {
    std::env::current_exe()
        .map(|e| daily_agentlink::setup::prefer_nod(&e))
        .unwrap_or_else(|_| PathBuf::from("nod"))
}

/// `sources.configure` in full: the Arc base URL first (Arc only), then [`configure_source`].
pub fn configure(
    store: &mut Store,
    kind: SourceKind,
    enabled: bool,
    provider: Option<ProviderId>,
    base_url: Option<&str>,
    me: Option<&[String]>,
) -> Result<(SourceStatus, bool)> {
    if let Some(me) = me {
        if kind != SourceKind::Mail {
            return Err(daily_core::Error::Command(
                "--me is only for the mail source".into(),
            ));
        }
        providers::set_mail_me(store, me)?;
        crate::agent::refresh_reply_guards(store, chrono::Utc::now())?;
    }
    if let Some(url) = base_url {
        if kind != SourceKind::Arc {
            return Err(daily_core::Error::Command(
                "--base-url is only for the arc source".into(),
            ));
        }
        providers::set_arc_base(store, url)?;
    }
    configure_source(store, kind, enabled, provider)
}

/// Enable/disable a source and optionally switch its provider. Returns the new status and
/// whether the provider changed (the source's cache was then cleared).
pub fn configure_source(
    store: &mut Store,
    kind: SourceKind,
    enabled: bool,
    provider: Option<ProviderId>,
) -> Result<(SourceStatus, bool)> {
    configure_source_in(
        store,
        kind,
        enabled,
        provider,
        crate::runtime::fixtures_mode(),
    )
}

/// [`configure_source`] with demo mode passed in (tests must not depend on the environment).
fn configure_source_in(
    store: &mut Store,
    kind: SourceKind,
    enabled: bool,
    provider: Option<ProviderId>,
    fixtures: bool,
) -> Result<(SourceStatus, bool)> {
    let switched = match provider {
        Some(p) => providers::set_provider(store, kind, p)?,
        None => false,
    };
    let mut s = crate::runtime::set_source(store, kind, enabled)?;
    if enabled
        && providers::provider_for(store, kind)?.is_some_and(ProviderId::is_push)
        && !fixtures
    {
        // Nothing to poll: the state says what the agent has to push.
        match providers::bridge_check(store, kind, chrono::Utc::now()) {
            Ok(n) => {
                s.state = SourceState::Ok;
                s.item_count = n;
            }
            Err(e) => s.state = SourceState::from_error(&e),
        }
        store.put_source_status(&s)?;
    }
    Ok((s, switched))
}

/// Whether a permission matters with the current providers (only `macos-local` needs TCC).
fn permission_needed(store: &Store, p: Permission) -> bool {
    let kind = match p {
        Permission::Calendar => SourceKind::Calendar,
        Permission::FullDiskAccess | Permission::Automation => SourceKind::Mail,
    };
    providers::provider_for(store, kind).ok().flatten() == Some(ProviderId::MacosLocal)
}

/// Permissions with a `needed` flag for the current providers.
pub fn permissions_for(store: &Store, sources: &[SourceStatus]) -> Vec<Value> {
    permissions::check(&daily_agentlink::setup::home_dir(), &exe(), sources)
        .into_iter()
        .map(|p| {
            let mut v = json!(p);
            v["needed"] = json!(permission_needed(store, p.permission));
            v
        })
        .collect()
}

/// Fields `nod status` adds for the agent: `ready`, `progress`, `checklist`, `providers`,
/// `next_steps`, `permissions`, `socket`.
pub fn augment_status(
    v: &mut Value,
    store: &Store,
    sources: &[SourceStatus],
    setup_complete: bool,
) {
    let (green, total) = state::progress(sources);
    let cli = daily_agentlink::current_cli();
    let now = chrono::Utc::now();
    if let Some(o) = v.as_object_mut() {
        o.insert("ready".into(), json!(green == total));
        o.insert("checklist".into(), json!(checklist(store, sources)));
        o.insert(
            "providers".into(),
            json!({
                "mail": providers::info_json(store, SourceKind::Mail, now),
                "calendar": providers::info_json(store, SourceKind::Calendar, now),
            }),
        );
        o.insert("progress".into(), json!(format!("{green}/{total}")));
        o.insert(
            "next_steps".into(),
            json!(state::next_steps(sources, setup_complete, &cli)),
        );
        o.insert("permissions".into(), json!(permissions_for(store, sources)));
        o.insert(
            "socket".into(),
            json!(daily_agentlink::tilde(&daily_agentlink::socket_path())),
        );
    }
}

/// One row per source for the agent and the first-run screen, in plain English.
pub fn checklist(store: &Store, sources: &[SourceStatus]) -> Vec<Value> {
    SourceKind::ALL
        .iter()
        .filter(|k| {
            // Optional sources (Arc) join the checklist once enabled.
            !state::is_optional(**k) || sources.iter().any(|s| s.kind == **k && s.enabled)
        })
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
                "provider": providers::provider_for(store, *k).ok().flatten(),
                "text": if enabled { state.describe() } else { "not enabled yet".to_owned() },
            })
        })
        .collect()
}

pub fn permissions_json(store: &Store, sources: &[SourceStatus], app_running: bool) -> Value {
    json!({
        "probed_by": if app_running { "app" } else { "cli" },
        "permissions": permissions_for(store, sources),
    })
}

/// `sources.test` for a pushed source (`None`: the source is polled; probe it instead).
pub fn bridge_test(store: &Store, kind: SourceKind) -> Result<Option<Value>> {
    if !providers::provider_for(store, kind)?.is_some_and(ProviderId::is_push) {
        return Ok(None);
    }
    let (ok, detail) = match providers::bridge_check(store, kind, chrono::Utc::now()) {
        Ok(n) => (true, format!("agent-bridge: {n} items pushed, fresh")),
        Err(daily_core::Error::SetupNeeded { hint, .. }) => (false, hint),
        Err(e) => (false, e.to_string()),
    };
    Ok(Some(
        json!({ "source": kind, "provider": ProviderId::AgentBridge, "ok": ok, "detail": detail }),
    ))
}

/// `sources.test` for a polled source: exit codes and metadata only (runs subprocesses).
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
            "macOS will show a {p} prompt for {binary}; ask the user to click Allow, then run `nod status`."
        ),
        _ => format!(
            "System Settings is open at {p}. Ask the user to turn on {binary} there (add it with + if it is missing), then restart Quest! and run `nod status`."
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
        let store = Store::open_in_memory().unwrap();
        let sources: Vec<SourceStatus> = SourceKind::ALL.map(SourceStatus::off).to_vec();
        let mut v = json!({ "version": "x" });
        augment_status(&mut v, &store, &sources, false);
        assert_eq!(v["ready"], false);
        // Fresh install: mail + calendar; GitHub and AI are optional local sources.
        assert_eq!(v["progress"], "0/2");
        assert_eq!(v["next_steps"].as_array().unwrap().len(), 3);
        assert_eq!(v["permissions"].as_array().unwrap().len(), 3);
        assert_eq!(v["checklist"].as_array().unwrap().len(), 2);
        assert_eq!(v["checklist"][0]["text"], "not enabled yet");
        assert_eq!(v["checklist"][0]["provider"], "agent-bridge");
        assert_eq!(v["checklist"][2]["provider"], serde_json::Value::Null);
        assert_eq!(v["providers"]["mail"]["provider"], "agent-bridge");
        // agent-bridge needs no macOS permission.
        assert!(
            v["permissions"]
                .as_array()
                .unwrap()
                .iter()
                .all(|p| p["needed"] == false)
        );
        assert!(v["socket"].as_str().unwrap().ends_with("nod.sock"));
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

    #[test]
    fn enabling_a_pushed_source_says_what_to_push() {
        let mut store = Store::open_in_memory().unwrap();
        let (s, switched) =
            configure_source_in(&mut store, SourceKind::Mail, true, None, false).unwrap();
        assert!(!switched);
        match s.state {
            SourceState::SetupNeeded { tool, hint } => {
                assert_eq!(tool, "agent-bridge");
                assert!(hint.contains("nod ingest mail"), "{hint}");
            }
            other => panic!("{other:?}"),
        }
        let (_, switched) = configure_source_in(
            &mut store,
            SourceKind::Mail,
            true,
            Some(ProviderId::MacosLocal),
            false,
        )
        .unwrap();
        assert!(switched);
        assert!(permission_needed(&store, Permission::FullDiskAccess));
        assert!(!permission_needed(&store, Permission::Calendar));
        assert!(
            configure_source(
                &mut store,
                SourceKind::Ai,
                true,
                Some(ProviderId::MacosLocal)
            )
            .is_err()
        );
    }
}
