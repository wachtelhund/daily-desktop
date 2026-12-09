//! The rarity aura behind the Ongoing cards (v0.8.3): a soft light field
//! radiating under and around each card in its rarity colour, like loot in a fantasy game.
//!
//! Not one box shadow: per card a breathing halo, lights that slowly orbit
//! the card's edge (a turning, undulating field), and for epic and legendary
//! a few sparkles drifting off the edge. Every light is a small quad whose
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

/// The most lights one card's aura draws (halo + orbiters + sparkles).
pub const MAX_LIGHTS: usize = 1 + 3 + 7;

/// One card's aura: which card (matter id), its rarity, and whether its
/// matter is working (0.8.1 working state).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: String,
    pub rarity: Rarity,
    pub working: bool,
}

/// How a rarity's aura looks and moves.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub color: Color,
    /// A hotter tint for some orbiters (legendary's warm core).
    pub core: Color,
    /// Alpha of the halo right under the card.
    pub halo: f32,
    /// Alpha of each orbiting light.
    pub light: f32,
    pub orbiters: usize,
    pub sparkles: usize,
    /// One turn of the orbiting lights (s).
    pub turn: f32,
    /// One breath of the halo (s); its depth.
    pub pulse: f32,
    pub pulse_depth: f32,
}

/// The aura of `r` (working = stronger and faster).
pub fn look(r: Rarity, working: bool) -> Look {
    let color = theme::rarity_color(r);
    let (halo, light, orbiters, sparkles, depth): (f32, f32, usize, usize, f32) = match r {
        Rarity::Common => (0.12, 0.10, 2, 0, 0.12),
        Rarity::Rare => (0.30, 0.26, 3, 0, 0.16),
        Rarity::Epic => (0.34, 0.30, 3, 5, 0.18),
        Rarity::Legendary => (0.40, 0.36, 3, 7, 0.28),
    };
    let core = if r == Rarity::Legendary {
        theme::color::RARITY_LEGENDARY_CORE.get()
    } else {
        color
    };
    let (k, speed) = if working { (1.45, 2.0) } else { (1.0, 1.0) };
    Look {
        color,
        core,
        halo: (halo * k).min(0.7),
        light: (light * k).min(0.7),
        orbiters,
        sparkles,
        turn: 14.0 / speed,
        pulse: 4.8 / speed,
        pulse_depth: if working { depth + 0.1 } else { depth },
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

/// The lights of one card's aura at time `t` (seconds; fixed under Reduce
/// motion), appended to `out`.
pub fn plan(card: Rectangle, l: &Look, t: f32, out: &mut Vec<Light>) {
    let wave = |period: f32, shift: f32| (TAU * (t / period + shift)).sin();
    // The halo: a breathing light field right under the card.
    let breath = 1.0 + l.pulse_depth * wave(l.pulse, 0.0);
    let inset = 2.0;
    out.push(Light {
        bounds: Rectangle {
            x: card.x + inset,
            y: card.y + inset + 3.0,
            width: (card.width - 2.0 * inset).max(1.0),
            height: (card.height - 2.0 * inset).max(1.0),
        },
        radius: 16.0,
        color: with_alpha(l.color, l.halo * breath),
        blur: 44.0,
    });
    // Lights orbiting the edge: the field turns and undulates.
    // Each is a band of light lying along the edge where it is, so the
    // field reads as light sliding around the card, not as spots.
    let n = l.orbiters.max(1) as f32;
    let per = 2.0 * (card.width + card.height);
    let long = (per * 0.16).clamp(90.0, 240.0);
    let thick = 18.0;
    for i in 0..l.orbiters {
        let u = (t / l.turn + i as f32 / n).rem_euclid(1.0);
        let (p, normal) = edge(card, u);
        let swell = 0.75 + 0.25 * wave(l.turn * 0.37, i as f32 / n);
        let len = long * (0.85 + 0.15 * swell);
        let (w, h) = if normal.x == 0.0 {
            (len, thick)
        } else {
            (thick, len)
        };
        let c = if i % 2 == 1 { l.core } else { l.color };
        out.push(Light {
            bounds: Rectangle {
                x: p.x - w / 2.0,
                y: p.y - h / 2.0,
                width: w,
                height: h,
            },
            radius: thick / 2.0,
            color: with_alpha(c, l.light * swell),
            blur: 40.0,
        });
    }
    // Sparkles drifting off the edge (epic, legendary): each rises, fades
    // in and out, then reappears elsewhere.
    let spark = mix_white(l.core, 0.55);
    for j in 0..l.sparkles {
        let cycle = 3.2 + 0.4 * (j % 3) as f32;
        let s = t / cycle + j as f32 * 0.618;
        let life = s.rem_euclid(1.0);
        let round = s.floor();
        let u = (j as f32 * 0.381 + round * 0.27).rem_euclid(1.0);
        let (p, normal) = edge(card, u);
        let d = 4.0 + life * 22.0;
        let a = (std::f32::consts::PI * life).sin() * 0.55;
        let size = 3.0;
        out.push(Light {
            bounds: Rectangle {
                x: p.x + normal.x * d - size / 2.0,
                y: p.y + normal.y * d - size / 2.0,
                width: size,
                height: size,
            },
            radius: size / 2.0,
            color: with_alpha(spark, a),
            blur: 6.0,
        });
    }
}

/// The point at `u` (0..1) along the card's edge, clockwise from the top
/// left, and the outward direction there.
fn edge(r: Rectangle, u: f32) -> (Point, Vector) {
    let per = 2.0 * (r.width + r.height);
    let mut d = u.rem_euclid(1.0) * per;
    if d < r.width {
        return (Point::new(r.x + d, r.y), Vector::new(0.0, -1.0));
    }
    d -= r.width;
    if d < r.height {
        return (Point::new(r.x + r.width, r.y + d), Vector::new(1.0, 0.0));
    }
    d -= r.height;
    if d < r.width {
        return (
            Point::new(r.x + r.width - d, r.y + r.height),
            Vector::new(0.0, 1.0),
        );
    }
    d -= r.width;
    (Point::new(r.x, r.y + r.height - d), Vector::new(-1.0, 0.0))
}

fn with_alpha(c: Color, a: f32) -> Color {
    Color {
        a: a.clamp(0.0, 1.0),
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
        rects,
        origin,
        now,
        hidden,
    })
}

struct Aura<'a> {
    content: Element<'a, Message>,
    items: Vec<Item>,
    rects: &'a RefCell<HashMap<String, Rectangle>>,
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
            let rects = self.rects.borrow();
            let mut lights = Vec::with_capacity(self.items.len() * MAX_LIGHTS);
            for it in &self.items {
                if let Some(r) = rects.get(&it.id) {
                    plan(*r, &look(it.rarity, it.working), t, &mut lights);
                }
            }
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
        // Common: a cool, near-pure white (not a grey).
        let c = look(Rarity::Common, false).color;
        assert!(c.r > 0.9 && c.g > 0.9 && c.b > 0.97, "{c:?}");
        assert!(c.b >= c.r);
        // Weakest but visible; legendary the strongest.
        let halo = |r| look(r, false).halo;
        assert!(halo(Rarity::Common) >= 0.1);
        for w in R.windows(2) {
            assert!(halo(w[0]) < halo(w[1]), "{:?} < {:?}", w[0], w[1]);
        }
        assert!(look(Rarity::Legendary, false).pulse_depth > look(Rarity::Epic, false).pulse_depth);
        // Sparkles only for epic and legendary.
        assert_eq!(
            R.map(|r| look(r, false).sparkles > 0),
            [false, false, true, true]
        );
    }

    #[test]
    fn working_is_stronger_and_faster() {
        for r in R {
            let (idle, busy) = (look(r, false), look(r, true));
            assert!(busy.halo > idle.halo && busy.light > idle.light);
            assert!(busy.turn < idle.turn && busy.pulse < idle.pulse);
            assert!(busy.pulse_depth > idle.pulse_depth);
        }
    }

    #[test]
    fn the_aura_moves_with_time_and_stands_still_when_reduced() {
        for r in R {
            assert_ne!(lights(r, false, 0.0), lights(r, false, 1.3), "{r:?} moves");
            assert!(lights(r, false, 0.0).len() <= MAX_LIGHTS);
        }
        // Reduce motion: the clock stays at 0, so every frame is the same.
        let o = Instant::now();
        let later = o + Duration::from_secs(7);
        assert_eq!(clock(o, later, true), 0.0);
        assert!(clock(o, later, false) > 6.9);
        assert_eq!(
            lights(Rarity::Legendary, true, clock(o, o, true)),
            lights(Rarity::Legendary, true, clock(o, later, true))
        );
        // ...and a working card still glows brighter.
        let a = |w| lights(Rarity::Epic, w, 0.0)[0].color.a;
        assert!(a(true) > a(false));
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
        // 600 frames of planning: well under a millisecond each, even in
        // a debug build.
        assert!(
            start.elapsed() < Duration::from_millis(600),
            "{:?}",
            start.elapsed()
        );
    }
}
