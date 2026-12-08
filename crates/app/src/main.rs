//! `daily`: with no arguments, opens the app window. With a subcommand, it
//! is the control CLI an agent uses (`daily setup|status|sources|permissions|sync|update|mcp`);
//! see [`cli`]. The CLI talks to a running app over the local unix socket; when the app is
//! not running it works on the store directly.

mod agent;
mod agent_req;
mod cli;
mod ingest;
mod jobs;
mod link;
mod motion;
mod notify;
mod providers;
mod runtime;
mod startup;
mod theme;
mod ui;
mod vlist;

use clap::Parser;
use std::process::ExitCode;
fn main() -> ExitCode {
    startup::begin();
    let mut args = cli::Cli::parse();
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
        startup::set_bench_scroll(args.bench_scroll);
        startup::set_bench_anim(args.bench_anim);
        return match ui::run() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("daily: {e}");
                ExitCode::FAILURE
            }
        };
    };
    cli::run(args, cmd)
}
