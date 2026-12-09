//! Snooze / remind me later (v0.10.0): the user puts an open matter away
//! until a chosen time; it leaves the home list and comes back by itself.
//!
//! - [`Preset`]: "In 1 hour", "Later today", "Tomorrow 09:00", "Next week"
//!   and "Until it changes", computed in local time ([`Preset::wake_at`]).
//! - [`verdict`] / [`sweep`]: when a snooze ends (its time, a change by the
//!   agent, or an escalation to blocked/legendary) and when it is dropped
//!   (the matter is gone or done). Pure; the UI runs them on its clock tick.
//! - Persistence: one kv row (`matters.snoozed`) in the local store, keyed
//!   by matter id. It lives beside the matters, so agent pushes (merge or
//!   replace) never touch it. Writes go to one writer thread, never the UI.
//!
//! Local only: the agent is not told (its protocol has no request kind that
//! agents are promised to ignore).

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveTime, TimeZone, Timelike, Utc};
use daily_core::Result;
use daily_core::matters::{Matter, MatterState, Rarity};
use daily_store::Store;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, OnceLock, RwLock};

/// kv: matter id -> [`Snooze`] (JSON object).
pub const KEY: &str = "matters.snoozed";

/// Morning presets wake at this hour (local).
const MORNING: u32 = 9;
/// "Later today" wakes at this hour (local) ...
const EVENING: u32 = 18;
/// ... unless it is this late already: then in [`LATER`].
const LATE_AFTER: u32 = 15;
const LATER: i64 = 3;
/// Before this hour "Tomorrow" still means the coming morning (it is past
/// midnight, the user has not slept yet).
const NIGHT_ENDS: u32 = 5;

/// The snooze menu's choices, in menu order (keys 1 to 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Preset {
    Hour,
    LaterToday,
    Tomorrow,
    NextWeek,
    /// Until the agent pushes an update (newer `updated_at`, new state or rarity).
    UntilChange,
}

impl Preset {
    pub const ALL: [Preset; 5] = [
        Self::Hour,
        Self::LaterToday,
        Self::Tomorrow,
        Self::NextWeek,
        Self::UntilChange,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Hour => "In 1 hour",
            Self::LaterToday => "Later today",
            Self::Tomorrow => "Tomorrow",
            Self::NextWeek => "Next week",
            Self::UntilChange => "Until it changes",
        }
    }

    /// The menu key ("1" to "5").
    pub fn key(self) -> &'static str {
        match self {
            Self::Hour => "1",
            Self::LaterToday => "2",
            Self::Tomorrow => "3",
            Self::NextWeek => "4",
            Self::UntilChange => "5",
        }
    }

    /// The preset for a menu key.
    pub fn of_key(c: char) -> Option<Self> {
        Self::ALL.into_iter().find(|p| p.key().starts_with(c))
    }

    /// When the snooze ends, from `now` in its own time zone (the app
    /// passes `Local`); `None` = until the matter changes.
    pub fn wake_at<Tz: TimeZone>(self, now: &DateTime<Tz>) -> Option<DateTime<Utc>> {
        let tz = now.timezone();
        let n = now.naive_local();
        let utc = now.with_timezone(&Utc);
        let at = |d: NaiveDate, h: u32| at_local(&tz, d, h);
        Some(match self {
            Self::Hour => utc + Duration::hours(1),
            Self::LaterToday if n.hour() >= LATE_AFTER => utc + Duration::hours(LATER),
            Self::LaterToday => at(n.date(), EVENING),
            Self::Tomorrow if n.hour() < NIGHT_ENDS => at(n.date(), MORNING),
            Self::Tomorrow => at(n.date() + Duration::days(1), MORNING),
            Self::NextWeek => {
                // The coming Monday (a week ahead on a Monday).
                let ahead = 7 - i64::from(n.weekday().num_days_from_monday());
                at(n.date() + Duration::days(ahead), MORNING)
            }
            Self::UntilChange => return None,
        })
    }
}

/// `h`:00 on local date `d` as an instant. DST-safe: an ambiguous time
/// (clocks go back) is the earlier one; a time that does not exist (clocks
/// go forward) moves on by the gap, like a wall clock would.
pub fn at_local<Tz: TimeZone>(tz: &Tz, d: NaiveDate, h: u32) -> DateTime<Utc> {
    let t = d.and_time(NaiveTime::from_hms_opt(h, 0, 0).unwrap_or_default());
    for shift in [0, 1, 2] {
        if let Some(x) = tz
            .from_local_datetime(&(t + Duration::hours(shift)))
            .earliest()
        {
            return x.with_timezone(&Utc);
        }
    }
    Utc.from_utc_datetime(&t)
}

/// "today 18:00", "tomorrow 09:00", "Tue 09:00" (this week), "Tue 15 Dec 09:00";
/// "on next update" for a snooze until the matter changes.
pub fn wakes_label<Tz: TimeZone>(until: Option<DateTime<Utc>>, now: &DateTime<Tz>) -> String {
    let Some(u) = until else {
        return "on next update".into();
    };
    let w = u.with_timezone(&now.timezone()).naive_local();
    let days = (w.date() - now.naive_local().date()).num_days();
    let hm = w.format("%H:%M");
    match days {
        ..=0 => format!("today {hm}"),
        1 => format!("tomorrow {hm}"),
        2..=6 => format!("{} {hm}", w.format("%a")),
        _ => format!("{} {hm}", w.format("%a %-d %b")),
    }
}

/// What the matter looked like when it was snoozed (to see a change).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seen {
    pub updated_at: DateTime<Utc>,
    pub state: MatterState,
    #[serde(default)]
    pub rarity: Rarity,
}

impl Seen {
    pub fn of(m: &Matter) -> Self {
        Self {
            updated_at: m.updated_at,
            state: m.state,
            rarity: m.rarity,
        }
    }
}

/// One snoozed matter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snooze {
    /// When it was snoozed.
    pub at: DateTime<Utc>,
    /// When it wakes; `None` = when the matter changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub until: Option<DateTime<Utc>>,
    pub seen: Seen,
}

impl Snooze {
    pub fn new(m: &Matter, preset: Preset, now: &DateTime<impl TimeZone>) -> Self {
        Self {
            at: now.with_timezone(&Utc),
            until: preset.wake_at(now),
            seen: Seen::of(m),
        }
    }
}

/// Every snooze, by matter id.
pub type Snoozes = BTreeMap<String, Snooze>;

/// Why a snoozed matter came back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// Its time came.
    Time,
    /// "Until it changes", and the agent changed it.
    Changed,
    /// The agent escalated it (now blocked or legendary): back early.
    Escalated,
}

/// What to do with one snooze now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Keep,
    Wake(Why),
    /// The matter is gone or done: forget the snooze.
    Drop,
}

/// The rule for one snooze (`m`: the matter as it is now, if it still exists).
pub fn verdict(s: &Snooze, m: Option<&Matter>, now: DateTime<Utc>) -> Verdict {
    let Some(m) = m else { return Verdict::Drop };
    if m.state == MatterState::Done {
        return Verdict::Drop;
    }
    let blocked = m.state == MatterState::Blocked && s.seen.state != MatterState::Blocked;
    let legendary = m.rarity == Rarity::Legendary && s.seen.rarity != Rarity::Legendary;
    if blocked || legendary {
        return Verdict::Wake(Why::Escalated);
    }
    match s.until {
        Some(t) if now >= t => Verdict::Wake(Why::Time),
        Some(_) => Verdict::Keep,
        None if m.updated_at > s.seen.updated_at
            || m.state != s.seen.state
            || m.rarity != s.seen.rarity =>
        {
            Verdict::Wake(Why::Changed)
        }
        None => Verdict::Keep,
    }
}

/// What [`sweep`] did.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Swept {
    /// Matter ids that woke (in id order) and why.
    pub woken: Vec<(String, Why)>,
    pub dropped: usize,
}

impl Swept {
    pub fn changed(&self) -> bool {
        !self.woken.is_empty() || self.dropped > 0
    }
}

/// Apply [`verdict`] to every snooze against the current matters: woken and
/// dropped ones are removed.
pub fn sweep(snoozes: &mut Snoozes, matters: &[Matter], now: DateTime<Utc>) -> Swept {
    let mut out = Swept::default();
    snoozes.retain(|id, s| {
        let m = matters.iter().find(|m| &m.id == id);
        match verdict(s, m, now) {
            Verdict::Keep => true,
            Verdict::Wake(w) => {
                out.woken.push((id.clone(), w));
                false
            }
            Verdict::Drop => {
                out.dropped += 1;
                false
            }
        }
    });
    out
}

// ---------------------------------------------------------------------------
// Persistence
// ---------------------------------------------------------------------------

/// The saved snoozes (unreadable or missing: none).
pub fn load_in(store: &Store) -> Result<Snoozes> {
    Ok(store
        .get_kv(KEY)?
        .and_then(|j| serde_json::from_str(&j).ok())
        .unwrap_or_default())
}

pub fn save_in(store: &Store, s: &Snoozes) -> Result<()> {
    store.set_kv(KEY, &serde_json::to_string(s)?)
}

type Loading = std::thread::JoinHandle<Snoozes>;

fn loading() -> &'static Mutex<Option<Loading>> {
    static L: OnceLock<Mutex<Option<Loading>>> = OnceLock::new();
    L.get_or_init(|| Mutex::new(None))
}

/// Start reading the saved snoozes on a helper thread (beside the snapshot
/// prewarm), so the first frame already hides snoozed matters.
pub fn prewarm() {
    let h = std::thread::Builder::new()
        .name("daily-snooze-load".into())
        .spawn(|| {
            daily_store::Store::open(&daily_store::default_path())
                .and_then(|s| load_in(&s))
                .unwrap_or_default()
        });
    if let (Ok(h), Ok(mut g)) = (h, loading().lock()) {
        *g = Some(h);
    }
}

/// Join [`prewarm`] (none when it was not started).
pub fn take() -> Snoozes {
    let h = loading().lock().ok().and_then(|mut g| g.take());
    h.and_then(|h| h.join().ok()).unwrap_or_default()
}

/// Save on the writer thread (one thread, so writes land in order; a burst
/// of changes writes only the latest).
pub fn save(s: &Snoozes) {
    publish(s);
    static TX: OnceLock<Mutex<Sender<Snoozes>>> = OnceLock::new();
    let tx = TX.get_or_init(|| {
        let (tx, rx) = channel::<Snoozes>();
        let _ = std::thread::Builder::new()
            .name("daily-snooze".into())
            .spawn(move || {
                while let Ok(mut s) = rx.recv() {
                    while let Ok(newer) = rx.try_recv() {
                        s = newer;
                    }
                    let r = daily_store::Store::open(&daily_store::default_path())
                        .and_then(|st| save_in(&st, &s));
                    if let Err(e) = r {
                        log::warn!("snooze: save failed: {e}");
                    }
                }
            });
        Mutex::new(tx)
    });
    if let Ok(tx) = tx.lock() {
        let _ = tx.send(s.clone());
    }
}

fn snoozed_ids() -> &'static RwLock<HashSet<String>> {
    static S: OnceLock<RwLock<HashSet<String>>> = OnceLock::new();
    S.get_or_init(RwLock::default)
}

/// Tell the rest of the process (the dock badge thread) which matters are
/// snoozed. No IO.
pub fn publish(s: &Snoozes) {
    if let Ok(mut g) = snoozed_ids().write() {
        *g = s.keys().cloned().collect();
    }
}

/// The matters snoozed right now (as last published by the UI).
pub fn snoozed() -> HashSet<String> {
    snoozed_ids().read().map(|g| g.clone()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{FixedOffset, MappedLocalTime, NaiveDateTime, Weekday};

    fn cet() -> FixedOffset {
        FixedOffset::east_opt(3600).unwrap()
    }

    /// Local time in a fixed +01:00 zone.
    fn at(y: i32, mo: u32, d: u32, h: u32, mi: u32) -> DateTime<FixedOffset> {
        cet().with_ymd_and_hms(y, mo, d, h, mi, 0).unwrap()
    }

    fn local_of(u: DateTime<Utc>) -> NaiveDateTime {
        u.with_timezone(&cet()).naive_local()
    }

    fn hm(u: DateTime<Utc>) -> String {
        local_of(u).format("%a %d %H:%M").to_string()
    }

    #[test]
    fn in_one_hour() {
        let now = at(2026, 12, 9, 23, 30); // Wed late evening
        assert_eq!(hm(Preset::Hour.wake_at(&now).unwrap()), "Thu 10 00:30");
    }

    #[test]
    fn later_today_is_six_pm_or_three_hours() {
        let p = Preset::LaterToday;
        assert_eq!(
            hm(p.wake_at(&at(2026, 12, 9, 10, 0)).unwrap()),
            "Wed 09 18:00"
        );
        assert_eq!(
            hm(p.wake_at(&at(2026, 12, 9, 14, 59)).unwrap()),
            "Wed 09 18:00"
        );
        // From 15:00: three hours.
        assert_eq!(
            hm(p.wake_at(&at(2026, 12, 9, 15, 0)).unwrap()),
            "Wed 09 18:00"
        );
        assert_eq!(
            hm(p.wake_at(&at(2026, 12, 9, 16, 20)).unwrap()),
            "Wed 09 19:20"
        );
        // Late evening: past midnight.
        assert_eq!(
            hm(p.wake_at(&at(2026, 12, 9, 22, 45)).unwrap()),
            "Thu 10 01:45"
        );
    }

    #[test]
    fn tomorrow_morning() {
        let p = Preset::Tomorrow;
        assert_eq!(
            hm(p.wake_at(&at(2026, 12, 9, 10, 0)).unwrap()),
            "Thu 10 09:00"
        );
        assert_eq!(
            hm(p.wake_at(&at(2026, 12, 9, 23, 59)).unwrap()),
            "Thu 10 09:00"
        );
        // Past midnight, before 05:00: this morning.
        assert_eq!(
            hm(p.wake_at(&at(2026, 12, 10, 1, 30)).unwrap()),
            "Thu 10 09:00"
        );
        assert_eq!(
            hm(p.wake_at(&at(2026, 12, 10, 5, 0)).unwrap()),
            "Fri 11 09:00"
        );
        // Month and year ends.
        assert_eq!(
            local_of(p.wake_at(&at(2026, 12, 31, 20, 0)).unwrap()).to_string(),
            "2027-01-01 09:00:00"
        );
    }

    #[test]
    fn next_week_is_the_coming_monday() {
        let p = Preset::NextWeek;
        for (d, want) in [
            (7, "Mon 14"),  // Monday: a week ahead
            (9, "Mon 14"),  // Wednesday
            (12, "Mon 14"), // Saturday
            (13, "Mon 14"), // Sunday: tomorrow
            (14, "Mon 21"), // Monday again
        ] {
            let w = local_of(p.wake_at(&at(2026, 12, d, 22, 0)).unwrap());
            assert_eq!(w.weekday(), Weekday::Mon);
            assert_eq!(w.format("%a %d %H:%M").to_string(), format!("{want} 09:00"));
        }
    }

    #[test]
    fn until_it_changes_has_no_time() {
        assert_eq!(Preset::UntilChange.wake_at(&at(2026, 12, 9, 10, 0)), None);
        assert_eq!(Preset::of_key('5'), Some(Preset::UntilChange));
        assert_eq!(Preset::of_key('1'), Some(Preset::Hour));
        assert_eq!(Preset::of_key('6'), None);
    }

    /// A test zone with daylight saving like central Europe in 2026:
    /// +01:00, and +02:00 from 29 Mar 01:00 UTC to 25 Oct 01:00 UTC.
    #[derive(Debug, Clone, Copy)]
    struct Dst;

    impl Dst {
        fn off(utc: &NaiveDateTime) -> FixedOffset {
            let start = NaiveDate::from_ymd_opt(2026, 3, 29)
                .unwrap()
                .and_hms_opt(1, 0, 0)
                .unwrap();
            let end = NaiveDate::from_ymd_opt(2026, 10, 25)
                .unwrap()
                .and_hms_opt(1, 0, 0)
                .unwrap();
            let h = if *utc >= start && *utc < end { 2 } else { 1 };
            FixedOffset::east_opt(h * 3600).unwrap()
        }
    }

    impl TimeZone for Dst {
        type Offset = FixedOffset;
        fn from_offset(_: &FixedOffset) -> Self {
            Dst
        }
        fn offset_from_local_date(&self, _: &NaiveDate) -> MappedLocalTime<FixedOffset> {
            MappedLocalTime::None
        }
        fn offset_from_local_datetime(&self, l: &NaiveDateTime) -> MappedLocalTime<FixedOffset> {
            let ok: Vec<FixedOffset> = [1, 2]
                .into_iter()
                .map(|h| FixedOffset::east_opt(h * 3600).unwrap())
                .filter(|o| Self::off(&(*l - Duration::seconds(o.local_minus_utc().into()))) == *o)
                .collect();
            match ok.as_slice() {
                [a] => MappedLocalTime::Single(*a),
                // Earlier instant first: the larger offset.
                [a, b] => MappedLocalTime::Ambiguous(*b, *a),
                _ => MappedLocalTime::None,
            }
        }
        fn offset_from_utc_date(&self, _: &NaiveDate) -> FixedOffset {
            FixedOffset::east_opt(3600).unwrap()
        }
        fn offset_from_utc_datetime(&self, u: &NaiveDateTime) -> FixedOffset {
            Self::off(u)
        }
    }

    #[test]
    fn dst_changes_keep_the_wall_clock() {
        // Saturday evening before clocks go forward: tomorrow 09:00 is
        // 09:00 summer time (07:00 UTC), 12 h of wall clock but 11 real hours.
        let now = Dst.with_ymd_and_hms(2026, 3, 28, 21, 0, 0).unwrap();
        let w = Preset::Tomorrow.wake_at(&now).unwrap();
        assert_eq!(w.to_string(), "2026-03-29 07:00:00 UTC");
        assert_eq!(w.with_timezone(&Dst).hour(), 9);
        // Next week from the Saturday before clocks go back.
        let now = Dst.with_ymd_and_hms(2026, 10, 24, 21, 0, 0).unwrap();
        let w = Preset::NextWeek.wake_at(&now).unwrap();
        assert_eq!(w.to_string(), "2026-10-26 08:00:00 UTC");
        // A wall time that does not exist (02:30 on the spring day) moves
        // on by the gap; an ambiguous one (02:30 in autumn) is the earlier.
        let gap = at_local(&Dst, NaiveDate::from_ymd_opt(2026, 3, 29).unwrap(), 2);
        assert_eq!(gap.with_timezone(&Dst).hour(), 3);
        let twice = at_local(&Dst, NaiveDate::from_ymd_opt(2026, 10, 25).unwrap(), 2);
        assert_eq!(twice.to_string(), "2026-10-25 00:00:00 UTC");
    }

    #[test]
    fn wakes_labels() {
        let now = at(2026, 12, 9, 10, 0); // Wednesday
        let l = |p: Preset| wakes_label(p.wake_at(&now), &now);
        assert_eq!(l(Preset::Hour), "today 11:00");
        assert_eq!(l(Preset::Tomorrow), "tomorrow 09:00");
        assert_eq!(l(Preset::NextWeek), "Mon 09:00");
        assert_eq!(l(Preset::UntilChange), "on next update");
        let far = at(2026, 12, 20, 9, 0).with_timezone(&Utc);
        assert_eq!(wakes_label(Some(far), &now), "Sun 20 Dec 09:00");
    }

    fn matter(id: &str) -> Matter {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "title": "Example matter",
            "status": "Moving along",
            "state": "active",
            "priority": 1,
            "updated_at": "2026-12-09T08:00:00Z",
            "rarity": "rare",
        }))
        .unwrap()
    }

    #[test]
    fn wakes_on_time_and_not_before() {
        let m = matter("m1");
        let now = at(2026, 12, 9, 10, 0);
        let s = Snooze::new(&m, Preset::Hour, &now);
        let t = now.with_timezone(&Utc);
        assert_eq!(verdict(&s, Some(&m), t), Verdict::Keep);
        assert_eq!(
            verdict(&s, Some(&m), t + Duration::minutes(59)),
            Verdict::Keep
        );
        assert_eq!(
            verdict(&s, Some(&m), t + Duration::hours(1)),
            Verdict::Wake(Why::Time)
        );
    }

    #[test]
    fn until_it_changes_wakes_on_a_newer_push() {
        let m = matter("m1");
        let now = at(2026, 12, 9, 10, 0);
        let s = Snooze::new(&m, Preset::UntilChange, &now);
        let t = now.with_timezone(&Utc) + Duration::days(30);
        // Same content, much later: still asleep.
        assert_eq!(verdict(&s, Some(&m), t), Verdict::Keep);
        let mut newer = m.clone();
        newer.updated_at += Duration::minutes(1);
        assert_eq!(verdict(&s, Some(&newer), t), Verdict::Wake(Why::Changed));
        let mut waiting = m.clone();
        waiting.state = MatterState::Waiting;
        assert_eq!(verdict(&s, Some(&waiting), t), Verdict::Wake(Why::Changed));
        let mut epic = m.clone();
        epic.rarity = Rarity::Epic;
        assert_eq!(verdict(&s, Some(&epic), t), Verdict::Wake(Why::Changed));
        // A timed snooze ignores ordinary changes.
        let timed = Snooze::new(&m, Preset::NextWeek, &now);
        assert_eq!(verdict(&timed, Some(&newer), now.into()), Verdict::Keep);
    }

    #[test]
    fn escalation_wakes_early() {
        let m = matter("m1");
        let now = at(2026, 12, 9, 10, 0);
        let s = Snooze::new(&m, Preset::NextWeek, &now);
        let t = now.with_timezone(&Utc);
        let mut blocked = m.clone();
        blocked.state = MatterState::Blocked;
        assert_eq!(
            verdict(&s, Some(&blocked), t),
            Verdict::Wake(Why::Escalated)
        );
        let mut legendary = m.clone();
        legendary.rarity = Rarity::Legendary;
        assert_eq!(
            verdict(&s, Some(&legendary), t),
            Verdict::Wake(Why::Escalated)
        );
        // Snoozed while already blocked: staying blocked is no escalation.
        let s2 = Snooze::new(&blocked, Preset::NextWeek, &now);
        assert_eq!(verdict(&s2, Some(&blocked), t), Verdict::Keep);
    }

    #[test]
    fn gone_or_done_matters_are_dropped() {
        let m = matter("m1");
        let now = at(2026, 12, 9, 10, 0);
        let s = Snooze::new(&m, Preset::NextWeek, &now);
        assert_eq!(verdict(&s, None, now.into()), Verdict::Drop);
        let mut done = m.clone();
        done.state = MatterState::Done;
        assert_eq!(verdict(&s, Some(&done), now.into()), Verdict::Drop);
    }

    #[test]
    fn sweep_wakes_drops_and_keeps() {
        let now = at(2026, 12, 9, 10, 0);
        let (a, b, c) = (matter("a"), matter("b"), matter("c"));
        let mut all = Snoozes::new();
        all.insert("a".into(), Snooze::new(&a, Preset::Hour, &now));
        all.insert("b".into(), Snooze::new(&b, Preset::NextWeek, &now));
        all.insert("c".into(), Snooze::new(&c, Preset::NextWeek, &now));
        all.insert("gone".into(), Snooze::new(&c, Preset::NextWeek, &now));
        let t = now.with_timezone(&Utc) + Duration::hours(2);
        let out = sweep(&mut all, &[a, b, c], t);
        assert_eq!(out.woken, vec![("a".to_owned(), Why::Time)]);
        assert_eq!(out.dropped, 1);
        assert!(out.changed());
        assert_eq!(all.keys().collect::<Vec<_>>(), ["b", "c"]);
        assert!(!sweep(&mut all, &[matter("b"), matter("c")], t).changed());
    }

    fn temp_store(tag: &str) -> (std::path::PathBuf, Store) {
        let d = std::env::temp_dir().join(format!("nod-snooze-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let s = Store::open(&d.join("cache.db")).unwrap();
        (d, s)
    }

    #[test]
    fn persistence_round_trip() {
        let (d, store) = temp_store("roundtrip");
        assert!(load_in(&store).unwrap().is_empty());
        let now = at(2026, 12, 9, 10, 0);
        let mut all = Snoozes::new();
        all.insert(
            "a".into(),
            Snooze::new(&matter("a"), Preset::Tomorrow, &now),
        );
        all.insert(
            "b".into(),
            Snooze::new(&matter("b"), Preset::UntilChange, &now),
        );
        save_in(&store, &all).unwrap();
        // A new connection (a restart) reads the same.
        let again = Store::open(&d.join("cache.db")).unwrap();
        assert_eq!(load_in(&again).unwrap(), all);
        // Garbage in the row reads as none, never an error.
        again.set_kv(KEY, "{not json").unwrap();
        assert!(load_in(&again).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(d);
    }

    /// The agent's pushes rewrite the matters, merge or replace (through
    /// the real ingest path); the snoozes sit in their own row and stay.
    #[test]
    fn survives_agent_pushes() {
        use serde_json::json;
        let (d, mut store) = temp_store("push");
        let sample = daily_agentlink::ingest::sample_matters()["items"][0].clone();
        let item = |id: &str, status: &str| {
            let mut m = sample.clone();
            m["id"] = json!(id);
            m["status"] = json!(status);
            m["state"] = json!("active");
            m
        };
        let push = |store: &mut Store, mode: &str, items: Vec<serde_json::Value>| {
            let b = daily_agentlink::ingest::parse_matters(
                &json!({"schema": "v1", "mode": mode, "items": items}),
            )
            .unwrap();
            crate::ingest::apply_matters(store, b, Utc::now()).unwrap();
        };
        push(
            &mut store,
            "replace",
            vec![item("a", "First"), item("b", "First")],
        );
        let now = Utc::now().with_timezone(&cet());
        let a = store.get_many::<Matter>(&["a"]).unwrap().pop().unwrap();
        let mut all = Snoozes::new();
        all.insert("a".into(), Snooze::new(&a, Preset::Tomorrow, &now));
        save_in(&store, &all).unwrap();
        // Merge, then replace: an update to "a" (a timed snooze stays asleep).
        push(&mut store, "merge", vec![item("a", "Moved on")]);
        push(
            &mut store,
            "replace",
            vec![item("a", "Moved again"), item("b", "Second")],
        );
        let mut got = load_in(&store).unwrap();
        assert_eq!(got, all);
        let ms = store.get_many::<Matter>(&["a", "b"]).unwrap();
        assert_eq!(ms[0].status, "Moved again");
        assert!(!sweep(&mut got, &ms, Utc::now()).changed());
        // A replace without "a": the next sweep forgets it.
        push(&mut store, "replace", vec![item("b", "Third")]);
        assert_eq!(load_in(&store).unwrap(), all);
        let ms = store.get_many::<Matter>(&["a", "b"]).unwrap();
        assert_eq!(sweep(&mut got, &ms, Utc::now()).dropped, 1);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn published_ids() {
        let now = at(2026, 12, 9, 10, 0);
        let mut all = Snoozes::new();
        all.insert("x".into(), Snooze::new(&matter("x"), Preset::Hour, &now));
        publish(&all);
        assert!(snoozed().contains("x"));
        publish(&Snoozes::new());
        assert!(!snoozed().contains("x"));
    }
}
