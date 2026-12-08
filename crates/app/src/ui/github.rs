//! GitHub: review requests, your own PRs (with CI state) and issues, plus a
//! detail panel with "Öppna på GitHub", "Kopiera länk" and "Låt AI fixa".
//! Read-only: Daily never writes to GitHub.

use super::derived::Derived;
use super::overview::pr_tag;
use super::widgets::{
    ai_button, card, empty, ghost, item_row, mono, muted, page_title, pill, rows,
};
use super::{App, Message, Sel};
use crate::theme::{self, color, layout, size, space};
use daily_core::{CiState, ItemRef, PrRole};
use iced::widget::{column, container, row, scrollable, text};
use iced::{Alignment, Element, Length};

/// List order for `j` / `k`.
pub fn order(d: &Derived) -> Vec<Sel> {
    d.prs_review
        .iter()
        .chain(&d.prs_authored)
        .map(|&i| Sel::Pr(i))
        .chain((0..d.issues.len() as u32).map(Sel::Issue))
        .collect()
}

fn pr_rows<'a>(app: &'a App, ids: &'a [u32], none: &'a str) -> Element<'a, Message> {
    if ids.is_empty() {
        return empty(none);
    }
    rows(ids.iter().map(|&i| {
        let p = &app.snap.pull_requests[i as usize];
        let selected = matches!(&app.sel_gh, Some(ItemRef::PullRequest(id)) if *id == p.id);
        item_row(
            &app.derived.prs[i as usize].number,
            color::CYAN,
            &p.title,
            &p.repo,
            Some(pr_tag(p)),
            Message::Select(Sel::Pr(i)),
            selected,
        )
    }))
}

fn issue_rows(app: &App) -> Element<'_, Message> {
    if app.snap.issues.is_empty() {
        return empty("Inga ärenden tilldelade dig.");
    }
    rows(app.snap.issues.iter().enumerate().map(|(i, x)| {
        let selected = matches!(&app.sel_gh, Some(ItemRef::Issue(id)) if *id == x.id);
        item_row(
            &app.derived.issues[i].number,
            color::TEXT_MUTED,
            &x.title,
            &x.repo,
            x.labels.first().map(|l| (l.as_str(), color::TEXT_MUTED)),
            Message::Select(Sel::Issue(i as u32)),
            selected,
        )
    }))
}

fn ci_label(ci: &CiState) -> (&'static str, iced::Color) {
    match ci {
        CiState::Passing => ("CI grönt", color::CYAN),
        CiState::Failing => ("CI rött", color::ORANGE),
        CiState::Pending => ("CI kör", color::TEXT_MUTED),
        CiState::None => ("Ingen CI", color::TEXT_MUTED),
    }
}

fn detail(app: &App) -> Option<Element<'_, Message>> {
    let r = app.sel_gh.as_ref()?;
    let s = app.resolve(r)?;
    let (title, repo_line, updated, pills): (&str, String, &str, Vec<(&str, iced::Color)>) = match s
    {
        Sel::Pr(i) => {
            let p = &app.snap.pull_requests[i as usize];
            let mut pills = vec![ci_label(&p.ci)];
            if p.draft {
                pills.push(("Utkast", color::TEXT_MUTED));
            }
            pills.push(match p.role {
                PrRole::ReviewRequested => ("Din granskning", color::MAGENTA),
                PrRole::Authored => ("Din PR", color::CYAN),
            });
            (
                &p.title,
                format!("{}#{} · {}", p.repo, p.number, p.author),
                &app.derived.prs[i as usize].updated,
                pills,
            )
        }
        Sel::Issue(i) => {
            let x = &app.snap.issues[i as usize];
            (
                &x.title,
                format!("{}#{}", x.repo, x.number),
                &app.derived.issues[i as usize].updated,
                x.labels
                    .iter()
                    .map(|l| (l.as_str(), color::TEXT_MUTED))
                    .collect(),
            )
        }
        _ => return None,
    };
    let mut tags = row![].spacing(space::XS);
    for (t, c) in pills {
        tags = tags.push(pill(t, c));
    }
    let c = column![
        text(title).size(size::TITLE).font(theme::SANS_BOLD),
        mono(repo_line).size(size::SMALL).color(color::TEXT_MUTED),
        row![muted("Uppdaterad"), mono(updated).size(size::SMALL)]
            .spacing(space::XS)
            .align_y(Alignment::Center),
        tags,
        row![
            ghost("Öppna på GitHub", Some(Message::Open(s))),
            ghost("Kopiera länk", Some(Message::CopyLink(s))),
        ]
        .spacing(space::SM),
        ai_button(Message::AiFor(s)),
    ]
    .spacing(space::MD);
    Some(
        container(c)
            .padding(space::LG)
            .width(Length::Fixed(layout::DETAIL_W))
            .style(theme::card)
            .into(),
    )
}

pub fn view(app: &App) -> Element<'_, Message> {
    let d = &app.derived;
    let lists = column![
        page_title("GitHub", "Pull requests och ärenden"),
        card(
            "Väntar på din granskning",
            pr_rows(app, &d.prs_review, "Ingen har bett dig granska något.")
        ),
        card(
            "Dina pull requests",
            pr_rows(app, &d.prs_authored, "Du har inga öppna pull requests.")
        ),
        card("Ärenden", issue_rows(app)),
    ]
    .spacing(space::XL);
    let mut r = row![
        scrollable(lists.padding(iced::Padding::ZERO.right(space::MD)))
            .height(Length::Fill)
            .width(Length::Fill)
    ]
    .spacing(space::LG);
    if let Some(det) = detail(app) {
        r = r.push(det);
    } else if !(d.prs.is_empty() && d.issues.is_empty()) {
        // Nothing selected yet: a hint instead of an empty panel.
        r = r.push(
            container(muted("Välj en rad · j / k bläddrar · ↵ öppnar på GitHub"))
                .padding(space::LG)
                .width(Length::Fixed(layout::DETAIL_W)),
        );
    }
    container(r).padding(space::XXL).height(Length::Fill).into()
}
