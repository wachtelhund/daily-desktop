//! Settings: source health (moved here from the sidebar in v0.4.0: raw
//! sources are evidence, not navigation) and the agent connection.

use super::icons::{self, icon};
use super::page::Header;
use super::quest_frame;
use super::sources::{Declared, Status};
use super::widgets::{faint, label, mono};
use super::{App, Message};
use crate::theme::{self, color, layout, size, space};
use crate::ui::widgets::text;
use daily_updater::UpdateState;
use iced::widget::{Column, Space, column, container, row};
use iced::{Alignment, Element, Length};

/// Settings has three tabs: the agent and its sources, how the agent
/// should behave, and how the app looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    General,
    Behavior,
    Appearance,
}

pub fn header(app: &App) -> Option<Header<'_>> {
    let tab = |name: &'static str, t: Tab| {
        iced::widget::button(text(name).size(size::SMALL))
            .padding([space::XS, space::MD])
            .style(theme::chip(app.settings_tab == t))
            .on_press(Message::SettingsTab(t))
    };
    Some(Header {
        title: "Settings",
        subtitle: match app.settings_tab {
            Tab::General => "Sources and your agent".into(),
            Tab::Behavior => "How your agent works for you".into(),
            Tab::Appearance => "How the app looks".into(),
        },
        actions: Some(
            row![
                (app.settings_tab == Tab::Behavior).then(|| super::behavior::save_hint(app)),
                tab("General", Tab::General),
                tab("Behavior", Tab::Behavior),
                tab("Appearance", Tab::Appearance),
            ]
            .spacing(space::MD)
            .align_y(Alignment::Center)
            .into(),
        ),
    })
}

fn card<'a>(title: &'a str, body: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    // Quest: a red-brown heading over a thin gold rule; Classic unchanged.
    let head: Element<'a, Message> = match quest_frame::rule() {
        Some(rule) => column![quest_frame::section_title(title), rule]
            .spacing(space::SM)
            .into(),
        None => label(title).into(),
    };
    container(column![head, body.into()].spacing(space::LG))
        .padding(space::XL)
        .width(Length::Fill)
        .style(theme::card)
        .into()
}

fn dot<'a>(c: iced::Color) -> Element<'a, Message> {
    container(Space::new())
        .width(Length::Fixed(layout::DOT))
        .height(Length::Fixed(layout::DOT))
        .style(theme::status_dot(c, true))
        .into()
}

/// One declared source: icon, label, status (with its error), item count and
/// last sync. Nothing here is specific to any provider.
fn source_row<'a>(app: &'a App, d: &Declared) -> Element<'a, Message> {
    let status_color = match d.status {
        Status::Ok => color::OK.get(),
        Status::Stale => color::TEXT_MUTED.get(),
        Status::Error => color::URGENT.get(),
    };
    let last = d
        .synced_at
        .map(|t| {
            format!(
                "synced {}",
                super::derived::ago(t.with_timezone(&chrono::Local), app.now)
            )
        })
        .unwrap_or_else(|| "never synced".to_owned());
    let mut main = row![
        icon(d.icon, color::TEXT_MUTED.get()),
        text(d.label.clone())
            .size(size::BODY)
            .font(theme::SANS_SEMIBOLD)
            .width(Length::Fixed(layout::SOURCE_LABEL)),
        row![
            dot(status_color),
            quest_frame::body(super::sources::status_label(d.status))
                .size(size::SMALL)
                .color(status_color)
        ]
        .spacing(space::SM)
        .align_y(Alignment::Center)
        .width(Length::Fill),
        mono(format!("{} items", d.item_count))
            .size(size::SMALL)
            .color(color::TEXT_FAINT),
        mono(last).size(size::SMALL).color(color::TEXT_FAINT),
    ]
    .spacing(space::LG)
    .align_y(Alignment::Center);
    if let Some(u) = d.url.as_deref().filter(|u| crate::jobs::is_openable(u)) {
        main = main.push(super::widgets::ghost(
            "Open",
            Some(Message::OpenLink(u.to_owned())),
        ));
    }
    let mut col = column![main].spacing(space::XS);
    if let Some(e) = d.error.as_deref().filter(|_| d.status == Status::Error) {
        col = col.push(
            container(super::widgets::fit_owned(
                e.to_owned(),
                size::SMALL.get(),
                color::URGENT.get(),
            ))
            .padding(iced::Padding::ZERO.left(icons::SIZE + space::LG)),
        );
    }
    col.into()
}

fn sources(app: &App) -> Element<'_, Message> {
    let declared = super::sources::declared(app);
    let mut col = Column::new().spacing(space::MD);
    if declared.is_empty() {
        col = col.push(
            column![
                quest_frame::body(NO_SOURCES).size(size::BODY),
                faint(
                    "Sources are whatever your agent reads for you: mail, a calendar, a tracker, \
                     chat. It declares them with nod ingest sources; they show up here.",
                )
                .font(theme::SANS)
                .size(size::SMALL),
            ]
            .spacing(space::XS),
        );
    }
    for d in declared {
        col = col.push(source_row(app, d));
    }
    if !declared.is_empty() {
        col = col.push(
            faint("Raw items are evidence: open them from a matter's sources.")
                .font(theme::SANS)
                .size(size::SMALL),
        );
    }
    card("SOURCES", col)
}

/// Shown wherever sources would be listed before the agent declares any.
pub const NO_SOURCES: &str = "Your agent hasn't declared any sources yet.";

fn agent(app: &App) -> Element<'_, Message> {
    // Connected: the status card. Otherwise the link (the only way in).
    let body: Element<'_, Message> = match (&app.agent_status, app.agent_missing) {
        (Some(st), _) => {
            super::connect::status_card(st, app.agent_ping.as_ref(), &app.pair, app.now)
        }
        (None, true) => column![
            row![
                dot(color::ACCENT.get()),
                quest_frame::body("Not connected").size(size::BODY)
            ]
            .spacing(space::LG)
            .align_y(Alignment::Center),
            super::pair::view(&app.pair, true),
        ]
        .spacing(space::MD)
        .into(),
        // Connected, status not read yet.
        (None, false) => row![
            dot(color::OK.get()),
            quest_frame::body(app.agent_name.as_deref().unwrap_or("your agent")).size(size::BODY),
        ]
        .spacing(space::LG)
        .align_y(Alignment::Center)
        .into(),
    };
    // Quest (v0.10.8): the first-time guide, any time (Classic unchanged).
    let body: Element<'_, Message> = if theme::quest() {
        column![
            body,
            iced::widget::button(text(super::guide::SETTINGS_ENTRY).size(size::SMALL))
                .padding([space::SM, space::MD])
                .style(theme::button_ghost)
                .on_press(Message::Guide(super::guide::Msg::Reopen)),
        ]
        .spacing(space::MD)
        .into()
    } else {
        body
    };
    card("AGENT", body)
}

/// The updater is busy with something a new check would not help.
pub fn update_busy(s: &UpdateState) -> bool {
    matches!(
        s,
        UpdateState::Checking | UpdateState::Downloading { .. } | UpdateState::Installing { .. }
    )
}

/// The quiet status after the version (`None`: nothing to say yet).
pub fn update_line(s: &UpdateState) -> Option<String> {
    Some(match s {
        UpdateState::Idle => return None,
        UpdateState::Checking => "Checking…".into(),
        UpdateState::UpToDate { .. } => "Up to date".into(),
        UpdateState::Available { version } | UpdateState::Downloading { version } => {
            format!("Update available · {version}")
        }
        UpdateState::Ready { version } => format!("Update {version} ready"),
        UpdateState::Installing { .. } => "Restarting…".into(),
        UpdateState::RolledBack { to, .. } => format!("Rolled back to {to}"),
        UpdateState::Failed { .. } => "Could not check".into(),
    })
}

/// The version, how updates stand and one understated "Check for updates"
/// (v0.10.6). The sidebar pill stays the place to restart.
fn updates(app: &App) -> Element<'_, Message> {
    let busy = update_busy(&app.update);
    let mut r = row![mono(super::shell::footer_label()).size(size::SMALL)]
        .spacing(space::MD)
        .align_y(Alignment::Center);
    if let Some(l) = update_line(&app.update) {
        r = r.push(faint(l).size(size::SMALL));
    }
    r = r.push(Space::new().width(Length::Fill)).push(
        iced::widget::button(
            text(if busy {
                "Checking…"
            } else {
                "Check for updates"
            })
            .size(size::SMALL)
            .wrapping(iced::widget::text::Wrapping::None),
        )
        .padding([space::SM, space::MD])
        .style(theme::button_ghost)
        .on_press_maybe((!busy).then_some(Message::CheckUpdates)),
    );
    card("APP", r)
}

pub fn view(app: &App) -> Element<'_, Message> {
    match app.settings_tab {
        Tab::General => column![agent(app), sources(app), updates(app)]
            .spacing(space::LG)
            .into(),
        Tab::Behavior => super::behavior::view(app),
        Tab::Appearance => super::appearance::view(app),
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Handles, Page, snap, view as app_view};
    use super::*;
    use daily_agentlink::UpdateAction;
    use std::sync::mpsc::{Receiver, channel};

    fn app() -> (App, Receiver<UpdateAction>) {
        let (sync, _) = channel();
        let (update, rx) = channel();
        let a = App::new(
            daily_core::fixtures::snapshot(),
            None,
            Handles { sync, update },
        );
        (a, rx)
    }

    /// (c) Cold start: the app asks for nothing itself; the update thread
    /// checks once after the first frame (see the updater's
    /// `launch_checks_once_even_within_the_interval`), so a launch never
    /// checks twice.
    #[test]
    fn first_frame_sends_no_second_update_check() {
        let (mut a, rx) = app();
        let _ = a.update(Message::Drawn);
        let _ = a.update(Message::Drawn);
        assert!(rx.try_recv().is_err());
    }

    /// (d) Settings → General: "Check for updates" asks for a check and
    /// shows how it went, from the update thread's states.
    #[test]
    fn check_for_updates_asks_and_shows_the_state() {
        let (mut a, rx) = app();
        a.page = Page::Settings;
        a.settings_tab = Tab::General;
        let on = |a: &App, label: &str| {
            iced_test::Simulator::with_size(snap::settings(), snap::SIZE, app_view(a))
                .find(label)
                .is_ok()
        };
        assert!(on(&a, "Check for updates"));
        let _ = a.update(Message::CheckUpdates);
        assert!(matches!(rx.try_recv(), Ok(UpdateAction::Check)));
        assert_eq!(a.update, UpdateState::Checking);
        assert!(on(&a, "Checking…"));
        // A second click while checking does nothing.
        let _ = a.update(Message::CheckUpdates);
        assert!(rx.try_recv().is_err());
        let _ = a.update(Message::Bus(crate::runtime::Bus::Update(
            UpdateState::UpToDate {
                checked: "2026-12-10T09:00:00Z".into(),
            },
        )));
        assert!(on(&a, "Up to date"));
        let _ = a.update(Message::Bus(crate::runtime::Bus::Update(
            UpdateState::Available {
                version: "0.10.7".parse().unwrap(),
            },
        )));
        assert!(on(&a, "Update available · 0.10.7"));
        // No update thread (checks off): says so instead of spinning.
        let (mut b, rx) = app();
        drop(rx);
        let _ = b.update(Message::CheckUpdates);
        assert!(matches!(b.update, UpdateState::Failed { .. }));
        assert_eq!(update_line(&b.update).as_deref(), Some("Could not check"));
    }
}
