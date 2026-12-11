//! The card face and its Options menu (v0.10.6, owner: v0106).
//!
//! Ongoing / Quest Log cards are a complement to the user's agent, not a
//! dashboard: marker, title, rarity, ONE status line and at most two
//! buttons, the agent's action ([`primary`]) and "Options". Options opens a
//! small menu of text rows: the agent's alternative actions first (the same
//! one-tap actions as the matter chat, [`super::quick::for_matter`]), then
//! the rare housekeeping: Open (the matter's chat), Details, Snooze and
//! Complete. Steps, sources and proposals stay in the matter page / drawer.

use super::widgets::{faint, fit, keys, text};
use super::{App, FixSubject, Message, Modal, Offer, RunPhase};
use crate::theme::{self, color, layout, overlay, radius, size, space};
use daily_core::matters::{Matter, MatterState};
use iced::widget::{Column, Space, button, column, container, row};
use iced::{Alignment, Element, Length, Task};

/// The button label for the menu (both looks).
pub const OPTIONS: &str = "Options";

/// One row of the Options menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    /// The matter's alternative action `.0` ([`super::quick::for_matter`]).
    Alt(u8),
    /// The matter's chat / Act drawer.
    Open,
    /// The matter page (cards only).
    Details,
    Snooze,
    Complete,
}

#[derive(Debug, Clone)]
pub enum Msg {
    /// Open the menu for matter `.0`; `.1`: from a card (adds Details).
    Menu(u32, bool),
    /// A row of the open menu.
    Pick(Item),
}

/// A menu row as shown: its label, what it does, whether it can run now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub label: String,
    pub item: Item,
    pub enabled: bool,
}

/// The rows of matter `m`'s Options menu. Alternatives wait while a run is
/// in flight (single flight, like the chat's one-tap actions).
pub fn entries(app: &App, m: &Matter, card: bool) -> Vec<Entry> {
    let busy = app.matter_busy(&m.id);
    let mut out: Vec<Entry> = super::quick::for_matter(m)
        .into_iter()
        .enumerate()
        .map(|(i, a)| Entry {
            label: a.label,
            item: Item::Alt(i as u8),
            enabled: !busy,
        })
        .collect();
    let mut push = |label: &str, item| {
        out.push(Entry {
            label: label.to_owned(),
            item,
            enabled: true,
        });
    };
    push("Open", Item::Open);
    if card {
        push("Details", Item::Details);
    }
    if m.state != MatterState::Done {
        push(
            if app.is_snoozed(&m.id) {
                "Change snooze"
            } else {
                "Snooze"
            },
            Item::Snooze,
        );
        push(super::names::resolve(true), Item::Complete);
    }
    out
}

/// The card's (and matter page's) one primary button: its label and what a
/// click does. While a run is in flight "Working…" opens it; a waiting
/// reply or proposal is "Review"; else the agent's own offer, or the stock
/// "Do it for me" when the agent gave none (v0.10.5 single-flight rules
/// apply: `Message::DoIt` never starts a second run).
pub fn primary(app: &App, mi: u32, m: &Matter) -> (String, Message) {
    match app.offer(&m.id, false) {
        Offer::Working(rid) => (super::names::WORKING.to_owned(), Message::OpenRun(rid)),
        Offer::Review(_) => (super::names::REVIEW.to_owned(), Message::DoIt(mi, None)),
        Offer::Send => (
            match &m.do_it {
                Some(d) => super::names::do_it(&d.label),
                None => super::names::DO_IT.to_owned(),
            },
            Message::DoIt(mi, None),
        ),
    }
}

/// The card's single status line, most relevant first: the agent working,
/// a question for the user, a waiting proposal, a failed run, a blocker,
/// then the agent's own summary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Working,
    NeedsYou(Option<String>),
    Proposal,
    Failed(Option<String>),
    Blocked(String),
    /// "Waiting on <who> · 3d" (v0.10.10; only with a known `waiting_since`).
    Waiting {
        who: String,
        days: i64,
        stalled: bool,
    },
    Summary(String),
}

pub fn status(app: &App, m: &Matter) -> Option<Status> {
    let run = app.matter_run(&m.id);
    if m.state != MatterState::Done {
        match run.as_ref().map(|r| r.phase) {
            Some(RunPhase::Working) => return Some(Status::Working),
            Some(RunPhase::NeedsYou) => {
                // About the proposal when there is one (the same text as Review).
                return Some(Status::NeedsYou(run.and_then(|r| r.proposal.or(r.detail))));
            }
            _ => {}
        }
        if matches!(app.offer(&m.id, false), Offer::Review(_)) {
            return Some(Status::Proposal);
        }
        if let Some(r) = run.filter(|r| r.phase == RunPhase::Failed) {
            return Some(Status::Failed(r.detail));
        }
        if let Some(b) = m
            .blocking
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(Status::Blocked(b.to_owned()));
        }
        if let Some(w) = app.waiting(m) {
            return Some(Status::Waiting {
                who: w.who.to_owned(),
                days: w.days,
                stalled: w.stalled,
            });
        }
    }
    let s = m.status.trim();
    (!s.is_empty()).then(|| Status::Summary(s.to_owned()))
}

/// What a card shows, as data (tests assert on it; the view draws the same).
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Face {
    pub title: String,
    pub status: Option<Status>,
    /// Button labels, in order: the primary, then Options. Empty when done.
    pub buttons: Vec<String>,
}

#[cfg(test)]
pub fn face(app: &App, mi: u32) -> Option<Face> {
    let m = app.snap.matters.get(mi as usize)?;
    let buttons = if m.state == MatterState::Done {
        Vec::new()
    } else {
        vec![primary(app, mi, m).0, OPTIONS.to_owned()]
    };
    Some(Face {
        title: m.title.clone(),
        status: status(app, m),
        buttons,
    })
}

impl App {
    pub(super) fn on_options(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Menu(mi, card) => {
                if let Some(m) = self.snap.matters.get(mi as usize) {
                    let id = m.id.clone();
                    self.close_modal();
                    self.modal = Some(Modal::Options { id, card });
                }
                Task::none()
            }
            Msg::Pick(item) => {
                let Some(Modal::Options { id, .. }) = &self.modal else {
                    return Task::none();
                };
                let Some(mi) = self.snap.matters.iter().position(|m| m.id == *id) else {
                    return Task::none();
                };
                let mi = mi as u32;
                self.modal = None;
                match item {
                    Item::Alt(i) => {
                        let id = self.snap.matters[mi as usize].id.clone();
                        if self.matter_busy(&id) {
                            return Task::none();
                        }
                        // The matter's chat opens with the action as its turn.
                        let t = self.update(Message::ActFor(FixSubject::Matter(mi)));
                        self.quick_send(i);
                        t
                    }
                    Item::Open => self.update(Message::ActFor(FixSubject::Matter(mi))),
                    Item::Details => self.update(Message::OpenMatter(mi)),
                    Item::Snooze => self.on_snooze(super::snooze::Msg::Menu(mi)),
                    Item::Complete => self.update(Message::Resolve(mi)),
                }
            }
        }
    }
}

/// The Options button. Classic: a calm ghost button; Quest: the window's
/// secondary (iron) plate.
pub fn button_for<'a>(mi: u32, card: bool) -> Element<'a, Message> {
    let msg = Message::Options(Msg::Menu(mi, card));
    if theme::quest() {
        return super::quest_window::action_secondary(OPTIONS, Some(msg));
    }
    button(
        text(OPTIONS)
            .size(size::SMALL)
            .wrapping(iced::widget::text::Wrapping::None),
    )
    .padding([space::SM, space::MD])
    .style(theme::button_ghost)
    .on_press(msg)
    .into()
}

/// The primary button (Classic; Quest uses its window plates).
pub fn primary_button<'a>(app: &App, mi: u32, m: &Matter) -> Element<'a, Message> {
    let (label, msg) = primary(app, mi, m);
    if theme::quest() {
        return if super::names::is_accept(&label) {
            super::quest_window::action_tip(label, Some(msg), super::names::ACCEPT_TIP)
        } else {
            super::quest_window::action(label, Some(msg))
        };
    }
    button(
        text(label)
            .size(size::SMALL)
            .font(theme::SANS_SEMIBOLD)
            .wrapping(iced::widget::text::Wrapping::None),
    )
    .padding([space::SM, space::LG])
    .style(theme::button_cta)
    .on_press(msg)
    .into()
}

/// The Options menu for matter `id`.
pub fn menu<'a>(app: &'a App, id: &str, card: bool) -> Element<'a, Message> {
    let Some(m) = app.snap.matters.iter().find(|m| m.id == id) else {
        return Space::new().into();
    };
    let mut rows = Column::new().spacing(space::XXS);
    let all = entries(app, m, card);
    let alts = all
        .iter()
        .filter(|e| matches!(e.item, Item::Alt(_)))
        .count();
    for (i, e) in all.into_iter().enumerate() {
        if i == alts && alts > 0 {
            rows = rows.push(Space::new().height(Length::Fixed(space::SM)));
        }
        let tone = if matches!(e.item, Item::Alt(_)) {
            color::TEXT
        } else {
            color::TEXT_MUTED
        };
        rows = rows.push(
            button(text(e.label).size(size::BODY).color(tone))
                .width(Length::Fill)
                .padding([space::SM, space::MD])
                .style(theme::row_item(false))
                .on_press_maybe(e.enabled.then_some(Message::Options(Msg::Pick(e.item)))),
        );
    }
    let mut body = column![].spacing(space::MD);
    if !theme::quest() {
        body = body.push(
            row![
                text(OPTIONS).size(size::BODY).font(theme::SANS_BOLD),
                Space::new().width(Length::Fill),
                keys("esc"),
            ]
            .align_y(Alignment::Center),
        );
    }
    body = body.push(fit(
        &m.title,
        size::SMALL.get(),
        theme::SANS_SEMIBOLD.get(),
        color::TEXT_MUTED.get(),
    ));
    body = body.push(rows);
    if app.matter_busy(&m.id) {
        body = body.push(faint("Your agent is working on this.").size(size::SMALL));
    }
    if theme::quest() {
        let win = super::quest_window::window(
            super::quest_window::banner(OPTIONS, Some(Message::CloseModal)),
            body,
            None,
            false,
        );
        return container(win).width(Length::Fixed(layout::HELP_W)).into();
    }
    container(
        container(body)
            .padding(space::XL)
            .width(Length::Fill)
            .style(theme::glass(radius::LG)),
    )
    .padding(overlay::EDGE_W)
    .width(Length::Fixed(layout::HELP_W))
    .style(theme::gradient_edge(radius::LG, true))
    .into()
}

#[cfg(test)]
mod tests {
    use super::super::{Handles, Page, snap, snap_ui3, view};
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::{Duration, Instant};

    /// An Ongoing page with one busy matter: steps, tags, a blocker, a
    /// phase with progress, a due date and the agent's own alternatives.
    fn busy_card() -> App {
        let (sync, _) = channel();
        let (update, _) = channel();
        let mut a = App::new(
            daily_core::fixtures::snapshot(),
            None,
            Handles { sync, update },
        );
        let mut m = snap_ui3::matter();
        m.id = "m-0".into();
        m.title = "Matter zero".into();
        m.tags = vec!["energy".into(), "grid".into(), "harbor".into()];
        m.due = Some(chrono::Utc::now() + chrono::Duration::days(1));
        m.next_steps
            .extend((3..8).map(|i| daily_core::matters::NextStep {
                id: format!("s{i}"),
                text: format!("Step number {i}"),
                done: i % 2 == 0,
                do_it: true,
            }));
        m.suggested_actions = vec![
            daily_core::matters::SuggestedAction {
                label: "Call the installer".into(),
                prompt: "Ask for Thursday.".into(),
            },
            daily_core::matters::SuggestedAction {
                label: "Ask the operator".into(),
                prompt: "Ask for the date.".into(),
            },
        ];
        a.snap.matters = vec![m];
        a.rebuild();
        a.note_cards(Instant::now() - Duration::from_secs(10));
        a.page = Page::Ongoing;
        a
    }

    fn on_screen(a: &App, label: &str) -> bool {
        let mut sim = iced_test::Simulator::with_size(snap::settings(), snap::SIZE, view(a));
        sim.find(label).is_ok()
    }

    /// (a) The card face: marker/title, rarity, one status line and at most
    /// two buttons. No steps, checkboxes, chips, timestamps or Complete /
    /// Details / Snooze / Act buttons on it.
    #[test]
    fn a_busy_matter_card_is_title_status_and_two_buttons() {
        use crate::theme::{Kind, set_kind};
        let a = busy_card();
        let f = face(&a, 0).expect("face");
        assert_eq!(
            f.buttons,
            vec!["Do it for me".to_owned(), OPTIONS.to_owned()]
        );
        assert_eq!(
            f.status,
            Some(Status::Summary(
                "Waiting on the grid operator to confirm the meter swap date".into()
            ))
        );
        for k in [Kind::Classic, Kind::Quest] {
            set_kind(k);
            assert!(on_screen(&a, "Matter zero"));
            assert!(on_screen(&a, OPTIONS));
            for gone in [
                "Step number 3",
                "Confirm the installer can be on site Thursday",
                "more steps",
                "#energy",
                "updated just now",
                "Due tomorrow",
                "WAITING",
                "Waiting on",
                "Grid connection",
                "Complete",
                "Mark resolved",
                "Resolve",
                "Details →",
                "Details",
                "Snooze",
                "Act",
            ] {
                assert!(!on_screen(&a, gone), "{gone:?} on the {k:?} card");
            }
        }
        set_kind(Kind::Classic);
        // A matter with no offer still has exactly the two.
        let mut b = busy_card();
        b.snap.matters[0].do_it = None;
        b.rebuild();
        assert_eq!(
            face(&b, 0).expect("face").buttons,
            vec!["Do it for me".to_owned(), OPTIONS.to_owned()]
        );
        // A done matter: no buttons at all.
        b.snap.matters[0].state = MatterState::Done;
        assert!(face(&b, 0).expect("face").buttons.is_empty());
    }

    /// The single status line picks the most relevant thing.
    #[test]
    fn the_status_line_prefers_what_needs_the_user() {
        let mut a = busy_card();
        a.snap.matters[0].blocking = Some("Missing the signed form".into());
        assert_eq!(
            face(&a, 0).expect("face").status,
            Some(Status::Blocked("Missing the signed form".into()))
        );
        // A run in flight beats it: "Working…" is the one button that opens it.
        let _ = a.update(Message::DoIt(0, None));
        a.close_modal();
        let f = face(&a, 0).expect("face");
        assert_eq!(f.status, Some(Status::Working));
        assert_eq!(f.buttons[0], super::super::names::WORKING);
        assert_eq!(f.buttons.len(), 2);
    }

    /// (b) Options: the agent's alternatives, then Open, Details, Snooze,
    /// Complete; text rows that work.
    #[test]
    fn options_menu_holds_alternatives_and_housekeeping() {
        let mut a = busy_card();
        let m = a.snap.matters[0].clone();
        let labels: Vec<String> = entries(&a, &m, true).into_iter().map(|e| e.label).collect();
        assert_eq!(
            labels,
            [
                "Call the installer",
                "Ask the operator",
                "Open",
                "Details",
                "Snooze",
                "Mark resolved"
            ]
        );
        // The matter page has no Details row (it is the details).
        assert!(
            !entries(&a, &m, false)
                .iter()
                .any(|e| e.item == Item::Details)
        );
        // Opening it and picking Snooze leads to the snooze menu.
        let _ = a.update(Message::Options(Msg::Menu(0, true)));
        assert!(matches!(&a.modal, Some(Modal::Options { id, card: true }) if id == "m-0"));
        assert!(on_screen(&a, "Call the installer"));
        let _ = a.update(Message::Options(Msg::Pick(Item::Snooze)));
        assert!(matches!(&a.modal, Some(Modal::Snooze(id)) if id == "m-0"));
        a.close_modal();
        // Details opens the matter page, no agent request.
        let _ = a.update(Message::Options(Msg::Menu(0, true)));
        let _ = a.update(Message::Options(Msg::Pick(Item::Details)));
        assert_eq!(a.open_matter(), Some(0));
        assert!(a.fixes.list.is_empty());
        let _ = a.update(Message::CloseMatter);
        // An alternative is one Act turn on the matter, in its chat.
        let _ = a.update(Message::Options(Msg::Menu(0, true)));
        let _ = a.update(Message::Options(Msg::Pick(Item::Alt(1))));
        assert_eq!(a.fixes.list.len(), 1);
        assert!(a.matter_busy("m-0"));
        assert!(matches!(a.modal, Some(Modal::Ai(_))));
        // While it runs the alternatives wait (single flight).
        let m = a.snap.matters[0].clone();
        assert!(
            entries(&a, &m, true)
                .iter()
                .filter(|e| matches!(e.item, Item::Alt(_)))
                .all(|e| !e.enabled)
        );
        a.close_modal();
        let _ = a.update(Message::Options(Msg::Menu(0, true)));
        let _ = a.update(Message::Options(Msg::Pick(Item::Alt(0))));
        assert_eq!(a.fixes.list.len(), 1, "no second run");
        // Complete resolves the matter.
        let _ = a.update(Message::Options(Msg::Menu(0, true)));
        let _ = a.update(Message::Options(Msg::Pick(Item::Complete)));
        assert_eq!(a.snap.matters[0].state, MatterState::Done);
    }
}
