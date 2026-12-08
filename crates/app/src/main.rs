//! `daily`: with no arguments, opens the app window. With a subcommand, it
//! is the control CLI an agent uses (`daily setup|status|sources|sync|update`).
//! The CLI talks to a running app over the local unix socket; when the app is
//! not running it works on the store directly. Output is JSON.

mod runtime;
mod startup;
mod theme;
mod ui;

use clap::{Parser, Subcommand};
use daily_agentlink::{Request, UpdateAction};
use daily_core::SourceKind;
use daily_store::Store;
use std::process::ExitCode;
use std::time::Duration;

#[derive(Parser)]
#[command(name = "daily", version = daily_updater::CURRENT_VERSION, about = "Daily: your day, local and instant.")]
struct Cli {
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Agent handshake: write ~/.daily/SETUP.md and print the setup prompt.
    Setup {
        /// Mark setup as done (the agent runs this last).
        #[arg(long)]
        complete: bool,
    },
    /// App, source and update status.
    Status,
    /// List, enable or disable sources (mail, calendar, github, ai).
    Sources {
        #[command(subcommand)]
        action: Option<SourcesCmd>,
    },
    /// Sync now (all sources, or one).
    Sync { source: Option<SourceKind> },
    /// Self-update control.
    Update {
        #[arg(value_enum, default_value = "status")]
        action: UpdateCmd,
    },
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
enum SourcesCmd {
    List,
    Enable { source: SourceKind },
    Disable { source: SourceKind },
}

#[derive(Clone, Copy, clap::ValueEnum)]
enum UpdateCmd {
    Check,
    Install,
    Status,
    Rollback,
}

#[derive(Subcommand)]
enum DevCmd {
    /// Fill the cache with fictional fixture data and mark setup done.
    SeedFixtures,
    /// Clear setup state (back to the first-run screen).
    Reset,
}

fn main() -> ExitCode {
    startup::begin();
    let cli = Cli::parse();
    let Some(cmd) = cli.cmd else {
        // Crash-loop guard for a freshly installed update (one small file).
        let updater = daily_updater::Updater::from_env(daily_store::data_dir());
        if let daily_updater::GuardOutcome::RolledBack { .. } =
            daily_updater::startup_guard(&updater.cfg, &updater.current)
        {
            let _ = daily_updater::health::launch(&updater.cfg.install_path);
            return ExitCode::FAILURE;
        }
        return match ui::run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("daily: {e}");
                ExitCode::FAILURE
            }
        };
    };
    match run_cli(cmd) {
        Ok(v) => {
            println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
            ExitCode::SUCCESS
        }
        Err(e) => {
            println!(
                "{}",
                serde_json::json!({ "ok": false, "error": e.to_string() })
            );
            ExitCode::FAILURE
        }
    }
}

/// Ask the running app; `None` if it is not running.
fn ask_app(req: &Request) -> Option<daily_core::Result<serde_json::Value>> {
    let resp =
        daily_agentlink::request(&runtime::socket_path(), req, Duration::from_secs(10)).ok()?;
    Some(if resp.ok {
        Ok(resp.data)
    } else {
        Err(daily_core::Error::Command(resp.error.unwrap_or_default()))
    })
}

fn open_store() -> daily_core::Result<Store> {
    Store::open(&daily_store::default_path())
}

fn run_cli(cmd: Cmd) -> daily_core::Result<serde_json::Value> {
    use serde_json::json;
    match cmd {
        Cmd::Setup { complete: true } => ask_app(&Request::SetupComplete).unwrap_or_else(|| {
            open_store()?.set_setup_complete(true)?;
            Ok(json!({ "setup_complete": true, "app_running": false }))
        }),
        Cmd::Setup { complete: false } => {
            let cli = std::env::current_exe()
                .ok()
                .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()));
            let hs = daily_agentlink::handshake(
                &daily_agentlink::setup_dir(),
                cli.as_deref().unwrap_or("daily"),
            )?;
            Ok(
                json!({ "setup_file": "~/.daily/SETUP.md", "prompt": hs.prompt, "copied_to_clipboard": hs.copied }),
            )
        }
        Cmd::Status => ask_app(&Request::Status).unwrap_or_else(|| {
            runtime::status_json(&open_store()?, &daily_updater::UpdateState::Idle, false)
        }),
        Cmd::Sources {
            action: None | Some(SourcesCmd::List),
        } => ask_app(&Request::Sources)
            .unwrap_or_else(|| Ok(serde_json::to_value(open_store()?.source_statuses()?)?)),
        Cmd::Sources {
            action: Some(SourcesCmd::Enable { source }),
        } => set_source(source, true),
        Cmd::Sources {
            action: Some(SourcesCmd::Disable { source }),
        } => set_source(source, false),
        Cmd::Sync { source } => ask_app(&Request::Sync { source }).unwrap_or_else(|| {
            let mut store = open_store()?;
            let req = source.map_or(runtime::SyncRequest::All, runtime::SyncRequest::One);
            let mut tasks = runtime::sync::tasks(runtime::fixtures_mode(), None);
            runtime::sync::run_pass(&mut store, &mut tasks, req, &|_| {})?;
            Ok(serde_json::to_value(store.source_statuses()?)?)
        }),
        Cmd::Update { action } => {
            let action = match action {
                UpdateCmd::Check => UpdateAction::Check,
                UpdateCmd::Install => UpdateAction::Install,
                UpdateCmd::Status => UpdateAction::Status,
                UpdateCmd::Rollback => UpdateAction::Rollback,
            };
            // Fall back to working locally only when no app listens at all: an
            // app that cut the reply short is restarting into the update.
            let reply = daily_agentlink::request(
                &runtime::socket_path(),
                &Request::Update { action },
                Duration::from_secs(10),
            );
            let not_running = matches!(&reply, Err(daily_core::Error::Io(e))
                if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused));
            if !not_running {
                return match reply {
                    Ok(r) if r.ok => Ok(r.data),
                    Ok(r) => Err(daily_core::Error::Command(r.error.unwrap_or_default())),
                    Err(e) => Err(daily_core::Error::Command(format!(
                        "the running app did not answer ({e}); it may be restarting into an update, see `daily update status`"
                    ))),
                };
            }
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
        Cmd::UpdateWatchdog { version, parent } => {
            let u = daily_updater::Updater::from_env(daily_store::data_dir());
            let out = daily_updater::health::watchdog(
                &u.cfg,
                &version.parse()?,
                parent,
                &daily_updater::health::launch,
            )?;
            Ok(json!(out))
        }
        Cmd::Dev {
            action: DevCmd::SeedFixtures,
        } => {
            open_store()?.save_snapshot(&daily_core::fixtures::snapshot())?;
            Ok(json!({ "seeded": true }))
        }
        Cmd::Dev {
            action: DevCmd::Reset,
        } => {
            open_store()?.set_setup_complete(false)?;
            Ok(json!({ "setup_complete": false }))
        }
    }
}

fn set_source(source: SourceKind, enabled: bool) -> daily_core::Result<serde_json::Value> {
    ask_app(&Request::SetSource { source, enabled }).unwrap_or_else(|| {
        Ok(serde_json::to_value(runtime::set_source(
            &open_store()?,
            source,
            enabled,
        )?)?)
    })
}
