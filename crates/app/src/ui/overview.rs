//! Översikt: today's brief, KPIs, today's meetings, mail that needs a reply,
//! and what waits on GitHub. At most `ROWS` rows per card.

use super::derived::{MailFilter, priority_label};
use super::widgets::{card_with, empty, item_row, mono, muted, rows};
use super::{App, Message, Page, Sel};
use crate::theme::{self, color, size, space};
use chrono::{DateTime, Datelike, Local, Timelike};
use daily_core::{CiState, PrRole};
use iced::widget::{button, column, container, row, text};
use iced::{Element, Length};

const ROWS: usize = 6;

const WEEKDAYS: [&str; 7] = [
    "måndag", "tisdag", "onsdag", "torsdag", "fredag", "lördag", "söndag",
];

pub fn date_title(now: DateTime<Local>) -> String {
    let wd = WEEKDAYS[now.weekday().num_days_from_monday() as usize];
    let mut t = format!(
        "{wd} {} {}",
        now.day(),
        super::derived::MONTHS_LONG[now.month0() as usize]
    );
    if let Some(first) = t.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    t
}

pub fn greeting(now: DateTime<Local>) -> &'static str {
    match now.hour() {
        5..=9 => "God morgon",
        10..=17 => "Hej",
        _ => "God kväll",
    }
}

pub fn header(app: &App) -> Option<super::page::Header<'_>> {
    Some(super::page::Header {
        title: greeting(app.now),
        subtitle: date_title(app.now).into(),
        actions: None,
    })
}

#[allow(dead_code)]
fn old_header(app: &App) -> Element<'_, Message> {
    column![
        row![
            muted("Översikt"),
            mono(format!("· v.{}", app.now.iso_week().week()))
                .size(size::SMALL)
                .color(color::TEXT_MUTED)
        ]
        .spacing(space::XS),
        text(date_title(app.now))
            .size(size::HEADLINE)
            .font(theme::SANS_BOLD),
    ]
    .spacing(space::XS)
    .into()
}

fn kpi<'a>(label: &'a str, n: usize, accent: iced::Color, to: Page) -> Element<'a, Message> {
    button(
        column![
            mono(n.to_string())
                .size(size::KPI)
                .font(theme::MONO_BOLD)
                .color(accent),
            muted(label)
        ]
        .spacing(space::XS),
    )
    .padding(space::LG)
    .width(Length::Fill)
    .style(theme::button_ghost)
    .on_press(Message::Navigate(to))
    .into()
}

fn brief(app: &App) -> Element<'_, Message> {
    let mut c = column![
        muted(format!("{},", greeting(app.now))),
        text("Det här väntar på dig i dag")
            .size(size::HEADLINE)
            .font(theme::SANS_BOLD),
    ]
    .spacing(space::SM);
    match &app.snap.brief {
        Some(b) => {
            c = c.push(text(&b.text).size(size::BODY));
            for (i, p) in b.priorities.iter().enumerate() {
                let mut line = column![text(&p.title).size(size::BODY).font(theme::SANS_SEMIBOLD)];
                if let Some(why) = &p.why {
                    line = line.push(muted(why));
                }
                let r = row![
                    mono((i + 1).to_string())
                        .size(size::SMALL)
                        .font(theme::MONO_BOLD)
                        .color(color::MAGENTA),
                    line
                ]
                .spacing(space::MD);
                c = c.push(
                    button(r)
                        .width(Length::Fill)
                        .padding([space::XS, space::SM])
                        .style(theme::row_item(false))
                        .on_press_maybe(p.item.as_ref().map(|_| Message::BriefOpen(i))),
                );
            }
        }
        None => c = c.push(muted("Briefen skrivs när AI-källan är kopplad.")),
    }
    container(c)
        .padding(space::XL)
        .width(Length::FillPortion(7))
        .style(theme::card_accent)
        .into()
}

fn today_events(app: &App) -> Element<'_, Message> {
    let d = &app.derived;
    if d.today_events.is_empty() {
        return empty("Inga möten i dag.");
    }
    rows(d.today_events.iter().take(ROWS).map(|&i| {
        let e = &app.snap.events[i as usize];
        let r = &d.events[i as usize];
        let past = e.end.with_timezone(&Local) < app.now;
        let tag = matches!(e.attendance, daily_core::Attendance::NeedsAction)
            .then_some(("Svara", color::MAGENTA));
        item_row(
            &r.start,
            if past { color::TEXT_MUTED } else { color::CYAN },
            &e.title,
            &e.calendar,
            tag,
            Message::Show(Sel::Event(i)),
            false,
        )
    }))
}

fn mail_needing_reply(app: &App) -> Element<'_, Message> {
    let list = app.derived.mail_list(MailFilter::Important);
    if list.is_empty() {
        return empty("Inga mejl väntar på svar.");
    }
    rows(list.iter().take(ROWS).map(|&i| {
        let m = &app.snap.mail[i as usize];
        let r = &app.derived.mail[i as usize];
        let tag = r
            .priority
            .map(|p| (priority_label(p), theme::priority_color(p)));
        item_row(
            &r.time,
            color::TEXT_MUTED,
            &m.subject,
            &m.from_name,
            tag,
            Message::Show(Sel::Mail(i)),
            false,
        )
    }))
}

pub fn pr_tag(p: &daily_core::PullRequest) -> (&'static str, iced::Color) {
    match (&p.role, &p.ci) {
        (PrRole::ReviewRequested, _) => ("Granska", color::MAGENTA),
        (PrRole::Authored, CiState::Failing) => ("CI rött", color::ORANGE),
        (PrRole::Authored, CiState::Pending) => ("CI kör", color::TEXT_MUTED),
        (PrRole::Authored, _) => ("Din", color::CYAN),
    }
}

fn github(app: &App) -> Element<'_, Message> {
    let d = &app.derived;
    if app.snap.pull_requests.is_empty() && app.snap.issues.is_empty() {
        return empty("Inget väntar på GitHub.");
    }
    let prs = d.prs_review.iter().chain(&d.prs_authored).map(|&i| {
        let p = &app.snap.pull_requests[i as usize];
        item_row(
            &d.prs[i as usize].number,
            color::CYAN,
            &p.title,
            &p.repo,
            Some(pr_tag(p)),
            Message::Show(Sel::Pr(i)),
            false,
        )
    });
    let issues = app.snap.issues.iter().enumerate().map(|(i, x)| {
        item_row(
            &d.issues[i].number,
            color::TEXT_MUTED,
            &x.title,
            &x.repo,
            Some(("Ärende", color::TEXT_MUTED)),
            Message::Show(Sel::Issue(i as u32)),
            false,
        )
    });
    rows(prs.chain(issues).take(ROWS))
}

pub fn view(app: &App) -> Element<'_, Message> {
    let k = &app.derived.kpi;
    let kpis = row![
        kpi("Möten i dag", k.meetings, color::CYAN, Page::Calendar),
        kpi("Mejl att svara på", k.to_answer, color::MAGENTA, Page::Mail),
        kpi("Granskningar", k.reviews, color::CYAN, Page::Github),
    ]
    .spacing(space::LG);
    let cal = container(card_with(
        "Kalender i dag",
        Some(Message::Navigate(Page::Calendar)),
        today_events(app),
    ))
    .width(Length::FillPortion(5));
    let lower = row![
        card_with(
            "Mejl som behöver svar",
            Some(Message::Navigate(Page::Mail)),
            mail_needing_reply(app)
        ),
        card_with("GitHub", Some(Message::Navigate(Page::Github)), github(app))
    ]
    .spacing(space::LG);
    column![kpis, row![brief(app), cal].spacing(space::LG), lower]
        .spacing(space::XL)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn swedish_date_title() {
        let d = Local.with_ymd_and_hms(2026, 12, 8, 9, 0, 0).unwrap();
        assert_eq!(date_title(d), "Tisdag 8 december");
        assert_eq!(greeting(d), "God morgon");
    }
}
