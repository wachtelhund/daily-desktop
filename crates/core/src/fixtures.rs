//! Fictional demo data shared by stub sources, tests and the skeleton UI.
//! Nothing here comes from a real mailbox, calendar or GitHub account.

use crate::*;
use chrono::{Duration as Dur, TimeZone, Timelike};

/// A fixed "now" so fixtures and tests are deterministic.
pub fn now() -> Timestamp {
    Utc.with_ymd_and_hms(2026, 12, 8, 8, 0, 0).unwrap()
}

/// Shift fixture times so they land on today (for the demo UI).
pub fn rebase(ts: Timestamp, today: Timestamp) -> Timestamp {
    let base = now();
    let day = today
        .with_hour(base.hour())
        .and_then(|t| t.with_minute(0))
        .and_then(|t| t.with_second(0))
        .unwrap_or(today);
    ts + (day - base)
}

fn mail_item(
    n: u32,
    from: &str,
    subject: &str,
    snippet: &str,
    mins_ago: i64,
    needs_reply: bool,
) -> MailItem {
    MailItem {
        id: format!("fixture-mail-{n}"),
        thread_id: Some(format!("fixture-thread-{n}")),
        from_name: from.to_owned(),
        from_addr: format!("{}@example.com", from.to_lowercase().replace(' ', ".")),
        subject: subject.to_owned(),
        snippet: snippet.to_owned(),
        received: now() - Dur::minutes(mins_ago),
        unread: mins_ago < 120,
        flagged: false,
        needs_reply,
        mailbox: "INBOX".to_owned(),
    }
}

/// `n` fictional inbox messages, newest first, every 50th needing a reply
/// (for list and store benchmarks).
pub fn bulk_mail(n: usize) -> Vec<MailItem> {
    const FROM: [&str; 6] = [
        "Anna Berg",
        "Johan Lind",
        "Sara Ek",
        "Driftlarm",
        "Nyhetsbrev",
        "Kalle Ström",
    ];
    const SUBJECT: [&str; 5] = [
        "Avstämning",
        "Fråga om offerten",
        "Veckorapport",
        "Möte nästa vecka",
        "Faktura",
    ];
    (0..n)
        .map(|i| {
            let mut m = mail_item(
                i as u32 + 1000,
                FROM[i % FROM.len()],
                SUBJECT[i % SUBJECT.len()],
                "Fiktivt utdrag för test.",
                i as i64 * 11,
                i % 50 == 0,
            );
            m.subject = format!("{} #{i}", m.subject);
            m
        })
        .collect()
}

pub fn mail() -> Vec<MailItem> {
    vec![
        mail_item(
            1,
            "Anna Berg",
            "Avtal för pilotprojektet",
            "Hej! Kan du titta på bilagan innan fredag?",
            25,
            true,
        ),
        mail_item(
            2,
            "Johan Lind",
            "Lunch på torsdag?",
            "Ska vi ses på torsdag kl 12?",
            90,
            true,
        ),
        mail_item(
            3,
            "Driftlarm",
            "Veckorapport: allt grönt",
            "Inga incidenter denna vecka.",
            300,
            false,
        ),
        mail_item(
            4,
            "Sara Ek",
            "Återkoppling på offerten",
            "Vi har några frågor om tidplanen.",
            1440,
            true,
        ),
    ]
}

fn event(n: u32, title: &str, start_h: i64, len_min: i64, att: Attendance) -> CalendarEvent {
    let start = now() + Dur::hours(start_h);
    CalendarEvent {
        id: format!("fixture-event-{n}"),
        calendar: "Arbete".to_owned(),
        title: title.to_owned(),
        start,
        end: start + Dur::minutes(len_min),
        all_day: false,
        location: None,
        video_url: None,
        attendance: att,
    }
}

pub fn events() -> Vec<CalendarEvent> {
    vec![
        event(1, "Morgonmöte", 1, 15, Attendance::Accepted),
        event(2, "Genomgång av pilot", 3, 60, Attendance::NeedsAction),
        event(3, "Fokustid", 5, 120, Attendance::Organizer),
        event(4, "Kundsamtal", 26, 30, Attendance::Tentative),
    ]
}

pub fn pull_requests() -> Vec<PullRequest> {
    let pr = |n: u64, repo: &str, title: &str, author: &str, role: PrRole, ci: CiState, h: i64| {
        PullRequest {
            id: format!("{repo}#{n}"),
            repo: repo.to_owned(),
            number: n,
            title: title.to_owned(),
            author: author.to_owned(),
            url: format!("https://github.com/{repo}/pull/{n}"),
            role,
            draft: false,
            ci,
            updated: now() - Dur::hours(h),
        }
    };
    vec![
        pr(
            42,
            "example/daily",
            "Snabbare kallstart",
            "octo",
            PrRole::ReviewRequested,
            CiState::Passing,
            2,
        ),
        pr(
            43,
            "example/daily",
            "Ny kalendervy",
            "me",
            PrRole::Authored,
            CiState::Failing,
            5,
        ),
        pr(
            7,
            "example/infra",
            "Uppdatera beroenden",
            "bot",
            PrRole::ReviewRequested,
            CiState::Pending,
            20,
        ),
    ]
}

pub fn issues() -> Vec<Issue> {
    vec![Issue {
        id: "example/daily#40".to_owned(),
        repo: "example/daily".to_owned(),
        number: 40,
        title: "Kraschar när kalendern är tom".to_owned(),
        url: "https://github.com/example/daily/issues/40".to_owned(),
        labels: vec!["bug".to_owned()],
        updated: now() - Dur::hours(30),
    }]
}

pub fn insights() -> Vec<Insight> {
    vec![
        Insight {
            item: ItemRef::Mail("fixture-mail-1".to_owned()),
            priority: Priority::Urgent,
            why: "Avtalet ska vara klart före fredag.".to_owned(),
            draft: Some(
                "Hej Anna! Jag tittar på bilagan i dag och återkommer senast i morgon.".to_owned(),
            ),
            created: now(),
        },
        Insight {
            item: ItemRef::Mail("fixture-mail-2".to_owned()),
            priority: Priority::Normal,
            why: "Enkel ja/nej-fråga.".to_owned(),
            draft: None,
            created: now(),
        },
    ]
}

pub fn brief() -> Brief {
    Brief {
        text:
            "Två mejl väntar på svar och en granskning är begärd. Eftermiddagen är fri för fokus."
                .to_owned(),
        priorities: vec![
            BriefPriority {
                title: "Svara Anna om avtalet".to_owned(),
                why: Some("Deadline fredag".to_owned()),
                item: Some(ItemRef::Mail("fixture-mail-1".to_owned())),
            },
            BriefPriority {
                title: "Granska \"Snabbare kallstart\"".to_owned(),
                why: Some("CI är grön".to_owned()),
                item: Some(ItemRef::PullRequest("example/daily#42".to_owned())),
            },
        ],
        created: now(),
    }
}

/// A complete, set-up snapshot with all sources in the `Ok` state.
pub fn snapshot() -> Snapshot {
    let mut sources: Vec<SourceStatus> = SourceKind::ALL
        .iter()
        .map(|k| SourceStatus::off(*k))
        .collect();
    for s in &mut sources {
        s.enabled = true;
        s.state = SourceState::Ok;
        s.last_sync = Some(now());
    }
    Snapshot {
        setup_complete: true,
        mail: mail(),
        events: events(),
        pull_requests: pull_requests(),
        issues: issues(),
        insights: insights(),
        brief: Some(brief()),
        sources,
    }
}
