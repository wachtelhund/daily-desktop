//! The rarity aura (v0.8.3; v0.10.3 steady halo) behind the Ongoing cards and
//! around the full-page matter panel and the Quest window, in the matter's
//! rarity colour, like loot in a fantasy game.
//!
//! Per card: two halos hugging the edge, a tight bright one and a softer wider
//! one, both the card's own rounded (or square, for Quest) shape blurred by the
//! GPU into a smooth glow, even through the corners. Nothing travels, orbits or
//! twinkles along the border any more (v0.10.3): the light is steady. A working
//! matter breathes slowly in intensity only (the whole halo, never its place or
//! size). Nothing reaches further than [`MAX_REACH`] outside the card, so no
//! light bleeds onto a neighbour (the gap is 16 px).
//!
//! Cheap by construction: one layer behind ALL the cards draws [`MAX_LIGHTS`]
//! quads per card at the places the cards were last drawn (`App::card_rects`).
//! Only a working matter animates, by asking for the next frame from inside the
//! widget on each redraw: no app message, no view rebuild and no relayout per
//! frame, and no frames at all when nothing works, motion is reduced or the
//! window is not drawn (hidden windows get no redraws).
//!
//! Quest (v0.10.3): on the parchment the halos are much stronger and a crisp,
//! steady rim in the exact rarity colour traces the frame, so all four
//! rarities read clearly (a soft light glow alone washes out on parchment).
//!
//! Reduce motion: static; working cards still brighter.

use super::Message;
use crate::motion;
use crate::theme;
use daily_core::matters::Rarity;
use iced::{Border, Color, Element, Event, Length, Rectangle, Shadow, Size, Vector};
use iced_graphics::core::layout::{self, Layout};
use iced_graphics::core::widget::{self, Tree, Widget, tree};
use iced_graphics::core::{Clipboard, Shell, mouse, overlay, renderer, window};
use std::cell::RefCell;
use std::collections::HashMap;
use std::f32::consts::TAU;
use std::time::Instant;

/// The lights one card's aura draws: the wide halo, the tight halo and (Quest)
/// the crisp rim.
pub const MAX_LIGHTS: usize = 3;
/// How far any light may reach outside the card (glow included): it hugs the edge
/// and never reaches a neighbouring card (the gap is 16 px) or far into the page.
pub const MAX_REACH: f32 = 7.0;
/// Blur of the tight, bright inner halo (px).
pub const INNER_BLUR: f32 = 3.0;
/// Quest: width of the crisp rim just outside the frame (px), and its blur.
pub const RIM_W: f32 = 3.0;
pub const RIM_BLUR: f32 = 1.0;
/// Corner radius of the cards (and the detail panel) the halo follows.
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
/// breath), never sizes or places.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub color: Color,
    /// Alpha of the tight, bright halo right on the edge.
    pub inner: f32,
    /// Alpha of the softer, wider halo.
    pub halo: f32,
    /// Alpha of the crisp rim right outside the edge (Quest: light rarity
    /// colours vanish into the parchment without it; 0 = none, Classic).
    pub rim: f32,
    /// One breath (s) and its depth (0 = steady; working cards breathe).
    pub pulse: f32,
    pub pulse_depth: f32,
}

/// The aura of `r` (working = brighter and breathing) in the look being drawn.
pub fn look(r: Rarity, working: bool) -> Look {
    look_in(r, working, theme::quest())
}

/// The aura of `r` in Classic (`quest: false`) or Quest. Quest (v0.10.3) sits
/// on parchment, where a soft glow in a light colour washes out: there the
/// halos are much stronger and a crisp, steady rim in the exact rarity colour
/// traces the frame.
pub fn look_in(r: Rarity, working: bool, quest: bool) -> Look {
    let color = theme::rarity_color(r);
    let (inner, halo, rim): (f32, f32, f32) = match (quest, r) {
        (false, Rarity::Common) => (0.42, 0.26, 0.0),
        (false, Rarity::Rare) => (0.72, 0.46, 0.0),
        (false, Rarity::Epic) => (0.78, 0.50, 0.0),
        (false, Rarity::Legendary) => (0.86, 0.56, 0.0),
        (true, Rarity::Common) => (0.90, 0.70, 1.0),
        (true, Rarity::Rare) => (0.92, 0.72, 1.0),
        (true, Rarity::Epic) => (0.92, 0.74, 1.0),
        (true, Rarity::Legendary) => (0.95, 0.78, 1.0),
    };
    let k = if working { 1.2 } else { 1.0 };
    Look {
        color,
        inner: (inner * k).min(0.95),
        halo: (halo * k).min(0.85),
        rim,
        // A slow, calm breath of the whole halo.
        pulse: 3.2,
        pulse_depth: if working { 0.22 } else { 0.0 },
    }
}

/// One light: a soft shape, blurred into a glow.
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

/// The lights of one card's aura at time `t` (seconds; fixed under Reduce
/// motion), appended to `out`. Every light stays within [`MAX_REACH`] of `card`.
#[cfg(test)]
pub fn plan(card: Rectangle, l: &Look, t: f32, out: &mut Vec<Light>) {
    plan_with(card, CORNER, l, t, out);
}

/// [`plan`] for a shape with corners of radius `corner` (0 = square). The
/// geometry never depends on `t`: only the breath (alpha) does.
pub fn plan_with(card: Rectangle, corner: f32, l: &Look, t: f32, out: &mut Vec<Light>) {
    let breath = 1.0 + l.pulse_depth * (TAU * t / l.pulse).sin();
    let corner = corner.clamp(0.0, card.width.min(card.height) / 2.0);
    // The wide, soft halo (under the card, so only the rim shows).
    out.push(Light {
        bounds: card,
        radius: corner,
        color: with_alpha(l.color, l.halo * breath),
        blur: MAX_REACH,
    });
    // The tight, bright halo hugging the edge, on top of the wide one.
    out.push(Light {
        bounds: card,
        radius: corner,
        color: with_alpha(l.color, l.inner * breath),
        blur: INNER_BLUR,
    });
    // Quest: a crisp rim right outside the frame, steady (it never breathes).
    if l.rim > 0.0 {
        out.push(Light {
            bounds: Rectangle {
                x: card.x - RIM_W,
                y: card.y - RIM_W,
                width: card.width + 2.0 * RIM_W,
                height: card.height + 2.0 * RIM_W,
            },
            radius: if corner > 0.0 { corner + RIM_W } else { 0.0 },
            color: with_alpha(l.color, l.rim),
            blur: RIM_BLUR,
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
    /// Where the cards were when the aura was last drawn: the cards record
    /// their places while drawing (after the aura behind them), so after a
    /// layout change one more frame puts a static aura where they now are.
    seen: Vec<Option<Rectangle>>,
}

#[cfg(test)]
thread_local! {
    /// How often an aura layer was laid out (a test checks that animating
    /// does not lay out again).
    pub static LAYOUTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Aura<'_> {
    /// Only a working matter breathes; idle auras are static (no frames).
    fn animates(&self) -> bool {
        !self.hidden && !motion::reduced() && self.items.iter().any(|i| i.working)
    }

    /// The recorded places of this layer's cards (empty around own bounds).
    fn places(&self) -> Vec<Option<Rectangle>> {
        match self.rects {
            Some(r) => {
                let r = r.borrow();
                self.items.iter().map(|i| r.get(&i.id).copied()).collect()
            }
            None => Vec::new(),
        }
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
            let places = if self.hidden {
                Vec::new()
            } else {
                self.places()
            };
            let st = tree.state.downcast_mut::<State>();
            st.now = Some(*now);
            // The cards moved since the aura was drawn: one more frame.
            let moved = st.seen != places;
            st.seen = places;
            // The next frame, asked for here: no message, no relayout.
            if self.animates() || moved {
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
            // Forget the cards' places: the cards drawn next record theirs
            // again, so a card not drawn this frame (scrolled away, another
            // look's layout) never leaves a stale aura behind.
            if let Some(r) = self.rects {
                let mut m = r.borrow_mut();
                for it in &self.items {
                    m.remove(&it.id);
                }
            }
            for l in lights {
                // The fill sits under the content; only the blurred rim shows.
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
                    // The Quest rim is solid; the halos' fill only backs their glow.
                    if l.blur <= RIM_BLUR {
                        l.color
                    } else {
                        Color {
                            a: l.color.a * 0.5,
                            ..l.color
                        }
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
    use iced::Point;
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

    fn geometry(v: &[Light]) -> Vec<(Rectangle, f32, f32)> {
        v.iter().map(|l| (l.bounds, l.radius, l.blur)).collect()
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
        // Every light of a card is in its rarity colour.
        for r in R {
            for l in lights(r, false, 0.0) {
                assert_eq!(hex(l.color), hex(look(r, false).color), "{r:?}");
            }
        }
        // Rarer = brighter.
        for w in R.windows(2) {
            let (a, b) = (look(w[0], false), look(w[1], false));
            assert!(
                a.inner < b.inner && a.halo < b.halo,
                "{:?} < {:?}",
                w[0],
                w[1]
            );
        }
    }

    /// v0.10.3: the glow itself is stronger than before. The old peaks per
    /// rarity (the brightest band light, idle) were 0.20 / 0.50 / 0.56 / 0.64
    /// and the old halo 0.16 / 0.34 / 0.40 / 0.46.
    #[test]
    fn the_glow_is_stronger_than_before() {
        let old_peak = [0.20, 0.50, 0.56, 0.64];
        let old_halo = [0.16, 0.34, 0.40, 0.46];
        for (i, r) in R.into_iter().enumerate() {
            let v = lights(r, false, 0.0);
            let peak = v.iter().map(|l| l.color.a).fold(0.0, f32::max);
            assert!(peak > old_peak[i], "{r:?} peak {peak}");
            assert!(look(r, false).halo > old_halo[i], "{r:?} halo");
            // A tight bright halo and a softer wider one (Classic: no rim).
            assert_eq!(v.len(), 2);
            assert!(v[0].blur > v[1].blur && v[1].color.a > v[0].color.a);
        }
    }

    /// Nothing moves round the perimeter: the geometry is identical at any time,
    /// idle or working.
    #[test]
    fn no_moving_light() {
        for r in R {
            for working in [false, true] {
                let g0 = geometry(&lights(r, working, 0.0));
                for k in 1..200 {
                    let t = k as f32 * 0.037;
                    assert_eq!(
                        geometry(&lights(r, working, t)),
                        g0,
                        "{r:?} {working} t={t}"
                    );
                }
            }
            // Idle is perfectly static, alpha included.
            assert_eq!(lights(r, false, 0.0), lights(r, false, 2.7));
        }
    }

    #[test]
    fn halo_never_reaches_a_neighbour() {
        let c = card();
        for r in R {
            for working in [false, true] {
                for k in 0..100 {
                    for l in lights(r, working, k as f32 * 0.07) {
                        assert!((0.0..=1.0).contains(&l.color.a), "{r:?} {}", l.color.a);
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
    /// brighter and breathing slowly.
    #[test]
    fn working_breathes_in_alpha_only() {
        for r in R {
            for k in 0..40 {
                let t = k as f32 * 0.13;
                assert_eq!(
                    geometry(&lights(r, false, t)),
                    geometry(&lights(r, true, t))
                );
            }
            let a = |w: bool, t: f32| lights(r, w, t)[1].color.a;
            assert!((a(true, 0.8) - a(true, 2.4)).abs() > 0.02, "{r:?} breathes");
            assert!(a(true, 0.0) > a(false, 0.0));
        }
    }

    #[test]
    fn reduce_motion_is_static() {
        let o = Instant::now();
        let later = o + Duration::from_secs(7);
        assert_eq!(clock(o, later, true), 0.0);
        assert!(clock(o, later, false) > 6.9);
        assert_eq!(
            lights(Rarity::Legendary, true, clock(o, o, true)),
            lights(Rarity::Legendary, true, clock(o, later, true))
        );
        // Static, and a working card is still brighter.
        let a = |w| lights(Rarity::Epic, w, 0.0)[1].color.a;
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
        assert_eq!(v.len(), 2);
        assert!(v.iter().all(|l| l.bounds == panel && l.radius == CORNER));
        assert_eq!(v[0].color.r, look(Rarity::Epic, false).color.r);
        let busy = lights_for(&[item(true)], None, panel, CORNER, 0.0);
        assert!(busy[1].color.a > v[1].color.a, "brighter while working");
        // In the cards layer an unknown card draws nothing.
        assert!(lights_for(&[item(false)], Some(&HashMap::new()), panel, CORNER, 0.5).is_empty());
    }

    /// Quest's matter window is square: the halo has square corners too.
    #[test]
    fn square_corners_for_the_quest_window() {
        let w = Rectangle::new(Point::new(40.0, 80.0), Size::new(900.0, 500.0));
        for working in [false, true] {
            let mut v = vec![];
            plan_with(w, 0.0, &look(Rarity::Legendary, working), 1.0, &mut v);
            assert!(v.iter().all(|l| l.radius == 0.0 && l.bounds == w));
            assert!(v.iter().all(|l| l.blur <= MAX_REACH));
        }
        let item = Item {
            id: "m".into(),
            rarity: Rarity::Rare,
            working: false,
        };
        assert!(
            lights_for(&[item], None, w, 0.0, 0.0)
                .iter()
                .all(|l| l.radius == 0.0)
        );
        // A radius larger than the shape is clamped (smooth, never inverted).
        let mut v = vec![];
        plan_with(
            Rectangle::new(Point::ORIGIN, Size::new(40.0, 20.0)),
            99.0,
            &look(Rarity::Rare, false),
            0.0,
            &mut v,
        );
        assert!(v.iter().all(|l| l.radius == 10.0));
    }

    /// Frame work is a fixed number of quads per card, whatever the layout.
    #[test]
    fn frame_work_is_bounded_per_card() {
        let mut v = Vec::with_capacity(15 * MAX_LIGHTS);
        let start = Instant::now();
        for f in 0..600 {
            v.clear();
            for i in 0..15 {
                let c = Rectangle::new(
                    Point::new((i % 2) as f32 * 520.0, (i / 2) as f32 * 300.0),
                    Size::new(500.0, 280.0),
                );
                plan(c, &look(R[i % 4], i % 3 == 0), f as f32 / 60.0, &mut v);
            }
            assert!(v.len() <= 15 * MAX_LIGHTS);
        }
        assert!(
            start.elapsed() < Duration::from_millis(500),
            "{:?}",
            start.elapsed()
        );
    }

    /// Quest: on parchment every rarity gets much stronger halos and a crisp,
    /// steady rim in its exact colour, square for the Quest window, never
    /// past MAX_REACH and never breathing in place.
    #[test]
    fn quest_glow_is_clearly_visible_on_parchment() {
        let c = card();
        for r in R {
            let (classic, quest) = (look_in(r, false, false), look_in(r, false, true));
            assert_eq!(quest.color, classic.color, "{r:?} exact colour");
            assert!(quest.inner >= classic.inner && quest.halo > classic.halo + 0.1);
            assert!(quest.halo >= 0.7 && quest.rim == 1.0 && classic.rim == 0.0);
            for working in [false, true] {
                let l = look_in(r, working, true);
                let mut v = vec![];
                plan_with(c, CORNER, &l, 0.0, &mut v);
                assert_eq!(v.len(), MAX_LIGHTS);
                let rim = v[2];
                assert_eq!(rim.color, Color { a: 1.0, ..l.color }, "no grey, no tint");
                assert!(rim.blur <= RIM_BLUR && rim.radius == CORNER + RIM_W);
                let g0: Vec<_> = v.iter().map(|l| (l.bounds, l.radius, l.blur)).collect();
                for k in 1..50 {
                    let mut w = vec![];
                    plan_with(c, CORNER, &l, k as f32 * 0.21, &mut w);
                    let g: Vec<_> = w.iter().map(|l| (l.bounds, l.radius, l.blur)).collect();
                    assert_eq!(g, g0, "steady");
                    assert_eq!(w[2].color.a, 1.0, "the rim never breathes");
                    for x in &w {
                        let e = x.extent();
                        assert!(
                            e.x >= c.x - MAX_REACH - 1e-3
                                && e.y >= c.y - MAX_REACH - 1e-3
                                && e.x + e.width <= c.x + c.width + MAX_REACH + 1e-3
                                && e.y + e.height <= c.y + c.height + MAX_REACH + 1e-3,
                            "{r:?}: {e:?}"
                        );
                    }
                }
            }
            // The Quest window: square rim too.
            let mut v = vec![];
            plan_with(c, 0.0, &look_in(r, false, true), 0.0, &mut v);
            assert!(v.iter().all(|l| l.radius == 0.0));
        }
        // `look` follows the look being drawn (thread-local).
        theme::set_kind(theme::Kind::Quest);
        let q = look(Rarity::Rare, false);
        theme::set_kind(theme::Kind::Classic);
        assert_eq!(q, look_in(Rarity::Rare, false, true));
        assert_eq!(
            look(Rarity::Rare, false),
            look_in(Rarity::Rare, false, false)
        );
    }

    /// A card that is not drawn (scrolled away, or laid out for the other
    /// look) loses its recorded place: no stale aura on the next frame.
    #[test]
    fn places_of_cards_not_drawn_are_forgotten() {
        let rects = RefCell::new(HashMap::from([(
            "gone".to_owned(),
            Rectangle::new(Point::new(10.0, 10.0), Size::new(100.0, 60.0)),
        )]));
        let item = Item {
            id: "gone".into(),
            rarity: Rarity::Common,
            working: false,
        };
        let now = Instant::now();
        let el = layer(
            iced::widget::Space::new(),
            vec![item],
            &rects,
            now,
            now,
            false,
        );
        let mut sim =
            iced_test::Simulator::with_size(crate::ui::snap::settings(), crate::ui::snap::SIZE, el);
        let _ = sim.snapshot(&theme::theme());
        assert!(rects.borrow().is_empty());
    }
}
