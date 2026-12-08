//! The `daily` control CLI an agent uses:
//! `daily setup|status|sources|permissions|sync|update|mcp`, each with `--json`.
//!
//! Every command becomes one [`Request`]. It goes to the running app over the unix socket
//! (`~/.daily/daily.sock`); when the app is not running it is handled directly on the store.
//! `daily mcp` serves the same requests as MCP tools over stdio.

use crate::{link, runtime};
use clap::{Parser, Subcommand, ValueEnum};
use daily_agentlink::{Request, Response, UpdateAction};
use daily_core::{Permission, SourceKind, SourceState};
use daily_store::Store;
use serde_json::{Value, json};
use std::process::ExitCode;
use std::time::Duration;

#[derive(Parser)]
#[command(name = "daily", version = daily_updater::CURRENT_VERSION, about = "Daily: your day, local and instant.")]
pub struct Cli {
    /// Print machine-readable JSON instead of text.
    #[arg(long, global = true)]
    pub json: bool,
    /// Open the window, print the time to first frame, and exit.
    #[arg(long)]
    pub bench_startup: bool,
    /// Open the Mail page, scroll it every frame, print frame-time stats, and exit.
    #[arg(long)]
    pub bench_scroll: bool,
    /// Cycle pages, palette and boot motion every frame; print frame-time p50/p99 and exit.
    #[arg(long)]
    pub bench_anim: bool,
    #[command(subcommand)]
    pub cmd: Option<Cmd>,
}

#[derive(Subcommand)]
pub enum Cmd {
    /// Agent handshake: write ~/.daily/SETUP.md and setup.json, print the setup prompt.
    Setup {
        /// Mark setup as done (the agent runs this last).
        #[arg(long)]
        complete: bool,
        /// Also copy the prompt to the clipboard.
        #[arg(long)]
        copy: bool,
    },
    /// App, source, permission and update status, with the next setup steps.
    Status,
    /// List, enable, disable or test sources (mail, calendar, github, ai).
    Sources {
        #[command(subcommand)]
        action: Option<SourcesCmd>,
    },
    /// macOS privacy permissions: check, or request one (the user clicks).
    Permissions {
        #[command(subcommand)]
        action: Option<PermissionsCmd>,
    },
    /// Sync now (all sources, or one).
    Sync { source: Option<SourceKind> },
    /// Self-update control.
    Update {
        #[arg(value_enum, default_value = "status")]
        action: UpdateCmd,
    },
    /// Serve the control tools as an MCP server over stdio.
    Mcp,
    /// Internal: the post-update watchdog, run from the previous bundle.
    #[command(name = "__update-watchdog", hide = true)]
    UpdateWatchdog {
        #[arg(long)]
        version: String,
        #[arg(long)]
        parent: Option<u32>,
    },
    /// Development helpers.
    #[command(hide = true)]
    Dev {
        #[command(subcommand)]
        action: DevCmd,
    },
}

#[derive(Subcommand)]
pub enum SourcesCmd {
    List,
    Enable {
        source: SourceKind,
    },
    Disable {
        source: SourceKind,
    },
    /// Same as `enable`, or `--disable`.
    Configure {
        source: SourceKind,
        #[arg(long)]
        disable: bool,
    },
    /// Check a source can work (tool signed in, permission granted). Exit code 1 if not.
    Test {
        source: SourceKind,
    },
}

#[derive(Subcommand)]
pub enum PermissionsCmd {
    Check,
    /// Show the macOS prompt or open the System Settings pane.
    Request {
        #[arg(value_enum)]
        permission: PermArg,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum PermArg {
    Calendar,
    #[value(name = "full_disk_access", alias = "full-disk-access", alias = "fda")]
    FullDiskAccess,
    Automation,
}

impl From<PermArg> for Permission {
    fn from(p: PermArg) -> Self {
        match p {
            PermArg::Calendar => Permission::Calendar,
            PermArg::FullDiskAccess => Permission::FullDiskAccess,
            PermArg::Automation => Permission::Automation,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub enum UpdateCmd {
    Check,
    Install,
    Status,
    Rollback,
}

#[derive(Subcommand)]
pub enum DevCmd {
    /// Fill the cache with fictional fixture data and mark setup done.
    SeedFixtures {
        /// Also add this many fictional mails (list/scroll benchmarks).
        #[arg(long, default_value_t = 0)]
        mail: usize,
    },
    /// Clear setup state (back to the first-run screen).
    Reset,
}

/// What a command printed, and whether it succeeded.
struct Out {
    value: Value,
    ok: bool,
    kind: Kind,
}

#[derive(Clone, Copy)]
enum Kind {
    Status,
    Sources,
    Permissions,
    Test,
    Setup,
    Other,
}

pub fn run(cli: Cli, cmd: Cmd) -> ExitCode {
    if matches!(cmd, Cmd::Mcp) {
        let stdin = std::io::stdin().lock();
        let stdout = std::io::stdout().lock();
        return match daily_agentlink::mcp::serve(stdin, stdout, &|r| to_response(dispatch(r))) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("daily mcp: {e}");
                ExitCode::FAILURE
            }
        };
    }
    match run_cmd(cmd) {
        Ok(out) => {
            if cli.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&out.value).unwrap_or_default()
                );
            } else {
                print!("{}", render(out.kind, &out.value));
            }
            if out.ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(e) => {
            if cli.json {
                println!("{}", json!({ "ok": false, "error": e.to_string() }));
            } else {
                eprintln!("daily: {e}");
            }
            ExitCode::FAILURE
        }
    }
}

fn to_response(r: daily_core::Result<Value>) -> Response {
    match r {
        Ok(v) => Response::ok(v),
        Err(e) => Response::err(e.to_string()),
    }
}

/// Ask the running app; `None` if it is not running.
fn ask_app(req: &Request) -> Option<daily_core::Result<Value>> {
    let resp =
        daily_agentlink::request(&runtime::socket_path(), req, Duration::from_secs(15)).ok()?;
    Some(if resp.ok {
        Ok(resp.data)
    } else {
        Err(daily_core::Error::Command(resp.error.unwrap_or_default()))
    })
}

fn open_store() -> daily_core::Result<Store> {
    Store::open(&daily_store::default_path())
}

/// The running app if there is one, else the store directly.
pub fn dispatch(req: Request) -> daily_core::Result<Value> {
    if matches!(req, Request::Update { .. }) {
        return dispatch_update(req);
    }
    ask_app(&req).unwrap_or_else(|| direct(req))
}

/// Updates fall back to working locally only when no app listens at all: an
/// app that cut the reply short is restarting into the update, and a second,
/// local install would swap the new version over itself.
fn dispatch_update(req: Request) -> daily_core::Result<Value> {
    let reply = daily_agentlink::request(&runtime::socket_path(), &req, Duration::from_secs(15));
    match reply {
        Ok(r) if r.ok => Ok(r.data),
        Ok(r) => Err(daily_core::Error::Command(r.error.unwrap_or_default())),
        Err(daily_core::Error::Io(e))
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
            ) =>
        {
            direct(req)
        }
        Err(e) => Err(daily_core::Error::Command(format!(
            "the running app did not answer ({e}); it may be restarting into an update, see `daily update status`"
        ))),
    }
}

/// Handle a request without the app (it is not running).
fn direct(req: Request) -> daily_core::Result<Value> {
    match req {
        Request::Status => {
            runtime::status_json(&open_store()?, &daily_updater::UpdateState::Idle, false)
        }
        Request::Sources => Ok(serde_json::to_value(open_store()?.source_statuses()?)?),
        Request::SetSource { source, enabled } => Ok(serde_json::to_value(runtime::set_source(
            &open_store()?,
            source,
            enabled,
        )?)?),
        Request::TestSource { source } => {
            link::test_source_json(source, &open_store()?.source_statuses()?)
        }
        Request::Permissions => Ok(link::permissions_json(
            &open_store()?.source_statuses()?,
            false,
        )),
        Request::RequestPermission { permission } => {
            link::request_permission(permission, &open_store()?.source_statuses()?, None)
        }
        Request::Sync { source } => {
            let mut store = open_store()?;
            let req = source.map_or(runtime::SyncRequest::All, runtime::SyncRequest::One);
            let mut tasks = runtime::sync::tasks(runtime::fixtures_mode(), None);
            runtime::sync::run_pass(&mut store, &mut tasks, req, &|_| {})?;
            Ok(serde_json::to_value(store.source_statuses()?)?)
        }
        Request::SetupComplete => {
            open_store()?.set_setup_complete(true)?;
            Ok(json!({ "setup_complete": true, "app_running": false }))
        }
        Request::Update { action } => {
            // No app running: do the work here (no relaunch).
            let u = daily_updater::Updater::from_env(daily_store::data_dir());
            let mut out = json!({ "app_running": false });
            match action {
                UpdateAction::Status => {}
                UpdateAction::Check => out["update"] = json!(runtime::update::check_update(&u)),
                UpdateAction::Install => out["installed"] = json!(u.install_now()?),
                UpdateAction::Rollback => {
                    let (from, to) = u.rollback()?;
                    out["rolled_back"] = json!({ "from": from, "to": to });
                }
            }
            out["details"] = u.status();
            Ok(out)
        }
    }
}

fn run_cmd(cmd: Cmd) -> daily_core::Result<Out> {
    let out = |kind, value| Out {
        value,
        ok: true,
        kind,
    };
    Ok(match cmd {
        Cmd::Setup { complete: true, .. } => out(Kind::Other, dispatch(Request::SetupComplete)?),
        Cmd::Setup {
            complete: false,
            copy,
        } => {
            let cli = daily_agentlink::current_cli();
            let mut hs = daily_agentlink::setup::write_setup_files(
                &daily_agentlink::setup_dir(),
                &cli,
                &daily_agentlink::setup::home_dir(),
            )?;
            if copy {
                hs.copied = daily_agentlink::copy_to_clipboard(&hs.prompt).is_ok();
            }
            // Lets a running app know an agent is here (moves the first-run screen along).
            let status = dispatch(Request::Status).ok();
            let mut v = serde_json::to_value(&hs)?;
            if let (Some(o), Some(s)) = (v.as_object_mut(), status) {
                o.insert("app_running".into(), s["app_running"].clone());
                o.insert("next_steps".into(), s["next_steps"].clone());
            }
            out(Kind::Setup, v)
        }
        Cmd::Status => out(Kind::Status, dispatch(Request::Status)?),
        Cmd::Sources { action } => match action {
            None | Some(SourcesCmd::List) => out(Kind::Sources, dispatch(Request::Sources)?),
            Some(SourcesCmd::Enable { source }) => set_source(source, true)?,
            Some(SourcesCmd::Disable { source }) => set_source(source, false)?,
            Some(SourcesCmd::Configure { source, disable }) => set_source(source, !disable)?,
            Some(SourcesCmd::Test { source }) => {
                let v = dispatch(Request::TestSource { source })?;
                Out {
                    ok: v["ok"] == true,
                    value: v,
                    kind: Kind::Test,
                }
            }
        },
        Cmd::Permissions { action } => match action {
            None | Some(PermissionsCmd::Check) => {
                out(Kind::Permissions, dispatch(Request::Permissions)?)
            }
            Some(PermissionsCmd::Request { permission }) => out(
                Kind::Other,
                dispatch(Request::RequestPermission {
                    permission: permission.into(),
                })?,
            ),
        },
        Cmd::Sync { source } => out(Kind::Other, dispatch(Request::Sync { source })?),
        Cmd::Update { action } => {
            let action = match action {
                UpdateCmd::Check => UpdateAction::Check,
                UpdateCmd::Install => UpdateAction::Install,
                UpdateCmd::Status => UpdateAction::Status,
                UpdateCmd::Rollback => UpdateAction::Rollback,
            };
            out(Kind::Other, dispatch(Request::Update { action })?)
        }
        Cmd::Mcp => out(Kind::Other, Value::Null),
        Cmd::UpdateWatchdog { version, parent } => {
            let u = daily_updater::Updater::from_env(daily_store::data_dir());
            let res = daily_updater::health::watchdog(
                &u.cfg,
                &version.parse()?,
                parent,
                &daily_updater::health::launch,
            )?;
            out(Kind::Other, json!(res))
        }
        Cmd::Dev {
            action: DevCmd::SeedFixtures { mail },
        } => {
            let mut store = open_store()?;
            store.save_snapshot(&daily_core::fixtures::snapshot())?;
            if mail > 0 {
                store.upsert(&daily_core::fixtures::bulk_mail(mail))?;
            }
            out(Kind::Other, json!({ "seeded": true, "extra_mail": mail }))
        }
        Cmd::Dev {
            action: DevCmd::Reset,
        } => {
            open_store()?.set_setup_complete(false)?;
            out(Kind::Other, json!({ "setup_complete": false }))
        }
    })
}

fn set_source(source: SourceKind, enabled: bool) -> daily_core::Result<Out> {
    Ok(Out {
        value: dispatch(Request::SetSource { source, enabled })?,
        ok: true,
        kind: Kind::Sources,
    })
}

// ---------------------------------------------------------------------------
// Text output
// ---------------------------------------------------------------------------

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

fn source_line(v: &Value) -> String {
    let enabled = v["enabled"].as_bool().unwrap_or(false);
    let state: SourceState = serde_json::from_value(v["state"].clone()).unwrap_or(SourceState::Off);
    let mark = match (&state, enabled) {
        (_, false) | (SourceState::Off, _) => "○",
        (SourceState::Ok, _) => "✓",
        (SourceState::Syncing, _) => "…",
        _ => "✗",
    };
    let detail = match &state {
        _ if !enabled => "off".to_owned(),
        SourceState::Ok => format!("ok · {} items", v["item_count"]),
        other => other.describe_en(),
    };
    let mut line = format!("  {mark} {:<9} {detail}\n", s(&v["kind"]));
    if enabled && state.needs_action() {
        line.push_str(&format!("              sv: {}\n", state.describe_sv()));
    }
    line
}

fn perm_line(v: &Value) -> String {
    let mark = match s(&v["grant"]) {
        "granted" => "✓",
        "denied" => "✗",
        _ => "?",
    };
    format!(
        "  {mark} {:<17} {} · {}\n",
        s(&v["permission"]).replace('_', " "),
        s(&v["grant"]),
        s(&v["binary"])
    )
}

fn render(kind: Kind, v: &Value) -> String {
    let mut o = String::new();
    match kind {
        Kind::Status => {
            o.push_str(&format!(
                "Daily v{} · app {} · setup {} · sources {} ready{}\n",
                s(&v["version"]),
                if v["app_running"] == true {
                    "running"
                } else {
                    "not running"
                },
                if v["setup_complete"] == true {
                    "complete"
                } else {
                    "not complete"
                },
                s(&v["progress"]),
                if v["ready"] == true { " ✓" } else { "" },
            ));
            o.push_str("Sources:\n");
            for x in v["sources"].as_array().into_iter().flatten() {
                o.push_str(&source_line(x));
            }
            o.push_str("Permissions:\n");
            for x in v["permissions"].as_array().into_iter().flatten() {
                o.push_str(&perm_line(x));
            }
            let steps: Vec<&Value> = v["next_steps"].as_array().into_iter().flatten().collect();
            if steps.is_empty() {
                o.push_str("All green. Nothing left to do.\n");
            } else {
                o.push_str("Next steps:\n");
                for (i, st) in steps.iter().enumerate() {
                    o.push_str(&format!("  {}. {}\n", i + 1, s(st)));
                }
            }
        }
        Kind::Sources => match v {
            Value::Array(a) => a.iter().for_each(|x| o.push_str(&source_line(x))),
            one => o.push_str(&source_line(one)),
        },
        Kind::Permissions => {
            for x in v["permissions"].as_array().into_iter().flatten() {
                o.push_str(&perm_line(x));
                o.push_str(&format!("      {}\n", s(&x["how"])));
            }
        }
        Kind::Test => o.push_str(&format!(
            "{} {}: {}\n",
            if v["ok"] == true { "✓" } else { "✗" },
            s(&v["source"]),
            s(&v["detail"])
        )),
        Kind::Setup => {
            o.push_str(&format!(
                "Wrote {} and {}.\nRead {} and follow it.\n",
                s(&v["setup_file"]),
                s(&v["setup_json"]),
                s(&v["setup_file"])
            ));
            if v["copied"] == true {
                o.push_str("Prompt copied to the clipboard.\n");
            }
            o.push_str(&format!("\nPrompt:\n{}\n", s(&v["prompt"])));
        }
        Kind::Other => {
            o.push_str(&serde_json::to_string_pretty(v).unwrap_or_default());
            o.push('\n');
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn parses_agent_commands() {
        let p = |args: &[&str]| Cli::try_parse_from(args).map(|c| (c.json, c.cmd.is_some()));
        assert_eq!(p(&["daily", "status", "--json"]).unwrap(), (true, true));
        assert!(p(&["daily", "--json", "sources", "test", "github"]).is_ok());
        assert!(p(&["daily", "sources", "enable", "mail"]).is_ok());
        assert!(p(&["daily", "sources", "configure", "ai", "--disable"]).is_ok());
        assert!(p(&["daily", "permissions", "request", "full_disk_access"]).is_ok());
        assert!(p(&["daily", "permissions", "request", "fda"]).is_ok());
        assert!(p(&["daily", "permissions"]).is_ok());
        assert!(p(&["daily", "sync", "github"]).is_ok());
        assert!(p(&["daily", "setup", "--complete"]).is_ok());
        assert!(p(&["daily", "mcp"]).is_ok());
        assert_eq!(p(&["daily"]).unwrap(), (false, false));
        assert!(p(&["daily", "sources", "enable", "fax"]).is_err());
    }

    #[test]
    fn status_renders_text() {
        let store = Store::open_in_memory().unwrap();
        runtime::set_source(&store, SourceKind::Github, true).unwrap();
        let v = runtime::status_json(&store, &daily_updater::UpdateState::Idle, false).unwrap();
        let t = render(Kind::Status, &v);
        assert!(t.contains("app not running"));
        assert!(t.contains("sources 0/4 ready"));
        assert!(t.contains("github"));
        assert!(t.contains("Next steps:"));
        assert!(t.contains("setup --complete"));
        let line = source_line(&json!({
            "kind": "mail", "enabled": true, "item_count": 0,
            "state": {"state": "setup_needed", "tool": "mail", "hint": "Mail has no account: open Mail and add an account"}
        }));
        assert!(line.contains("✗ mail      setup needed: Mail has no account"));
        assert!(line.contains("sv: Mail har inget konto"));
        let line = source_line(&json!({
            "kind": "calendar", "enabled": true, "item_count": 0,
            "state": {"state": "permission_needed", "permission": "calendar", "binary": "Daily.app"}
        }));
        assert!(line.contains("needs Calendar for Daily.app"));
        let t = render(
            Kind::Test,
            &json!({"source": "ai", "ok": false, "detail": "missing"}),
        );
        assert_eq!(t, "✗ ai: missing\n");
    }
}
