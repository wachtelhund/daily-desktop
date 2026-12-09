//! Quest surfaces (v0.9.1), all drawn by us: textured parchment and stone
//! backings, the bevelled stone frame with corner rivets, and the ornamental
//! divider under headings. Views use these instead of flat fills:
//!
//! - [`parchment`] / [`stone`]: `content` on the generated textures
//!   (`ui/quest_tex.rs`), tiled at a fixed scale; the content sets the size.
//! - [`frame`]: `content` inside a stone frame of width [`FRAME`] with light
//!   and dark bevel lines on both edges and a plate in each corner.
//! - [`seam`]: the sunken line where the top bar meets the page.
//! - [`ornament`]: a tapered rule with a diamond and two dots in the middle.
//!
//! Geometry is cached per widget (`canvas::Cache`): redrawn only when the
//! size changes, never per frame.

use super::Message;
use super::quest_tex;
use crate::theme::{alpha, quest as q};
use iced::widget::canvas::{self, Cache, Frame, Geometry, Path, Stroke};
use iced::widget::{Stack, container, image};

use iced::{ContentFit, Element, Length, Point, Rectangle, Renderer, Size, Theme, mouse};

/// The stone frame's width (px).
pub const FRAME: f32 = 14.0;
/// Corner plates (px, square).
const PLATE: f32 = 24.0;
/// The burnt rim's deepest reach into the parchment (px).
const RIM: f32 = 20.0;

/// The parchment's burnt rim (drawn over the tiled grain).
struct Rim;

impl canvas::Program<Message> for Rim {
    type State = Cache;

    fn draw(
        &self,
        cache: &Cache,
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        vec![cache.draw(renderer, bounds.size(), |f| burnt_rim(f, bounds.size()))]
    }
}

/// An edge to burn: its length, its noise seed, and (along, depth) -> point.
type Edge<'a> = (f32, u32, &'a dyn Fn(f32, f32) -> Point);

/// The ragged burnt rim: per edge, layered bands whose depth follows a
/// noise profile (fixed px, whatever the page size).
fn burnt_rim(f: &mut Frame, s: Size) {
    let burnt = iced::Color::from_rgb8(0x5a, 0x34, 0x1f);
    // Many thin, faint layers: a soft gradient toward the burnt edge, not
    // visible steps.
    const N: usize = 10;
    let layers: [(f32, iced::Color); N] = std::array::from_fn(|i| {
        let t = i as f32 / (N - 1) as f32; // 0 = outer reach, 1 = the edge
        let c = if t < 0.6 { q::VIGNETTE } else { burnt };
        (1.0 - 0.85 * t, alpha(c, 0.06 + 0.20 * t * t))
    });
    // Each edge: (length, seed, map (along, depth) -> point).
    let edges: [Edge<'_>; 4] = [
        (s.width, 1, &|a, d| Point::new(a, d)),
        (s.width, 2, &|a, d| Point::new(a, s.height - d)),
        (s.height, 3, &|a, d| Point::new(d, a)),
        (s.height, 4, &|a, d| Point::new(s.width - d, a)),
    ];
    for (len, seed, at) in edges {
        for (k, c) in layers {
            let band = Path::new(|p| {
                p.move_to(at(0.0, 0.0));
                p.line_to(at(len, 0.0));
                let mut a = len;
                while a > -4.0 {
                    let a0 = a.max(0.0);
                    let depth = RIM * k * (0.35 + 0.65 * quest_tex::ragged(a0, seed));
                    p.line_to(at(a0, depth));
                    a -= 4.0;
                }
                p.close();
            });
            f.fill(&band, c);
        }
    }
}

/// A fill of `tex` tiled at a fixed scale ([`quest_tex::TILE`]), never
/// stretched; optionally the parchment's burnt rim on top. The tiles are
/// image widgets, not canvas images: the last row and column reach past the
/// bounds, and only widget images are held by the container's clip in every
/// renderer (canvas images were not in tiny-skia: stone showed below a
/// short list of Quest cards).
fn tiled<'a>(tex: image::Handle, rim: bool) -> Element<'a, Message> {
    let grid = iced::widget::responsive(move |size| {
        let t = quest_tex::TILE;
        let cols = (size.width / t).ceil().max(1.0) as usize;
        let rows = (size.height / t).ceil().max(1.0) as usize;
        let mut col = iced::widget::Column::new();
        for _ in 0..rows {
            let mut row = iced::widget::Row::new();
            for _ in 0..cols {
                row = row.push(
                    image(tex.clone())
                        // 1 px overlap: no hairline seam where tiles meet
                        // (the tile is seamless, so the overlap is invisible).
                        .width(Length::Fixed(t + 1.0))
                        .height(Length::Fixed(t + 1.0))
                        .content_fit(ContentFit::Fill),
                );
            }
            col = col.push(container(row).height(Length::Fixed(t)).clip(false));
        }
        container(col)
            .width(Length::Fill)
            .height(Length::Fill)
            .clip(true)
            .into()
    });
    let mut layers = Stack::with_children([grid.into()])
        .width(Length::Fill)
        .height(Length::Fill);
    if rim {
        layers = layers.push(
            canvas::Canvas::new(Rim)
                .width(Length::Fill)
                .height(Length::Fill),
        );
    }
    container(layers)
        .width(Length::Fill)
        .height(Length::Fill)
        .clip(true)
        .into()
}

/// `content` on the parchment: the smooth base stretched, the grain tiled
/// at a fixed scale, the burnt rim drawn at a fixed width.
pub fn parchment<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    Stack::with_children([content.into()])
        .push_under(tiled(quest_tex::grain(), true))
        .push_under(
            image(quest_tex::parchment())
                .width(Length::Fill)
                .height(Length::Fill)
                .content_fit(ContentFit::Fill),
        )
        .into()
}

/// `content` on stone (tiled at a fixed scale).
pub fn stone<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    Stack::with_children([content.into()])
        .push_under(tiled(quest_tex::stone(), false))
        .into()
}

/// `content` in the bevelled stone frame with corner plates (content brings
/// its own backing, usually [`parchment`]).
pub fn frame<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    let inner = container(content).padding(FRAME);
    Stack::with_children([inner.into()])
        .push(
            canvas::Canvas::new(Bevel)
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .push_under(tiled(quest_tex::stone(), false))
        .into()
}

/// A sunken seam across stone (a dark line over a lit one): where the top
/// bar meets the page.
pub fn seam<'a>() -> Element<'a, Message> {
    let line = |c: iced::Color| {
        container(iced::widget::Space::new())
            .width(Length::Fill)
            .height(Length::Fixed(1.0))
            .style(move |_: &Theme| container::Style {
                background: Some(iced::Background::Color(c)),
                ..Default::default()
            })
    };
    iced::widget::column![line(q::BEVEL_DARK), line(q::BEVEL_LIGHT)].into()
}

/// The frame's bevel lines and corner plates, drawn over the stone (only
/// inside the frame band).
struct Bevel;

/// One bevelled edge loop: light along top and left, dark along bottom and
/// right (`raised`), or the other way round (sunken).
fn bevel_loop(f: &mut Frame, r: Rectangle, raised: bool) {
    let (tl, br) = if raised {
        (q::BEVEL_LIGHT, q::BEVEL_DARK)
    } else {
        (q::BEVEL_DARK, q::BEVEL_LIGHT)
    };
    let line = |f: &mut Frame, a: Point, b: Point, c| {
        f.stroke(
            &Path::line(a, b),
            Stroke::default().with_color(c).with_width(1.0),
        );
    };
    let (x0, y0, x1, y1) = (
        r.x + 0.5,
        r.y + 0.5,
        r.x + r.width - 0.5,
        r.y + r.height - 0.5,
    );
    line(f, Point::new(x0, y0), Point::new(x1, y0), tl);
    line(f, Point::new(x0, y0), Point::new(x0, y1), tl);
    line(f, Point::new(x0, y1), Point::new(x1, y1), br);
    line(f, Point::new(x1, y0), Point::new(x1, y1), br);
}

/// A corner plate: a raised square of lighter stone, a sunken inner square
/// and a rivet in the middle.
fn plate(f: &mut Frame, at: Point) {
    let r = Rectangle::new(at, Size::new(PLATE, PLATE));
    f.fill(&Path::rectangle(r.position(), r.size()), q::STONE_LIGHT);
    f.stroke(
        &Path::rectangle(r.position(), r.size()),
        Stroke::default().with_color(q::BEVEL_DARK).with_width(1.0),
    );
    bevel_loop(f, shrink(r, 1.0), true);
    let inner = shrink(r, 5.0);
    f.fill(&Path::rectangle(inner.position(), inner.size()), q::STONE);
    bevel_loop(f, inner, false);
    rivet(f, r.center());
}

fn rivet(f: &mut Frame, c: Point) {
    f.fill(&Path::circle(c, 3.0), q::BEVEL_DARK);
    f.fill(&Path::circle(c, 2.2), q::BEVEL_LIGHT);
    f.fill(
        &Path::circle(Point::new(c.x + 0.5, c.y + 0.5), 1.4),
        q::STONE_LIGHT,
    );
    f.fill(
        &Path::circle(Point::new(c.x - 0.7, c.y - 0.7), 0.8),
        alpha(iced::Color::WHITE, 0.55),
    );
}

impl canvas::Program<Message> for Bevel {
    type State = Cache;

    fn draw(
        &self,
        cache: &Cache,
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        vec![cache.draw(renderer, bounds.size(), |f| {
            let s = bounds.size();
            let outer = Rectangle::new(Point::ORIGIN, s);
            // Outer edge: a dark line, then a lit bevel just inside it.
            bevel_loop(f, outer, false);
            bevel_loop(f, shrink(outer, 1.0), true);
            bevel_loop(f, shrink(outer, 2.0), true);
            // Inner edge (around the content): sunken, two lines.
            let inner = shrink(outer, FRAME);
            bevel_loop(f, shrink(inner, -2.0), true);
            bevel_loop(f, shrink(inner, -1.0), false);
            // Flush with the outer corner; the plate laps over the inner edge.
            let o = 0.0;
            for p in [
                Point::new(o, o),
                Point::new(s.width - PLATE - o, o),
                Point::new(o, s.height - PLATE - o),
                Point::new(s.width - PLATE - o, s.height - PLATE - o),
            ] {
                plate(f, p);
            }
        })]
    }
}

fn shrink(r: Rectangle, by: f32) -> Rectangle {
    Rectangle::new(
        Point::new(r.x + by, r.y + by),
        Size::new(
            (r.width - 2.0 * by).max(0.0),
            (r.height - 2.0 * by).max(0.0),
        ),
    )
}

/// Height of the [`ornament`] rule.
pub const ORNAMENT_H: f32 = 10.0;

/// The ornamental divider under a heading: a rule that tapers to points at
/// both ends, a diamond in the middle and a dot either side of it.
pub fn ornament<'a>() -> Element<'a, Message> {
    canvas::Canvas::new(Ornament)
        .width(Length::Fill)
        .height(Length::Fixed(ORNAMENT_H))
        .into()
}

struct Ornament;

impl canvas::Program<Message> for Ornament {
    type State = Cache;

    fn draw(
        &self,
        cache: &Cache,
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        vec![cache.draw(renderer, bounds.size(), |f| {
            let (w, mid) = (bounds.width, bounds.height / 2.0);
            let cx = w / 2.0;
            let ink = alpha(q::HEADING, 0.75);
            // Two tapered arms (thickest near the centre).
            for dir in [-1.0_f32, 1.0] {
                let near = cx + dir * 9.0;
                let far = if dir < 0.0 { 0.0 } else { w };
                let arm = Path::new(|p| {
                    p.move_to(Point::new(near, mid - 1.0));
                    p.line_to(Point::new(far, mid));
                    p.line_to(Point::new(near, mid + 1.0));
                    p.close();
                });
                f.fill(&arm, ink);
                f.fill(&Path::circle(Point::new(cx + dir * 13.0, mid), 1.4), ink);
            }
            let d = 4.0;
            let diamond = Path::new(|p| {
                p.move_to(Point::new(cx, mid - d));
                p.line_to(Point::new(cx + d, mid));
                p.line_to(Point::new(cx, mid + d));
                p.line_to(Point::new(cx - d, mid));
                p.close();
            });
            f.fill(&diamond, q::HEADING);
        })]
    }
}
