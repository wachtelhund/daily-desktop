//! Waiting since (v0.10.10): how long a matter has waited on someone, and a
//! quiet "Nudge" once it stalls.
//!
//! The clock itself is `Matter::waiting_since` (kept by the store across
//! pushes, see `daily_core::matters::carry_waiting_since`). Here: the card's
//! compact "Waiting on X · 3d", the matter page's "since Tue 8 Dec (3 days)",
//! the stalled threshold (Settings > Behavior, kept in
//! `<NOD_HOME or ~/.nod>/waiting.json`, local only) and the Nudge, sent as an
//! ordinary Act request on the matter so connected agents need no change.
//!
//! Matters without a known `waiting_since`, and every matter in the Classic
//! look (kept pixel-identical), show exactly what they showed before.

use super::widgets::{chars_for, ellipsize, mono, text};
use super::{App, FixSubject, Message, Offer};
use crate::theme::{self, color, size, space};
use chrono::{DateTime, Local, NaiveDate, Utc};
use daily_core::matters::{self, Matter};
use iced::widget::{Row, button, column, row};
use iced::{Alignment, Element};
use std::cell::RefCell;
use std::path::PathBuf;

/// Settings choices for "stalled after" (`None` = Off).
pub const CHOICES: [Option<u32>; 5] = [Some(2), Some(3), Some(5), Some(7), None];

/// The matter page's button.
pub const NUDGE: &str = "Nudge";

/// Every Nudge prompt starts with this (the activity row reads "Nudge: <matter>").
pub const PROMPT_PREFIX: &str = "Nudge:";

/// How long a matter has waited, as shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info<'a> {
    pub who: &'a str,
    pub since: DateTime<Utc>,
    /// Calendar days on this Mac (0 = today).
    pub days: i64,
    /// Past the threshold, and not snoozed.
    pub stalled: bool,
}

impl App {
    /// `m`'s waiting info, when it waits on someone since a known time.
    /// Quest only: Classic stays pixel-identical (the clock is kept in every
    /// look, so switching to Quest shows the real age at once).
    pub(crate) fn waiting<'a>(&self, m: &'a Matter) -> Option<Info<'a>> {
        if self.look != crate::theme::Kind::Quest {
            return None;
        }
        let who = m.waiting_party()?;
        let since = m.waiting_since?;
        let days = matters::waiting_days(since, self.now.with_timezone(&Utc), &Local);
        let stalled =
            matters::is_stalled(m, Some(days), self.stalled_after) && !self.is_snoozed(&m.id);
        Some(Info {
            who,
            since,
            days,
            stalled,
        })
    }

    /// "Nudge" on matter `mi`: one Act request asking the agent to draft a
    /// follow-up for approval. Only on a stalled matter with no run in
    /// flight and nothing waiting on the user (one run per click, v0.10.5).
    pub(super) fn nudge(&mut self, mi: u32) {
        let Some(m) = self.snap.matters.get(mi as usize) else {
            return;
        };
        let Some(w) = self.waiting(m).filter(|w| w.stalled) else {
            return;
        };
        if !matches!(self.offer(&m.id, false), Offer::Send) {
            return;
        }
        let Some((target, title)) = self.fix_target(FixSubject::Matter(mi)) else {
            return;
        };
        let date = w.since.with_timezone(&Local).date_naive();
        let prompt = prompt(&title, w.who, date, w.days);
        let out = self
            .fixes
            .send_act(target, title, prompt, std::time::Instant::now());
        let local = out.request_id().to_owned();
        let id = self.send(out);
        self.fixes.rekey(&local, &id);
        self.sync_tray_cards();
        if let Some(c) = self.chat.as_mut() {
            c.history = super::chat::history(&c.matter_id);
        }
    }

    /// Settings: a new threshold, kept on this Mac.
    pub(super) fn set_stalled_after(&mut self, days: Option<u32>) {
        self.stalled_after = days;
        if save(days).is_err() {
            self.notice = Some("Couldn't save the setting; it applies until you quit.");
        }
    }
}

/// The instruction a Nudge sends.
pub fn prompt(title: &str, who: &str, since: NaiveDate, days: i64) -> String {
    format!(
        "{PROMPT_PREFIX} draft a short, polite follow-up to {who} about \"{title}\". \
         We have been waiting on them since {} ({}). Propose the message for my approval; \
         do not send anything without my approval.",
        since.format("%a %-d %b"),
        age_phrase(days),
    )
}

fn age_phrase(days: i64) -> String {
    match days {
        d if d <= 0 => "since today".into(),
        1 => "1 day".into(),
        d => format!("{d} days"),
    }
}

/// The matter page's "since …": "since today", "since yesterday",
/// "since Tue 8 Dec (3 days)".
pub fn since_long(since: NaiveDate, days: i64) -> String {
    match days {
        d if d <= 0 => "since today".into(),
        1 => "since yesterday".into(),
        d => format!("since {} ({d} days)", since.format("%a %-d %b")),
    }
}

fn tone(stalled: bool) -> theme::Tok {
    if stalled {
        color::URGENT
    } else {
        color::ACCENT
    }
}

/// The party, then its age right after it (warm when stalled), on one line
/// that fills the width: only the party is cut ("…") when it does not fit.
fn who_then_age<'a>(
    who: &str,
    age: String,
    ink: iced::Color,
    stalled: bool,
) -> Element<'a, Message> {
    let who = who.to_owned();
    let sz = size::SMALL.get();
    let age_ink = if stalled {
        color::URGENT.get()
    } else {
        color::TEXT_FAINT.get()
    };
    iced::widget::container(
        iced::widget::responsive(move |area| {
            let room = chars_for(area.width, sz, false)
                .saturating_sub(age.chars().count() + 2)
                .max(1);
            row![
                text(ellipsize(&who, room).into_owned())
                    .size(sz)
                    .font(theme::SANS.get())
                    .color(ink)
                    .wrapping(iced::widget::text::Wrapping::None),
                mono(age.clone())
                    .size(sz)
                    .color(age_ink)
                    .wrapping(iced::widget::text::Wrapping::None),
            ]
            .spacing(space::SM)
            .align_y(Alignment::Center)
            .into()
        })
        .height(iced::Length::Fixed((sz * super::widgets::LINE).ceil())),
    )
    .width(iced::Length::Fill)
    .clip(true)
    .into()
}

/// The card's status line: "Waiting on X · 3d" (no buttons on cards).
pub fn card_line<'a>(app: &App, m: &'a Matter) -> Option<Element<'a, Message>> {
    let w = app.waiting(m)?;
    Some(
        row![
            text("Waiting on")
                .size(size::SMALL)
                .font(theme::SANS_SEMIBOLD)
                .color(tone(w.stalled)),
            who_then_age(
                w.who,
                format!("· {}", matters::waiting_age_short(w.days)),
                color::TEXT_MUTED.get(),
                w.stalled
            ),
        ]
        .spacing(space::SM)
        .align_y(Alignment::Center)
        .into(),
    )
}

/// The matter page's line: "Waiting on X · since Tue 8 Dec (3 days)", and a
/// quiet Nudge once stalled (locked while a run is in flight).
pub fn page_line<'a>(app: &App, mi: u32, m: &'a Matter) -> Option<Element<'a, Message>> {
    let w = app.waiting(m)?;
    let date = w.since.with_timezone(&Local).date_naive();
    let mut r = row![
        text("Waiting on")
            .size(size::SMALL)
            .font(theme::SANS_SEMIBOLD)
            .color(tone(w.stalled)),
        who_then_age(
            w.who,
            format!("· {}", since_long(date, w.days)),
            color::TEXT.get(),
            w.stalled
        ),
    ]
    .spacing(space::SM)
    .align_y(Alignment::Center);
    if w.stalled {
        let go = matches!(app.offer(&m.id, false), Offer::Send).then_some(Message::Nudge(mi));
        r = r.push(
            button(
                text(NUDGE)
                    .size(size::SMALL)
                    .font(theme::SANS_SEMIBOLD)
                    .color(color::TEXT_MUTED),
            )
            .padding([space::XS, space::SM])
            .style(theme::button_link)
            .on_press_maybe(go),
        );
    }
    Some(r.into())
}

fn choice_label(c: Option<u32>) -> String {
    match c {
        Some(d) => format!("{d} days"),
        None => "Off".into(),
    }
}

/// Settings > Behavior: when a waiting matter counts as stalled.
pub fn setting(app: &App) -> Element<'_, Message> {
    let mut chips = Row::new().spacing(space::SM);
    for c in CHOICES {
        chips = chips.push(
            button(text(choice_label(c)).size(size::SMALL))
                .padding([space::XS, space::MD])
                .style(theme::chip(app.stalled_after == c))
                .on_press(Message::StalledAfter(c)),
        );
    }
    super::behavior::section(
        "WAITING ON SOMEONE",
        "After this long, a waiting matter is marked and its page offers Nudge. Kept on this Mac.",
        column![chips].spacing(space::SM),
    )
}

// --- The setting, in `<NOD_HOME or ~/.nod>/waiting.json` --------------------

thread_local! {
    /// Tests point each test thread at its own file.
    static PATH: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

fn default_days() -> Option<u32> {
    Some(matters::STALLED_DEFAULT_DAYS)
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct Saved {
    /// `null` = Off.
    #[serde(default = "default_days")]
    stalled_after_days: Option<u32>,
}

fn path() -> PathBuf {
    if let Some(p) = PATH.with(|d| d.borrow().clone()) {
        return p;
    }
    if cfg!(test) {
        return std::env::temp_dir()
            .join(format!("nod-test-waiting-{}", std::process::id()))
            .join("waiting.json");
    }
    daily_agentlink::setup::setup_dir().join("waiting.json")
}

#[cfg(test)]
pub fn set_path_for_tests(p: Option<PathBuf>) {
    PATH.with(|x| *x.borrow_mut() = p);
}

/// The saved threshold; the default (3 days) when nothing readable is saved.
pub fn load() -> Option<u32> {
    std::fs::read(path())
        .ok()
        .and_then(|b| serde_json::from_slice::<Saved>(&b).ok())
        .map_or_else(default_days, |s| s.stalled_after_days.filter(|d| *d > 0))
}

/// Save the threshold (atomic: temp file, then rename).
pub fn save(days: Option<u32>) -> std::io::Result<()> {
    let target = path();
    let dir = target
        .parent()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    std::fs::create_dir_all(&dir)?;
    let tmp = dir.join(format!(".waiting.{}.tmp", std::process::id()));
    std::fs::write(
        &tmp,
        serde_json::to_vec_pretty(&Saved {
            stalled_after_days: days,
        })?,
    )?;
    std::fs::rename(&tmp, &target)
}

/// Snap screens (v0.10.10): the demo home with one stalled and one fresh
/// waiting matter, and the stalled one's page with Nudge (Quest; new names,
/// so the Classic baseline is untouched).
#[cfg(test)]
pub fn screens() -> Vec<(&'static str, &'static str, App)> {
    use super::demo;
    use super::snap::demo_app;
    let make = |page: bool| {
        let mut s = demo::snapshot();
        let now = demo::now().with_timezone(&Utc);
        let mut stalled = None;
        for (i, m) in s.matters.iter_mut().enumerate() {
            if m.waiting_party().is_some() {
                let days = if stalled.is_none() { 4 } else { 1 };
                stalled.get_or_insert(i);
                m.waiting_since = Some(now - chrono::Duration::days(days));
            }
        }
        let mut a = demo_app(s);
        a.look = crate::theme::Kind::Quest;
        a.stalled_after = Some(matters::STALLED_DEFAULT_DAYS);
        if page && let Some(i) = stalled {
            let _ = a.update(Message::OpenMatter(i as u32));
        }
        a
    };
    vec![
        (
            "waiting-since-home",
            "v0.10.10 (Quest): cards with \"Waiting on X · 4d\" (stalled, warm) and \"· 1d\"",
            make(false),
        ),
        (
            "waiting-since-page",
            "v0.10.10 (Quest): matter page \"Waiting on X · since … (4 days)\" and a quiet Nudge",
            make(true),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::options::{self, Status};
    use crate::ui::{Handles, fix, snap, snap_ui3};
    use chrono::TimeZone;
    use std::sync::mpsc::channel;

    /// Wed 9 Dec 2026 10:00 on this Mac.
    fn now() -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 12, 9, 10, 0, 0).unwrap()
    }

    fn days_ago(d: i64) -> DateTime<Utc> {
        (now() - chrono::Duration::days(d)).with_timezone(&Utc)
    }

    /// One matter waiting on "Grid operator" for `days`, threshold 3 days.
    fn app(days: i64) -> App {
        let (sync, _) = channel();
        let (update, _) = channel();
        let mut a = App::new(
            daily_core::fixtures::snapshot(),
            None,
            Handles { sync, update },
        );
        let mut m = snap_ui3::matter();
        m.id = "m-grid".into();
        m.title = "Harbor depot grid".into();
        m.waiting_since = Some(days_ago(days));
        a.snap.matters = vec![m];
        a.rebuild();
        a.page = crate::ui::Page::Ongoing;
        a.now = now();
        a.stalled_after = Some(3);
        a.look = crate::theme::Kind::Quest;
        crate::theme::set_kind(crate::theme::Kind::Quest);
        a
    }

    fn shows(a: &App, label: &str) -> bool {
        let mut sim =
            iced_test::Simulator::with_size(snap::settings(), snap::SIZE, crate::ui::view(a));
        sim.find(label).is_ok()
    }

    #[test]
    fn age_wording() {
        let d = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
        assert_eq!(since_long(d, 0), "since today");
        assert_eq!(since_long(d, 1), "since yesterday");
        assert_eq!(since_long(d, 3), "since Tue 8 Dec (3 days)");
        assert_eq!(matters::waiting_age_short(0), "today");
        assert_eq!(matters::waiting_age_short(3), "3d");
    }

    #[test]
    fn card_shows_the_age_and_stalls_past_the_threshold() {
        let a = app(1);
        let w = a.waiting(&a.snap.matters[0]).unwrap();
        assert_eq!((w.who, w.days, w.stalled), ("Grid operator", 1, false));
        assert_eq!(
            options::status(&a, &a.snap.matters[0]),
            Some(Status::Waiting {
                who: "Grid operator".into(),
                days: 1,
                stalled: false
            })
        );
        assert!(shows(&a, "· 1d"));
        let mut a = app(3);
        assert!(a.waiting(&a.snap.matters[0]).unwrap().stalled);
        // Off: never stalled.
        a.stalled_after = None;
        assert!(!a.waiting(&a.snap.matters[0]).unwrap().stalled);
        // No known since: the card reads as before (its status line).
        let mut a = app(5);
        a.snap.matters[0].waiting_since = None;
        assert!(a.waiting(&a.snap.matters[0]).is_none());
        assert!(matches!(
            options::status(&a, &a.snap.matters[0]),
            Some(Status::Summary(_))
        ));
    }

    #[test]
    fn classic_shows_nothing_new() {
        let mut a = app(5);
        a.look = crate::theme::Kind::Classic;
        crate::theme::set_kind(crate::theme::Kind::Classic);
        assert!(a.waiting(&a.snap.matters[0]).is_none());
        assert!(matches!(
            options::status(&a, &a.snap.matters[0]),
            Some(Status::Summary(_))
        ));
        let sent = a.agent_out.len();
        let _ = a.update(Message::Nudge(0));
        assert_eq!(a.agent_out.len(), sent);
    }

    #[test]
    fn snoozed_matters_are_not_stalled() {
        let mut a = app(6);
        a.snooze.fake_now = Some(now());
        let _ = a.update(Message::Snooze(crate::ui::snooze::Msg::Menu(0)));
        let _ = a.update(Message::Snooze(crate::ui::snooze::Msg::Pick(
            crate::snooze::Preset::Tomorrow,
        )));
        assert!(a.is_snoozed("m-grid"));
        assert!(!a.waiting(&a.snap.matters[0]).unwrap().stalled);
    }

    #[test]
    fn nudge_sends_one_act_and_the_card_works() {
        let mut a = app(4);
        // The card: no Nudge, still at most two buttons.
        assert!(!shows(&a, NUDGE));
        assert_eq!(options::face(&a, 0).unwrap().buttons.len(), 2);
        // The matter page offers it.
        let _ = a.update(Message::OpenMatter(0));
        assert!(shows(&a, NUDGE));
        let sent = a.agent_out.len();
        let _ = a.update(Message::Nudge(0));
        assert_eq!(a.agent_out.len(), sent + 1);
        let Some(fix::Outgoing::Act { target, prompt, .. }) = a.agent_out.last() else {
            panic!("not an act: {:?}", a.agent_out.last());
        };
        assert_eq!(target.id, "m-grid");
        assert!(prompt.starts_with(PROMPT_PREFIX), "{prompt}");
        for want in [
            "Grid operator",
            "Harbor depot grid",
            "Sat 5 Dec",
            "4 days",
            "approval",
        ] {
            assert!(prompt.contains(want), "{want} in {prompt}");
        }
        // Its activity row reads as a Nudge.
        assert!(
            a.tray
                .list
                .iter()
                .any(|e| e.title == "Nudge: Harbor depot grid"),
            "{:?}",
            a.tray.list.iter().map(|e| &e.title).collect::<Vec<_>>()
        );
        // Working, and a second click sends nothing.
        assert_eq!(
            options::status(&a, &a.snap.matters[0]),
            Some(Status::Working)
        );
        let _ = a.update(Message::Nudge(0));
        assert_eq!(a.agent_out.len(), sent + 1);
    }

    #[test]
    fn nudge_needs_a_stalled_matter() {
        let mut a = app(1);
        let sent = a.agent_out.len();
        let _ = a.update(Message::Nudge(0));
        assert_eq!(a.agent_out.len(), sent);
        let _ = a.update(Message::OpenMatter(0));
        assert!(!shows(&a, NUDGE));
        assert!(shows(&a, "· since yesterday"));
    }

    #[test]
    fn threshold_is_kept_and_off_is_remembered() {
        let d = std::env::temp_dir().join(format!(
            "nod-waiting-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&d);
        set_path_for_tests(Some(d.join("waiting.json")));
        assert_eq!(load(), Some(matters::STALLED_DEFAULT_DAYS));
        save(Some(7)).unwrap();
        assert_eq!(load(), Some(7));
        save(None).unwrap();
        assert_eq!(load(), None);
        let mut a = app(0);
        let _ = a.update(Message::StalledAfter(Some(5)));
        assert_eq!((a.stalled_after, load()), (Some(5), Some(5)));
        set_path_for_tests(None);
        let _ = std::fs::remove_dir_all(&d);
    }
}
