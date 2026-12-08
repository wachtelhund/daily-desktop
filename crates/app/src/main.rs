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
#[command(name = "daily", version, about = "Daily: your day, local and instant.")]
struct Cli {
    /// Open the window, print the time to first frame, and exit.
    #[arg(long)]
    bench_startup: bool,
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
        startup::set_bench(cli.bench_startup);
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
            ask_app(&Request::Update { action }).unwrap_or_else(|| match action {
                UpdateAction::Check | UpdateAction::Status => Ok(json!({
                    "current": daily_updater::CURRENT_VERSION,
                    "update": runtime::update::check_update(&daily_updater::GithubReleases::default()),
                })),
                UpdateAction::Install | UpdateAction::Rollback => Err(daily_core::Error::Command(
                    "install/rollback: not implemented yet (milestone 1)".into(),
                )),
            })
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
