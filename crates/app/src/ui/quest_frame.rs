//! Quest look for Settings, onboarding and empty states (v0.9.0, opt-in).
//!
//! Everything here is drawn with flat fills and strokes (no image, no
//! gradient): the window frame is dark stone with a grey bevel made of two
//! nested hairlines (light outside, dark inside), a darker title plate with the
//! title in gold, and a parchment page whose edge darkens in a few low-alpha
//! rings (a stepped vignette). Classic never reaches this module's frames:
//! every helper returns today's Classic element unchanged when
//! `theme::quest()` is false.

use super::Message;
use super::widgets::label;
use crate::theme::{self, alpha, quest as q, size, space};
use iced::widget::{column, container, text};
use iced::{Background, Border, Color, Element, Length};

/// Rings of the stepped parchment vignette, outermost first (width, alpha).
pub const VIGNETTE_RINGS: [(f32, f32); 3] = [(3.0, 0.32), (4.0, 0.16), (6.0, 0.07)];

fn ring(c: Color, w: f32) -> Border {
    Border {
        color: c,
        width: w,
        radius: 0.0.into(),
    }
}

/// The outer stone plate: dark stone, light bevel edge.
pub fn stone_style(_: &iced::Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(q::STONE)),
        border: ring(q::BEVEL_LIGHT, 1.0),
        text_color: Some(q::GOLD),
        ..Default::default()
    }
}

/// The inner bevel: the dark edge just inside the light one.
pub fn bevel_dark_style(_: &iced::Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(q::STONE_LIGHT)),
        border: ring(q::BEVEL_DARK, 1.0),
        ..Default::default()
    }
}

/// The title plate: darker stone, gold-trimmed bottom edge look.
pub fn banner_style(_: &iced::Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(q::STONE)),
        border: ring(q::GOLD_TRIM_DARK, 1.0),
        text_color: Some(q::GOLD),
        ..Default::default()
    }
}

/// One ring of the parchment vignette (`i` from the outside in).
pub fn vignette_style(i: usize) -> impl Fn(&iced::Theme) -> container::Style {
    let (w, a) = VIGNETTE_RINGS[i.min(VIGNETTE_RINGS.len() - 1)];
    move |_| container::Style {
        background: Some(Background::Color(if i + 1 == VIGNETTE_RINGS.len() {
            q::PARCHMENT
        } else {
            q::PARCHMENT_EDGE
        })),
        border: ring(alpha(q::VIGNETTE, a), w),
        text_color: Some(q::INK),
        ..Default::default()
    }
}

/// The stone backdrop behind a framed window (first run). Classic keeps the
/// plain app background.
pub fn backdrop(t: &iced::Theme) -> container::Style {
    if theme::quest() {
        container::Style {
            background: Some(Background::Color(q::STONE)),
            text_color: Some(q::INK),
            ..Default::default()
        }
    } else {
        theme::app_bg(t)
    }
}

/// A parchment page in a stone frame with a gold title banner. Quest only;
/// Classic returns `body` as it is.
pub fn window<'a>(
    title: &'a str,
    body: impl Into<Element<'a, Message>>,
    width: f32,
) -> Element<'a, Message> {
    let body = body.into();
    if !theme::quest() {
        return body;
    }
    let banner = container(
        text(title)
            .size(size::PAGE)
            .font(theme::HEADING)
            .color(q::GOLD),
    )
    .padding([space::SM, space::XL])
    .center_x(Length::Fill)
    .style(banner_style);
    // Parchment, darkening towards the edge in a few flat rings.
    let mut page: Element<'a, Message> = container(body)
        .padding([space::XXL, space::XXL])
        .width(Length::Fill)
        .style(vignette_style(VIGNETTE_RINGS.len() - 1))
        .into();
    for i in (0..VIGNETTE_RINGS.len() - 1).rev() {
        page = container(page)
            .padding(VIGNETTE_RINGS[i].0)
            .width(Length::Fill)
            .style(vignette_style(i))
            .into();
    }
    let inner = container(column![banner, page].spacing(space::SM))
        .padding(space::SM)
        .width(Length::Fill)
        .style(bevel_dark_style);
    container(inner)
        .padding(2.0)
        .width(Length::Fixed(width))
        .style(stone_style)
        .into()
}

/// A section title: Classic the small-caps label (unchanged); Quest a
/// red-brown display-serif heading.
pub fn section_title<'a>(s: &'a str) -> Element<'a, Message> {
    if theme::quest() {
        text(s)
            .size(size::BODY)
            .font(theme::HEADING)
            .color(q::HEADING)
            .into()
    } else {
        label(s).into()
    }
}

/// A thin gold rule under a Quest section title (nothing in Classic).
pub fn rule<'a>() -> Option<Element<'a, Message>> {
    theme::quest().then(|| {
        container(iced::widget::Space::new())
            .height(Length::Fixed(1.0))
            .width(Length::Fill)
            .style(|_: &iced::Theme| container::Style {
                background: Some(Background::Color(alpha(q::GOLD_TRIM, 0.7))),
                ..Default::default()
            })
            .into()
    })
}

/// An empty-state title: Classic semibold body text (unchanged); Quest a
/// red-brown display-serif heading.
pub fn empty_title<'a>(s: &'a str) -> Element<'a, Message> {
    if theme::quest() {
        text(s)
            .size(size::PAGE)
            .font(theme::HEADING)
            .color(q::HEADING)
            .into()
    } else {
        text(s).size(size::BODY).font(theme::SANS_SEMIBOLD).into()
    }
}

/// Body text: the readable serif in Quest, Classic's default face (Inter,
/// identical to no font at all).
pub fn body<'a>(s: impl text::IntoFragment<'a>) -> text::Text<'a> {
    text(s).font(theme::SANS)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Kind;

    fn bg(s: container::Style) -> Option<Color> {
        match s.background {
            Some(Background::Color(c)) => Some(c),
            _ => None,
        }
    }

    #[test]
    fn frame_colours_follow_the_spec() {
        let t = theme::theme();
        assert_eq!(bg(stone_style(&t)), Some(q::STONE));
        assert_eq!(stone_style(&t).border.color, q::BEVEL_LIGHT);
        assert_eq!(bevel_dark_style(&t).border.color, q::BEVEL_DARK);
        assert_eq!(banner_style(&t).text_color, Some(q::GOLD));
        // The vignette darkens outward: the centre is parchment, the rings the
        // warmer edge, and the outer ring is the strongest.
        assert_eq!(bg(vignette_style(2)(&t)), Some(q::PARCHMENT));
        assert_eq!(bg(vignette_style(0)(&t)), Some(q::PARCHMENT_EDGE));
        let a: Vec<f32> = (0..3)
            .map(|i| vignette_style(i)(&t).border.color.a)
            .collect();
        assert!(a[0] > a[1] && a[1] > a[2], "{a:?}");
    }

    #[test]
    fn classic_backdrop_is_the_app_background_and_quest_is_stone() {
        let t = theme::theme();
        theme::set_kind(Kind::Classic);
        assert_eq!(bg(backdrop(&t)), bg(theme::app_bg(&t)));
        assert!(rule().is_none());
        theme::set_kind(Kind::Quest);
        assert_eq!(bg(backdrop(&t)), Some(q::STONE));
        assert!(rule().is_some());
        theme::set_kind(Kind::Classic);
    }

    #[test]
    fn body_face_is_default_in_classic_and_serif_in_quest() {
        theme::set_kind(Kind::Classic);
        assert_eq!(theme::SANS.get(), theme::DEFAULT_FONT);
        theme::set_kind(Kind::Quest);
        assert_ne!(theme::SANS.get(), theme::DEFAULT_FONT);
        theme::set_kind(Kind::Classic);
    }
}
