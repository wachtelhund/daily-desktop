//! Quest markers (v0.9.0, Quest theme): the "!" or "?" above the left of a
//! Quest Log card's title, drawn here as vector paths (no font glyphs, no
//! images): golden (v0.10.4: a gold-to-orange gradient) with a crisp dark
//! outline, or grey.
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

/// v0.10.4: the "for you" marker is golden: a vertical gradient from bright
/// gold at the top to a warm rich orange at the bottom (stroke and dot
/// alike), inside a crisp dark outline.
pub const GOLD_TOP: Color = Color::from_rgb8(0xff, 0xe1, 0x00);
pub const GOLD_BOTTOM: Color = Color::from_rgb8(0xff, 0x8e, 0x00);
/// The outline, and the greys for working / waiting (top, bottom).
pub const OUTLINE: Color = Color::from_rgb(0.102, 0.063, 0.0); // #1a1000
pub const GREY: Color = Color::from_rgb8(0xbc, 0xbc, 0xbc);
pub const GREY_BOTTOM: Color = Color::from_rgb8(0x89, 0x89, 0x89);
/// The outline's width (px) outside the shape: thin, so the colour, not
/// the outline, carries the glyph at its small size.
pub const OUTLINE_W: f32 = 1.2;
/// The "?" hook's stroke width and the dot's radius (px): chunky.
const HOOK_W: f32 = 4.2;
const DOT_R: f32 = 2.75;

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

/// A marker's colour ramp: (top, bottom) of its vertical gradient.
pub fn ramp(t: Tone) -> (Color, Color) {
    match t {
        Tone::Ready => (GOLD_TOP, GOLD_BOTTOM),
        Tone::Waiting => (GREY, GREY_BOTTOM),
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
        // One gradient over the whole glyph: gold at the top of the stroke,
        // orange by the bottom of the dot.
        let (top, bottom) = ramp(self.0.tone);
        let grad = canvas::gradient::Linear::new(p(8.0, 1.0), p(8.0, 23.0))
            .add_stop(0.0, top)
            .add_stop(1.0, bottom);
        let paint = canvas::Style::Gradient(grad.into());
        let line = |w: f32, style: canvas::Style| Stroke {
            style,
            width: w,
            line_cap: canvas::LineCap::Round,
            line_join: canvas::LineJoin::Round,
            ..Stroke::default()
        };
        // The outline sits outside the shape (stroked under it, twice its
        // width), so the colour keeps its full chunky size.
        let outline = line(2.0 * OUTLINE_W * k, OUTLINE.into());
        let dot = Path::circle(p(8.0, 20.0), DOT_R * k);
        match self.0.glyph {
            Glyph::Exclaim => {
                // A chunky bar, rounded at the top, tapering to a rounded
                // narrow foot above the dot.
                let bar = Path::new(|b| {
                    b.move_to(p(4.3, 4.4));
                    b.bezier_curve_to(p(4.3, 1.4), p(11.7, 1.4), p(11.7, 4.4));
                    b.line_to(p(9.9, 14.4));
                    b.bezier_curve_to(p(9.6, 16.3), p(6.4, 16.3), p(6.1, 14.4));
                    b.close();
                });
                for path in [&bar, &dot] {
                    f.stroke(path, outline);
                    f.fill(path, grad);
                }
            }
            Glyph::Question => {
                // A thick rounded hook and stem: the outline underneath,
                // then the colour.
                let hook = Path::new(|b| {
                    b.move_to(p(3.9, 7.0));
                    b.bezier_curve_to(p(3.9, 2.2), p(12.1, 2.2), p(12.1, 6.6));
                    b.bezier_curve_to(p(12.1, 9.6), p(8.0, 10.0), p(8.0, 12.8));
                    b.line_to(p(8.0, 14.4));
                });
                f.stroke(&hook, line((HOOK_W + 2.0 * OUTLINE_W) * k, OUTLINE.into()));
                f.stroke(&hook, line(HOOK_W * k, paint));
                f.stroke(&dot, outline);
                f.fill(&dot, grad);
            }
        }
        vec![f.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::quest as q;

    fn lum(c: Color) -> f32 {
        let f = |v: f32| {
            if v <= 0.03928 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * f(c.r) + 0.7152 * f(c.g) + 0.0722 * f(c.b)
    }

    fn contrast(a: Color, b: Color) -> f32 {
        let (x, y) = (lum(a), lum(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    /// v0.10.4: the golden ramp (exact colours, gold at the top, orange at
    /// the bottom), a crisp outline against both ends and the parchment, and
    /// the gold itself lighter than the parchment, so it pops (not dark).
    #[test]
    fn golden_marker_pops_on_parchment() {
        let (top, bottom) = ramp(Tone::Ready);
        assert_eq!(top, Color::from_rgb8(0xff, 0xe1, 0x00));
        assert_eq!(bottom, Color::from_rgb8(0xff, 0x8e, 0x00));
        assert!(lum(top) > lum(bottom), "bright at the top");
        for c in [top, bottom] {
            assert!(contrast(OUTLINE, c) >= 7.0, "crisp edge on {c:?}");
        }
        assert!(contrast(OUTLINE, q::PARCHMENT) >= 7.0);
        assert!(
            lum(top) > lum(q::PARCHMENT),
            "the gold is brighter than the page"
        );
        // Grey (working / waiting) is still clearly grey, outlined the same.
        let (gt, gb) = ramp(Tone::Waiting);
        assert!(gt.r == gt.g && gt.g == gt.b && gb.r == gb.g && lum(gt) > lum(gb));
        assert!(contrast(OUTLINE, gb) >= 4.5);
        // Chunky at the 16 x 24 size: the colour is wider than its outline.
        const { assert!(HOOK_W > 3.0 * OUTLINE_W && DOT_R > 2.0 * OUTLINE_W) };
    }
}
