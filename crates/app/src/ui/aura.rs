//! The rarity aura (v0.8.3; v0.8.4 polish) behind the Ongoing cards and around
//! the full-page matter panel, in the matter's rarity colour, like loot in a fantasy game.
//!
//! Per card: a tight halo hugging the edge (a few px, quick falloff), bands of
//! light sliding along the rounded border at a constant speed, and for epic and
//! legendary a few twinkles on the edge. The bands move by ARC LENGTH along the
//! rounded rectangle ([`Path`]), so their speed is the same on the straight
//! edges and through the corners, and they bend round a corner smoothly (v0.8.3
//! walked the sharp rectangle and swapped each band's width and height at a
//! corner: the 90° snap was the stutter). Nothing reaches further than
//! [`MAX_REACH`] outside the card, so no light bleeds onto a neighbour. A
//! working matter pulses in intensity only. Every light is a small quad whose
//! analytic blur (GPU) makes it a soft glow; no gradients, no images.
//!
//! Cheap by construction: one layer behind ALL the cards draws at most
//! [`MAX_LIGHTS`] quads per card at the places the cards were last drawn
//! (`App::card_rects`). It animates by asking for the next frame from inside
//! the widget on each redraw: no app message, no view rebuild and no relayout
//! per frame, and no frames at all when nothing animates, motion is reduced
//! or the window is not drawn (hidden windows get no redraws).
//!
//! Reduce motion: the same lights at a fixed phase (static), working cards
//! still brighter.

use super::Message;
use crate::motion;
use crate::theme;
use daily_core::matters::Rarity;
use iced::{Border, Color, Element, Event, Length, Point, Rectangle, Shadow, Size, Vector};
use iced_graphics::core::layout::{self, Layout};
use iced_graphics::core::widget::{self, Tree, Widget, tree};
use iced_graphics::core::{Clipboard, Shell, mouse, overlay, renderer, window};
use std::cell::RefCell;
use std::collections::HashMap;
use std::f32::consts::TAU;
use std::time::Instant;

/// Light bands sliding along each card's edge.
pub const BANDS: usize = 3;
/// Dots per band (a band is a short chain of soft dots laid along the path, so it
/// bends through a corner instead of snapping 90°).
pub const BAND_DOTS: usize = 24;
/// The most twinkles on one edge (epic, legendary).
pub const MAX_TWINKLES: usize = 4;
/// The most lights one card's aura draws (halo + bands + twinkles).
pub const MAX_LIGHTS: usize = 1 + BANDS * BAND_DOTS + MAX_TWINKLES;
/// How far any light may reach outside the card (glow included): it hugs the edge
/// and never reaches a neighbouring card (the gap is 16 px) or far into the page.
pub const MAX_REACH: f32 = 6.0;
/// The bands' speed along the edge (px/s): the same on straight edges and in corners.
pub const SPEED: f32 = 90.0;
/// Corner radius of the cards (and the detail panel) the path follows.
pub const CORNER: f32 = theme::radius::LG;

/// One card's aura: which card (matter id), its rarity, and whether its
/// matter is working (0.8.1 working state).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: String,
    pub rarity: Rarity,
    pub working: bool,
}

/// How a rarity's aura looks. Working changes intensity only (alphas and the
/// pulse), never sizes, places or speed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub color: Color,
    /// A hotter tint for one band (legendary's warm core).
    pub core: Color,
    /// Alpha of the halo hugging the edge.
    pub halo: f32,
    /// Peak alpha of a band.
    pub light: f32,
    pub twinkles: usize,
    /// One breath (s) and its depth (0 = steady; working cards pulse).
    pub pulse: f32,
    pub pulse_depth: f32,
}

/// The aura of `r` (working = brighter and pulsing).
pub fn look(r: Rarity, working: bool) -> Look {
    let color = theme::rarity_color(r);
    let (halo, light, twinkles): (f32, f32, usize) = match r {
        Rarity::Common => (0.16, 0.20, 0),
        Rarity::Rare => (0.34, 0.50, 0),
        Rarity::Epic => (0.40, 0.56, 3),
        Rarity::Legendary => (0.46, 0.64, 4),
    };
    let core = if r == Rarity::Legendary {
        theme::color::RARITY_LEGENDARY_CORE.get()
    } else {
        color
    };
    let k = if working { 1.35 } else { 1.0 };
    Look {
        color,
        core,
        halo: (halo * k).min(0.8),
        light: (light * k).min(0.9),
        twinkles,
        // ~2.4 s, calm and low amplitude.
        pulse: 2.4,
        pulse_depth: if working { 0.3 } else { 0.0 },
    }
}

/// One light: a small soft shape, blurred into a glow.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Light {
    pub bounds: Rectangle,
    pub radius: f32,
    pub color: Color,
    pub blur: f32,
}

impl Light {
    #[cfg(test)]
    /// Everything it lights: its bounds grown by its blur.
    pub fn extent(&self) -> Rectangle {
        Rectangle {
            x: self.bounds.x - self.blur,
            y: self.bounds.y - self.blur,
            width: self.bounds.width + 2.0 * self.blur,
            height: self.bounds.height + 2.0 * self.blur,
        }
    }
}

/// A rounded rectangle's border as one path, measured by arc length: four straight
/// edges joined by quarter circles, clockwise from the top edge's start.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Path {
    r: Rectangle,
    rad: f32,
    w: f32,
    h: f32,
    arc: f32,
}

impl Path {
    pub fn new(r: Rectangle, radius: f32) -> Self {
        let rad = radius.clamp(0.0, r.width.min(r.height) / 2.0);
        Self {
            r,
            rad,
            w: (r.width - 2.0 * rad).max(0.0),
            h: (r.height - 2.0 * rad).max(0.0),
            arc: std::f32::consts::FRAC_PI_2 * rad,
        }
    }

    /// Total length.
    pub fn len(&self) -> f32 {
        2.0 * (self.w + self.h) + 4.0 * self.arc
    }

    /// The point at arc length `s` (wrapping) and the unit tangent there
    /// (direction of travel; the outward normal is the tangent turned left).
    pub fn at(&self, s: f32) -> (Point, Vector) {
        let Rectangle {
            x,
            y,
            width,
            height,
        } = self.r;
        let (rad, w, h, arc) = (self.rad, self.w, self.h, self.arc);
        let mut d = s.rem_euclid(self.len().max(f32::EPSILON));
        // Corner centres: top-right, bottom-right, bottom-left, top-left.
        let corner = |cx: f32, cy: f32, a0: f32, d: f32| {
            let a = a0 + if rad > 0.0 { d / rad } else { 0.0 };
            (
                Point::new(cx + rad * a.cos(), cy + rad * a.sin()),
                Vector::new(-a.sin(), a.cos()),
            )
        };
        use std::f32::consts::{FRAC_PI_2, PI};
        // Top edge, left to right.
        if d < w {
            return (Point::new(x + rad + d, y), Vector::new(1.0, 0.0));
        }
        d -= w;
        if d < arc {
            return corner(x + width - rad, y + rad, -FRAC_PI_2, d);
        }
        d -= arc;
        if d < h {
            return (Point::new(x + width, y + rad + d), Vector::new(0.0, 1.0));
        }
        d -= h;
        if d < arc {
            return corner(x + width - rad, y + height - rad, 0.0, d);
        }
        d -= arc;
        if d < w {
            return (
                Point::new(x + width - rad - d, y + height),
                Vector::new(-1.0, 0.0),
            );
        }
        d -= w;
        if d < arc {
            return corner(x + rad, y + height - rad, FRAC_PI_2, d);
        }
        d -= arc;
        if d < h {
            return (Point::new(x, y + height - rad - d), Vector::new(0.0, -1.0));
        }
        d -= h;
        corner(x + rad, y + rad, PI, d.min(arc))
    }

    /// Arc lengths where segments meet (for tests).
    #[cfg(test)]
    fn joins(&self) -> Vec<f32> {
        let mut s = 0.0;
        let mut out = Vec::new();
        for seg in [
            self.w, self.arc, self.h, self.arc, self.w, self.arc, self.h, self.arc,
        ] {
            s += seg;
            out.push(s);
        }
        out
    }
}

/// Where band `i` is centred at time `t` (arc length): constant speed, evenly spaced.
pub fn band_s(path: &Path, i: usize, t: f32) -> f32 {
    (SPEED * t + path.len() * i as f32 / BANDS as f32).rem_euclid(path.len().max(f32::EPSILON))
}

/// The lights of one card's aura at time `t` (seconds; fixed under Reduce
/// motion), appended to `out`. Every light stays within [`MAX_REACH`] of `card`.
#[cfg(test)]
pub fn plan(card: Rectangle, l: &Look, t: f32, out: &mut Vec<Light>) {
    plan_with(card, CORNER, l, t, out);
}

/// [`plan`] for a shape with corners of radius `corner` (0 = square).
pub fn plan_with(card: Rectangle, corner: f32, l: &Look, t: f32, out: &mut Vec<Light>) {
    let path = Path::new(card, corner);
    let breath = 1.0 + l.pulse_depth * (TAU * t / l.pulse).sin();
    // The halo: a tight glow hugging the edge (under the card, so only the rim shows).
    let halo_blur = MAX_REACH;
    out.push(Light {
        bounds: card,
        radius: corner,
        color: with_alpha(l.color, l.halo * breath),
        blur: halo_blur,
    });
    // Bands sliding along the edge at a constant speed, corners included.
    // Dots overlap (spacing ~ half a dot), so a band reads as one smooth stroke.
    let dot = 5.0;
    let blur = MAX_REACH - dot / 2.0;
    let band = (path.len() * 0.045).clamp(44.0, 64.0);
    for i in 0..BANDS {
        let mid = band_s(&path, i, t);
        let c = if i == 1 { l.core } else { l.color };
        for k in 0..BAND_DOTS {
            let f = k as f32 / (BAND_DOTS - 1) as f32;
            let (p, _) = path.at(mid + (f - 0.5) * band);
            // Brightest in the middle, fading to both ends.
            let a = l.light * breath * (std::f32::consts::PI * f).sin().max(0.0).powf(1.5);
            out.push(Light {
                bounds: Rectangle {
                    x: p.x - dot / 2.0,
                    y: p.y - dot / 2.0,
                    width: dot,
                    height: dot,
                },
                radius: dot / 2.0,
                color: with_alpha(c, a),
                blur,
            });
        }
    }
    // Twinkles on the edge (epic, legendary): each fades in and out, then
    // reappears elsewhere. They stay on the edge (no drifting off).
    let spark = mix_white(l.core, 0.55);
    for j in 0..l.twinkles.min(MAX_TWINKLES) {
        let cycle = 2.6 + 0.4 * (j % 3) as f32;
        let s = t / cycle + j as f32 * 0.618;
        let life = s.rem_euclid(1.0);
        let at = (j as f32 * 0.381 + s.floor() * 0.27).rem_euclid(1.0) * path.len();
        let (p, _) = path.at(at);
        let size = 2.5;
        out.push(Light {
            bounds: Rectangle {
                x: p.x - size / 2.0,
                y: p.y - size / 2.0,
                width: size,
                height: size,
            },
            radius: size / 2.0,
            color: with_alpha(
                spark,
                (std::f32::consts::PI * life).sin() * 0.7 * breath.min(1.0),
            ),
            blur: 2.0,
        });
    }
}

fn with_alpha(c: Color, a: f32) -> Color {
    Color {
        a: if a.is_finite() {
            a.clamp(0.0, 1.0)
        } else {
            0.0
        },
        ..c
    }
}

fn mix_white(c: Color, k: f32) -> Color {
    Color {
        r: c.r + (1.0 - c.r) * k,
        g: c.g + (1.0 - c.g) * k,
        b: c.b + (1.0 - c.b) * k,
        a: c.a,
    }
}

/// Seconds on the aura clock at `now` (since `origin`); 0 under Reduce
/// motion, so the aura stands still.
pub fn clock(origin: Instant, now: Instant, reduced: bool) -> f32 {
    if reduced {
        0.0
    } else {
        now.saturating_duration_since(origin).as_secs_f32()
    }
}

/// `content` (the Ongoing cards) with the auras of `items` drawn behind it,
/// at the places in `rects` (recorded where each card was drawn). `hidden`
/// while the cards move (no aura where a card no longer is).
pub fn layer<'a>(
    content: impl Into<Element<'a, Message>>,
    items: Vec<Item>,
    rects: &'a RefCell<HashMap<String, Rectangle>>,
    origin: Instant,
    now: Instant,
    hidden: bool,
) -> Element<'a, Message> {
    Element::new(Aura {
        content: content.into(),
        items,
        rects: Some(rects),
        corner: CORNER,
        origin,
        now,
        hidden,
    })
}

/// `content` (one panel, e.g. the full-page matter view's card, or the Quest
/// window) with `item`'s aura drawn around its own bounds, following corners of
/// radius `corner` (0 = square, the Quest frame).
pub fn around<'a>(
    content: impl Into<Element<'a, Message>>,
    item: Item,
    corner: f32,
    origin: Instant,
    now: Instant,
) -> Element<'a, Message> {
    Element::new(Aura {
        content: content.into(),
        items: vec![item],
        rects: None,
        corner,
        origin,
        now,
        hidden: false,
    })
}

/// The lights the layer draws for `items` at time `t`: at the recorded `rects`, or
/// (`rects: None`) around `own`, the content's bounds.
pub fn lights_for(
    items: &[Item],
    rects: Option<&HashMap<String, Rectangle>>,
    own: Rectangle,
    corner: f32,
    t: f32,
) -> Vec<Light> {
    let mut lights = Vec::with_capacity(items.len() * MAX_LIGHTS);
    for it in items {
        let r = match rects {
            Some(m) => m.get(&it.id).copied(),
            None => Some(own),
        };
        if let Some(r) = r {
            plan_with(r, corner, &look(it.rarity, it.working), t, &mut lights);
        }
    }
    lights
}

struct Aura<'a> {
    content: Element<'a, Message>,
    items: Vec<Item>,
    /// Where the cards were drawn (`None`: around this widget's own content).
    rects: Option<&'a RefCell<HashMap<String, Rectangle>>>,
    /// Corner radius the path follows.
    corner: f32,
    origin: Instant,
    /// The app's clock at build: the aura's time until its first redraw
    /// (and in snapshots, which draw without one).
    now: Instant,
    hidden: bool,
}

#[derive(Default)]
struct State {
    /// The last redraw's time.
    now: Option<Instant>,
}

#[cfg(test)]
thread_local! {
    /// How often an aura layer was laid out (a test checks that animating
    /// does not lay out again).
    pub static LAYOUTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Aura<'_> {
    fn animates(&self) -> bool {
        !self.hidden && !self.items.is_empty() && !motion::reduced()
    }
}

impl Widget<Message, iced::Theme, iced::Renderer> for Aura<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State::default())
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> Size<Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        #[cfg(test)]
        LAYOUTS.with(|c| c.set(c.get() + 1));
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if let Event::Window(window::Event::RedrawRequested(now)) = event {
            tree.state.downcast_mut::<State>().now = Some(*now);
            // The next frame, asked for here: no message, no relayout.
            if self.animates() {
                shell.request_redraw();
            }
        }
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        if !self.hidden {
            let seen = tree.state.downcast_ref::<State>().now;
            let now = seen.map_or(self.now, |s| s.max(self.now));
            let t = clock(self.origin, now, motion::reduced());
            let rects = self.rects.map(RefCell::borrow);
            let lights = lights_for(
                &self.items,
                rects.as_deref(),
                layout.bounds(),
                self.corner,
                t,
            );
            drop(rects);
            for l in lights {
                <iced::Renderer as renderer::Renderer>::fill_quad(
                    renderer,
                    renderer::Quad {
                        bounds: l.bounds,
                        border: Border {
                            radius: l.radius.into(),
                            ..Border::default()
                        },
                        shadow: Shadow {
                            color: l.color,
                            offset: Vector::ZERO,
                            blur_radius: l.blur,
                        },
                        snap: false,
                    },
                    Color {
                        a: l.color.a * 0.5,
                        ..l.color
                    },
                );
            }
        }
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn widget::Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, iced::Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    const R: [Rarity; 4] = [
        Rarity::Common,
        Rarity::Rare,
        Rarity::Epic,
        Rarity::Legendary,
    ];

    fn card() -> Rectangle {
        Rectangle::new(Point::new(100.0, 100.0), Size::new(480.0, 260.0))
    }

    fn lights(r: Rarity, working: bool, t: f32) -> Vec<Light> {
        let mut v = vec![];
        plan(card(), &look(r, working), t, &mut v);
        v
    }

    fn dist(a: Point, b: Point) -> f32 {
        ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt()
    }

    #[test]
    fn colours_per_rarity_and_common_is_white_not_grey() {
        let hex = |c: Color| {
            (
                (c.r * 255.0).round() as u8,
                (c.g * 255.0).round() as u8,
                (c.b * 255.0).round() as u8,
            )
        };
        assert_eq!(hex(look(Rarity::Rare, false).color), (0x00, 0x70, 0xdd));
        assert_eq!(hex(look(Rarity::Epic, false).color), (0xa3, 0x35, 0xee));
        assert_eq!(
            hex(look(Rarity::Legendary, false).color),
            (0xff, 0x80, 0x00)
        );
        let c = look(Rarity::Common, false).color;
        assert!(c.r > 0.9 && c.g > 0.9 && c.b > 0.97, "{c:?}");
        let halo = |r| look(r, false).halo;
        assert!(halo(Rarity::Common) >= 0.1);
        for w in R.windows(2) {
            assert!(halo(w[0]) < halo(w[1]), "{:?} < {:?}", w[0], w[1]);
        }
        assert_eq!(
            R.map(|r| look(r, false).twinkles > 0),
            [false, false, true, true]
        );
    }

    /// The path is the rounded border, measured by arc length: continuous in
    /// position and tangent at every join, and a step of `d` along it moves `d`.
    #[test]
    fn path_is_continuous_and_arc_length_parameterized() {
        let p = Path::new(card(), CORNER);
        let expect = 2.0 * (480.0 + 260.0 - 4.0 * CORNER) + TAU * CORNER;
        assert!((p.len() - expect).abs() < 1e-2, "{} vs {expect}", p.len());
        for s in p.joins() {
            let (a, ta) = p.at(s - 1e-3);
            let (b, tb) = p.at(s + 1e-3);
            assert!(dist(a, b) < 0.01, "position jumps at {s}: {a:?} {b:?}");
            assert!(
                (ta.x - tb.x).abs() < 0.01 && (ta.y - tb.y).abs() < 0.01,
                "tangent jumps at {s}: {ta:?} {tb:?}"
            );
        }
        // On the border: corners round, the top edge flat, tangents unit length.
        let (top, t) = p.at(10.0);
        assert_eq!((top.y, t), (100.0, Vector::new(1.0, 0.0)));
        for k in 0..2000 {
            let (_, t) = p.at(k as f32 * 0.77);
            assert!(((t.x * t.x + t.y * t.y).sqrt() - 1.0).abs() < 1e-4);
        }
        // Small equal steps anywhere (corners included) cover equal distances.
        let d = 0.5;
        let mut s = 0.0;
        while s < p.len() {
            let step = dist(p.at(s).0, p.at(s + d).0);
            assert!((step - d).abs() < 0.01, "at {s}: {step}");
            s += 0.25;
        }
    }

    /// The v0.8.3 stutter: sampled at equal time steps (60 fps), a band's centre
    /// moves the same distance along the edge everywhere, through the corners too.
    #[test]
    fn bands_move_at_a_constant_speed_round_the_corners() {
        let p = Path::new(card(), CORNER);
        let dt = 1.0 / 60.0;
        let per_frame = SPEED * dt;
        let mut corners_seen = 0;
        let frames = (p.len() / per_frame) as usize + 2;
        for f in 0..frames {
            let (t0, t1) = (f as f32 * dt, (f + 1) as f32 * dt);
            let (s0, s1) = (band_s(&p, 0, t0), band_s(&p, 0, t1));
            let ds = (s1 - s0).rem_euclid(p.len());
            assert!((ds - per_frame).abs() < 1e-2, "frame {f}: {ds}");
            let chord = dist(p.at(s0).0, p.at(s1).0);
            // Chord vs arc: equal on straight edges, at most a hair shorter on a corner.
            assert!(
                chord <= ds + 1e-3 && chord > ds * 0.98,
                "frame {f}: {chord} vs {ds}"
            );
            if p.at(s0).1 != p.at(s1).1 && (p.at(s0).1.x * p.at(s0).1.y) != 0.0 {
                corners_seen += 1;
            }
            // The band's dots stay evenly spaced along the path as it bends.
            let mut v = vec![];
            plan(card(), &look(Rarity::Rare, false), t0, &mut v);
            let dots = &v[1..1 + BAND_DOTS];
            let c = |l: &Light| Point::new(l.bounds.center_x(), l.bounds.center_y());
            for w in dots.windows(2) {
                let gap = dist(c(&w[0]), c(&w[1]));
                assert!(
                    gap > 1.0 && gap <= 2.8 + 1e-3,
                    "frame {f}: gap {gap} (overlapping)"
                );
            }
        }
        assert!(corners_seen > 0, "went round at least one corner");
    }

    #[test]
    fn tight_halo_never_reaches_a_neighbour() {
        let c = card();
        for r in R {
            for working in [false, true] {
                for k in 0..300 {
                    for l in lights(r, working, k as f32 * 0.07) {
                        assert!(
                            (0.0..=1.0).contains(&l.color.a),
                            "{r:?} alpha {}",
                            l.color.a
                        );
                        let e = l.extent();
                        assert!(
                            e.x >= c.x - MAX_REACH - 1e-3
                                && e.y >= c.y - MAX_REACH - 1e-3
                                && e.x + e.width <= c.x + c.width + MAX_REACH + 1e-3
                                && e.y + e.height <= c.y + c.height + MAX_REACH + 1e-3,
                            "{r:?} {working} t={k}: {e:?}"
                        );
                    }
                }
            }
        }
        // The cards sit 16 px apart: no aura reaches the next one.
        const { assert!(2.0 * MAX_REACH < theme::space::LG) };
    }

    /// Working changes intensity only: the same lights in the same places,
    /// brighter and pulsing.
    #[test]
    fn working_changes_alpha_not_extent() {
        for r in R {
            for k in 0..40 {
                let t = k as f32 * 0.13;
                let (idle, busy) = (lights(r, false, t), lights(r, true, t));
                assert_eq!(idle.len(), busy.len());
                for (a, b) in idle.iter().zip(&busy) {
                    assert_eq!((a.bounds, a.blur, a.radius), (b.bounds, b.blur, b.radius));
                }
            }
            // Idle is steady; working breathes (~2.4 s).
            let halo = |w: bool, t: f32| lights(r, w, t)[0].color.a;
            assert_eq!(halo(false, 0.3), halo(false, 1.5));
            assert!((halo(true, 0.6) - halo(true, 1.8)).abs() > 0.02, "{r:?}");
            assert!(halo(true, 0.0) > halo(false, 0.0));
        }
    }

    #[test]
    fn the_aura_moves_with_time_and_stands_still_when_reduced() {
        for r in R {
            assert_ne!(lights(r, false, 0.0), lights(r, false, 1.3), "{r:?} moves");
            assert!(lights(r, false, 0.0).len() <= MAX_LIGHTS);
        }
        let o = Instant::now();
        let later = o + Duration::from_secs(7);
        assert_eq!(clock(o, later, true), 0.0);
        assert!(clock(o, later, false) > 6.9);
        assert_eq!(
            lights(Rarity::Legendary, true, clock(o, o, true)),
            lights(Rarity::Legendary, true, clock(o, later, true))
        );
        // Reduce motion: static, and a working card is still brighter.
        let a = |w| lights(Rarity::Epic, w, 0.0)[0].color.a;
        assert!(a(true) > a(false));
    }

    /// The detail panel: the same aura around the panel's own bounds (no rect map).
    #[test]
    fn detail_panel_aura_is_drawn_around_its_own_bounds() {
        let panel = Rectangle::new(Point::new(40.0, 120.0), Size::new(900.0, 320.0));
        let item = |working| Item {
            id: "m".into(),
            rarity: Rarity::Epic,
            working,
        };
        let v = lights_for(&[item(false)], None, panel, CORNER, 0.5);
        assert!(!v.is_empty());
        assert_eq!(v[0].bounds, panel);
        assert_eq!(v[0].color.r, look(Rarity::Epic, false).color.r);
        let busy = lights_for(&[item(true)], None, panel, CORNER, 0.5);
        assert!(
            busy[0].color.a > v[0].color.a,
            "pulses brighter while working"
        );
        // In the cards layer an unknown card draws nothing.
        assert!(lights_for(&[item(false)], Some(&HashMap::new()), panel, CORNER, 0.5).is_empty());
    }

    /// Quest's matter window is square: the same aura follows square corners
    /// (constant speed along the edge, still within MAX_REACH).
    #[test]
    fn square_corners_for_the_quest_window() {
        let w = Rectangle::new(Point::new(40.0, 80.0), Size::new(900.0, 500.0));
        let p = Path::new(w, 0.0);
        assert!((p.len() - 2.0 * (900.0 + 500.0)).abs() < 1e-2);
        assert_eq!(p.at(0.0).0, Point::new(40.0, 80.0));
        assert_eq!(p.at(900.0).0, Point::new(940.0, 80.0));
        for k in 0..200 {
            let t = k as f32 * 0.11;
            let mut v = vec![];
            plan_with(w, 0.0, &look(Rarity::Legendary, k % 2 == 0), t, &mut v);
            assert_eq!(v[0].radius, 0.0, "the halo is square too");
            for l in &v {
                let e = l.extent();
                assert!(
                    e.x >= w.x - MAX_REACH - 1e-3
                        && e.y >= w.y - MAX_REACH - 1e-3
                        && e.x + e.width <= w.x + w.width + MAX_REACH + 1e-3
                        && e.y + e.height <= w.y + w.height + MAX_REACH + 1e-3
                );
            }
            let ds = (band_s(&p, 0, t + 1.0 / 60.0) - band_s(&p, 0, t)).rem_euclid(p.len());
            assert!((ds - SPEED / 60.0).abs() < 1e-2);
        }
        let item = Item {
            id: "m".into(),
            rarity: Rarity::Rare,
            working: false,
        };
        assert_eq!(lights_for(&[item], None, w, 0.0, 0.0)[0].radius, 0.0);
    }

    /// Frame work is a fixed number of quads per card, whatever the layout:
    /// 15 cards at 60 fps for 10 s stay far inside a frame's budget.
    #[test]
    fn frame_work_is_bounded_per_card() {
        let mut v = Vec::with_capacity(15 * MAX_LIGHTS);
        let start = Instant::now();
        for f in 0..600 {
            v.clear();
            for i in 0..15 {
                let r = R[i % 4];
                let c = Rectangle::new(
                    Point::new((i % 2) as f32 * 520.0, (i / 2) as f32 * 300.0),
                    Size::new(500.0, 280.0),
                );
                plan(c, &look(r, i % 3 == 0), f as f32 / 60.0, &mut v);
            }
            assert!(v.len() <= 15 * MAX_LIGHTS);
        }
        assert!(
            start.elapsed() < Duration::from_millis(1500),
            "{:?}",
            start.elapsed()
        );
    }
}
