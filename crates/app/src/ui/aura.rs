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
//! Quest (v0.10.4): no line around the frame. A feathered bloom of several
//! low-alpha layers radiates from behind the dark bevelled frame onto the
//! parchment and a faint glint in the same colour catches the bezel's outer
//! edge (drawn over the card): an enchanted frame. Common: no bloom, only an
//! ultra-subtle ivory glint. Tokens: `theme::quest_style::aura`.
//!
//! Quest, alive (v0.10.6): the bloom breathes and a few soft lobes swell and
//! drift along the frame (`ui::aura_life`), each card on its own phase, so
//! the glow wanders organically instead of standing still. No conic sweep,
//! nothing travels round the frame. It redraws at `qa::LIFE_FPS` only while
//! such a card is drawn and the window is on screen, focused or not (v0.10.7:
//! it used to freeze whenever another app had focus); minimized, hidden or
//! fully covered it pauses on a frozen clock and resumes where it stopped.
//! v0.10.7: much wider, brighter and deeper (the breath also swells the
//! widest layer), and Common gets a faint warm ember while its matter
//! needs you or works (otherwise none).
//!
//! Reduce motion: static; working cards still brighter.

use super::Message;
use super::aura_life as life;
use crate::motion;
use crate::theme;
use crate::theme::quest_style::aura as qa;
use daily_core::matters::Rarity;
use iced::{Border, Color, Element, Event, Length, Rectangle, Shadow, Size, Vector};
use iced_graphics::core::layout::{self, Layout};
use iced_graphics::core::widget::{self, Tree, Widget, tree};
use iced_graphics::core::{Clipboard, Shell, mouse, overlay, renderer, window};
use std::cell::RefCell;
use std::collections::HashMap;
use std::f32::consts::TAU;
use std::time::{Duration, Instant};

/// The most lights one card's aura draws: Classic the wide and the tight
/// halo; Quest three bloom layers, the glint and the living lobes.
pub const MAX_LIGHTS: usize = 1 + qa::BLOOM_LAYERS + life::LOBES;
/// How far any light may reach outside the card (glow included): it hugs the edge
/// and never reaches a neighbouring card (the gap is 16 px) or far into the page.
pub const MAX_REACH: f32 = 7.0;
/// Blur of the tight, bright inner halo (px).
pub const INNER_BLUR: f32 = 3.0;
/// Corner radius of the cards (and the detail panel) the halo follows.
pub const CORNER: f32 = theme::radius::LG;

/// One card's aura: which card (matter id), its rarity, and whether its
/// matter is working (0.8.1 working state).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: String,
    pub rarity: Rarity,
    pub working: bool,
    /// The matter waits for the user: Quest's living glow breathes a little
    /// deeper and brighter.
    pub needs_you: bool,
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
    /// Quest: alphas of the feathered bloom layers (per
    /// `quest_style::aura::BLOOM_BLUR`; all 0 in Classic).
    pub bloom: [f32; qa::BLOOM_LAYERS],
    /// Quest: how far the two tight bloom layers sit out from the frame (px).
    pub spread: f32,
    /// Quest: how far the widest bloom layer sits out from the frame (px),
    /// at the peak of a breath.
    pub wide: f32,
    /// Quest: alpha of the glint on the bezel (0 = none, Classic), and its colour.
    pub glint: f32,
    pub glint_color: Color,
    /// One breath (s) and its depth (0 = steady; working cards breathe).
    pub pulse: f32,
    pub pulse_depth: f32,
    /// Quest: the rarity, for the living glow's breath (see `alive`).
    pub rarity: Rarity,
    /// Quest: the glow lives (breathes, lobes drift); false in Classic and
    /// for Common.
    pub alive: bool,
    /// Quest: the lobes' peak alpha and colour (0 = none).
    pub lobe: f32,
    pub lobe_color: Color,
}

/// The aura of `r` (working = brighter and breathing) in the look being
/// drawn, for a matter that needs you (`needs_you`; Quest only) or not.
pub fn look(r: Rarity, working: bool, needs_you: bool) -> Look {
    look_for(r, working, needs_you, theme::quest())
}

/// The aura of `r` in Classic (`quest: false`) or Quest, for a matter that
/// does not need you.
#[cfg(test)]
pub fn look_in(r: Rarity, working: bool, quest: bool) -> Look {
    look_for(r, working, false, quest)
}

/// The aura of `r` in Classic (`quest: false`) or Quest. Quest (v0.10.4)
/// sits on parchment inside a dark bevelled frame: a feathered bloom and a
/// glint on the bezel instead of the two Classic halos. Quest Common gets
/// its faint ember while it needs you or works (v0.10.7). Classic ignores
/// `needs_you`.
pub fn look_for(r: Rarity, working: bool, needs_you: bool, quest: bool) -> Look {
    let ember = quest && r == Rarity::Common && (working || needs_you);
    let color = if ember {
        qa::EMBER
    } else {
        theme::rarity_color(r)
    };
    let k = if working { 1.2 } else { 1.0 };
    let (inner, halo, bloom, spread, wide, glint) = if quest {
        let q = qa::layers(r);
        let b = if ember { qa::EMBER_BLOOM } else { q.bloom };
        (
            0.0,
            0.0,
            b.map(|a| (a * k).min(0.95)),
            q.spread,
            q.wide,
            (q.glint * k).min(0.7),
        )
    } else {
        let (inner, halo): (f32, f32) = match r {
            Rarity::Common => (0.42, 0.26),
            Rarity::Rare => (0.72, 0.46),
            Rarity::Epic => (0.78, 0.50),
            Rarity::Legendary => (0.86, 0.56),
        };
        (inner, halo, [0.0; qa::BLOOM_LAYERS], 0.0, 0.0, 0.0)
    };
    Look {
        color,
        inner: (inner * k).min(0.95),
        halo: (halo * k).min(0.85),
        bloom,
        spread,
        wide,
        glint,
        glint_color: qa::glint_color(r, theme::rarity_color(r)),
        // A slow, calm breath of the whole halo.
        pulse: 3.2,
        pulse_depth: if working { 0.22 } else { 0.0 },
        rarity: r,
        alive: quest && (r != Rarity::Common || ember),
        lobe: if ember {
            qa::EMBER_LOBE
        } else if quest {
            (qa::lobe_alpha(r) * k).min(0.95)
        } else {
            0.0
        },
        lobe_color: if ember {
            qa::EMBER_HEART
        } else {
            qa::lobe_color(r, color)
        },
    }
}

/// The living glow's state for one card: its own clock (paused while the
/// window is off screen), its seed and whether motion is reduced.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Life {
    pub t: f32,
    pub seed: f32,
    pub needs_you: bool,
    pub reduced: bool,
}

impl Life {
    /// A still glow (seed 0, time 0): what Classic and the old API use.
    #[cfg(test)]
    pub const STILL: Life = Life {
        t: 0.0,
        seed: 0.0,
        needs_you: false,
        reduced: true,
    };
}

/// One light: a soft shape, blurred into a glow.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Light {
    pub bounds: Rectangle,
    pub radius: f32,
    pub color: Color,
    pub blur: f32,
    /// Quest: a hairline glint drawn over the card (on its bezel), not a
    /// glow behind it.
    pub glint: bool,
    /// Quest: one of the living lobes (a soft swell on the frame's edge).
    pub lobe: bool,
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

/// [`plan`] for a shape with corners of radius `corner` (0 = square), with
/// a still living glow. Its geometry never depends on `t`: only the working
/// breath (alpha) does.
#[cfg(test)]
pub fn plan_with(card: Rectangle, corner: f32, l: &Look, t: f32, out: &mut Vec<Light>) {
    plan_alive(card, corner, l, t, Life::STILL, out);
}

/// [`plan_with`] with the living glow at `lv` (Quest; ignored when the look
/// is not `alive`): the bloom and glint breathe and the lobes swell and
/// drift along the frame.
pub fn plan_alive(card: Rectangle, corner: f32, l: &Look, t: f32, lv: Life, out: &mut Vec<Light>) {
    let pulse = 1.0 + l.pulse_depth * (TAU * t / l.pulse).sin();
    let alive = if l.alive {
        life::breath(lv.t, lv.seed, lv.needs_you, lv.reduced)
    } else {
        1.0
    };
    // The widest layer sits spread out from the frame; it draws in as the
    // breath ebbs and swells back out (never inside the frame).
    let wide = if l.alive {
        (l.wide - qa::SWELL * (1.0 - life::level(lv.t, lv.seed, lv.reduced))).max(0.0)
    } else {
        l.wide
    };
    let breath = pulse * alive;
    let corner = corner.clamp(0.0, card.width.min(card.height) / 2.0);
    let halo = |alpha: f32, blur: f32, radius: f32| Light {
        bounds: card,
        radius,
        color: with_alpha(l.color, alpha * breath),
        blur,
        glint: false,
        lobe: false,
    };
    if l.halo > 0.0 || l.inner > 0.0 {
        // The wide, soft halo (under the card, so only the rim shows).
        out.push(halo(l.halo, MAX_REACH, corner));
        // The tight, bright halo hugging the edge, on top of the wide one.
        out.push(halo(l.inner, INNER_BLUR, corner));
    }
    // Quest: the feathered bloom, widest layer first, following the square
    // frame (the blur rounds it smoothly through the corners).
    let qc = corner.min(qa::CORNER);
    for (i, (a, blur)) in l.bloom.into_iter().zip(qa::BLOOM_BLUR).enumerate() {
        if a > 0.0 {
            let mut h = halo(a, blur, qc);
            if i > 1 && l.spread > 0.0 {
                let s = l.spread;
                h.bounds = Rectangle {
                    x: card.x - s,
                    y: card.y - s,
                    width: card.width + 2.0 * s,
                    height: card.height + 2.0 * s,
                };
                h.radius = if qc > 0.0 { qc + s } else { 0.0 };
            }
            // The two wide layers: spread out (the second half as far),
            // swelling with the breath.
            let w = match i {
                0 => wide,
                1 => wide / 2.0,
                _ => 0.0,
            };
            if w > 0.0 {
                h.bounds = Rectangle {
                    x: card.x - w,
                    y: card.y - w,
                    width: card.width + 2.0 * w,
                    height: card.height + 2.0 * w,
                };
                h.radius = if qc > 0.0 { qc + w } else { 0.0 };
            }
            out.push(h);
        }
    }
    // Quest: the living lobes, soft swells of richer light on the frame.
    if l.alive && l.lobe > 0.0 {
        for lobe in life::lobes(lv.t, lv.seed, lv.reduced) {
            let a = l.lobe * (qa::LOBE_REST + (1.0 - qa::LOBE_REST) * lobe.level) * pulse * alive;
            out.push(Light {
                bounds: lobe_rect(card, lobe.at),
                // Square shapes (the Quest window) stay square; the blur
                // feathers the band's ends either way.
                radius: if qc > 0.0 {
                    (qa::LOBE_IN + qa::LOBE_OUT) / 2.0
                } else {
                    0.0
                },
                color: with_alpha(l.lobe_color, a),
                blur: qa::LOBE_BLUR,
                glint: false,
                lobe: true,
            });
        }
    }
    // Quest: the glint on the bezel's outer edge, over the card.
    if l.glint > 0.0 {
        let i = qa::GLINT_INSET;
        out.push(Light {
            bounds: Rectangle {
                x: card.x + i,
                y: card.y + i,
                width: (card.width - 2.0 * i).max(0.0),
                height: (card.height - 2.0 * i).max(0.0),
            },
            radius: 0.0,
            color: with_alpha(l.glint_color, l.glint * breath),
            blur: 0.0,
            glint: true,
            lobe: false,
        });
    }
}

/// A lobe's shape at `at` (0..1 of the perimeter, clockwise from the top
/// left): a short band along that edge, from under the frame to just
/// outside it, kept within the edge's span (it never rounds a corner), so
/// blurred it stays within `qa::REACH`.
pub fn lobe_rect(card: Rectangle, at: f32) -> Rectangle {
    let (w, h) = (card.width.max(0.0), card.height.max(0.0));
    let len = (qa::LOBE_LEN * (w + h)).clamp(qa::LOBE_LEN_MIN, qa::LOBE_LEN_MAX);
    let s = at.rem_euclid(1.0) * 2.0 * (w + h);
    let thick = qa::LOBE_IN + qa::LOBE_OUT;
    // Centre `c` along an edge spanning [lo, lo + span], clamped inside it.
    let along = |lo: f32, span: f32, c: f32| {
        let l = len.min(span);
        // (`max`: `lo + span - span` may round below `lo`.)
        ((c - l / 2.0).clamp(lo, (lo + span - l).max(lo)), l)
    };
    if s < w {
        let (x, l) = along(card.x, w, card.x + s);
        Rectangle::new(
            iced::Point::new(x, card.y - qa::LOBE_OUT),
            Size::new(l, thick),
        )
    } else if s < w + h {
        let (y, l) = along(card.y, h, card.y + s - w);
        Rectangle::new(
            iced::Point::new(card.x + w - qa::LOBE_IN, y),
            Size::new(thick, l),
        )
    } else if s < 2.0 * w + h {
        let (x, l) = along(card.x, w, card.x + w - (s - w - h));
        Rectangle::new(
            iced::Point::new(x, card.y + h - qa::LOBE_IN),
            Size::new(l, thick),
        )
    } else {
        let (y, l) = along(card.y, h, card.y + h - (s - 2.0 * w - h));
        Rectangle::new(
            iced::Point::new(card.x - qa::LOBE_OUT, y),
            Size::new(thick, l),
        )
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
/// while the cards move (no aura where a card no longer is). `on_screen`:
/// the window is visible (`motion::Clock::visible`, focused or not); off
/// screen the living glow pauses.
pub fn layer<'a>(
    content: impl Into<Element<'a, Message>>,
    items: Vec<Item>,
    rects: &'a RefCell<HashMap<String, Rectangle>>,
    origin: Instant,
    now: Instant,
    hidden: bool,
    on_screen: bool,
) -> Element<'a, Message> {
    Element::new(Aura {
        content: content.into(),
        items,
        rects: Some(rects),
        corner: CORNER,
        reach: f32::INFINITY,
        origin,
        now,
        hidden,
        on_screen,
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
    on_screen: bool,
) -> Element<'a, Message> {
    around_within(content, item, corner, f32::INFINITY, origin, now, on_screen)
}

/// [`around`] with no light reaching further than `reach` outside the panel
/// (the Quest window sits in a narrow margin: its widest bloom layer would
/// spill onto the stone frame as a flat band).
pub fn around_within<'a>(
    content: impl Into<Element<'a, Message>>,
    item: Item,
    corner: f32,
    reach: f32,
    origin: Instant,
    now: Instant,
    on_screen: bool,
) -> Element<'a, Message> {
    Element::new(Aura {
        content: content.into(),
        items: vec![item],
        rects: None,
        corner,
        reach,
        origin,
        now,
        hidden: false,
        on_screen,
    })
}

/// The lights the layer draws for `items` at time `t` (the living glow at
/// `life_t`, still under `reduced`): at the recorded `rects`, or
/// (`rects: None`) around `own`, the content's bounds. Glows blurred further
/// than `reach` are left out.
#[allow(clippy::too_many_arguments)]
pub fn lights_for(
    items: &[Item],
    rects: Option<&HashMap<String, Rectangle>>,
    own: Rectangle,
    corner: f32,
    reach: f32,
    t: f32,
    life_t: f32,
    reduced: bool,
) -> Vec<Light> {
    let mut lights = Vec::with_capacity(items.len() * MAX_LIGHTS);
    for it in items {
        let r = match rects {
            Some(m) => m.get(&it.id).copied(),
            None => Some(own),
        };
        if let Some(r) = r {
            let lv = Life {
                t: life_t,
                seed: life::seed(&it.id),
                needs_you: it.needs_you,
                reduced,
            };
            let l = look(it.rarity, it.working, it.needs_you);
            plan_alive(r, corner, &l, t, lv, &mut lights);
        }
    }
    lights.retain(|l| l.blur <= reach);
    lights
}

struct Aura<'a> {
    content: Element<'a, Message>,
    items: Vec<Item>,
    /// Where the cards were drawn (`None`: around this widget's own content).
    rects: Option<&'a RefCell<HashMap<String, Rectangle>>>,
    /// Corner radius the path follows.
    corner: f32,
    /// The furthest any glow may reach outside.
    reach: f32,
    origin: Instant,
    /// The app's clock at build: the aura's time until its first redraw
    /// (and in snapshots, which draw without one).
    now: Instant,
    hidden: bool,
    /// The window is on screen (focused or not): the living glow runs.
    on_screen: bool,
}

#[derive(Default)]
struct State {
    /// The last redraw's time.
    now: Option<Instant>,
    /// Where the cards were when the aura was last drawn: the cards record
    /// their places while drawing (after the aura behind them), so after a
    /// layout change one more frame puts a static aura where they now are.
    seen: Vec<Option<Rectangle>>,
    /// The living glow's pause: since when the window is off screen
    /// (minimized, hidden, covered), and how long it was paused before (its
    /// clock stands still meanwhile, so it resumes where it stopped, without
    /// a jump). Focus plays no part (v0.10.7).
    paused_at: Option<Instant>,
    paused: Duration,
}

impl State {
    /// The living glow's clock at `now`: the aura clock minus every pause.
    fn life_t(&self, origin: Instant, now: Instant) -> f32 {
        let now = self.paused_at.map_or(now, |p| p.min(now));
        now.saturating_duration_since(origin)
            .saturating_sub(self.paused)
            .as_secs_f32()
    }

    /// Follow the window being on screen or not at `now`. True when the
    /// glow just resumed.
    fn track(&mut self, on_screen: bool, now: Instant) -> bool {
        match (on_screen, self.paused_at) {
            (false, None) => self.paused_at = Some(now),
            (true, Some(p)) => {
                self.paused += now.saturating_duration_since(p);
                self.paused_at = None;
                return true;
            }
            _ => {}
        }
        false
    }
}

#[cfg(test)]
thread_local! {
    /// Tests: draw no aura at all (the bare page, to measure the glow against).
    pub static OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// How often an aura layer was laid out (a test checks that animating
    /// does not lay out again).
    pub static LAYOUTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Aura<'_> {
    /// A working matter breathes every frame.
    fn animates(&self) -> bool {
        !self.hidden && self.on_screen && !motion::reduced() && self.items.iter().any(|i| i.working)
    }

    /// Quest: a card whose glow lives (Rare and up, or Common's ember) asks
    /// for `LIFE_FPS` while the window is on screen, focused or not.
    /// Classic: never.
    fn lives(&self) -> bool {
        !self.hidden
            && self.on_screen
            && !motion::reduced()
            && self
                .items
                .iter()
                .any(|i| look(i.rarity, false, i.needs_you).alive)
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
        // Off screen (minimized, hidden, covered) the glow's clock stops;
        // back on screen it resumes where it stopped. Losing focus alone
        // changes nothing: the window is still seen (v0.10.7).
        let at = match event {
            Event::Window(window::Event::RedrawRequested(now)) => *now,
            _ => Instant::now(),
        };
        if tree.state.downcast_mut::<State>().track(self.on_screen, at) {
            shell.request_redraw();
        }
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
            } else if self.lives() {
                shell.request_redraw_at(*now + Duration::from_secs_f32(1.0 / qa::LIFE_FPS));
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
        let reduced = motion::reduced();
        #[cfg(test)]
        let hidden = self.hidden || OFF.with(std::cell::Cell::get);
        #[cfg(not(test))]
        let hidden = self.hidden;
        let (t, life_t) = if hidden {
            (0.0, 0.0)
        } else {
            let st = tree.state.downcast_ref::<State>();
            let now = st.now.map_or(self.now, |s| s.max(self.now));
            let life_t = if reduced {
                0.0
            } else {
                st.life_t(self.origin, now)
            };
            (clock(self.origin, now, reduced), life_t)
        };
        if !hidden {
            let rects = self.rects.map(RefCell::borrow);
            let lights = lights_for(
                &self.items,
                rects.as_deref(),
                layout.bounds(),
                self.corner,
                self.reach,
                t,
                life_t,
                reduced,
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
            for l in lights.iter().filter(|l| !l.glint) {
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
        if !hidden {
            // Quest: the glints sit on the frames just drawn, at the places
            // the cards recorded this frame (no lag while scrolling).
            let rects = self.rects.map(RefCell::borrow);
            for l in lights_for(
                &self.items,
                rects.as_deref(),
                layout.bounds(),
                self.corner,
                self.reach,
                t,
                life_t,
                reduced,
            )
            .into_iter()
            .filter(|l| l.glint)
            {
                <iced::Renderer as renderer::Renderer>::fill_quad(
                    renderer,
                    renderer::Quad {
                        bounds: l.bounds,
                        border: Border {
                            color: l.color,
                            width: qa::GLINT_W,
                            radius: 0.0.into(),
                        },
                        shadow: Shadow::default(),
                        snap: true,
                    },
                    Color::TRANSPARENT,
                );
            }
        }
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
        plan(card(), &look(r, working, false), t, &mut v);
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
        assert_eq!(
            hex(look(Rarity::Rare, false, false).color),
            (0x00, 0x70, 0xdd)
        );
        assert_eq!(
            hex(look(Rarity::Epic, false, false).color),
            (0xa3, 0x35, 0xee)
        );
        assert_eq!(
            hex(look(Rarity::Legendary, false, false).color),
            (0xff, 0x80, 0x00)
        );
        let c = look(Rarity::Common, false, false).color;
        assert!(c.r > 0.9 && c.g > 0.9 && c.b > 0.97, "{c:?}");
        // Every light of a card is in its rarity colour.
        for r in R {
            for l in lights(r, false, 0.0) {
                assert_eq!(hex(l.color), hex(look(r, false, false).color), "{r:?}");
            }
        }
        // Rarer = brighter.
        for w in R.windows(2) {
            let (a, b) = (look(w[0], false, false), look(w[1], false, false));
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
            assert!(look(r, false, false).halo > old_halo[i], "{r:?} halo");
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
            needs_you: false,
        };
        let v = lights_for(
            &[item(false)],
            None,
            panel,
            CORNER,
            f32::INFINITY,
            0.5,
            0.0,
            true,
        );
        assert_eq!(v.len(), 2);
        assert!(v.iter().all(|l| l.bounds == panel && l.radius == CORNER));
        assert_eq!(v[0].color.r, look(Rarity::Epic, false, false).color.r);
        let busy = lights_for(
            &[item(true)],
            None,
            panel,
            CORNER,
            f32::INFINITY,
            0.0,
            0.0,
            true,
        );
        assert!(busy[1].color.a > v[1].color.a, "brighter while working");
        // In the cards layer an unknown card draws nothing.
        assert!(
            lights_for(
                &[item(false)],
                Some(&HashMap::new()),
                panel,
                CORNER,
                f32::INFINITY,
                0.5,
                0.0,
                true,
            )
            .is_empty()
        );
    }

    /// Quest's matter window is square: the halo has square corners too.
    #[test]
    fn square_corners_for_the_quest_window() {
        let w = Rectangle::new(Point::new(40.0, 80.0), Size::new(900.0, 500.0));
        for working in [false, true] {
            let mut v = vec![];
            plan_with(
                w,
                0.0,
                &look(Rarity::Legendary, working, false),
                1.0,
                &mut v,
            );
            assert!(v.iter().all(|l| l.radius == 0.0 && l.bounds == w));
            assert!(v.iter().all(|l| l.blur <= MAX_REACH));
        }
        let item = Item {
            id: "m".into(),
            rarity: Rarity::Rare,
            working: false,
            needs_you: false,
        };
        assert!(
            lights_for(&[item], None, w, 0.0, f32::INFINITY, 0.0, 0.0, true)
                .iter()
                .all(|l| l.radius == 0.0)
        );
        // A radius larger than the shape is clamped (smooth, never inverted).
        let mut v = vec![];
        plan_with(
            Rectangle::new(Point::ORIGIN, Size::new(40.0, 20.0)),
            99.0,
            &look(Rarity::Rare, false, false),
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
                plan(
                    c,
                    &look(R[i % 4], i % 3 == 0, false),
                    f as f32 / 60.0,
                    &mut v,
                );
            }
            assert!(v.len() <= 15 * MAX_LIGHTS);
        }
        assert!(
            start.elapsed() < Duration::from_millis(500),
            "{:?}",
            start.elapsed()
        );
        // Quest's living glow: the same bound, every card alive.
        let start = Instant::now();
        for f in 0..600 {
            v.clear();
            let t = f as f32 / 60.0;
            for i in 0..15 {
                let c = Rectangle::new(
                    Point::new((i % 2) as f32 * 520.0, (i / 2) as f32 * 300.0),
                    Size::new(500.0, 280.0),
                );
                let lv = Life {
                    t,
                    seed: i as f32 / 15.0,
                    needs_you: i % 2 == 0,
                    reduced: false,
                };
                plan_alive(
                    c,
                    CORNER,
                    &look_in(R[i % 4], i % 3 == 0, true),
                    t,
                    lv,
                    &mut v,
                );
            }
            assert!(v.len() <= 15 * MAX_LIGHTS);
        }
        let el = start.elapsed();
        eprintln!("living glow: 15 cards x 600 frames planned in {el:?}");
        assert!(el < Duration::from_millis(500), "{el:?}");
    }

    /// Quest (v0.10.4): no solid line anywhere. Rare, Epic and Legendary get
    /// a feathered bloom of three layers (widest = the full reach, half the
    /// card gap) in the exact rarity colour plus a faint glint on the bezel;
    /// Common only a faint ivory glint. Square for the Quest window, steady
    /// in place, breathing in alpha only while working.
    #[test]
    fn quest_glow_is_a_feathered_bloom_not_a_line() {
        let c = card();
        for r in R {
            let (classic, quest) = (look_in(r, false, false), look_in(r, false, true));
            assert_eq!(quest.color, classic.color, "{r:?} exact colour");
            assert_eq!(
                (classic.bloom, classic.glint),
                ([0.0; qa::BLOOM_LAYERS], 0.0)
            );
            assert_eq!((quest.inner, quest.halo), (0.0, 0.0), "no Classic halos");
            for working in [false, true] {
                let l = look_in(r, working, true);
                let mut v = vec![];
                plan_with(c, CORNER, &l, 0.0, &mut v);
                assert!(v.len() <= MAX_LIGHTS);
                let (lobes, v): (Vec<Light>, Vec<Light>) = v.iter().partition(|l| l.lobe);
                // Common lives only as an ember while it works or needs you.
                let still_common = r == Rarity::Common && !working;
                let expect = if still_common { 0 } else { life::LOBES };
                assert_eq!(lobes.len(), expect, "{r:?} living lobes");
                let (glints, bloom): (Vec<Light>, Vec<Light>) = v.iter().partition(|l| l.glint);
                // Exactly one glint, a hairline just inside the frame, never opaque.
                assert_eq!(glints.len(), 1);
                let g = glints[0];
                assert!(g.color.a < 0.9 && g.blur == 0.0 && g.radius == 0.0);
                assert!(g.bounds.x > c.x && g.bounds.width < c.width);
                if r == Rarity::Common {
                    assert_eq!(Color { a: 1.0, ..g.color }, qa::IVORY);
                    assert!(g.color.a <= 0.25);
                    if working {
                        // The faint warm ember.
                        assert!(!bloom.is_empty());
                        assert!(bloom.iter().all(|b| b.color.a <= 0.45));
                        assert!(
                            bloom
                                .iter()
                                .all(|b| Color { a: 1.0, ..b.color } == qa::EMBER)
                        );
                    } else {
                        assert!(bloom.is_empty(), "no rectangle around common");
                    }
                    continue;
                }
                assert_eq!(bloom.len(), qa::BLOOM_LAYERS, "{r:?} layered");
                assert_eq!(
                    Color { a: 1.0, ..g.color },
                    l.color,
                    "glint in the rarity colour"
                );
                for b in &bloom {
                    // Feathered (blurred), soft, exact colour, square-ish shape.
                    assert!(b.blur >= 2.0 && b.color.a <= 0.95, "{r:?} {b:?}");
                    assert_eq!(Color { a: 1.0, ..b.color }, l.color);
                    assert!(b.radius <= qa::CORNER + qa::WIDE_MAX);
                    let e = b.extent();
                    assert!(
                        e.x >= c.x - qa::REACH - 1e-3
                            && e.y >= c.y - qa::REACH - 1e-3
                            && e.x + e.width <= c.x + c.width + qa::REACH + 1e-3
                            && e.y + e.height <= c.y + c.height + qa::REACH + 1e-3,
                        "{r:?}: {e:?}"
                    );
                }
                // Steady in place; working breathes in alpha only.
                let geo = |v: &[Light]| -> Vec<_> {
                    v.iter()
                        .map(|l| (l.bounds, l.radius, l.blur, l.glint))
                        .collect()
                };
                for k in 1..50 {
                    let mut w = vec![];
                    plan_with(c, CORNER, &l, k as f32 * 0.21, &mut w);
                    // (The still glow's lobes too: the working breath moves nothing.)
                    w.retain(|l| !l.lobe);
                    assert_eq!(geo(&w), geo(&v), "steady");
                }
            }
            // Legendary strongest, Rare subtlest: the brightest bloom layer.
            // The Quest window: square everywhere.
            let mut v = vec![];
            plan_with(c, 0.0, &look_in(r, false, true), 0.0, &mut v);
            assert!(v.iter().all(|l| l.radius == 0.0));
        }
        let peak = |r| {
            look_in(r, false, true)
                .bloom
                .into_iter()
                .fold(0.0, f32::max)
        };
        assert!(peak(Rarity::Rare) < peak(Rarity::Epic));
        assert!(peak(Rarity::Epic) < peak(Rarity::Legendary));
        // Working is brighter (alpha only).
        let busy = look_in(Rarity::Rare, true, true);
        assert!(busy.bloom[2] > look_in(Rarity::Rare, false, true).bloom[2]);
        assert!(busy.pulse_depth > 0.0);
        // `look` follows the look being drawn (thread-local).
        theme::set_kind(theme::Kind::Quest);
        let q = look(Rarity::Rare, false, false);
        theme::set_kind(theme::Kind::Classic);
        assert_eq!(q, look_in(Rarity::Rare, false, true));
        assert_eq!(
            look(Rarity::Rare, false, false),
            look_in(Rarity::Rare, false, false)
        );
    }

    /// Quest (v0.10.6): the glow lives. Over time the bloom breathes and the
    /// lobes swell and drift, every lobe stays a soft feathered swell within
    /// the reach (never a line, never round a corner), and cards with other
    /// ids are out of step. Under Reduce motion it is still. Classic never
    /// lives (its lights are exactly the old ones).
    #[test]
    fn quest_glow_breathes_and_wanders() {
        let c = card();
        let at = |r, id: &str, t: f32, reduced| {
            let mut v = vec![];
            let lv = Life {
                t,
                seed: life::seed(id),
                needs_you: false,
                reduced,
            };
            plan_alive(c, CORNER, &look_in(r, false, true), 0.0, lv, &mut v);
            v
        };
        for r in [Rarity::Rare, Rarity::Epic, Rarity::Legendary] {
            let first = at(r, "m-1", 0.0, false);
            let mut changed_alpha = false;
            let mut moved = false;
            for k in 1..400 {
                let t = k as f32 * 0.31;
                let v = at(r, "m-1", t, false);
                assert_eq!(v.len(), first.len());
                for (a, b) in first.iter().zip(&v) {
                    changed_alpha |= (a.color.a - b.color.a).abs() > 0.01;
                    moved |= a.bounds != b.bounds;
                    assert!((0.0..=0.95).contains(&b.color.a), "{r:?} {b:?}");
                }
                for l in v.iter().filter(|l| l.lobe) {
                    assert!(l.blur >= 6.0, "feathered");
                    assert_eq!(
                        Color { a: 1.0, ..l.color },
                        qa::lobe_color(r, look_in(r, false, true).color)
                    );
                    let e = l.extent();
                    assert!(
                        e.x >= c.x - qa::REACH - 1e-3
                            && e.y >= c.y - qa::REACH - 1e-3
                            && e.x + e.width <= c.x + c.width + qa::REACH + 1e-3
                            && e.y + e.height <= c.y + c.height + qa::REACH + 1e-3,
                        "{r:?} t={t}: {e:?}"
                    );
                }
            }
            assert!(changed_alpha && moved, "{r:?} alive");
            // Out of step with another card.
            assert_ne!(at(r, "m-1", 5.0, false), at(r, "m-2", 5.0, false));
            // Reduce motion: still (but still a soft living-glow shape).
            let still = at(r, "m-1", 0.0, true);
            assert_eq!(still.iter().filter(|l| l.lobe).count(), life::LOBES);
            for k in 1..50 {
                assert_eq!(at(r, "m-1", k as f32 * 0.9, true), still);
            }
        }
        // Common: no life, only the steady faint glint.
        let common = at(Rarity::Common, "m-1", 0.0, false);
        assert!(!look_in(Rarity::Common, false, true).alive);
        assert_eq!(at(Rarity::Common, "m-1", 9.0, false), common);
        // Classic: never alive, the same lights at any life time.
        for r in R {
            let l = look_in(r, false, false);
            assert!(!l.alive && l.lobe == 0.0);
            let mut a = vec![];
            plan_with(c, CORNER, &l, 0.0, &mut a);
            let mut b = vec![];
            let lv = Life {
                t: 7.0,
                seed: 0.3,
                needs_you: true,
                reduced: false,
            };
            plan_alive(c, CORNER, &l, 0.0, lv, &mut b);
            assert_eq!(a, b, "{r:?}");
        }
    }

    /// A lobe's band never rounds a corner: at any point of the perimeter it
    /// lies along one edge, within the card's span, from under the frame to
    /// just outside it.
    #[test]
    fn lobe_bands_hug_one_edge() {
        let c = card();
        for k in 0..1000 {
            let b = lobe_rect(c, k as f32 / 1000.0);
            let thick = qa::LOBE_IN + qa::LOBE_OUT;
            assert!(
                (b.width - thick).abs() < 1e-3 || (b.height - thick).abs() < 1e-3,
                "{b:?}"
            );
            assert!(b.x >= c.x - qa::LOBE_OUT - 1e-3 && b.y >= c.y - qa::LOBE_OUT - 1e-3);
            assert!(b.x + b.width <= c.x + c.width + qa::LOBE_OUT + 1e-3);
            assert!(b.y + b.height <= c.y + c.height + qa::LOBE_OUT + 1e-3);
            const { assert!(qa::LOBE_OUT + qa::LOBE_BLUR <= qa::REACH) };
        }
        // A tiny card still gets a valid band, also at awkward offsets
        // (rounding must never invert the clamp).
        let tiny = Rectangle::new(Point::new(0.0, 0.0), Size::new(20.0, 10.0));
        let b = lobe_rect(tiny, 0.3);
        assert!(b.width > 0.0 && b.height > 0.0);
        for k in 0..200 {
            let odd = Rectangle::new(
                Point::new(100.3 + k as f32 * 0.37, 7.1),
                Size::new(0.7 + k as f32 * 0.013, 0.3),
            );
            let _ = lobe_rect(odd, k as f32 / 200.0);
        }
    }

    /// The Quest window sits in an 8 px margin: with a reach cap only the
    /// bloom layers that fit are drawn (and the glint); uncapped, all of them.
    #[test]
    fn reach_cap_keeps_the_window_bloom_in_its_margin() {
        let w = Rectangle::new(Point::new(40.0, 80.0), Size::new(900.0, 500.0));
        let item = Item {
            id: "m".into(),
            rarity: Rarity::Legendary,
            working: false,
            needs_you: false,
        };
        theme::set_kind(theme::Kind::Quest);
        let all = lights_for(
            std::slice::from_ref(&item),
            None,
            w,
            0.0,
            f32::INFINITY,
            0.0,
            0.0,
            true,
        );
        let capped = lights_for(&[item], None, w, 0.0, theme::space::SM, 0.0, 0.0, true);
        theme::set_kind(theme::Kind::Classic);
        // The bloom layers, the living lobes and the glint.
        assert_eq!(all.len(), MAX_LIGHTS);
        assert_eq!(
            capped.len(),
            3,
            "the widest layer and the (wide) lobes are left out"
        );
        assert!(capped.iter().all(|l| l.blur <= theme::space::SM));
        assert!(capped.iter().any(|l| l.glint) && capped.iter().any(|l| !l.glint));
    }

    /// v0.10.7: the living glow's clock keeps running while the window is
    /// unfocused (focus is not even an input) and stops only off screen
    /// (minimized, hidden, covered), resuming where it stopped.
    #[test]
    fn living_clock_runs_while_unfocused_and_pauses_only_off_screen() {
        let o = Instant::now();
        let at = |ms: u64| o + Duration::from_millis(ms);
        let mut st = State::default();
        // On screen, focused or not: the clock advances.
        assert!(!st.track(true, at(0)));
        assert!((st.life_t(o, at(3000)) - 3.0).abs() < 1e-3);
        assert!(!st.track(true, at(3000)), "nothing to resume");
        // Minimized at 3 s: it stands still.
        assert!(!st.track(false, at(3000)));
        assert!((st.life_t(o, at(9000)) - 3.0).abs() < 1e-3);
        // Back on screen at 9 s: it resumes where it stopped, no jump.
        assert!(st.track(true, at(9000)), "resumed: ask for a frame");
        assert!((st.life_t(o, at(9000)) - 3.0).abs() < 1e-3);
        assert!((st.life_t(o, at(10_500)) - 4.5).abs() < 1e-3);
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
            needs_you: false,
        };
        let now = Instant::now();
        let el = layer(
            iced::widget::Space::new(),
            vec![item],
            &rects,
            now,
            now,
            false,
            true,
        );
        let mut sim =
            iced_test::Simulator::with_size(crate::ui::snap::settings(), crate::ui::snap::SIZE, el);
        let _ = sim.snapshot(&theme::theme());
        assert!(rects.borrow().is_empty());
    }
}
