//! "Activity": every request Daily sent to the user's agent and where it
//! stands. dd-ui3's activity tray owns the list; this page hosts it.

use super::empty_state;
use crate::theme::color;
use crate::ui::{App, Message};
use iced::Element;

pub fn view(_app: &App) -> Element<'_, Message> {
    empty_state(
        "≋",
        color::CYAN,
        "No requests yet",
        "Everything you ask your agent to do shows up here with its status, even after you close the panel.",
        None,
    )
}
