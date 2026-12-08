//! `daily`: with no arguments, opens the app window. With a subcommand, it
//! is the control CLI an agent uses (`daily setup|status|sources|permissions|sync|update|mcp`);
//! see [`cli`]. The CLI talks to a running app over the local unix socket; when the app is
//! not running it works on the store directly.

mod cli;
mod jobs;
mod link;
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
        startup::set_bench(args.bench_startup);
        startup::set_bench_scroll(args.bench_scroll);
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
