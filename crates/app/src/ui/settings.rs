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

fn dot<'a>(c: iced::Color) -> Element<'a, Message> {
    container(Space::new())
        .width(Length::Fixed(layout::DOT))
        .height(Length::Fixed(layout::DOT))
        .style(theme::status_dot(c, true))
        .into()
}

fn source_row<'a>(app: &'a App, s: &'a SourceStatus) -> Element<'a, Message> {
    let c = super::shell::source_mark(&s.state);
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
        dot(c),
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
            .size(size::SMALL)
            .color(color::TEXT_FAINT),
        mono(last).size(size::SMALL).color(color::TEXT_FAINT),
    ]
    .spacing(space::LG)
    .align_y(Alignment::Center)
    .into()
}

fn sources(app: &App) -> Element<'_, Message> {
    let mut col = Column::new().spacing(space::MD);
    // Optional local sources (GitHub via gh, AI via claude) appear only once
    // enabled: a fresh install lists just what the agent delivers.
    let shown: Vec<&SourceStatus> = app
        .snap
        .sources
        .iter()
        .filter(|s| daily_agentlink::state::shown_in_settings(s))
        .collect();
    if shown.is_empty() {
        col = col.push(muted("No sources yet. Your agent sets them up."));
    }
    for s in shown {
        col = col.push(source_row(app, s));
    }
    col = col.push(
        faint("Raw source data is evidence: open it from a matter's Sources.").size(size::SMALL),
    );
    card("SOURCES", col)
}

fn agent(app: &App) -> Element<'_, Message> {
    use super::connect::Msg;
    // Editing: the connection form, inline.
    if let Some(f) = app.connect.as_ref().filter(|f| !f.onboarding) {
        return card("AGENT", super::connect::form(f));
    }
    let open = Message::Connect(Msg::Open { onboarding: false });
    let body: Element<'_, Message> = if app.agent_missing {
        column![
            row![dot(color::ACCENT), text("Not connected").size(size::BODY)]
                .spacing(space::LG)
                .align_y(Alignment::Center),
            faint(
                "Connect the agent you use (its webhook URL and secret). Nod signs every \
                 request; nothing is sent outside Nod until you approve it.",
            )
            .size(size::SMALL),
            row![super::widgets::ghost("Connect your agent", Some(open))],
        ]
        .spacing(space::SM)
        .into()
    } else {
        let name = app.agent_name.as_deref().unwrap_or("your agent");
        let pinging = matches!(app.agent_ping, Some(None));
        let result: Element<'_, Message> = match &app.agent_ping {
            Some(None) => faint("Testing…").size(size::SMALL).into(),
            Some(Some(Ok(p))) => text(p.line())
                .size(size::SMALL)
                .color(if p.ok { color::OK } else { color::URGENT })
                .into(),
            Some(Some(Err(e))) => text(e.as_str())
                .size(size::SMALL)
                .color(color::URGENT)
                .into(),
            None => iced::widget::Space::new().into(),
        };
        column![
            row![
                dot(color::OK),
                text(name).size(size::BODY).width(Length::Fill),
                mono("webhook configured")
                    .size(size::SMALL)
                    .color(color::TEXT_FAINT),
            ]
            .spacing(space::LG)
            .align_y(Alignment::Center),
            row![
                super::widgets::ghost(
                    "Test connection",
                    (!pinging).then_some(Message::Connect(Msg::PingSaved)),
                ),
                super::widgets::ghost("Change", Some(open)),
            ]
            .spacing(space::SM),
            result,
        ]
        .spacing(space::SM)
        .into()
    };
    card("AGENT", body)
}

pub fn view(app: &App) -> Element<'_, Message> {
    column![agent(app), sources(app)].spacing(space::LG).into()
}
