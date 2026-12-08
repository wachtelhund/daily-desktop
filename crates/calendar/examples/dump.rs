//! Manual smoke test against the real calendar. Prints counts and the titles
//! of the next 5 events only: no locations, notes, attendees or links.
//!
//!   cargo run -p daily-calendar --example dump            # read
//!   cargo run -p daily-calendar --example dump -- --watch # then print a line per change
//!
//! Needs the Calendar permission (full access) for the binary that runs it:
//! from a terminal, macOS attributes it to the terminal app. On first run the
//! system prompt is shown (the example embeds an Info.plist with the usage
//! string, see build.rs) and the example waits up to 60 s for the answer.

#[cfg(target_os = "macos")]
fn main() {
    use daily_calendar::{Access, CalendarExt, EventBackend, EventKitCalendar};
    use std::time::{Duration, Instant};

    let cal = EventKitCalendar::new();
    let mut access = cal.access();
    println!("access: {access:?}");
    if access == Access::NotDetermined {
        println!("requesting access (answer the system prompt)…");
        access = cal.request_access_blocking(Duration::from_secs(60));
        println!("access: {access:?}");
    }
    if !access.can_read() {
        eprintln!(
            "Calendar permission missing for: {}\n\
             Grant it in System Settings › Privacy & Security › Calendars (Full Access).",
            daily_calendar::EventBackend::binary(&cal)
        );
        std::process::exit(2);
    }

    let t = Instant::now();
    let cals = cal.calendar_list().expect("calendars");
    println!("calendars: {} ({} ms)", cals.len(), t.elapsed().as_millis());

    let today = chrono::Local::now().date_naive();
    let t = Instant::now();
    let day = cal.day(today).expect("day");
    let week = cal.week(today).expect("week");
    println!(
        "today: {} events, this week: {} events ({} ms)",
        day.len(),
        week.len(),
        t.elapsed().as_millis()
    );

    let now = chrono::Utc::now();
    let ahead = daily_core::Window {
        from: now,
        to: now + chrono::Duration::days(30),
    };
    let next: Vec<_> = cal
        .detailed(ahead)
        .expect("events")
        .into_iter()
        .filter(|d| d.event.start >= now)
        .take(5)
        .collect();
    println!("next {}:", next.len());
    for d in &next {
        let start = d.event.start.with_timezone(&chrono::Local);
        println!("  {}  {}", start.format("%a %d %b %H:%M"), d.event.title);
    }

    if std::env::args().any(|a| a == "--watch") {
        let changes = cal.subscribe();
        println!("watching for changes (Ctrl-C to stop)…");
        while changes.wait_settled(Duration::from_millis(300)) {
            let n = cal.week(today).map(|v| v.len()).unwrap_or(0);
            println!("changed: this week now has {n} events");
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn main() {
    eprintln!("EventKit is only available on macOS");
}
