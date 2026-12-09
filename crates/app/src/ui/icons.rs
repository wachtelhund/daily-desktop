//! The fixed source icon set (v0.6.0): small monochrome line icons drawn on a
//! 16-unit grid with one hairline-ish stroke. No glyph fonts, no colour: the
//! caller passes a neutral text colour.

use super::Message;
use super::sources::Icon;
use iced::widget::canvas::{self, Frame, Geometry, Path, Stroke, path::Builder};
use iced::{Color, Element, Length, Point, Rectangle, Renderer, Size, Theme, mouse};

/// Icon edge length (logical px).
pub const SIZE: f32 = 14.0;
const STROKE: f32 = 1.25;

struct Draw {
    icon: Icon,
    color: Color,
}

impl canvas::Program<Message> for Draw {
    type State = ();

    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut f = Frame::new(renderer, bounds.size());
        // Paths are authored on a 16x16 grid.
        let k = bounds.width.min(bounds.height) / 16.0;
        let p = |x: f32, y: f32| Point::new(x * k, y * k);
        let stroke = Stroke::default()
            .with_color(self.color)
            .with_width(STROKE)
            .with_line_cap(canvas::LineCap::Round)
            .with_line_join(canvas::LineJoin::Round);
        let rect = |b: &mut Builder, x: f32, y: f32, w: f32, h: f32| {
            b.rounded_rectangle(p(x, y), Size::new(w * k, h * k), (1.5 * k).into());
        };
        let path = Path::new(|b| match self.icon {
            Icon::Mail => {
                rect(b, 2.0, 3.5, 12.0, 9.0);
                b.move_to(p(2.5, 4.5));
                b.line_to(p(8.0, 8.5));
                b.line_to(p(13.5, 4.5));
            }
            Icon::Calendar => {
                rect(b, 2.0, 3.0, 12.0, 11.0);
                b.move_to(p(2.0, 6.5));
                b.line_to(p(14.0, 6.5));
                b.move_to(p(5.5, 1.5));
                b.line_to(p(5.5, 4.0));
                b.move_to(p(10.5, 1.5));
                b.line_to(p(10.5, 4.0));
            }
            Icon::Code => {
                b.move_to(p(5.5, 4.5));
                b.line_to(p(2.0, 8.0));
                b.line_to(p(5.5, 11.5));
                b.move_to(p(10.5, 4.5));
                b.line_to(p(14.0, 8.0));
                b.line_to(p(10.5, 11.5));
                b.move_to(p(9.0, 3.0));
                b.line_to(p(7.0, 13.0));
            }
            Icon::Ticket => {
                rect(b, 2.0, 4.0, 12.0, 8.0);
                b.move_to(p(10.0, 4.0));
                b.line_to(p(10.0, 12.0));
            }
            Icon::Folder => {
                b.move_to(p(2.0, 12.5));
                b.line_to(p(2.0, 3.5));
                b.line_to(p(6.5, 3.5));
                b.line_to(p(8.0, 5.0));
                b.line_to(p(14.0, 5.0));
                b.line_to(p(14.0, 12.5));
                b.close();
            }
            Icon::Doc => {
                b.move_to(p(4.0, 1.5));
                b.line_to(p(9.5, 1.5));
                b.line_to(p(12.5, 4.5));
                b.line_to(p(12.5, 14.5));
                b.line_to(p(4.0, 14.5));
                b.close();
                b.move_to(p(6.5, 8.5));
                b.line_to(p(10.0, 8.5));
                b.move_to(p(6.5, 11.0));
                b.line_to(p(10.0, 11.0));
            }
            Icon::Chat => {
                rect(b, 2.0, 3.0, 12.0, 8.5);
                b.move_to(p(5.0, 11.5));
                b.line_to(p(4.5, 14.0));
                b.line_to(p(8.0, 11.5));
            }
            Icon::People => {
                b.circle(p(6.0, 5.5), 2.5 * k);
                b.move_to(p(1.5, 14.0));
                b.quadratic_curve_to(p(1.5, 9.5), p(6.0, 9.5));
                b.quadratic_curve_to(p(10.5, 9.5), p(10.5, 14.0));
                b.move_to(p(11.0, 3.5));
                b.quadratic_curve_to(p(13.0, 4.0), p(12.0, 7.5));
                b.move_to(p(12.5, 9.8));
                b.quadratic_curve_to(p(14.5, 11.0), p(14.5, 14.0));
            }
            Icon::Bolt => {
                b.move_to(p(9.0, 1.5));
                b.line_to(p(3.5, 9.0));
                b.line_to(p(8.0, 9.0));
                b.line_to(p(7.0, 14.5));
                b.line_to(p(12.5, 7.0));
                b.line_to(p(8.0, 7.0));
                b.close();
            }
            Icon::Dot => {
                b.circle(p(8.0, 8.0), 3.0 * k);
            }
        });
        f.stroke(&path, stroke);
        vec![f.into_geometry()]
    }
}

/// `icon` as a `SIZE` square line drawing in `color`.
pub fn icon<'a>(icon: Icon, color: Color) -> Element<'a, Message> {
    canvas::Canvas::new(Draw { icon, color })
        .width(Length::Fixed(SIZE))
        .height(Length::Fixed(SIZE))
        .into()
}
