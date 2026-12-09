//! Redesigned pages (v0.2.0): Mail and Calendar, plus the small building
//! blocks they share. Styling comes only from `theme`.

pub mod evidence;
pub mod mail_body;

use crate::theme::{self, color, size};
use crate::ui::Message;
use crate::ui::widgets::text;
use iced::widget::{container, responsive};
use iced::{Color, Element, Font, Length};
use std::borrow::Cow;

pub use daily_core::text::decode_entities as dec;

/// Estimated advance of one character, as a fraction of the font size.
/// Inter is proportional; the estimate errs wide so text never overflows.
fn advance(c: char, mono: bool) -> f32 {
    if mono {
        return 0.61;
    }
    match c {
        'i' | 'l' | 'j' | '.' | ',' | '\'' | ':' | ';' | '|' | '!' | 'I' => 0.30,
        ' ' | 'f' | 't' | 'r' | '(' | ')' | '[' | ']' | '-' | '/' => 0.38,
        'm' | 'w' | 'M' | 'W' | '@' => 0.88,
        'A'..='Z' | '0'..='9' | '#' | '&' | '%' => 0.68,
        _ if c.is_ascii() => 0.53,
        _ => 0.72,
    }
}

/// `s` cut to fit `max_w` px at `size` (single line), ending in "…" when cut.
pub fn ellipsize(s: &str, max_w: f32, size: f32, font: Font) -> Cow<'_, str> {
    let mono = font.family == theme::MONO.get().family;
    let bold = matches!(
        font.weight,
        iced::font::Weight::Semibold
            | iced::font::Weight::Bold
            | iced::font::Weight::ExtraBold
            | iced::font::Weight::Black
    );
    let scale = size * if bold { 1.03 } else { 1.0 };
    let ell = 0.8 * scale;
    let mut w = 0.0;
    let mut cut = None;
    for (i, c) in s.char_indices() {
        let c = if c == '\n' { ' ' } else { c };
        w += advance(c, mono) * scale;
        if cut.is_none() && w + ell > max_w {
            cut = Some(i);
        }
        if w > max_w {
            let end = cut.unwrap_or(i);
            let mut out = s[..end].trim_end().replace('\n', " ");
            out.push('…');
            return Cow::Owned(out);
        }
    }
    if s.contains('\n') {
        Cow::Owned(s.replace('\n', " "))
    } else {
        Cow::Borrowed(s)
    }
}

/// One line of text that fills the available width and ends in an ellipsis
/// instead of being clipped. HTML entities are decoded.
pub fn fit<'a>(s: &'a str, size: f32, font: Font, color: Color) -> Element<'a, Message> {
    container(responsive(move |avail| {
        let d = dec(s);
        let t = match d {
            Cow::Borrowed(b) => ellipsize(b, avail.width, size, font).into_owned(),
            Cow::Owned(o) => ellipsize(&o, avail.width, size, font).into_owned(),
        };
        text(t)
            .size(size)
            .font(font)
            .color(color)
            .wrapping(text::Wrapping::None)
            .into()
    }))
    .width(Length::Fill)
    .height(Length::Fixed((size * 1.3).ceil()))
    .clip(true)
    .into()
}

/// Small-caps section label ("WHY IT MATTERS").
pub fn label<'a>(s: &'a str) -> text::Text<'a> {
    text(s)
        .size(size::SMALL)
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

/// Initials disc (neutral).
pub fn avatar<'a>(name: &str, d: f32) -> Element<'a, Message> {
    container(
        text(initials(name))
            .size(size::SMALL)
            .font(theme::SANS_SEMIBOLD),
    )
    .center_x(Length::Fixed(d))
    .center_y(Length::Fixed(d))
    .style(theme::avatar(color::TEXT_MUTED.get()))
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

    #[test]
    fn ellipsize_cuts_long_text_only() {
        use super::ellipsize;
        use crate::theme;
        assert_eq!(ellipsize("short", 400.0, 14.0, theme::SANS.get()), "short");
        let long = "A very long subject line that cannot possibly fit in this narrow column";
        let e = ellipsize(long, 120.0, 14.0, theme::SANS.get());
        assert!(e.ends_with('…') && e.chars().count() < long.chars().count());
        assert_eq!(ellipsize("a\nb", 400.0, 14.0, theme::SANS.get()), "a b");
        // Mono: 10 chars at 10 px ≈ 61 px.
        assert_eq!(
            ellipsize("0123456789", 62.0, 10.0, theme::MONO.get()),
            "0123456789"
        );
        assert!(ellipsize("0123456789", 40.0, 10.0, theme::MONO.get()).ends_with('…'));
    }
}
