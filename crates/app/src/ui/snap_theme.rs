//! Theme snaps (v0.9.0): Settings > Appearance, and the buttons sheet: every
//! control in every state, drawn in each look (`scripts/snap.sh --quest`).

use super::snap::{demo_app, render_el};
use super::{App, Message, Page, demo};
use crate::theme::{self, Kind, color, size, space};
use crate::ui::widgets::text;
use iced::widget::{Space, button, column, container, row, text_input};
use iced::{Alignment, Element, Length, Theme};
use std::path::PathBuf;

pub fn screens() -> Vec<(&'static str, &'static str, App)> {
    let mut a = demo_app(demo::snapshot());
    a.page = Page::Settings;
    a.settings_tab = super::settings::Tab::Appearance;
    vec![(
        "settings-appearance",
        "Settings > Appearance: Classic and Quest side by side, drawn previews",
        a,
    )]
}

type ButtonStyle = fn(&Theme, button::Status) -> button::Style;

/// A control frozen in `status`: the button's style drawn on a container.
fn frozen<'a>(
    label: &'a str,
    style: impl Fn(&Theme, button::Status) -> button::Style + 'a,
    status: button::Status,
    pad: [f32; 2],
) -> Element<'a, Message> {
    container(text(label).size(size::SMALL).font(theme::SANS_SEMIBOLD))
        .padding(pad)
        .style(move |t: &Theme| {
            let b = style(t, status);
            container::Style {
                background: b.background,
                text_color: Some(b.text_color),
                border: b.border,
                ..Default::default()
            }
        })
        .into()
}

const STATES: [(button::Status, &str); 4] = [
    (button::Status::Active, "Normal"),
    (button::Status::Hovered, "Hover"),
    (button::Status::Pressed, "Pressed"),
    (button::Status::Disabled, "Disabled"),
];

fn line<'a>(name: &'a str, cells: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    let mut r = row![
        text(name)
            .size(size::SMALL)
            .color(color::TEXT_MUTED)
            .width(Length::Fixed(140.0))
    ]
    .spacing(space::XL)
    .align_y(Alignment::Center);
    for c in cells {
        r = r.push(container(c).width(Length::Fixed(150.0)));
    }
    r.into()
}

fn sheet<'a>() -> Element<'a, Message> {
    let pad = [space::SM, space::LG];
    let each = |label: &'a str, style: ButtonStyle| -> Vec<Element<'a, Message>> {
        STATES
            .iter()
            .map(|&(s, _)| frozen(label, style, s, pad))
            .collect()
    };
    let chips = |selected: bool| -> Vec<Element<'a, Message>> {
        STATES
            .iter()
            .map(|&(s, _)| {
                frozen(
                    if selected { "Selected tab" } else { "Tab" },
                    theme::chip(selected),
                    s,
                    [space::XS, space::MD],
                )
            })
            .collect()
    };
    let mut head = row![Space::new().width(Length::Fixed(140.0))].spacing(space::XL);
    for (_, n) in STATES {
        head = head.push(
            text(n)
                .size(size::SMALL)
                .font(theme::SANS_SEMIBOLD)
                .color(color::TEXT_FAINT)
                .width(Length::Fixed(150.0)),
        );
    }
    let check = |done: bool| -> Element<'a, Message> {
        row![
            container(if done {
                text("✓")
                    .size(size::SMALL)
                    .color(color::TEXT_ON_ACCENT)
                    .center()
            } else {
                text("")
            })
            .center(Length::Fixed(theme::layout::CHECK))
            .style(theme::checkbox(done)),
            text(if done { "Objective done" } else { "Objective" }).size(size::BODY),
        ]
        .spacing(space::SM)
        .align_y(Alignment::Center)
        .into()
    };
    let field = |v: &'a str| -> Element<'a, Message> {
        text_input("Placeholder", v)
            .font(crate::theme::SANS.get())
            .on_input(|_| Message::CloseModal)
            .padding(space::SM)
            .style(theme::field)
            .width(Length::Fixed(220.0))
            .into()
    };
    let body = column![
        text("Buttons and controls")
            .size(size::PAGE)
            .font(theme::HEADING)
            .color(color::HEADING),
        head,
        line("Primary", each("Do it for me", theme::button_primary)),
        line("Secondary", each("Mark resolved", theme::button_ghost)),
        line("Tab", chips(false)),
        line("Tab (selected)", chips(true)),
        line("Link", each("Details →", theme::button_link)),
        line(
            "Objectives",
            vec![
                check(false),
                check(true),
                Space::new().into(),
                Space::new().into()
            ]
        ),
        line(
            "Field",
            vec![
                field(""),
                field("Typed text"),
                Space::new().into(),
                Space::new().into()
            ]
        ),
        line(
            "Card",
            vec![
                container(text("A card on the page").size(size::BODY))
                    .padding(space::LG)
                    .style(theme::card)
                    .into(),
                Space::new().into(),
                Space::new().into(),
                Space::new().into(),
            ]
        ),
    ]
    .spacing(space::XL)
    .padding(space::XXL);
    container(body)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(theme::app_bg)
        .into()
}

#[test]
#[ignore = "renders PNGs; run through scripts/snap.sh"]
fn snap_theme() {
    let dir = PathBuf::from(std::env::var("SNAP_DIR").unwrap_or_else(|_| "snap".into()));
    std::fs::create_dir_all(&dir).expect("snap dir");
    for (k, name) in [
        (Kind::Classic, "buttons-sheet"),
        (Kind::Quest, "buttons-sheet-quest"),
    ] {
        theme::set_kind(k);
        let p = render_el(sheet(), &dir, name, (1100.0, 720.0));
        println!("snap: {}", p.display());
    }
    theme::set_kind(Kind::Classic);
}

#[test]
fn the_sheet_builds_in_both_looks() {
    for k in [Kind::Classic, Kind::Quest] {
        theme::set_kind(k);
        let _ = sheet();
    }
    theme::set_kind(Kind::Classic);
}
