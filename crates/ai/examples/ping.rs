//! Manual smoke test against the real, logged-in `claude` CLI (never run by tests).
//!
//! ```sh
//! cargo run -p daily-ai --example ping                 # version + tiny ping
//! cargo run -p daily-ai --example ping -- --jobs       # + prioritise fictional fixture mail
//! cargo run -p daily-ai --example ping -- --swedish    # fictional Swedish mail: English insight, Swedish offline draft
//! cargo run -p daily-ai --example ping -- --model sonnet
//! ```
//!
//! Prints only the CLI version, a short ping reply, counts and timings. It sends
//! no real user data: `--jobs` and `--swedish` use fabricated fixtures.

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
    match cli.ask("Reply with exactly one word: pong") {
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
        let h = runner.submit(Job::Prioritize {
            mail: daily_ai::mail_inputs(&mail),
        });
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
            mail: daily_ai::MailInput::from(&mail[0]),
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

    if args.iter().any(|a| a == "--swedish") {
        swedish_smoke(daily_ai::ClaudeCli::default().with_model(model));
    }
}

/// A fabricated Swedish email (input on purpose): the insight must be English,
/// the offline draft Swedish (the thread's language).
fn swedish_smoke(cli: daily_ai::ClaudeCli) {
    use daily_ai::{MailInput, RunCtl, language::looks_non_english};
    let mut mail = MailInput::from(&daily_core::fixtures::mail()[0]);
    mail.subject = "Avtal f\u{f6}r pilotprojektet".into(); // english-check: allow-swedish-fixture
    let mail = mail.with_body(
        "Hej! Kan du titta p\u{e5} avtalet innan fredag? Vi beh\u{f6}ver svar.", // english-check: allow-swedish-fixture
    );
    let t = Instant::now();
    match cli.run(
        &Job::MailInsight { mail: mail.clone() },
        &mut RunCtl::default(),
    ) {
        Ok(JobOutput::MailInsight(i)) => println!(
            "insight ({} ms, english={}): {}",
            t.elapsed().as_millis(),
            !looks_non_english(&i.summary),
            truncate_chars(&i.summary, 120)
        ),
        other => println!("insight: {other:?}"),
    }
    let t = Instant::now();
    match cli.run(
        &Job::DraftReply {
            mail,
            instructions: None,
        },
        &mut RunCtl::default(),
    ) {
        Ok(JobOutput::Draft(d)) => println!(
            "offline draft ({} ms, thread language={}): {}",
            t.elapsed().as_millis(),
            looks_non_english(&d),
            truncate_chars(&d.replace('\n', " "), 120)
        ),
        other => println!("draft: {other:?}"),
    }
}
