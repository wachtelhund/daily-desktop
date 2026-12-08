//! "Do next": one prioritised list across mail, calendar, pull requests,
//! issues and Arc, each entry with a one-line reason. Local and
//! deterministic (no AI call): it uses priority badges the AI already
//! attached, due/start times, review requests, CI state and who wrote.
//!
//! [`do_next`] ranks a snapshot; Arc items (their types live with the Arc
//! ingest) enter through [`arc_entry`] and are merged with [`rank`].

use crate::{Attendance, CiState, ItemRef, MailItem, PrRole, Priority, Snapshot, Timestamp};
use chrono::{DateTime, Duration, TimeZone, Utc};

/// Where an entry comes from. `wire()` is the webhook `item.type`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DoKind {
    Mail,
    Event,
    Pr,
    Issue,
    Arc,
}

impl DoKind {
    /// `item.type` in agent requests.
    pub fn wire(self) -> &'static str {
        match self {
            DoKind::Mail => "mail",
            DoKind::Event => "event",
            DoKind::Pr => "pr",
            DoKind::Issue => "issue",
            DoKind::Arc => "arc",
        }
    }
}

/// One ranked entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoItem {
    pub kind: DoKind,
    /// The item's id in its source (mail id, event id, `owner/repo#n`, Arc id).
    pub id: String,
    pub title: String,
    /// One line: why this is on the list now.
    pub why: String,
    /// Higher = sooner. Only the order matters.
    pub score: i32,
    /// The time the entry is about (received, starts, due, updated).
    pub at: Option<Timestamp>,
}

/// Most entries shown.
pub const MAX: usize = 25;

/// Automated senders: never "a real person waiting".
fn automated(m: &MailItem) -> bool {
    let a = m.from_addr.to_ascii_lowercase();
    [
        "noreply",
        "no-reply",
        "donotreply",
        "notifications@",
        "newsletter",
        "mailer-daemon",
        "bounce",
    ]
    .iter()
    .any(|p| a.contains(p))
}

fn hours(d: Duration) -> i64 {
    d.num_minutes().max(0) / 60
}

fn mail_entries(snap: &Snapshot, now: Timestamp, out: &mut Vec<DoItem>) {
    for m in &snap.mail {
        let insight = snap
            .insights
            .iter()
            .find(|i| matches!(&i.item, ItemRef::Mail(id) if *id == m.id));
        let human = !automated(m);
        let waited = hours(now - m.received);
        let (score, why) = match insight.map(|i| i.priority) {
            Some(Priority::Urgent) => (100, insight.map(|i| i.why.clone())),
            Some(Priority::High) => (80, insight.map(|i| i.why.clone())),
            Some(Priority::Normal) if m.needs_reply => (45, insight.map(|i| i.why.clone())),
            Some(Priority::Low) => continue,
            _ if m.needs_reply && human => (40, None),
            _ if m.unread && human => (25, None),
            _ => continue,
        };
        // Waiting longer pushes it up a little (capped at a day).
        let score = score + (waited.min(24) / 3) as i32 + if m.unread { 3 } else { 0 };
        let why = why.filter(|w| !w.trim().is_empty()).unwrap_or_else(|| {
            if m.needs_reply {
                format!("{} is waiting for your reply", m.from_name)
            } else {
                format!("Unread from {}", m.from_name)
            }
        });
        out.push(DoItem {
            kind: DoKind::Mail,
            id: m.id.clone(),
            title: m.subject.clone(),
            why,
            score,
            at: Some(m.received),
        });
    }
}

fn event_entries(snap: &Snapshot, now: Timestamp, out: &mut Vec<DoItem>) {
    for e in &snap.events {
        if e.end <= now || e.all_day {
            continue;
        }
        let until = (e.start - now).num_minutes();
        let rsvp = e.attendance == Attendance::NeedsAction;
        let (score, why) = if until <= 0 {
            continue; // already running: not a to-do
        } else if until <= 15 {
            (95, format!("Starts in {until} min"))
        } else if until <= 120 && rsvp {
            (
                85,
                format!("Starts in {} and you have not replied", span(until)),
            )
        } else if until <= 60 {
            (60, format!("Starts in {until} min"))
        } else if rsvp && until <= 7 * 24 * 60 {
            (55, "Needs your RSVP".to_owned())
        } else {
            continue;
        };
        out.push(DoItem {
            kind: DoKind::Event,
            id: e.id.clone(),
            title: e.title.clone(),
            why,
            score,
            at: Some(e.start),
        });
    }
}

fn span(mins: i64) -> String {
    if mins < 60 {
        format!("{mins} min")
    } else {
        format!("{} h {:02}", mins / 60, mins % 60)
    }
}

fn github_entries(snap: &Snapshot, now: Timestamp, out: &mut Vec<DoItem>) {
    for p in &snap.pull_requests {
        let waited = hours(now - p.updated);
        let (score, why) = match (&p.role, &p.ci) {
            (PrRole::ReviewRequested, _) if p.draft => continue,
            (PrRole::ReviewRequested, CiState::Failing) => (
                50,
                format!("{} asked for your review (CI failing)", p.author),
            ),
            (PrRole::ReviewRequested, _) => (
                70 + (waited.min(48) / 4) as i32,
                format!("{} asked for your review", p.author),
            ),
            (PrRole::Authored, CiState::Failing) => (75, "CI is failing on your PR".to_owned()),
            (PrRole::Authored, _) => continue,
        };
        out.push(DoItem {
            kind: DoKind::Pr,
            id: p.id.clone(),
            title: p.title.clone(),
            why,
            score,
            at: Some(p.updated),
        });
    }
    for i in &snap.issues {
        let bug = i
            .labels
            .iter()
            .any(|l| l.eq_ignore_ascii_case("bug") || l.eq_ignore_ascii_case("urgent"));
        out.push(DoItem {
            kind: DoKind::Issue,
            id: i.id.clone(),
            title: i.title.clone(),
            why: if bug {
                "Bug assigned to you".to_owned()
            } else {
                "Issue assigned to you".to_owned()
            },
            score: if bug { 45 } else { 30 },
            at: Some(i.updated),
        });
    }
}

/// An Arc project/site as a candidate; `None` if nothing is due soon.
pub fn arc_entry(
    id: &str,
    name: &str,
    next_step: Option<&str>,
    due: Option<Timestamp>,
    now: &DateTime<impl TimeZone>,
) -> Option<DoItem> {
    let due = due?;
    // Calendar days in the user's time zone, not hours: an item due today
    // (all-day = local midnight) is not overdue.
    let days = (due.with_timezone(&now.timezone()).date_naive() - now.date_naive()).num_days();
    let (score, when) = match days {
        ..0 => (92, format!("Overdue by {} d", -days)),
        0 => (88, "Due today".to_owned()),
        1 => (78, "Due tomorrow".to_owned()),
        2..=3 => (62, format!("Due in {days} d")),
        4..=7 => (40, format!("Due in {days} d")),
        _ => return None,
    };
    let why = match next_step.map(str::trim).filter(|s| !s.is_empty()) {
        Some(step) => format!("{when}: {step}"),
        None => when,
    };
    Some(DoItem {
        kind: DoKind::Arc,
        id: id.to_owned(),
        title: name.to_owned(),
        why,
        score,
        at: Some(due),
    })
}

/// Sort by score (desc), then earliest time, then id; keep at most [`MAX`].
pub fn rank(mut items: Vec<DoItem>) -> Vec<DoItem> {
    items.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.at.cmp(&b.at))
            .then_with(|| a.id.cmp(&b.id))
    });
    items.truncate(MAX);
    items
}

/// The ranked "Do next" list for a snapshot (Arc: add [`arc_entry`]s and call [`rank`]).
/// `now` carries the user's time zone (calendar-day comparisons).
pub fn candidates<Tz: TimeZone>(snap: &Snapshot, local: &DateTime<Tz>) -> Vec<DoItem> {
    let now = local.with_timezone(&Utc);
    let mut out = Vec::new();
    mail_entries(snap, now, &mut out);
    event_entries(snap, now, &mut out);
    github_entries(snap, now, &mut out);
    for a in &snap.arc {
        if arc_finished(a.status.as_deref()) {
            continue;
        }
        out.extend(arc_entry(
            &a.id,
            &a.name,
            a.next_step.as_deref(),
            a.due,
            local,
        ));
    }
    out
}

/// Free-text Arc status that means nothing is left to do.
fn arc_finished(status: Option<&str>) -> bool {
    let s = status.unwrap_or_default().to_ascii_lowercase();
    ["done", "closed", "complete", "cancel", "archived"]
        .iter()
        .any(|w| s.contains(w))
}

pub fn do_next<Tz: TimeZone>(snap: &Snapshot, now: &DateTime<Tz>) -> Vec<DoItem> {
    rank(candidates(snap, now))
}

#[cfg(test)]
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use super::*;
    use crate::{CalendarEvent, Insight, Issue, PullRequest};
    use chrono::TimeZone;

    fn now() -> Timestamp {
        chrono::Utc.with_ymd_and_hms(2026, 12, 8, 9, 0, 0).unwrap()
    }

    fn mail(
        id: &str,
        from: &str,
        addr: &str,
        mins_ago: i64,
        reply: bool,
        unread: bool,
    ) -> MailItem {
        MailItem {
            id: id.into(),
            thread_id: None,
            from_name: from.into(),
            from_addr: addr.into(),
            subject: format!("subject {id}"),
            snippet: String::new(),
            received: now() - Duration::minutes(mins_ago),
            unread,
            flagged: false,
            needs_reply: reply,
            mailbox: "INBOX".into(),
        }
    }

    fn event(id: &str, in_mins: i64, att: Attendance) -> CalendarEvent {
        CalendarEvent {
            id: id.into(),
            calendar: "Work".into(),
            title: format!("event {id}"),
            start: now() + Duration::minutes(in_mins),
            end: now() + Duration::minutes(in_mins + 30),
            all_day: false,
            location: None,
            video_url: None,
            attendance: att,
        }
    }

    fn pr(id: &str, role: PrRole, ci: CiState) -> PullRequest {
        PullRequest {
            id: id.into(),
            repo: "acme/app".into(),
            number: 1,
            title: format!("pr {id}"),
            author: "dana".into(),
            url: "https://github.com/acme/app/pull/1".into(),
            role,
            draft: false,
            ci,
            updated: now() - Duration::hours(3),
        }
    }

    fn ids(v: &[DoItem]) -> Vec<&str> {
        v.iter().map(|d| d.id.as_str()).collect()
    }

    #[test]
    fn urgent_mail_and_imminent_meeting_lead() {
        let mut s = Snapshot::default();
        s.mail = vec![
            mail("m-urgent", "Maya", "maya@example.com", 30, true, true),
            mail("m-reply", "Jonas", "jonas@example.com", 60, true, false),
            mail("m-news", "News", "newsletter@example.com", 5, false, true),
        ];
        s.insights = vec![Insight {
            item: ItemRef::Mail("m-urgent".into()),
            priority: Priority::Urgent,
            why: "Contract due Friday".into(),
            draft: None,
            created: now(),
        }];
        s.events = vec![
            event("e-soon", 10, Attendance::Accepted),
            event("e-later", 300, Attendance::Accepted),
            event("e-rsvp", 90, Attendance::NeedsAction),
        ];
        s.pull_requests = vec![
            pr("p-review", PrRole::ReviewRequested, CiState::Passing),
            pr("p-mine-red", PrRole::Authored, CiState::Failing),
            pr("p-mine-green", PrRole::Authored, CiState::Passing),
        ];
        let d = do_next(&s, &now());
        assert_eq!(
            ids(&d),
            [
                "m-urgent",
                "e-soon",
                "e-rsvp",
                "p-mine-red",
                "p-review",
                "m-reply"
            ]
        );
        assert_eq!(d[0].why, "Contract due Friday", "AI reason wins");
        assert_eq!(d[1].why, "Starts in 10 min");
        assert_eq!(d[5].why, "Jonas is waiting for your reply");
        assert!(
            !ids(&d).contains(&"m-news"),
            "automated senders are not to-dos"
        );
        assert!(!ids(&d).contains(&"e-later"), "far events are not to-dos");
        assert!(!ids(&d).contains(&"p-mine-green"));
    }

    #[test]
    fn running_and_past_events_and_low_mail_are_skipped() {
        let mut s = Snapshot::default();
        s.events = vec![
            event("running", -5, Attendance::Accepted),
            event("past", -120, Attendance::NeedsAction),
        ];
        s.mail = vec![mail("low", "Ana", "ana@example.com", 10, true, true)];
        s.insights = vec![Insight {
            item: ItemRef::Mail("low".into()),
            priority: Priority::Low,
            why: String::new(),
            draft: None,
            created: now(),
        }];
        assert!(do_next(&s, &now()).is_empty());
    }

    #[test]
    fn issues_rank_bugs_higher() {
        let mut s = Snapshot::default();
        let issue = |id: &str, label: &str| Issue {
            id: id.into(),
            repo: "acme/app".into(),
            number: 2,
            title: id.into(),
            url: "https://github.com/acme/app/issues/2".into(),
            labels: vec![label.into()],
            updated: now(),
        };
        s.issues = vec![issue("i-chore", "chore"), issue("i-bug", "bug")];
        assert_eq!(ids(&do_next(&s, &now())), ["i-bug", "i-chore"]);
    }

    #[test]
    fn arc_due_dates_merge_into_the_ranking() {
        let mut s = Snapshot::default();
        s.pull_requests = vec![pr("p-review", PrRole::ReviewRequested, CiState::Passing)];
        let mut v = candidates(&s, &now());
        v.extend(arc_entry(
            "a-over",
            "Site Lund",
            Some("Sign off install"),
            Some(now() - Duration::days(2)),
            &now(),
        ));
        v.extend(arc_entry(
            "a-far",
            "Site Malmo",
            None,
            Some(now() + Duration::days(30)),
            &now(),
        ));
        v.extend(arc_entry("a-nodue", "Site Ystad", None, None, &now()));
        let d = rank(v);
        assert_eq!(ids(&d), ["a-over", "p-review"]);
        assert_eq!(d[0].why, "Overdue by 2 d: Sign off install");
        assert_eq!(d[0].kind.wire(), "arc");
    }

    #[test]
    fn snapshot_arc_items_rank_by_calendar_day_and_skip_finished() {
        let arc = |id: &str, status: Option<&str>, due: Timestamp| crate::ArcItem {
            id: id.into(),
            kind: crate::ArcKind::Site,
            name: id.into(),
            status: status.map(Into::into),
            phase: None,
            next_step: None,
            due: Some(due),
            due_all_day: true,
            owner: None,
            site: None,
            updated_at: None,
            url: "https://arc.example.invalid/sites/1".into(),
        };
        let midnight = |d: i64| {
            chrono::Utc.with_ymd_and_hms(2026, 12, 8, 0, 0, 0).unwrap() + Duration::days(d)
        };
        let mut s = Snapshot::default();
        s.arc = vec![
            arc("a-today", Some("Installing"), midnight(0)),
            arc("a-done", Some("Done"), midnight(-1)),
            arc("a-tomorrow", None, midnight(1)),
        ];
        let d = do_next(&s, &now());
        assert_eq!(ids(&d), ["a-today", "a-tomorrow"]);
        assert_eq!(d[0].why, "Due today");
        assert_eq!(d[1].why, "Due tomorrow");
    }

    #[test]
    fn all_day_due_is_local_midnight() {
        // UTC+1: local midnight on 8 Dec is 23:00 UTC on 7 Dec.
        let tz = chrono::FixedOffset::east_opt(3600).unwrap();
        let local_now = tz.with_ymd_and_hms(2026, 12, 8, 9, 41, 0).unwrap();
        let due = tz
            .with_ymd_and_hms(2026, 12, 8, 0, 0, 0)
            .unwrap()
            .with_timezone(&Utc);
        let e = arc_entry("a", "Site", None, Some(due), &local_now).unwrap();
        assert_eq!(e.why, "Due today");
    }

    #[test]
    fn ranking_is_stable_and_capped() {
        let mut s = Snapshot::default();
        s.mail = (0..40)
            .map(|i| {
                mail(
                    &format!("m{i:02}"),
                    "Person",
                    "p@example.com",
                    60,
                    true,
                    false,
                )
            })
            .collect();
        let d = do_next(&s, &now());
        assert_eq!(d.len(), MAX);
        assert_eq!(d[0].id, "m00", "ties break by id");
        assert_eq!(do_next(&s, &now()), d);
    }
}
