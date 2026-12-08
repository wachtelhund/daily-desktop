//! Redesigned pages (v0.2.0): Mail and Calendar, plus the small building
//! blocks they share. Styling comes only from `theme`.

pub mod calendar;
pub mod mail;

use crate::theme::{self, color, size, size_extra, space};
use crate::ui::Message;
use crate::ui::widgets::mono;
use iced::widget::{column, container, row, text};
use iced::{Alignment, Element, Length};

/// Small-caps section label ("WHY IT MATTERS").
pub fn label<'a>(s: &'a str) -> text::Text<'a> {
    text(s)
        .size(size_extra::LABEL)
        .font(theme::SANS_SEMIBOLD)
        .color(color::TEXT_MUTED)
}

/// "Maya Chen" -> "MC"; "billing@x" -> "B".
pub fn initials(name: &str) -> String {
    let mut out = String::with_capacity(2);
    for w in name
        .split(|c: char| c.is_whitespace() || c == '.' || c == '-')
        .filter(|w| !w.is_empty())
        .take(2)
    {
        if let Some(c) = w.chars().find(|c| c.is_alphanumeric()) {
            out.extend(c.to_uppercase());
        }
    }
    if out.is_empty() {
        out.push('?');
    }
    out
}

/// Initials disc, tinted by a stable per-name accent.
pub fn avatar<'a>(name: &str, d: f32) -> Element<'a, Message> {
    container(
        text(initials(name))
            .size(d * 0.38)
            .font(theme::SANS_SEMIBOLD),
    )
    .center_x(Length::Fixed(d))
    .center_y(Length::Fixed(d))
    .style(theme::avatar(theme::accent_for(name)))
    .into()
}

/// A glowing status dot of `d` px.
pub fn dot<'a>(c: iced::Color, d: f32) -> Element<'a, Message> {
    container(iced::widget::space())
        .width(Length::Fixed(d))
        .height(Length::Fixed(d))
        .style(theme::dot(c))
        .into()
}

/// AI priority badge: dot + uppercase label; urgent/high glow.
pub fn priority_badge<'a>(p: daily_core::Priority) -> Element<'a, Message> {
    container(
        row![
            dot(theme::priority_color(p), 6.0),
            text(match p {
                daily_core::Priority::Urgent => "URGENT",
                daily_core::Priority::High => "HIGH",
                daily_core::Priority::Normal => "NORMAL",
                daily_core::Priority::Low => "LOW",
            })
            .size(size_extra::LABEL)
            .font(theme::SANS_BOLD),
        ]
        .spacing(space::XS + 2.0)
        .align_y(Alignment::Center),
    )
    .padding([space::XXS + 1.0, space::SM])
    .style(theme::priority_badge(p))
    .into()
}

/// Horizontal hairline.
pub fn hline<'a>() -> Element<'a, Message> {
    container(iced::widget::space())
        .width(Length::Fill)
        .height(Length::Fixed(1.0))
        .style(theme::divider)
        .into()
}

/// A designed empty state: ringed glyph, title, explanation, optional command.
pub fn empty_state<'a>(
    glyph: &'a str,
    accent: iced::Color,
    title: &'a str,
    body: &'a str,
    command: Option<&'a str>,
) -> Element<'a, Message> {
    let mut c = column![
        container(text(glyph).size(size::HEADLINE).color(accent))
            .center_x(Length::Fixed(72.0))
            .center_y(Length::Fixed(72.0))
            .style(theme::emblem(accent)),
        iced::widget::space().height(space::SM),
        text(title).size(size::TITLE).font(theme::SANS_SEMIBOLD),
        text(body)
            .size(size::SMALL)
            .color(color::TEXT_MUTED)
            .align_x(Alignment::Center),
    ]
    .spacing(space::SM)
    .max_width(380.0)
    .align_x(Alignment::Center);
    if let Some(cmd) = command {
        c = c.push(
            container(mono(cmd).size(size::SMALL))
                .padding([space::SM, space::MD])
                .style(theme::code),
        );
    }
    container(c).center(Length::Fill).into()
}

#[cfg(test)]
mod tests {
    use super::initials;

    #[test]
    fn initials_from_names() {
        assert_eq!(initials("Maya Chen"), "MC");
        assert_eq!(initials("billing"), "B");
        assert_eq!(initials("  "), "?");
        assert_eq!(initials("anna-lena berg"), "AL");
    }
}
