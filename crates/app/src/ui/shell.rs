//! The app shell: sidebar (logo, navigation, sources, update pill), top bar
//! (search / palette trigger, sync indicator) and the content area that hosts
//! the current page (see `page.rs` for the page convention).

use super::page::{self, Header};
use super::widgets::{divider_h, divider_v, dot, faint, keys, label, mono, muted};
use super::{App, Message, Page, derived};
use crate::theme::{self, color, layout, size, space};
use crate::ui::widgets::text;
use daily_core::SourceState;
use iced::widget::{Column, Space, button, column, container, row, scrollable};
use iced::{Alignment, Element, Length};

/// The page's scroll area (the home list scrolls a focused card into view).
pub const SCROLL_ID: &str = "page-scroll";

pub fn view(app: &App) -> Element<'_, Message> {
    let (header, body) = page::parts(app);
    let content: Element<'_, Message> = match header {
        Some(h) => scrollable(
            container(
                column![page_header(h), body]
                    .spacing(space::XL)
                    .max_width(layout::CONTENT_MAX),
            )
            .padding([space::XXL, space::XL])
            .center_x(Length::Fill),
        )
        .id(SCROLL_ID)
        .style(theme::scrollbar)
        .height(Length::Fill)
        .into(),
        None => body,
    };
    let content = super::anim::slide(content, app.view_progress(), color::BG.get());
    let main: Element<'_, Message> = if theme::quest() {
        // Quest: the top bar is part of the stone frame (a sunken seam under
        // it), the page is textured parchment with a burnt rim. An open
        // matter is a window of its own: it sits on the stone instead.
        use super::quest_draw as qd;
        let page: Element<'_, Message> = if page::windowed(app) {
            content
        } else {
            qd::parchment(content)
        };
        qd::frame(
            column![topbar(app), qd::seam(), page]
                .width(Length::Fill)
                .height(Length::Fill),
        )
    } else {
        column![topbar(app), divider_h(), content]
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    };
    row![sidebar(app), divider_v(), main].into()
}

pub(super) fn page_header(h: Header<'_>) -> Element<'_, Message> {
    let mut r = row![
        column![
            text(h.title)
                .size(size::PAGE)
                .font(theme::HEADING)
                .color(theme::color::HEADING),
            muted(h.subtitle).size(size::BODY),
        ]
        .spacing(space::XS)
        .width(Length::Fill)
    ]
    .align_y(Alignment::End);
    if let Some(a) = h.actions {
        r = r.push(a);
    }
    if theme::quest() {
        // Quest: an ornamental rule under the page heading.
        return column![r, super::quest_draw::ornament()]
            .spacing(space::MD)
            .into();
    }
    r.into()
}

// --- Sidebar ------------------------------------------------------------------------

/// The version snaps show in the footer. Fixed, so a version bump never changes a
/// snap or the Classic pixel baseline (`classic_baseline.rs`); it is the version that
/// baseline was recorded with.
pub(crate) const SNAP_VERSION: &str = "0.8.3";

/// The footer under the sidebar: "Quest! v<version>". The running build's version,
/// except in test builds (snaps), which show [`SNAP_VERSION`].
pub(crate) fn footer_label() -> String {
    let version = if cfg!(test) {
        SNAP_VERSION
    } else {
        daily_updater::CURRENT_VERSION
    };
    format!("{} v{version}", daily_core::APP_NAME)
}

fn logo<'a>() -> Element<'a, Message> {
    row![
        // Quest: the mark is a red plate on stone, so the glyph is the
        // button gold (not the stone accent text).
        container(text("◆").size(size::SMALL).color(if theme::quest() {
            theme::quest::GOLD
        } else {
            color::TEXT_ON_ACCENT.get()
        }))
        .center_x(Length::Fixed(26.0))
        .center_y(Length::Fixed(26.0))
        .style(theme::logo_mark),
        text(daily_core::APP_NAME)
            .size(size::BODY)
            .font(theme::SANS_BOLD),
    ]
    .spacing(space::MD)
    .align_y(Alignment::Center)
    .into()
}

fn nav_item(app: &App, p: Page) -> Element<'_, Message> {
    let selected = if p == Page::Activity {
        app.tray_open()
    } else {
        app.page == p && !app.tray_open()
    };
    let bar: Element<'_, Message> = if selected {
        container(Space::new())
            .width(Length::Fixed(layout::ACCENT_BAR_W))
            .height(Length::Fixed(layout::ACCENT_BAR_H))
            .style(theme::accent_bar(color::ACCENT.get()))
            .into()
    } else {
        Space::new()
            .width(Length::Fixed(layout::ACCENT_BAR_W))
            .into()
    };
    let r = row![
        bar,
        text(p.label())
            .size(size::BODY)
            .font(if selected {
                theme::SANS_SEMIBOLD
            } else {
                theme::SANS
            })
            .width(Length::Fill),
    ]
    .spacing(space::MD)
    .align_y(Alignment::Center);
    // No counts in the sidebar: what needs you lives on Ongoing.
    button(r)
        .width(Length::Fill)
        .padding(iced::Padding {
            top: space::SM,
            bottom: space::SM,
            left: 0.0,
            right: space::MD,
        })
        .style(theme::nav_item(selected))
        .on_press(Message::Navigate(p))
        .into()
}

/// The update pill: one look per updater state (`ui/update_pill.rs`).
pub fn update_pill(app: &App) -> Option<Element<'_, Message>> {
    super::update_pill::view(&app.update)
}

fn sidebar(app: &App) -> Element<'_, Message> {
    // Quest: the sidebar is the stone frame (light text on stone).
    theme::on_stone(|| sidebar_body(app))
}

fn sidebar_body(app: &App) -> Element<'_, Message> {
    let mut nav = Column::new().spacing(space::XXS);
    for p in Page::NAV {
        nav = nav.push(nav_item(app, p));
    }
    let mut col = column![
        container(logo()).padding([space::XS, space::MD]),
        Space::new().height(Length::Fixed(space::XL)),
        container(label("WORKSPACE")).padding([0.0, space::MD]),
        Space::new().height(Length::Fixed(space::SM)),
        nav,
        Space::new().height(Length::Fill),
    ]
    .padding(iced::Padding {
        top: space::XL,
        bottom: space::LG,
        left: space::SM,
        right: space::SM,
    });
    if let Some(p) = update_pill(app) {
        col = col.push(Space::new().height(Length::Fixed(space::LG)));
        col = col.push(p);
    }
    if let Some(e) = &app.load_error {
        col = col.push(text(e).size(size::SMALL).color(color::URGENT));
    }
    col = col.push(Space::new().height(Length::Fixed(space::LG)));
    col = col.push(
        container(row![faint(footer_label()).width(Length::Fill),].align_y(Alignment::Center))
            .padding([0.0, space::MD]),
    );
    let col: Element<'_, Message> = if theme::quest() {
        super::quest_draw::stone(col)
    } else {
        col.into()
    };
    container(col)
        .width(Length::Fixed(layout::SIDEBAR))
        .height(Length::Fill)
        .style(theme::rail)
        .into()
}

// --- Top bar ------------------------------------------------------------------------

fn sync_indicator(app: &App) -> Element<'_, Message> {
    use super::sources::Status;
    let declared = super::sources::declared(app);
    // A sync run is Nod's own state, whichever sources it touches.
    let syncing = app
        .snap
        .sources
        .iter()
        .any(|s| s.state == SourceState::Syncing);
    let errors = declared
        .iter()
        .filter(|d| d.status == Status::Error)
        .count();
    let (c, msg): (iced::Color, String) = if syncing {
        (color::ACCENT.get(), "Syncing".to_owned())
    } else if errors > 0 {
        (
            color::URGENT.get(),
            format!("{errors} source error{}", plural(errors)),
        )
    } else if declared.is_empty() {
        (color::TEXT_FAINT.get(), "No sources yet".to_owned())
    } else if let Some(t) = declared.iter().filter_map(|d| d.synced_at).max() {
        (
            color::OK.get(),
            format!(
                "Synced {}",
                derived::ago(t.with_timezone(&chrono::Local), app.now)
            ),
        )
    } else {
        (color::TEXT_FAINT.get(), "Not synced yet".to_owned())
    };
    let mut r = row![dot(c), mono(msg).size(size::SMALL).color(color::TEXT_MUTED)]
        .spacing(space::SM)
        .align_y(Alignment::Center);
    if let Some(n) = app.notice {
        r = r.push(text(n).size(size::SMALL).color(color::ACCENT));
    }
    r.into()
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn topbar(app: &App) -> Element<'_, Message> {
    let search = button(
        row![
            text("⌕").size(size::BODY).color(color::TEXT_FAINT),
            text("Search matters or jump to…")
                .size(size::SMALL)
                .color(color::TEXT_FAINT)
                .width(Length::Fill),
            keys("⌘ K"),
        ]
        .spacing(space::SM)
        .align_y(Alignment::Center),
    )
    .width(Length::Fixed(layout::SEARCH_W))
    .padding([space::SM, space::MD])
    .style(theme::search_trigger)
    .on_press(Message::PaletteOpen);
    // Quest: the bar is stone (the search field an inset of parchment).
    if theme::quest() {
        theme::on_stone(|| topbar_bar(app, search))
    } else {
        topbar_bar(app, search)
    }
}

fn topbar_bar<'a>(app: &'a App, search: button::Button<'a, Message>) -> Element<'a, Message> {
    let help = button(mono("?").size(size::SMALL))
        .padding([space::XS, space::SM + space::XXS])
        .style(theme::button_ghost)
        .on_press(Message::HelpOpen);
    let mut bar = row![
        search,
        Space::new().width(Length::Fill),
        sync_indicator(app),
        super::sync_now::button_view(app),
    ];
    // A fixed slot in every state: the controls beside it never move.
    bar = bar.push(super::tray::pill(app));
    container(bar.push(help).spacing(space::LG).align_y(Alignment::Center))
        .height(Length::Fixed(layout::TOPBAR))
        .padding([0.0, space::XL])
        .center_y(Length::Fixed(layout::TOPBAR))
        .width(Length::Fill)
        .style(theme::topbar)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A version bump (Cargo.toml or DAILY_BUILD_VERSION) must not reach snaps.
    #[test]
    fn footer_shows_the_fixed_snap_version_in_tests() {
        assert_eq!(footer_label(), format!("Quest! v{SNAP_VERSION}"));
        // After a bump the build's version differs and must not show up in snaps.
        if daily_updater::CURRENT_VERSION != SNAP_VERSION {
            assert!(!footer_label().contains(daily_updater::CURRENT_VERSION));
        }
    }
}
