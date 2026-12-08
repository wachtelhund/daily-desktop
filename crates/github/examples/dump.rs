//! Manual smoke test against the real `gh` (read-only).
//!
//! `cargo run -p daily-github --example dump`
//!
//! Prints counts, repository names and titles only: no URLs, logins or bodies.

use daily_core::{CiState, PrRole};
use daily_github::GhCli;
use std::time::Instant;

fn main() {
    let gh = GhCli::default();
    let t = Instant::now();
    let o = match gh.refresh() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    };
    let ms = t.elapsed().as_millis();
    let authored = o
        .prs
        .iter()
        .filter(|d| d.pr.role == PrRole::Authored)
        .count();
    let review = o.prs.len() - authored;
    println!(
        "fetched in {ms} ms: {authored} authored PRs, {review} review requests, {} issues, truncated={}, partial_errors={}",
        o.issues.len(),
        o.truncated,
        o.partial_errors.len()
    );
    for g in o.by_repo() {
        println!(
            "\n{} ({} PRs, {} issues)",
            g.repo,
            g.prs.len(),
            g.issues.len()
        );
        for p in &g.prs {
            let d = o
                .prs
                .iter()
                .find(|d| d.pr.id == p.id)
                .expect("same overview");
            let ci = match p.ci {
                CiState::Passing => "ok",
                CiState::Failing => "FAIL",
                CiState::Pending => "..",
                CiState::None => "-",
            };
            let role = match p.role {
                PrRole::Authored => "mine",
                PrRole::ReviewRequested => "review",
            };
            println!(
                "  PR #{:<5} [{role:>6}] ci={ci:<4} checks={}/{}/{} review={:?}{} {}",
                p.number,
                d.checks.passing,
                d.checks.failing,
                d.checks.pending,
                d.review,
                if p.draft { " draft" } else { "" },
                p.title
            );
        }
        for i in &g.issues {
            println!("  issue #{:<5} {}", i.number, i.title);
        }
    }
    let t = Instant::now();
    let _ = gh.overview();
    println!("\ncached overview() in {} µs", t.elapsed().as_micros());
}
