//! Personal matters (v0.10.0): matters the user creates in the app ("New matter" / "New
//! quest"), next to the ones the agent pushes. They live in the same store collection under
//! ids starting with [`PERSONAL_PREFIX`], which an agent push never uses, replaces or deletes.
//!
//! Everything here is pure: the sheet's [`Draft`], its validation, the [`Matter`] it becomes,
//! and the ask "Hand to agent" sends.

use crate::matters::{Matter, MatterState, NextStep, Rarity};
use chrono::{DateTime, Datelike, NaiveDate, NaiveTime, Utc};

/// Id prefix of the user's own matters. Agent pushes with this prefix are ignored.
pub const PERSONAL_PREFIX: &str = "user-";
/// Longest title.
pub const TITLE_MAX: usize = 200;
/// Longest notes.
pub const NOTES_MAX: usize = 2000;
/// Most checklist steps.
pub const STEPS_MAX: usize = 20;
/// Longest step text.
pub const STEP_MAX: usize = 300;

/// A matter id made by the user (not the agent).
pub fn is_personal_id(id: &str) -> bool {
    id.starts_with(PERSONAL_PREFIX)
}

/// When it is due, as the sheet offers it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum DuePick {
    #[default]
    None,
    Today,
    Tomorrow,
    /// Seven days from today.
    NextWeek,
    /// The typed date (`YYYY-MM-DD`).
    Date,
}

impl DuePick {
    pub const ALL: [Self; 5] = [
        Self::None,
        Self::Today,
        Self::Tomorrow,
        Self::NextWeek,
        Self::Date,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Today => "Today",
            Self::Tomorrow => "Tomorrow",
            Self::NextWeek => "Next week",
            Self::Date => "Date",
        }
    }
}

/// What the sheet holds while the user types.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Draft {
    pub title: String,
    pub notes: String,
    pub rarity: Rarity,
    pub due: DuePick,
    /// `YYYY-MM-DD`, used when `due` is [`DuePick::Date`].
    pub date: String,
    /// One step per line.
    pub steps: String,
}

/// Something the sheet must fix before it can save (shown inline, next to its field).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Problem {
    TitleMissing,
    TitleTooLong,
    NotesTooLong,
    DateInvalid,
    TooManySteps,
    StepTooLong,
}

impl Problem {
    pub fn message(self) -> String {
        match self {
            Self::TitleMissing => "Give it a title.".into(),
            Self::TitleTooLong => format!("Keep the title under {TITLE_MAX} characters."),
            Self::NotesTooLong => format!("Keep the notes under {NOTES_MAX} characters."),
            Self::DateInvalid => "Type the date as YYYY-MM-DD.".into(),
            Self::TooManySteps => format!("At most {STEPS_MAX} steps."),
            Self::StepTooLong => format!("Keep each step under {STEP_MAX} characters."),
        }
    }

    /// The field it belongs to: `"title" | "notes" | "due" | "steps"`.
    pub fn field(self) -> &'static str {
        match self {
            Self::TitleMissing | Self::TitleTooLong => "title",
            Self::NotesTooLong => "notes",
            Self::DateInvalid => "due",
            Self::TooManySteps | Self::StepTooLong => "steps",
        }
    }
}

impl Draft {
    /// The sheet for editing `m` (its title, notes, rarity, due date and steps).
    pub fn of(m: &Matter) -> Self {
        let (due, date) = match m.due {
            Some(d) => (DuePick::Date, d.date_naive().format("%Y-%m-%d").to_string()),
            None => (DuePick::None, String::new()),
        };
        Self {
            title: m.title.clone(),
            notes: m.status.clone(),
            rarity: m.rarity,
            due,
            date,
            steps: m
                .next_steps
                .iter()
                .map(|s| s.text.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }

    /// The steps as typed: one per non-empty line, trimmed.
    pub fn step_lines(&self) -> Vec<&str> {
        self.steps
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect()
    }

    /// The due day `today` (the user's local date), or a problem with the typed date.
    pub fn due_day(&self, today: NaiveDate) -> Result<Option<NaiveDate>, Problem> {
        Ok(match self.due {
            DuePick::None => None,
            DuePick::Today => Some(today),
            DuePick::Tomorrow => today.succ_opt(),
            DuePick::NextWeek => today.checked_add_days(chrono::Days::new(7)),
            DuePick::Date => {
                let t = self.date.trim();
                if t.is_empty() {
                    None
                } else {
                    Some(parse_date(t).ok_or(Problem::DateInvalid)?)
                }
            }
        })
    }

    /// Every problem, in field order (empty: it can be saved).
    pub fn problems(&self, today: NaiveDate) -> Vec<Problem> {
        let mut v = Vec::new();
        let title = self.title.trim();
        if title.is_empty() {
            v.push(Problem::TitleMissing);
        } else if title.chars().count() > TITLE_MAX {
            v.push(Problem::TitleTooLong);
        }
        if self.notes.trim().chars().count() > NOTES_MAX {
            v.push(Problem::NotesTooLong);
        }
        if let Err(p) = self.due_day(today) {
            v.push(p);
        }
        let steps = self.step_lines();
        if steps.len() > STEPS_MAX {
            v.push(Problem::TooManySteps);
        }
        if steps.iter().any(|s| s.chars().count() > STEP_MAX) {
            v.push(Problem::StepTooLong);
        }
        v
    }

    /// The matter this draft saves as: a new one with `id`, or `prev` edited (its id, state,
    /// and the done ticks of steps whose text is unchanged are kept). `today` is the user's
    /// local date at `now`.
    pub fn build(
        &self,
        id: &str,
        prev: Option<&Matter>,
        today: NaiveDate,
        now: DateTime<Utc>,
    ) -> Result<Matter, Vec<Problem>> {
        let problems = self.problems(today);
        if !problems.is_empty() {
            return Err(problems);
        }
        let due = self.due_day(today).ok().flatten().map(all_day);
        let mut used: Vec<String> = Vec::new();
        let mut next = 1;
        let next_steps = self
            .step_lines()
            .into_iter()
            .map(|t| {
                // An unchanged step keeps its id and tick.
                let old = prev.and_then(|p| {
                    p.next_steps
                        .iter()
                        .find(|s| s.text == t && !used.contains(&s.id))
                });
                let (sid, done) = match old {
                    Some(s) => (s.id.clone(), s.done),
                    None => loop {
                        let c = format!("s{next}");
                        next += 1;
                        let taken = prev.is_some_and(|p| p.next_steps.iter().any(|s| s.id == c));
                        if !taken && !used.contains(&c) {
                            break (c, false);
                        }
                    },
                };
                used.push(sid.clone());
                NextStep {
                    id: sid,
                    text: t.to_owned(),
                    done,
                    do_it: false,
                }
            })
            .collect();
        Ok(Matter {
            id: prev.map_or_else(|| id.to_owned(), |p| p.id.clone()),
            title: self.title.trim().to_owned(),
            status: self.notes.trim().to_owned(),
            state: prev.map_or(MatterState::Active, |p| p.state),
            priority: priority(self.rarity, due, today),
            phase: None,
            progress_permille: None,
            blocking: None,
            waiting_on: None,
            next_steps,
            do_it: None,
            actions: Vec::new(),
            due,
            due_all_day: due.is_some(),
            updated_at: now,
            sources: Vec::new(),
            tags: Vec::new(),
            rarity: self.rarity,
        })
    }
}

/// Tick (`done`) or untick step `step_id` of a personal matter. Ticking the last open step
/// completes it, like an agent matter; unticking one of a completed matter reopens it.
/// Returns whether anything changed.
pub fn tick(m: &mut Matter, step_id: &str, done: bool, now: DateTime<Utc>) -> bool {
    let Some(s) = m.next_steps.iter_mut().find(|s| s.id == step_id) else {
        return false;
    };
    if s.done == done {
        return false;
    }
    s.done = done;
    m.updated_at = now;
    if done && m.next_steps.iter().all(|s| s.done) {
        m.state = MatterState::Done;
    } else if !done && m.state == MatterState::Done {
        m.state = MatterState::Active;
    }
    true
}

/// "Complete" / "Mark resolved" on a personal matter (it fades from home after 24 h).
pub fn complete(m: &mut Matter, now: DateTime<Utc>) {
    m.state = MatterState::Done;
    m.updated_at = now;
}

/// `YYYY-MM-DD` (also `YYYY-M-D`).
pub fn parse_date(s: &str) -> Option<NaiveDate> {
    let mut it = s.trim().split('-');
    let (y, m, d) = (it.next()?, it.next()?, it.next()?);
    if it.next().is_some() || y.len() != 4 {
        return None;
    }
    NaiveDate::from_ymd_opt(y.parse().ok()?, m.parse().ok()?, d.parse().ok()?)
}

/// An all-day due date: noon UTC that day, which reads as the same day in every time zone
/// from UTC-11 to UTC+11.
pub fn all_day(d: NaiveDate) -> DateTime<Utc> {
    d.and_time(NaiveTime::from_hms_opt(12, 0, 0).unwrap_or_default())
        .and_utc()
}

/// Where a personal matter sorts among the agent's (priority 1 first): by rarity
/// (legendary 1, epic 2, rare 3, common 4), one higher when due today, tomorrow or overdue.
pub fn priority(r: Rarity, due: Option<DateTime<Utc>>, today: NaiveDate) -> u32 {
    let base: u32 = match r {
        Rarity::Legendary => 1,
        Rarity::Epic => 2,
        Rarity::Rare => 3,
        Rarity::Common => 4,
    };
    let soon = due.is_some_and(|d| (d.date_naive() - today).num_days() <= 1);
    if soon {
        base.saturating_sub(1).max(1)
    } else {
        base
    }
}

/// The ask "Hand to agent" sends as the prompt of an `act` on the matter: everything the
/// agent needs, since it never saw this matter.
pub fn hand_off_prompt(m: &Matter) -> String {
    let mut s = format!(
        "I created this matter myself in the app. Please take it over: work on it, and push it \
         back as your own matter if you keep tracking it.\n\nTitle: {}",
        m.title
    );
    if m.rarity != Rarity::Common {
        let r = match m.rarity {
            Rarity::Rare => "rare",
            Rarity::Epic => "epic",
            Rarity::Legendary => "legendary",
            Rarity::Common => "common",
        };
        s.push_str(&format!("\nRarity: {r}"));
    }
    if let Some(d) = m.due {
        let d = d.date_naive();
        s.push_str(&format!(
            "\nDue: {} {} {} {}",
            WEEKDAY[d.weekday().num_days_from_monday() as usize],
            d.day(),
            MONTH[d.month0() as usize],
            d.year()
        ));
    }
    if !m.status.trim().is_empty() {
        s.push_str("\n\nNotes:\n");
        s.push_str(m.status.trim());
    }
    if !m.next_steps.is_empty() {
        s.push_str("\n\nSteps:");
        for st in &m.next_steps {
            s.push_str(&format!(
                "\n- [{}] {}",
                if st.done { "x" } else { " " },
                st.text
            ));
        }
    }
    s
}

const WEEKDAY: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const MONTH: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

#[cfg(test)]
mod tests {
    use super::*;

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn now() -> DateTime<Utc> {
        all_day(day(2026, 12, 9))
    }

    fn draft(title: &str) -> Draft {
        Draft {
            title: title.into(),
            ..Draft::default()
        }
    }

    #[test]
    fn validation_is_per_field() {
        let today = day(2026, 12, 9);
        assert_eq!(draft("  ").problems(today), [Problem::TitleMissing]);
        assert!(draft("Book the dentist").problems(today).is_empty());
        let long = draft(&"x".repeat(TITLE_MAX + 1));
        assert_eq!(long.problems(today), [Problem::TitleTooLong]);
        let mut d = draft("Renew passport");
        d.due = DuePick::Date;
        d.date = "2026-13-01".into();
        assert_eq!(d.problems(today), [Problem::DateInvalid]);
        assert_eq!(Problem::DateInvalid.field(), "due");
        // An empty date field is simply no due date.
        d.date = " ".into();
        assert!(d.problems(today).is_empty());
        d.steps = (0..=STEPS_MAX).map(|i| format!("step {i}\n")).collect();
        assert_eq!(d.problems(today), [Problem::TooManySteps]);
        d.steps = "x".repeat(STEP_MAX + 1);
        assert_eq!(d.problems(today), [Problem::StepTooLong]);
        d.notes = "n".repeat(NOTES_MAX + 1);
        assert!(d.problems(today).contains(&Problem::NotesTooLong));
    }

    #[test]
    fn due_presets_and_dates() {
        let today = day(2026, 12, 9);
        let mut d = draft("t");
        for (p, want) in [
            (DuePick::None, None),
            (DuePick::Today, Some(today)),
            (DuePick::Tomorrow, Some(day(2026, 12, 10))),
            (DuePick::NextWeek, Some(day(2026, 12, 16))),
        ] {
            d.due = p;
            assert_eq!(d.due_day(today), Ok(want), "{p:?}");
        }
        d.due = DuePick::Date;
        d.date = "2027-1-5".into();
        assert_eq!(d.due_day(today), Ok(Some(day(2027, 1, 5))));
        for bad in ["5/1/2027", "27-01-05", "2027-02-30", "2027-01-05-1", "soon"] {
            assert_eq!(parse_date(bad), None, "{bad}");
        }
    }

    #[test]
    fn build_makes_a_personal_matter() {
        let mut d = draft("  Plan the team offsite ");
        d.notes = "Venue for 12 people\nBudget approved".into();
        d.rarity = Rarity::Epic;
        d.due = DuePick::Tomorrow;
        d.steps = "Shortlist venues\n\n  Ask for quotes  \n".into();
        let m = d.build("user-1", None, day(2026, 12, 9), now()).unwrap();
        assert!(is_personal_id(&m.id));
        assert_eq!(m.title, "Plan the team offsite");
        assert_eq!(m.status, "Venue for 12 people\nBudget approved");
        assert_eq!(m.state, MatterState::Active);
        assert_eq!(m.rarity, Rarity::Epic);
        assert!(m.due_all_day);
        assert_eq!(m.due.unwrap().date_naive(), day(2026, 12, 10));
        let steps: Vec<(&str, &str)> = m
            .next_steps
            .iter()
            .map(|s| (s.id.as_str(), s.text.as_str()))
            .collect();
        assert_eq!(
            steps,
            [("s1", "Shortlist venues"), ("s2", "Ask for quotes")]
        );
        // Epic due tomorrow sorts with the agent's most important ones.
        assert_eq!(m.priority, 1);
        assert!(m.do_it.is_none() && m.sources.is_empty());
        assert_eq!(
            draft("").build("user-1", None, day(2026, 12, 9), now()),
            Err(vec![Problem::TitleMissing])
        );
    }

    #[test]
    fn edit_keeps_id_state_and_ticks() {
        let mut d = draft("Taxes");
        d.steps = "Collect receipts\nFill in the form".into();
        let mut m = d.build("user-9", None, day(2026, 12, 9), now()).unwrap();
        m.next_steps[0].done = true;
        m.state = MatterState::Waiting;
        let mut e = Draft::of(&m);
        assert_eq!(e.title, "Taxes");
        assert_eq!(e.steps, "Collect receipts\nFill in the form");
        e.steps = "Fill in the form\nCollect receipts\nFile it".into();
        e.title = "Taxes 2026".into();
        let m2 = e
            .build("user-other", Some(&m), day(2026, 12, 9), now())
            .unwrap();
        assert_eq!(m2.id, "user-9");
        assert_eq!(m2.state, MatterState::Waiting);
        let v: Vec<(&str, &str, bool)> = m2
            .next_steps
            .iter()
            .map(|s| (s.id.as_str(), s.text.as_str(), s.done))
            .collect();
        assert_eq!(
            v,
            [
                ("s2", "Fill in the form", false),
                ("s1", "Collect receipts", true),
                ("s3", "File it", false)
            ]
        );
        // A due date round-trips through the date field.
        let mut d = draft("Dentist");
        d.due = DuePick::NextWeek;
        let m = d.build("user-2", None, day(2026, 12, 9), now()).unwrap();
        let e = Draft::of(&m);
        assert_eq!((e.due, e.date.as_str()), (DuePick::Date, "2026-12-16"));
    }

    #[test]
    fn ticks_complete_and_reopen() {
        let mut d = draft("Errands");
        d.steps = "Post office\nPharmacy".into();
        let mut m = d.build("user-5", None, day(2026, 12, 9), now()).unwrap();
        assert!(tick(&mut m, "s1", true, now()));
        assert!(!tick(&mut m, "s1", true, now()), "no change");
        assert!(!tick(&mut m, "nope", true, now()));
        assert_eq!(m.state, MatterState::Active);
        assert!(tick(&mut m, "s2", true, now()));
        assert_eq!(m.state, MatterState::Done, "the last tick completes it");
        assert!(tick(&mut m, "s2", false, now()));
        assert_eq!(m.state, MatterState::Active, "an untick reopens it");
        complete(&mut m, now());
        assert_eq!(m.state, MatterState::Done);
    }

    #[test]
    fn priority_by_rarity_and_due() {
        let today = day(2026, 12, 9);
        assert_eq!(priority(Rarity::Common, None, today), 4);
        assert_eq!(priority(Rarity::Rare, None, today), 3);
        assert_eq!(priority(Rarity::Legendary, None, today), 1);
        let soon = Some(all_day(day(2026, 12, 8)));
        assert_eq!(priority(Rarity::Common, soon, today), 3);
        assert_eq!(priority(Rarity::Legendary, soon, today), 1);
        let later = Some(all_day(day(2026, 12, 20)));
        assert_eq!(priority(Rarity::Rare, later, today), 3);
    }

    #[test]
    fn hand_off_prompt_carries_everything() {
        let mut d = draft("Renew passport");
        d.notes = "Expires in March".into();
        d.rarity = Rarity::Rare;
        d.due = DuePick::Date;
        d.date = "2027-01-15".into();
        d.steps = "Book a photo\nFill the form".into();
        let mut m = d.build("user-3", None, day(2026, 12, 9), now()).unwrap();
        m.next_steps[0].done = true;
        let p = hand_off_prompt(&m);
        assert!(p.contains("Title: Renew passport"), "{p}");
        assert!(p.contains("Rarity: rare"), "{p}");
        assert!(p.contains("Due: Fri 15 Jan 2027"), "{p}");
        assert!(p.contains("Notes:\nExpires in March"), "{p}");
        assert!(p.contains("- [x] Book a photo\n- [ ] Fill the form"), "{p}");
        let bare = hand_off_prompt(
            &draft("Call mom")
                .build("user-4", None, day(2026, 12, 9), now())
                .unwrap(),
        );
        assert!(!bare.contains("Notes:") && !bare.contains("Steps:") && !bare.contains("Rarity"));
    }
}
