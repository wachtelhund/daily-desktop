//! Command palette (⌘K, `/`): search everything cached, go anywhere, run an
//! action. Results come from `Derived::search`, computed once per keystroke in
//! `update`, never in `view`. Also the "?" shortcut overlay.

use super::derived::{Group, Target};
use super::keys::HELP;
use super::widgets::{keys, line, mono, muted};
use super::{App, Message};
use crate::theme::{self, color, layout, size, space};
use iced::widget::{Column, button, column, container, row, text, text_input};
use iced::{Alignment, Element, Length};

pub const INPUT_ID: &str = "palette-input";

fn verb(t: Target) -> &'static str {
    match t {
        Target::Page(_) => "Gå dit",
        Target::Refresh | Target::Help | Target::ReduceMotion => "Kör",
        Target::Mail(_) | Target::Event(_) | Target::Pr(_) | Target::Issue(_) => "Visa",
    }
}

pub fn view(app: &App) -> Element<'_, Message> {
    let input = row![
        mono("›").size(size::TITLE).color(color::MAGENTA),
        text_input("Sök eller gå till …", &app.query)
            .id(INPUT_ID)
            .on_input(Message::PaletteQuery)
            .on_submit(Message::PaletteSubmit)
            .size(size::TITLE)
            .padding([space::SM, 0.0])
            .style(theme::input_bare),
        keys("esc"),
    ]
    .spacing(space::MD)
    .align_y(Alignment::Center)
    .padding([space::SM, space::LG]);

    let mut list = Column::new().spacing(space::XXS).padding(space::SM);
    let mut last_group: Option<Group> = None;
    for (pos, &i) in app.results.iter().take(layout::PALETTE_ROWS).enumerate() {
        let e = &app.derived.palette[i as usize];
        if last_group != Some(e.group) {
            last_group = Some(e.group);
            list = list.push(
                container(
                    text(e.group.label())
                        .size(size::CAPTION)
                        .color(color::TEXT_MUTED),
                )
                .padding([space::XS, space::SM]),
            );
        }
        let selected = pos == app.palette_sel;
        let mut main = column![line(&e.title).size(size::BODY)].width(Length::Fill);
        if !e.sub.is_empty() {
            main = main.push(line(&e.sub).size(size::SMALL).color(color::TEXT_MUTED));
        }
        let hint: Element<'_, Message> = if !e.keys.is_empty() {
            keys(e.keys)
        } else if selected {
            text(verb(e.target))
                .size(size::CAPTION)
                .color(color::CYAN)
                .into()
        } else {
            iced::widget::space().into()
        };
        list = list.push(
            button(
                row![main, hint]
                    .spacing(space::MD)
                    .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([space::SM, space::MD])
            .style(theme::row_item(selected))
            .on_press(Message::PaletteRun(pos)),
        );
    }
    if app.results.is_empty() {
        list = list.push(
            container(muted("Inga träffar. Prova ett annat ord.")).padding([space::MD, space::MD]),
        );
    }

    let footer = row![
        keys("↑ ↓"),
        muted("flytta"),
        keys("↵"),
        muted("öppna"),
        keys("⌘ ↵"),
        muted("kopiera länk"),
    ]
    .spacing(space::SM)
    .align_y(Alignment::Center)
    .padding([space::SM, space::LG]);

    container(column![input, list, footer])
        .width(Length::Fixed(layout::PALETTE_W))
        .style(theme::sheet)
        .into()
}

pub fn help<'a>() -> Element<'a, Message> {
    let mut c = column![
        row![
            text("Kortkommandon")
                .size(size::TITLE)
                .font(theme::SANS_BOLD),
            iced::widget::space::horizontal(),
            keys("esc")
        ]
        .align_y(Alignment::Center)
    ]
    .spacing(space::LG);
    for (group, items) in HELP {
        let mut g =
            column![text(*group).size(size::CAPTION).color(color::TEXT_MUTED)].spacing(space::XS);
        for (k, label) in items.iter() {
            g = g.push(
                row![text(*label).size(size::BODY).width(Length::Fill), keys(k)]
                    .align_y(Alignment::Center),
            );
        }
        c = c.push(g);
    }
    container(c)
        .padding(space::XL)
        .width(Length::Fixed(layout::HELP_W))
        .style(theme::sheet)
        .into()
}
