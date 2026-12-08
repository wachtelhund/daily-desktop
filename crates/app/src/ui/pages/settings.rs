//! Settings: for now, source sync health (moved off the sidebar). dd-ui
//! owns the full Settings page; this keeps the nav entry useful meanwhile.

use crate::theme::space;
use crate::ui::page::Header;
use crate::ui::widgets::muted;
use crate::ui::{App, Message};
use iced::Element;
use iced::widget::{column, container};

pub fn header(_app: &App) -> Option<Header<'_>> {
    Some(Header {
        title: "Settings",
        subtitle: "Sources and how Daily reaches your agent".into(),
        actions: None,
    })
}

pub fn view(app: &App) -> Element<'_, Message> {
    container(
        column![
            crate::ui::shell::sources(app),
            muted(
                "Daily reads these sources as evidence for your agent's matters. \
                 Raw lists stay out of the way: open them from a matter's sources, \
                 or with \u{201c}Open raw sources (debug)\u{201d} in the palette."
            ),
        ]
        .spacing(space::XL)
        .max_width(560.0),
    )
    .into()
}
