//! Hover feedback for surfaces with no hover style of their own (Ongoing
//! cards): the border eases to the lighter neutral `color::BORDER_HOVER` in
//! `theme::motion::HOVER_MS` and back. Nothing moves, grows or glows, the
//! fill is untouched, and pressing changes nothing beyond the content's own
//! style. Instant under Reduce motion. Buttons, chips and rows use their
//! flat per-status styles from `theme` (iced switches those instantly).

use super::Message;
use crate::motion::{self, ease};
use crate::theme::{color, stroke};
// The widget API through iced_graphics (iced's `advanced` feature is off).
use iced::{Border, Color, Element, Event, Length, Rectangle, Size, Vector};
use iced_graphics::core::layout::{self, Layout};
use iced_graphics::core::widget::{self, Tree, Widget, tree};
use iced_graphics::core::{Clipboard, Shell, mouse, overlay, renderer};
use std::time::{Duration, Instant};

fn hover_dur() -> Duration {
    Duration::from_millis(crate::theme::motion::HOVER_MS)
}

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
        if motion::reduced() {
            return self.to;
        }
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
        !motion::reduced() && now.saturating_duration_since(self.at) < d
    }
}

struct State {
    hover: Ease,
}

pub struct Hover<'a> {
    content: Element<'a, Message>,
    radius: f32,
}

/// `el` (a bordered surface with corner `radius`) gets the hover border.
pub fn hover_edge<'a>(el: impl Into<Element<'a, Message>>, radius: f32) -> Element<'a, Message> {
    Element::new(Hover {
        content: el.into(),
        radius,
    })
}

impl Widget<Message, iced::Theme, iced::Renderer> for Hover<'_> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(State {
            hover: Ease::new(Instant::now()),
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
        let now = Instant::now();
        let over = cursor.is_over(layout.bounds())
            && !matches!(event, Event::Mouse(mouse::Event::CursorLeft));
        let st = tree.state.downcast_mut::<State>();
        let changed = st.hover.set(f32::from(u8::from(over)), now, hover_dur());
        if changed || st.hover.moving(now, hover_dur()) {
            shell.request_redraw();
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
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
        let h = tree
            .state
            .downcast_ref::<State>()
            .hover
            .value(Instant::now(), hover_dur());
        if h < 1e-3 {
            return;
        }
        // The lighter border over the surface's own (a hairline, no fill).
        <iced::Renderer as renderer::Renderer>::fill_quad(
            renderer,
            renderer::Quad {
                bounds: layout.bounds(),
                border: Border {
                    color: Color {
                        a: h,
                        ..color::BORDER_HOVER.get()
                    },
                    width: stroke::HAIRLINE,
                    radius: self.radius.into(),
                },
                ..renderer::Quad::default()
            },
            Color::TRANSPARENT,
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

    #[test]
    fn ease_reverses_from_where_it_is() {
        let d = hover_dur();
        let t0 = Instant::now();
        let mut e = Ease::new(t0);
        assert!(e.set(1.0, t0, d));
        assert!(!e.set(1.0, t0, d), "same target is no change");
        let mid = t0 + d / 2;
        let v = e.value(mid, d);
        assert!(v > 0.3 && v < 1.0);
        e.set(0.0, mid, d);
        assert!((e.value(mid, d) - v).abs() < 1e-4, "no jump on reverse");
        assert_eq!(e.value(mid + d, d), 0.0);
    }
}
