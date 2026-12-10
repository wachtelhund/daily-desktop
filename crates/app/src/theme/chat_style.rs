//! The Act / Activity conversation drawer's surfaces (v0.10.4): one per turn,
//! the bottom action dock and the dividers between the three zones (header,
//! conversation, dock). Both looks; flat fills and hairlines, no gradient,
//! no shadow (calm).
//!
//! Classic: your turns are a faint accent tint with an accent hairline, set
//! to the right; the agent's are a neutral raised card across the width. The
//! dock is the panel's raised surface under a hairline.
//! Quest: warm inset parchment (a little darker and warmer than the page)
//! with a fine ink line; yours lean red-brown (heading ink), the agent's
//! umber (the parchment's rim).

use super::{alpha, color, quest as q, radius, stroke, tone};
use iced::widget::container;
use iced::{Background, Border, Color, border};

/// How strongly a Quest turn tints the parchment, and its ink line.
mod quest_tone {
    pub const AGENT_FILL: f32 = 0.16;
    pub const AGENT_EDGE: f32 = 0.55;
    pub const USER_FILL: f32 = 0.10;
    pub const USER_EDGE: f32 = 0.45;
    pub const DOCK_FILL: f32 = 0.20;
    pub const RULE: f32 = 0.55;
}

/// The Quest turns' corner: crisp, like the other Quest insets.
const QUEST_R: f32 = 2.0;

fn style(fill: Color, edge: Color, r: impl Into<border::Radius>) -> container::Style {
    container::Style {
        background: Some(Background::Color(fill)),
        border: Border {
            color: edge,
            width: stroke::HAIRLINE,
            radius: r.into(),
        },
        text_color: Some(color::TEXT.get()),
        ..Default::default()
    }
}

/// One of your turns.
pub fn user_turn() -> container::Style {
    if super::quest() {
        return style(
            alpha(q::HEADING, quest_tone::USER_FILL),
            alpha(q::HEADING, quest_tone::USER_EDGE),
            QUEST_R,
        );
    }
    style(
        alpha(color::ACCENT.get(), tone::FILL),
        alpha(color::ACCENT.get(), tone::EDGE),
        radius::LG,
    )
}

/// One of the agent's turns.
pub fn agent_turn() -> container::Style {
    if super::quest() {
        return style(
            alpha(q::PARCHMENT_EDGE, quest_tone::AGENT_FILL),
            alpha(q::PARCHMENT_EDGE, quest_tone::AGENT_EDGE),
            QUEST_R,
        );
    }
    style(color::SURFACE_2.get(), color::BORDER.get(), radius::LG)
}

/// The bottom action dock (one-tap actions and the composer). Classic: the
/// raised surface, square on top (under the divider), round at the panel's
/// bottom corners. Quest: a warm inset on the parchment.
pub fn dock() -> container::Style {
    if super::quest() {
        return style(
            alpha(q::PARCHMENT_EDGE, quest_tone::DOCK_FILL),
            alpha(q::PARCHMENT_EDGE, quest_tone::AGENT_EDGE),
            QUEST_R,
        );
    }
    container::Style {
        background: Some(Background::Color(color::SURFACE.get())),
        border: Border {
            radius: border::bottom(radius::LG),
            ..Default::default()
        },
        ..Default::default()
    }
}

/// The composer's text width (px) in the drawer, for fitting its
/// placeholder: the side sheet less the dock's and the box's padding and the
/// Send button (Quest: the frame and a wider Send). Conservative.
pub fn composer_text_w() -> f32 {
    if super::quest() { 270.0 } else { 360.0 }
}

/// The text width (px) a drawer header row leaves its title (the collapsed
/// summary row): the side sheet less the panel / window padding, the row's
/// inset padding and its right-hand control ("Show summary") with spacing.
/// Conservative; the same in both looks (Quest's larger type fits fewer
/// characters in it).
pub fn header_title_w() -> f32 {
    300.0
}

/// The composer's height in body lines (v0.10.4): it starts comfortable at
/// [`COMPOSER_MIN_LINES`], grows with what you type up to
/// [`COMPOSER_MAX_LINES`], then scrolls.
pub const COMPOSER_MIN_LINES: f32 = 3.0;
pub const COMPOSER_MAX_LINES: f32 = 6.0;
/// The placeholder's budget in lines' worth of characters: less than
/// [`COMPOSER_MIN_LINES`], so even with word-wrap slack it never needs more
/// lines than the empty box has.
pub const PLACEHOLDER_LINES: f32 = 2.0;

/// The header zone's most height (title, summary, decisions & facts): past
/// it the header scrolls on its own, so the conversation and the dock always
/// keep their room (a very long title or an open summary never crushes them).
pub const HEAD_MAX_H: f32 = 280.0;

/// The hairline between the drawer's zones.
pub fn rule() -> container::Style {
    let c = if super::quest() {
        alpha(q::PARCHMENT_EDGE, quest_tone::RULE)
    } else {
        color::BORDER.get()
    };
    container::Style {
        background: Some(Background::Color(c)),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn over(top: Color, base: Color) -> Color {
        let a = top.a;
        Color::from_rgb(
            top.r * a + base.r * (1.0 - a),
            top.g * a + base.g * (1.0 - a),
            top.b * a + base.b * (1.0 - a),
        )
    }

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

    /// Body ink stays AA (>= 4.5:1) on every Quest turn surface and the dock,
    /// over the parchment's centre and its deeper tone.
    #[test]
    fn quest_turns_keep_ink_contrast() {
        for page in [q::PARCHMENT, q::PARCHMENT_DEEP] {
            for (fill, _) in [
                (q::HEADING, quest_tone::USER_FILL),
                (q::PARCHMENT_EDGE, quest_tone::AGENT_FILL),
                (q::PARCHMENT_EDGE, quest_tone::DOCK_FILL),
            ]
            .map(|(c, a)| (alpha(c, a), a))
            {
                let bg = over(fill, page);
                assert!(contrast(color::TEXT.quest, bg) >= 4.5);
                assert!(contrast(color::TEXT_FAINT.quest, bg) >= 4.5);
            }
        }
    }

    /// Classic: body text AA on both turn surfaces and the dock.
    #[test]
    fn classic_turns_keep_text_contrast() {
        let page = color::BG_RAISED.classic;
        for bg in [
            over(alpha(color::ACCENT.classic, tone::FILL), page),
            color::SURFACE_2.classic,
            color::SURFACE.classic,
        ] {
            assert!(contrast(color::TEXT.classic, bg) >= 4.5);
            assert!(contrast(color::TEXT_FAINT.classic, bg) >= 4.5);
        }
    }
}
