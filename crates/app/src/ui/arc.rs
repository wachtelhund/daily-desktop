//! Arc: read-only projects and sites pushed by the user's agent
//! (`daily ingest arc`; the ingest validates the item URLs). Grouped by kind, then
//! status; columns name / phase-status / next step / due / owner. A row opens
//! the item in the browser. Nothing here writes anywhere.

use super::textfit;
use super::widgets::{mono, muted};
use super::{App, Message};
use crate::theme::{self, color, layout, size, space};
use chrono::{Local, NaiveDate};
use iced::widget::{Column, button, column, container, row, scrollable, text};
use iced::{Alignment, Color, Element, Length};

pub use daily_core::{ArcItem, ArcKind};

fn heading(k: ArcKind) -> &'static str {
    match k {
        ArcKind::Project => "PROJECTS",
        ArcKind::Site => "SITES",
    }
}

fn kind_rank(k: ArcKind) -> u8 {
    match k {
        ArcKind::Project => 0,
        ArcKind::Site => 1,
    }
}

/// The local calendar date an item is due.
fn due_date(a: &ArcItem) -> Option<NaiveDate> {
    a.due.map(|t| {
        if a.due_all_day {
            t.date_naive()
        } else {
            t.with_timezone(&Local).date_naive()
        }
    })
}

/// A contract `due` ("YYYY-MM-DD" or RFC 3339) as (time, all-day). Fixtures.
#[cfg(test)]
pub fn parse_due(s: &str) -> Option<(chrono::DateTime<chrono::Utc>, bool)> {
    if let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        return Some((d.and_hms_opt(0, 0, 0)?.and_utc(), true));
    }
    chrono::DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|t| (t.with_timezone(&chrono::Utc), false))
}

/// Done/closed items are not "active".
fn is_done(status: Option<&str>) -> bool {
    status.is_some_and(|s| {
        let s = s.to_ascii_lowercase();
        [
            "done",
            "closed",
            "complete",
            "completed",
            "cancelled",
            "canceled",
            "archived",
        ]
        .iter()
        .any(|d| s.contains(d))
    })
}

/// Sidebar count: active items.
pub fn active_count(app: &App) -> usize {
    app.snap
        .arc
        .iter()
        .filter(|a| !is_done(a.status.as_deref()))
        .count()
}

/// Status accent: blocked/late = orange, active = cyan, planned = violet.
fn status_color(s: &str) -> Color {
    let s = s.to_ascii_lowercase();
    if ["blocked", "late", "risk", "delayed", "issue", "fault"]
        .iter()
        .any(|w| s.contains(w))
    {
        color::ORANGE
    } else if is_done(Some(&s)) {
        color::TEXT_MUTED
    } else if [
        "planned", "planning", "proposal", "lead", "draft", "pending",
    ]
    .iter()
    .any(|w| s.contains(w))
    {
        color::VIOLET
    } else {
        color::CYAN
    }
}

/// Groups in display order: kind, then active statuses first (blocked
/// before others), done last; items by due date, then name.
fn groups(items: &[ArcItem]) -> Vec<(ArcKind, String, Vec<u32>)> {
    let mut idx: Vec<u32> = (0..items.len() as u32).collect();
    let rank = |a: &ArcItem| {
        let st = a.status.as_deref().unwrap_or("");
        let c = status_color(st);
        let r = if is_done(Some(st)) {
            3
        } else if c == color::ORANGE {
            0
        } else if c == color::CYAN {
            1
        } else {
            2
        };
        (kind_rank(a.kind), r, st.to_ascii_lowercase())
    };
    idx.sort_by(|&x, &y| {
        let (a, b) = (&items[x as usize], &items[y as usize]);
        rank(a)
            .cmp(&rank(b))
            .then(a.due.is_none().cmp(&b.due.is_none()))
            .then(a.due.cmp(&b.due))
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    let mut out: Vec<(ArcKind, String, Vec<u32>)> = Vec::new();
    for i in idx {
        let a = &items[i as usize];
        let st = a.status.clone().unwrap_or_else(|| "No status".into());
        match out.last_mut() {
            Some((k, s, v)) if *k == a.kind && s.eq_ignore_ascii_case(&st) => v.push(i),
            _ => out.push((a.kind, st, vec![i])),
        }
    }
    out
}

/// "today", "in 3d", "2d late", or the date.
fn due_label(d: NaiveDate, today: NaiveDate) -> (String, Color) {
    let n = (d - today).num_days();
    match n {
        ..0 => (format!("{}d late", -n), color::ORANGE),
        0 => ("today".into(), color::ORANGE),
        1..=7 => (format!("in {n}d"), color::CYAN),
        _ => (d.format("%-d %b").to_string(), color::TEXT_MUTED),
    }
}

/// Column widths from the width the list has.
#[derive(Clone, Copy)]
struct Cols {
    name: f32,
    phase: f32,
    next: f32,
    owner: Option<f32>,
}

const DUE_W: f32 = 84.0;
const OWNER_W: f32 = 132.0;
const PHASE_W: f32 = 150.0;
/// The Act + Fix buttons column.
const FIX_W: f32 = 150.0;
const ROW_PAD: f32 = 2.0 * space::MD + 2.0 * space::SM;

impl Cols {
    fn new(w: f32) -> Self {
        let wide = w >= 900.0;
        let owner = wide.then_some(OWNER_W);
        let gaps = space::LG * if wide { 5.0 } else { 4.0 };
        let flex = (w - ROW_PAD - DUE_W - owner.unwrap_or(0.0) - FIX_W - gaps).max(240.0);
        // Name and next step share the room; phase gets a fifth, capped.
        let phase = (flex * 0.2).clamp(90.0, PHASE_W);
        let rest = flex - phase;
        Self {
            name: rest * 0.5,
            phase,
            next: rest * 0.5,
            owner,
        }
    }
}

fn caps<'a>(s: &'a str) -> text::Text<'a> {
    text(s)
        .size(size::CAPTION)
        .font(theme::SANS_SEMIBOLD)
        .color(color::TEXT_MUTED)
        .wrapping(text::Wrapping::None)
}

fn cell<'a>(s: &str, w: f32, px: f32, c: Color) -> Element<'a, Message> {
    container(
        text(textfit::fit_decoded(s, w, px, textfit::SANS_EM).into_owned())
            .size(px)
            .color(c)
            .wrapping(text::Wrapping::None),
    )
    .width(Length::Fixed(w))
    .clip(true)
    .into()
}

fn header_row<'a>(c: Cols) -> Element<'a, Message> {
    let mut r = row![
        container(caps("NAME")).width(Length::Fixed(c.name)),
        container(caps("PHASE")).width(Length::Fixed(c.phase)),
        container(caps("NEXT STEP")).width(Length::Fixed(c.next)),
        container(caps("DUE")).width(Length::Fixed(DUE_W)),
    ]
    .spacing(space::LG);
    if let Some(w) = c.owner {
        r = r.push(container(caps("OWNER")).width(Length::Fixed(w)));
    }
    r = r.push(iced::widget::space().width(Length::Fixed(FIX_W)));
    container(r)
        .padding([space::XS, space::MD + space::SM])
        .into()
}

fn item_row(app: &App, i: u32, c: Cols, today: NaiveDate) -> Element<'_, Message> {
    let a = &app.snap.arc[i as usize];
    let mut name = column![cell(&a.name, c.name, size::BODY, color::TEXT)].spacing(space::XXS);
    if let Some(site) = a.site.as_deref().filter(|s| !s.is_empty()) {
        name = name.push(cell(site, c.name, size::SMALL, color::TEXT_MUTED));
    }
    let phase: Element<'_, Message> = match (&a.phase, &a.status) {
        (Some(p), _) => cell(p, c.phase, size::SMALL, color::TEXT),
        (None, Some(s)) => cell(s, c.phase, size::SMALL, status_color(s)),
        (None, None) => cell("–", c.phase, size::SMALL, color::TEXT_MUTED),
    };
    let next = cell(
        a.next_step.as_deref().unwrap_or("–"),
        c.next,
        size::SMALL,
        if a.next_step.is_some() {
            color::TEXT
        } else {
            color::TEXT_MUTED
        },
    );
    let due: Element<'_, Message> = match due_date(a) {
        Some(d) => {
            let (l, col) = due_label(d, today);
            // A finished item is never "late".
            let col = if is_done(a.status.as_deref()) {
                color::TEXT_MUTED
            } else {
                col
            };
            let l = if is_done(a.status.as_deref()) {
                d.format("%-d %b").to_string()
            } else {
                l
            };
            container(
                mono(l)
                    .size(size::SMALL)
                    .color(col)
                    .wrapping(text::Wrapping::None),
            )
            .width(Length::Fixed(DUE_W))
            .into()
        }
        None => container(mono("–").size(size::SMALL).color(color::TEXT_MUTED))
            .width(Length::Fixed(DUE_W))
            .into(),
    };
    let mut r = row![
        container(name).width(Length::Fixed(c.name)).clip(true),
        phase,
        next,
        due
    ]
    .spacing(space::LG)
    .align_y(Alignment::Center);
    if let Some(w) = c.owner {
        r = r.push(cell(
            a.owner.as_deref().unwrap_or("–"),
            w,
            size::SMALL,
            color::TEXT_MUTED,
        ));
    }
    r = r.push(
        container(
            row![
                super::fix::act_button(Message::ActFor(super::FixSubject::Arc(i))),
                super::fix::button(Message::FixFor(super::FixSubject::Arc(i))),
            ]
            .spacing(space::XS),
        )
        .width(Length::Fixed(FIX_W))
        .align_x(iced::alignment::Horizontal::Right),
    );
    button(r)
        .width(Length::Fill)
        .padding([space::SM + space::XXS, space::MD])
        .style(theme::row_item(false))
        .on_press(Message::ArcOpen(i))
        .into()
}

fn empty_state<'a>() -> Element<'a, Message> {
    container(
        column![
            container(mono("◭").size(size::TITLE).color(color::VIOLET))
                .center_x(Length::Fixed(space::XXL * 2.0))
                .center_y(Length::Fixed(space::XXL * 2.0))
                .style(theme::empty_ring(color::VIOLET)),
            text("No Arc data yet")
                .size(size::TITLE)
                .font(theme::SANS_SEMIBOLD),
            muted("Your agent pushes your Arc projects and sites:"),
            container(
                mono("daily ingest arc --json <file>")
                    .size(size::SMALL)
                    .color(color::CYAN)
            )
            .padding([space::SM, space::MD])
            .style(theme::inset),
            muted("Daily only shows them; nothing is written back."),
        ]
        .spacing(space::MD)
        .align_x(Alignment::Center),
    )
    .center(Length::Fill)
    .into()
}

fn stats(app: &App, today: NaiveDate) -> Element<'_, Message> {
    let active = active_count(app);
    let soon = app
        .snap
        .arc
        .iter()
        .filter(|a| !is_done(a.status.as_deref()))
        .filter(|a| due_date(a).is_some_and(|d| (d - today).num_days() <= 7))
        .count();
    let sites = app
        .snap
        .arc
        .iter()
        .filter(|a| a.kind == ArcKind::Site)
        .count();
    let stat = |n: usize, label: &'static str, c: Color| {
        row![
            mono(n.to_string())
                .size(size::TITLE)
                .font(theme::MONO_BOLD)
                .color(c),
            text(label).size(size::SMALL).color(color::TEXT_MUTED)
        ]
        .spacing(space::SM)
        .align_y(Alignment::Center)
    };
    row![
        stat(active, "active", color::CYAN),
        stat(
            soon,
            "due this week",
            if soon > 0 {
                color::ORANGE
            } else {
                color::TEXT_MUTED
            }
        ),
        stat(sites, "sites", color::VIOLET),
    ]
    .spacing(space::XL)
    .align_y(Alignment::Center)
    .into()
}

pub fn view(app: &App) -> Element<'_, Message> {
    let today = app.now.date_naive();
    let head = super::shell::page_header(super::page::Header {
        title: "Arc",
        subtitle: "Projects and sites, pushed by your agent".into(),
        actions: (!app.snap.arc.is_empty()).then(|| stats(app, today)),
    });
    let body: Element<'_, Message> = if app.snap.arc.is_empty() {
        empty_state()
    } else {
        iced::widget::responsive(move |sz| {
            let c = Cols::new(sz.width - space::MD - 2.0 * space::SM);
            let mut list = Column::new().spacing(space::LG);
            let mut last_kind = None;
            for (kind, status, ids) in groups(&app.snap.arc) {
                if last_kind != Some(kind) {
                    last_kind = Some(kind);
                    list = list.push(container(caps(heading(kind))).padding([0.0, space::XS]));
                }
                let mut g = Column::new().spacing(space::XXS).push(
                    row![
                        container(
                            text(
                                textfit::fit_decoded(
                                    &status,
                                    c.name,
                                    size::CAPTION,
                                    textfit::SANS_EM
                                )
                                .into_owned()
                            )
                            .size(size::CAPTION)
                            .font(theme::SANS_SEMIBOLD)
                        )
                        .padding([space::XXS, space::SM])
                        .style(theme::pill(status_color(&status))),
                        mono(ids.len().to_string())
                            .size(size::CAPTION)
                            .color(color::TEXT_MUTED),
                    ]
                    .spacing(space::SM)
                    .align_y(Alignment::Center)
                    .padding([space::XS, space::MD]),
                );
                g = g.push(header_row(c));
                for i in ids {
                    g = g.push(item_row(app, i, c, today));
                }
                list = list.push(
                    container(g)
                        .padding(space::SM)
                        .width(Length::Fill)
                        .style(theme::group_card),
                );
            }
            scrollable(list.padding(iced::Padding::ZERO.right(space::MD)))
                .style(theme::scrollbar)
                .height(Length::Fill)
                .width(Length::Fill)
                .into()
        })
        .into()
    };
    container(
        column![head, body]
            .spacing(space::XL)
            .height(Length::Fill)
            .max_width(layout::CONTENT_MAX),
    )
    .padding([space::XXL, space::XXL + space::SM])
    .center_x(Length::Fill)
    .height(Length::Fill)
    .into()
}

/// The URL to open for item `i`. The Arc host is checked at ingest
/// (dd-link); here only https links are opened (`jobs::open_url`).
pub fn url(app: &App, i: u32) -> Option<&str> {
    app.snap
        .arc
        .get(i as usize)
        .map(|a| a.url.as_str())
        .filter(|u| crate::jobs::is_openable(u))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, kind: ArcKind, status: Option<&str>, due: Option<&str>) -> ArcItem {
        ArcItem {
            id: name.into(),
            kind,
            name: name.into(),
            status: status.map(Into::into),
            phase: None,
            next_step: None,
            due: due.and_then(parse_due).map(|d| d.0),
            due_all_day: true,
            owner: None,
            site: None,
            updated_at: None,
            url: "https://arc.example.invalid/p/1".into(),
        }
    }

    #[test]
    fn due_parses_date_and_rfc3339() {
        let (t, all_day) = parse_due("2026-12-10").unwrap();
        assert!(all_day);
        assert_eq!(
            t.date_naive(),
            NaiveDate::from_ymd_opt(2026, 12, 10).unwrap()
        );
        assert!(parse_due("2026-12-10T09:00:00Z").is_some());
        assert!(parse_due("next week").is_none());
    }

    #[test]
    fn groups_by_kind_then_blocked_first_done_last() {
        let v = vec![
            item("b", ArcKind::Project, Some("Done"), None),
            item("a", ArcKind::Site, Some("Active"), None),
            item("c", ArcKind::Project, Some("Active"), Some("2026-12-20")),
            item("d", ArcKind::Project, Some("Blocked"), None),
            item("e", ArcKind::Project, Some("active"), Some("2026-12-09")),
        ];
        let g = groups(&v);
        let names: Vec<(ArcKind, &str, usize)> = g
            .iter()
            .map(|(k, s, ids)| (*k, s.as_str(), ids.len()))
            .collect();
        assert_eq!(
            names,
            vec![
                (ArcKind::Project, "Blocked", 1),
                (ArcKind::Project, "active", 2),
                (ArcKind::Project, "Done", 1),
                (ArcKind::Site, "Active", 1),
            ]
        );
        // Soonest due first inside a group.
        assert_eq!(v[g[1].2[0] as usize].name, "e");
    }

    #[test]
    fn due_labels() {
        let t = NaiveDate::from_ymd_opt(2026, 12, 8).unwrap();
        assert_eq!(due_label(t, t).0, "today");
        assert_eq!(due_label(t - chrono::Days::new(2), t).0, "2d late");
        assert_eq!(due_label(t + chrono::Days::new(3), t).0, "in 3d");
        assert_eq!(due_label(t + chrono::Days::new(30), t).0, "7 Jan");
    }

    #[test]
    fn done_statuses() {
        assert!(is_done(Some("Completed")));
        assert!(!is_done(Some("In progress")));
        assert!(!is_done(None));
    }
}
