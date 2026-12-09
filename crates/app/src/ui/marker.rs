//! Quest markers (v0.9.0, Quest theme): the "!" or "?" above the left of a
//! Quest Log card's title, drawn here as vector paths (no font glyphs, no
//! images): yellow with a dark outline, or grey.
//!
//! - yellow "?": something to turn in: proposed actions wait for approval;
//! - yellow "!": the user is needed (blocked on them, a needs-you result,
//!   or an active matter with open steps or an offer);
//! - grey "?": the agent is working on it;
//! - grey "!": waiting on others (the matter's state is waiting).

use super::{App, Message};
use daily_core::matters::{Matter, MatterState};
use iced::widget::canvas::{self, Frame, Geometry, Path, Stroke};
use iced::{Color, Element, Length, Point, Rectangle, Renderer, Theme, mouse};

/// Marker box (logical px): a tall glyph.
pub const W: f32 = 16.0;
pub const H: f32 = 24.0;

/// Marker yellow and its outline; the grey for working / waiting.
pub const YELLOW: Color = Color::from_rgb(1.0, 0.82, 0.0); // #ffd100
pub const OUTLINE: Color = Color::from_rgb(0.102, 0.063, 0.0); // #1a1000
pub const GREY: Color = Color::from_rgb(0.616, 0.616, 0.616); // #9d9d9d
const OUTLINE_W: f32 = 1.75;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Exclaim,
    Question,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    /// For the user (yellow).
    Ready,
    /// Not for the user right now (grey).
    Waiting,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Marker {
    pub glyph: Glyph,
    pub tone: Tone,
}

/// What a matter's marker says, from what its card already knows. `None`
/// for a done matter.
pub fn of(app: &App, m: &Matter) -> Option<Marker> {
    use Glyph::{Exclaim, Question};
    use Tone::{Ready, Waiting};
    let mk = |glyph, tone| Some(Marker { glyph, tone });
    if m.state == MatterState::Done {
        return None;
    }
    // Something to turn in: proposed actions on the matter or on a run.
    let proposed = m
        .actions
        .iter()
        .any(|a| app.fixes.matter_status_of(&m.id, a) == super::fix::ActionStatus::Proposed)
        || app.fixes.list.iter().any(|f| {
            f.target.kind == super::fix::Kind::Matter
                && f.target.id == m.id
                && matches!(&f.state, super::fix::State::Proposal { actions, .. }
                if actions.iter().any(|a| a.status == daily_core::ActionStatus::Proposed))
        });
    if proposed {
        return mk(Question, Ready);
    }
    let run = app.matter_run(&m.id).map(|r| r.phase);
    if run == Some(super::RunPhase::Working) {
        return mk(Question, Waiting);
    }
    if m.state == MatterState::Blocked || run == Some(super::RunPhase::NeedsYou) {
        return mk(Exclaim, Ready);
    }
    // Waiting on others (the agent's state), even with steps listed.
    if m.state == MatterState::Waiting {
        return mk(Exclaim, Waiting);
    }
    if super::ongoing::actionable(app, m) {
        return mk(Exclaim, Ready);
    }
    mk(Exclaim, Waiting)
}

/// The marker as a small vector drawing.
pub fn view<'a>(mk: Marker) -> Element<'a, Message> {
    canvas::Canvas::new(Draw(mk))
        .width(Length::Fixed(W))
        .height(Length::Fixed(H))
        .into()
}

/// What a marker's fill is.
pub fn fill(t: Tone) -> Color {
    match t {
        Tone::Ready => YELLOW,
        Tone::Waiting => GREY,
    }
}

struct Draw(Marker);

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
        // Authored on a 16 x 24 grid.
        let k = (bounds.width / W).min(bounds.height / H);
        let p = |x: f32, y: f32| Point::new(x * k, y * k);
        let c = fill(self.0.tone);
        let outline = Stroke::default()
            .with_color(OUTLINE)
            .with_width(OUTLINE_W * k)
            .with_line_join(canvas::LineJoin::Round);
        let dot = Path::circle(p(8.0, 20.0), 2.4 * k);
        match self.0.glyph {
            Glyph::Exclaim => {
                // A tapered bar: wide at the top, narrow above the dot.
                let bar = Path::new(|b| {
                    b.move_to(p(4.6, 2.0));
                    b.line_to(p(11.4, 2.0));
                    b.line_to(p(9.3, 15.5));
                    b.line_to(p(6.7, 15.5));
                    b.close();
                });
                for path in [&bar, &dot] {
                    f.fill(path, c);
                    f.stroke(path, outline);
                }
            }
            Glyph::Question => {
                // A hook and a stem, stroked thick: the outline underneath,
                // then the colour.
                let hook = Path::new(|b| {
                    b.move_to(p(3.6, 6.6));
                    b.bezier_curve_to(p(3.6, 1.6), p(12.4, 1.6), p(12.4, 6.4));
                    b.bezier_curve_to(p(12.4, 9.4), p(8.0, 9.8), p(8.0, 13.0));
                    b.line_to(p(8.0, 15.0));
                });
                let thick = 3.4 * k;
                let line = |w: f32, col: Color| {
                    Stroke::default()
                        .with_color(col)
                        .with_width(w)
                        .with_line_cap(canvas::LineCap::Round)
                        .with_line_join(canvas::LineJoin::Round)
                };
                f.stroke(&hook, line(thick + 2.0 * OUTLINE_W * k, OUTLINE));
                f.stroke(&hook, line(thick, c));
                f.fill(&dot, c);
                f.stroke(&dot, outline);
            }
        }
        vec![f.into_geometry()]
    }
}
