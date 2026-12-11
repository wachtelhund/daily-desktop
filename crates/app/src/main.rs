//! `nod` (formerly `daily`): with no arguments, opens the app window. With a subcommand, it
//! is the control CLI an agent uses (`nod setup|status|sources|permissions|sync|update|mcp`);
//! see [`cli`]. The CLI talks to a running app over the local unix socket; when the app is
//! not running it works on the store directly.

mod agent;
mod agent_req;
mod appearance;
mod cli;
mod connect;
mod devtools;
mod ingest;
mod jobs;
mod link;
mod memory;
mod motion;
mod notify;
mod onboarding;
mod preferences;
mod proactive;
mod providers;
mod revise;
mod runtime;
mod snooze;
mod startup;
mod theme;
mod ui;

use clap::Parser;
use std::process::ExitCode;
/// Invoked through the pre-0.5 name (`Contents/MacOS/daily`, a link to `nod`)?
fn invoked_as_daily() -> bool {
    std::env::args_os()
        .next()
        .map(std::path::PathBuf::from)
        .is_some_and(|p| p.file_name().is_some_and(|n| n == "daily"))
}

fn main() -> ExitCode {
    startup::begin();
    // v0.5.0: ~/.daily -> ~/.nod, Application Support/Daily -> Nod (once; idempotent, cheap).
    for (old, r) in daily_core::migrate::migrate_on_start() {
        if let Err(e) = r {
            eprintln!("nod: could not move {} to its new name: {e}", old.display());
        }
    }
    let mut args = cli::Cli::parse();
    if args.cmd.is_some() && invoked_as_daily() {
        // stderr only: stdout stays clean JSON for agents.
        eprintln!("note: `daily` is now `nod`; this name still works in this release.");
    }
    let Some(cmd) = args.cmd.take() else {
        // Crash-loop guard for a freshly installed update (one small file).
        let updater = daily_updater::Updater::from_env(daily_store::data_dir());
        if let daily_updater::GuardOutcome::RolledBack { .. } =
            daily_updater::startup_guard(&updater.cfg, &updater.current)
        {
            let _ = daily_updater::health::launch(&updater.cfg.install_path);
            return ExitCode::FAILURE;
        }
        startup::set_bench(args.bench_startup);
        startup::set_bench_anim(args.bench_anim);
        return match ui::run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("nod: {e}");
                ExitCode::FAILURE
            }
        };
    };
    cli::run(args, cmd)
}
