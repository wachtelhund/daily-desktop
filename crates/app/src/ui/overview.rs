//! Overview: greeting + date, stats row (big mono numbers), "Today in brief"
//! (AI), today's agenda timeline, priority mail with AI badges, and pull
//! requests (review requested / mine) with CI dots. Cards cascade in.

use super::anim;
use super::derived::{MailFilter, priority_label};
use super::page::Header;
use super::widgets::{
    ci_dot, clamp, dot, empty, faint, fit, label, link, mono, muted, panel, pill, section,
    skeleton_rows,
};
use super::{App, Message, Page, Sel};
use crate::motion::{self, dur, ease};
use crate::theme::{self, color, layout, size, space};
use chrono::{DateTime, Datelike, Local, Timelike};
use daily_core::{SourceKind, SourceState};
use iced::widget::{Column, Space, button, column, container, mouse_area, row, text};
use iced::{Alignment, Color, Element, Length};

/// Rows per list card.
const ROWS: usize = 5;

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
    let mut c = column![head].spacing(space::LG);
    match &app.snap.brief {
        Some(b) => {
            c = c.push(clamp(&b.text, size::SUBTITLE, color::TEXT, 5));
            let mut list = Column::new().spacing(space::XS);
            for (i, p) in b.priorities.iter().enumerate() {
                let mut body =
                    column![fit(&p.title, size::BODY, theme::SANS_SEMIBOLD, color::TEXT)]
                        .width(Length::Fill);
                if let Some(why) = &p.why {
                    body = body.push(fit(why, size::SMALL, theme::SANS, color::TEXT_MUTED));
                }
                list = list.push(
                    button(
                        row![
                            mono(format!("{:02}", i + 1))
                                .size(size::SMALL)
                                .font(theme::MONO_BOLD)
                                .color(color::MAGENTA),
                            body
                        ]
                        .spacing(space::LG),
                    )
                    .width(Length::Fill)
                    .padding([space::SM, space::MD])
                    .style(theme::row_item(false))
                    .on_press_maybe(p.item.as_ref().map(|_| Message::BriefOpen(i))),
                );
            }
            c = c.push(list);
        }
        None => {
            if first_sync(app, SourceKind::Ai) {
                c = c.push(skeleton_rows(2));
            } else {
                c = c.push(muted(
                    "Your brief is written once the AI source is connected.",
                ));
            }
        }
    }
    container(c)
        .padding(space::XL)
        .width(Length::Fill)
        .style(theme::card_accent)
        .into()
}

// --- Agenda -----------------------------------------------------------------------

fn agenda(app: &App) -> Element<'_, Message> {
    let d = &app.derived;
    let body: Element<'_, Message> =
        if d.today_events.is_empty() {
            if first_sync(app, SourceKind::Calendar) {
                skeleton_rows(3)
            } else {
                empty("Nothing on your calendar today.")
            }
        } else {
            // The first event that has not ended is "next" (lit dot).
            let next = d
                .today_events
                .iter()
                .position(|&i| app.snap.events[i as usize].end.with_timezone(&Local) > app.now);
            Column::with_children(d.today_events.iter().take(ROWS + 1).enumerate().map(
                |(n, &i)| {
                    let e = &app.snap.events[i as usize];
                    let r = &d.events[i as usize];
                    let past = e.end.with_timezone(&Local) <= app.now;
                    let is_next = Some(n) == next;
                    let marker: Element<'_, Message> = if is_next {
                        dot(color::CYAN, true)
                    } else {
                        dot(if past { color::BORDER_HOVER } else { r.accent }, false)
                    };
                    let mut title = row![fit(
                        &e.title,
                        size::BODY,
                        theme::SANS_SEMIBOLD,
                        if past { color::TEXT_MUTED } else { color::TEXT }
                    )]
                    .align_y(Alignment::Center)
                    .spacing(space::SM);
                    if matches!(e.attendance, daily_core::Attendance::NeedsAction) {
                        title = title.push(pill("RSVP", color::MAGENTA));
                    }
                    button(
                        row![
                            mono(&r.start)
                                .size(size::SMALL)
                                .color(if is_next {
                                    color::CYAN
                                } else if past {
                                    color::TEXT_FAINT
                                } else {
                                    color::TEXT_MUTED
                                })
                                .width(Length::Fixed(layout::LEAD - space::LG)),
                            container(marker).center_y(Length::Fixed(size::BODY * 1.4)),
                            column![
                                title,
                                row![
                                    fit(&e.calendar, size::CAPTION, theme::SANS, color::TEXT_FAINT),
                                    mono(&r.length)
                                        .size(size::CAPTION)
                                        .color(color::TEXT_FAINT)
                                        .wrapping(text::Wrapping::None),
                                ]
                                .spacing(space::SM)
                            ]
                            .spacing(space::XXS)
                            .width(Length::Fill),
                        ]
                        .spacing(space::MD),
                    )
                    .width(Length::Fill)
                    .padding([space::SM, space::SM])
                    .style(theme::row_item(false))
                    .on_press(Message::Show(Sel::Event(i)))
                    .into()
                },
            ))
            .spacing(space::XXS)
            .into()
        };
    section(
        "AGENDA",
        Some(link("Calendar  →", Message::Navigate(Page::Calendar))),
        body,
    )
    .into()
}

// --- Priority mail -------------------------------------------------------------------

fn priority_mail(app: &App) -> Element<'_, Message> {
    let list = app.derived.mail_list(MailFilter::Important);
    let body: Element<'_, Message> = if list.is_empty() {
        if first_sync(app, SourceKind::Mail) {
            skeleton_rows(3)
        } else {
            empty("Inbox zero. Nothing needs a reply.")
        }
    } else {
        Column::with_children(list.iter().take(ROWS).map(|&i| {
            let m = &app.snap.mail[i as usize];
            let r = &app.derived.mail[i as usize];
            let mut top = row![fit(
                &m.from_name,
                size::BODY,
                theme::SANS_SEMIBOLD,
                color::TEXT
            )]
            .spacing(space::SM)
            .align_y(Alignment::Center);
            if let Some(p) = r.priority {
                top = top.push(pill(priority_label(p), theme::priority_color(p)));
            }
            top = top.push(
                mono(&r.time)
                    .size(size::CAPTION)
                    .color(color::TEXT_FAINT)
                    .wrapping(text::Wrapping::None),
            );
            let lead: Element<'_, Message> = if m.unread {
                dot(color::CYAN, true)
            } else {
                Space::new().width(Length::Fixed(layout::DOT)).into()
            };
            button(
                row![
                    container(lead).center_y(Length::Fixed(size::BODY * 1.4)),
                    column![
                        top,
                        fit(&m.subject, size::SMALL, theme::SANS, color::TEXT_MUTED)
                    ]
                    .spacing(space::XXS)
                    .width(Length::Fill)
                ]
                .spacing(space::MD),
            )
            .width(Length::Fill)
            .padding([space::SM, space::MD])
            .style(theme::row_item(false))
            .on_press(Message::Show(Sel::Mail(i)))
            .into()
        }))
        .spacing(space::XXS)
        .into()
    };
    section(
        "PRIORITY MAIL",
        Some(link("Mail  →", Message::Navigate(Page::Mail))),
        body,
    )
    .into()
}

// --- Pull requests -----------------------------------------------------------------------

fn pr_rows<'a>(app: &'a App, idx: &'a [u32]) -> Element<'a, Message> {
    let d = &app.derived;
    Column::with_children(idx.iter().take(3).map(|&i| {
        let p = &app.snap.pull_requests[i as usize];
        button(
            row![
                container(ci_dot(&p.ci)).center_y(Length::Fixed(size::BODY * 1.4)),
                column![
                    fit(&p.title, size::BODY, theme::SANS_SEMIBOLD, color::TEXT),
                    row![
                        mono(&d.prs[i as usize].number)
                            .size(size::CAPTION)
                            .color(color::CYAN)
                            .wrapping(text::Wrapping::None),
                        fit(&p.repo, size::CAPTION, theme::SANS, color::TEXT_FAINT),
                        faint(&d.prs[i as usize].updated).wrapping(text::Wrapping::None),
                    ]
                    .spacing(space::XS)
                ]
                .spacing(space::XXS)
                .width(Length::Fill),
            ]
            .spacing(space::MD),
        )
        .width(Length::Fill)
        .padding([space::SM, space::MD])
        .style(theme::row_item(false))
        .on_press(Message::Show(Sel::Pr(i)))
        .into()
    }))
    .spacing(space::XXS)
    .into()
}

fn pull_requests(app: &App) -> Element<'_, Message> {
    let d = &app.derived;
    let body: Element<'_, Message> = if d.prs_review.is_empty() && d.prs_authored.is_empty() {
        if first_sync(app, SourceKind::Github) {
            skeleton_rows(3)
        } else {
            empty("No open pull requests.")
        }
    } else {
        let mut c = Column::new().spacing(space::MD);
        if !d.prs_review.is_empty() {
            c = c.push(faint(format!("Needs your review · {}", d.prs_review.len())));
            c = c.push(pr_rows(app, &d.prs_review));
        }
        if !d.prs_authored.is_empty() {
            c = c.push(faint(format!(
                "Your pull requests · {}",
                d.prs_authored.len()
            )));
            c = c.push(pr_rows(app, &d.prs_authored));
        }
        c.into()
    };
    section(
        "PULL REQUESTS",
        Some(link("GitHub  →", Message::Navigate(Page::Github))),
        body,
    )
    .into()
}

// --- Page ------------------------------------------------------------------------------

/// Below this content width the dashboard stacks into one column.
const TWO_COLUMNS: f32 = 960.0;
/// Below this, the stats row becomes 2 x 2.
const FOUR_STATS: f32 = 760.0;

pub fn view<'a>(app: &'a App) -> Element<'a, Message> {
    iced::widget::responsive(move |area| {
        let enter = |i: usize, el: Element<'a, Message>| -> Element<'a, Message> {
            anim::enter(el, app.card_progress(i), color::BG)
        };
        let stats_el = if area.width >= FOUR_STATS {
            stats(app)
        } else {
            stats_compact(app)
        };
        if area.width >= TWO_COLUMNS {
            column![
                enter(0, stats_el),
                row![
                    container(enter(1, brief(app))).width(Length::FillPortion(7)),
                    container(enter(2, agenda(app))).width(Length::FillPortion(5)),
                ]
                .spacing(space::LG),
                row![
                    container(enter(3, priority_mail(app))).width(Length::FillPortion(1)),
                    container(enter(4, pull_requests(app))).width(Length::FillPortion(1)),
                ]
                .spacing(space::LG),
            ]
            .spacing(space::LG)
            .into()
        } else {
            column![
                enter(0, stats_el),
                enter(1, brief(app)),
                enter(2, agenda(app)),
                enter(3, priority_mail(app)),
                enter(4, pull_requests(app)),
            ]
            .spacing(space::LG)
            .into()
        }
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
