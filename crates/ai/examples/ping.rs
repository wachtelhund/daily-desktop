//! Manual smoke test against the real, logged-in `claude` CLI (never run by tests).
//!
//! ```sh
//! cargo run -p daily-ai --example ping                 # version + tiny ping
//! cargo run -p daily-ai --example ping -- --jobs       # + prioritise fictional fixture mail
//! cargo run -p daily-ai --example ping -- --model sonnet
//! ```
//!
//! Prints only the CLI version, a short ping reply, counts and timings. It sends
//! no real user data: `--jobs` uses the fabricated fixtures from `daily-core`.

use daily_ai::{ClaudeCli, Job, JobEvent, JobOutput, parse::truncate_chars};
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let model = args
        .iter()
        .position(|a| a == "--model")
        .and_then(|i| args.get(i + 1).cloned())
        .unwrap_or_else(|| "haiku".into());
    let cli = ClaudeCli::default().with_model(model.clone());

    match cli.probe() {
        Ok(v) => println!("claude: {v}"),
        Err(e) => {
            eprintln!("claude not ready: {e}");
            std::process::exit(2);
        }
    }

    let t = Instant::now();
    match cli.ask("Svara exakt med ett ord: pong") {
        Ok(r) => println!(
            "ping ({model}): {:?} in {} ms",
            truncate_chars(r.trim(), 40),
            t.elapsed().as_millis()
        ),
        Err(e) => {
            eprintln!("ping failed: {e}");
            std::process::exit(1);
        }
    }

    if args.iter().any(|a| a == "--jobs") {
        let mail = daily_core::fixtures::mail();
        let runner = daily_ai::AiRunner::new(cli, 2, None);
        let t = Instant::now();
        let h = runner.submit(Job::Prioritize { mail: mail.clone() });
        match h.wait() {
            Ok(JobOutput::Priorities(v)) => println!(
                "prioritize: {}/{} fixture mails scored in {} ms",
                v.len(),
                mail.len(),
                t.elapsed().as_millis()
            ),
            other => println!("prioritize: {other:?}"),
        }

        let t = Instant::now();
        let h = runner.submit(Job::DraftReply {
            mail: mail[0].clone(),
            body: mail[0].snippet.clone(),
            instructions: None,
        });
        let mut deltas = 0;
        for ev in h.events().iter() {
            match ev {
                JobEvent::Partial(_) => deltas += 1,
                JobEvent::Done(JobOutput::Draft(d)) => {
                    println!(
                        "draft: {} chars, {deltas} streamed chunks, {} ms",
                        d.chars().count(),
                        t.elapsed().as_millis()
                    );
                    break;
                }
                JobEvent::Failed(e) => {
                    println!("draft failed: {e}");
                    break;
                }
                _ => {}
            }
        }
    }
}
