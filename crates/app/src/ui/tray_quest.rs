//! The Activity panel and its top-bar pill in the Quest look (v0.9.0, opt-in).
//! Owner: dd-cal. Classic never calls this file, so it stays pixel-identical.
//!
//! Same content and structure as Classic; only the dress changes:
//! - a dark stone frame with a grey bevel (dark outer rim, light inner line);
//! - a darker title plate with "Activity" in gold, in the heading serif;
//! - a parchment page with a darker vignette towards its edges, drawn here
//!   procedurally (concentric strokes on a canvas, no image, no gradient);
//! - section headings in the heading serif with a thin red-brown rule;
//! - rows: hover and expanded are parchment tones with a brown trim, the
//!   keyboard focus a red-brown ring; the right-click menu a parchment card;
//! - the pill is a parchment plate, its count a red plate with gold digits.
//!
//! Every colour comes from `theme::quest` / the theme tokens.

use super::Message;
use crate::theme::{self, alpha, color, mix, quest as q, quest_style as qs, size, space, stroke};
use iced::widget::canvas::{self, Frame, Geometry, Path, Stroke};
use iced::widget::{Space, button, column, container, row, stack, text};
use iced::{
    Alignment, Background, Border, Color, Element, Length, Rectangle, Renderer, Shadow, Theme,
    mouse,
};

/// Width of the stone frame around the parchment.
pub const FRAME: f32 = 6.0;
/// How far the vignette reaches in from each edge (share of the shorter side).
const VIGNETTE_REACH: f32 = 0.16;
/// Strokes the vignette is built from (more = smoother).
const VIGNETTE_STEPS: u16 = 18;
/// Opacity of the darkest (outermost) vignette stroke.
const VIGNETTE_ALPHA: f32 = 0.30;
/// How far the outermost band goes toward the parchment's torn rim (v0.9.1:
/// the sampled rim is a dark brown, so a part of it, keeping text readable).
const EDGE_STRENGTH: f32 = 0.3;

fn edge(c: Color, w: f32) -> Border {
    Border {
        color: c,
        width: w,
        radius: qs::R.into(),
    }
}

// ---------------------------------------------------------------------------
// Frame
// ---------------------------------------------------------------------------

/// The outer rim of the bevel: darkest stone.
pub fn rim(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(q::BEVEL_DARK)),
        border: edge(q::BEVEL_DARK, stroke::HAIRLINE),
        ..Default::default()
    }
}

/// The stone frame with the light inner bevel line.
pub fn stone(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(q::STONE)),
        border: edge(q::BEVEL_LIGHT, stroke::HAIRLINE),
        text_color: Some(color::TEXT.stone),
        ..Default::default()
    }
}

/// The title plate: darker than the frame, a lighter stone trim.
pub fn banner(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(mix(q::STONE, q::BEVEL_DARK, 0.55))),
        border: edge(q::STONE_LIGHT, stroke::HAIRLINE),
        text_color: Some(q::GOLD),
        ..Default::default()
    }
}

/// The parchment page (its centre tone; the vignette darkens the edges).
pub fn parchment(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(q::PARCHMENT)),
        border: edge(q::BEVEL_DARK, stroke::HAIRLINE),
        text_color: Some(color::TEXT.quest),
        ..Default::default()
    }
}

/// The vignette: `VIGNETTE_STEPS` rectangle outlines from the rim inwards,
/// each one band wide, fading from the parchment edge tone (with the darker
/// rim colour on top) to nothing.
struct Vignette;

#[cfg(test)]
/// The vignette band under a point `inset` px in from the nearest edge of a
/// page whose shorter side is `short` (`None` = past the vignette).
pub fn band_at(inset: f32, short: f32) -> Option<u16> {
    let w = short * VIGNETTE_REACH / f32::from(VIGNETTE_STEPS);
    let i = (inset / w).floor();
    (w > 0.0 && i < f32::from(VIGNETTE_STEPS)).then_some(i as u16)
}

/// Colour of vignette band `i` (0 = outermost) of `n`.
pub fn vignette_band(i: u16, n: u16) -> Color {
    let t = 1.0 - f32::from(i) / f32::from(n.max(1));
    let edge_tone = alpha(q::PARCHMENT_EDGE, t.powf(1.6) * EDGE_STRENGTH);
    let rim_tone = VIGNETTE_ALPHA * t.powi(3);
    // Composite the rim colour over the edge tone (both on parchment).
    let a = edge_tone.a + rim_tone * (1.0 - edge_tone.a);
    if a <= 0.0 {
        return Color::TRANSPARENT;
    }
    let c = mix(q::PARCHMENT_EDGE, q::VIGNETTE, rim_tone / a);
    alpha(c, a)
}

impl canvas::Program<Message> for Vignette {
    type State = ();

    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut f = Frame::new(renderer, bounds.size());
        let reach = bounds.width.min(bounds.height) * VIGNETTE_REACH;
        let w = reach / f32::from(VIGNETTE_STEPS);
        for i in 0..VIGNETTE_STEPS {
            let inset = w * (f32::from(i) + 0.5);
            let size = iced::Size::new(bounds.width - 2.0 * inset, bounds.height - 2.0 * inset);
            if size.width <= 0.0 || size.height <= 0.0 {
                break;
            }
            let rect = Path::rectangle(iced::Point::new(inset, inset), size);
            f.stroke(
                &rect,
                Stroke::default()
                    .with_color(vignette_band(i, VIGNETTE_STEPS))
                    .with_width(w),
            );
        }
        vec![f.into_geometry()]
    }
}

/// The whole panel: stone frame, gold title plate, vignetted parchment with
/// `body` on it. `width` is the panel's fixed width.
pub fn frame<'a>(title: &'a str, body: Element<'a, Message>, width: f32) -> Element<'a, Message> {
    let plate = container(
        text(title)
            .size(size::PAGE)
            .font(theme::HEADING)
            .color(q::GOLD),
    )
    .width(Length::Fill)
    .center_x(Length::Fill)
    .padding([space::SM, space::LG])
    .style(banner);
    let page = container(stack![
        canvas::Canvas::new(Vignette)
            .width(Length::Fill)
            .height(Length::Fill),
        body,
    ])
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(stroke::HAIRLINE)
    .style(parchment);
    container(
        container(column![plate, page].spacing(FRAME))
            .padding(FRAME)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(stone),
    )
    .padding(stroke::HAIRLINE)
    .width(Length::Fixed(width))
    .height(Length::Fill)
    .style(rim)
    .into()
}

// ---------------------------------------------------------------------------
// Sections and rows
// ---------------------------------------------------------------------------

/// How far state colours are deepened toward the ink for text on parchment.
const INK_SHARE: f32 = 0.35;

/// A state colour (needs you / running / failed) as text on the vignetted
/// parchment: the same hue, deepened toward the ink so it keeps AA contrast
/// near the edges too.
pub fn ink(c: Color) -> Color {
    mix(c, q::INK, INK_SHARE)
}

/// A group heading: the label in the heading serif in its state colour, the
/// count beside it, and a thin rule under both.
pub fn section<'a>(label: &'a str, n: usize, c: Color) -> Element<'a, Message> {
    column![
        row![
            text(label)
                .size(size::SMALL)
                .font(theme::HEADING)
                .color(ink(c)),
            text(n.to_string())
                .size(size::SMALL)
                .font(theme::MONO)
                .color(color::TEXT_MUTED.quest),
        ]
        .spacing(space::SM)
        .align_y(Alignment::Center),
        container(Space::new())
            .width(Length::Fill)
            .height(Length::Fixed(stroke::HAIRLINE))
            .style(rule),
    ]
    .spacing(space::XS)
    .into()
}

fn rule(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(alpha(q::HEADING_DEEP, 0.35))),
        ..Default::default()
    }
}

/// Row tones on parchment: (hovered, expanded) fills.
pub const ROW_HOVER: Color = Color {
    a: 0.08,
    ..q::VIGNETTE
};
// v0.9.1: lighter shades on the darker sampled parchment (text stays AA).
pub const ROW_OPEN: Color = Color {
    a: 0.12,
    ..q::VIGNETTE
};

/// A request row: clear at rest, a parchment shade with a brown trim on
/// hover, a deeper shade with a red-brown trim while expanded.
pub fn row_item(expanded: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let (bg, trim) = if expanded {
            (ROW_OPEN, alpha(q::HEADING_DEEP, 0.55))
        } else if hovered {
            (ROW_HOVER, alpha(q::HEADING_DEEP, 0.30))
        } else {
            (Color::TRANSPARENT, Color::TRANSPARENT)
        };
        button::Style {
            background: Some(Background::Color(bg)),
            text_color: color::TEXT.quest,
            border: edge(trim, stroke::HAIRLINE),
            shadow: Shadow::default(),
            snap: true,
        }
    }
}

/// Keyboard focus on a row: a red-brown ring (gold is too pale on parchment).
pub fn focus_ring(_: &Theme) -> container::Style {
    container::Style {
        border: edge(q::HEADING, stroke::CONTROL),
        ..Default::default()
    }
}

/// The right-click menu: a parchment card.
pub fn menu(_: &Theme) -> container::Style {
    qs::card()
}

// ---------------------------------------------------------------------------
// The top-bar pill
// ---------------------------------------------------------------------------

/// The pill: a parchment plate (the secondary button), its trim red-brown
/// while something runs or needs the user.
pub fn pill(hot: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |_, status| {
        let mut s = qs::button_ghost(status);
        if hot && status != button::Status::Disabled {
            s.border = edge(q::HEADING, stroke::HAIRLINE);
        }
        s
    }
}

/// The top-bar pill's text on its parchment plate (v0.10.4): crisp ink.
/// The bar around it is stone, whose light stone colours would vanish on
/// the plate, so the parchment values are used directly: body and muted
/// text as they are, state colours (needs you, failed) inked.
pub fn pill_ink(c: theme::Tok) -> Color {
    if c == color::TEXT || c == color::TEXT_MUTED {
        c.quest
    } else {
        ink(c.quest)
    }
}

/// The badge's digits: gold on its red plate (the stone text-on-accent is
/// dark and vanished into the red).
pub const BADGE_INK: Color = q::GOLD;

/// The unseen count: a red plate with gold digits and a gold trim.
pub fn badge(_: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(q::RED)),
        border: Border {
            color: q::GOLD_TRIM,
            width: stroke::HAIRLINE,
            radius: theme::radius::ROUND.into(),
        },
        text_color: Some(q::GOLD),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lum(c: Color) -> f32 {
        let f = |v: f32| {
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * f(c.r) + 0.7152 * f(c.g) + 0.0722 * f(c.b)
    }

    fn contrast(a: Color, b: Color) -> f32 {
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    /// `top` (with alpha) over the opaque `under`.
    fn over(top: Color, under: Color) -> Color {
        mix(under, Color { a: 1.0, ..top }, top.a)
    }

    /// The darkest place text sits on: rows start `space::XL` in from the
    /// page edge (the panel's content padding), so the band there, under the
    /// expanded-row shade. The page's shorter side is at most the panel width.
    fn darkest_parchment() -> Color {
        let short = crate::theme::overlay::SIDE_SHEET_W - 2.0 * (FRAME + stroke::HAIRLINE);
        let band = band_at(space::XL, short)
            .map_or(Color::TRANSPARENT, |i| vignette_band(i, VIGNETTE_STEPS));
        over(ROW_OPEN, over(band, q::PARCHMENT))
    }

    #[test]
    fn text_on_parchment_reads_everywhere() {
        let bgs = [q::PARCHMENT, darkest_parchment()];
        // Body, muted text and every section/status colour Activity uses.
        let inks = [
            ("text", color::TEXT.quest, 4.5),
            ("muted", color::TEXT_MUTED.quest, 4.5),
            ("needs you", ink(color::ACCENT.quest), 4.5),
            ("running", ink(color::OK.quest), 4.5),
            ("failed", ink(color::URGENT.quest), 4.5),
            ("heading", q::HEADING, 4.5),
        ];
        for bg in bgs {
            for (name, ink, min) in inks {
                let c = contrast(ink, bg);
                assert!(c >= min, "{name}: {c:.2} < {min} on {bg:?}");
            }
        }
    }

    /// v0.10.4: every top-bar pill state reads on every face of its
    /// parchment plate (idle, hovered, pressed), and the badge digits on red.
    #[test]
    fn pill_states_meet_wcag_aa() {
        let base = color::SURFACE.quest;
        let deep = color::SURFACE_ACTIVE.quest;
        let light = mix(q::PARCHMENT, Color::WHITE, 0.4);
        let plates = [
            ("idle", base),
            ("idle low", deep),
            ("hovered", mix(base, light, 0.4)),
            ("pressed", mix(deep, q::PARCHMENT_EDGE, 0.3)),
        ];
        let states = [
            ("needs you", pill_ink(color::ACCENT)),
            ("running", pill_ink(color::TEXT)),
            ("running glyph", pill_ink(color::TEXT_MUTED)),
            ("failed", pill_ink(color::URGENT)),
            ("quiet", pill_ink(color::TEXT_MUTED)),
        ];
        for (p, bg) in plates {
            for (st, fg) in states {
                let c = contrast(fg, bg);
                assert!(c >= 4.5, "{st} on {p}: {c:.2}");
            }
        }
        let c = contrast(BADGE_INK, q::RED);
        assert!(c >= 4.5, "badge: {c:.2}");
        // The old pill: light stone text on the plate, dark digits on red.
        assert!(contrast(color::ACCENT.stone, base) < 4.5);
        assert!(contrast(color::TEXT_ON_ACCENT.stone, q::RED) < 4.5);
    }

    #[test]
    fn band_lookup() {
        assert_eq!(band_at(0.0, 500.0), Some(0));
        assert_eq!(band_at(500.0, 500.0), None);
        assert!(band_at(space::XL, 500.0).is_some_and(|i| i > 0));
    }

    #[test]
    fn gold_title_and_badge_read() {
        let plate = mix(q::STONE, q::BEVEL_DARK, 0.55);
        assert!(contrast(q::GOLD, plate) >= 7.0);
        assert!(contrast(q::GOLD, q::RED) >= 4.5);
    }

    #[test]
    fn vignette_darkens_towards_the_edge_and_fades_out() {
        let n = VIGNETTE_STEPS;
        let shade = |i| lum(over(vignette_band(i, n), q::PARCHMENT));
        for i in 1..n {
            assert!(
                shade(i - 1) <= shade(i),
                "band {i} darker than the one outside it"
            );
        }
        // v0.9.1: the sampled rim is dark brown; the vignette goes at least
        // halfway there (text near the edge must stay readable).
        assert!(
            shade(0) <= (lum(q::PARCHMENT) + lum(q::PARCHMENT_EDGE)) / 2.0,
            "rim goes at least halfway to the edge tone"
        );
        assert_eq!(vignette_band(n, n), Color::TRANSPARENT);
    }

    #[test]
    fn rows_are_clear_at_rest_and_shaded_on_hover_and_open() {
        let rest = row_item(false)(&Theme::Dark, button::Status::Active);
        let hover = row_item(false)(&Theme::Dark, button::Status::Hovered);
        let open = row_item(true)(&Theme::Dark, button::Status::Active);
        let bg = |s: &button::Style| match s.background {
            Some(Background::Color(c)) => c,
            _ => panic!("solid fill"),
        };
        assert_eq!(bg(&rest).a, 0.0);
        assert!(bg(&hover).a > 0.0 && bg(&open).a > bg(&hover).a);
        assert_eq!(rest.shadow, Shadow::default(), "calm: no shadow");
        assert_eq!(hover.shadow, Shadow::default());
    }

    #[test]
    fn hot_pill_gets_the_red_brown_trim() {
        let cold = pill(false)(&Theme::Dark, button::Status::Active);
        let hot = pill(true)(&Theme::Dark, button::Status::Active);
        assert_eq!(hot.border.color, q::HEADING);
        assert_ne!(cold.border.color, q::HEADING);
    }
}
