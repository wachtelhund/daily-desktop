//! Motion applied to elements. Timing comes from `crate::motion`; every
//! helper takes a progress value (0..=1) and returns the element itself,
//! untouched, at 1, so finished animations cost nothing.
//!
//! - [`enter`]: a pure fade (card entrances; cascade with `motion::stagger`).
//! - [`slide`]: shared-axis view transition (slide + fade).
//! - [`scale_in`]: palette open (a fade; the name is historical).

use super::Message;
use crate::motion::dist;
use crate::theme::{self, layout, radius};
use iced::widget::{Space, container, stack};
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

/// `el` drawn offset by `v`, in place (v0.8.0): it stays in its layer, so
/// a sliding tray row or card never draws above an open panel (AI,
/// Activity, chat) the way `float`'s overlay did; at rest a pass-through.
fn moved<'a>(el: Element<'a, Message>, v: Vector) -> Element<'a, Message> {
    super::shift::shift(el, false, move |_| Some(v))
}

/// A pure fade in from `bg` (the colour behind the element, usually
/// `color::BG`). Nothing moves (v0.5.2 calm).
pub fn enter<'a>(el: impl Into<Element<'a, Message>>, p: f32, bg: Color) -> Element<'a, Message> {
    let el = el.into();
    if p >= DONE {
        return el;
    }
    stack![el, veil(bg, 1.0 - p.clamp(0.0, 1.0), radius::LG)].into()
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

/// Shared-axis view transition: slide in from the right with a fade.
pub fn slide<'a>(el: impl Into<Element<'a, Message>>, p: f32, bg: Color) -> Element<'a, Message> {
    let el = el.into();
    if p >= DONE {
        return el;
    }
    let fade = (p * 1.6).clamp(0.0, 1.0);
    let faded = stack![el, veil(bg, 1.0 - fade, 0.0)].into();
    moved(faded, Vector::new((1.0 - p) * dist::SLIDE, 0.0))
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
    moved(faded, Vector::new((1.0 - p) * dx, 0.0))
}

/// Draw `el` shifted by `v` (layout animation: a card still on its way
/// from its old place). At rest it is the element itself.
pub fn offset<'a>(el: impl Into<Element<'a, Message>>, v: Vector) -> Element<'a, Message> {
    let el = el.into();
    if v.x.abs() < 0.5 && v.y.abs() < 0.5 {
        return el;
    }
    moved(el, v)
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
    // Calm: a fade, no scale.
    stack![el, veil(bg, (1.0 - p * 1.4).clamp(0.0, 1.0), radius::LG)].into()
}
