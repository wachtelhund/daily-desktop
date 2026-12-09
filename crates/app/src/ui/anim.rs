//! Motion applied to elements. Timing comes from `crate::motion`; every
//! helper takes a progress value (0..=1) and returns the element itself,
//! untouched, at 1, so finished animations cost nothing.
//!
//! - [`enter`]: fade + rise (card entrances; cascade with `motion::stagger`).
//! - [`slide`]: shared-axis view transition (slide + fade).
//! - [`stream_in`]: a new item sliding in with a decaying hairline ring.
//! - [`scale_in`]: palette open (scale + fade).
//! - [`scanline`]: the boot sweep overlay.
//! - [`count`]: count-up number text.
//! - [`flow_edge`]: animated gradient border for the active card.
//! - [`ring`]: pulse/burst ring around a dot.

#![allow(dead_code)] // shared kit: pages adopt it progressively

use super::Message;
use crate::motion::{self, dist};
use crate::theme::{self, color, layout, radius};
use iced::widget::{Space, column, container, float, stack};
use iced::{Color, Element, Length, Vector};

const DONE: f32 = 0.999;

/// A full-size veil in `c` at opacity `a` (fades content in from `c`).
fn veil<'a>(c: Color, a: f32, r: f32) -> Element<'a, Message> {
    container(Space::new())
        .width(Length::Fill)
        .height(Length::Fill)
        .style(theme::veil(c, a, r))
        .into()
}

fn moved<'a>(el: Element<'a, Message>, v: Vector, scale: f32) -> Element<'a, Message> {
    // `float` draws transformed (on the GPU) only while offset; at rest it
    // is a plain pass-through.
    float(el).translate(move |_, _| v).scale(scale).into()
}

/// Fade + rise. `bg` is the colour behind the element (usually `color::BG`).
pub fn enter<'a>(el: impl Into<Element<'a, Message>>, p: f32, bg: Color) -> Element<'a, Message> {
    let el = el.into();
    if p >= DONE {
        return el;
    }
    let faded = stack![el, veil(bg, 1.0 - p.clamp(0.0, 1.0), radius::LG)].into();
    moved(faded, Vector::new(0.0, (1.0 - p) * dist::RISE), 1.0)
}

/// Fade toward `bg` in place (`p` 0 = as is, 1 = gone), no movement:
/// a card leaving.
pub fn veiled<'a>(el: impl Into<Element<'a, Message>>, p: f32, bg: Color) -> Element<'a, Message> {
    let el = el.into();
    if p <= 1.0 - DONE {
        return el;
    }
    stack![el, veil(bg, p.clamp(0.0, 1.0), radius::LG)].into()
}

/// Rise only (no veil): for content over a non-uniform background.
pub fn rise<'a>(el: impl Into<Element<'a, Message>>, p: f32) -> Element<'a, Message> {
    let el = el.into();
    if p >= DONE {
        return el;
    }
    moved(el, Vector::new(0.0, (1.0 - p) * dist::RISE * 1.5), 1.0)
}

/// Shared-axis view transition: slide in from the right with a fade.
pub fn slide<'a>(el: impl Into<Element<'a, Message>>, p: f32, bg: Color) -> Element<'a, Message> {
    let el = el.into();
    if p >= DONE {
        return el;
    }
    let fade = (p * 1.6).clamp(0.0, 1.0);
    let faded = stack![el, veil(bg, 1.0 - fade, 0.0)].into();
    moved(faded, Vector::new((1.0 - p) * dist::SLIDE, 0.0), 1.0)
}

/// Slide in along x from `dx` (negative = from the left) with a fade:
/// matter detail open (from the right) and back to the list (from the left).
pub fn slide_from<'a>(
    el: impl Into<Element<'a, Message>>,
    p: f32,
    bg: Color,
    dx: f32,
) -> Element<'a, Message> {
    let el = el.into();
    if p >= DONE {
        return el;
    }
    let fade = (p * 1.6).clamp(0.0, 1.0);
    let faded = stack![el, veil(bg, 1.0 - fade, 0.0)].into();
    moved(faded, Vector::new((1.0 - p) * dx, 0.0), 1.0)
}

/// Draw `el` shifted by `v` (layout animation: a card still on its way
/// from its old place). At rest it is the element itself.
pub fn offset<'a>(el: impl Into<Element<'a, Message>>, v: Vector) -> Element<'a, Message> {
    let el = el.into();
    if v.x.abs() < 0.5 && v.y.abs() < 0.5 {
        return el;
    }
    moved(el, v, 1.0)
}

/// Pop in from a smaller scale (`p` from an `out_back` tween overshoots a
/// little): the next-step check, a "done" check.
pub fn pop<'a>(el: impl Into<Element<'a, Message>>, p: f32) -> Element<'a, Message> {
    let el = el.into();
    if (DONE..=1.0 + 1e-3).contains(&p) {
        return el;
    }
    moved(el, Vector::new(0.0, 0.01), 0.55 + 0.45 * p.max(0.0))
}

/// A strike-through line over `el`, drawn left to right to `p` (0..=1);
/// `el` should shrink to its text so the line spans only the words.
pub fn strike<'a>(el: impl Into<Element<'a, Message>>, p: f32, c: Color) -> Element<'a, Message> {
    let el = el.into();
    let p = p.clamp(0.0, 1.0);
    if p <= 0.001 {
        return el;
    }
    let on = ((p * 1000.0) as u16).max(1);
    let off = (((1.0 - p) * 1000.0) as u16).max(1);
    let mut line = iced::widget::Row::new().push(
        container(Space::new())
            .width(Length::FillPortion(on))
            .height(Length::Fixed(layout::STRIKE))
            .style(theme::strike(c)),
    );
    if p < DONE {
        line = line.push(Space::new().width(Length::FillPortion(off)));
    }
    stack![
        el,
        container(line)
            .width(Length::Fill)
            .height(Length::Fill)
            .center_y(Length::Fill)
    ]
    .into()
}

/// A streamed-in item: slide from the left, then a decaying hairline ring.
/// `p` = entrance progress, `ring` = `motion::pulse` value.
pub fn stream_in<'a>(
    el: impl Into<Element<'a, Message>>,
    p: f32,
    ring: f32,
    accent: Color,
) -> Element<'a, Message> {
    let mut el = el.into();
    if ring > 0.01 {
        el = container(el).style(theme::pulse_ring(accent, ring)).into();
    }
    if p >= DONE {
        return el;
    }
    let faded = stack![el, veil(color::SURFACE, 1.0 - p, radius::MD)].into();
    moved(faded, Vector::new(-(1.0 - p) * dist::STREAM, 0.0), 1.0)
}

/// Palette open: scale from `dist::PALETTE_SCALE` with a fade.
pub fn scale_in<'a>(
    el: impl Into<Element<'a, Message>>,
    p: f32,
    bg: Color,
) -> Element<'a, Message> {
    let el = el.into();
    if p >= DONE {
        return el;
    }
    let s = dist::PALETTE_SCALE + (1.0 - dist::PALETTE_SCALE) * p;
    let faded = stack![el, veil(bg, (1.0 - p * 1.4).clamp(0.0, 1.0), radius::LG)].into();
    // A hair of translation makes `float` transform (it only floats when moved).
    moved(faded, Vector::new(0.0, 0.01), s)
}

/// Boot sweep: a cyan scanline travels down the window leaving a fading
/// tint. Draw it as the top layer; it never captures input.
pub fn scanline<'a>(p: f32) -> Option<Element<'a, Message>> {
    if p >= DONE {
        return None;
    }
    let p = p.clamp(0.0, 1.0);
    let above = ((p * 1000.0) as u16).max(1);
    let below = (((1.0 - p) * 1000.0) as u16).max(1);
    // Tint behind the line fades as the sweep completes.
    let wash = (1.0 - p) * 0.10;
    Some(
        column![
            container(Space::new())
                .width(Length::Fill)
                .height(Length::FillPortion(above))
                .style(theme::veil(color::ACCENT, wash, 0.0)),
            container(Space::new())
                .width(Length::Fill)
                .height(Length::Fixed(layout::SCANLINE))
                .style(theme::scanline),
            Space::new()
                .width(Length::Fill)
                .height(Length::FillPortion(below)),
        ]
        .into(),
    )
}

/// Count-up text value: `target` scaled by progress.
pub fn count(target: usize, p: f32) -> String {
    if p >= DONE {
        return target.to_string();
    }
    ((target as f32 * p.clamp(0.0, 1.0)).round() as usize).to_string()
}

/// Animated gradient edge for the active card: wrap the body (styled
/// `theme::panel_body`) with this instead of `panel_edge`. `phase` 0..1 from
/// `motion::cycle(.., dur::FLOW, ..)`.
pub fn flow_edge<'a>(body: impl Into<Element<'a, Message>>, phase: f32) -> Element<'a, Message> {
    container(body)
        .padding(layout::EDGE + 0.5)
        .width(Length::Fill)
        .style(theme::panel_edge_flow(phase))
        .into()
}

/// A hairline ring around a dot (pulse while waiting, burst on ok).
/// `a` = intensity 0..1, `grow` = 0..1 expands the ring. The box is always
/// the full ring size so the layout never moves.
pub fn ring<'a>(dot: Element<'a, Message>, c: Color, a: f32, grow: f32) -> Element<'a, Message> {
    let max = layout::DOT + 2.0 * (layout::RING_MIN + layout::RING_GROW);
    let cur = layout::DOT + 2.0 * (layout::RING_MIN + grow.clamp(0.0, 1.0) * layout::RING_GROW);
    stack![
        container(
            container(Space::new())
                .width(Length::Fixed(cur))
                .height(Length::Fixed(cur))
                .style(theme::ring(c, a.clamp(0.0, 1.0)))
        )
        .center(Length::Fixed(max)),
        container(dot).center(Length::Fixed(max)),
    ]
    .into()
}

/// Whether a stagger cascade of `n` cards started at `start` still runs.
pub fn cascading(start: std::time::Instant, n: usize, now: std::time::Instant) -> bool {
    now < motion::stagger_end(start, n)
}
