//! Settings: source health (moved here from the sidebar in v0.4.0: raw
//! sources are evidence, not navigation) and the agent connection.

use super::page::Header;
use super::widgets::{faint, label, mono, muted};
use super::{App, Message};
use crate::theme::{self, color, layout, size, space};
use daily_core::{SourceState, SourceStatus};
use iced::widget::{Column, Space, column, container, row, text};
use iced::{Alignment, Element, Length};

pub fn header(_: &App) -> Option<Header<'_>> {
    Some(Header {
        title: "Settings",
        subtitle: "Sources and your agent".into(),
        actions: None,
    })
}

fn card<'a>(title: &'a str, body: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(column![label(title), body.into()].spacing(space::LG))
        .padding(space::XL)
        .width(Length::Fill)
        .style(theme::card)
        .into()
}

fn dot<'a>(c: iced::Color, lit: bool) -> Element<'a, Message> {
    container(Space::new())
        .width(Length::Fixed(layout::DOT))
        .height(Length::Fixed(layout::DOT))
        .style(theme::status_dot(c, true, lit))
        .into()
}

fn source_row<'a>(app: &'a App, s: &'a SourceStatus) -> Element<'a, Message> {
    let (c, lit) = super::shell::source_mark(&s.state);
    let state = if s.enabled {
        s.state.describe()
    } else {
        "off".to_owned()
    };
    let last = s
        .last_sync
        .map(|t| {
            format!(
                "synced {}",
                super::derived::ago(t.with_timezone(&chrono::Local), app.now)
            )
        })
        .unwrap_or_else(|| "never synced".to_owned());
    row![
        dot(c, lit),
        text(super::shell::source_label(s.kind))
            .size(size::BODY)
            .width(Length::Fixed(space::CHECKLIST_LABEL)),
        container(super::widgets::fit_owned(
            state,
            size::SMALL,
            if matches!(s.state, SourceState::Error { .. }) || s.state.needs_action() {
                c
            } else {
                color::TEXT_MUTED
            },
        ))
        .width(Length::Fill),
        mono(format!("{} items", s.item_count))
            .size(size::CAPTION)
            .color(color::TEXT_FAINT),
        mono(last).size(size::CAPTION).color(color::TEXT_FAINT),
    ]
    .spacing(space::LG)
    .align_y(Alignment::Center)
    .into()
}

fn sources(app: &App) -> Element<'_, Message> {
    let mut col = Column::new().spacing(space::MD);
    if app.snap.sources.is_empty() {
        col = col.push(muted("No sources yet. Your agent sets them up."));
    }
    for s in &app.snap.sources {
        col = col.push(source_row(app, s));
    }
    col = col.push(
        faint(
            "Raw mail, calendar, GitHub and Arc data is evidence: open it from a matter's Sources.",
        )
        .size(size::CAPTION),
    );
    card("SOURCES", col)
}

fn agent(app: &App) -> Element<'_, Message> {
    let body: Element<'_, Message> = if app.agent_missing {
        column![
            row![
                dot(color::MAGENTA, false),
                text("Not connected").size(size::BODY)
            ]
            .spacing(space::LG)
            .align_y(Alignment::Center),
            faint(
                "Ask your agent to save its webhook in ~/.daily/agent.json. Daily signs every \
                 request; mail is sent only when you approve.",
            )
            .size(size::CAPTION),
        ]
        .spacing(space::SM)
        .into()
    } else {
        let name = app.agent_name.as_deref().unwrap_or("your agent");
        row![
            dot(color::CYAN, true),
            text(name).size(size::BODY).width(Length::Fill),
            mono("webhook configured")
                .size(size::CAPTION)
                .color(color::TEXT_FAINT),
        ]
        .spacing(space::LG)
        .align_y(Alignment::Center)
        .into()
    };
    card("AGENT", body)
}

pub fn view(app: &App) -> Element<'_, Message> {
    column![agent(app), sources(app)].spacing(space::LG).into()
}
