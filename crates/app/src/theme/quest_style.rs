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

/// The window colours sampled from the reference (v0.9.1, numbers only:
/// docs/quest-window-colours.md): plates, rims, buttons, close X.
pub mod sampled {
    use iced::Color;

    const fn rgb(r: u8, g: u8, b: u8) -> Color {
        Color::from_rgb8(r, g, b)
    }
    /// Title plate: body (top half, bottom half), lit top rim, lower rim.
    pub const PLATE: Color = rgb(0x26, 0x24, 0x23);
    pub const PLATE_LOW: Color = rgb(0x2e, 0x2b, 0x29);
    pub const PLATE_RIM_LIGHT: Color = rgb(0xad, 0xaa, 0xa5);
    pub const PLATE_RIM: Color = rgb(0x94, 0x96, 0x94);
    /// Black outlines around plates and buttons.
    pub const OUTLINE: Color = rgb(0x08, 0x08, 0x08);
    /// The black edge of a red plate (a hint of red in it).
    pub const OUTLINE_RED: Color = rgb(0x08, 0x00, 0x00);
    /// The title on the plate.
    pub const TITLE: Color = rgb(0xf0, 0xf0, 0xf0);
    /// Footer bar.
    pub const FOOTER: Color = rgb(0x34, 0x30, 0x29);
    pub const FOOTER_LOW: Color = rgb(0x2b, 0x27, 0x21);
    /// Metal rim around buttons: lit top / shadowed bottom.
    pub const RIM_LIGHT: Color = rgb(0x73, 0x71, 0x73);
    pub const RIM_DARK: Color = rgb(0x42, 0x41, 0x42);
    /// Button plate: top highlight, body top, body bottom, lowest line.
    pub const BUTTON_LIGHT: Color = rgb(0x73, 0x04, 0x00);
    pub const BUTTON: Color = rgb(0x65, 0x03, 0x05);
    pub const BUTTON_DEEP: Color = rgb(0x5a, 0x00, 0x00);
    pub const BUTTON_LOW: Color = rgb(0x39, 0x00, 0x00);
    /// Button text, and the shadow under it.
    pub const BUTTON_TEXT: Color = rgb(0xeb, 0xb6, 0x01);
    pub const TEXT_SHADOW: Color = rgb(0x12, 0x00, 0x00);
    /// Close plate and its X.
    pub const CLOSE: Color = rgb(0x42, 0x00, 0x00);
    pub const CLOSE_X: Color = rgb(0xd6, 0xb6, 0x21);
}

/// The window button plate (v0.9.1, colours sampled from the reference): a
/// lit top line, the red body darkening downward, a deep bottom line, a 1 px
/// black edge; the metal rim around it is drawn by the window
/// (`ui/quest_window.rs`). Hover warms the body slightly, pressed turns the
/// bevel over and darkens, disabled is desaturated.
pub fn window_button(status: button::Status) -> button::Style {
    use sampled as s;
    let (light, body, deep, low, black) = (
        s::BUTTON_LIGHT,
        s::BUTTON,
        s::BUTTON_DEEP,
        s::BUTTON_LOW,
        s::OUTLINE_RED,
    );
    let plate = |l: Color, b: Color, d: Color, w: Color| {
        vertical(&[
            (0.0, l),
            (0.08, l),
            (0.1, b),
            (0.85, d),
            (0.88, w),
            (1.0, w),
        ])
    };
    let bg = match status {
        button::Status::Active => plate(light, body, deep, low),
        button::Status::Hovered => plate(
            mix(light, q::RED_LIGHT, 0.4),
            mix(body, q::RED_LIGHT, 0.18),
            mix(deep, body, 0.4),
            low,
        ),
        button::Status::Pressed => plate(low, mix(deep, low, 0.6), mix(body, low, 0.4), deep),
        button::Status::Disabled => plate(
            desaturate(light),
            desaturate(body),
            desaturate(deep),
            desaturate(low),
        ),
    };
    button::Style {
        background: Some(bg),
        text_color: sampled::BUTTON_TEXT,
        border: edge(black, stroke::HAIRLINE, 0.0),
        shadow: Shadow::default(),
        snap: true,
    }
}

/// The secondary window button (v0.10.2: Act next to the agent's offer): the
/// same bevelled plate in dark iron instead of red, so the red plate stays
/// the one call to action; the gold label is the same.
pub fn window_button_secondary(status: button::Status) -> button::Style {
    let light = color::BORDER_HOVER.stone;
    let body = color::SURFACE_ACTIVE.stone;
    let deep = color::SURFACE.stone;
    let low = color::BG.stone;
    let plate = |l: Color, b: Color, d: Color, w: Color| {
        vertical(&[
            (0.0, l),
            (0.08, l),
            (0.1, b),
            (0.85, d),
            (0.88, w),
            (1.0, w),
        ])
    };
    let bg = match status {
        button::Status::Active => plate(light, body, deep, low),
        button::Status::Hovered => plate(
            mix(light, Color::WHITE, 0.2),
            mix(body, light, 0.3),
            mix(deep, body, 0.5),
            low,
        ),
        button::Status::Pressed => plate(low, mix(deep, low, 0.6), mix(body, low, 0.4), deep),
        button::Status::Disabled => plate(
            desaturate(deep),
            desaturate(deep),
            desaturate(low),
            desaturate(low),
        ),
    };
    button::Style {
        background: Some(bg),
        text_color: sampled::BUTTON_TEXT,
        border: edge(sampled::OUTLINE_RED, stroke::HAIRLINE, 0.0),
        shadow: Shadow::default(),
        snap: true,
    }
}

/// Primary: the window button's red plate (v0.9.1), gold text.
pub fn button_primary(status: button::Status) -> button::Style {
    let mut s = window_button(status);
    if matches!(status, button::Status::Disabled) {
        s.text_color = desaturate(mix(q::GOLD, q::PARCHMENT, 0.4));
    }
    s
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
        // Gold text on the red plate (v0.9.1: the sampled button gold).
        assert_eq!(active.text_color, sampled::BUTTON_TEXT);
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

/// The Quest rarity aura (v0.10.4): no hard line around a card any more. A
/// soft, feathered bloom radiates from behind the dark bevelled frame onto
/// the parchment (several low-alpha layers of falling width, so the falloff
/// is smooth and gaussian-like, no banding) and a faint glint in the same
/// colour catches the outer edge of the bezel: an enchanted frame. Common
/// has no bloom at all, only an ultra-subtle warm ivory glint. Legendary is
/// the strongest, Rare the subtlest. `ui/aura.rs` draws it.
///
/// v0.10.7: the renderer feathers a light as `1 - smoothstep(-blur, blur, d)`,
/// so a layer shows at half its alpha on the frame and is nearly gone by
/// half its blur: the old 13 px reach read as a 4 px rim. The bloom now
/// reaches much further, is far brighter, breathes deeply and swells, and
/// the Quest Log's cards sit further apart so it breathes freely.
pub mod aura {
    use daily_core::matters::Rarity;
    use iced::Color;

    /// How far the bloom reaches outside the frame (px): its tail fades to
    /// nearly nothing in the middle of the [`GAP`] between two cards (blooms
    /// may only meet there, near zero; the cards hide whatever lies under
    /// them, as the aura is drawn behind all of them).
    pub const REACH: f32 = 22.0;
    /// The Quest Log's gap between cards (px; Classic keeps 16): room for
    /// the bloom to breathe.
    pub const GAP: f32 = 28.0;
    /// The bloom layers' blur (px), widest first: each layer is the frame's
    /// shape feathered over this distance; stacked they fall off smoothly
    /// (a wide soft halo, a mid glow and a hot rim on the frame). The widest
    /// one is spread out from the frame first (`Layers::wide`, at most
    /// [`WIDE_MAX`]): the renderer's feather is only half lit at its shape's
    /// edge, so without the spread the light would die right at the frame.
    pub const BLOOM_BLUR: [f32; BLOOM_LAYERS] = [REACH - WIDE_MAX, 11.0, 8.0, 3.5];
    /// Bloom layers: two wide ones (spread out from the frame, the second
    /// half as far), the mid glow and the hot rim.
    pub const BLOOM_LAYERS: usize = 4;
    /// The widest spread of the widest layer (px).
    pub const WIDE_MAX: f32 = 6.0;
    /// How far the widest layer draws in at the bottom of a breath (px; at
    /// most its spread): the glow swells and ebbs, it does not only dim.
    pub const SWELL: f32 = 4.0;
    /// Corner of the bloom's shape (px): the frame is square, the blur
    /// rounds the light smoothly through the corner.
    pub const CORNER: f32 = 2.0;
    /// The glint on the bezel: a hairline this far inside the frame's edge.
    pub const GLINT_INSET: f32 = 1.5;
    pub const GLINT_W: f32 = 1.0;
    /// Rare's spread (see [`layers`]).
    pub const SPREAD: f32 = 1.5;
    /// Common's glint: warm ivory, not the cool white of its badge.
    pub const IVORY: Color = Color::from_rgb8(0xf6, 0xe9, 0xc6);

    // The living glow (v0.10.6; v0.10.7 clearly alive): the bloom breathes
    // deeply and swells, and a few soft lobes swell and drift along the
    // frame. Periods of a few seconds with irrational ratios: never a
    // visible loop.

    /// How deep the bloom breathes: at the bottom of a breath it is this
    /// fraction dimmer than at its peak.
    pub const BREATH_DEPTH: f32 = 0.58;
    /// How hard the breath is pushed toward its ends (1 = a plain sum of
    /// sines, which mostly idles near the middle): it fills and empties.
    pub const BREATH_CONTRAST: f32 = 1.7;
    /// The breath's three periods (s): 3·φ, 2·π and 5·√3.
    pub const BREATH_PERIODS: [f32; 3] = [4.854_102, std::f32::consts::TAU, 8.660_254];
    /// A matter that needs you breathes this much deeper, and this much brighter.
    pub const NEEDS_YOU_DEPTH: f32 = 1.2;
    pub const NEEDS_YOU_GAIN: f32 = 1.15;
    /// A lobe's own fade periods (s): √13, π·√2 and 4·√2 (each lobe a bit slower).
    pub const LOBE_PERIODS: [f32; 3] = [3.605_551, 4.442_883, 5.656_854];
    /// How much slower each further lobe's rhythm is (irrational: √5 - 2).
    pub const LOBE_STRETCH: f32 = 0.236_068;
    /// A lobe's drift round its home spot (s): 7·√2 and 5·√5 ...
    pub const DRIFT_PERIODS: [f32; 2] = [9.899_495, 11.180_34];
    /// ... and how far it may wander (fraction of the perimeter).
    pub const DRIFT: f32 = 0.06;
    /// A lobe's blur (px) and how far its shape sits out from the frame:
    /// together they stay within [`REACH`].
    pub const LOBE_BLUR: f32 = 16.0;
    pub const LOBE_OUT: f32 = 4.0;
    /// How deep under the frame a lobe's shape starts (px; hidden by the card).
    pub const LOBE_IN: f32 = 6.0;
    /// A lobe's length along the edge: this fraction of the card's half
    /// perimeter, within [`LOBE_LEN_MIN`, `LOBE_LEN_MAX`] px.
    pub const LOBE_LEN: f32 = 0.28;
    pub const LOBE_LEN_MIN: f32 = 64.0;
    pub const LOBE_LEN_MAX: f32 = 260.0;
    /// How lit a lobe is at rest (it swells to 1 now and then).
    pub const LOBE_REST: f32 = 0.12;
    /// Redraws per second for the living glow alone (a working card still
    /// draws every frame): smooth for a glow, cheap.
    pub const LIFE_FPS: f32 = 30.0;

    /// Common's ember (it needs you or works): a faint warm glow, no neon.
    pub const EMBER: Color = Color::from_rgb8(0xe8, 0x6a, 0x1c);
    pub const EMBER_HEART: Color = Color::from_rgb8(0xff, 0xa0, 0x3c);
    /// The ember's bloom alphas (per [`BLOOM_BLUR`] layer) and lobe alpha.
    pub const EMBER_BLOOM: [f32; BLOOM_LAYERS] = [0.36, 0.0, 0.30, 0.22];
    pub const EMBER_LOBE: f32 = 0.30;

    /// The peak alpha of a rarity's lobes (Common: no lobes).
    pub fn lobe_alpha(r: Rarity) -> f32 {
        match r {
            Rarity::Common => 0.0,
            Rarity::Rare => 0.80,
            Rarity::Epic => 0.88,
            Rarity::Legendary => 0.95,
        }
    }

    /// A lobe's colour: the rarity colour warmed toward its heart (Legendary
    /// molten gold, Epic a lighter arcane violet, Rare a bright sapphire), so
    /// the swells read as richer light, not just more of the same.
    pub fn lobe_color(r: Rarity, c: Color) -> Color {
        let heart = match r {
            Rarity::Common => return c,
            Rarity::Rare => Color::from_rgb8(0x4f, 0xa8, 0xff),
            Rarity::Epic => Color::from_rgb8(0xc4, 0x84, 0xff),
            Rarity::Legendary => Color::from_rgb8(0xff, 0xd8, 0x4a),
        };
        // Legendary's swells run hottest: molten gold.
        let m = if r == Rarity::Legendary { 0.7 } else { 0.45 };
        Color::from_rgb(
            c.r + (heart.r - c.r) * m,
            c.g + (heart.g - c.g) * m,
            c.b + (heart.b - c.b) * m,
        )
    }

    /// One rarity's layers: the bloom alphas (per [`BLOOM_BLUR`] layer), how
    /// far the two tight layers sit out from the frame (px), and the glint's
    /// alpha.
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct Layers {
        pub bloom: [f32; BLOOM_LAYERS],
        /// How far the widest layer is spread out from the frame (px).
        pub wide: f32,
        pub spread: f32,
        pub glint: f32,
    }

    /// The layers of rarity `r` (idle; working brightens them in alpha only).
    pub fn layers(r: Rarity) -> Layers {
        // Rare (v0.10.4 tune): blue is nearly opposite the parchment's tan,
        // so a thin blue haze mixes to grey. Its light gathers in a slightly
        // spread band close to the frame instead, where it reads as blue;
        // its wide bloom stays the softest of the three.
        // v0.10.7: the wide layer carries the glow (spread out, brightest);
        // Legendary spreads furthest: its amber is close to the parchment
        // in lightness, so it needs the most light to read as molten gold.
        let (bloom, wide, spread, glint) = match r {
            // (Common's ember, when it shows, uses `EMBER_BLOOM`.)
            Rarity::Common => ([0.0; BLOOM_LAYERS], 2.5, 0.0, 0.18),
            Rarity::Rare => ([0.74, 0.30, 0.60, 0.48], 4.5, SPREAD, 0.46),
            Rarity::Epic => ([0.80, 0.36, 0.62, 0.50], 4.0, 0.0, 0.48),
            Rarity::Legendary => ([0.92, 0.88, 0.84, 0.76], WIDE_MAX, 0.0, 0.56),
        };
        Layers {
            bloom,
            wide,
            spread,
            glint,
        }
    }

    /// The glint's colour for rarity `r` in rarity colour `c`.
    pub fn glint_color(r: Rarity, c: Color) -> Color {
        if r == Rarity::Common { IVORY } else { c }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        const R: [Rarity; 4] = [
            Rarity::Common,
            Rarity::Rare,
            Rarity::Epic,
            Rarity::Legendary,
        ];

        /// Common: no bloom, only a faint ivory glint. Then each rarer one is
        /// brighter in every layer; Legendary strongest.
        #[test]
        fn layers_per_rarity() {
            let c = layers(Rarity::Common);
            assert_eq!(c.bloom, [0.0; BLOOM_LAYERS]);
            assert!(c.glint > 0.0 && c.glint <= 0.25, "ultra subtle");
            assert_eq!(glint_color(Rarity::Common, Color::WHITE), IVORY);
            assert_eq!(glint_color(Rarity::Epic, Color::BLACK), Color::BLACK);
            for w in R.windows(2) {
                let (a, b) = (layers(w[0]), layers(w[1]));
                assert!(a.glint < b.glint, "{:?}", w[1]);
                for i in 0..BLOOM_LAYERS {
                    assert!(a.bloom[i] < b.bloom[i], "{:?} layer {i}", w[1]);
                }
            }
            for r in R {
                let l = layers(r);
                // Soft: never a solid line, and the wide layer carries the
                // glow (v0.10.7), spread no further than allowed and always
                // at least as far as it swells back in.
                assert!(l.glint < 0.6 && l.bloom.iter().all(|a| *a < 0.95));
                assert!(l.bloom.iter().all(|a| *a <= l.bloom[0]) && l.bloom[2] >= l.bloom[3]);
                assert!(l.wide >= SWELL / 2.0 && l.wide <= WIDE_MAX, "{r:?}");
            }
        }

        /// The layers narrow from the widest (the full reach) inwards, all
        /// clear of the neighbouring card.
        #[test]
        fn radii_stay_clear_of_the_neighbour() {
            assert_eq!(BLOOM_BLUR[0] + WIDE_MAX, REACH);
            // Only Rare spreads its tight layers, and they stay within reach.
            const { assert!(SPREAD + BLOOM_BLUR[2] <= REACH) };
            const { assert!(WIDE_MAX / 2.0 + BLOOM_BLUR[1] <= REACH) };
            for r in R {
                let want = if r == Rarity::Rare { SPREAD } else { 0.0 };
                assert_eq!(layers(r).spread, want, "{r:?}");
            }
            assert!(BLOOM_BLUR.windows(2).all(|w| w[0] > w[1] && w[1] > 0.0));
            // The rarer, the further it spreads.
            assert!(layers(Rarity::Legendary).wide >= layers(Rarity::Rare).wide);
            const { assert!(REACH + 3.0 <= GAP, "clear of the neighbour") };
            const { assert!(SWELL < BLOOM_BLUR[0] / 2.0, "swells, never vanishes") };
            // Halfway across the gap the widest layer is nearly gone
            // (feather: 1 - smoothstep(-REACH, REACH, d), the renderer's).
            let x: f32 = (GAP / 2.0 + REACH) / (2.0 * REACH);
            let left = 1.0 - x * x * (3.0 - 2.0 * x);
            assert!(left < 0.1, "{left}");
            const { assert!(GLINT_INSET + GLINT_W <= 3.0, "on the bezel's outer edge") };
        }
    }
}
