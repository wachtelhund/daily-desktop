//! View data derived from the [`Snapshot`], rebuilt only when data (or the
//! day) changes, never per frame. `view` borrows these pre-formatted strings
//! and index lists, so list rendering does no formatting or sorting.

use super::Page;
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, Timelike};
use daily_core::{CalendarEvent, ItemRef, PrRole, Priority, Snapshot};
use std::collections::HashMap;

pub const WEEKDAYS_SHORT: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
pub const MONTHS_SHORT: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

// ---------------------------------------------------------------------------
// Formatting (English)
// ---------------------------------------------------------------------------

/// "14:02" today, "Yesterday", "Mon" within the week, else "6 Dec".
pub fn mail_time(t: DateTime<Local>, now: DateTime<Local>) -> String {
    let (d, today) = (t.date_naive(), now.date_naive());
    if d == today {
        t.format("%H:%M").to_string()
    } else if Some(d) == today.pred_opt() {
        "Yesterday".to_owned()
    } else if d < today && (today - d).num_days() < 7 {
        WEEKDAYS_SHORT[d.weekday().num_days_from_monday() as usize].to_owned()
    } else {
        format!("{} {}", d.day(), MONTHS_SHORT[d.month0() as usize])
    }
}

/// "now", "12 min", "3 h", "yesterday", "5 d".
pub fn ago(t: DateTime<Local>, now: DateTime<Local>) -> String {
    let m = (now - t).num_minutes();
    match m {
        ..=0 => "just now".to_owned(),
        1..=59 => format!("{m}m ago"),
        60..=1439 => format!("{}h ago", m / 60),
        1440..=2879 => "yesterday".to_owned(),
        _ => format!("{}d ago", m / 1440),
    }
}

pub fn priority_label(p: Priority) -> &'static str {
    match p {
        Priority::Urgent => "Urgent",
        Priority::High => "High",
        Priority::Normal => "Normal",
        Priority::Low => "Low",
    }
}

fn priority_rank(p: Option<Priority>) -> u8 {
    match p {
        Some(Priority::Urgent) => 3,
        Some(Priority::High) => 2,
        Some(Priority::Normal) | None => 1,
        Some(Priority::Low) => 0,
    }
}

pub fn monday_of(d: NaiveDate) -> NaiveDate {
    d - Duration::days(i64::from(d.weekday().num_days_from_monday()))
}

// ---------------------------------------------------------------------------
// Rows
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MailFilter {
    /// Needs a reply or AI says it matters; most important first.
    #[default]
    Important,
    All,
    Unread,
    /// Starred (flagged) mail.
    Starred,
}

impl MailFilter {
    pub const ALL: [MailFilter; 4] = [Self::Important, Self::All, Self::Unread, Self::Starred];
    pub fn label(self) -> &'static str {
        match self {
            Self::Important => "Important",
            Self::All => "All",
            Self::Unread => "Unread",
            Self::Starred => "Starred",
        }
    }
}

pub struct MailRow {
    pub time: String,
    pub priority: Option<Priority>,
    /// Index into `snapshot.insights`.
    pub insight: Option<u32>,
}

pub struct EventRow {
    /// "09:00" or "all day".
    pub start: String,
    /// "09:00–10:00" or "All day".
    pub span: String,
    /// "Tue 8 Dec".
    pub day: String,
    /// "45 min", "1 h 30", "" for all-day.
    pub length: String,
    /// Per-calendar accent (stable hash of the calendar name).
    pub accent: iced::Color,
}

pub struct GhRow {
    pub number: String,
    pub updated: String,
}

#[derive(Default)]
pub struct Kpis {
    pub unread: usize,
    pub meetings: usize,
    pub to_answer: usize,
    pub reviews: usize,
}

// ---------------------------------------------------------------------------
// Palette index
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Group {
    /// The agent's matters: listed first.
    Matters,
    GoTo,
    Actions,
    Mail,
    Calendar,
    Github,
    Arc,
}

impl Group {
    pub fn label(self) -> &'static str {
        match self {
            Self::Matters => "ONGOING",
            Self::GoTo => "GO TO",
            Self::Actions => "ACTIONS",
            Self::Mail => "MAIL",
            Self::Calendar => "EVENTS",
            Self::Github => "PRS & ISSUES",
            Self::Arc => "ARC",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Page(Page),
    Refresh,
    Help,
    /// "Let AI fix it" with no item in focus.
    Ai,
    ReduceMotion,
    Mail(u32),
    Event(u32),
    Pr(u32),
    Issue(u32),
    /// An Arc project/site (index into `snap.arc`): opens it in the browser.
    Arc(u32),
    /// The raw item lists (mail first), for debugging what the agent sees.
    RawSources,
    /// A matter (index into `snap.matters`): opens it on Ongoing.
    Matter(u32),
}

pub struct Entry {
    pub target: Target,
    pub group: Group,
    pub title: String,
    pub sub: String,
    /// Shortcut hint shown right-aligned (mono).
    pub keys: &'static str,
}

impl Entry {
    fn new(target: Target, group: Group, title: String, sub: String, keys: &'static str) -> Self {
        // Pushed data may carry raw HTML entities; the palette shows and
        // matches the decoded text.
        let dec = |s: String| match daily_core::text::decode_entities(&s) {
            std::borrow::Cow::Borrowed(_) => s,
            std::borrow::Cow::Owned(o) => o,
        };
        let (title, sub) = (dec(title), dec(sub));
        Self {
            target,
            group,
            title,
            sub,
            keys,
        }
    }
}

// ---------------------------------------------------------------------------
// Week layout
// ---------------------------------------------------------------------------

/// A timed event placed in one day column, in minutes from local midnight.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placed {
    pub idx: u32,
    pub start_min: u32,
    pub end_min: u32,
}

#[derive(Debug, Default)]
pub struct DayLayout {
    pub date: Option<NaiveDate>,
    /// "TUE".
    pub dow: &'static str,
    /// "8".
    pub num: String,
    pub all_day: Vec<u32>,
    /// Non-overlapping columns; events within a lane are sorted by start.
    pub lanes: Vec<Vec<Placed>>,
}

#[derive(Debug, Default)]
pub struct Week {
    /// "Week 50 · 7–13 December".
    pub title: String,
    pub days: Vec<DayLayout>,
    pub first_hour: u32,
    pub last_hour: u32,
    pub any_all_day: bool,
}

pub const MONTHS_LONG: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

const WEEKDAYS_CAPS: [&str; 7] = ["MON", "TUE", "WED", "THU", "FRI", "SAT", "SUN"];

/// "45 min", "1 h", "1 h 30".
pub fn duration_label(mins: i64) -> String {
    match (mins / 60, mins % 60) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m:02}"),
    }
}

/// Lay out the week starting at `start` (a Monday): all-day rows per day and
/// timed events packed into non-overlapping lanes. Pure; tested below.
pub fn week_layout(events: &[CalendarEvent], start: NaiveDate) -> Week {
    let mut first_hour = 8u32;
    let mut last_hour = 18u32;
    let mut days: Vec<DayLayout> = (0..7)
        .map(|i| {
            let d = start + Duration::days(i);
            DayLayout {
                date: Some(d),
                dow: WEEKDAYS_CAPS[i as usize],
                num: d.day().to_string(),
                ..Default::default()
            }
        })
        .collect();
    let mut any_all_day = false;
    for (day_i, day) in days.iter_mut().enumerate() {
        let d = start + Duration::days(day_i as i64);
        let mut placed: Vec<Placed> = Vec::new();
        for (idx, e) in events.iter().enumerate() {
            let s = e.start.with_timezone(&Local);
            let en = e.end.with_timezone(&Local);
            let (sd, ed) = (s.date_naive(), en.date_naive());
            if e.all_day {
                // All-day end is exclusive (midnight of the next day).
                let last = if en.time() == chrono::NaiveTime::MIN && ed > sd {
                    ed.pred_opt().unwrap_or(ed)
                } else {
                    ed
                };
                if sd <= d && d <= last {
                    day.all_day.push(idx as u32);
                    any_all_day = true;
                }
                continue;
            }
            if d < sd || d > ed || (d == ed && d != sd && en.time() == chrono::NaiveTime::MIN) {
                continue;
            }
            let start_min = if sd == d {
                s.hour() * 60 + s.minute()
            } else {
                0
            };
            let end_min = if ed == d {
                en.hour() * 60 + en.minute()
            } else {
                24 * 60
            };
            let end_min = end_min.max(start_min + 15).min(24 * 60);
            first_hour = first_hour.min(start_min / 60);
            last_hour = last_hour.max(end_min.div_ceil(60));
            placed.push(Placed {
                idx: idx as u32,
                start_min,
                end_min,
            });
        }
        placed.sort_by_key(|p| (p.start_min, std::cmp::Reverse(p.end_min)));
        for p in placed {
            match day
                .lanes
                .iter_mut()
                .find(|l| l.last().is_none_or(|q| q.end_min <= p.start_min))
            {
                Some(lane) => lane.push(p),
                None => day.lanes.push(vec![p]),
            }
        }
    }
    let end = start + Duration::days(6);
    let range = if start.month() == end.month() {
        format!(
            "{}–{} {}",
            start.day(),
            end.day(),
            MONTHS_LONG[end.month0() as usize]
        )
    } else {
        format!(
            "{} {} – {} {}",
            start.day(),
            MONTHS_SHORT[start.month0() as usize],
            end.day(),
            MONTHS_SHORT[end.month0() as usize]
        )
    };
    Week {
        title: format!("Week {} · {range}", start.iso_week().week()),
        days,
        first_hour: first_hour.min(23),
        last_hour: last_hour.clamp(first_hour + 1, 24),
        any_all_day,
    }
}

// ---------------------------------------------------------------------------
// Derived
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct Derived {
    pub today: Option<NaiveDate>,
    pub mail: Vec<MailRow>,
    mail_important: Vec<u32>,
    mail_all: Vec<u32>,
    mail_unread: Vec<u32>,
    mail_starred: Vec<u32>,
    pub events: Vec<EventRow>,
    /// Today's events by start time.
    #[allow(dead_code)] // calendar day agenda
    pub today_events: Vec<u32>,
    /// Days that have at least one event (mini-month dots).
    pub event_days: std::collections::HashSet<NaiveDate>,
    pub prs: Vec<GhRow>,
    pub issues: Vec<GhRow>,
    pub prs_review: Vec<u32>,
    pub prs_authored: Vec<u32>,
    pub kpi: Kpis,
    pub palette: Vec<Entry>,
    pub week: Week,
    /// Home: the ranked "Do next" list.
    pub do_next: Vec<DoRow>,
    /// Ongoing: matter indices in display order.
    pub ongoing: Vec<u32>,
}

/// One "Do next" row, display-ready.
pub struct DoRow {
    pub item: daily_core::rank::DoItem,
    /// Where a click goes (an item page), or else
    pub sel: Option<super::Sel>,
    /// the link a click opens (Arc items).
    pub url: Option<String>,
    /// What its Fix button is for.
    pub fix: Option<super::FixSubject>,
    /// "12m ago", "in 10 min", "Due Fri 11 Dec".
    pub when: String,
}

fn do_rows(snap: &Snapshot, now: DateTime<Local>) -> Vec<DoRow> {
    use daily_core::rank::DoKind;
    let pos = |v: &[&str], id: &str| v.iter().position(|x| *x == id).map(|i| i as u32);
    let mail_ids: Vec<&str> = snap.mail.iter().map(|m| m.id.as_str()).collect();
    let event_ids: Vec<&str> = snap.events.iter().map(|e| e.id.as_str()).collect();
    let pr_ids: Vec<&str> = snap.pull_requests.iter().map(|p| p.id.as_str()).collect();
    let issue_ids: Vec<&str> = snap.issues.iter().map(|i| i.id.as_str()).collect();
    daily_core::rank::do_next(snap, &now)
        .into_iter()
        .map(|item| {
            let at = item.at.map(|t| t.with_timezone(&Local));
            let (sel, when) = match item.kind {
                DoKind::Mail => (
                    pos(&mail_ids, &item.id).map(super::Sel::Mail),
                    at.map(|t| ago(t, now)),
                ),
                DoKind::Event => (
                    pos(&event_ids, &item.id).map(super::Sel::Event),
                    at.map(|t| {
                        let m = (t - now).num_minutes();
                        if (0..60).contains(&m) {
                            format!("in {m} min")
                        } else {
                            format!("{:02}:{:02}", t.hour(), t.minute())
                        }
                    }),
                ),
                DoKind::Pr => (
                    pos(&pr_ids, &item.id).map(super::Sel::Pr),
                    at.map(|t| ago(t, now)),
                ),
                DoKind::Issue => (
                    pos(&issue_ids, &item.id).map(super::Sel::Issue),
                    at.map(|t| ago(t, now)),
                ),
                DoKind::Arc => (
                    None,
                    at.map(|t| {
                        format!(
                            "Due {} {} {}",
                            WEEKDAYS_SHORT[t.weekday().num_days_from_monday() as usize],
                            t.day(),
                            MONTHS_SHORT[t.month0() as usize]
                        )
                    }),
                ),
            };
            let url = match item.kind {
                DoKind::Arc => snap
                    .arc
                    .iter()
                    .find(|a| a.id == item.id)
                    .map(|a| a.url.clone()),
                _ => None,
            };
            let fix = match item.kind {
                DoKind::Arc => snap
                    .arc
                    .iter()
                    .position(|a| a.id == item.id)
                    .map(|i| super::FixSubject::Arc(i as u32)),
                _ => sel.map(super::FixSubject::Item),
            };
            DoRow {
                item,
                sel,
                url,
                fix,
                when: when.unwrap_or_default(),
            }
        })
        .collect()
}

impl Derived {
    pub fn build(snap: &Snapshot, now: DateTime<Local>, week_start: NaiveDate) -> Self {
        let today = now.date_naive();
        let mail_insight: HashMap<&str, u32> = snap
            .insights
            .iter()
            .enumerate()
            .filter_map(|(i, x)| match &x.item {
                ItemRef::Mail(id) => Some((id.as_str(), i as u32)),
                _ => None,
            })
            .collect();

        let mail: Vec<MailRow> = snap
            .mail
            .iter()
            .map(|m| {
                let insight = mail_insight.get(m.id.as_str()).copied();
                MailRow {
                    time: mail_time(m.received.with_timezone(&Local), now),
                    priority: insight.map(|i| snap.insights[i as usize].priority),
                    insight,
                }
            })
            .collect();
        let mut mail_all: Vec<u32> = (0..snap.mail.len() as u32).collect();
        mail_all.sort_by_key(|&i| std::cmp::Reverse(snap.mail[i as usize].received));
        let mut mail_important: Vec<u32> = mail_all
            .iter()
            .copied()
            .filter(|&i| {
                snap.mail[i as usize].needs_reply || priority_rank(mail[i as usize].priority) >= 2
            })
            .collect();
        // Stable: within a priority, newest first.
        mail_important
            .sort_by_key(|&i| std::cmp::Reverse(priority_rank(mail[i as usize].priority)));
        let mail_unread = mail_all
            .iter()
            .copied()
            .filter(|&i| snap.mail[i as usize].unread)
            .collect();
        let mail_starred = mail_all
            .iter()
            .copied()
            .filter(|&i| snap.mail[i as usize].flagged)
            .collect();

        let events: Vec<EventRow> = snap
            .events
            .iter()
            .map(|e| {
                let s = e.start.with_timezone(&Local);
                let en = e.end.with_timezone(&Local);
                let d = s.date_naive();
                let day = format!(
                    "{} {} {}",
                    WEEKDAYS_SHORT[d.weekday().num_days_from_monday() as usize],
                    d.day(),
                    MONTHS_SHORT[d.month0() as usize]
                );
                let accent = crate::theme::accent_for(&e.calendar);
                if e.all_day {
                    EventRow {
                        start: "all day".to_owned(),
                        span: "All day".to_owned(),
                        day,
                        length: String::new(),
                        accent,
                    }
                } else {
                    EventRow {
                        start: s.format("%H:%M").to_string(),
                        span: format!("{}–{}", s.format("%H:%M"), en.format("%H:%M")),
                        day,
                        length: duration_label((en - s).num_minutes()),
                        accent,
                    }
                }
            })
            .collect();
        let mut today_events: Vec<u32> = snap
            .events
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                let (s, en) = (
                    e.start.with_timezone(&Local).date_naive(),
                    e.end.with_timezone(&Local).date_naive(),
                );
                s == today || (s < today && en > today)
            })
            .map(|(i, _)| i as u32)
            .collect();
        today_events.sort_by_key(|&i| {
            let e = &snap.events[i as usize];
            (!e.all_day, e.start)
        });

        let mut event_days = std::collections::HashSet::new();
        for e in &snap.events {
            let (s, en) = (
                e.start.with_timezone(&Local).date_naive(),
                e.end.with_timezone(&Local),
            );
            // End is exclusive at midnight.
            let last = if en.time() == chrono::NaiveTime::MIN && en.date_naive() > s {
                en.date_naive().pred_opt().unwrap_or(s)
            } else {
                en.date_naive()
            };
            let mut d = s;
            // Bounded: long multi-day events mark at most 62 days.
            for _ in 0..62 {
                event_days.insert(d);
                if d >= last {
                    break;
                }
                d = d.succ_opt().unwrap_or(d);
            }
        }

        let gh_row = |n: u64, t: chrono::DateTime<chrono::Utc>| GhRow {
            number: format!("#{n}"),
            updated: ago(t.with_timezone(&Local), now),
        };
        let prs: Vec<GhRow> = snap
            .pull_requests
            .iter()
            .map(|p| gh_row(p.number, p.updated))
            .collect();
        let issues = snap
            .issues
            .iter()
            .map(|i| gh_row(i.number, i.updated))
            .collect();
        let by_role = |r: PrRole| -> Vec<u32> {
            let mut v: Vec<u32> = snap
                .pull_requests
                .iter()
                .enumerate()
                .filter(|(_, p)| p.role == r)
                .map(|(i, _)| i as u32)
                .collect();
            v.sort_by_key(|&i| std::cmp::Reverse(snap.pull_requests[i as usize].updated));
            v
        };
        let prs_review = by_role(PrRole::ReviewRequested);
        let prs_authored = by_role(PrRole::Authored);

        let kpi = Kpis {
            unread: snap.mail.iter().filter(|m| m.unread).count(),
            meetings: today_events
                .iter()
                .filter(|&&i| !snap.events[i as usize].all_day)
                .count(),
            to_answer: snap.mail.iter().filter(|m| m.needs_reply).count(),
            reviews: prs_review.len(),
        };

        let mut palette = Vec::with_capacity(
            8 + snap.matters.len()
                + snap.mail.len()
                + snap.events.len()
                + snap.pull_requests.len()
                + snap.issues.len(),
        );
        // Matters first: what the agent is working on comes before the raw sources.
        let now_utc = now.with_timezone(&chrono::Utc);
        for (i, m) in snap.matters.iter().enumerate() {
            if !m.visible_at(now_utc) {
                continue;
            }
            let state = match m.state {
                daily_core::matters::MatterState::Active => "Active",
                daily_core::matters::MatterState::Waiting => "Waiting",
                daily_core::matters::MatterState::Blocked => "Blocked",
                daily_core::matters::MatterState::Done => "Done",
            };
            palette.push(Entry::new(
                Target::Matter(i as u32),
                Group::Matters,
                crate::ui::pages::dec(&m.title).into_owned(),
                format!("{state} · {}", crate::ui::pages::dec(&m.status)),
                "",
            ));
        }
        for p in Page::NAV {
            palette.push(Entry::new(
                Target::Page(p),
                Group::GoTo,
                p.label().to_owned(),
                String::new(),
                p.shortcut(),
            ));
        }
        palette.push(Entry::new(
            Target::RawSources,
            Group::Actions,
            "Open raw sources (debug)".to_owned(),
            "the plain mail, calendar, GitHub and Arc lists behind your matters".to_owned(),
            "",
        ));
        palette.push(Entry::new(
            Target::Refresh,
            Group::Actions,
            "Sync now".to_owned(),
            "sync every source and ask your agent for fresh matters".to_owned(),
            "r",
        ));
        palette.push(Entry::new(
            Target::Ai,
            Group::Actions,
            "Let AI fix it".to_owned(),
            "ask the AI to plan your next steps".to_owned(),
            "a",
        ));
        palette.push(Entry::new(
            Target::Help,
            Group::Actions,
            "Show keyboard shortcuts".to_owned(),
            String::new(),
            "?",
        ));
        palette.push(Entry::new(
            Target::ReduceMotion,
            Group::Actions,
            "Toggle reduce motion".to_owned(),
            "instant transitions, simple fades".to_owned(),
            "",
        ));
        for &i in &mail_important {
            let m = &snap.mail[i as usize];
            palette.push(Entry::new(
                Target::Mail(i),
                Group::Mail,
                m.subject.clone(),
                m.from_name.clone(),
                "",
            ));
        }
        for &i in &mail_all {
            if mail_important.contains(&i) {
                continue;
            }
            let m = &snap.mail[i as usize];
            palette.push(Entry::new(
                Target::Mail(i),
                Group::Mail,
                m.subject.clone(),
                m.from_name.clone(),
                "",
            ));
        }
        for (i, e) in snap.events.iter().enumerate() {
            let r = &events[i];
            palette.push(Entry::new(
                Target::Event(i as u32),
                Group::Calendar,
                e.title.clone(),
                format!("{} · {}", r.day, r.span),
                "",
            ));
        }
        for &i in prs_review.iter().chain(&prs_authored) {
            let p = &snap.pull_requests[i as usize];
            palette.push(Entry::new(
                Target::Pr(i),
                Group::Github,
                p.title.clone(),
                format!("{}#{}", p.repo, p.number),
                "",
            ));
        }
        for (i, x) in snap.issues.iter().enumerate() {
            palette.push(Entry::new(
                Target::Issue(i as u32),
                Group::Github,
                x.title.clone(),
                format!("{}#{}", x.repo, x.number),
                "",
            ));
        }
        for (i, a) in snap.arc.iter().enumerate() {
            let kind = match a.kind {
                daily_core::ArcKind::Project => "Project",
                daily_core::ArcKind::Site => "Site",
            };
            let sub = [
                Some(kind),
                a.phase.as_deref().or(a.status.as_deref()),
                a.owner.as_deref(),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ");
            palette.push(Entry::new(
                Target::Arc(i as u32),
                Group::Arc,
                a.name.clone(),
                sub,
                "",
            ));
        }

        Self {
            today: Some(today),
            mail,
            mail_important,
            mail_all,
            mail_unread,
            mail_starred,
            events,
            today_events,
            event_days,
            prs,
            issues,
            prs_review,
            prs_authored,
            kpi,
            palette,
            week: week_layout(&snap.events, week_start),
            do_next: do_rows(snap, now),
            ongoing: super::ongoing::order(snap, now.with_timezone(&chrono::Utc)),
        }
    }

    pub fn mail_list(&self, f: MailFilter) -> &[u32] {
        match f {
            MailFilter::Important => &self.mail_important,
            MailFilter::All => &self.mail_all,
            MailFilter::Unread => &self.mail_unread,
            MailFilter::Starred => &self.mail_starred,
        }
    }

    /// Palette results for `query` (indices into `palette`). Empty query: the
    /// navigation, actions and the most important items. Otherwise every
    /// whitespace-separated term must match; title-prefix matches first.
    pub fn search(&self, query: &str) -> Vec<u32> {
        let q = query.trim().to_lowercase();
        if q.is_empty() {
            let mut per_group: HashMap<Group, usize> = HashMap::new();
            return self
                .palette
                .iter()
                .enumerate()
                .filter(|(_, e)| {
                    let n = per_group.entry(e.group).or_default();
                    *n += 1;
                    let cap = if e.group == Group::Matters { 5 } else { 3 };
                    matches!(e.group, Group::GoTo | Group::Actions) || *n <= cap
                })
                .map(|(i, _)| i as u32)
                .collect();
        }
        // Fuzzy: the title counts most; the subtitle can still find an item.
        // Scattered single-letter matches are noise: demand ~2 points of
        // quality per query letter (a word-start run easily clears it).
        let min = 20 * q.chars().filter(|c| !c.is_whitespace()).count() as i32;
        let mut hits: Vec<(u32, i32)> = self
            .palette
            .iter()
            .enumerate()
            .filter_map(|(i, e)| {
                let t = super::fuzzy::score(&q, &e.title).map(|s| s + 30);
                let sub = super::fuzzy::score(&q, &e.sub);
                // Matters win ties with the raw items they abstract.
                let boost = if e.group == Group::Matters { 15 } else { 0 };
                t.max(sub)
                    .filter(|&s| s >= min)
                    .map(|s| (i as u32, s + boost))
            })
            .collect();
        hits.sort_by_key(|&(i, s)| (std::cmp::Reverse(s), i));
        hits.truncate(50);
        // Grouped display: groups ordered by their best hit, best first inside.
        let mut order: Vec<Group> = Vec::new();
        for &(i, _) in &hits {
            let g = self.palette[i as usize].group;
            if !order.contains(&g) {
                order.push(g);
            }
        }
        hits.sort_by_key(|&(i, s)| {
            let g = self.palette[i as usize].group;
            (order.iter().position(|&x| x == g), std::cmp::Reverse(s))
        });
        hits.into_iter().map(|(i, _)| i).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{TimeZone, Utc};
    use daily_core::{Attendance, fixtures};

    fn local(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> DateTime<Local> {
        Local.with_ymd_and_hms(y, mo, d, h, mi, 0).unwrap()
    }

    fn ev(id: &str, s: DateTime<Local>, mins: i64, all_day: bool) -> CalendarEvent {
        CalendarEvent {
            id: id.to_owned(),
            calendar: "Work".to_owned(),
            title: id.to_owned(),
            start: s.with_timezone(&Utc),
            end: (s + Duration::minutes(mins)).with_timezone(&Utc),
            all_day,
            location: None,
            video_url: None,
            attendance: Attendance::Accepted,
        }
    }

    #[test]
    fn english_relative_times() {
        let now = local(2026, 12, 8, 12, 0);
        assert_eq!(mail_time(local(2026, 12, 8, 9, 5), now), "09:05");
        assert_eq!(mail_time(local(2026, 12, 7, 9, 5), now), "Yesterday");
        assert_eq!(mail_time(local(2026, 12, 4, 9, 5), now), "Fri");
        assert_eq!(mail_time(local(2026, 11, 20, 9, 5), now), "20 Nov");
        assert_eq!(duration_label(45), "45 min");
        assert_eq!(duration_label(60), "1 h");
        assert_eq!(duration_label(90), "1 h 30");
        assert_eq!(ago(local(2026, 12, 8, 11, 48), now), "12m ago");
        assert_eq!(ago(local(2026, 12, 8, 9, 0), now), "3h ago");
        assert_eq!(ago(local(2026, 12, 3, 9, 0), now), "5d ago");
    }

    #[test]
    fn overlapping_events_get_separate_lanes() {
        let mon = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let evs = vec![
            ev("a", local(2026, 12, 8, 9, 0), 60, false),
            ev("b", local(2026, 12, 8, 9, 30), 60, false),
            ev("c", local(2026, 12, 8, 10, 30), 30, false),
            ev("d", local(2026, 12, 9, 0, 0), 24 * 60, true),
            ev("e", local(2026, 12, 20, 9, 0), 30, false), // next week
        ];
        let w = week_layout(&evs, mon);
        assert_eq!(w.days.len(), 7);
        let tue = &w.days[1];
        assert_eq!((tue.dow, tue.num.as_str()), ("TUE", "8"));
        assert_eq!(tue.lanes.len(), 2);
        // "c" starts when "a" ends, so it reuses lane 0.
        assert_eq!(
            tue.lanes[0].iter().map(|p| p.idx).collect::<Vec<_>>(),
            vec![0, 2]
        );
        assert_eq!(tue.lanes[1][0].start_min, 9 * 60 + 30);
        assert_eq!(w.days[2].all_day, vec![3]);
        assert!(w.days[3].all_day.is_empty(), "all-day end is exclusive");
        assert!(w.any_all_day);
        assert!(
            w.days
                .iter()
                .all(|d| d.lanes.iter().flatten().all(|p| p.idx != 4))
        );
        assert_eq!((w.first_hour, w.last_hour), (8, 18));
        assert_eq!(w.title, "Week 50 · 7–13 December");
    }

    #[test]
    fn early_and_overnight_events_widen_the_grid() {
        let mon = NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let evs = vec![ev("late", local(2026, 12, 7, 22, 0), 180, false)];
        let w = week_layout(&evs, mon);
        assert_eq!(w.days[0].lanes[0][0].end_min, 24 * 60);
        assert_eq!(w.days[1].lanes[0][0].start_min, 0);
        assert_eq!(w.days[1].lanes[0][0].end_min, 60);
        assert_eq!((w.first_hour, w.last_hour), (0, 24));
    }

    #[test]
    fn mail_views_and_kpis() {
        let snap = fixtures::snapshot();
        let now = fixtures::now().with_timezone(&Local);
        let d = Derived::build(&snap, now, monday_of(now.date_naive()));
        // Urgent insight first among the important ones.
        let imp = d.mail_list(MailFilter::Important);
        assert_eq!(snap.mail[imp[0] as usize].id, "fixture-mail-1");
        assert_eq!(imp.len(), 3);
        assert_eq!(d.mail_list(MailFilter::All).len(), snap.mail.len());
        assert_eq!(d.kpi.to_answer, 3);
        assert_eq!(d.kpi.reviews, 2);
        assert_eq!(d.mail[0].priority, Some(Priority::Urgent));
    }

    #[test]
    fn palette_search() {
        let snap = fixtures::snapshot();
        let now = fixtures::now().with_timezone(&Local);
        let d = Derived::build(&snap, now, monday_of(now.date_naive()));
        let empty = d.search("");
        assert!(empty.len() >= Page::NAV.len() + 2);
        let hits = d.search("contract");
        assert_eq!(d.palette[hits[0] as usize].target, Target::Mail(0));
        let hits = d.search("sett");
        assert_eq!(
            d.palette[hits[0] as usize].target,
            Target::Page(Page::Settings),
            "title-prefix match first"
        );
        // Raw lists are no destination; only the debug command reaches them.
        assert!(
            !d.palette
                .iter()
                .any(|e| e.target == Target::Page(Page::Calendar))
        );
        let hits = d.search("raw sources");
        assert_eq!(d.palette[hits[0] as usize].target, Target::RawSources);
        assert!(
            d.search("example/daily 42")
                .iter()
                .any(|&i| matches!(d.palette[i as usize].target, Target::Pr(_)))
        );
        assert!(d.search("zzzz").is_empty());
    }
}
