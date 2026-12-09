//! View data derived from the [`Snapshot`], rebuilt only when data (or the
//! day) changes, never per frame. `view` borrows these pre-formatted strings
//! and index lists, so list rendering does no formatting or sorting.

use super::Page;
use chrono::{DateTime, Datelike, Local};
use daily_core::{Priority, Snapshot};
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

pub struct MailRow {
    pub time: String,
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
}

impl Group {
    pub fn label(self) -> &'static str {
        match self {
            Self::Matters => "ONGOING",
            Self::GoTo => "GO TO",
            Self::Actions => "ACTIONS",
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
    /// A matter (index into `snap.matters`): opens it on Ongoing.
    Matter(u32),
    /// The new personal matter sheet (v0.10.0).
    NewMatter,
    /// "Snooze <matter>": its snooze menu (v0.10.0).
    Snooze(u32),
    /// "Show snoozed": Ongoing with the Snoozed section open.
    ShowSnoozed,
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

// ---------------------------------------------------------------------------
// Derived
// ---------------------------------------------------------------------------

#[derive(Default)]
pub struct Derived {
    pub mail: Vec<MailRow>,
    pub palette: Vec<Entry>,
    /// Ongoing: matter indices in display order.
    pub ongoing: Vec<u32>,
}

impl Derived {
    pub fn build(snap: &Snapshot, now: DateTime<Local>) -> Self {
        let mail: Vec<MailRow> = snap
            .mail
            .iter()
            .map(|m| MailRow {
                time: mail_time(m.received.with_timezone(&Local), now),
            })
            .collect();
        let mut palette = Vec::with_capacity(8 + snap.matters.len());
        // Matters, then pages and actions. Raw items are not listed: they are
        // evidence, opened from a matter's sources.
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
        // "Snooze <matter>" for every open one (v0.10.0): found by search,
        // not listed on the empty palette.
        for (i, m) in snap.matters.iter().enumerate() {
            if !m.visible_at(now_utc) || m.state == daily_core::matters::MatterState::Done {
                continue;
            }
            palette.push(Entry::new(
                Target::Snooze(i as u32),
                Group::Actions,
                format!("Snooze {}", crate::ui::pages::dec(&m.title)),
                "hide it until later; it comes back by itself".to_owned(),
                "z",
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
            Target::Refresh,
            Group::Actions,
            "Sync now".to_owned(),
            "sync every source and ask your agent for fresh matters".to_owned(),
            "r",
        ));
        palette.push(Entry::new(
            Target::NewMatter,
            Group::Actions,
            super::quick_add::new_label().to_owned(),
            "your own, kept on this Mac".to_owned(),
            "⌘N",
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
        palette.push(Entry::new(
            Target::ShowSnoozed,
            Group::Actions,
            "Show snoozed".to_owned(),
            "matters you put away until later".to_owned(),
            "⇧Z",
        ));
        Self {
            mail,
            palette,
            ongoing: super::ongoing::order(snap, now.with_timezone(&chrono::Utc)),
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
                    if matches!(e.target, Target::Snooze(_)) {
                        return false;
                    }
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
    use chrono::TimeZone;
    use daily_core::fixtures;

    fn local(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> DateTime<Local> {
        Local.with_ymd_and_hms(y, mo, d, h, mi, 0).unwrap()
    }

    #[test]
    fn english_relative_times() {
        let now = local(2026, 12, 8, 12, 0);
        assert_eq!(mail_time(local(2026, 12, 8, 9, 5), now), "09:05");
        assert_eq!(mail_time(local(2026, 12, 7, 9, 5), now), "Yesterday");
        assert_eq!(mail_time(local(2026, 12, 4, 9, 5), now), "Fri");
        assert_eq!(mail_time(local(2026, 11, 20, 9, 5), now), "20 Nov");
        assert_eq!(ago(local(2026, 12, 8, 11, 48), now), "12m ago");
        assert_eq!(ago(local(2026, 12, 8, 9, 0), now), "3h ago");
        assert_eq!(ago(local(2026, 12, 3, 9, 0), now), "5d ago");
    }

    #[test]
    fn palette_search() {
        let snap = fixtures::snapshot();
        let now = fixtures::now().with_timezone(&Local);
        let d = Derived::build(&snap, now);
        let empty = d.search("");
        assert!(empty.len() >= Page::NAV.len() + 2);
        let hits = d.search("sett");
        assert_eq!(
            d.palette[hits[0] as usize].target,
            Target::Page(Page::Settings),
            "title-prefix match first"
        );
        // Raw items have no page and no palette entry: they are evidence.
        assert!(d.palette.iter().all(|e| matches!(
            e.target,
            Target::Page(_)
                | Target::Matter(_)
                | Target::Refresh
                | Target::Help
                | Target::Ai
                | Target::ReduceMotion
                | Target::NewMatter
                | Target::Snooze(_)
                | Target::ShowSnoozed
        )));
        assert!(d.search("raw sources").is_empty());
        assert!(d.search("zzzz").is_empty());
    }
}
