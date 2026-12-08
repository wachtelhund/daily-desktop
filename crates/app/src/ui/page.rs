//! Page convention: how a page plugs into the shell.
//!
//! Each page is a module under `ui/` (overview, mail, calendar, github,
//! ai_page) exposing two functions that [`parts`] dispatches to:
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

use super::{App, Message, Page, ai_page, arc, calendar, github, mail, ongoing, overview};
use iced::Element;
use std::borrow::Cow;

pub struct Header<'a> {
    pub title: &'a str,
    pub subtitle: Cow<'a, str>,
    /// Right-aligned actions (buttons, filters).
    pub actions: Option<Element<'a, Message>>,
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
        Page::Settings => (
            super::pages::settings::header(app),
            super::pages::settings::view(app),
        ),
        // Never current (see `App::after_update`); the tray panel shows instead.
        Page::Activity => (ongoing::header(app), ongoing::view(app)),
        Page::Overview => (overview::header(app), overview::view(app)),
        Page::Mail => (None, mail::view(app)),
        Page::Calendar => (None, calendar::view(app)),
        Page::Github => (github::header(app), github::view(app)),
        Page::Arc => (None, arc::view(app)),
        Page::Ai => (ai_page::header(app), ai_page::view(app)),
    }
}
