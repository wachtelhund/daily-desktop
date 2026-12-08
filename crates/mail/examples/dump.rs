//! Manual smoke test against the real local Mail store:
//! `cargo run -p daily-mail --example dump`.
//!
//! Prints counts, timings and the first 5 subjects only: never bodies or
//! addresses.

use daily_core::MailSource;
use daily_mail::LocalMail;
use std::time::Instant;

fn main() {
    let mail = LocalMail::discover();
    let t = Instant::now();
    let (items, cursor) = match mail.recent_since(None, 500) {
        Ok(v) => v,
        Err(e) => {
            println!("mail: {e}");
            std::process::exit(1);
        }
    };
    let list_ms = t.elapsed().as_secs_f64() * 1000.0;
    let count = |f: fn(&daily_core::MailItem) -> bool| items.iter().filter(|m| f(m)).count();
    let threads: std::collections::HashSet<_> =
        items.iter().filter_map(|m| m.thread_id.as_ref()).collect();
    println!(
        "inbox messages: {} (listed in {list_ms:.1} ms)",
        items.len()
    );
    println!(
        "unread: {}  flagged: {}  needs reply: {}  threads: {}  with snippet: {}",
        count(|m| m.unread),
        count(|m| m.flagged),
        count(|m| m.needs_reply),
        threads.len(),
        count(|m| !m.snippet.is_empty()),
    );
    println!("cursor: {}", cursor.0);
    println!("first 5 subjects:");
    for m in items.iter().take(5) {
        println!("  {}  {}", m.received.format("%Y-%m-%d %H:%M"), m.subject);
    }
    if let Some(first) = items.first() {
        let t = Instant::now();
        match mail.body(&first.id) {
            Ok(b) => println!(
                "body of newest: {} chars in {:.1} ms",
                b.chars().count(),
                t.elapsed().as_secs_f64() * 1000.0
            ),
            Err(e) => println!("body of newest: {e}"),
        }
        if let Some(tid) = &first.thread_id {
            match mail.thread(tid) {
                Ok(t) => println!("thread of newest: {} messages", t.len()),
                Err(e) => println!("thread of newest: {e}"),
            }
        }
    }
}
