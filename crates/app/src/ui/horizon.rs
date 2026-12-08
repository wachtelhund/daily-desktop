//! Ambient background: a quiet perspective floor grid under a faint
//! horizon. A few dozen stroked lines, redrawn only while the drift runs (the
//! motion clock pauses it when unfocused or under Reduce motion, where
//! `phase` stays 0 and the grid is static).

use super::Message;
use crate::theme::{self, alpha, horizon};
use iced::widget::canvas::{self, Frame, Geometry, Path, Stroke};
use iced::widget::{Space, column, container, stack};
use iced::{Element, Length, Point, Rectangle, Renderer, Theme, mouse};

/// Horizon height as a share of the window.
pub const HORIZON: f32 = 0.60;
/// Horizontal grid lines between the horizon and the bottom edge.
const ROWS: usize = 14;
/// Vertical lines on each side of the centre.
const COLS: i32 = 14;

struct Grid {
    /// Drift phase 0..1 (one grid row).
    phase: f32,
}

impl canvas::Program<Message> for Grid {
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
        let (w, h) = (bounds.width, bounds.height);
        let hy = h * HORIZON;
        let depth = h - hy;
        let cx = w / 2.0;
        // Converging verticals.
        for k in -COLS..=COLS {
            let k = k as f32;
            let top = Point::new(cx + k * w * 0.012, hy);
            let bottom = Point::new(cx + k * w * 0.11, h);
            let a = 0.20 - 0.008 * k.abs();
            f.stroke(
                &Path::line(top, bottom),
                Stroke::default()
                    .with_color(alpha(horizon::GRID, a.max(0.05) * horizon::GRID_ALPHA))
                    .with_width(1.0),
            );
        }
        // Horizontal rows, denser toward the horizon, drifting toward the viewer.
        for i in 0..ROWS {
            let t = (i as f32 + self.phase) / ROWS as f32;
            let y = hy + depth * t * t;
            let a = 0.05 + 0.25 * t;
            f.stroke(
                &Path::line(Point::new(0.0, y), Point::new(w, y)),
                Stroke::default()
                    .with_color(alpha(horizon::GRID, a * horizon::GRID_ALPHA))
                    .with_width(1.0),
            );
        }
        vec![f.into_geometry()]
    }
}

/// The full background: sky haze, horizon line, drifting floor grid.
pub fn view<'a>(phase: f32) -> Element<'a, Message> {
    let above = (HORIZON * 1000.0) as u16;
    let below = 1000 - above;
    stack![
        // Sky: dark at the top, violet/magenta haze at the horizon; floor fades to base.
        column![
            container(Space::new())
                .width(Length::Fill)
                .height(Length::FillPortion(above))
                .style(theme::horizon_sky),
            container(Space::new())
                .width(Length::Fill)
                .height(Length::FillPortion(below))
                .style(theme::horizon_floor),
        ],
        canvas::Canvas::new(Grid { phase })
            .width(Length::Fill)
            .height(Length::Fill),
        // The horizon line itself (thin, muted).
        column![
            Space::new()
                .width(Length::Fill)
                .height(Length::FillPortion(above)),
            container(Space::new())
                .width(Length::Fill)
                .height(Length::Fixed(1.5))
                .style(theme::horizon_line),
            Space::new()
                .width(Length::Fill)
                .height(Length::FillPortion(below)),
        ],
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}
