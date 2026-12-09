//! Settings: source health (moved here from the sidebar in v0.4.0: raw
//! sources are evidence, not navigation) and the agent connection.

use super::icons::{self, icon};
use super::page::Header;
use super::sources::{Declared, Status};
use super::widgets::{faint, label, mono};
use super::{App, Message};
use crate::theme::{self, color, layout, size, space};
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

/// One declared source: icon, label, status (with its error), item count and
/// last sync. Nothing here is specific to any provider.
fn source_row<'a>(app: &'a App, d: &Declared) -> Element<'a, Message> {
    let status_color = match d.status {
        Status::Ok => color::OK,
        Status::Stale => color::TEXT_MUTED,
        Status::Error => color::URGENT,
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
        icon(d.icon, color::TEXT_MUTED),
        text(d.label.clone())
            .size(size::BODY)
            .font(theme::SANS_SEMIBOLD)
            .width(Length::Fixed(layout::SOURCE_LABEL)),
        row![
            dot(status_color),
            text(super::sources::status_label(d.status))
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
                size::SMALL,
                color::URGENT,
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
                text(NO_SOURCES).size(size::BODY),
                faint(
                    "Sources are whatever your agent reads for you: mail, a calendar, a tracker, \
                     chat. It declares them with nod ingest sources; they show up here.",
                )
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
            faint("Raw items are evidence: open them from a matter's sources.").size(size::SMALL),
        );
    }
    card("SOURCES", col)
}

/// Shown wherever sources would be listed before the agent declares any.
pub const NO_SOURCES: &str = "Your agent hasn't declared any sources yet.";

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
