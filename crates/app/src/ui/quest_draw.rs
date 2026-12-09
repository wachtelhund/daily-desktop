//! Quest surfaces (v0.9.1), all drawn by us: textured parchment and stone
//! backings, the bevelled stone frame with corner rivets, and the ornamental
//! divider under headings. Views use these instead of flat fills:
//!
//! - [`parchment`] / [`stone`]: `content` on a generated texture
//!   (`ui/quest_tex.rs`); the content sets the size.
//! - [`frame`]: `content` inside a stone frame of width [`FRAME`] with light
//!   and dark bevel lines on both edges and a rivet in each corner.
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
pub const FRAME: f32 = 10.0;

fn backed<'a>(content: Element<'a, Message>, tex: image::Handle) -> Element<'a, Message> {
    Stack::with_children([content])
        .push_under(
            image(tex)
                .width(Length::Fill)
                .height(Length::Fill)
                .content_fit(ContentFit::Fill),
        )
        .into()
}

/// `content` on the parchment texture (burnt, ragged rim included).
pub fn parchment<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    backed(content.into(), quest_tex::parchment())
}

/// `content` on the stone texture.
pub fn stone<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    backed(content.into(), quest_tex::stone())
}

/// `content` in the bevelled stone frame (content brings its own backing,
/// usually [`parchment`]).
pub fn frame<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    let inner = container(content).padding(FRAME);
    Stack::with_children([inner.into()])
        .push(
            canvas::Canvas::new(Bevel)
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .push_under(
            image(quest_tex::stone())
                .width(Length::Fill)
                .height(Length::Fill)
                .content_fit(ContentFit::Fill),
        )
        .into()
}

/// The frame's bevel lines and rivets, drawn over the stone (never over the
/// content: only inside the frame band).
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

fn rivet(f: &mut Frame, c: Point) {
    f.fill(&Path::circle(c, 2.6), q::BEVEL_DARK);
    f.fill(&Path::circle(c, 1.9), q::STONE_LIGHT);
    f.fill(
        &Path::circle(Point::new(c.x - 0.6, c.y - 0.6), 0.9),
        alpha(q::BEVEL_LIGHT, 0.9),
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
            // Inner edge (around the content): sunken.
            let inner = shrink(outer, FRAME);
            bevel_loop(f, shrink(inner, -1.0), false);
            bevel_loop(f, inner, true);
            let m = FRAME / 2.0;
            for c in [
                Point::new(m, m),
                Point::new(s.width - m, m),
                Point::new(m, s.height - m),
                Point::new(s.width - m, s.height - m),
            ] {
                rivet(f, c);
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
