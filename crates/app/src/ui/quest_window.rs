//! The Quest look's window (v0.9.0, v0.9.1): the matter view, the Act panel
//! and the Ongoing cards composed like a quest window. A dark metal frame; a
//! thin title plate across the top with the title centred in light text and
//! small rivets at its ends; the red close X beside it; the parchment text
//! area; and a dark footer bar holding the window's buttons (the main action
//! on the left, the closing one on the right). Same content as Classic;
//! only the dressing and the placement of the buttons differ. Classic never
//! builds any of this.
//!
//! Everything is painted here with plain quads behind the content (bevel
//! edges are thin bars, lit top/left and shadowed bottom/right; rivets are
//! stacked bars) and the X is two drawn strokes. No image, texture, glyph
//! art or asset; nothing moves on hover. Colours are sampled from the
//! reference (numbers only: docs/quest-window-colours.md).

use super::Message;
use super::quest_draw;
use crate::theme::{self, alpha, mix, quest, size, space};
use iced::widget::canvas::{self, Path, Stroke};
use iced::widget::{Row, Space, button, column, container, row, stack, text};
use iced::{
    Alignment, Border, Color, Element, Event, Length, Padding, Point, Rectangle, Shadow, Size,
    Vector,
};
use iced_graphics::core::layout::{self, Layout};
use iced_graphics::core::widget::{self, Tree, Widget};
use iced_graphics::core::{Clipboard, Shell, mouse, overlay, renderer};

use crate::theme::quest_style::sampled as rc;

/// A section heading inside the parchment ("Objectives").
pub const HEADING: f32 = 16.0;
/// The short label on the slim title plate (who or where, like the
/// reference's name plate); the real title is [`title_block`] on the
/// parchment.
pub const PLATE_TEXT: f32 = 14.0;
/// The window's large title at the top of the parchment (Cinzel Bold).
pub const TITLE: f32 = 25.0;
/// Close X: plate and glyph edge.
const CLOSE: f32 = 26.0;
const CLOSE_GLYPH: f32 = 10.0;

/// What a painted layer draws behind its content.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Paint {
    /// The title plate: black outline, lit top rim, dark body, grey lower
    /// rim, a rivet at each end.
    Banner,
    /// The footer bar's edges over the stone texture: a tint toward the
    /// sampled footer colour, black outline, a faint lit top line.
    Footer,
    /// The metal rim around a button or the close plate.
    Rim,
    /// A thin metal frame over the stone texture (cards, a window that
    /// already sits in the app's frame): black outline, 2 px grey bevel,
    /// a dark inner line.
    ThinFrame,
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

/// A 1 px outline.
fn outline(out: &mut Vec<Quad>, b: Rectangle, c: Color) {
    bevel(out, b, 1.0, c, c);
}

/// A small diamond rivet centred on (`cx`, `cy`): stacked bars, light upper
/// half and darker lower half, with a dark outline.
fn rivet(out: &mut Vec<Quad>, cx: f32, cy: f32) {
    for (dy, w) in [
        (-3.0, 1.0),
        (-2.0, 3.0),
        (-1.0, 5.0),
        (0.0, 7.0),
        (1.0, 5.0),
        (2.0, 3.0),
        (3.0, 1.0),
    ] {
        out.push(bar(cx - w / 2.0 - 1.0, cy + dy, w + 2.0, 1.0, rc::OUTLINE));
    }
    for (dy, w) in [(-2.0, 1.0), (-1.0, 3.0), (0.0, 5.0), (1.0, 3.0), (2.0, 1.0)] {
        let c = if dy < 0.0 {
            rc::PLATE_RIM_LIGHT
        } else {
            rc::RIM_DARK
        };
        out.push(bar(cx - w / 2.0, cy + dy, w, 1.0, c));
    }
}

/// The quads a layer paints in `b`, back to front.
pub fn plan(p: Paint, b: Rectangle) -> Vec<Quad> {
    let mut q = Vec::new();
    match p {
        Paint::Banner => {
            let half = (b.height / 2.0).floor();
            q.push(bar(b.x, b.y, b.width, half, rc::PLATE));
            q.push(bar(
                b.x,
                b.y + half,
                b.width,
                b.height - half,
                rc::PLATE_LOW,
            ));
            outline(&mut q, b, rc::OUTLINE);
            let i = shrink(b, 1.0);
            q.push(bar(i.x, i.y, i.width, 1.0, rc::PLATE_RIM_LIGHT));
            q.push(bar(i.x, i.y + i.height - 1.0, i.width, 1.0, rc::PLATE_RIM));
            let cy = (b.y + b.height / 2.0).floor();
            rivet(&mut q, b.x + 7.0, cy);
            rivet(&mut q, b.x + b.width - 7.0, cy);
        }
        Paint::Footer => {
            let half = (b.height / 2.0).floor();
            q.push(bar(b.x, b.y, b.width, half, alpha(rc::FOOTER, 0.55)));
            q.push(bar(
                b.x,
                b.y + half,
                b.width,
                b.height - half,
                alpha(rc::FOOTER_LOW, 0.65),
            ));
            outline(&mut q, b, rc::OUTLINE);
            q.push(bar(
                b.x + 1.0,
                b.y + 1.0,
                b.width - 2.0,
                1.0,
                alpha(rc::RIM_LIGHT, 0.7),
            ));
        }
        Paint::ThinFrame => {
            outline(&mut q, b, rc::OUTLINE);
            let i = shrink(b, 1.0);
            bevel(&mut q, i, 2.0, quest::BEVEL_LIGHT, quest::BEVEL_DARK);
            let j = shrink(b, THIN_FRAME - 1.0);
            outline(&mut q, j, alpha(rc::OUTLINE, 0.85));
        }
        Paint::Rim => {
            bevel(&mut q, b, 1.0, rc::RIM_LIGHT, rc::RIM_DARK);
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

/// The window: the title `banner` (see [`banner`]) across the top, `body` on
/// the parchment and `footer` (see [`footer`]) along the bottom, all in the
/// metal frame. `fill`: the window takes the full height and the parchment
/// fills it (pass a scrollable body); otherwise it is as tall as its body.
pub fn window<'a>(
    banner: Element<'a, Message>,
    body: impl Into<Element<'a, Message>>,
    footer: Option<Element<'a, Message>>,
    fill: bool,
) -> Element<'a, Message> {
    framed(banner, body, footer, fill, false)
}

/// [`window`] in the thin frame: for a window that already sits inside the
/// app's stone frame (the matter view), so the frames don't stack up.
pub fn inner_window<'a>(
    banner: Element<'a, Message>,
    body: impl Into<Element<'a, Message>>,
    footer: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    framed(banner, body, footer, true, true)
}

fn framed<'a>(
    banner: Element<'a, Message>,
    body: impl Into<Element<'a, Message>>,
    footer: Option<Element<'a, Message>>,
    fill: bool,
    thin: bool,
) -> Element<'a, Message> {
    let h = if fill { Length::Fill } else { Length::Shrink };
    let sheet = quest_draw::parchment(
        container(body)
            .padding([space::LG, space::XL])
            .width(Length::Fill)
            .height(h),
    );
    let mut col = column![banner, sheet].spacing(space::XS).height(h);
    if let Some(f) = footer {
        col = col.push(f);
    }
    if thin {
        thin_frame(col, h)
    } else {
        quest_draw::frame(container(col).width(Length::Fill).height(h))
    }
}

/// A card as a small window (Ongoing): `body` on the parchment, the
/// `footer` bar below, in a thinner metal frame. No title plate: the card's
/// own title (with its marker) is part of the body.
pub fn card_window<'a>(
    body: impl Into<Element<'a, Message>>,
    footer: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let mut col = column![quest_draw::parchment(
        container(body).padding(space::LG).width(Length::Fill),
    )]
    .spacing(space::XXS);
    if let Some(f) = footer {
        col = col.push(f);
    }
    thin_frame(col, Length::Shrink)
}

/// The title plate: `title` centred in light text, rivets at the ends; the
/// red close X beside it when `close` is given.
pub fn banner<'a>(title: &str, close: Option<Message>) -> Element<'a, Message> {
    let plate = painted(
        Paint::Banner,
        container(
            text(title.to_owned())
                .size(PLATE_TEXT)
                .font(theme::SANS_SEMIBOLD)
                .color(rc::TITLE)
                .align_x(Alignment::Center)
                .wrapping(text::Wrapping::WordOrGlyph),
        )
        .padding([space::XS, space::XL])
        .center_x(Length::Fill),
    );
    match close {
        Some(m) => row![plate, close_button(m)]
            .spacing(space::XS)
            .align_y(Alignment::Center)
            .into(),
        None => plate,
    }
}

/// The window's title at the top of the parchment, like the reference's
/// quest name: large Cinzel Bold in the heading red-brown, the ornamental
/// divider, then the status line in body size.
pub fn title_block<'a>(title: &str, status: Option<String>) -> Element<'a, Message> {
    let mut c = column![
        text(title.to_owned())
            .size(TITLE)
            .font(theme::HEADING)
            .color(quest::HEADING)
            .wrapping(text::Wrapping::WordOrGlyph),
        quest_draw::ornament(),
    ]
    .spacing(space::SM);
    if let Some(s) = status.filter(|s| !s.trim().is_empty()) {
        c = c.push(
            text(s)
                .size(size::BODY.get())
                .font(theme::SANS)
                .color(theme::color::TEXT)
                .wrapping(text::Wrapping::WordOrGlyph),
        );
    }
    c.into()
}

/// The footer bar: `left` buttons at the start, `right` ones at the end.
pub fn footer<'a>(
    left: Vec<Element<'a, Message>>,
    right: Vec<Element<'a, Message>>,
) -> Element<'a, Message> {
    let mut r = Row::new().spacing(space::SM).align_y(Alignment::Center);
    for e in left {
        r = r.push(e);
    }
    r = r.push(Space::new().width(Length::Fill));
    for e in right {
        r = r.push(e);
    }
    quest_draw::stone(painted(
        Paint::Footer,
        container(r)
            .padding([space::XS, space::XS])
            .height(Length::Fixed(FOOTER_H))
            .center_y(Length::Fixed(FOOTER_H))
            .width(Length::Fill),
    ))
}

/// The thin frame's width (cards, nested windows).
pub const THIN_FRAME: f32 = 5.0;

fn thin_frame<'a>(content: impl Into<Element<'a, Message>>, h: Length) -> Element<'a, Message> {
    quest_draw::stone(painted(
        Paint::ThinFrame,
        container(content)
            .padding(THIN_FRAME)
            .width(Length::Fill)
            .height(h),
    ))
}

/// The footer bar's height (a button and its rim, with a little room).
pub const FOOTER_H: f32 = 40.0;

/// Gold button text with a dark drop shadow (1 px down-right).
fn gold_label<'a>(label: String, enabled: bool, sz: f32) -> Element<'a, Message> {
    let fg = if enabled {
        rc::BUTTON_TEXT
    } else {
        mix(rc::BUTTON_TEXT, Color::from_rgb(0.5, 0.48, 0.44), 0.65)
    };
    let t = |c: Color| {
        text(label.clone())
            .size(sz)
            .font(theme::SANS_SEMIBOLD)
            .color(c)
            .wrapping(text::Wrapping::None)
    };
    stack![
        container(t(alpha(rc::TEXT_SHADOW, if enabled { 0.95 } else { 0.4 })))
            .padding(Padding::ZERO.top(1.0).left(1.0)),
        t(fg),
    ]
    .into()
}

/// A window button: the red plate (sampled colours, vertical bevel, black
/// line) in a grey metal rim, gold label with a shadow. `None`: disabled.
pub fn action<'a>(label: impl Into<String>, on_press: Option<Message>) -> Element<'a, Message> {
    let enabled = on_press.is_some();
    let label = label.into();
    let w = button_width(&label);
    painted(
        Paint::Rim,
        container(
            button(container(gold_label(label, enabled, BUTTON_TEXT)).center_x(Length::Fixed(w)))
                .padding([space::XS, space::MD])
                .style(|_, s| theme::quest_style::window_button(s))
                .on_press_maybe(on_press),
        )
        .padding(1.0),
    )
}

/// A secondary window button (v0.10.2): [`action`] on the dark iron plate,
/// for Act next to the agent's offer.
pub fn action_secondary<'a>(
    label: impl Into<String>,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let enabled = on_press.is_some();
    let label = label.into();
    let w = button_width(&label);
    painted(
        Paint::Rim,
        container(
            button(container(gold_label(label, enabled, BUTTON_TEXT)).center_x(Length::Fixed(w)))
                .padding([space::XS, space::MD])
                .style(|_, s| theme::quest_style::window_button_secondary(s))
                .on_press_maybe(on_press),
        )
        .padding(1.0),
    )
}

/// Window buttons are wide plates with the label centred (like the
/// reference's Accept / Decline): at least [`BUTTON_MIN`], more for long
/// labels (estimated from the label length).
pub fn button_width(label: &str) -> f32 {
    (label.chars().count() as f32 * BUTTON_TEXT * 0.56).max(BUTTON_MIN)
}

/// Window button label size (gold, with a shadow): fixed, like the
/// reference's buttons, whatever the body text scale.
pub const BUTTON_TEXT: f32 = 15.0;

/// The narrowest window button's label area.
pub const BUTTON_MIN: f32 = 84.0;

/// [`action`] with a tooltip below it.
pub fn action_tip<'a>(
    label: impl Into<String>,
    on_press: Option<Message>,
    tip_text: &'a str,
) -> Element<'a, Message> {
    tip(action(label, on_press), tip_text)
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
    column![head, quest_draw::ornament(), body.into()]
        .spacing(space::MD)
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

/// The close X: a red plate with a gold X, black line and grey metal rim.
pub fn close_button<'a>(on_press: Message) -> Element<'a, Message> {
    painted(
        Paint::Rim,
        container(
            button(
                container(
                    canvas::Canvas::new(CloseX)
                        .width(Length::Fixed(CLOSE_GLYPH))
                        .height(Length::Fixed(CLOSE_GLYPH)),
                )
                .center_x(Length::Fixed(CLOSE - 2.0))
                .center_y(Length::Fixed(CLOSE - 2.0)),
            )
            .padding(0)
            .style(close_plate)
            .on_press(on_press),
        )
        .padding(1.0),
    )
}

fn close_plate(_: &iced::Theme, s: button::Status) -> button::Style {
    let bg = match s {
        button::Status::Hovered => mix(rc::CLOSE, rc::BUTTON_LIGHT, 0.5),
        button::Status::Pressed => mix(rc::CLOSE, Color::BLACK, 0.4),
        _ => rc::CLOSE,
    };
    button::Style {
        background: Some(bg.into()),
        border: Border {
            color: rc::OUTLINE,
            width: 1.0,
            radius: 0.0.into(),
        },
        shadow: Shadow::default(),
        ..Default::default()
    }
}

/// The X: two strokes in gold over a dark outline.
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
                .with_line_cap(canvas::LineCap::Square)
        };
        f.stroke(&x, stroke(rc::TEXT_SHADOW, 4.0));
        f.stroke(&x, stroke(rc::CLOSE_X, 2.25));
        vec![f.into_geometry()]
    }
}

/// WCAG contrast ratio of two opaque colours.
#[cfg(test)]
pub fn contrast(a: Color, b: Color) -> f32 {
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
    let (x, y) = (lum(a), lum(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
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

    const ALL: [Paint; 4] = [Paint::Banner, Paint::Footer, Paint::Rim, Paint::ThinFrame];

    fn inside(q: &Quad, b: Rectangle) -> bool {
        q.bounds.x >= b.x - 0.01
            && q.bounds.y >= b.y - 0.01
            && q.bounds.x + q.bounds.width <= b.x + b.width + 0.01
            && q.bounds.y + q.bounds.height <= b.y + b.height + 0.01
    }

    #[test]
    fn every_layer_paints_inside_its_bounds() {
        for p in ALL {
            let q = plan(p, r());
            assert!(!q.is_empty());
            assert!(q.iter().all(|q| inside(q, r())), "{p:?}");
        }
    }

    #[test]
    fn plates_use_the_sampled_colours() {
        let banner = plan(Paint::Banner, r());
        assert_eq!(banner[0].fill, rc::PLATE);
        assert_eq!(banner[1].fill, rc::PLATE_LOW);
        assert!(banner.iter().any(|q| q.fill == rc::PLATE_RIM_LIGHT));
        // The footer tints the stone toward the sampled colour.
        let footer = plan(Paint::Footer, r());
        assert_eq!(
            Color {
                a: 1.0,
                ..footer[0].fill
            },
            rc::FOOTER
        );
        // Rims: lit top, shadowed bottom.
        let rim = plan(Paint::Rim, r());
        assert_eq!(rim[0].fill, rc::RIM_LIGHT);
        assert_eq!(rim[2].fill, rc::RIM_DARK);
    }

    #[test]
    fn the_button_style_matches_the_sampled_plate() {
        let s = theme::quest_style::window_button(button::Status::Active);
        assert_eq!(s.text_color, rc::BUTTON_TEXT);
        assert_eq!(s.border.color, rc::OUTLINE_RED);
        // Pressed and disabled differ from the resting plate.
        let p = theme::quest_style::window_button(button::Status::Pressed);
        let d = theme::quest_style::window_button(button::Status::Disabled);
        assert_ne!(p.background, s.background);
        assert_ne!(d.background, s.background);
    }

    #[test]
    fn buttons_are_wide_plates() {
        assert_eq!(button_width("Act"), BUTTON_MIN);
        assert!(button_width("Accept selected (12)") > BUTTON_MIN);
    }

    #[test]
    fn readable_contrast() {
        // Button text on the button body (>= 4.5:1), the title on its plate.
        assert!(contrast(rc::BUTTON_TEXT, rc::BUTTON) >= 4.5);
        assert!(contrast(rc::BUTTON_TEXT, rc::BUTTON_DEEP) >= 4.5);
        assert!(contrast(rc::TITLE, rc::PLATE) >= 7.0);
        assert!(contrast(rc::CLOSE_X, rc::CLOSE) >= 4.5);
    }

    #[test]
    fn tiny_areas_never_get_negative_sizes() {
        let tiny = Rectangle {
            x: 0.0,
            y: 0.0,
            width: 3.0,
            height: 2.0,
        };
        for p in ALL {
            assert!(
                plan(p, tiny)
                    .iter()
                    .all(|q| q.bounds.width >= 0.0 && q.bounds.height >= 0.0)
            );
        }
    }
}
