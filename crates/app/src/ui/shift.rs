//! Layout animation, drawn in place: [`shift`] draws an element offset by a
//! function of where it was laid out (an Ongoing card gliding from its
//! measured old place, FLIP), or not at all (a card waiting to fade in).
//! Unlike `float` it draws in the normal pass, under panels and inside the
//! scroll clip. Not a hover effect: nothing here reacts to the pointer.

use super::Message;
// The widget API through iced_graphics (iced's `advanced` feature is off).
use iced::{Element, Event, Length, Rectangle, Size, Vector};
use iced_graphics::core::layout::{self, Layout};
use iced_graphics::core::widget::{self, Tree, Widget, tree};
use iced_graphics::core::{Clipboard, Shell, mouse, overlay, renderer};

/// Where to draw a [`Shift`]ed element, from its layout bounds: an
/// offset, or `None` to not draw it (its space is kept).
type Place<'a> = Box<dyn Fn(Rectangle) -> Option<Vector> + 'a>;

pub struct Shift<'a> {
    content: Element<'a, Message>,
    place: Place<'a>,
    inert: bool,
}

/// Draw `el` offset by `place(bounds)` (`None`: not drawn, its space
/// kept). `inert`: takes no input (a card on its way out).
pub fn shift<'a>(
    el: impl Into<Element<'a, Message>>,
    inert: bool,
    place: impl Fn(Rectangle) -> Option<Vector> + 'a,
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
        let Some(v) = (self.place)(layout.bounds()) else {
            return;
        };
        if v.x.abs() < 0.01 && v.y.abs() < 0.01 {
            self.content
                .as_widget()
                .draw(tree, renderer, theme, style, layout, cursor, viewport);
            return;
        }
        // The moved content may be outside the viewport it was culled to.
        let wide = Rectangle {
            x: viewport.x - v.x.abs(),
            y: viewport.y - v.y.abs(),
            width: viewport.width + 2.0 * v.x.abs(),
            height: viewport.height + 2.0 * v.y.abs(),
        };
        <iced::Renderer as renderer::Renderer>::with_translation(renderer, v, |r| {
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
