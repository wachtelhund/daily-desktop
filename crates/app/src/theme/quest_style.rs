//! The Quest look's components (v0.9.0, opt-in): parchment panels in a dark
//! stone frame, dark red buttons with gold text and a drawn bevel, objective
//! checkboxes, parchment scrollbars. Every graphic is drawn here (fills,
//! strokes, gradients); no image, texture or third-party asset.
//!
//! The bevel: a button's fill is a vertical gradient with hard stops, a lit
//! top edge and a shadowed bottom edge, inside a 1 px trim. Pressed inverts
//! it (shadow on top) and darkens; hover only shifts the colour a little
//! (calm: nothing grows, lifts or glows). This file is the one place
//! `scripts/check-calm.sh` allows gradients (Quest only; Classic is flat).
//!
//! The theme.rs style functions call these when `theme::quest()` is true.

use super::{alpha, color, mix, quest as q, radius, stroke};
use iced::gradient::Linear;
use iced::widget::{button, container, scrollable, text_editor, text_input};
use iced::{Background, Border, Color, Gradient, Radians, Shadow};

/// Corner radius of Quest controls: crisp, nearly square.
pub const R: f32 = 2.0;

fn edge(c: Color, w: f32, r: f32) -> Border {
    Border {
        color: c,
        width: w,
        radius: r.into(),
    }
}

/// A top-to-bottom gradient through `stops` (offset 0 = top).
pub fn vertical(stops: &[(f32, Color)]) -> Background {
    let mut g = Linear::new(Radians(std::f32::consts::PI));
    for &(offset, color) in stops.iter().take(8) {
        g = g.add_stop(offset, color);
    }
    Background::Gradient(Gradient::Linear(g))
}

/// The bevelled fill of a `base` plate: lit top rim, `base` body falling to
/// `deep`, shadowed bottom rim. `pressed` turns it over.
pub fn bevel(base: Color, deep: Color, light: Color, rim: Color, pressed: bool) -> Background {
    if pressed {
        vertical(&[
            (0.0, rim),
            (0.1, deep),
            (0.9, base),
            (1.0, mix(base, light, 0.4)),
        ])
    } else {
        vertical(&[(0.0, light), (0.1, base), (0.88, deep), (1.0, rim)])
    }
}

fn desaturate(c: Color) -> Color {
    let l = 0.3 * c.r + 0.59 * c.g + 0.11 * c.b;
    mix(
        c,
        Color {
            r: l,
            g: l,
            b: l,
            a: c.a,
        },
        0.7,
    )
}

/// Primary: dark red plate, gold text, a black edge with a grey metal
/// bevel on top (sampled from the reference).
pub fn button_primary(status: button::Status) -> button::Style {
    let (bg, text) = match status {
        button::Status::Active => (
            bevel(q::RED, q::RED_DEEP, q::BUTTON_BEVEL, q::BUTTON_EDGE, false),
            q::GOLD,
        ),
        button::Status::Hovered => (
            bevel(
                mix(q::RED, q::RED_LIGHT, 0.6),
                q::RED,
                mix(q::BUTTON_BEVEL, q::BANNER_TEXT, 0.2),
                q::BUTTON_EDGE,
                false,
            ),
            q::GOLD_TRIM,
        ),
        button::Status::Pressed => (
            bevel(
                mix(q::RED_DEEP, q::BUTTON_EDGE, 0.3),
                q::RED_DEEP,
                q::RED,
                q::BUTTON_EDGE,
                true,
            ),
            mix(q::GOLD, q::GOLD_TRIM_DARK, 0.2),
        ),
        button::Status::Disabled => (
            bevel(
                desaturate(q::RED),
                desaturate(q::RED_DEEP),
                desaturate(q::BUTTON_BEVEL),
                q::BUTTON_EDGE,
                false,
            ),
            desaturate(mix(q::GOLD, q::PARCHMENT, 0.4)),
        ),
    };
    button::Style {
        background: Some(bg),
        text_color: text,
        border: edge(q::BUTTON_EDGE, stroke::HAIRLINE, R),
        shadow: Shadow::default(),
        snap: true,
    }
}

/// Secondary: a parchment plate, ink text, brown trim.
pub fn button_ghost(status: button::Status) -> button::Style {
    // Derived from the sampled parchment (the reference has no secondary).
    let light = mix(q::PARCHMENT, Color::WHITE, 0.4);
    let base = color::SURFACE.quest;
    let deep = color::SURFACE_ACTIVE.quest;
    let rim = q::PARCHMENT_EDGE;
    let (bg, text, trim) = match status {
        button::Status::Active => (
            bevel(base, deep, light, rim, false),
            q::INK,
            q::HEADING_DEEP,
        ),
        button::Status::Hovered => (
            bevel(mix(base, light, 0.4), base, light, rim, false),
            q::INK,
            q::HEADING,
        ),
        button::Status::Pressed => (
            bevel(mix(deep, rim, 0.3), deep, base, rim, true),
            q::INK,
            q::HEADING_DEEP,
        ),
        button::Status::Disabled => (
            Background::Color(alpha(base, 0.6)),
            color::TEXT_FAINT.quest,
            alpha(rim, 0.6),
        ),
    };
    button::Style {
        background: Some(bg),
        text_color: text,
        border: edge(trim, stroke::HAIRLINE, R),
        shadow: Shadow::default(),
        snap: true,
    }
}

/// Tabs and chips: parchment; the selected one is a red plate, gold text.
pub fn chip(selected: bool, status: button::Status) -> button::Style {
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    if selected {
        let mut s = button_primary(button::Status::Active);
        s.border = edge(q::BUTTON_EDGE, stroke::HAIRLINE, R);
        return s;
    }
    button::Style {
        background: Some(Background::Color(if hovered {
            color::SURFACE_HOVER.quest
        } else {
            color::SURFACE_2.quest
        })),
        text_color: if hovered {
            color::TEXT.quest
        } else {
            color::TEXT_MUTED.quest
        },
        border: edge(
            if hovered {
                color::BORDER_HOVER.quest
            } else {
                color::BORDER.quest
            },
            stroke::HAIRLINE,
            R,
        ),
        shadow: Shadow::default(),
        snap: true,
    }
}

/// A card: a lighter wash over the textured parchment (the grain shows
/// through) with a brown trim.
pub fn card() -> container::Style {
    container::Style {
        background: Some(Background::Color(alpha(color::SURFACE.quest, 0.45))),
        border: edge(color::BORDER_HOVER.quest, stroke::HAIRLINE, R),
        text_color: Some(color::TEXT.quest),
        ..Default::default()
    }
}

/// The sidebar: dark stone with parchment text.
pub fn rail() -> container::Style {
    container::Style {
        background: Some(Background::Color(q::STONE)),
        text_color: Some(color::TEXT.stone),
        ..Default::default()
    }
}

/// A sidebar item on stone: the selected one is a lighter stone plate with
/// gold text; hover lightens the stone.
pub fn nav_item(selected: bool, status: button::Status) -> button::Style {
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let (bg, text, trim) = if selected {
        (q::STONE_LIGHT, q::GOLD, q::BEVEL_LIGHT)
    } else if hovered {
        (
            color::SURFACE_HOVER.stone,
            color::TEXT.stone,
            Color::TRANSPARENT,
        )
    } else {
        (
            Color::TRANSPARENT,
            color::TEXT_MUTED.stone,
            Color::TRANSPARENT,
        )
    };
    button::Style {
        background: Some(Background::Color(bg)),
        text_color: text,
        border: edge(trim, if selected { stroke::HAIRLINE } else { 0.0 }, R),
        shadow: Shadow::default(),
        snap: true,
    }
}

/// The top bar: a darker band of parchment.
/// The top bar: transparent, it sits on the frame's stone.
pub fn topbar() -> container::Style {
    container::Style {
        background: None,
        text_color: Some(color::TEXT.stone),
        ..Default::default()
    }
}

/// The search trigger: a pale parchment field set into the stone (a dark
/// sunken edge).
pub fn search_trigger(status: button::Status) -> button::Style {
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    button::Style {
        background: Some(Background::Color(FIELD)),
        text_color: color::TEXT_MUTED.quest,
        border: edge(
            if hovered { q::GOLD_TRIM } else { q::BEVEL_DARK },
            stroke::HAIRLINE,
            R,
        ),
        shadow: Shadow::default(),
        snap: true,
    }
}

/// An objective's checkbox: a small square in ink; done = red with gold.
pub fn checkbox(done: bool) -> container::Style {
    container::Style {
        background: done.then_some(Background::Color(q::RED)),
        border: edge(
            if done {
                q::GOLD_TRIM_DARK
            } else {
                color::TEXT_MUTED.quest
            },
            stroke::CONTROL,
            1.0,
        ),
        shadow: Shadow::default(),
        ..Default::default()
    }
}

/// The rarity badge on parchment: a stone plate (like an item's label) so
/// every rarity colour, white included, reads; trim in the colour.
pub fn rarity_badge(c: Color) -> container::Style {
    container::Style {
        background: Some(Background::Color(q::STONE)),
        border: edge(alpha(c, 0.9), stroke::HAIRLINE, R),
        text_color: Some(c),
        ..Default::default()
    }
}

/// Fields are a paler parchment than the page.
/// (Derived: the sampled parchment, 35 % toward white.)
pub const FIELD: Color = Color::from_rgb(
    0xe4 as f32 / 255.0,
    0xc4 as f32 / 255.0,
    0x9b as f32 / 255.0,
);

fn field_edge(focused: bool, hovered: bool) -> Border {
    let c = if focused {
        q::HEADING
    } else if hovered {
        color::BORDER_HOVER.quest
    } else {
        color::BORDER.quest
    };
    edge(c, stroke::HAIRLINE, R)
}

pub fn field(status: text_input::Status) -> text_input::Style {
    use text_input::Status as S;
    text_input::Style {
        background: Background::Color(FIELD),
        border: field_edge(
            matches!(status, S::Focused { .. }),
            matches!(status, S::Hovered | S::Focused { is_hovered: true }),
        ),
        icon: color::TEXT_MUTED.quest,
        placeholder: color::TEXT_FAINT.quest,
        value: color::TEXT.quest,
        selection: alpha(q::GOLD, 0.45),
    }
}

pub fn editor(status: text_editor::Status) -> text_editor::Style {
    use text_editor::Status as S;
    text_editor::Style {
        background: Background::Color(FIELD),
        border: field_edge(
            matches!(status, S::Focused { .. }),
            matches!(status, S::Hovered | S::Focused { is_hovered: true }),
        ),
        placeholder: color::TEXT_FAINT.quest,
        value: color::TEXT.quest,
        selection: alpha(q::GOLD, 0.45),
    }
}

/// Scrollbars (v0.9.1 expanded brief): a parchment track and a darker
/// brown thumb, each with a thin dark border.
pub fn scrollbar(status: scrollable::Status) -> scrollable::Style {
    use scrollable::{AutoScroll, Rail, Scroller, Style};
    let active = matches!(
        status,
        scrollable::Status::Dragged { .. } | scrollable::Status::Hovered { .. }
    );
    let rail = Rail {
        background: Some(Background::Color(alpha(q::PARCHMENT_DEEP, 0.85))),
        border: edge(alpha(q::INK, 0.55), stroke::HAIRLINE, R),
        scroller: Scroller {
            background: Background::Color(if active {
                mix(q::PARCHMENT_EDGE, q::INK, 0.25)
            } else {
                q::PARCHMENT_EDGE
            }),
            border: edge(q::BEVEL_DARK, stroke::HAIRLINE, R),
        },
    };
    Style {
        container: container::Style::default(),
        vertical_rail: rail,
        horizontal_rail: rail,
        gap: None,
        auto_scroll: AutoScroll {
            background: Background::Color(color::SURFACE_2.quest),
            border: edge(color::BORDER.quest, stroke::HAIRLINE, radius::ROUND),
            shadow: Shadow::default(),
            icon: color::TEXT_MUTED.quest,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pressed_is_darker_and_disabled_is_greyer() {
        let lum = |b: &Option<Background>| match b {
            Some(Background::Gradient(Gradient::Linear(l))) => l
                .stops
                .iter()
                .flatten()
                .map(|s| s.color.r + s.color.g + s.color.b)
                .sum::<f32>(),
            _ => 0.0,
        };
        let active = button_primary(button::Status::Active);
        let pressed = button_primary(button::Status::Pressed);
        assert!(lum(&pressed.background) < lum(&active.background));
        let disabled = button_primary(button::Status::Disabled);
        let sat = |c: Color| c.r.max(c.g).max(c.b) - c.r.min(c.g).min(c.b);
        assert!(sat(disabled.text_color) < sat(active.text_color));
        // Gold text on the red plate.
        assert_eq!(active.text_color, q::GOLD);
        // Calm: no state ever casts a shadow.
        for s in [
            button::Status::Active,
            button::Status::Hovered,
            button::Status::Pressed,
            button::Status::Disabled,
        ] {
            assert_eq!(button_primary(s).shadow, Shadow::default());
            assert_eq!(button_ghost(s).shadow, Shadow::default());
        }
    }
}
