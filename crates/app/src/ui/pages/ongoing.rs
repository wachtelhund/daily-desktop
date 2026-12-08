//! "Ongoing" (home): the matters the user's agent is working on.
//!
//! Placeholder until dd-ui's matter cards land: the empty state, which is
//! also what shows before the agent pushes any matters. Nothing fabricated.

use super::empty_state;
use crate::theme::color;
use crate::ui::{App, Message};
use iced::Element;

pub fn view(_app: &App) -> Element<'_, Message> {
    empty_state(
        "◉",
        color::MAGENTA,
        "Nothing ongoing yet",
        "Your agent fills this with the matters it is working on: status, what is blocking, and the next steps for you.",
        Some("daily ingest matters --json -"),
    )
}
