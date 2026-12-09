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
    card("AGENT", body)
}

pub fn view(app: &App) -> Element<'_, Message> {
    match app.settings_tab {
        Tab::General => column![agent(app), sources(app)].spacing(space::LG).into(),
        Tab::Behavior => super::behavior::view(app),
        Tab::Appearance => super::appearance::view(app),
    }
}
