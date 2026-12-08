//! Overview: greeting + date, stats row (big mono numbers), "Today in brief"
//! (AI), today's agenda timeline, priority mail with AI badges, and pull
//! requests (review requested / mine) with CI dots. Cards cascade in.

use super::anim;
use super::derived::DoRow;
use super::page::Header;
use super::widgets::{clamp, empty, faint, fit, label, mono, muted, panel, section, skeleton_rows};
use super::{App, Message, Page};
use crate::motion::{self, dur, ease};
use crate::theme::{self, color, layout, size, space};
use chrono::{DateTime, Datelike, Local, Timelike};
use daily_core::rank::DoKind;
use daily_core::{SourceKind, SourceState};
use iced::widget::{Column, Space, button, column, container, mouse_area, row, text};
use iced::{Alignment, Color, Element, Length};

const WEEKDAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

/// "Tuesday 8 December".
pub fn date_title(now: DateTime<Local>) -> String {
    format!(
        "{} {} {}",
        WEEKDAYS[now.weekday().num_days_from_monday() as usize],
        now.day(),
        super::derived::MONTHS_LONG[now.month0() as usize]
    )
}

pub fn greeting(now: DateTime<Local>) -> &'static str {
    match now.hour() {
        5..=11 => "Good morning",
        12..=17 => "Good afternoon",
        _ => "Good evening",
    }
}

pub fn header(app: &App) -> Option<Header<'_>> {
    Some(Header {
        title: greeting(app.now),
        subtitle: format!(
            "{}  ·  week {}",
            date_title(app.now),
            app.now.iso_week().week()
        )
        .into(),
        actions: None,
    })
}

/// Data for `kind` is truly missing: its first sync is still running.
/// Only then do lists show skeletons (never over cached data).
fn first_sync(app: &App, kind: SourceKind) -> bool {
    app.snap.sources.iter().any(|s| {
        s.kind == kind
            && s.state == SourceState::Syncing
            && s.last_sync.is_none()
            && s.item_count == 0
    })
}

// --- Stats --------------------------------------------------------------------

fn stat_card<'a>(
    app: &App,
    value: usize,
    what: &'a str,
    accent: Color,
    to: Page,
) -> Element<'a, Message> {
    let p = motion::Tween::new(app.cards_since, dur::COUNT, ease::out_cubic).at(app.clock.now);
    mouse_area(panel(super::widgets::stat(
        anim::count(value, p),
        what,
        accent,
    )))
    .on_press(Message::Navigate(to))
    .interaction(iced::mouse::Interaction::Pointer)
    .into()
}

fn stats(app: &App) -> Element<'_, Message> {
    let k = &app.derived.kpi;
    row![
        stat_card(app, k.unread, "Unread mail", color::MAGENTA, Page::Mail),
        stat_card(app, k.meetings, "Events today", color::CYAN, Page::Calendar),
        stat_card(
            app,
            k.to_answer,
            "Mail to answer",
            color::MAGENTA,
            Page::Mail
        ),
        stat_card(app, k.reviews, "PRs to review", color::CYAN, Page::Github),
    ]
    .spacing(space::LG)
    .into()
}

/// Narrow windows: one row of compact stats with short labels.
fn stats_compact(app: &App) -> Element<'_, Message> {
    let k = &app.derived.kpi;
    let p = motion::Tween::new(app.cards_since, dur::COUNT, ease::out_cubic).at(app.clock.now);
    let card =
        |value: usize, what: &'static str, accent: Color, to: Page| -> Element<'_, Message> {
            mouse_area(
                container(
                    container(
                        column![
                            mono(anim::count(value, p))
                                .size(size::HEADLINE)
                                .font(theme::MONO_BOLD)
                                .color(accent),
                            fit(what, size::CAPTION, theme::SANS, color::TEXT_MUTED),
                        ]
                        .spacing(space::XXS),
                    )
                    .padding(space::MD)
                    .width(Length::Fill)
                    .style(theme::panel_body),
                )
                .padding(layout::EDGE)
                .width(Length::Fill)
                .style(theme::panel_edge),
            )
            .on_press(Message::Navigate(to))
            .interaction(iced::mouse::Interaction::Pointer)
            .into()
        };
    row![
        card(k.unread, "Unread", color::MAGENTA, Page::Mail),
        card(k.meetings, "Events", color::CYAN, Page::Calendar),
        card(k.to_answer, "To answer", color::MAGENTA, Page::Mail),
        card(k.reviews, "To review", color::CYAN, Page::Github),
    ]
    .spacing(space::MD)
    .into()
}

// --- Today in brief -------------------------------------------------------------

fn brief(app: &App) -> Element<'_, Message> {
    let head = row![
        text("✦").size(size::SMALL).color(color::MAGENTA),
        label("TODAY IN BRIEF"),
        Space::new().width(Length::Fill),
        faint("by your local Claude"),
    ]
    .spacing(space::SM)
    .align_y(Alignment::Center);
    let body: Element<'_, Message> = match &app.snap.brief {
        Some(b) => clamp(&b.text, size::BODY, color::TEXT, 3),
        None if first_sync(app, SourceKind::Ai) => skeleton_rows(1),
        None => muted("Your brief is written once the AI source is connected.").into(),
    };
    container(column![head, body].spacing(space::MD))
        .padding([space::LG, space::XL])
        .width(Length::Fill)
        .style(theme::card_accent)
        .into()
}

// --- Do next -------------------------------------------------------------------------

fn kind_mark(k: DoKind) -> (&'static str, Color) {
    match k {
        DoKind::Mail => ("✉", color::MAGENTA),
        DoKind::Event => ("▦", color::CYAN),
        DoKind::Pr => ("⑂", color::VIOLET_LIGHT),
        DoKind::Issue => ("◎", color::VIOLET_LIGHT),
        DoKind::Arc => ("◆", color::MINT),
    }
}

fn do_row<'a>(app: &'a App, n: usize, r: &'a DoRow) -> Element<'a, Message> {
    let (glyph, c) = kind_mark(r.item.kind);
    let icon = container(text(glyph).size(size::SMALL).color(c))
        .center_x(Length::Fixed(layout::KIND_ICON))
        .center_y(Length::Fixed(layout::KIND_ICON))
        .style(theme::pill(c));
    let rank = mono(format!("{:02}", n + 1))
        .size(size::CAPTION)
        .font(theme::MONO_BOLD)
        .color(if n < 3 {
            color::MAGENTA
        } else {
            color::TEXT_FAINT
        })
        .wrapping(text::Wrapping::None);
    // A fix for this item is already with the agent: say so, do not send twice.
    let fixing = app
        .activity
        .fixing(&super::kind_item(r.item.kind, &r.item.id));
    let fix = button(
        row![
            text("✦").size(size::CAPTION),
            text(if fixing { "Working…" } else { "Fix" })
                .size(size::SMALL)
                .font(theme::SANS_SEMIBOLD)
        ]
        .spacing(space::XS)
        .align_y(Alignment::Center),
    )
    .padding([space::XS, space::MD])
    .style(theme::button_fix)
    .on_press_maybe(r.fix.filter(|_| !fixing).map(Message::FixFor));
    let act: Element<'a, Message> = match r.fix {
        Some(f) => super::fix::act_button(Message::ActFor(f)),
        None => Space::new().into(),
    };
    let body = row![
        rank,
        icon,
        column![
            fit(&r.item.title, size::BODY, theme::SANS_SEMIBOLD, color::TEXT),
            fit(&r.item.why, size::SMALL, theme::SANS, color::TEXT_MUTED),
        ]
        .spacing(space::XXS)
        .width(Length::Fill),
        container(
            mono(&r.when)
                .size(size::CAPTION)
                .color(color::TEXT_FAINT)
                .wrapping(text::Wrapping::None)
        )
        .align_right(Length::Fixed(layout::WHEN_W)),
        row![act, fix].spacing(space::XS),
    ]
    .spacing(space::MD)
    .align_y(Alignment::Center);
    button(body)
        .width(Length::Fill)
        .padding([space::SM, space::MD])
        .style(theme::row_item(false))
        .on_press(Message::DoOpen(n))
        .into()
}

fn do_next(app: &App) -> Element<'_, Message> {
    let d = &app.derived;
    let body: Element<'_, Message> = if d.do_next.is_empty() {
        if [SourceKind::Mail, SourceKind::Calendar, SourceKind::Github]
            .into_iter()
            .any(|k| first_sync(app, k))
        {
            skeleton_rows(5)
        } else {
            empty(
                "Nothing needs you right now. New mail, meetings, reviews and Arc deadlines land here, ranked.",
            )
        }
    } else {
        Column::with_children(d.do_next.iter().enumerate().map(|(n, r)| {
            anim::enter(
                do_row(app, n, r),
                app.card_progress(n.min(8) + 1),
                color::SURFACE,
            )
        }))
        .spacing(space::XXS)
        .into()
    };
    let count = faint(format!("{} items", d.do_next.len()));
    section("DO NEXT", Some(count.into()), body).into()
}

// --- Agent activity ---------------------------------------------------------------------

fn activity(app: &App) -> Element<'_, Message> {
    super::activity::view(&app.activity, &app.snap, app.now, &app.clock)
}

// --- Page ------------------------------------------------------------------------------

/// Below this content width the home stacks into one column.
const TWO_COLUMNS: f32 = 960.0;
/// Below this, the stats row becomes compact.
const FOUR_STATS: f32 = 760.0;

pub fn view<'a>(app: &'a App) -> Element<'a, Message> {
    iced::widget::responsive(move |area| {
        let stats_el = if area.width >= FOUR_STATS {
            stats(app)
        } else {
            stats_compact(app)
        };
        let enter = |i: usize, el: Element<'a, Message>| -> Element<'a, Message> {
            anim::enter(el, app.card_progress(i), color::BG)
        };
        let main: Element<'a, Message> = if area.width >= TWO_COLUMNS {
            row![
                container(do_next(app)).width(Length::FillPortion(8)),
                container(enter(3, activity(app))).width(Length::FillPortion(4)),
            ]
            .spacing(space::LG)
            .into()
        } else {
            // Stacked: running agent work goes first, or it would sit below a long list.
            let (first, second) = if app.activity.live() {
                (enter(2, activity(app)), do_next(app))
            } else {
                (do_next(app), enter(3, activity(app)))
            };
            column![first, second].spacing(space::LG).into()
        };
        // The agent's matters are the overview now: no local brief next to them.
        let mut c = column![enter(0, stats_el)].spacing(space::LG);
        if app.snap.matters.is_empty() {
            c = c.push(enter(1, brief(app)));
        }
        c.push(main).into()
    })
    .height(Length::Shrink)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn english_date_and_greeting() {
        let d = Local.with_ymd_and_hms(2026, 12, 8, 9, 0, 0).unwrap();
        assert_eq!(date_title(d), "Tuesday 8 December");
        assert_eq!(greeting(d), "Good morning");
        let d = Local.with_ymd_and_hms(2026, 12, 8, 20, 0, 0).unwrap();
        assert_eq!(greeting(d), "Good evening");
    }
}
