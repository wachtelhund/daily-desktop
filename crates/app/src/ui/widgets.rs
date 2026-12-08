//! Small building blocks shared by the pages. Styling comes only from `theme`.

use super::Message;
use crate::theme::{self, color, layout, size, space};
use iced::widget::{Column, button, column, container, row, text};
use iced::{Alignment, Color, Element, Length};

pub fn mono<'a>(s: impl text::IntoFragment<'a>) -> text::Text<'a> {
    text(s).font(theme::MONO)
}

pub fn muted<'a>(s: impl text::IntoFragment<'a>) -> text::Text<'a> {
    text(s).size(size::SMALL).color(color::TEXT_MUTED)
}

/// One line, clipped instead of wrapped (fixed-height rows).
pub fn line<'a>(s: impl text::IntoFragment<'a>) -> text::Text<'a> {
    text(s).wrapping(text::Wrapping::None)
}

pub fn pill<'a>(label: &'a str, c: Color) -> Element<'a, Message> {
    container(text(label).size(size::CAPTION))
        .padding([space::XXS, space::SM])
        .style(theme::pill(c))
        .into()
}

/// Key caps: "g o" → [g] [o].
pub fn keys<'a>(combo: &'a str) -> Element<'a, Message> {
    let mut r = row![].spacing(space::XXS);
    for k in combo.split(' ').filter(|k| !k.is_empty()) {
        r = r.push(
            container(mono(k).size(size::CAPTION).color(color::TEXT_MUTED))
                .padding([0.0, space::XS])
                .style(theme::kbd),
        );
    }
    r.into()
}

pub fn card<'a>(title: &'a str, body: Element<'a, Message>) -> Element<'a, Message> {
    card_with(title, None, body)
}

/// A card whose title is clickable (navigates to the full page).
pub fn card_with<'a>(
    title: &'a str,
    on_title: Option<Message>,
    body: Element<'a, Message>,
) -> Element<'a, Message> {
    let head: Element<'a, Message> = match on_title {
        Some(m) => button(
            row![
                text(title).size(size::TITLE).font(theme::SANS_SEMIBOLD),
                mono("→").size(size::SMALL).color(color::TEXT_MUTED)
            ]
            .spacing(space::SM)
            .align_y(Alignment::Center),
        )
        .padding(0)
        .style(theme::row_item(false))
        .on_press(m)
        .into(),
        None => text(title)
            .size(size::TITLE)
            .font(theme::SANS_SEMIBOLD)
            .into(),
    };
    container(column![head, body].spacing(space::MD))
        .padding(space::LG)
        .width(Length::Fill)
        .style(theme::card)
        .into()
}

pub fn empty<'a>(s: &'a str) -> Element<'a, Message> {
    muted(s).into()
}

/// A compact clickable row: lead (mono) · title/sub · optional tag.
pub fn item_row<'a>(
    lead: &'a str,
    lead_color: Color,
    title: &'a str,
    sub: &'a str,
    tag: Option<(&'a str, Color)>,
    on_press: Message,
    selected: bool,
) -> Element<'a, Message> {
    let mut r = row![
        mono(lead)
            .size(size::SMALL)
            .color(lead_color)
            .width(Length::Fixed(layout::LEAD)),
        column![
            line(title).size(size::BODY),
            line(sub).size(size::SMALL).color(color::TEXT_MUTED)
        ]
        .spacing(space::XXS)
        .width(Length::Fill),
    ]
    .spacing(space::MD)
    .align_y(Alignment::Center);
    if let Some((t, c)) = tag {
        r = r.push(pill(t, c));
    }
    button(r)
        .width(Length::Fill)
        .padding([space::SM, space::SM])
        .style(theme::row_item(selected))
        .on_press(on_press)
        .into()
}

pub fn rows<'a>(items: impl IntoIterator<Item = Element<'a, Message>>) -> Element<'a, Message> {
    Column::with_children(items).spacing(space::XS).into()
}

/// The magenta "Let AI fix it" call to action.
pub fn ai_button<'a>(on_press: Message) -> Element<'a, Message> {
    button(
        row![
            text("✦").size(size::SMALL),
            text("Let AI fix it")
                .size(size::SMALL)
                .font(theme::SANS_SEMIBOLD)
        ]
        .spacing(space::XS)
        .align_y(Alignment::Center),
    )
    .padding([space::XS, space::MD])
    .style(theme::button_primary)
    .on_press(on_press)
    .into()
}

pub fn ghost<'a>(label: &'a str, on_press: Option<Message>) -> Element<'a, Message> {
    button(text(label).size(size::SMALL))
        .padding([space::XS, space::MD])
        .style(theme::button_ghost)
        .on_press_maybe(on_press)
        .into()
}

pub fn page_title<'a>(title: &'a str, sub: &'a str) -> Element<'a, Message> {
    column![
        muted(sub),
        text(title).size(size::HEADLINE).font(theme::SANS_BOLD)
    ]
    .spacing(space::XS)
    .into()
}
