//! Settings > Appearance (v0.9.0): Classic and Quest side by side, each a
//! selectable card with a small drawn preview. Choosing one applies at once
//! (no restart) and is kept (`crate::appearance`).
//!
//! The previews draw each look from its own token values (`.classic` /
//! `.quest`), so both show correctly whichever look is active.

use super::{App, Message};
use crate::theme::{self, Kind, color, quest as q, quest_style, size, space};
use crate::ui::widgets::text;
use iced::widget::{Space, button, column, container, row};
use iced::{Alignment, Background, Border, Color, Element, Length, Theme};

const PREVIEW_W: f32 = 300.0;
const PREVIEW_H: f32 = 168.0;
const RAIL_W: f32 = 64.0;

pub fn view(app: &App) -> Element<'_, Message> {
    column![
        row![
            choice(app.look, Kind::Classic),
            choice(app.look, Kind::Quest)
        ]
        .spacing(space::LG),
        text("Applies at once and is kept on this Mac. You can switch back any time.")
            .size(size::SMALL)
            .color(color::TEXT_MUTED),
    ]
    .spacing(space::LG)
    .into()
}

fn name(k: Kind) -> (&'static str, &'static str) {
    match k {
        Kind::Classic => ("Classic", "The calm dark look."),
        Kind::Quest => ("Quest", "Parchment, stone and gold."),
    }
}

/// One selectable card: preview, a radio mark and the name.
fn choice<'a>(current: Kind, k: Kind) -> Element<'a, Message> {
    let selected = current == k;
    let (title, caption) = name(k);
    let mark = container(
        container(Space::new())
            .width(Length::Fixed(8.0))
            .height(Length::Fixed(8.0))
            .style(move |_: &Theme| container::Style {
                background: selected.then(|| Background::Color(color::ACCENT.get())),
                border: Border {
                    radius: 4.0.into(),
                    ..Border::default()
                },
                ..Default::default()
            }),
    )
    .center(Length::Fixed(16.0))
    .style(move |_: &Theme| container::Style {
        border: Border {
            color: if selected {
                color::ACCENT.get()
            } else {
                color::BORDER_HOVER.get()
            },
            width: theme::stroke::CONTROL,
            radius: 8.0.into(),
        },
        ..Default::default()
    });
    let body = column![
        preview(k),
        row![
            mark,
            column![
                text(title).size(size::BODY).font(theme::SANS_SEMIBOLD),
                text(caption).size(size::SMALL).color(color::TEXT_MUTED),
            ]
            .spacing(space::XXS),
        ]
        .spacing(space::MD)
        .align_y(Alignment::Center),
    ]
    .spacing(space::MD);
    button(body)
        .padding(space::MD)
        .style(theme::choice(selected))
        .on_press(Message::SetLook(k))
        .into()
}

fn fill(c: Color, edge: Option<Color>, r: f32) -> impl Fn(&Theme) -> container::Style {
    move |_| container::Style {
        background: Some(Background::Color(c)),
        border: Border {
            color: edge.unwrap_or(Color::TRANSPARENT),
            width: if edge.is_some() { 1.0 } else { 0.0 },
            radius: r.into(),
        },
        ..Default::default()
    }
}

/// A bar standing for a line of text.
fn bar<'a>(w: f32, h: f32, c: Color) -> Element<'a, Message> {
    container(Space::new())
        .width(Length::Fixed(w))
        .height(Length::Fixed(h))
        .style(fill(c, None, 1.0))
        .into()
}

/// The palette a preview draws with.
struct Mini {
    bg: Color,
    rail: Color,
    rail_text: Color,
    rail_sel: Color,
    card: Color,
    card_edge: Color,
    title: Color,
    text: Color,
    muted: Color,
    radius: f32,
}

fn mini(k: Kind) -> Mini {
    match k {
        Kind::Classic => Mini {
            bg: color::BG.classic,
            rail: color::BG_RAISED.classic,
            rail_text: color::TEXT_MUTED.classic,
            rail_sel: color::SURFACE_ACTIVE.classic,
            card: color::SURFACE.classic,
            card_edge: color::BORDER.classic,
            title: color::TEXT.classic,
            text: color::TEXT_MUTED.classic,
            muted: color::TEXT_FAINT.classic,
            radius: 3.0,
        },
        Kind::Quest => Mini {
            bg: q::PARCHMENT,
            rail: q::STONE,
            rail_text: color::TEXT_MUTED.stone,
            rail_sel: q::STONE_LIGHT,
            card: color::SURFACE.quest,
            card_edge: color::BORDER_HOVER.quest,
            title: q::HEADING,
            text: color::TEXT.quest,
            muted: color::TEXT_MUTED.quest,
            radius: 1.0,
        },
    }
}

/// A small drawn render of the look: sidebar, page title, one card with
/// lines of text and its primary button.
fn preview<'a>(k: Kind) -> Element<'a, Message> {
    let m = mini(k);
    let mut nav = column![].spacing(6.0);
    for (i, w) in [36.0, 30.0, 34.0].into_iter().enumerate() {
        let item = container(bar(
            w,
            4.0,
            if i == 0 && k == Kind::Quest {
                q::GOLD
            } else {
                m.rail_text
            },
        ))
        .padding([4.0, 6.0])
        .width(Length::Fill);
        nav = nav.push(if i == 0 {
            item.style(fill(m.rail_sel, None, m.radius))
        } else {
            item
        });
    }
    let rail = container(column![bar(20.0, 6.0, m.rail_text), nav].spacing(14.0))
        .padding([12.0, 6.0])
        .width(Length::Fixed(RAIL_W))
        .height(Length::Fill)
        .style(fill(m.rail, None, 0.0));
    let primary: Element<'a, Message> = match k {
        Kind::Classic => container(bar(30.0, 4.0, color::TEXT_ON_ACCENT.classic))
            .padding([5.0, 8.0])
            .style(fill(color::ACCENT.classic, None, 3.0))
            .into(),
        Kind::Quest => container(bar(30.0, 4.0, q::GOLD))
            .padding([5.0, 8.0])
            .style(|_: &Theme| container::Style {
                background: Some(quest_style::bevel(
                    q::RED,
                    q::RED_DEEP,
                    q::RED_LIGHT,
                    Color::from_rgb8(0x2a, 0x04, 0x03),
                    false,
                )),
                border: Border {
                    color: q::GOLD_TRIM_DARK,
                    width: 1.0,
                    radius: 1.0.into(),
                },
                ..Default::default()
            })
            .into(),
    };
    let card = container(
        column![
            bar(110.0, 6.0, m.title),
            bar(150.0, 4.0, m.text),
            bar(120.0, 4.0, m.muted),
            Space::new().height(Length::Fixed(4.0)),
            primary,
        ]
        .spacing(7.0),
    )
    .padding(10.0)
    .width(Length::Fill)
    .style(fill(m.card, Some(m.card_edge), m.radius + 1.0));
    let page = container(column![bar(70.0, 8.0, m.title), card].spacing(12.0))
        .padding(12.0)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(fill(m.bg, None, 0.0));
    container(row![rail, page])
        .width(Length::Fixed(PREVIEW_W))
        .height(Length::Fixed(PREVIEW_H))
        .clip(true)
        .style(fill(m.bg, Some(color::BORDER.get()), 4.0))
        .into()
}

#[cfg(test)]
mod tests {
    use super::super::snap;
    use super::*;

    #[test]
    fn default_is_classic_and_switching_applies_live() {
        let mut a = snap::demo_app(crate::ui::demo::snapshot());
        assert_eq!(a.look, Kind::Classic);
        let dir = std::env::temp_dir().join(format!(
            "nod-look-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        crate::appearance::set_path_for_tests(Some(dir.join("appearance.json")));
        let _ = a.update(Message::SetLook(Kind::Quest));
        // Live: the next frame reads Quest tokens, no restart.
        assert_eq!(a.look, Kind::Quest);
        let _ = super::super::view(&a);
        assert_eq!(theme::kind(), Kind::Quest);
        assert_eq!(color::TEXT.get(), color::TEXT.quest);
        // Kept: a fresh start reads it back.
        assert_eq!(crate::appearance::load(), Kind::Quest);
        let _ = a.update(Message::SetLook(Kind::Classic));
        let _ = super::super::view(&a);
        assert_eq!(color::TEXT.get(), color::TEXT.classic);
        assert_eq!(crate::appearance::load(), Kind::Classic);
        crate::appearance::set_path_for_tests(None);
        let _ = std::fs::remove_dir_all(dir);
    }
}
