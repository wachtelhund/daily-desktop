//! The Quest look's window (v0.9.0): the full-page matter view and the Act
//! panel framed like a quest window. A dark stone frame with a grey bevel,
//! a darker title plate with the title in gold, and a parchment text area
//! whose edges warm and darken (a vignette). Same content and structure as
//! Classic; only the dressing differs. Classic never builds any of this.
//!
//! Everything is painted here with plain quads behind the content: bevel
//! edges are thin bars (lit top/left, shadowed bottom/right), the vignette is
//! a stack of 2 px rings whose alpha falls off inward. No image, texture,
//! font glyph art or gradient; nothing moves on hover.

use super::Message;
use crate::theme::{self, alpha, mix, quest, size, space};
use iced::widget::canvas::{self, Path, Stroke};
use iced::widget::{Column, button, column, container, row, text};
use iced::{
    Alignment, Border, Color, Element, Event, Length, Point, Rectangle, Shadow, Size, Vector,
};
use iced_graphics::core::layout::{self, Layout};
use iced_graphics::core::widget::{self, Tree, Widget};
use iced_graphics::core::{Clipboard, Shell, mouse, overlay, renderer};

/// Title size on the matter page and in the Act panel.
pub const TITLE_PAGE: f32 = 22.0;
pub const TITLE_PANEL: f32 = 17.0;
/// A section heading inside the parchment ("Objectives").
pub const HEADING: f32 = 16.0;
/// The stone frame's width around the plate and the parchment.
const FRAME: f32 = space::SM;
/// How far in the parchment's warm edge and dark rim reach.
const WARM_DEPTH: usize = 22;
const RIM_DEPTH: usize = 6;
const RING: f32 = 2.0;
/// The close X: plate and glyph edge.
const CLOSE: f32 = 24.0;
const CLOSE_GLYPH: f32 = 10.0;

/// What a painted layer draws behind its content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paint {
    /// Dark stone with a raised grey bevel and small gold corner studs.
    Frame,
    /// The title plate: darker stone, bevel, a gold trim along the bottom.
    Banner,
    /// Parchment, warm at the edges, a dark low-alpha rim, sunken edge.
    Parchment,
}

/// A quad: `bounds` filled with `fill`, with an optional ring `border`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Quad {
    pub bounds: Rectangle,
    pub fill: Color,
    pub border: Option<(f32, Color)>,
}

fn bar(x: f32, y: f32, w: f32, h: f32, c: Color) -> Quad {
    Quad {
        bounds: Rectangle {
            x,
            y,
            width: w.max(0.0),
            height: h.max(0.0),
        },
        fill: c,
        border: None,
    }
}

fn shrink(b: Rectangle, d: f32) -> Rectangle {
    Rectangle {
        x: b.x + d,
        y: b.y + d,
        width: (b.width - 2.0 * d).max(0.0),
        height: (b.height - 2.0 * d).max(0.0),
    }
}

/// Bevel bars: `tl` on the top and left edges, `br` on the bottom and right.
fn bevel(out: &mut Vec<Quad>, b: Rectangle, w: f32, tl: Color, br: Color) {
    out.push(bar(b.x, b.y, b.width, w, tl));
    out.push(bar(b.x, b.y, w, b.height, tl));
    out.push(bar(b.x, b.y + b.height - w, b.width, w, br));
    out.push(bar(b.x + b.width - w, b.y, w, b.height, br));
}

/// Rings from the edge inward, alpha `max` at the edge falling to 0.
fn falloff(out: &mut Vec<Quad>, b: Rectangle, c: Color, max: f32, depth: usize) {
    for i in 0..depth {
        let k = 1.0 - i as f32 / depth as f32;
        out.push(Quad {
            bounds: shrink(b, i as f32 * RING),
            fill: Color::TRANSPARENT,
            border: Some((RING, alpha(c, max * k * k))),
        });
    }
}

/// The quads a layer paints in `b`, back to front.
pub fn plan(p: Paint, b: Rectangle) -> Vec<Quad> {
    let mut q = Vec::new();
    match p {
        Paint::Frame => {
            q.push(bar(b.x, b.y, b.width, b.height, quest::STONE));
            bevel(&mut q, b, 2.0, quest::BEVEL_LIGHT, quest::BEVEL_DARK);
            // A second, finer line inside: the frame reads as forged, not flat.
            bevel(
                &mut q,
                shrink(b, 3.0),
                1.0,
                alpha(quest::BEVEL_DARK, 0.8),
                alpha(quest::STONE_LIGHT, 0.9),
            );
            for (x, y) in [
                (b.x + 4.0, b.y + 4.0),
                (b.x + b.width - 8.0, b.y + 4.0),
                (b.x + 4.0, b.y + b.height - 8.0),
                (b.x + b.width - 8.0, b.y + b.height - 8.0),
            ] {
                q.push(bar(x, y, 4.0, 4.0, quest::GOLD_TRIM_DARK));
                q.push(bar(x, y, 3.0, 3.0, quest::GOLD_TRIM));
            }
        }
        Paint::Banner => {
            q.push(bar(
                b.x,
                b.y,
                b.width,
                b.height,
                mix(quest::STONE, quest::BEVEL_DARK, 0.65),
            ));
            bevel(
                &mut q,
                b,
                1.0,
                alpha(quest::BEVEL_LIGHT, 0.7),
                quest::BEVEL_DARK,
            );
            let y = b.y + b.height;
            q.push(bar(
                b.x + 1.0,
                y - 3.0,
                b.width - 2.0,
                1.0,
                quest::GOLD_TRIM,
            ));
            q.push(bar(
                b.x + 1.0,
                y - 2.0,
                b.width - 2.0,
                1.0,
                quest::GOLD_TRIM_DARK,
            ));
        }
        Paint::Parchment => {
            q.push(bar(b.x, b.y, b.width, b.height, quest::PARCHMENT));
            falloff(&mut q, b, quest::PARCHMENT_EDGE, 0.85, WARM_DEPTH);
            falloff(&mut q, b, quest::VIGNETTE, 0.35, RIM_DEPTH);
            // Sunken into the frame: shadow on top/left, light on bottom/right.
            bevel(
                &mut q,
                b,
                1.0,
                quest::BEVEL_DARK,
                alpha(quest::BEVEL_LIGHT, 0.6),
            );
        }
    }
    q
}

/// `content` with `paint` drawn behind it (same size as the content).
struct Painted<'a> {
    paint: Paint,
    content: Element<'a, Message>,
}

impl Widget<Message, iced::Theme, iced::Renderer> for Painted<'_> {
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
        for q in plan(self.paint, layout.bounds()) {
            let (width, color) = q.border.unwrap_or((0.0, Color::TRANSPARENT));
            <iced::Renderer as renderer::Renderer>::fill_quad(
                renderer,
                renderer::Quad {
                    bounds: q.bounds,
                    border: Border {
                        width,
                        color,
                        radius: 0.0.into(),
                    },
                    shadow: Shadow::default(),
                    snap: true,
                },
                q.fill,
            );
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

fn painted<'a>(paint: Paint, content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    Element::new(Painted {
        paint,
        content: content.into(),
    })
}

/// The window: `banner` on the title plate, `body` on the parchment, both in
/// the stone frame. `fill`: the window takes the full height (the Act panel;
/// the body then fills the parchment); otherwise it is as tall as its body.
pub fn window<'a>(
    banner: impl Into<Element<'a, Message>>,
    body: impl Into<Element<'a, Message>>,
    fill: bool,
) -> Element<'a, Message> {
    let h = if fill { Length::Fill } else { Length::Shrink };
    let plate = painted(
        Paint::Banner,
        container(banner)
            .padding([space::MD, space::LG])
            .width(Length::Fill),
    );
    let sheet = painted(
        Paint::Parchment,
        container(body)
            .padding(space::XL)
            .width(Length::Fill)
            .height(h),
    );
    painted(
        Paint::Frame,
        container(column![plate, sheet].spacing(space::XS).height(h))
            .padding(FRAME)
            .width(Length::Fill)
            .height(h),
    )
}

/// The title plate's content: the title in gold display serif, a line under
/// it, and controls on the right.
pub fn banner<'a>(
    title: &str,
    subtitle: Option<String>,
    title_size: f32,
    right: Vec<Element<'a, Message>>,
) -> Element<'a, Message> {
    let mut words: Column<'a, Message> = column![
        text(title.to_owned())
            .size(title_size)
            .font(theme::HEADING)
            .color(quest::GOLD)
            .wrapping(text::Wrapping::WordOrGlyph),
    ]
    .spacing(space::XXS)
    .width(Length::Fill);
    if let Some(s) = subtitle.filter(|s| !s.trim().is_empty()) {
        words = words.push(
            text(s)
                .size(size::SMALL)
                .font(theme::SANS)
                .color(alpha(quest::PARCHMENT, 0.82))
                .wrapping(text::Wrapping::WordOrGlyph),
        );
    }
    let mut r = row![words].spacing(space::MD).align_y(Alignment::Center);
    for e in right {
        r = r.push(e);
    }
    r.into()
}

/// A section heading on the parchment ("Objectives"): display serif in the
/// red-brown heading ink.
pub fn heading<'a>(s: &str) -> iced::widget::Text<'a> {
    text(s.to_owned())
        .size(HEADING)
        .font(theme::HEADING)
        .color(quest::HEADING)
}

/// A titled section on the parchment: heading, optional right-hand note,
/// then `body` (no extra box: the parchment is the page).
pub fn section<'a>(
    title: &str,
    action: Option<Element<'a, Message>>,
    body: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    let mut head = row![heading(title).width(Length::Fill)].align_y(Alignment::Center);
    if let Some(a) = action {
        head = head.push(a);
    }
    column![head, rule(), body.into()].spacing(space::MD).into()
}

/// A thin ink rule under a heading (with a lighter line below: pressed in).
pub fn rule<'a>() -> Element<'a, Message> {
    column![
        container(iced::widget::Space::new().height(1.0))
            .width(Length::Fill)
            .style(|_| container::Style {
                background: Some(alpha(quest::HEADING, 0.45).into()),
                ..Default::default()
            }),
        container(iced::widget::Space::new().height(1.0))
            .width(Length::Fill)
            .style(|_| container::Style {
                background: Some(alpha(quest::PARCHMENT, 0.9).into()),
                ..Default::default()
            }),
    ]
    .into()
}

/// `content` with a short tooltip below it (the app's tooltip style).
pub fn tip<'a>(content: impl Into<Element<'a, Message>>, tip: &'a str) -> Element<'a, Message> {
    iced::widget::tooltip(
        content,
        container(text(tip).size(size::SMALL))
            .padding([space::XS, space::SM])
            .style(theme::tooltip),
        iced::widget::tooltip::Position::Bottom,
    )
    .gap(space::XS)
    .into()
}

/// The red close X on a small stone plate (closes the panel).
pub fn close<'a>(on_press: Message) -> Element<'a, Message> {
    button(
        container(
            canvas::Canvas::new(CloseX)
                .width(Length::Fixed(CLOSE_GLYPH))
                .height(Length::Fixed(CLOSE_GLYPH)),
        )
        .center_x(Length::Fixed(CLOSE))
        .center_y(Length::Fixed(CLOSE)),
    )
    .padding(0)
    .style(close_plate)
    .on_press(on_press)
    .into()
}

fn close_plate(_: &iced::Theme, s: button::Status) -> button::Style {
    let base = mix(quest::STONE, quest::BEVEL_DARK, 0.4);
    let bg = match s {
        button::Status::Hovered => mix(base, quest::STONE_LIGHT, 0.5),
        button::Status::Pressed => quest::BEVEL_DARK,
        _ => base,
    };
    button::Style {
        background: Some(bg.into()),
        border: Border {
            color: quest::BEVEL_LIGHT,
            width: 1.0,
            radius: 2.0.into(),
        },
        shadow: Shadow::default(),
        ..Default::default()
    }
}

/// The X: two strokes in the close red over a dark outline.
struct CloseX;

impl canvas::Program<Message> for CloseX {
    type State = ();

    fn draw(
        &self,
        _: &(),
        renderer: &iced::Renderer,
        _: &iced::Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut f = canvas::Frame::new(renderer, bounds.size());
        let (w, h) = (bounds.width, bounds.height);
        let x = Path::new(|b| {
            b.move_to(Point::new(1.5, 1.5));
            b.line_to(Point::new(w - 1.5, h - 1.5));
            b.move_to(Point::new(w - 1.5, 1.5));
            b.line_to(Point::new(1.5, h - 1.5));
        });
        let stroke = |c: Color, width: f32| {
            Stroke::default()
                .with_color(c)
                .with_width(width)
                .with_line_cap(canvas::LineCap::Round)
        };
        f.stroke(&x, stroke(quest::MARKER_OUTLINE, 4.0));
        f.stroke(&x, stroke(quest::CLOSE, 2.25));
        vec![f.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r() -> Rectangle {
        Rectangle {
            x: 10.0,
            y: 20.0,
            width: 400.0,
            height: 300.0,
        }
    }

    fn inside(q: &Quad, b: Rectangle) -> bool {
        q.bounds.x >= b.x
            && q.bounds.y >= b.y
            && q.bounds.x + q.bounds.width <= b.x + b.width + 0.01
            && q.bounds.y + q.bounds.height <= b.y + b.height + 0.01
    }

    #[test]
    fn every_layer_paints_inside_its_bounds() {
        for p in [Paint::Frame, Paint::Banner, Paint::Parchment] {
            let q = plan(p, r());
            assert!(!q.is_empty());
            assert!(q.iter().all(|q| inside(q, r())), "{p:?}");
            // The first quad is the opaque base fill of the whole area.
            assert_eq!(q[0].bounds, r());
            assert_eq!(q[0].fill.a, 1.0);
        }
    }

    #[test]
    fn colours_follow_the_spec() {
        let frame = plan(Paint::Frame, r());
        assert_eq!(frame[0].fill, quest::STONE);
        // Raised: lit top edge, shadowed bottom edge.
        assert_eq!(frame[1].fill, quest::BEVEL_LIGHT);
        assert_eq!(frame[3].fill, quest::BEVEL_DARK);
        let sheet = plan(Paint::Parchment, r());
        assert_eq!(sheet[0].fill, quest::PARCHMENT);
        // Sunken: the parchment's top edge is the dark one.
        let n = sheet.len();
        assert_eq!(sheet[n - 4].fill, quest::BEVEL_DARK);
    }

    #[test]
    fn the_vignette_is_strongest_at_the_edge_and_fades_inward() {
        let sheet = plan(Paint::Parchment, r());
        let warm: Vec<f32> = sheet
            .iter()
            .filter_map(|q| q.border)
            .filter(|(_, c)| Color { a: 1.0, ..*c } == quest::PARCHMENT_EDGE)
            .map(|(_, c)| c.a)
            .collect();
        assert_eq!(warm.len(), WARM_DEPTH);
        assert!(warm.windows(2).all(|w| w[0] > w[1]), "{warm:?}");
        assert!(warm[0] > 0.5 && *warm.last().unwrap() < 0.05);
    }

    #[test]
    fn tiny_areas_never_get_negative_sizes() {
        let tiny = Rectangle {
            x: 0.0,
            y: 0.0,
            width: 3.0,
            height: 2.0,
        };
        for p in [Paint::Frame, Paint::Banner, Paint::Parchment] {
            assert!(
                plan(p, tiny)
                    .iter()
                    .all(|q| q.bounds.width >= 0.0 && q.bounds.height >= 0.0)
            );
        }
    }
}
