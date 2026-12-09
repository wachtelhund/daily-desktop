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
        "Ops alerts",
        "Newsletter",
        "Karl Stone",
    ];
    const SUBJECT: [&str; 5] = [
        "Check-in",
        "Question about the quote",
        "Weekly report",
        "Meeting next week",
        "Invoice",
    ];
    (0..n)
        .map(|i| {
            let mut m = mail_item(
                i as u32 + 1000,
                FROM[i % FROM.len()],
                SUBJECT[i % SUBJECT.len()],
                "Fictional snippet for tests.",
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
            "Pilot project contract",
            "Hi! Could you look at the attachment before Friday?",
            25,
            true,
        ),
        mail_item(
            2,
            "Johan Lind",
            "Lunch on Thursday?",
            "Shall we meet on Thursday at 12?",
            90,
            true,
        ),
        mail_item(
            3,
            "Ops alerts",
            "Weekly report: all green",
            "No incidents this week.",
            300,
            false,
        ),
        mail_item(
            4,
            "Sara Ek",
            "Feedback on the quote",
            "We have a few questions about the timeline.",
            1440,
            true,
        ),
    ]
}

fn event(n: u32, title: &str, start_h: i64, len_min: i64, att: Attendance) -> CalendarEvent {
    let start = now() + Dur::hours(start_h);
    CalendarEvent {
        id: format!("fixture-event-{n}"),
        calendar: "Work".to_owned(),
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
        event(1, "Morning standup", 1, 15, Attendance::Accepted),
        event(2, "Pilot walkthrough", 3, 60, Attendance::NeedsAction),
        event(3, "Focus time", 5, 120, Attendance::Organizer),
        event(4, "Customer call", 26, 30, Attendance::Tentative),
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
            "Faster cold start",
            "octo",
            PrRole::ReviewRequested,
            CiState::Passing,
            2,
        ),
        pr(
            43,
            "example/daily",
            "New calendar view",
            "me",
            PrRole::Authored,
            CiState::Failing,
            5,
        ),
        pr(
            7,
            "example/infra",
            "Update dependencies",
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
        title: "Crashes when the calendar is empty".to_owned(),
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
            why: "The contract must be signed before Friday.".to_owned(),
            draft: Some(
                "Hi Anna! I will look at the attachment today and get back to you by tomorrow."
                    .to_owned(),
            ),
            created: now(),
        },
        Insight {
            item: ItemRef::Mail("fixture-mail-2".to_owned()),
            priority: Priority::Normal,
            why: "Simple yes/no question.".to_owned(),
            draft: None,
            created: now(),
        },
    ]
}

pub fn brief() -> Brief {
    Brief {
        text:
            "Two mails are waiting for a reply and a review is requested. The afternoon is free for focus."
                .to_owned(),
        priorities: vec![
            BriefPriority {
                title: "Reply to Anna about the contract".to_owned(),
                why: Some("Due Friday".to_owned()),
                item: Some(ItemRef::Mail("fixture-mail-1".to_owned())),
            },
            BriefPriority {
                title: "Review \"Faster cold start\"".to_owned(),
                why: Some("CI is green".to_owned()),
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
        declared: declared_for(&sources),
        sources,
        arc: Vec::new(),
        matters: Vec::new(),
        evidence: Vec::new(),
    }
}

/// The declared sources an install with these local statuses shows (fixture data).
pub fn declared_for(statuses: &[SourceStatus]) -> Vec<crate::sources::DeclaredSource> {
    statuses
        .iter()
        .filter(|s| s.enabled)
        .filter_map(|s| {
            let mut d = crate::sources::DeclaredSource::for_kind(
                s.kind,
                crate::sources::DeclOrigin::Adapter,
            )?;
            d.absorb(s);
            Some(d)
        })
        .enumerate()
        .map(|(i, mut d)| {
            d.order = i as u32;
            d
        })
        .collect()
}
