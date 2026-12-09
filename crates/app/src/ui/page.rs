//! Page convention: how a page plugs into the shell.
//!
//! Each page is a module under `ui/` (ongoing, settings, ai_page) exposing two functions that [`parts`] dispatches to:
//!
//! ```ignore
//! /// The standard page header (big title, subtitle, actions). `None` lets a
//! /// full-bleed page (3-pane mail, week grid) draw its own chrome.
//! pub fn header(app: &App) -> Option<Header<'_>>;
//! /// Everything below the header. The shell provides the sidebar, top bar,
//! /// scrolling-free content area and page padding when a header is present.
//! pub fn view(app: &App) -> Element<'_, Message>;
//! ```
//!
//! Page state lives on [`App`] (fields grouped per page); page messages are
//! `Message` variants grouped per page in `ui/mod.rs`. Build bodies from
//! `ui/widgets.rs` and `theme`; animate through `crate::motion`.

use super::{App, Message, Page, ai_page, ongoing, settings};
use iced::Element;
use std::borrow::Cow;

pub struct Header<'a> {
    pub title: &'a str,
    pub subtitle: Cow<'a, str>,
    /// Right-aligned actions (buttons, filters).
    pub actions: Option<Element<'a, Message>>,
}

/// Quest: the open matter is a window of its own (title plate, parchment,
/// footer), so the shell does not put it on a framed parchment page too.
pub fn windowed(app: &App) -> bool {
    crate::theme::quest()
        && app.page == Page::Ongoing
        && app.evidence.is_none()
        && app.open_matter().is_some()
}

/// The current page's header and body.
pub fn parts(app: &App) -> (Option<Header<'_>>, Element<'_, Message>) {
    match app.page {
        // A source opened from a matter shows as evidence in place of the matter.
        Page::Ongoing if app.evidence.is_some() => (
            super::pages::evidence::header(app),
            super::pages::evidence::view(app),
        ),
        Page::Ongoing => (ongoing::header(app), ongoing::view(app)),
        // Never current (see `App::after_update`); the tray panel shows instead.
        Page::Activity => (ongoing::header(app), ongoing::view(app)),
        Page::Ai => (ai_page::header(app), ai_page::view(app)),
        Page::Settings => (settings::header(app), settings::view(app)),
    }
}
