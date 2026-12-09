//! The component kit every page builds from. Styling comes only from `theme`;
//! motion only from `crate::motion`. Pages should not need raw containers
//! with custom styles: reach for these first, add a helper here if missing.
//!
//! - Text: [`mono`] (numbers, times, counts, shortcuts), [`muted`], [`faint`],
//!   [`label`] (small-caps section label), [`line`] (single line, clipped).
//! - Surfaces: [`panel`] (gradient-edged card), [`section`] (panel with a
//!   label header and an optional action), [`card`]/[`card_with`] (titled
//!   panels), [`inset`].
//! - Accents: [`dot`] (status dot), [`pill`] (badge), [`stat`] (big
//!   mono number with an accent underline), [`keys`] (key caps), [`ci_dot`].
//! - Actions: [`primary`], [`ghost`], [`link`], [`ai_button`].
//! - Lists: [`item_row`], [`rows`], [`empty`], [`skeleton_rows`].
//! - Layout: [`divider_h`], [`divider_v`], [`page_title`].

#![allow(dead_code)] // design-system kit: pages adopt it progressively

use super::Message;
use crate::theme::{self, color, layout, size, space};
use iced::widget::{Column, Space, button, column, container, row};

/// iced's `text` module (`text::Wrapping`, `text::Text` …), next to [`text`].
pub mod text {
    pub use iced::widget::text::*;
}

/// `iced::widget::text` in the look's body face and size: Classic Inter at
/// 14 (the app's defaults, so Classic is unchanged), Quest the body serif at
/// its larger size. Views
/// import this one (`use crate::ui::widgets::text`), not iced's.
pub fn text<'a>(s: impl text::IntoFragment<'a>) -> text::Text<'a> {
    iced::widget::text(s).font(theme::SANS).size(size::BODY)
}
use iced::{Alignment, Color, Element, Length};

// --- Text ---------------------------------------------------------------------

pub fn mono<'a>(s: impl text::IntoFragment<'a>) -> text::Text<'a> {
    text(s).font(theme::MONO)
}

pub fn muted<'a>(s: impl text::IntoFragment<'a>) -> text::Text<'a> {
    text(s).size(size::HELPER).color(color::TEXT_MUTED)
}

pub fn faint<'a>(s: impl text::IntoFragment<'a>) -> text::Text<'a> {
    text(s).size(size::HELPER).color(color::TEXT_FAINT)
}

/// Small-caps section label ("TODAY IN BRIEF"). Pass the text in capitals.
pub fn label<'a>(s: impl text::IntoFragment<'a>) -> text::Text<'a> {
    if theme::quest() {
        // Quest: section headings in the title face, larger, heading ink.
        return text(s)
            .size(size::LABEL_QUEST)
            .font(theme::HEADING)
            .color(color::HEADING);
    }
    text(s)
        .size(size::SMALL)
        .font(theme::SANS_SEMIBOLD)
        .color(color::TEXT_FAINT)
}

// --- Fitting text (layout rules: single line = ellipsis, multi-line = clamp) -------

/// Average glyph advance as a share of the font size (conservative, so an
/// estimate errs toward an earlier ellipsis, never toward overflow).
pub const ADVANCE_SANS: f32 = 0.56;
const ADVANCE_MONO: f32 = 0.62;
/// Line height as a share of the font size.
pub const LINE: f32 = 1.35;

/// Cut `s` to at most `max` chars, ending in "…" when cut (on a word
/// boundary when one is near).
pub fn ellipsize(s: &str, max: usize) -> std::borrow::Cow<'_, str> {
    let max = max.max(1);
    if s.chars().count() <= max {
        return std::borrow::Cow::Borrowed(s);
    }
    let cut: String = s.chars().take(max.saturating_sub(1)).collect();
    let trimmed = match cut.rfind(' ') {
        Some(i) if i + 12 >= cut.len() && i > 0 => &cut[..i],
        _ => cut.as_str(),
    };
    std::borrow::Cow::Owned(format!(
        "{}…",
        trimmed.trim_end_matches([' ', ',', '.', ';', ':', '-'])
    ))
}

pub fn chars_for(width: f32, size: f32, mono: bool) -> usize {
    let adv = size * if mono { ADVANCE_MONO } else { ADVANCE_SANS };
    ((width / adv).floor() as usize).max(1)
}

/// One line of text filling the available width; ends in "…" when it does
/// not fit. Height is one line.
pub fn fit<'a>(s: &'a str, size: f32, font: iced::Font, c: Color) -> Element<'a, Message> {
    let mono = font == theme::MONO.get() || font == theme::MONO_BOLD.get();
    container(
        iced::widget::responsive(move |area| {
            text(ellipsize(s, chars_for(area.width, size, mono)).into_owned())
                .size(size)
                .font(font)
                .color(c)
                .wrapping(text::Wrapping::None)
                .into()
        })
        .height(Length::Fixed((size * LINE).ceil())),
    )
    .width(Length::Fill)
    .clip(true)
    .into()
}

/// [`fit`] with a strike-through drawn to `p` (0..=1) over the shown
/// (possibly shortened) text only, not the free space after it.
pub fn fit_struck<'a>(
    s: &'a str,
    size: f32,
    c: Color,
    p: f32,
    line: Color,
) -> Element<'a, Message> {
    container(
        iced::widget::responsive(move |area| {
            let t = text(ellipsize(s, chars_for(area.width, size, false)).into_owned())
                .size(size)
                .color(c)
                .wrapping(text::Wrapping::None);
            row![
                super::anim::strike(t, p, line),
                Space::new().width(Length::Fill)
            ]
            .into()
        })
        .height(Length::Fixed((size * LINE).ceil())),
    )
    .width(Length::Fill)
    .clip(true)
    .into()
}

/// [`fit`] for an owned string (computed labels).
pub fn fit_owned<'a>(s: String, size: f32, c: Color) -> Element<'a, Message> {
    container(
        iced::widget::responsive(move |area| {
            text(ellipsize(&s, chars_for(area.width, size, false)).into_owned())
                .size(size)
                .color(c)
                .wrapping(text::Wrapping::None)
                .into()
        })
        .height(Length::Fixed((size * LINE).ceil())),
    )
    .width(Length::Fill)
    .clip(true)
    .into()
}

/// Up to `lines` lines of wrapped text, the last ending in "…" when cut.
pub fn clamp<'a>(s: &'a str, size: f32, c: Color, lines: usize) -> Element<'a, Message> {
    clamp_in(s, size, theme::SANS.get(), c, lines)
}

/// [`clamp`] in `font` (titles: semibold at body size).
pub fn clamp_in<'a>(
    s: &'a str,
    size: f32,
    font: iced::Font,
    c: Color,
    lines: usize,
) -> Element<'a, Message> {
    let h = (size * LINE * lines as f32).ceil();
    container(
        iced::widget::responsive(move |area| {
            // Wrapping loses up to ~15 % per line to word breaks.
            let per_line = (chars_for(area.width, size, false) as f32 * 0.85) as usize;
            let t = ellipsize(s, per_line * lines).into_owned();
            text(t)
                .size(size)
                .font(font)
                .color(c)
                .line_height(LINE)
                .into()
        })
        .height(Length::Shrink),
    )
    .width(Length::Fill)
    .max_height(h)
    .clip(true)
    .into()
}

/// One line, clipped instead of wrapped (fixed-height rows).
pub fn line<'a>(s: impl text::IntoFragment<'a>) -> text::Text<'a> {
    text(s).wrapping(text::Wrapping::None)
}

// --- Surfaces --------------------------------------------------------------------

/// The standard card: surface with the violet->magenta->cyan gradient edge.
pub fn panel<'a>(content: impl Into<Element<'a, Message>>) -> container::Container<'a, Message> {
    container(
        container(content)
            .padding(space::XL)
            .width(Length::Fill)
            .style(theme::panel_body),
    )
    .padding(layout::EDGE)
    .width(Length::Fill)
    .style(theme::panel_edge)
}

/// A panel with a small-caps label, an optional right-aligned action and a body.
pub fn section<'a>(
    title: &'a str,
    action: Option<Element<'a, Message>>,
    body: impl Into<Element<'a, Message>>,
) -> container::Container<'a, Message> {
    let mut head = row![label(title)].align_y(Alignment::Center);
    if let Some(a) = action {
        head = head.push(Space::new().width(Length::Fill)).push(a);
    }
    panel(column![head, body.into()].spacing(space::LG))
}

pub fn card<'a>(title: &'a str, body: Element<'a, Message>) -> Element<'a, Message> {
    card_with(title, None, body)
}

/// A titled panel; with `on_title`, a "View all" link navigates to the full page.
pub fn card_with<'a>(
    title: &'a str,
    on_title: Option<Message>,
    body: Element<'a, Message>,
) -> Element<'a, Message> {
    section(title, on_title.map(|m| link("View all  →", m)), body).into()
}

pub fn inset<'a>(content: impl Into<Element<'a, Message>>) -> container::Container<'a, Message> {
    container(content)
        .padding(space::LG)
        .width(Length::Fill)
        .style(theme::inset)
}

// --- Accents -------------------------------------------------------------------------

/// A flat status dot.
pub fn dot<'a>(c: Color) -> Element<'a, Message> {
    container(Space::new())
        .width(Length::Fixed(layout::DOT))
        .height(Length::Fixed(layout::DOT))
        .style(theme::status_dot(c, true))
        .into()
}

/// CI state as a dot.
pub fn ci_dot<'a>(ci: &daily_core::CiState) -> Element<'a, Message> {
    use daily_core::CiState;
    match ci {
        CiState::Passing => dot(color::OK.get()),
        CiState::Failing => dot(color::URGENT.get()),
        CiState::Pending => dot(color::ACCENT.get()),
        CiState::None => container(Space::new())
            .width(Length::Fixed(layout::DOT))
            .height(Length::Fixed(layout::DOT))
            .style(theme::status_dot(color::TEXT_FAINT.get(), false))
            .into(),
    }
}

pub fn pill<'a>(label: &'a str, c: Color) -> Element<'a, Message> {
    container(text(label).size(size::SMALL).font(theme::SANS_SEMIBOLD))
        .padding([space::XXS, space::SM])
        .style(theme::pill(c))
        .into()
}

/// A big stat: mono number, flat accent underline, small label.
pub fn stat<'a>(value: String, label_text: &'a str, accent: Color) -> Element<'a, Message> {
    column![
        mono(value)
            .size(size::PAGE)
            .font(theme::MONO_BOLD)
            .color(accent),
        container(Space::new())
            .width(Length::Fixed(layout::STAT_BAR_W))
            .height(Length::Fixed(layout::STAT_BAR_H))
            .style(theme::accent_bar(accent)),
        fit(
            label_text,
            size::SMALL.get(),
            theme::SANS.get(),
            color::TEXT_MUTED.get()
        ),
    ]
    .spacing(space::SM)
    .into()
}

/// Key caps: "g o" → [g] [o].
pub fn keys<'a>(combo: &'a str) -> Element<'a, Message> {
    let mut r = row![].spacing(space::XXS);
    for k in combo.split(' ').filter(|k| !k.is_empty()) {
        r = r.push(
            container(mono(k).size(size::SMALL).color(color::TEXT_MUTED))
                .padding([0.0, space::XS])
                .style(theme::kbd),
        );
    }
    r.into()
}

// --- Actions ---------------------------------------------------------------------------

pub fn primary<'a>(label_text: &'a str, on_press: Option<Message>) -> Element<'a, Message> {
    button(text(label_text).size(size::BODY).font(theme::SANS_SEMIBOLD))
        .padding([space::SM, space::LG])
        .style(theme::button_primary)
        .on_press_maybe(on_press)
        .into()
}

pub fn ghost<'a>(label_text: &'a str, on_press: Option<Message>) -> Element<'a, Message> {
    button(text(label_text).size(size::SMALL))
        .padding([space::XS + space::XXS, space::MD])
        .style(theme::button_ghost)
        .on_press_maybe(on_press)
        .into()
}

pub fn link<'a>(label_text: &'a str, on_press: Message) -> Element<'a, Message> {
    button(
        text(label_text)
            .size(size::SMALL)
            .font(theme::SANS_SEMIBOLD),
    )
    .padding(0)
    .style(theme::button_link)
    .on_press(on_press)
    .into()
}

/// The "Let AI fix it" call to action.
pub fn ai_button<'a>(on_press: Message) -> Element<'a, Message> {
    button(
        row![
            text("Let AI fix it")
                .size(size::SMALL)
                .font(theme::SANS_SEMIBOLD)
        ]
        .spacing(space::XS)
        .align_y(Alignment::Center),
    )
    .padding([space::XS + space::XXS, space::MD])
    .style(theme::button_primary)
    .on_press(on_press)
    .into()
}

// --- Lists ------------------------------------------------------------------------------

pub fn empty<'a>(s: &'a str) -> Element<'a, Message> {
    container(muted(s))
        .padding([space::LG, 0.0])
        .width(Length::Fill)
        .into()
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
            line(title).size(size::BODY).font(theme::SANS_SEMIBOLD),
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
        .padding([space::SM, space::MD])
        .style(theme::row_item(selected))
        .on_press(on_press)
        .into()
}

pub fn rows<'a>(items: impl IntoIterator<Item = Element<'a, Message>>) -> Element<'a, Message> {
    Column::with_children(items).spacing(space::XXS).into()
}

/// Shimmer placeholders: only where data is truly missing (never over cache).
pub fn skeleton_rows<'a>(n: usize) -> Element<'a, Message> {
    let bar = |w: f32, h: f32| {
        container(Space::new())
            .width(Length::FillPortion((w * 100.0) as u16))
            .height(Length::Fixed(h))
            .style(theme::skeleton)
    };
    Column::with_children((0..n).map(|i| {
        let w = [0.9, 0.7, 0.8, 0.6][i % 4];
        row![
            container(Space::new())
                .width(Length::Fixed(layout::LEAD - space::LG))
                .height(Length::Fixed(size::SMALL.get()))
                .style(theme::skeleton),
            column![
                row![
                    bar(w, size::BODY.get()),
                    Space::new().width(Length::FillPortion(((1.0 - w) * 100.0) as u16))
                ],
                row![
                    bar(w * 0.6, size::SMALL.get()),
                    Space::new().width(Length::FillPortion(((1.0 - w * 0.6) * 100.0) as u16))
                ],
            ]
            .spacing(space::SM)
            .width(Length::Fill),
        ]
        .spacing(space::LG)
        .padding([space::SM, space::MD])
        .into()
    }))
    .spacing(space::SM)
    .into()
}

// --- Layout -------------------------------------------------------------------------------

pub fn divider_h<'a>() -> Element<'a, Message> {
    container(Space::new())
        .width(Length::Fill)
        .height(Length::Fixed(1.0))
        .style(theme::divider)
        .into()
}

pub fn divider_v<'a>() -> Element<'a, Message> {
    container(Space::new())
        .width(Length::Fixed(1.0))
        .height(Length::Fill)
        .style(theme::divider)
        .into()
}

/// A page title block for pages that draw their own header.
pub fn page_title<'a>(title: &'a str, sub: &'a str) -> Element<'a, Message> {
    column![
        text(title)
            .size(size::PAGE)
            .font(theme::HEADING)
            .color(theme::color::HEADING),
        muted(sub)
    ]
    .spacing(space::XS)
    .into()
}
