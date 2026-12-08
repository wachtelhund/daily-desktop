//! Kalender: a week grid (Mon–Sun). Events are laid out in
//! `derived::week_layout` (lanes for overlaps), so the view only stacks spacers
//! and blocks. Today's column has a faint wash and a cyan "now" line.

use crate::ui::derived::{Placed, Week};
use crate::ui::widgets::{ai_button, ghost, line, mono, muted, page_title, pill};
use crate::ui::{App, Message, Sel};
use crate::jobs;
use crate::theme::{self, color, layout, size, space};
use chrono::{Local, Timelike};
use daily_core::{Attendance, CalendarEvent};
use iced::widget::{Column, button, column, container, row, scrollable, stack, text};
use iced::{Alignment, Element, Length};

const PX_PER_MIN: f32 = layout::HOUR / 60.0;
/// Shortest block drawn (px), so a 5-minute event is still clickable.
const MIN_BLOCK: f32 = 20.0;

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
        Attendance::Accepted => "Accepterat",
        Attendance::Tentative => "Preliminärt",
        Attendance::Declined => "Tackat nej",
        Attendance::NeedsAction => "Inte besvarat",
        Attendance::Organizer => "Du är organisatör",
    }
}

fn block<'a>(app: &'a App, p: &Placed, height: f32) -> Element<'a, Message> {
    let e = &app.snap.events[p.idx as usize];
    let selected = app.sel_event.as_deref() == Some(e.id.as_str());
    let mut c = column![
        line(&e.title)
            .size(size::CAPTION)
            .font(theme::SANS_SEMIBOLD)
    ];
    if height >= 36.0 {
        c = c.push(
            mono(&app.derived.events[p.idx as usize].span)
                .size(size::CAPTION)
                .color(color::TEXT_MUTED)
                .wrapping(text::Wrapping::None),
        );
    }
    button(c.clip(true))
        .width(Length::Fill)
        .height(Length::Fixed(height))
        .padding([space::XXS, space::XS])
        .style(theme::event_block(
            theme::attendance_color(&e.attendance),
            selected,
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
        let h = ((p.end_min.saturating_sub(p.start_min.max(first_min))) as f32 * PX_PER_MIN)
            .max(MIN_BLOCK);
        col = col.push(block(app, p, h));
        cursor += h;
    }
    col.width(Length::Fill).into()
}

fn day_column<'a>(app: &'a App, di: usize) -> Element<'a, Message> {
    let w = &app.derived.week;
    let day = &w.days[di];
    let hours = w.last_hour - w.first_hour;
    let first_min = w.first_hour * 60;

    let mut grid = Column::with_capacity(hours as usize * 2);
    for _ in 0..hours {
        grid = grid.push(
            container(iced::widget::space().height(Length::Fixed(1.0)))
                .width(Length::Fill)
                .style(theme::grid_line),
        );
        grid = grid.push(iced::widget::space().height(Length::Fixed(layout::HOUR - 1.0)));
    }
    let is_today = day.date == app.derived.today;
    let grid: Element<'a, Message> = if is_today {
        container(grid).style(theme::today_column).into()
    } else {
        grid.into()
    };

    let mut lanes = row![].spacing(space::XXS);
    for l in &day.lanes {
        lanes = lanes.push(lane(app, l, first_min));
    }
    let mut layers = stack![grid, container(lanes).padding([0.0, space::XXS])]
        .width(Length::Fill)
        .height(Length::Fixed(hours as f32 * layout::HOUR));
    if is_today {
        let now_min = app.now.hour() * 60 + app.now.minute();
        if (first_min..w.last_hour * 60).contains(&now_min) {
            layers = layers.push(column![
                iced::widget::space()
                    .height(Length::Fixed((now_min - first_min) as f32 * PX_PER_MIN)),
                container(iced::widget::space().height(Length::Fixed(2.0)))
                    .width(Length::Fill)
                    .style(theme::now_line)
            ]);
        }
    }
    container(layers).width(Length::FillPortion(1)).into()
}

fn grid(app: &App) -> Element<'_, Message> {
    let w = &app.derived.week;
    let mut labels = Column::new().width(Length::Fixed(layout::HOUR_LABEL));
    for h in w.first_hour..w.last_hour {
        labels = labels.push(
            container(
                mono(HOURS[h as usize])
                    .size(size::CAPTION)
                    .color(color::TEXT_MUTED),
            )
            .height(Length::Fixed(layout::HOUR)),
        );
    }
    let mut r = row![labels].spacing(space::XS);
    for di in 0..w.days.len() {
        r = r.push(day_column(app, di));
    }
    scrollable(r.padding(iced::Padding::ZERO.right(space::MD)))
        .height(Length::Fill)
        .into()
}

const HOURS: [&str; 24] = [
    "00", "01", "02", "03", "04", "05", "06", "07", "08", "09", "10", "11", "12", "13", "14", "15",
    "16", "17", "18", "19", "20", "21", "22", "23",
];

fn day_headers(app: &App) -> Element<'_, Message> {
    let w = &app.derived.week;
    let mut r = row![iced::widget::space().width(Length::Fixed(layout::HOUR_LABEL))]
        .spacing(space::XS)
        .padding(iced::Padding::ZERO.right(space::MD));
    for d in &w.days {
        let today = d.date == app.derived.today;
        r = r.push(
            container(
                mono(&d.label)
                    .size(size::SMALL)
                    .font(if today { theme::MONO_BOLD } else { theme::MONO })
                    .color(if today {
                        color::CYAN
                    } else {
                        color::TEXT_MUTED
                    }),
            )
            .width(Length::FillPortion(1))
            .padding([space::XS, space::XS]),
        );
    }
    if w.any_all_day {
        let mut all = row![container(muted("heldag")).width(Length::Fixed(layout::HOUR_LABEL))]
            .spacing(space::XS)
            .padding(iced::Padding::ZERO.right(space::MD));
        for d in &w.days {
            let mut c = Column::new()
                .spacing(space::XXS)
                .width(Length::FillPortion(1));
            for &i in &d.all_day {
                let e = &app.snap.events[i as usize];
                let selected = app.sel_event.as_deref() == Some(e.id.as_str());
                c = c.push(
                    button(line(&e.title).size(size::CAPTION))
                        .width(Length::Fill)
                        .padding([space::XXS, space::XS])
                        .style(theme::event_block(color::VIOLET, selected))
                        .on_press(Message::Select(Sel::Event(i))),
                );
            }
            all = all.push(c);
        }
        return column![r, all].spacing(space::XS).into();
    }
    r.into()
}

fn detail(app: &App) -> Option<Element<'_, Message>> {
    let id = app.sel_event.as_deref()?;
    let i = app.snap.events.iter().position(|e| e.id == id)?;
    let e = &app.snap.events[i];
    let r = &app.derived.events[i];
    let mut c = column![
        text(&e.title).size(size::TITLE).font(theme::SANS_BOLD),
        row![
            mono(&r.day).size(size::SMALL).color(color::TEXT_MUTED),
            mono(&r.span).size(size::SMALL).color(color::CYAN),
        ]
        .spacing(space::SM),
        row![
            muted(&e.calendar),
            pill(
                attendance_label(&e.attendance),
                theme::attendance_color(&e.attendance)
            )
        ]
        .spacing(space::SM)
        .align_y(Alignment::Center),
    ]
    .spacing(space::SM);
    if let Some(loc) = &e.location {
        c = c.push(text(loc).size(size::SMALL));
    }
    if e.end.with_timezone(&Local) < app.now {
        c = c.push(muted("Har redan varit."));
    }
    let mut actions = row![ai_button(Message::AiFor(Sel::Event(i as u32)))].spacing(space::SM);
    if e.video_url.as_deref().is_some_and(jobs::is_openable) {
        actions = actions.push(ghost("Öppna möteslänk", Some(Message::OpenVideo(i as u32))));
    }
    c = c.push(actions);
    Some(
        container(c)
            .padding(space::LG)
            .width(Length::Fixed(layout::DETAIL_W))
            .style(theme::card)
            .into(),
    )
}

pub fn view(app: &App) -> Element<'_, Message> {
    let w = &app.derived.week;
    let nav = row![
        ghost("←", Some(Message::WeekShift(-1))),
        ghost("I dag", Some(Message::WeekToday)),
        ghost("→", Some(Message::WeekShift(1))),
    ]
    .spacing(space::XS);
    let head = row![
        page_title("Kalender", &w.title),
        iced::widget::space::horizontal(),
        nav
    ]
    .align_y(Alignment::Center);
    let empty_week = w
        .days
        .iter()
        .all(|d| d.lanes.is_empty() && d.all_day.is_empty());
    let mut body = column![head, day_headers(app)].spacing(space::MD);
    if empty_week {
        body = body.push(muted(
            "Inga möten den här veckan i cachen. Kalendern synkar i bakgrunden.",
        ));
    }
    body = body.push(grid(app));
    let mut r = row![body.width(Length::Fill)].spacing(space::LG);
    if let Some(d) = detail(app) {
        r = r.push(d);
    }
    container(r).padding(space::XXL).height(Length::Fill).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::derived::{monday_of, week_layout};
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
}
