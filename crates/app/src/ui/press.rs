//! Hover / press micro-interactions: a wrapper that lifts its content a
//! little on hover (optionally with a soft glow under it) and squeezes it on
//! press. Eases in and out (`motion::dur::HOVER` / `PRESS`); under Reduce
//! motion it draws the content as is (the content's own hover colours stay).
//!
//! Events and hit-testing are untouched: only the drawing moves, by at most
//! a couple of pixels.
//!
//! [`shift`]: draw an element moved/scaled by a function of where it was
//! laid out (FLIP layout animation, cards leaving). Unlike `float` it draws
//! in place, under panels and inside the scroll clip.

use super::Message;
use crate::motion::{self, dist, dur, ease};
// The widget API through iced_graphics (iced's `advanced` feature is off).
use iced::{
    Border, Color, Element, Event, Length, Rectangle, Shadow, Size, Transformation, Vector,
};
use iced_graphics::core::layout::{self, Layout};
use iced_graphics::core::widget::{self, Tree, Widget, tree};
use iced_graphics::core::{Clipboard, Shell, mouse, overlay, renderer};
use std::time::{Duration, Instant};

/// A value easing toward 0 or 1, reversible mid-way.
#[derive(Debug, Clone, Copy)]
struct Ease {
    from: f32,
    to: f32,
    at: Instant,
}

impl Ease {
    fn new(now: Instant) -> Self {
        Self {
            from: 0.0,
            to: 0.0,
            at: now,
        }
    }

    fn value(&self, now: Instant, d: Duration) -> f32 {
        let t = now.saturating_duration_since(self.at).as_secs_f32() / d.as_secs_f32();
        let t = ease::out_cubic(t.clamp(0.0, 1.0));
        self.from + (self.to - self.from) * t
    }

    /// Head for `to` from wherever it is now. True if that is a change.
    fn set(&mut self, to: f32, now: Instant, d: Duration) -> bool {
        if self.to == to {
            return false;
        }
        self.from = self.value(now, d);
        self.to = to;
        self.at = now;
        true
    }

    fn moving(&self, now: Instant, d: Duration) -> bool {
        now.saturating_duration_since(self.at) < d
    }
}

struct State {
    hover: Ease,
    press: Ease,
}

/// How a [`Press`] reacts.
#[derive(Debug, Clone, Copy)]
pub struct Feel {
    /// Lift on hover, px.
    pub lift: f32,
    /// Scale lost at full press (0.03 = 97 %).
    pub squeeze: f32,
    /// Glow under the content on hover: (corner radius, colour).
    pub glow: Option<(f32, Color)>,
}

impl Feel {
    /// Buttons: a small lift and a press squeeze.
    pub const BUTTON: Feel = Feel {
        lift: dist::HOVER_LIFT,
        squeeze: dist::PRESS_SQUEEZE,
        glow: None,
    };

    /// Cards: a bigger lift with a glow; no squeeze (their buttons squeeze).
    pub fn card() -> Feel {
        Feel {
            lift: dist::CARD_LIFT,
            squeeze: 0.0,
            glow: Some((crate::theme::radius::LG, crate::theme::hover_glow())),
        }
    }
}

pub struct Press<'a> {
    content: Element<'a, Message>,
    feel: Feel,
}

/// Wrap `el` with the button feel.
pub fn press<'a>(el: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    with(el, Feel::BUTTON)
}

/// Wrap `el` with any feel.
pub fn with<'a>(el: impl Into<Element<'a, Message>>, feel: Feel) -> Element<'a, Message> {
    Element::new(Press {
        content: el.into(),
        feel,
    })
}

impl Press<'_> {
    /// (hover, press) progress at `now`.
    fn progress(state: &State, now: Instant) -> (f32, f32) {
        (
            state.hover.value(now, dur::HOVER),
            state.press.value(now, dur::PRESS),
        )
    }

    fn transformation(&self, bounds: Rectangle, h: f32, p: f32) -> Transformation {
        let c = bounds.center();
        let s = 1.0 - self.feel.squeeze * p;
        Transformation::translate(0.0, -self.feel.lift * h * (1.0 - p))
            * Transformation::translate(c.x, c.y)
            * Transformation::scale(s)
            * Transformation::translate(-c.x, -c.y)
    }
}

impl Widget<Message, iced::Theme, iced::Renderer> for Press<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        let now = Instant::now();
        tree::State::new(State {
            hover: Ease::new(now),
            press: Ease::new(now),
        })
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
        if !motion::reduced() {
            let now = Instant::now();
            let over = cursor.is_over(layout.bounds());
            let st = tree.state.downcast_mut::<State>();
            let mut changed = st.hover.set(f32::from(u8::from(over)), now, dur::HOVER);
            match event {
                Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) if over => {
                    changed |= st.press.set(1.0, now, dur::PRESS);
                }
                Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                    changed |= st.press.set(0.0, now, dur::PRESS);
                }
                Event::Mouse(mouse::Event::CursorLeft) => {
                    changed |= st.hover.set(0.0, now, dur::HOVER);
                    changed |= st.press.set(0.0, now, dur::PRESS);
                }
                _ => {}
            }
            let moving = st.hover.moving(now, dur::HOVER) || st.press.moving(now, dur::PRESS);
            if changed || moving {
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
        let content = &tree.children[0];
        let (h, p) = if motion::reduced() {
            (0.0, 0.0)
        } else {
            Self::progress(tree.state.downcast_ref::<State>(), Instant::now())
        };
        if h < 1e-3 && p < 1e-3 {
            self.content
                .as_widget()
                .draw(content, renderer, theme, style, layout, cursor, viewport);
            return;
        }
        let bounds = layout.bounds();
        <iced::Renderer as renderer::Renderer>::with_transformation(
            renderer,
            self.transformation(bounds, h, p),
            |r| {
                if let Some((radius, c)) = self.feel.glow {
                    <iced::Renderer as renderer::Renderer>::fill_quad(
                        r,
                        renderer::Quad {
                            bounds: bounds.shrink(2.0),
                            border: Border::default().rounded(radius),
                            shadow: Shadow {
                                color: Color { a: c.a * h, ..c },
                                offset: Vector::new(0.0, 4.0 * h),
                                blur_radius: 18.0 * h,
                            },
                            snap: false,
                        },
                        Color::TRANSPARENT,
                    );
                }
                self.content
                    .as_widget()
                    .draw(content, r, theme, style, layout, cursor, viewport);
            },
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

/// Where to draw a [`Shift`]ed element, from its layout bounds:
/// (offset, scale about its centre).
type Place<'a> = Box<dyn Fn(Rectangle) -> (Vector, f32) + 'a>;

pub struct Shift<'a> {
    content: Element<'a, Message>,
    place: Place<'a>,
    inert: bool,
}

/// Draw `el` moved / scaled by `place(bounds)` (scale 0: not drawn, its
/// space kept). `inert`: takes no input (a card on its way out).
pub fn shift<'a>(
    el: impl Into<Element<'a, Message>>,
    inert: bool,
    place: impl Fn(Rectangle) -> (Vector, f32) + 'a,
) -> Element<'a, Message> {
    Element::new(Shift {
        content: el.into(),
        place: Box::new(place),
        inert,
    })
}

impl Widget<Message, iced::Theme, iced::Renderer> for Shift<'_> {
    fn tag(&self) -> tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> tree::State {
        self.content.as_widget().state()
    }

    fn children(&self) -> Vec<Tree> {
        self.content.as_widget().children()
    }

    fn diff(&self, tree: &mut Tree) {
        self.content.as_widget().diff(tree);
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
        self.content.as_widget_mut().layout(tree, renderer, limits)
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
        if self.inert {
            return;
        }
        self.content.as_widget_mut().update(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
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
        let bounds = layout.bounds();
        let (v, s) = (self.place)(bounds);
        if s <= 0.0 {
            return;
        }
        if v.x.abs() < 0.01 && v.y.abs() < 0.01 && (s - 1.0).abs() < 1e-4 {
            self.content
                .as_widget()
                .draw(tree, renderer, theme, style, layout, cursor, viewport);
            return;
        }
        let c = bounds.center();
        let t = Transformation::translate(v.x + c.x, v.y + c.y)
            * Transformation::scale(s)
            * Transformation::translate(-c.x, -c.y);
        // The moved content may be outside the viewport it was culled to.
        let wide = Rectangle {
            x: viewport.x - v.x.abs(),
            y: viewport.y - v.y.abs(),
            width: viewport.width + 2.0 * v.x.abs(),
            height: viewport.height + 2.0 * v.y.abs(),
        };
        <iced::Renderer as renderer::Renderer>::with_transformation(renderer, t, |r| {
            self.content
                .as_widget()
                .draw(tree, r, theme, style, layout, cursor, &wide);
        });
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        if self.inert {
            return mouse::Interaction::None;
        }
        self.content
            .as_widget()
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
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
            .operate(tree, layout, renderer, operation);
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, iced::Theme, iced::Renderer>> {
        self.content
            .as_widget_mut()
            .overlay(tree, layout, renderer, viewport, translation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ease_reverses_from_where_it_is() {
        let t0 = Instant::now();
        let mut e = Ease::new(t0);
        assert!(e.set(1.0, t0, dur::HOVER));
        assert!(!e.set(1.0, t0, dur::HOVER), "same target is no change");
        let mid = t0 + dur::HOVER / 2;
        let v = e.value(mid, dur::HOVER);
        assert!(v > 0.3 && v < 1.0);
        e.set(0.0, mid, dur::HOVER);
        assert!(
            (e.value(mid, dur::HOVER) - v).abs() < 1e-4,
            "no jump on reverse"
        );
        assert_eq!(e.value(mid + dur::HOVER, dur::HOVER), 0.0);
    }
}
