//! The app shell: sidebar (logo, navigation, sources, update pill), top bar
//! (search / palette trigger, sync indicator) and the content area that hosts
//! the current page (see `page.rs` for the page convention).

use super::page::{self, Header};
use super::widgets::{divider_h, divider_v, dot, faint, keys, label, mono, muted};
use super::{App, Message, Page, arc, derived};
use crate::theme::{self, color, layout, size, space};
use daily_core::{SourceKind, SourceState};
use iced::widget::{Column, Space, button, column, container, row, scrollable, text};
use iced::{Alignment, Element, Length};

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
        .style(theme::scrollbar)
        .height(Length::Fill)
        .into(),
        None => body,
    };
    let content = super::anim::slide(content, app.view_progress(), color::BG);
    row![
        sidebar(app),
        divider_v(),
        column![topbar(app), divider_h(), content]
            .width(Length::Fill)
            .height(Length::Fill),
    ]
    .into()
}

pub(super) fn page_header(h: Header<'_>) -> Element<'_, Message> {
    let mut r = row![
        column![
            text(h.title).size(size::PAGE).font(theme::SANS_BOLD),
            muted(h.subtitle).size(size::SUBTITLE),
        ]
        .spacing(space::XS)
        .width(Length::Fill)
    ]
    .align_y(Alignment::End);
    if let Some(a) = h.actions {
        r = r.push(a);
    }
    r.into()
}

// --- Sidebar ------------------------------------------------------------------------

fn logo<'a>() -> Element<'a, Message> {
    row![
        container(text("◆").size(size::SMALL).color(color::TEXT_ON_ACCENT))
            .center_x(Length::Fixed(26.0))
            .center_y(Length::Fixed(26.0))
            .style(theme::logo_mark),
        text("daily").size(size::TITLE).font(theme::SANS_BOLD),
    ]
    .spacing(space::MD)
    .align_y(Alignment::Center)
    .into()
}

fn nav_count(app: &App, p: Page) -> usize {
    let k = &app.derived.kpi;
    match p {
        Page::Ongoing => app
            .snap
            .matters
            .iter()
            .filter(|m| m.state != daily_core::matters::MatterState::Done)
            .count(),
        Page::Activity | Page::Overview => 0,
        Page::Mail => k.unread,
        Page::Calendar => k.meetings,
        Page::Github => k.reviews,
        Page::Arc => arc::active_count(app),
        Page::Ai => app.snap.insights.len(),
    }
}

fn nav_item(app: &App, p: Page, minor: bool) -> Element<'_, Message> {
    let selected = if p == Page::Activity {
        app.tray_open()
    } else {
        app.page == p && !app.tray_open()
    };
    let fsize = if minor { size::SMALL } else { size::BODY };
    let bar: Element<'_, Message> = if selected {
        container(Space::new())
            .width(Length::Fixed(layout::ACCENT_BAR_W))
            .height(Length::Fixed(layout::ACCENT_BAR_H))
            .style(theme::accent_bar(color::MAGENTA))
            .into()
    } else {
        Space::new()
            .width(Length::Fixed(layout::ACCENT_BAR_W))
            .into()
    };
    let icon_color = if selected {
        color::MAGENTA
    } else {
        color::TEXT_FAINT
    };
    let label_color = match (selected, minor) {
        (true, _) => color::TEXT,
        (false, true) => color::TEXT_MUTED,
        (false, false) => color::TEXT,
    };
    let mut r = row![
        bar,
        text(p.icon())
            .size(fsize)
            .color(icon_color)
            .width(Length::Fixed(18.0)),
        text(p.label())
            .size(fsize)
            .color(label_color)
            .font(if selected {
                theme::SANS_SEMIBOLD
            } else {
                theme::SANS
            })
            .width(Length::Fill),
    ]
    .spacing(space::MD)
    .align_y(Alignment::Center);
    let n = nav_count(app, p);
    if n > 0 {
        r = r.push(mono(n.to_string()).size(size::CAPTION).color(if selected {
            color::CYAN
        } else {
            color::TEXT_FAINT
        }));
    }
    let pad = if minor { space::XS } else { space::SM };
    button(r)
        .width(Length::Fill)
        .padding(iced::Padding {
            top: pad,
            bottom: pad,
            left: 0.0,
            right: space::MD,
        })
        .style(theme::nav_item(selected))
        .on_press(Message::Navigate(p))
        .into()
}

fn source_mark(s: &SourceState) -> (iced::Color, bool) {
    match s {
        SourceState::Ok => (color::CYAN, true),
        SourceState::Syncing => (color::CYAN, true),
        SourceState::Off => (color::TEXT_FAINT, false),
        SourceState::PermissionNeeded { .. } | SourceState::SetupNeeded { .. } => {
            (color::MAGENTA, true)
        }
        SourceState::Error { .. } => (color::ORANGE, true),
    }
}

fn source_label(k: SourceKind) -> &'static str {
    match k {
        SourceKind::Mail => "Mail",
        SourceKind::Calendar => "Calendar",
        SourceKind::Github => "GitHub",
        SourceKind::Ai => "AI",
        SourceKind::Arc => "Arc",
    }
}

fn source_state_text(app: &App, s: &daily_core::SourceStatus) -> String {
    match &s.state {
        SourceState::Ok => s.last_sync.map_or_else(
            || "ok".to_owned(),
            |t| derived::ago(t.with_timezone(&chrono::Local), app.now),
        ),
        SourceState::Syncing => "syncing".to_owned(),
        SourceState::Off => "off".to_owned(),
        SourceState::PermissionNeeded { .. } => "needs access".to_owned(),
        SourceState::SetupNeeded { .. } => "needs setup".to_owned(),
        SourceState::Error { .. } => "error".to_owned(),
    }
}

fn sources(app: &App) -> Element<'_, Message> {
    let mut col = Column::new().spacing(space::SM).push(label("SYNC"));
    for s in &app.snap.sources {
        let (c, lit) = source_mark(&s.state);
        col = col.push(
            row![
                dot(c, lit),
                text(source_label(s.kind))
                    .size(size::SMALL)
                    .color(color::TEXT_MUTED)
                    .width(Length::Fill),
                mono(source_state_text(app, s)).size(size::CAPTION).color(
                    if s.state.needs_action() {
                        c
                    } else {
                        color::TEXT_FAINT
                    }
                ),
            ]
            .spacing(space::SM)
            .align_y(Alignment::Center),
        );
    }
    col.into()
}

/// The update pill: one look per updater state (`ui/update_pill.rs`).
pub fn update_pill(app: &App) -> Option<Element<'_, Message>> {
    super::update_pill::view(&app.update)
}

fn sidebar(app: &App) -> Element<'_, Message> {
    let mut nav = Column::new().spacing(space::XXS);
    for p in Page::PRIMARY {
        nav = nav.push(nav_item(app, p, false));
    }
    // "Sources": the raw views behind the matters, collapsed by default.
    let open = app.nav_sources_open;
    nav = nav.push(Space::new().height(Length::Fixed(space::MD)));
    nav = nav.push(
        button(
            row![
                label("SOURCES"),
                Space::new().width(Length::Fill),
                text(if open { "▾" } else { "▸" })
                    .size(size::CAPTION)
                    .color(color::TEXT_FAINT),
            ]
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([space::XS, space::MD])
        .style(theme::button_link)
        .on_press(Message::ToggleNavSources),
    );
    if open {
        for p in Page::SOURCES {
            nav = nav.push(nav_item(app, p, true));
        }
    }
    let mut col = column![
        container(logo()).padding([space::XS, space::MD]),
        Space::new().height(Length::Fixed(space::XL)),
        nav,
        Space::new().height(Length::Fill),
        container(sources(app)).padding([0.0, space::MD]),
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
        col = col.push(text(e).size(size::CAPTION).color(color::ORANGE));
    }
    col = col.push(Space::new().height(Length::Fixed(space::LG)));
    col = col.push(
        container(
            row![
                faint("daily").width(Length::Fill),
                mono(format!("v{}", daily_updater::CURRENT_VERSION))
                    .size(size::CAPTION)
                    .color(color::TEXT_FAINT),
            ]
            .align_y(Alignment::Center),
        )
        .padding([0.0, space::MD]),
    );
    container(col)
        .width(Length::Fixed(layout::SIDEBAR))
        .height(Length::Fill)
        .style(theme::rail)
        .into()
}

// --- Top bar ------------------------------------------------------------------------

fn sync_indicator(app: &App) -> Element<'_, Message> {
    let sources = &app.snap.sources;
    let syncing = sources.iter().any(|s| s.state == SourceState::Syncing);
    let attention = sources.iter().filter(|s| s.state.needs_action()).count();
    let errors = sources
        .iter()
        .filter(|s| matches!(s.state, SourceState::Error { .. }))
        .count();
    let (c, msg): (iced::Color, String) = if syncing {
        (color::CYAN, "Syncing".to_owned())
    } else if errors > 0 {
        (
            color::ORANGE,
            format!("{errors} source error{}", plural(errors)),
        )
    } else if attention > 0 {
        (
            color::MAGENTA,
            format!(
                "{attention} source{} need{} you",
                plural(attention),
                if attention == 1 { "s" } else { "" }
            ),
        )
    } else if let Some(t) = sources.iter().filter_map(|s| s.last_sync).max() {
        (
            color::CYAN,
            format!(
                "Synced {}",
                derived::ago(t.with_timezone(&chrono::Local), app.now)
            ),
        )
    } else {
        (color::TEXT_FAINT, "Not synced yet".to_owned())
    };
    let mut r = row![
        dot(c, true),
        mono(msg).size(size::CAPTION).color(color::TEXT_MUTED)
    ]
    .spacing(space::SM)
    .align_y(Alignment::Center);
    if let Some(n) = app.notice {
        r = r.push(text(n).size(size::CAPTION).color(color::CYAN));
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
            text("Search matters, mail, PRs or jump to…")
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
    let help = button(mono("?").size(size::SMALL))
        .padding([space::XS, space::SM + space::XXS])
        .style(theme::button_ghost)
        .on_press(Message::HelpOpen);
    let mut bar = row![
        search,
        Space::new().width(Length::Fill),
        sync_indicator(app)
    ];
    if let Some(p) = super::tray::pill(app) {
        bar = bar.push(p);
    }
    container(bar.push(help).spacing(space::LG).align_y(Alignment::Center))
        .height(Length::Fixed(layout::TOPBAR))
        .padding([0.0, space::XL])
        .center_y(Length::Fixed(layout::TOPBAR))
        .width(Length::Fill)
        .style(theme::topbar)
        .into()
}
