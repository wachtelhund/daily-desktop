//! Calendar: a week grid (Mon–Sun) with an all-day row, half-hour lines and a
//! glowing "now" line, beside a side column with a mini month, the selected
//! event and the day agenda.
//!
//! Events are laid out in `derived::week_layout` (lanes for overlaps), so the
//! view only stacks spacers and blocks; nothing here sorts or formats per
//! event beyond borrowing pre-built strings.

use super::{dec, dot, empty_state, fit, fit_owned, hline, label};
use crate::jobs;
use crate::theme::{self, color, layout, size, size_extra, space};
use crate::ui::derived::{MONTHS_LONG, Placed, Week, monday_of};
use crate::ui::widgets::{ghost, mono, muted, pill};
use crate::ui::{App, Message, Sel};
use chrono::{Datelike, Duration, Local, NaiveDate, Timelike};
use daily_core::{Attendance, CalendarEvent};
use iced::widget::{Column, Row, button, column, container, row, scrollable, stack, text};
use iced::{Alignment, Element, Length, Padding};

const PX_PER_MIN: f32 = layout::HOUR / 60.0;
/// Shortest block drawn (px), so a 5-minute event is still clickable.
const MIN_BLOCK: f32 = 22.0;
/// Space above the first hour line so its label can centre on the line.
const GRID_TOP: f32 = 8.0;

const WEEKDAYS_LONG: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

const HOURS: [&str; 24] = [
    "00:00", "01:00", "02:00", "03:00", "04:00", "05:00", "06:00", "07:00", "08:00", "09:00",
    "10:00", "11:00", "12:00", "13:00", "14:00", "15:00", "16:00", "17:00", "18:00", "19:00",
    "20:00", "21:00", "22:00", "23:00",
];

/// Week events in reading order (day by day, all-day first, then by start)
/// for `j` / `k`.
pub fn order(week: &Week, events: &[CalendarEvent]) -> Vec<Sel> {
    let mut v = Vec::new();
    for d in &week.days {
        v.extend(d.all_day.iter().map(|&i| Sel::Event(i)));
        let mut timed: Vec<&Placed> = d.lanes.iter().flatten().collect();
        timed.sort_by_key(|p| (p.start_min, events[p.idx as usize].start));
        v.extend(timed.into_iter().map(|p| Sel::Event(p.idx)));
    }
    v.dedup();
    v
}

fn attendance_label(a: &Attendance) -> &'static str {
    match a {
        Attendance::Accepted => "Accepted",
        Attendance::Tentative => "Maybe",
        Attendance::Declined => "Declined",
        Attendance::NeedsAction => "Not answered",
        Attendance::Organizer => "Organizer",
    }
}

fn quiet(a: &Attendance) -> bool {
    matches!(a, Attendance::Tentative | Attendance::Declined)
}

/// Events and booked minutes in the shown week.
fn week_stats(w: &Week) -> (usize, u32) {
    let mut n = 0;
    let mut mins = 0;
    for d in &w.days {
        n += d.all_day.len();
        for p in d.lanes.iter().flatten() {
            n += 1;
            mins += p.end_min - p.start_min;
        }
    }
    (n, mins)
}

fn day_index(app: &App, d: NaiveDate) -> Option<usize> {
    let i = (d - app.week_start).num_days();
    (0..7).contains(&i).then_some(i as usize)
}

// ---------------------------------------------------------------------------
// Week grid
// ---------------------------------------------------------------------------

fn block<'a>(app: &'a App, p: &Placed, height: f32) -> Element<'a, Message> {
    let i = p.idx as usize;
    let e = &app.snap.events[i];
    let r = &app.derived.events[i];
    let selected = app.sel_event.as_deref() == Some(e.id.as_str());
    let past = e.end.with_timezone(&Local) < app.now;

    let mut title = row![].spacing(space::XS).align_y(Alignment::Center);
    if e.attendance == Attendance::NeedsAction {
        title = title.push(dot(color::MAGENTA, 6.0));
    }
    title = title.push(fit(
        &e.title,
        size::CAPTION,
        theme::SANS_SEMIBOLD,
        if past || quiet(&e.attendance) {
            color::TEXT_MUTED
        } else {
            color::TEXT
        },
    ));
    let mut c = column![title].spacing(1.0);
    if height >= 38.0 {
        c = c.push(
            mono(&r.span)
                .size(size_extra::LABEL)
                .color(color::TEXT_MUTED)
                .wrapping(text::Wrapping::None),
        );
    }
    if height >= 70.0
        && let Some(loc) = &e.location
    {
        c = c.push(fit(loc, size_extra::LABEL, theme::SANS, color::TEXT_MUTED));
    }
    let accent = if past {
        theme::alpha_of(r.accent, 0.6)
    } else {
        r.accent
    };
    button(
        row![
            container(iced::widget::space())
                .width(Length::Fixed(layout::ACCENT_BAR))
                .height(Length::Fill)
                .style(theme::bar(accent)),
            c.clip(true).padding([
                if height >= 30.0 {
                    space::XXS + 1.0
                } else {
                    0.0
                },
                0.0
            ]),
        ]
        .spacing(space::XS + 2.0),
    )
    .width(Length::Fill)
    .height(Length::Fixed(height))
    .padding([if height >= 30.0 { space::XXS } else { 1.0 }, space::XS])
    .style(theme::event_card(
        accent,
        selected,
        past || quiet(&e.attendance),
    ))
    .on_press(Message::Select(Sel::Event(p.idx)))
    .into()
}

fn lane<'a>(app: &'a App, placed: &[Placed], first_min: u32) -> Element<'a, Message> {
    let mut col = Column::with_capacity(placed.len() * 2);
    let mut cursor = first_min as f32 * PX_PER_MIN;
    for p in placed {
        let top = p.start_min.max(first_min) as f32 * PX_PER_MIN;
        if top > cursor {
            col = col.push(iced::widget::space().height(Length::Fixed(top - cursor)));
            cursor = top;
        }
        // 1 px gap between back-to-back events.
        let h = ((p.end_min.saturating_sub(p.start_min.max(first_min))) as f32 * PX_PER_MIN - 1.0)
            .max(MIN_BLOCK);
        col = col.push(block(app, p, h));
        cursor += h;
    }
    col.width(Length::Fill).into()
}

/// A run of transitively overlapping events, packed into lanes. Clusters
/// never overlap in time, so a day column stacks them vertically and only
/// events that really collide share the width.
struct Cluster {
    start: u32,
    end: u32,
    lanes: Vec<Vec<Placed>>,
}

fn clusters(lanes: &[Vec<Placed>]) -> Vec<Cluster> {
    // Minutes a MIN_BLOCK-tall block occupies.
    let min_len = (MIN_BLOCK / PX_PER_MIN).ceil() as u32;
    let mut all: Vec<Placed> = lanes.iter().flatten().copied().collect();
    all.sort_by_key(|p| (p.start_min, std::cmp::Reverse(p.end_min)));
    let mut out: Vec<Cluster> = Vec::new();
    for p in all {
        let end = p.end_min.max(p.start_min + min_len);
        match out.last_mut() {
            Some(c) if p.start_min < c.end => {
                c.end = c.end.max(end);
                match c.lanes.iter_mut().find(|l| {
                    l.last()
                        .is_some_and(|q| q.end_min.max(q.start_min + min_len) <= p.start_min)
                }) {
                    Some(l) => l.push(p),
                    None => c.lanes.push(vec![p]),
                }
            }
            _ => out.push(Cluster {
                start: p.start_min,
                end,
                lanes: vec![vec![p]],
            }),
        }
    }
    out
}

fn grid_lines<'a>(hours: u32) -> Element<'a, Message> {
    let half = layout::HOUR / 2.0;
    let mut g = Column::with_capacity(hours as usize * 4 + 1);
    for _ in 0..hours {
        g = g
            .push(
                container(iced::widget::space())
                    .width(Length::Fill)
                    .height(Length::Fixed(1.0))
                    .style(theme::grid_line),
            )
            .push(iced::widget::space().height(Length::Fixed(half - 1.0)))
            .push(
                container(iced::widget::space())
                    .width(Length::Fill)
                    .height(Length::Fixed(1.0))
                    .style(theme::grid_line_half),
            )
            .push(iced::widget::space().height(Length::Fixed(half - 1.0)));
    }
    g.into()
}

fn now_min(app: &App) -> u32 {
    app.now.hour() * 60 + app.now.minute()
}

fn day_column<'a>(app: &'a App, di: usize) -> Element<'a, Message> {
    let w = &app.derived.week;
    let day = &w.days[di];
    let hours = w.last_hour - w.first_hour;
    let first_min = w.first_hour * 60;
    let is_today = day.date == app.derived.today;

    let lines = grid_lines(hours);
    let lines: Element<'a, Message> = if is_today {
        container(lines).style(theme::today_column).into()
    } else {
        lines
    };

    let cs = clusters(&day.lanes);
    let mut blocks = Column::with_capacity(cs.len() * 2);
    let mut cursor = first_min;
    for c in &cs {
        let start = c.start.max(first_min);
        if start > cursor {
            blocks = blocks.push(
                iced::widget::space().height(Length::Fixed((start - cursor) as f32 * PX_PER_MIN)),
            );
        }
        let mut r = Row::with_capacity(c.lanes.len()).spacing(space::XXS);
        for l in &c.lanes {
            r = r.push(lane(app, l, start));
        }
        blocks = blocks.push(r.height(Length::Fixed((c.end - start) as f32 * PX_PER_MIN)));
        cursor = c.end;
    }
    let mut layers = stack![lines, container(blocks).padding([0.0, space::XS])]
        .width(Length::Fill)
        .height(Length::Fixed(hours as f32 * layout::HOUR));
    if is_today {
        let n = now_min(app);
        if (first_min..w.last_hour * 60).contains(&n) {
            let y = (n - first_min) as f32 * PX_PER_MIN;
            layers = layers.push(column![
                iced::widget::space().height(Length::Fixed((y - 4.0).max(0.0))),
                row![
                    dot(color::CYAN, 8.0),
                    container(iced::widget::space())
                        .width(Length::Fill)
                        .height(Length::Fixed(layout::NOW_LINE))
                        .style(theme::now_line)
                ]
                .align_y(Alignment::Center)
            ]);
        }
    }
    container(layers).width(Length::FillPortion(1)).into()
}

fn vline<'a>() -> Element<'a, Message> {
    container(iced::widget::space())
        .width(Length::Fixed(1.0))
        .height(Length::Fill)
        .style(theme::grid_line_half)
        .into()
}

fn gutter(app: &App) -> Element<'_, Message> {
    let w = &app.derived.week;
    let mut labels = Column::new().width(Length::Fixed(layout::HOUR_LABEL));
    for h in w.first_hour..w.last_hour {
        labels = labels.push(
            container(
                mono(HOURS[h as usize])
                    .size(size_extra::LABEL)
                    .color(color::TEXT_MUTED),
            )
            .height(Length::Fixed(layout::HOUR)),
        );
    }
    let mut layers = stack![labels];
    let today_shown = w.days.iter().any(|d| d.date == app.derived.today);
    let n = now_min(app);
    if today_shown && (w.first_hour * 60..w.last_hour * 60).contains(&n) {
        let y = (n - w.first_hour * 60) as f32 * PX_PER_MIN;
        layers = layers.push(column![
            iced::widget::space().height(Length::Fixed(y)),
            container(
                mono(app.now.format("%H:%M").to_string())
                    .size(size_extra::LABEL)
                    .font(theme::MONO_BOLD)
            )
            .padding([1.0, space::XS])
            .style(theme::now_tag),
        ]);
    }
    layers.into()
}

/// Day columns shown: the whole week, or only the agenda day when narrow.
fn shown_days(app: &App, narrow: bool) -> Vec<usize> {
    if narrow {
        vec![day_index(app, app.cal_day).unwrap_or(0)]
    } else {
        (0..app.derived.week.days.len()).collect()
    }
}

fn grid<'a>(app: &'a App, days: &[usize]) -> Element<'a, Message> {
    let mut r = row![gutter(app)];
    for &di in days {
        r = r.push(vline());
        r = r.push(day_column(app, di));
    }
    scrollable(
        r.padding(
            Padding::ZERO
                .top(GRID_TOP)
                .right(space::SM)
                .bottom(space::MD),
        ),
    )
    .height(Length::Fill)
    .into()
}

fn day_headers<'a>(app: &'a App, days: &[usize]) -> Element<'a, Message> {
    let w = &app.derived.week;
    let mut r = row![iced::widget::space().width(Length::Fixed(layout::HOUR_LABEL + 1.0))]
        .padding(Padding::ZERO.right(space::SM));
    for d in days.iter().map(|&i| &w.days[i]) {
        let today = d.date == app.derived.today;
        let agenda = d.date == Some(app.cal_day);
        let num = mono(&d.num)
            .size(size_extra::DAY_NUM)
            .font(theme::MONO_BOLD)
            .color(if today { color::CYAN } else { color::TEXT });
        let num: Element<'_, Message> = if today {
            container(num)
                .padding([0.0, space::SM])
                .style(theme::today_badge)
                .into()
        } else {
            num.into()
        };
        let head = column![
            text(d.dow)
                .size(size_extra::LABEL)
                .font(theme::SANS_SEMIBOLD)
                .color(if today || agenda {
                    color::CYAN
                } else {
                    color::TEXT_MUTED
                }),
            num,
        ]
        .spacing(space::XS)
        .width(Length::Fill)
        .align_x(Alignment::Center);
        r = r.push(iced::widget::space().width(Length::Fixed(1.0)));
        let cell = button(head)
            .width(Length::FillPortion(1))
            .padding([space::SM, space::XS])
            .style(theme::row_item(false));
        r = r.push(match d.date {
            Some(date) => cell.on_press(Message::CalDay(date)),
            None => cell,
        });
    }
    if !w.any_all_day || !days.iter().any(|&i| !w.days[i].all_day.is_empty()) {
        return r.into();
    }
    let mut all = row![
        container(label("ALL DAY"))
            .width(Length::Fixed(layout::HOUR_LABEL + 1.0))
            .padding(Padding::ZERO.top(space::XS))
    ]
    .padding(Padding::ZERO.right(space::SM));
    for d in days.iter().map(|&i| &w.days[i]) {
        let mut c = Column::new()
            .spacing(space::XXS)
            .width(Length::FillPortion(1))
            .padding([0.0, space::XS]);
        for &i in &d.all_day {
            let e = &app.snap.events[i as usize];
            let accent = app.derived.events[i as usize].accent;
            let selected = app.sel_event.as_deref() == Some(e.id.as_str());
            c = c.push(
                button(fit(
                    &e.title,
                    size::CAPTION,
                    theme::SANS_SEMIBOLD,
                    color::TEXT,
                ))
                .width(Length::Fill)
                .padding([space::XXS + 1.0, space::SM])
                .style(theme::event_card(accent, selected, false))
                .on_press(Message::Select(Sel::Event(i))),
            );
        }
        all = all.push(iced::widget::space().width(Length::Fixed(1.0)));
        all = all.push(c);
    }
    column![r, all].spacing(space::SM).into()
}

fn week_card(app: &App, narrow: bool) -> Element<'_, Message> {
    let days = shown_days(app, narrow);
    let body: Element<'_, Message> = if app.snap.events.is_empty() {
        stack![
            grid(app, &days),
            container(empty_state(
                "◷",
                color::VIOLET_LIGHT,
                "No events yet",
                "Your agent pushes your calendar into Daily with daily ingest. Events appear here as soon as they land.",
                Some("daily ingest calendar --json <file>"),
            ))
            .width(Length::Fill)
            .height(Length::Fill)
            .style(theme::backdrop),
        ]
        .into()
    } else {
        grid(app, &days)
    };
    container(
        column![
            container(day_headers(app, &days)).padding([space::SM, 0.0]),
            hline(),
            body
        ]
        .spacing(0),
    )
    .padding(Padding::ZERO.top(space::XS))
    .width(Length::Fill)
    .height(Length::Fill)
    .style(theme::card)
    .into()
}

// ---------------------------------------------------------------------------
// Side column: mini month, selected event, day agenda
// ---------------------------------------------------------------------------

fn first_of_month(d: NaiveDate) -> NaiveDate {
    d.with_day(1).unwrap_or(d)
}

fn shift_month(d: NaiveDate, by: i32) -> NaiveDate {
    let m0 = d.year() * 12 + d.month0() as i32 + by;
    NaiveDate::from_ymd_opt(m0.div_euclid(12), m0.rem_euclid(12) as u32 + 1, 1).unwrap_or(d)
}

fn mini_month(app: &App) -> Element<'_, Message> {
    let first = first_of_month(app.cal_day);
    let start = monday_of(first);
    let today = app.derived.today;
    let head = row![
        text(format!(
            "{} {}",
            MONTHS_LONG[first.month0() as usize],
            first.year()
        ))
        .size(size::BODY)
        .font(theme::SANS_SEMIBOLD),
        iced::widget::space::horizontal(),
        ghost("‹", Some(Message::CalDay(shift_month(first, -1)))),
        ghost("›", Some(Message::CalDay(shift_month(first, 1)))),
    ]
    .spacing(space::XS)
    .align_y(Alignment::Center);

    let mut dows = Row::new();
    for d in ["M", "T", "W", "T", "F", "S", "S"] {
        dows = dows.push(
            container(label(d))
                .center_x(Length::Fixed(layout::MINI_CELL))
                .height(Length::Fixed(18.0)),
        );
    }
    let mut weeks = Column::new().spacing(space::XXS);
    let shown_week = app.week_start;
    for wk in 0..6 {
        let mut r = Row::new();
        for dd in 0..7 {
            let d = start + Duration::days(wk * 7 + dd);
            let in_month = d.month() == first.month();
            let has = app.derived.event_days.contains(&d);
            let in_week = d >= shown_week && d < shown_week + Duration::days(7);
            let mark: Element<'_, Message> = if has {
                container(iced::widget::space())
                    .width(Length::Fixed(4.0))
                    .height(Length::Fixed(4.0))
                    .style(theme::dot(if in_month {
                        color::MAGENTA
                    } else {
                        theme::alpha_of(color::MAGENTA, 0.4)
                    }))
                    .into()
            } else {
                iced::widget::space().height(Length::Fixed(4.0)).into()
            };
            let num = mono(d.day().to_string())
                .size(size::CAPTION)
                .font(if in_week && in_month {
                    theme::MONO_BOLD
                } else {
                    theme::MONO
                });
            r = r.push(
                button(
                    column![num, mark]
                        .spacing(1.0)
                        .align_x(Alignment::Center)
                        .width(Length::Fill),
                )
                .width(Length::Fixed(layout::MINI_CELL))
                .height(Length::Fixed(layout::MINI_CELL))
                .padding([space::XS + 1.0, 0.0])
                .style(theme::mini_day(
                    Some(d) == today,
                    d == app.cal_day,
                    in_month,
                ))
                .on_press(Message::CalDay(d)),
            );
        }
        weeks = weeks.push(r);
    }
    container(column![head, column![dows, weeks].spacing(space::XS)].spacing(space::MD))
        .padding(space::LG)
        .width(Length::Fill)
        .style(theme::card)
        .into()
}

fn detail(app: &App) -> Option<Element<'_, Message>> {
    let id = app.sel_event.as_deref()?;
    let i = app.snap.events.iter().position(|e| e.id == id)?;
    let e = &app.snap.events[i];
    let r = &app.derived.events[i];
    let mut c = column![
        row![
            dot(r.accent, 8.0),
            fit(
                &e.calendar,
                size_extra::LABEL,
                theme::SANS_SEMIBOLD,
                color::TEXT_MUTED
            ),
            pill(
                attendance_label(&e.attendance),
                theme::attendance_color(&e.attendance)
            ),
        ]
        .spacing(space::SM)
        .align_y(Alignment::Center),
        text(dec(&e.title).into_owned())
            .size(size::TITLE)
            .font(theme::SANS_BOLD)
            .line_height(1.3),
        row![
            mono(&r.day).size(size::SMALL).color(color::TEXT_MUTED),
            mono(&r.span).size(size::SMALL).color(color::CYAN),
            mono(&r.length).size(size::SMALL).color(color::TEXT_MUTED),
        ]
        .spacing(space::MD),
    ]
    .spacing(space::SM);
    if let Some(loc) = &e.location {
        c = c.push(
            row![
                text("⌖").size(size::SMALL).color(color::TEXT_MUTED),
                text(dec(loc).into_owned()).size(size::SMALL)
            ]
            .spacing(space::SM),
        );
    }
    if e.end.with_timezone(&Local) < app.now {
        c = c.push(muted("This already happened."));
    }
    let mut actions = row![
        crate::ui::fix::act_button(Message::ActFor(crate::ui::FixSubject::Item(Sel::Event(
            i as u32
        )))),
        crate::ui::fix::button(Message::FixFor(crate::ui::FixSubject::Item(Sel::Event(
            i as u32
        )))),
    ]
    .spacing(space::SM)
    .align_y(Alignment::Center);
    if e.video_url.as_deref().is_some_and(jobs::is_openable) {
        actions = actions.push(ghost("Join meeting", Some(Message::OpenVideo(i as u32))));
    }
    c = c.push(iced::widget::space().height(space::XS));
    c = c.push(actions);
    Some(
        container(c)
            .padding(space::LG)
            .width(Length::Fill)
            .style(theme::insight_card)
            .into(),
    )
}

fn agenda(app: &App) -> Element<'_, Message> {
    let d = app.cal_day;
    let is_today = Some(d) == app.derived.today;
    let mut head = row![
        column![
            label(if is_today { "TODAY" } else { "AGENDA" }),
            text(format!(
                "{} {} {}",
                WEEKDAYS_LONG[d.weekday().num_days_from_monday() as usize],
                d.day(),
                MONTHS_LONG[d.month0() as usize]
            ))
            .size(size::BODY)
            .font(theme::SANS_SEMIBOLD),
        ]
        .spacing(space::XXS),
        iced::widget::space::horizontal(),
    ]
    .align_y(Alignment::Center);

    let mut items: Vec<u32> = Vec::new();
    if let Some(di) = day_index(app, d) {
        let day = &app.derived.week.days[di];
        items.extend(&day.all_day);
        let mut timed: Vec<&Placed> = day.lanes.iter().flatten().collect();
        timed.sort_by_key(|p| p.start_min);
        items.extend(timed.into_iter().map(|p| p.idx));
    }
    if !items.is_empty() {
        head = head.push(
            mono(items.len().to_string())
                .size(size::SMALL)
                .font(theme::MONO_BOLD)
                .color(color::CYAN),
        );
    }

    let mut list = Column::new().spacing(space::XXS);
    if items.is_empty() {
        list = list.push(muted("Nothing scheduled. A clear day for deep work."));
    }
    for i in items {
        let e = &app.snap.events[i as usize];
        let r = &app.derived.events[i as usize];
        let selected = app.sel_event.as_deref() == Some(e.id.as_str());
        let past = e.end.with_timezone(&Local) < app.now;
        let ongoing = !past && e.start.with_timezone(&Local) <= app.now && !e.all_day;
        let mut sub = e.calendar.clone();
        if let Some(loc) = &e.location {
            sub.push_str(" · ");
            sub.push_str(loc);
        }
        list = list.push(
            button(
                row![
                    container(iced::widget::space())
                        .width(Length::Fixed(layout::ACCENT_BAR))
                        .height(Length::Fixed(34.0))
                        .style(theme::bar(if past {
                            theme::alpha_of(r.accent, 0.4)
                        } else {
                            r.accent
                        })),
                    column![
                        mono(&r.start)
                            .size(size::CAPTION)
                            .font(theme::MONO_BOLD)
                            .color(if ongoing { color::CYAN } else { color::TEXT }),
                        mono(&r.length)
                            .size(size_extra::LABEL)
                            .color(color::TEXT_MUTED),
                    ]
                    .spacing(1.0)
                    .width(Length::Fixed(layout::LEAD - space::SM)),
                    column![
                        fit(
                            &e.title,
                            size::SMALL,
                            theme::SANS_SEMIBOLD,
                            if past { color::TEXT_MUTED } else { color::TEXT }
                        ),
                        fit_owned(sub, size::CAPTION, theme::SANS, color::TEXT_MUTED),
                    ]
                    .spacing(1.0)
                    .width(Length::Fill)
                    .clip(true),
                ]
                .spacing(space::MD)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([space::XS + 2.0, space::SM])
            .style(theme::row_item(selected))
            .on_press(Message::Select(Sel::Event(i))),
        );
    }
    container(column![head, list].spacing(space::MD))
        .padding(space::LG)
        .width(Length::Fill)
        .style(theme::card)
        .into()
}

fn side(app: &App) -> Element<'_, Message> {
    let mut c = Column::new().spacing(space::LG).push(mini_month(app));
    if let Some(d) = detail(app) {
        c = c.push(d);
    }
    c = c.push(agenda(app));
    scrollable(c)
        .direction(scrollable::Direction::Vertical(
            scrollable::Scrollbar::new()
                .width(3.0)
                .scroller_width(3.0)
                .spacing(space::SM),
        ))
        .width(Length::Fixed(layout::CAL_SIDE + space::SM + 3.0))
        .height(Length::Fill)
        .into()
}

// ---------------------------------------------------------------------------
// Page
// ---------------------------------------------------------------------------

fn header(app: &App, narrow: bool) -> Element<'_, Message> {
    let w = &app.derived.week;
    let (n, mins) = week_stats(w);
    let month = app.week_start + Duration::days(3);
    let stat = |v: String, what: &'static str| {
        row![
            mono(v)
                .size(size::BODY)
                .font(theme::MONO_BOLD)
                .color(color::CYAN),
            muted(what)
        ]
        .spacing(space::XS)
        .align_y(Alignment::Center)
    };
    let hours = format!("{}h{:02}", mins / 60, mins % 60);
    let mut r = row![
        column![
            text(format!(
                "{} {}",
                MONTHS_LONG[month.month0() as usize],
                month.year()
            ))
            .size(if narrow {
                size::HEADLINE
            } else {
                size::DISPLAY - 4.0
            })
            .font(theme::SANS_BOLD)
            .wrapping(text::Wrapping::None),
            mono(&w.title)
                .size(size::SMALL)
                .color(color::TEXT_MUTED)
                .wrapping(text::Wrapping::None),
        ]
        .spacing(space::XS),
        iced::widget::space::horizontal(),
    ]
    .spacing(space::LG)
    .align_y(Alignment::Center);
    if !narrow {
        r = r.push(stat(n.to_string(), "events"));
        r = r.push(stat(hours, "booked"));
        r = r.push(iced::widget::space().width(space::MD));
    }
    r.push(
        row![
            ghost("←", Some(Message::WeekShift(-1))),
            ghost("Today", Some(Message::WeekToday)),
            ghost("→", Some(Message::WeekShift(1))),
        ]
        .spacing(space::XS),
    )
    .into()
}

pub fn view(app: &App) -> Element<'_, Message> {
    iced::widget::responsive(move |avail| {
        // Below this width seven day columns get too thin: show the agenda day.
        let narrow = avail.width < layout::CAL_WEEK_MIN + layout::CAL_SIDE + space::XL * 3.0;
        container(
            column![
                header(app, narrow),
                row![week_card(app, narrow), side(app)]
                    .spacing(space::LG)
                    .height(Length::Fill)
            ]
            .spacing(space::LG),
        )
        .padding([space::XL, space::XL])
        .height(Length::Fill)
        .into()
    })
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::derived::week_layout;
    use daily_core::fixtures;

    #[test]
    fn order_walks_days_in_time_order() {
        let evs = fixtures::events();
        let start = fixtures::now().with_timezone(&Local).date_naive();
        let w = week_layout(&evs, monday_of(start));
        let o = order(&w, &evs);
        let idx: Vec<u32> = o
            .iter()
            .map(|s| match s {
                Sel::Event(i) => *i,
                _ => unreachable!(),
            })
            .collect();
        let mut sorted = idx.clone();
        sorted.sort_by_key(|&i| evs[i as usize].start);
        assert_eq!(idx, sorted);
        assert!(!idx.is_empty());
    }

    #[test]
    fn only_colliding_events_share_width() {
        let p = |idx, s, e| Placed {
            idx,
            start_min: s,
            end_min: e,
        };
        // a 9-10, b 9:30-10:30 overlap; c 11-12 alone.
        let lanes = vec![vec![p(0, 540, 600), p(2, 660, 720)], vec![p(1, 570, 630)]];
        let cs = clusters(&lanes);
        assert_eq!(cs.len(), 2);
        assert_eq!((cs[0].start, cs[0].end, cs[0].lanes.len()), (540, 630, 2));
        assert_eq!((cs[1].start, cs[1].lanes.len()), (660, 1));
    }

    #[test]
    fn month_shift_wraps_years() {
        let d = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
        assert_eq!(
            shift_month(d, 1),
            NaiveDate::from_ymd_opt(2027, 1, 1).unwrap()
        );
        assert_eq!(
            shift_month(d, -12),
            NaiveDate::from_ymd_opt(2025, 12, 1).unwrap()
        );
    }

    #[test]
    fn week_stats_counts_timed_minutes() {
        let evs = fixtures::events();
        let start = fixtures::now().with_timezone(&Local).date_naive();
        let w = week_layout(&evs, monday_of(start));
        let (n, mins) = week_stats(&w);
        assert_eq!(n, evs.len());
        assert_eq!(mins, 15 + 60 + 120 + 30);
    }
}
