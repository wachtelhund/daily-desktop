//! Fabricated, realistic demo data for screenshots (`scripts/snap.sh`) and UI
//! tests. Every person, company, repo and address here is invented
//! (`example.com`); nothing comes from a real mailbox, calendar or GitHub.

use chrono::{DateTime, Duration, Local, TimeZone, Utc};
use daily_core::{
    Attendance, Brief, BriefPriority, CalendarEvent, CiState, Insight, Issue, ItemRef, MailItem,
    PrRole, Priority, PullRequest, Snapshot, SourceKind, SourceState, SourceStatus,
};

/// The fixed "now" of every screenshot: Tue 8 Dec 2026, 09:41 local time.
pub fn now() -> DateTime<Local> {
    Local
        .with_ymd_and_hms(2026, 12, 8, 9, 41, 0)
        .single()
        .expect("valid local time")
}

fn at(day_offset: i64, h: u32, m: u32) -> DateTime<Utc> {
    let d = now().date_naive() + Duration::days(day_offset);
    Local
        .from_local_datetime(&d.and_hms_opt(h, m, 0).expect("valid time"))
        .single()
        .expect("valid local time")
        .with_timezone(&Utc)
}

fn mins_ago(m: i64) -> DateTime<Utc> {
    now().with_timezone(&Utc) - Duration::minutes(m)
}

struct M {
    from: &'static str,
    subject: &'static str,
    snippet: &'static str,
    ago: i64,
    unread: bool,
    reply: bool,
}

const MAIL: &[M] = &[
    M {
        from: "Maya Chen",
        subject: "Pilot contract: final redlines before Friday",
        snippet: "Hi! Legal signed off on most of it, but clause 7.2 on data retention still needs your call before we send it back.",
        ago: 18,
        unread: true,
        reply: true,
    },
    M {
        from: "Jonas Berg",
        subject: "Re: Q1 roadmap review",
        snippet: "Thanks for the draft. Can we move the sync-engine work ahead of the billing revamp? Happy to discuss at 14:00.",
        ago: 42,
        unread: true,
        reply: true,
    },
    M {
        from: "Priya Natarajan",
        subject: "Invoice #4471 overdue",
        snippet: "Friendly reminder that invoice #4471 for the November hosting is now 12 days overdue. Could you confirm a payment date?",
        ago: 95,
        unread: true,
        reply: true,
    },
    M {
        from: "Northwind Status",
        subject: "Weekly uptime report: 99.98 %",
        snippet: "All systems operational. One brief latency spike on Thursday 02:14 UTC, auto-resolved in 3 minutes.",
        ago: 130,
        unread: false,
        reply: false,
    },
    M {
        from: "Leo Fischer",
        subject: "Lunch on Thursday?",
        snippet: "Are you around on Thursday? There is a new ramen place next to the office I have been meaning to try.",
        ago: 210,
        unread: false,
        reply: true,
    },
    M {
        from: "Sofia Alvarez",
        subject: "Design review notes – onboarding flow",
        snippet: "Attached are the notes from yesterday. The biggest open question is whether we keep the 3-step wizard.",
        ago: 320,
        unread: true,
        reply: false,
    },
    M {
        from: "GitHub",
        subject: "[acme/daily] Review requested on #212",
        snippet: "octo-amy requested your review on 'Stream mail sync in pages of 500'.",
        ago: 400,
        unread: false,
        reply: false,
    },
    M {
        from: "Hannah Okafor",
        subject: "Offer letter – Senior Rust Engineer",
        snippet: "We would love to move forward. Could you review the attached offer before I send it to the candidate tomorrow?",
        ago: 610,
        unread: true,
        reply: true,
    },
    M {
        from: "Travel Desk",
        subject: "Your trip to Berlin is confirmed",
        snippet: "Flight AC 812 departs Monday 07:05. Hotel check-in from 15:00. Your itinerary is attached.",
        ago: 900,
        unread: false,
        reply: false,
    },
    M {
        from: "Tom Lindqvist",
        subject: "Customer escalation: export timeouts",
        snippet: "Two enterprise customers report CSV exports timing out above 50k rows. Can someone from platform take a look today?",
        ago: 1300,
        unread: false,
        reply: true,
    },
    M {
        from: "Figma",
        subject: "Sofia mentioned you in Daily v2",
        snippet: "\"@you does this sidebar density work for the 13-inch layout?\"",
        ago: 1500,
        unread: false,
        reply: false,
    },
    M {
        from: "Nadia Rahman",
        subject: "Board deck – numbers check",
        snippet: "Could you sanity-check the ARR bridge on slide 6? Finance updated the churn figures this morning.",
        ago: 2900,
        unread: false,
        reply: true,
    },
    M {
        from: "Stripe",
        subject: "Your December payout is on its way",
        snippet: "A payout of $18,240.55 is expected to arrive in your bank account on 10 Dec.",
        ago: 3100,
        unread: false,
        reply: false,
    },
    M {
        from: "Erik Sandberg",
        subject: "Conference talk accepted",
        snippet: "Great news – your talk 'Local-first apps in Rust' was accepted for RustNation. Please confirm by 15 Dec.",
        ago: 4400,
        unread: false,
        reply: true,
    },
];

pub fn mail() -> Vec<MailItem> {
    MAIL.iter()
        .enumerate()
        .map(|(i, m)| MailItem {
            id: format!("demo-mail-{i}"),
            thread_id: Some(format!("demo-thread-{i}")),
            from_name: m.from.to_owned(),
            from_addr: format!(
                "{}@example.com",
                m.from.to_lowercase().replace([' ', '–'], ".")
            ),
            subject: m.subject.to_owned(),
            snippet: m.snippet.to_owned(),
            received: mins_ago(m.ago),
            unread: m.unread,
            flagged: i == 0,
            needs_reply: m.reply,
            mailbox: "INBOX".to_owned(),
        })
        .collect()
}

pub fn events() -> Vec<CalendarEvent> {
    #[allow(clippy::type_complexity)]
    let spec: &[(i64, u32, u32, i64, &str, &str, Attendance, Option<&str>)] = &[
        (
            0,
            9,
            0,
            15,
            "Daily standup",
            "Work",
            Attendance::Accepted,
            Some("https://meet.example.com/standup"),
        ),
        (
            0,
            10,
            30,
            60,
            "Pilot kickoff with Northwind",
            "Work",
            Attendance::NeedsAction,
            Some("https://meet.example.com/northwind"),
        ),
        (
            0,
            12,
            0,
            45,
            "Lunch with Leo",
            "Personal",
            Attendance::Accepted,
            None,
        ),
        (
            0,
            14,
            0,
            60,
            "Q1 roadmap review",
            "Work",
            Attendance::Organizer,
            Some("https://meet.example.com/roadmap"),
        ),
        (
            0,
            14,
            30,
            30,
            "1:1 Sofia",
            "Work",
            Attendance::Accepted,
            None,
        ),
        (
            0,
            16,
            0,
            90,
            "Focus: sync engine",
            "Focus",
            Attendance::Organizer,
            None,
        ),
        (
            -1,
            9,
            0,
            15,
            "Daily standup",
            "Work",
            Attendance::Accepted,
            None,
        ),
        (
            -1,
            13,
            0,
            60,
            "Design review – onboarding",
            "Work",
            Attendance::Accepted,
            None,
        ),
        (
            1,
            9,
            0,
            15,
            "Daily standup",
            "Work",
            Attendance::Accepted,
            None,
        ),
        (
            1,
            11,
            0,
            30,
            "Customer call: Contoso",
            "Work",
            Attendance::Tentative,
            Some("https://meet.example.com/contoso"),
        ),
        (
            1,
            15,
            0,
            120,
            "Hiring loop – Rust engineer",
            "Work",
            Attendance::Accepted,
            None,
        ),
        (
            2,
            9,
            0,
            15,
            "Daily standup",
            "Work",
            Attendance::Accepted,
            None,
        ),
        (
            2,
            12,
            0,
            60,
            "Ramen with Leo",
            "Personal",
            Attendance::Tentative,
            None,
        ),
        (
            2,
            17,
            30,
            60,
            "Gym",
            "Personal",
            Attendance::Organizer,
            None,
        ),
        (
            3,
            10,
            0,
            90,
            "Board deck dry run",
            "Work",
            Attendance::NeedsAction,
            None,
        ),
        (
            4,
            8,
            0,
            60,
            "Planning: sprint 51",
            "Work",
            Attendance::Accepted,
            None,
        ),
    ];
    let mut v: Vec<CalendarEvent> = spec
        .iter()
        .enumerate()
        .map(|(i, &(d, h, m, len, title, cal, ref att, url))| {
            let start = at(d, h, m);
            CalendarEvent {
                id: format!("demo-event-{i}"),
                calendar: cal.to_owned(),
                title: title.to_owned(),
                start,
                end: start + Duration::minutes(len),
                all_day: false,
                location: (cal == "Work" && url.is_none())
                    .then(|| "Room Nebula, 4th floor".to_owned()),
                video_url: url.map(str::to_owned),
                attendance: att.clone(),
            }
        })
        .collect();
    let start = at(5, 0, 0);
    v.push(CalendarEvent {
        id: "demo-event-allday".to_owned(),
        calendar: "Personal".to_owned(),
        title: "Berlin trip".to_owned(),
        start,
        end: start + Duration::days(2),
        all_day: true,
        location: Some("Berlin".to_owned()),
        video_url: None,
        attendance: Attendance::Organizer,
    });
    v.sort_by_key(|e| e.start);
    v
}

pub fn pull_requests() -> Vec<PullRequest> {
    let pr = |n: u64,
              repo: &str,
              title: &str,
              author: &str,
              role: PrRole,
              ci: CiState,
              ago: i64,
              draft: bool| PullRequest {
        id: format!("{repo}#{n}"),
        repo: repo.to_owned(),
        number: n,
        title: title.to_owned(),
        author: author.to_owned(),
        url: format!("https://github.com/{repo}/pull/{n}"),
        role,
        draft,
        ci,
        updated: mins_ago(ago),
    };
    vec![
        pr(
            212,
            "acme/daily",
            "Stream mail sync in pages of 500",
            "octo-amy",
            PrRole::ReviewRequested,
            CiState::Passing,
            35,
            false,
        ),
        pr(
            208,
            "acme/daily",
            "Calendar: render recurring all-day events",
            "devon-k",
            PrRole::ReviewRequested,
            CiState::Pending,
            140,
            false,
        ),
        pr(
            87,
            "acme/infra",
            "Bump Postgres to 17.2 in staging",
            "renovate-bot",
            PrRole::ReviewRequested,
            CiState::Failing,
            380,
            false,
        ),
        pr(
            215,
            "acme/daily",
            "Command palette fuzzy ranking",
            "you",
            PrRole::Authored,
            CiState::Passing,
            20,
            false,
        ),
        pr(
            214,
            "acme/daily",
            "Self-update: verify minisign signature",
            "you",
            PrRole::Authored,
            CiState::Failing,
            95,
            false,
        ),
        pr(
            31,
            "acme/website",
            "New pricing page copy",
            "you",
            PrRole::Authored,
            CiState::None,
            1800,
            true,
        ),
    ]
}

pub fn issues() -> Vec<Issue> {
    let issue = |n: u64, repo: &str, title: &str, labels: &[&str], ago: i64| Issue {
        id: format!("{repo}#{n}"),
        repo: repo.to_owned(),
        number: n,
        title: title.to_owned(),
        url: format!("https://github.com/{repo}/issues/{n}"),
        labels: labels.iter().map(|l| (*l).to_owned()).collect(),
        updated: mins_ago(ago),
    };
    vec![
        issue(
            198,
            "acme/daily",
            "Crash when the calendar has no events this week",
            &["bug", "p1"],
            60,
        ),
        issue(
            190,
            "acme/daily",
            "Export timeouts above 50k rows",
            &["bug", "customer"],
            400,
        ),
        issue(
            176,
            "acme/daily",
            "Keyboard shortcut to snooze mail",
            &["enhancement"],
            2600,
        ),
        issue(
            44,
            "acme/infra",
            "Rotate staging TLS certificates",
            &["ops"],
            5000,
        ),
    ]
}

pub fn insights() -> Vec<Insight> {
    let ins = |i: usize, p: Priority, why: &str, draft: Option<&str>| Insight {
        item: ItemRef::Mail(format!("demo-mail-{i}")),
        priority: p,
        why: why.to_owned(),
        draft: draft.map(str::to_owned),
        created: mins_ago(5),
    };
    vec![
        ins(
            0,
            Priority::Urgent,
            "Contract must be signed by Friday; legal is waiting on your decision on clause 7.2.",
            Some(
                "Hi Maya,\n\nThanks for pushing this through legal. On 7.2, let's keep the 90-day retention and add deletion on request – that matches what we promised Northwind.\n\nI can sign on Thursday.\n\nBest,",
            ),
        ),
        ins(
            1,
            Priority::High,
            "Roadmap decision needed before the 14:00 review today.",
            Some(
                "Hi Jonas,\n\nAgreed – the sync engine unblocks two customer pilots, so let's move it ahead of billing. I'll update the doc before 14:00.",
            ),
        ),
        ins(
            2,
            Priority::High,
            "Overdue payment; vendor may suspend hosting.",
            None,
        ),
        ins(
            7,
            Priority::High,
            "Candidate is waiting; offer goes out tomorrow.",
            None,
        ),
        ins(
            9,
            Priority::Normal,
            "Customer escalation, but platform team is already on it.",
            None,
        ),
        ins(
            4,
            Priority::Low,
            "Social, no deadline.",
            Some("Sounds great – Thursday 12:00 works for me!"),
        ),
    ]
}

pub fn brief() -> Brief {
    Brief {
        text: "Three things need you before lunch: Maya's contract redlines, Jonas's roadmap question ahead of the 14:00 review, and an overdue invoice. Two PRs wait for your review; CI is red on your self-update PR.".to_owned(),
        priorities: vec![
            BriefPriority {
                title: "Decide on clause 7.2 for the Northwind pilot".to_owned(),
                why: Some("Contract due Friday".to_owned()),
                item: Some(ItemRef::Mail("demo-mail-0".to_owned())),
            },
            BriefPriority {
                title: "Answer Jonas before the roadmap review".to_owned(),
                why: Some("Meeting at 14:00".to_owned()),
                item: Some(ItemRef::Mail("demo-mail-1".to_owned())),
            },
            BriefPriority {
                title: "Review \"Stream mail sync in pages of 500\"".to_owned(),
                why: Some("CI green, requested 35 min ago".to_owned()),
                item: Some(ItemRef::PullRequest("acme/daily#212".to_owned())),
            },
        ],
        created: mins_ago(6),
    }
}

pub fn sources(state: impl Fn(SourceKind) -> SourceState) -> Vec<SourceStatus> {
    SourceKind::ALL
        .iter()
        .map(|&k| SourceStatus {
            kind: k,
            enabled: true,
            state: state(k),
            last_sync: Some(mins_ago(2)),
            item_count: match k {
                SourceKind::Mail => MAIL.len() as u32,
                SourceKind::Calendar => 17,
                SourceKind::Github => 10,
                SourceKind::Ai => 6,
                SourceKind::Arc => 0,
            },
        })
        .collect()
}

thread_local! {
    static LONG: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Switch [`snapshot`] (on this thread) to the long-text stress set.
pub fn set_long(on: bool) {
    LONG.with(|l| l.set(on));
}

/// Whether the long-text set is on (this thread).
pub fn is_long() -> bool {
    LONG.with(std::cell::Cell::get)
}

/// The demo data, or [`long_snapshot`] after `set_long(true)`.
pub fn snapshot() -> Snapshot {
    if LONG.with(std::cell::Cell::get) {
        long_snapshot()
    } else {
        base_snapshot()
    }
}

/// Fabricated Arc projects and sites (ranked by due date like the store does).
fn arc() -> Vec<daily_core::ArcItem> {
    use daily_core::{ArcItem, ArcKind};
    let item = |id: &str,
                kind: ArcKind,
                name: &str,
                status: &str,
                phase: &str,
                next: &str,
                due: Option<i64>,
                owner: &str| ArcItem {
        id: id.to_owned(),
        kind,
        name: name.to_owned(),
        status: Some(status.to_owned()),
        phase: Some(phase.to_owned()),
        next_step: Some(next.to_owned()),
        due: due.map(|d| at(d, 0, 0)),
        due_all_day: true,
        owner: Some(owner.to_owned()),
        site: None,
        updated_at: Some(mins_ago(300)),
        url: format!("https://arc.example.invalid/{id}"),
    };
    let mut v = vec![
        item(
            "sites/hillside-12",
            ArcKind::Site,
            "Hillside 12 battery",
            "Active",
            "Commissioning",
            "Sign off the install protocol",
            Some(0),
            "Dana K.",
        ),
        item(
            "projects/northwind-pilot",
            ArcKind::Project,
            "Northwind pilot",
            "Active",
            "Contract",
            "Send the countersigned DPA",
            Some(1),
            "Maya L.",
        ),
        item(
            "sites/harbour-3",
            ArcKind::Site,
            "Harbour 3 solar + storage",
            "At risk",
            "Grid application",
            "Chase the utility for the permit",
            Some(-2),
            "Jonas B.",
        ),
        item(
            "projects/fleet-firmware",
            ArcKind::Project,
            "Fleet firmware rollout",
            "Active",
            "Rollout 40%",
            "Review canary metrics",
            Some(6),
            "Sam R.",
        ),
        item(
            "sites/old-mill",
            ArcKind::Site,
            "Old Mill rooftop",
            "Done",
            "Handover",
            "None",
            Some(-10),
            "Dana K.",
        ),
    ];
    daily_core::sort_arc(&mut v);
    v
}

/// Fabricated agent matters (names and orgs invented), in push order.
pub fn matters() -> Vec<daily_core::matters::Matter> {
    use daily_core::matters::{
        DoIt, Matter, MatterSource, MatterSourceType as T, MatterState as S, NextStep,
    };
    let step = |id: &str, text: &str, done: bool, do_it: bool| NextStep {
        id: id.into(),
        text: text.into(),
        done,
        do_it,
    };
    let src = |kind, r: &str, label: &str, url: Option<&str>| MatterSource {
        kind,
        reference: r.into(),
        label: label.into(),
        url: url.map(Into::into),
    };
    let base = |id: &str, prio: u32, state, title: &str, status: &str, mins_old: i64| Matter {
        id: id.into(),
        title: title.into(),
        status: status.into(),
        state,
        priority: prio,
        phase: None,
        progress_permille: None,
        blocking: None,
        waiting_on: None,
        next_steps: Vec::new(),
        do_it: None,
        due: None,
        due_all_day: false,
        updated_at: mins_ago(mins_old),
        sources: Vec::new(),
        tags: Vec::new(),
    };
    vec![
        Matter {
            phase: Some("Grid application".into()),
            progress_permille: Some(450),
            waiting_on: Some("Northgrid DSO (connection desk)".into()),
            next_steps: vec![
                step("s1", "Confirm the 2 MW export limit with the site owner", false, true),
                step("s2", "Sign the revised single-line diagram", false, false),
                step("s3", "Upload the signed diagram to the DSO portal", false, true),
                step("s4", "Book the commissioning slot", false, false),
            ],
            do_it: Some(DoIt {
                label: "Do it for me".into(),
                preview: "Email the site owner at Hillside Logistics asking to confirm the 2 MW export limit, cc the DSO case handler, and note the answer on the Arc site.".into(),
            }),
            due: Some(at(3, 0, 0)),
            due_all_day: true,
            sources: vec![
                src(T::Thread, "t-118", "DSO case thread (6)", Some("https://mail.example.invalid/t/118")),
                src(T::Arc, "sites/hillside-12", "Hillside 12 site", Some("https://arc.example.invalid/sites/hillside-12")),
                src(T::Issue, "acme/ops#41", "ops#41 export limit", Some("https://github.com/acme/ops/issues/41")),
                src(T::Doc, "sld-v3", "Single-line diagram v3", None),
                src(T::Discord, "grid-ops", "#grid-ops thread", None),
            ],
            tags: vec!["bess".into(), "grid".into()],
            ..base("m-hillside-grid", 1, S::Waiting, "Hillside 12 battery: grid connection", "The DSO wants the export limit confirmed before it books the connection.", 35)
        },
        Matter {
            phase: Some("Store review".into()),
            progress_permille: Some(800),
            blocking: Some("App review rejected build 2.4.1: login screen needs a demo account".into()),
            next_steps: vec![
                step("s1", "Create a reviewer demo account", false, true),
                step("s2", "Reply in the review thread with the credentials", false, true),
                step("s3", "Resubmit build 2.4.1", false, false),
            ],
            do_it: Some(DoIt {
                label: "Do it for me".into(),
                preview: "Create a demo account for the store reviewer, reply in the review thread with its credentials, and resubmit build 2.4.1.".into(),
            }),
            sources: vec![
                src(T::Mail, "rev-22", "Store review notice", None),
                src(T::Pr, "acme/app#212", "app#212 demo login", Some("https://github.com/acme/app/pull/212")),
            ],
            tags: vec!["app".into()],
            ..base("m-app-release", 2, S::Blocked, "App 2.4 release", "Blocked on store review; the fix is small and ready.", 90)
        },
        Matter {
            phase: Some("Quote".into()),
            progress_permille: Some(600),
            next_steps: vec![
                step("s1", "Approve the discount (8%)", false, false),
                step("s2", "Send the quote to Northwind Facilities", false, true),
            ],
            do_it: Some(DoIt {
                label: "Send the quote".into(),
                preview: "Send quote Q-2291 (2 x 250 kWh, 8% discount) to the buyer at Northwind Facilities with the usual cover note.".into(),
            }),
            due: Some(at(1, 0, 0)),
            due_all_day: true,
            sources: vec![
                src(T::Thread, "t-131", "Northwind thread (4)", None),
                src(T::Doc, "q-2291", "Quote Q-2291 draft", None),
            ],
            tags: vec!["sales".into()],
            ..base("m-northwind-quote", 3, S::Active, "Quote for Northwind Facilities", "Draft is ready; it needs your discount approval before it goes out.", 12)
        },
        Matter {
            phase: Some("Dispute".into()),
            waiting_on: Some("Harbour Hosting billing".into()),
            next_steps: vec![
                step("s1", "Decide whether to pay the undisputed part now", false, false),
            ],
            do_it: Some(DoIt {
                label: "Do it for me".into(),
                preview: "Reply to Harbour Hosting billing disputing the duplicate line on invoice 4471 and ask for a corrected invoice.".into(),
            }),
            due: Some(at(-1, 0, 0)),
            due_all_day: true,
            sources: vec![src(T::Mail, "inv-4471", "Invoice 4471", None)],
            tags: vec!["finance".into()],
            ..base("m-invoice-4471", 4, S::Waiting, "Invoice 4471 dispute", "You disputed a duplicate line; billing has not answered in 3 days.", 300)
        },
        Matter {
            phase: Some("Rollout".into()),
            progress_permille: Some(400),
            next_steps: vec![step("s1", "Check the canary dashboard after 24 h", true, false)],
            sources: vec![src(T::Pr, "acme/fw#88", "fw#88 rollout config", None)],
            tags: vec!["firmware".into()],
            ..base("m-fleet-fw", 5, S::Active, "Fleet firmware 3.2 rollout", "40% of the fleet updated, no errors in the canary group.", 180)
        },
        Matter {
            sources: vec![src(T::Event, "ev-9", "Board deck review", None)],
            ..base("m-board-deck", 6, S::Done, "Board deck numbers", "Numbers checked and sent to the board secretary.", 120)
        },
    ]
}

/// Long-text worst cases for the Ongoing cards.
fn long_matters() -> Vec<daily_core::matters::Matter> {
    let mut v = matters();
    if let Some(m) = v.first_mut() {
        m.title = "Hillside 12 &amp; Hillside 14 combined battery, solar and heat-pump retrofit: grid connection, export limit and commissioning".into();
        m.status = format!(
            "{LONG_NAME} at the DSO wants the export limit confirmed in writing, a revised single-line diagram and a new protection study before booking the connection window in Q1."
        );
        m.waiting_on = Some(format!(
            "{LONG_NAME}, Northgrid Distribution System Operator connection desk"
        ));
        m.phase = Some("Grid application, second round after protection study".into());
        m.tags = vec!["bess".into(), "grid".into(), "commissioning".into()];
        if let Some(s) = m.next_steps.first_mut() {
            s.text = "Confirm the 2 MW export limit with the site owner and ask for the signed protection study, the revised single-line diagram and the metering plan".into();
        }
    }
    if let Some(m) = v.get_mut(1) {
        m.blocking = Some("App review rejected build 2.4.1 twice: the login screen needs a working demo account and the privacy label must list crash diagnostics".into());
    }
    v
}

fn base_snapshot() -> Snapshot {
    Snapshot {
        setup_complete: true,
        mail: mail(),
        events: events(),
        pull_requests: pull_requests(),
        issues: issues(),
        insights: insights(),
        brief: Some(brief()),
        sources: sources(|_| SourceState::Ok),
        arc: arc(),
        matters: matters(),
    }
}

// --- Long-text stress set (`scripts/snap.sh --long` / `--sizes`) -----------------

const LONG_NAME: &str = "Maximiliana Alexandrova-Fitzgerald Okonkwo-Lindqvist";
const LONG_REPO: &str =
    "acme-corporation/internal-platform-services-monorepo-with-a-very-long-name";
const LONG_SNIPPET: &str = "Hi team &ndash; following up on yesterday&#39;s call: legal wants the data-retention clause (7.2) rewritten so that &quot;personal data&quot; covers derived analytics &amp; backups, the DPA annex needs a new sub-processor list, and finance asks whether the &lt;pilot&gt; pricing applies to the second region as well.&nbsp;Could you confirm all three points before Friday EOD so we can countersign on Monday morning?";

/// The demo data with realistic worst cases: very long names, subjects, repo
/// names and calendar titles, 3-line snippets, and raw / double-encoded HTML
/// entities (`&amp;lt;`, `&#39;`, `&#x27;`, `&nbsp;`) as they arrive from
/// real providers. Every view must ellipsize, clamp, wrap or scroll; nothing
/// may overlap or be hard-clipped.
pub fn long_snapshot() -> Snapshot {
    let mut s = base_snapshot();
    let subjects = [
        "Re: Fwd: [ACME-4471] Pilot contract &amp; data-retention addendum &#39;v7&#39; &lt;FINAL&gt; - please review before Friday&nbsp;EOD",
        "Re: Re: Re: Q1 roadmap review &ndash; can we move the sync-engine work ahead of the billing revamp &amp; the &#x27;quick wins&#x27; list?",
        "Invoice #4471 for November hosting is overdue (&amp;lt;b&amp;gt;second reminder&amp;lt;/b&amp;gt;) &mdash; action required",
    ];
    s.matters = long_matters();
    if let Some(a) = s.arc.first_mut() {
        a.name = "Hillside 12 &amp; Hillside 14 combined battery, solar and heat-pump retrofit &ndash; phase&nbsp;two".to_owned();
        a.next_step = Some(format!(
            "Sign off the install protocol with {LONG_NAME} and upload the &lt;commissioning&gt; report before the grid operator&#39;s deadline"
        ));
        a.owner = Some(LONG_NAME.to_owned());
    }
    for (i, m) in s.mail.iter_mut().enumerate() {
        if i % 3 == 0 {
            m.from_name = LONG_NAME.to_owned();
            m.from_addr =
                "maximiliana.alexandrova-fitzgerald.okonkwo-lindqvist@subsidiary.example.com"
                    .to_owned();
        }
        if let Some(sub) = subjects.get(i) {
            (*sub).clone_into(&mut m.subject);
        } else {
            m.subject = format!(
                "{} &amp; a much longer follow-up about the &quot;details&quot; nobody read",
                m.subject
            );
        }
        LONG_SNIPPET.clone_into(&mut m.snippet);
    }
    for (i, e) in s.events.iter_mut().enumerate() {
        if i % 2 == 0 {
            e.title = format!(
                "{} &amp; quarterly business review with Northwind Traders, Contoso Ltd. (room 4B &#x2F; video)",
                e.title
            );
        }
        if i % 3 == 0 {
            "Work &ndash; Customer Success EMEA shared calendar".clone_into(&mut e.calendar);
        }
    }
    for (i, p) in s.pull_requests.iter_mut().enumerate() {
        if i % 2 == 0 {
            LONG_REPO.clone_into(&mut p.repo);
        }
        p.title = format!(
            "{} &amp; refactor the &lt;SyncEngine&gt; retry/backoff so it doesn&#39;t starve the UI thread",
            p.title
        );
        p.author = "a-contributor-with-a-really-long-github-handle".to_owned();
    }
    for x in &mut s.issues {
        LONG_REPO.clone_into(&mut x.repo);
        x.title = format!(
            "{} &mdash; crashes with &quot;index out of bounds&quot; when the calendar has 200+ all-day events",
            x.title
        );
    }
    for ins in &mut s.insights {
        ins.why = format!(
            "{} The sender is your largest customer and the contract renewal (&gt; 250k) depends on the answer; legal is blocked until you reply.",
            ins.why
        );
    }
    if let Some(b) = &mut s.brief {
        b.text = format!("{} {}", b.text, LONG_SNIPPET);
        for p in &mut b.priorities {
            p.title = format!("{} &amp; confirm the follow-ups with {LONG_NAME}", p.title);
        }
    }
    s
}

/// A fabricated plain-text body for the mail reader screens: label + `<url>`
/// tail, a bare URL, bold, bullets, a signature and quoted history. The long
/// set adds entities, blank-line runs and a very long link.
pub fn mail_body() -> String {
    let mut b = String::from(
        "Hi,\n\n\
         Legal signed off on most of it, but clause 7.2 on data retention still needs *your call* \
         before we send it back. The redlines are here: Open the contract draft <https://docs.example.com/d/acme-pilot-v7>\n\n\
         Three things to confirm:\n\
         * 90-day retention for raw telemetry\n\
         * deletion on request within 30 days\n\
         * the sub-processor list in annex B\n\n\
         Background notes: https://wiki.example.com/pilots/northwind/retention-policy-2026?ref=mail\n\n\
         Thanks!\nMaya\n\
         -- \n\
         Maya Chen\nHead of Partnerships, Northwind Traders\n+1 555 0100\n\n\
         On Mon, 7 Dec 2026 at 09:14, Jonas Berg <jonas.berg@example.com> wrote:\n\
         > Can we get the retention question answered before Friday?\n\
         > The customer wants to countersign on Monday.\n",
    );
    if LONG.with(std::cell::Cell::get) {
        b = b.replace(
            "Thanks!",
            "P.S. Finance asks whether the &lt;pilot&gt; pricing applies to region two &amp;amp; three \
             &ndash; see the very long tracking link https://tracking.example.com/c/v2/aHR0cHM6Ly9leGFtcGxlLmNvbS9hLXJlYWxseS1sb25nLXBhdGg/abcdefghijklmnopqrstuvwxyz0123456789\n\n\n\n\n\
             Thanks!",
        );
        b.push_str(
            "\n-----Original Message-----\nFrom: Priya Natarajan\nSent: Friday\n> > nested quote\n",
        );
    }
    b
}

/// A fabricated reply draft "from the user's agent" for the draft-ready screen.
pub fn agent_draft() -> String {
    let mut d = String::from(
        "Hi Maya,\n\nThanks for driving this. On 7.2: let's keep 90-day retention for raw telemetry \
         and commit to deletion on request within 30 days. The annex B list is fine as is.\n\n\
         Send it back to them today; I can countersign Monday.\n\nBest,\nHampus",
    );
    if LONG.with(std::cell::Cell::get) {
        d.push_str("\n\nP.S. &lt;Region two &amp;amp; three&gt; pricing: yes, same as the pilot &ndash; for the first twelve months, then the standard list price applies unless we agree otherwise.");
    }
    d
}
