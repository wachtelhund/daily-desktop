//! Snooze / remind me later on Ongoing (v0.10.0, owner: daily-ui).
//!
//! A "Snooze" button on every open card and in the matter view, `z` on the
//! open matter and "Snooze …" in the palette open the snooze menu (presets
//! 1 to 5, see [`crate::snooze::Preset`]). A snoozed matter leaves the list
//! and sits in the collapsible "Snoozed · N" section (`⇧Z`) with when it
//! wakes, "Wake now" and "Change". It comes back by itself on the clock tick
//! (or early when the agent escalates it), with the new-card entrance and a
//! "Back from snooze" banner. Rules and persistence: `crate::snooze`.

use super::widgets::{faint, fit, keys, mono, muted, text};
use super::{App, Message, Modal};
use crate::snooze::{self as sz, Preset, Snooze, Snoozes, Why};
use crate::theme::{self, color, layout, overlay, radius, size, space};
use chrono::{DateTime, Local, Utc};
use daily_core::matters::{Matter, MatterState};
use iced::widget::{Column, Space, button, column, container, row};
use iced::{Alignment, Element, Length, Task};

/// The App's snooze state.
#[derive(Debug, Default)]
pub struct State {
    pub all: Snoozes,
    /// The "Snoozed · N" section is open.
    pub open: bool,
    /// The menu's keyboard selection (index into [`Preset::ALL`]).
    pub sel: usize,
    /// Tests and snaps: the wall clock (else `Local::now()`).
    pub fake_now: Option<DateTime<Local>>,
}

#[derive(Debug, Clone)]
pub enum Msg {
    /// Open the menu for matter `.0` (index into `snap.matters`).
    Menu(u32),
    /// A preset in the open menu.
    Pick(Preset),
    /// Wake a snoozed matter now (by id).
    Wake(String),
    /// Change a snooze: its menu (by id).
    Change(String),
    /// Show / hide the "Snoozed" section.
    ToggleList,
}

impl App {
    /// The wall clock for snoozes.
    pub(super) fn wall(&self) -> DateTime<Local> {
        self.snooze.fake_now.unwrap_or_else(Local::now)
    }

    pub(super) fn is_snoozed(&self, id: &str) -> bool {
        self.snooze.all.contains_key(id)
    }

    /// The matter `z` / `⇧Z` act on: the one open on Ongoing, else the one
    /// with the home list's keyboard focus (j / k).
    pub(super) fn focused_matter(&self) -> Option<u32> {
        if self.page != super::Page::Ongoing {
            return None;
        }
        if let Some(mi) = self.open_matter() {
            return Some(mi);
        }
        let id = self.find.focus.as_deref().filter(|_| self.home_list())?;
        self.snap
            .matters
            .iter()
            .position(|m| m.id == id)
            .map(|i| i as u32)
    }

    /// Open matter `id` on Ongoing (a "Back from snooze" banner click).
    pub(super) fn open_matter_id(&mut self, id: &str) -> Task<Message> {
        if let Some(mi) = self.snap.matters.iter().position(|m| m.id == id) {
            self.close_modal();
            return self.update(Message::OpenMatter(mi as u32));
        }
        Task::none()
    }

    pub(super) fn on_snooze(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Menu(mi) => {
                if let Some(m) = self.snap.matters.get(mi as usize)
                    && m.state != MatterState::Done
                {
                    let id = m.id.clone();
                    self.open_snooze_menu(id);
                }
            }
            Msg::Change(id) => self.open_snooze_menu(id),
            Msg::Pick(p) => {
                if let Some(Modal::Snooze(id)) = &self.modal {
                    let id = id.clone();
                    self.modal = None;
                    self.snooze_matter(&id, p);
                }
            }
            Msg::Wake(id) => {
                if matches!(&self.modal, Some(Modal::Snooze(x)) if *x == id) {
                    self.modal = None;
                }
                if self.snooze.all.remove(&id).is_some() {
                    self.snoozes_changed();
                    self.notice = Some("Back on your list");
                }
            }
            Msg::ToggleList => self.snooze.open = !self.snooze.open,
        }
        Task::none()
    }

    fn open_snooze_menu(&mut self, id: String) {
        self.close_modal();
        self.snooze.sel = 0;
        self.modal = Some(Modal::Snooze(id));
    }

    /// `⇧Z`: wake the focused (or open) matter when it is snoozed, else
    /// show the snoozed ones.
    pub(super) fn shift_z(&mut self) -> Task<Message> {
        if let Some(mi) = self.focused_matter() {
            let id = self.snap.matters[mi as usize].id.clone();
            if self.is_snoozed(&id) {
                return self.on_snooze(Msg::Wake(id));
            }
        }
        self.show_snoozed()
    }

    /// `z`: the menu for the open (or focused) matter.
    pub(super) fn snooze_key(&mut self) -> Task<Message> {
        match self.focused_matter() {
            Some(mi) => self.on_snooze(Msg::Menu(mi)),
            None => {
                self.notice = Some("Focus or open a matter to snooze it");
                Task::none()
            }
        }
    }

    /// `⇧Z`: Ongoing with the "Snoozed" section open.
    pub(super) fn show_snoozed(&mut self) -> Task<Message> {
        self.close_modal();
        self.page = super::Page::Ongoing;
        self.matter_open = None;
        self.evidence = None;
        self.snooze.open = true;
        Task::none()
    }

    /// Keys in the open menu: 1 to 5 pick, ↑ ↓ move, ↵ picks the selection.
    pub(super) fn snooze_menu_key(&mut self, a: super::keys::Action) -> Task<Message> {
        use super::keys::Action as A;
        let n = Preset::ALL.len();
        match a {
            A::Up => self.snooze.sel = (self.snooze.sel + n - 1) % n,
            A::Down => self.snooze.sel = (self.snooze.sel + 1) % n,
            A::Activate => return self.on_snooze(Msg::Pick(Preset::ALL[self.snooze.sel % n])),
            A::Digit(c) => {
                if let Some(p) = Preset::of_key(c) {
                    return self.on_snooze(Msg::Pick(p));
                }
            }
            _ => {}
        }
        Task::none()
    }

    fn snooze_matter(&mut self, id: &str, p: Preset) {
        let Some(m) = self.snap.matters.iter().find(|m| m.id == id) else {
            return;
        };
        if m.state == MatterState::Done {
            return;
        }
        let s = Snooze::new(m, p, &self.wall());
        let before = self.find_order();
        self.snooze.all.insert(id.to_owned(), s);
        // From the matter's own page: back to the list, where it now sits
        // under "Snoozed".
        if self.matter_open.as_deref() == Some(id) {
            let _ = self.update(Message::CloseMatter);
        }
        self.snoozes_changed();
        // The focus ring was on it: it moves on to the card that took its
        // place (or the last one).
        if self.find.focus.as_deref() == Some(id) {
            let order = self.find_order();
            let ids = |v: &[u32]| -> Vec<String> {
                v.iter()
                    .map(|&i| self.snap.matters[i as usize].id.clone())
                    .collect()
            };
            if !ids(&order).iter().any(|x| x == id) {
                let at = before
                    .iter()
                    .position(|&i| self.snap.matters[i as usize].id == id)
                    .unwrap_or(0);
                self.find.focus = ids(&order)
                    .get(at.min(order.len().saturating_sub(1)))
                    .cloned();
            }
        }
        self.notice = Some("Snoozed");
    }

    /// Wake what is due, drop what is gone or done (every update; cheap and
    /// a no-op without snoozes). Never with a failed load (no matters to
    /// check against).
    pub(super) fn sweep_snoozes(&mut self) {
        if self.snooze.all.is_empty() || self.load_error.is_some() {
            return;
        }
        let now = self.wall().with_timezone(&Utc);
        let out = sz::sweep(&mut self.snooze.all, &self.snap.matters, now);
        if !out.changed() {
            return;
        }
        if self.agent_live && !out.woken.is_empty() {
            let banners = out
                .woken
                .iter()
                .filter_map(|(id, why)| {
                    let m = self.snap.matters.iter().find(|m| &m.id == id)?;
                    Some((id.clone(), m.title.clone(), why_text(*why).to_owned()))
                })
                .collect();
            crate::notify::post_wakes(banners);
        }
        self.snoozes_changed();
    }

    /// After any change: the tray's counts, the badge thread, the store.
    fn snoozes_changed(&mut self) {
        self.tray.snoozed = self.snooze.all.keys().cloned().collect();
        // The filter's chips, counts and the Snoozed section follow.
        self.refresh_find();
        if self.agent_live {
            sz::save(&self.snooze.all);
        }
    }

    /// Snoozed matters (indices), soonest wake first ("until it changes" last).
    pub(super) fn snoozed_list(&self) -> Vec<u32> {
        let now = self.now.with_timezone(&Utc);
        let mut v: Vec<(u32, Option<DateTime<Utc>>)> = self
            .snap
            .matters
            .iter()
            .enumerate()
            .filter(|(_, m)| m.visible_at(now))
            .filter_map(|(i, m)| Some((i as u32, self.snooze.all.get(&m.id)?.until)))
            .collect();
        v.sort_by_key(|&(i, u)| (u.is_none(), u, i));
        v.into_iter().map(|(i, _)| i).collect()
    }

    /// The snoozed matters that match the search and chips (all of them
    /// when nothing is set), in [`App::snoozed_list`] order.
    pub(super) fn snoozed_matches(&self) -> Vec<u32> {
        let out = &self.find.out;
        self.snoozed_list()
            .into_iter()
            .filter(|&i| {
                let id = &self.snap.matters[i as usize].id;
                out.keeps(id) || out.aside(id)
            })
            .collect()
    }

    /// The Snoozed section is open: by the user, or while filtering finds
    /// snoozed matters.
    pub(super) fn snoozed_open(&self) -> bool {
        self.snooze.open || self.find.out.active
    }

    /// The Snoozed rows listed now (for j / k): none while it is closed.
    pub(super) fn snoozed_rows(&self) -> Vec<u32> {
        if self.snoozed_open() {
            self.snoozed_matches()
        } else {
            Vec::new()
        }
    }

    fn wakes(&self, id: &str) -> Option<String> {
        let s = self.snooze.all.get(id)?;
        Some(sz::wakes_label(s.until, &self.wall()))
    }
}

/// The banner's body line.
pub fn why_text(w: Why) -> &'static str {
    match w {
        Why::Time => "Your snooze is over.",
        Why::Changed => "Your agent has an update on it.",
        Why::Escalated => "Your agent escalated it.",
    }
}

/// The card's / matter view's Snooze button (Classic): "Snooze", or when it
/// wakes for a snoozed matter (opens the menu to change it).
pub fn button_classic<'a>(app: &App, mi: u32, m: &Matter) -> Element<'a, Message> {
    let label = match app.wakes(&m.id) {
        Some(w) => format!("Wakes {w}"),
        None => "Snooze".to_owned(),
    };
    button(
        text(label)
            .size(size::SMALL)
            .wrapping(iced::widget::text::Wrapping::None),
    )
    .padding([space::SM, space::MD])
    .style(theme::button_ghost)
    .on_press(Message::Snooze(Msg::Menu(mi)))
    .into()
}

/// Quest cards: a small "Snooze" in the card's head row (the footer bar is
/// full).
pub fn chip_quest<'a>(mi: u32) -> Element<'a, Message> {
    button(
        text("Snooze")
            .size(size::SMALL)
            .wrapping(iced::widget::text::Wrapping::None),
    )
    .padding([space::XXS, space::SM])
    .style(theme::chip(false))
    .on_press(Message::Snooze(Msg::Menu(mi)))
    .into()
}

/// Quest's window button for the same (the matter page's footer).
pub fn button_quest<'a>(app: &App, mi: u32, m: &Matter) -> Element<'a, Message> {
    let label = if app.is_snoozed(&m.id) {
        "Snoozed"
    } else {
        "Snooze"
    };
    super::quest_window::action(label, Some(Message::Snooze(Msg::Menu(mi))))
}

/// The snooze menu for matter `id`.
pub fn menu<'a>(app: &'a App, id: &str) -> Element<'a, Message> {
    let m = app.snap.matters.iter().find(|m| m.id == id);
    let title = m.map(|m| m.title.as_str()).unwrap_or_default();
    let now = app.wall();
    let mut rows = Column::new().spacing(space::XXS);
    for (i, p) in Preset::ALL.into_iter().enumerate() {
        let when = sz::wakes_label(p.wake_at(&now), &now);
        rows = rows.push(
            button(
                row![
                    keys(p.key()),
                    text(p.label()).size(size::BODY).width(Length::Fill),
                    mono(when).size(size::SMALL).color(color::TEXT_MUTED),
                ]
                .spacing(space::MD)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([space::SM, space::MD])
            .style(theme::row_item(i == app.snooze.sel))
            .on_press(Message::Snooze(Msg::Pick(p))),
        );
    }
    let mut body = column![].spacing(space::MD);
    if !theme::quest() {
        body = body.push(
            row![
                text("Snooze").size(size::BODY).font(theme::SANS_BOLD),
                Space::new().width(Length::Fill),
                keys("esc"),
            ]
            .align_y(Alignment::Center),
        );
    }
    body = body.push(fit(
        title,
        size::SMALL.get(),
        theme::SANS_SEMIBOLD.get(),
        color::TEXT_MUTED.get(),
    ));
    if let Some(w) = app.wakes(id) {
        body = body.push(
            row![
                muted("Snoozed · wakes ").size(size::SMALL),
                mono(w).size(size::SMALL).color(color::ACCENT),
                Space::new().width(Length::Fill),
                button(text("Wake now").size(size::SMALL).color(color::ACCENT))
                    .padding([space::XS, space::MD])
                    .style(theme::chip(false))
                    .on_press(Message::Snooze(Msg::Wake(id.to_owned()))),
            ]
            .align_y(Alignment::Center),
        );
    }
    body = body.push(rows).push(
        faint("Leaves your list until then. Blocked or legendary news wakes it early.")
            .size(size::SMALL),
    );
    if theme::quest() {
        let win = super::quest_window::window(
            super::quest_window::banner("Snooze", Some(Message::CloseModal)),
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

/// "Snoozed · N" at the bottom of Ongoing: collapsed by default; open, a row
/// per matter with when it wakes, Change and Wake now.
pub fn section(app: &App) -> Element<'_, Message> {
    // Search and chips narrow it like the list (v0.10.0, find & filter).
    let list = app.snoozed_matches();
    if list.is_empty() {
        return Space::new().into();
    }
    let open = app.snoozed_open();
    let toggle = button(
        row![
            text(if open { "▾" } else { "▸" })
                .size(size::SMALL)
                .color(color::TEXT_FAINT),
            text("Snoozed").size(size::SMALL).color(color::TEXT_MUTED),
            mono(format!("· {}", list.len()))
                .size(size::SMALL)
                .color(color::TEXT_MUTED),
        ]
        .spacing(space::SM)
        .align_y(Alignment::Center),
    )
    .padding([space::SM, space::MD])
    .style(theme::button_link)
    .on_press(Message::Snooze(Msg::ToggleList));
    let mut col = column![toggle].spacing(space::XS);
    if !open {
        return col.into();
    }
    for mi in list {
        let m = &app.snap.matters[mi as usize];
        let wakes = app.wakes(&m.id).unwrap_or_default();
        let change = small_button("Change", theme::button_ghost, Msg::Change(m.id.clone()));
        let wake = small_button("Wake now", theme::button_ghost, Msg::Wake(m.id.clone()));
        let focused = app.find.focus.as_deref() == Some(m.id.as_str());
        let line = row![
            button(
                row![
                    container(fit(
                        &m.title,
                        size::SMALL.get(),
                        theme::SANS_SEMIBOLD.get(),
                        color::TEXT.get()
                    ))
                    .width(Length::Fill),
                    mono(format!("wakes {wakes}"))
                        .size(size::SMALL)
                        .color(color::TEXT_MUTED)
                        .wrapping(iced::widget::text::Wrapping::None),
                ]
                .spacing(space::MD)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([space::SM, space::MD])
            .style(theme::row_item(focused))
            .on_press(Message::OpenMatter(mi)),
            change,
            wake,
        ]
        .spacing(space::SM)
        .align_y(Alignment::Center);
        col = col.push(super::find::mark(app, &m.id, line.into()));
    }
    col.into()
}

fn small_button<'a>(
    label: &'a str,
    style: fn(&iced::Theme, iced::widget::button::Status) -> iced::widget::button::Style,
    msg: Msg,
) -> Element<'a, Message> {
    button(
        text(label)
            .size(size::SMALL)
            .wrapping(iced::widget::text::Wrapping::None),
    )
    .padding([space::XS, space::MD])
    .style(style)
    .on_press(Message::Snooze(msg))
    .into()
}

/// Snap screens (`scripts/snap.sh`, both looks): the home with snoozed
/// matters (section open) and the menu, fresh and for a snoozed matter.
#[cfg(test)]
pub fn screens() -> Vec<(&'static str, &'static str, App)> {
    use super::demo;
    use super::snap::demo_app;
    let base = || {
        let mut a = demo_app(demo::snapshot());
        a.snooze.fake_now = Some(demo::now());
        a
    };
    let snoozed = || {
        let mut a = base();
        let list = super::ongoing::split(&a).0;
        let presets = [
            Preset::Tomorrow,
            Preset::UntilChange,
            Preset::LaterToday,
            Preset::NextWeek,
            Preset::Hour,
        ];
        for (&mi, p) in list.iter().rev().zip(presets) {
            let _ = a.update(Message::Snooze(Msg::Menu(mi)));
            let _ = a.update(Message::Snooze(Msg::Pick(p)));
        }
        a.notice = None;
        a
    };
    let home = {
        let mut a = snoozed();
        a.snooze.open = true;
        a
    };
    let menu = {
        let mut a = base();
        let mi = super::ongoing::split(&a).0[0];
        let _ = a.update(Message::Snooze(Msg::Menu(mi)));
        a.snooze.sel = 2;
        a
    };
    let again = {
        let mut a = snoozed();
        let id = a.snooze.all.keys().next().cloned().unwrap_or_default();
        let _ = a.update(Message::Snooze(Msg::Change(id)));
        a
    };
    let search = {
        let mut a = snoozed();
        let _ = a.update(Message::Find(super::find::Msg::Query("invoice".into())));
        a
    };
    let chip = {
        let mut a = snoozed();
        let _ = a.update(Message::Find(super::find::Msg::Toggle(
            super::find::Chip::Extra("snoozed"),
        )));
        a
    };
    vec![
        (
            "home-snoozed-search",
            "Search finds a snoozed matter: the Snoozed section opens with it",
            search,
        ),
        (
            "home-snoozed-chip",
            "The Snoozed filter chip: only snoozed matters, in their section",
            chip,
        ),
        (
            "home-snoozed",
            "Ongoing with matters snoozed: the Snoozed section open, when each wakes",
            home,
        ),
        (
            "snooze-menu",
            "The snooze menu: five presets with their wake times (keys 1-5)",
            menu,
        ),
        (
            "snooze-menu-snoozed",
            "The snooze menu for a snoozed matter: when it wakes and Wake now",
            again,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::keys::{K, Press};
    use crate::ui::snap::demo_app;
    use crate::ui::{Bus, ongoing};
    use chrono::{Duration, TimeZone};
    use daily_core::SyncEvent;
    use daily_core::matters::Rarity;

    /// The demo home, on Wednesday 9 Dec 2026 10:00 local.
    fn app() -> App {
        let mut a = demo_app(crate::ui::demo::snapshot());
        a.snooze.fake_now = Some(Local.with_ymd_and_hms(2026, 12, 9, 10, 0, 0).unwrap());
        a
    }

    /// The first card on the list and its id.
    fn first(a: &App) -> (u32, String) {
        let mi = ongoing::split(a).0[0];
        (mi, a.snap.matters[mi as usize].id.clone())
    }

    fn snooze(a: &mut App, mi: u32, p: Preset) {
        let _ = a.update(Message::Snooze(Msg::Menu(mi)));
        let _ = a.update(Message::Snooze(Msg::Pick(p)));
    }

    fn listed(a: &App, id: &str) -> bool {
        let (list, quiet) = ongoing::split(a);
        list.iter()
            .chain(&quiet)
            .any(|&i| a.snap.matters[i as usize].id == id)
    }

    #[test]
    fn snoozing_a_card_moves_it_to_the_snoozed_section() {
        let mut a = app();
        let (mi, id) = first(&a);
        let before = ongoing::split(&a).0.len();
        let _ = a.update(Message::Snooze(Msg::Menu(mi)));
        assert!(matches!(&a.modal, Some(Modal::Snooze(x)) if *x == id));
        let _ = a.update(Message::Snooze(Msg::Pick(Preset::Tomorrow)));
        assert!(a.modal.is_none());
        assert!(!listed(&a, &id));
        assert_eq!(ongoing::split(&a).0.len(), before - 1);
        assert_eq!(a.snoozed_list(), vec![mi]);
        assert_eq!(a.wakes(&id).as_deref(), Some("tomorrow 09:00"));
        // "N need you" counts only what is left.
        let sub = ongoing::header(&a).unwrap().subtitle.to_string();
        assert!(sub.contains(&format!("{} need", before - 1)), "{sub}");
        // The palette and the menu offer it again (Change), and Wake now.
        let _ = a.update(Message::Snooze(Msg::Change(id.clone())));
        assert!(matches!(&a.modal, Some(Modal::Snooze(_))));
        let _ = a.update(Message::Snooze(Msg::Wake(id.clone())));
        assert!(a.modal.is_none());
        assert!(listed(&a, &id));
        assert!(a.snoozed_list().is_empty());
    }

    #[test]
    fn snoozing_from_the_matter_page_goes_back_to_the_list() {
        let mut a = app();
        let (mi, id) = first(&a);
        let _ = a.update(Message::OpenMatter(mi));
        assert_eq!(a.focused_matter(), Some(mi));
        snooze(&mut a, mi, Preset::NextWeek);
        assert!(a.matter_open.is_none());
        assert!(a.is_snoozed(&id));
        assert_eq!(a.wakes(&id).as_deref(), Some("Mon 09:00"));
    }

    #[test]
    fn z_opens_the_menu_and_digits_pick() {
        let mut a = app();
        // Nothing open: z only says so.
        let _ = a.update(Message::Key(Press::plain(K::Char('z'))));
        assert!(a.modal.is_none());
        assert_eq!(a.notice, Some("Focus or open a matter to snooze it"));
        let (mi, id) = first(&a);
        let _ = a.update(Message::OpenMatter(mi));
        let _ = a.update(Message::Key(Press::plain(K::Char('z'))));
        assert!(matches!(&a.modal, Some(Modal::Snooze(x)) if *x == id));
        // ↓ ↓ ↑ moves the selection; 5 picks "Until it changes".
        for k in [K::Down, K::Down, K::Up] {
            let _ = a.update(Message::Key(Press::plain(k)));
        }
        assert_eq!(a.snooze.sel, 1);
        let _ = a.update(Message::Key(Press::plain(K::Char('5'))));
        assert!(a.modal.is_none());
        assert_eq!(a.snooze.all[&id].until, None);
        // ⇧Z: Ongoing with the section open.
        let _ = a.update(Message::Navigate(crate::ui::Page::Settings));
        let _ = a.update(Message::Key(Press::plain(K::Char('Z'))));
        assert_eq!(a.page, crate::ui::Page::Ongoing);
        assert!(a.snooze.open);
    }

    #[test]
    fn enter_picks_the_selected_preset() {
        let mut a = app();
        let (mi, id) = first(&a);
        let _ = a.update(Message::Snooze(Msg::Menu(mi)));
        let _ = a.update(Message::Key(Press::plain(K::Enter)));
        let want = Preset::Hour.wake_at(&a.wall());
        assert_eq!(a.snooze.all[&id].until, want);
    }

    #[test]
    fn wakes_by_itself_on_the_clock() {
        let mut a = app();
        let (mi, id) = first(&a);
        snooze(&mut a, mi, Preset::Hour);
        a.after_update(crate::ui::Page::Ongoing, false);
        a.snooze.fake_now = a.snooze.fake_now.map(|t| t + Duration::minutes(59));
        let _ = a.update(Message::Tick);
        assert!(a.is_snoozed(&id));
        a.snooze.fake_now = a.snooze.fake_now.map(|t| t + Duration::minutes(1));
        let _ = a.update(Message::Tick);
        assert!(!a.is_snoozed(&id));
        assert!(listed(&a, &id));
        a.after_update(crate::ui::Page::Ongoing, false);
        // It comes back with the new-card entrance.
        assert!(matches!(a.card_from.get(&id), Some(None)));
        assert!(a.tray.snoozed.is_empty());
    }

    fn push(a: &mut App, m: daily_core::matters::Matter) {
        let _ = a.update(Message::Bus(Bus::Sync(SyncEvent::MattersUpserted {
            items: vec![m],
            new: Vec::new(),
        })));
    }

    #[test]
    fn escalation_by_the_agent_wakes_it_early() {
        let mut a = app();
        let (mi, id) = first(&a);
        snooze(&mut a, mi, Preset::NextWeek);
        // An ordinary update: still asleep.
        let mut m = a.snap.matters[mi as usize].clone();
        m.status = "Small news".into();
        m.updated_at += Duration::minutes(3);
        push(&mut a, m.clone());
        assert!(a.is_snoozed(&id));
        m.rarity = Rarity::Legendary;
        push(&mut a, m);
        assert!(!a.is_snoozed(&id));
        assert!(listed(&a, &id));
    }

    #[test]
    fn until_it_changes_wakes_on_the_next_update() {
        let mut a = app();
        let (mi, id) = first(&a);
        snooze(&mut a, mi, Preset::UntilChange);
        a.snooze.fake_now = a.snooze.fake_now.map(|t| t + Duration::days(20));
        let _ = a.update(Message::Tick);
        assert!(a.is_snoozed(&id));
        let mut m = a.snap.matters[mi as usize].clone();
        m.updated_at += Duration::minutes(1);
        push(&mut a, m);
        assert!(!a.is_snoozed(&id));
    }

    #[test]
    fn done_or_removed_matters_lose_their_snooze() {
        let mut a = app();
        let (mi, id) = first(&a);
        snooze(&mut a, mi, Preset::Tomorrow);
        let _ = a.update(Message::Resolve(mi));
        assert!(!a.is_snoozed(&id));
        let (mi, id) = first(&a);
        snooze(&mut a, mi, Preset::Tomorrow);
        let _ = a.update(Message::Bus(Bus::Sync(SyncEvent::Removed {
            feed: daily_core::Feed::Matters,
            ids: vec![id.clone()],
        })));
        assert!(!a.is_snoozed(&id));
        assert!(a.snooze.all.is_empty());
    }

    #[test]
    fn needs_you_counts_leave_out_snoozed_matters() {
        let mut a = app();
        let (mi, id) = first(&a);
        a.tray.record(
            "r1".into(),
            daily_core::AgentKind::DoIt,
            "Do it for me".into(),
            crate::ui::tray::Opens::Inline,
        );
        a.tray.list[0].matter_id = Some(id.clone());
        a.tray.set_state("r1", crate::ui::tray::State::NeedsYou);
        assert_eq!(a.tray.count(crate::ui::tray::State::NeedsYou), 1);
        assert_eq!(a.tray.badge(), 1);
        snooze(&mut a, mi, Preset::Tomorrow);
        assert_eq!(a.tray.count(crate::ui::tray::State::NeedsYou), 0);
        assert_eq!(a.tray.badge(), 0);
        let _ = a.update(Message::Snooze(Msg::Wake(id)));
        assert_eq!(a.tray.badge(), 1);
    }

    #[test]
    fn palette_snooze_and_show_snoozed() {
        let mut a = app();
        let (mi, id) = first(&a);
        let title = a.snap.matters[mi as usize].title.clone();
        // Not on the empty palette; found by name.
        assert!(a.derived.search("").iter().all(|&i| !matches!(
            a.derived.palette[i as usize].target,
            crate::ui::derived::Target::Snooze(_)
        )));
        let _ = a.update(Message::PaletteOpen);
        let _ = a.update(Message::PaletteQuery(format!("snooze {title}")));
        let pos = a
            .results
            .iter()
            .position(|&i| {
                a.derived.palette[i as usize].target == crate::ui::derived::Target::Snooze(mi)
            })
            .expect("Snooze <matter> in the palette");
        let _ = a.update(Message::PaletteRun(pos));
        assert!(matches!(&a.modal, Some(Modal::Snooze(x)) if *x == id));
        let _ = a.update(Message::Snooze(Msg::Pick(Preset::LaterToday)));
        let _ = a.update(Message::PaletteOpen);
        let _ = a.update(Message::PaletteQuery("show snoozed".into()));
        let _ = a.update(Message::PaletteRun(0));
        assert!(a.snooze.open);
        assert_eq!(a.wakes(&id).as_deref(), Some("today 18:00"));
    }

    #[test]
    fn back_from_snooze_banner_opens_the_matter() {
        let mut a = app();
        let (mi, id) = first(&a);
        let _ = a.on_notify(crate::notify::UiEvent::Clicked(format!(
            "{}{id}",
            crate::notify::WAKE_PREFIX
        )));
        assert_eq!(a.open_matter(), Some(mi));
    }

    // --- With find & filter (dd-ui3) -------------------------------------------

    use crate::ui::find::{self, Chip, StateChip};

    fn chip(a: &App, c: Chip) -> u32 {
        a.find
            .out
            .chips
            .iter()
            .find(|(x, _)| *x == c)
            .map_or(0, |&(_, n)| n)
    }

    fn query(a: &mut App, q: &str) {
        let _ = a.update(Message::Find(find::Msg::Query(q.into())));
    }

    const SNOOZED: Chip = Chip::Extra("snoozed");

    #[test]
    fn filter_counts_leave_snoozed_matters_out() {
        let mut a = app();
        let (mi, id) = first(&a);
        let state = a.snap.matters[mi as usize].state;
        let sc = match state {
            daily_core::matters::MatterState::Active => StateChip::NeedsYou,
            daily_core::matters::MatterState::Waiting => StateChip::Waiting,
            daily_core::matters::MatterState::Blocked => StateChip::Blocked,
            daily_core::matters::MatterState::Done => StateChip::Done,
        };
        let before = chip(&a, Chip::State(sc));
        let total = a.find.out.total;
        assert_eq!(chip(&a, SNOOZED), 0);
        snooze(&mut a, mi, Preset::Tomorrow);
        assert_eq!(chip(&a, Chip::State(sc)), before - 1);
        assert_eq!(a.find.out.total, total - 1);
        // The Snoozed chip counts it (with the other filters applied).
        assert_eq!(chip(&a, SNOOZED), 1);
        // Its state chip on: the active list does not get it back.
        let _ = a.update(Message::Find(find::Msg::Toggle(Chip::State(sc))));
        assert!(!a.find.out.keeps(&id));
        assert!(a.find.out.aside(&id));
        assert!(!listed(&a, &id));
        assert_eq!(a.snoozed_matches(), vec![mi]);
        assert_eq!(chip(&a, SNOOZED), 1);
    }

    #[test]
    fn snoozed_chip_shows_only_the_snoozed() {
        let mut a = app();
        let (mi, id) = first(&a);
        snooze(&mut a, mi, Preset::NextWeek);
        let _ = a.update(Message::Find(find::Msg::Toggle(SNOOZED)));
        assert!(a.find.out.keeps(&id));
        assert_eq!(a.find.out.shown, 1);
        // Nothing else passes; the Snoozed section is open with it.
        let other = a
            .snap
            .matters
            .iter()
            .find(|m| m.id != id)
            .unwrap()
            .id
            .clone();
        assert!(!a.find.out.keeps(&other));
        assert!(a.snoozed_open());
        assert_eq!(a.snoozed_rows(), vec![mi]);
        // The chip is persisted like the others.
        assert_eq!(Chip::from_key(&SNOOZED.key()), Some(SNOOZED));
    }

    #[test]
    fn search_covers_the_snoozed_section() {
        let mut a = app();
        let (mi, _) = first(&a);
        let title = a.snap.matters[mi as usize].title.clone();
        snooze(&mut a, mi, Preset::Tomorrow);
        let (other, _) = first(&a);
        snooze(&mut a, other, Preset::Tomorrow);
        assert_eq!(a.snoozed_matches().len(), 2);
        query(&mut a, &title);
        assert_eq!(a.snoozed_matches(), vec![mi]);
        // Found while snoozed: listed in the open Snoozed section only.
        assert!(a.snoozed_open());
        assert!(!a.find_order().is_empty());
        assert_eq!(*a.find_order().last().unwrap(), mi);
        query(&mut a, "zzzz-nothing");
        assert!(a.snoozed_matches().is_empty());
        query(&mut a, "");
        assert_eq!(a.snoozed_matches().len(), 2);
        // Closed again once the search is cleared.
        assert!(!a.snoozed_open());
        assert!(a.snoozed_rows().is_empty());
    }

    #[test]
    fn z_snoozes_the_focused_card_and_the_ring_moves_on() {
        let mut a = app();
        let order = a.find_order();
        let _ = a.update(Message::Key(Press::plain(K::Char('j'))));
        let first_id = a.snap.matters[order[0] as usize].id.clone();
        assert_eq!(a.find.focus.as_deref(), Some(first_id.as_str()));
        let _ = a.update(Message::Key(Press::plain(K::Char('z'))));
        assert!(matches!(&a.modal, Some(Modal::Snooze(x)) if *x == first_id));
        let _ = a.update(Message::Key(Press::plain(K::Char('3'))));
        assert!(a.is_snoozed(&first_id));
        // The ring is on the card that took its place.
        let next = a.snap.matters[order[1] as usize].id.clone();
        assert_eq!(a.find.focus.as_deref(), Some(next.as_str()));
    }

    #[test]
    fn shift_z_wakes_the_focused_snoozed_row() {
        let mut a = app();
        let (mi, id) = first(&a);
        snooze(&mut a, mi, Preset::Tomorrow);
        // A focused active card: ⇧Z shows the snoozed section.
        let _ = a.update(Message::Key(Press::plain(K::Char('j'))));
        assert!(a.find.focus.is_some());
        let _ = a.update(Message::Key(Press::plain(K::Char('Z'))));
        assert!(a.snooze.open);
        // j walks on into the Snoozed rows; ⇧Z there wakes it.
        for _ in 0..a.find_order().len() {
            let _ = a.update(Message::Key(Press::plain(K::Char('j'))));
        }
        assert_eq!(a.find.focus.as_deref(), Some(id.as_str()));
        let _ = a.update(Message::Key(Press::plain(K::Char('Z'))));
        assert!(!a.is_snoozed(&id));
        assert!(listed(&a, &id));
        // z on the same focused (now active) card opens its menu.
        let _ = a.update(Message::Key(Press::plain(K::Char('z'))));
        assert!(matches!(&a.modal, Some(Modal::Snooze(x)) if *x == id));
    }
}
