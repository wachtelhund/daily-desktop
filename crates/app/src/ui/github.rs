//! GitHub: three tabs (Review requested / My PRs / Issues), rows grouped by
//! repository, review-state chips, CI dots (glow only when failing or
//! running) and a detail panel with "Open on GitHub", "Copy link" and
//! "Let AI fix it". Read-only: Daily never writes to GitHub.

use super::derived::Derived;
use super::widgets::{ai_button, ghost, line, mono, muted};
use super::{App, Message, Sel};
use crate::theme::{self, color, layout, overlay, size, space};
use daily_core::{CiState, ItemRef, PrRole, PullRequest, SourceKind};
use iced::widget::{Column, button, column, container, row, scrollable, text};
use iced::{Alignment, Color, Element, Length};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tab {
    #[default]
    Review,
    Mine,
    Issues,
}

impl Tab {
    pub const ALL: [Tab; 3] = [Tab::Review, Tab::Mine, Tab::Issues];

    pub fn label(self) -> &'static str {
        match self {
            Tab::Review => "Review requested",
            Tab::Mine => "My PRs",
            Tab::Issues => "Issues",
        }
    }

    fn count(self, d: &Derived) -> usize {
        match self {
            Tab::Review => d.prs_review.len(),
            Tab::Mine => d.prs_authored.len(),
            Tab::Issues => d.issues.len(),
        }
    }
}

/// The tab an item lives on.
pub fn tab_of(app: &App, s: Sel) -> Option<Tab> {
    match s {
        Sel::Pr(i) => Some(match app.snap.pull_requests.get(i as usize)?.role {
            PrRole::ReviewRequested => Tab::Review,
            PrRole::Authored => Tab::Mine,
        }),
        Sel::Issue(_) => Some(Tab::Issues),
        _ => None,
    }
}

/// Items of the active tab in display order (repo groups, newest first).
fn tab_items(app: &App, tab: Tab) -> Vec<Sel> {
    let d = &app.derived;
    let mut v: Vec<Sel> = match tab {
        Tab::Review => d.prs_review.iter().map(|&i| Sel::Pr(i)).collect(),
        Tab::Mine => d.prs_authored.iter().map(|&i| Sel::Pr(i)).collect(),
        Tab::Issues => (0..d.issues.len() as u32).map(Sel::Issue).collect(),
    };
    // Stable sort by repo, keeping the newest-first order inside each repo;
    // repos ordered by their most recent item.
    let repo = |s: &Sel| -> &str {
        match *s {
            Sel::Pr(i) => &app.snap.pull_requests[i as usize].repo,
            Sel::Issue(i) => &app.snap.issues[i as usize].repo,
            _ => "",
        }
    };
    let mut first_seen: Vec<&str> = Vec::new();
    for s in &v {
        let r = repo(s);
        if !first_seen.contains(&r) {
            first_seen.push(r);
        }
    }
    v.sort_by_key(|s| first_seen.iter().position(|r| *r == repo(s)));
    v
}

/// List order for `j` / `k`: the active tab only.
pub fn order(app: &App) -> Vec<Sel> {
    tab_items(app, app.gh_tab)
}

/// Review-state chip for a PR (derived from role and draft flag).
pub fn review_chip(p: &PullRequest) -> (&'static str, Color) {
    match (&p.role, p.draft) {
        (_, true) => ("Draft", color::TEXT_MUTED),
        (PrRole::ReviewRequested, false) => ("Needs your review", color::MAGENTA),
        (PrRole::Authored, false) => ("Awaiting review", color::VIOLET),
    }
}

pub fn ci_label(ci: &CiState) -> &'static str {
    match ci {
        CiState::Passing => "Checks passed",
        CiState::Failing => "Checks failing",
        CiState::Pending => "Checks running",
        CiState::None => "No checks",
    }
}

fn dot<'a>(c: Color, glow_on: bool) -> Element<'a, Message> {
    container(iced::widget::space())
        .width(Length::Fixed(layout::DOT))
        .height(Length::Fixed(layout::DOT))
        .style(theme::status_dot(c, true, glow_on))
        .into()
}

fn chip<'a>(label: &'a str, c: Color) -> Element<'a, Message> {
    container(text(label).size(size::CAPTION).font(theme::SANS_SEMIBOLD))
        .padding([space::XXS, space::SM])
        .style(theme::pill(c))
        .into()
}

fn small_caps<'a>(s: &'a str) -> Element<'a, Message> {
    text(s)
        .size(size::CAPTION)
        .font(theme::SANS_SEMIBOLD)
        .color(color::TEXT_MUTED)
        .into()
}

fn tabs(app: &App) -> Element<'_, Message> {
    let mut r = row![].spacing(space::XS);
    for t in Tab::ALL {
        let on = app.gh_tab == t;
        r = r.push(
            button(
                row![
                    text(t.label()).size(size::SMALL).font(theme::SANS_SEMIBOLD),
                    container(mono(count_str(t.count(&app.derived))).size(size::CAPTION))
                        .padding([0.0, space::SM])
                        .style(theme::count_badge(on)),
                ]
                .spacing(space::SM)
                .align_y(Alignment::Center),
            )
            .padding([space::SM, space::MD])
            .style(theme::tab(on))
            .on_press(Message::GhTab(t)),
        );
    }
    container(r)
        .padding(space::XS)
        .style(theme::tab_track)
        .into()
}

fn count_str(n: usize) -> String {
    n.to_string()
}

fn pr_row(app: &App, i: u32) -> Element<'_, Message> {
    let p = &app.snap.pull_requests[i as usize];
    let selected = matches!(&app.sel_gh, Some(ItemRef::PullRequest(id)) if *id == p.id);
    let (chip_label, chip_color) = review_chip(p);
    let ci = theme::ci_color(&p.ci);
    let meta = row![
        text(&p.author).size(size::SMALL).color(color::TEXT_MUTED),
        mono("·").size(size::SMALL).color(color::TEXT_MUTED),
        mono(&app.derived.prs[i as usize].updated)
            .size(size::SMALL)
            .color(color::TEXT_MUTED),
    ]
    .spacing(space::XS);
    let body = row![
        container(dot(ci, theme::ci_glows(&p.ci))).padding([0.0, space::XS]),
        mono(&app.derived.prs[i as usize].number)
            .size(size::SMALL)
            .color(color::CYAN)
            .width(Length::Fixed(overlay::NUMBER_W)),
        column![line(&p.title).size(size::BODY), meta]
            .spacing(space::XXS)
            .width(Length::Fill),
        // The tab already says the review state; only a draft is news here.
        if p.draft {
            chip(chip_label, chip_color)
        } else {
            iced::widget::space().into()
        },
        text(ci_label(&p.ci))
            .size(size::CAPTION)
            .color(if matches!(p.ci, CiState::Failing) {
                color::ORANGE
            } else {
                color::TEXT_MUTED
            })
            .width(Length::Fixed(layout::LEAD * 2.0))
            .align_x(iced::alignment::Horizontal::Right),
    ]
    .spacing(space::MD)
    .align_y(Alignment::Center);
    button(body)
        .width(Length::Fill)
        .padding([space::SM + space::XXS, space::MD])
        .style(theme::row_item(selected))
        .on_press(Message::Select(Sel::Pr(i)))
        .into()
}

fn issue_row(app: &App, i: u32) -> Element<'_, Message> {
    let x = &app.snap.issues[i as usize];
    let r = &app.derived.issues[i as usize];
    let selected = matches!(&app.sel_gh, Some(ItemRef::Issue(id)) if *id == x.id);
    let mut labels = row![].spacing(space::XS);
    for l in x.labels.iter().take(3) {
        labels = labels.push(chip(l, label_color(l)));
    }
    let body = row![
        container(dot(color::VIOLET, false)).padding([0.0, space::XS]),
        mono(&r.number)
            .size(size::SMALL)
            .color(color::CYAN)
            .width(Length::Fixed(overlay::NUMBER_W)),
        column![
            line(&x.title).size(size::BODY),
            row![
                text("Assigned to you")
                    .size(size::SMALL)
                    .color(color::TEXT_MUTED),
                mono("·").size(size::SMALL).color(color::TEXT_MUTED),
                mono(&r.updated).size(size::SMALL).color(color::TEXT_MUTED),
            ]
            .spacing(space::XS)
        ]
        .spacing(space::XXS)
        .width(Length::Fill),
        labels,
    ]
    .spacing(space::MD)
    .align_y(Alignment::Center);
    button(body)
        .width(Length::Fill)
        .padding([space::SM + space::XXS, space::MD])
        .style(theme::row_item(selected))
        .on_press(Message::Select(Sel::Issue(i)))
        .into()
}

/// Issue labels: bugs are urgent-orange, everything else quiet.
fn label_color(l: &str) -> Color {
    let l = l.to_ascii_lowercase();
    if l.contains("bug") || l.contains("incident") || l.contains("urgent") {
        color::ORANGE
    } else if l.contains("feature") || l.contains("enhancement") {
        color::CYAN
    } else {
        color::TEXT_MUTED
    }
}

fn repo_header<'a>(repo: &'a str, n: usize) -> Element<'a, Message> {
    let (owner, name) = repo.split_once('/').unwrap_or(("", repo));
    row![
        text(owner).size(size::SMALL).color(color::TEXT_MUTED),
        text("/").size(size::SMALL).color(color::TEXT_MUTED),
        text(name).size(size::SMALL).font(theme::SANS_SEMIBOLD),
        iced::widget::space::horizontal(),
        mono(n.to_string())
            .size(size::CAPTION)
            .color(color::TEXT_MUTED),
    ]
    .spacing(space::XXS)
    .align_y(Alignment::Center)
    .padding([space::XS, space::MD])
    .into()
}

fn list(app: &App) -> Element<'_, Message> {
    let items = tab_items(app, app.gh_tab);
    if items.is_empty() {
        return empty_state(app);
    }
    let repo_of = |s: Sel| -> &str {
        match s {
            Sel::Pr(i) => &app.snap.pull_requests[i as usize].repo,
            Sel::Issue(i) => &app.snap.issues[i as usize].repo,
            _ => "",
        }
    };
    let mut groups = Column::new().spacing(space::LG);
    let mut start = 0;
    while start < items.len() {
        let repo = repo_of(items[start]);
        let end = items[start..]
            .iter()
            .position(|&s| repo_of(s) != repo)
            .map_or(items.len(), |n| start + n);
        let mut g = Column::new()
            .spacing(space::XXS)
            .push(repo_header(repo, end - start));
        for &s in &items[start..end] {
            let r = match s {
                Sel::Pr(i) => pr_row(app, i),
                Sel::Issue(i) => issue_row(app, i),
                _ => continue,
            };
            g = g.push(r);
        }
        groups = groups.push(
            container(g)
                .padding(space::SM)
                .width(Length::Fill)
                .style(theme::group_card),
        );
        start = end;
    }
    scrollable(groups.padding(iced::Padding::ZERO.right(space::MD)))
        .height(Length::Fill)
        .width(Length::Fill)
        .into()
}

fn empty_state(app: &App) -> Element<'_, Message> {
    let setup = app
        .snap
        .sources
        .iter()
        .find(|s| s.kind == SourceKind::Github)
        .filter(|s| s.state.needs_action() || !s.enabled);
    let (glyph, c, title, body): (&str, Color, &str, &str) = if setup.is_some() {
        (
            "!",
            color::ORANGE,
            "GitHub is not connected",
            "Ask your agent to sign in to the gh CLI, then Daily syncs on its own.",
        )
    } else {
        match app.gh_tab {
            Tab::Review => (
                "✓",
                color::CYAN,
                "No reviews waiting",
                "Nobody is blocked on you right now.",
            ),
            Tab::Mine => (
                "◇",
                color::VIOLET,
                "No open pull requests",
                "Your open PRs show up here with their checks.",
            ),
            Tab::Issues => (
                "✓",
                color::CYAN,
                "No issues assigned",
                "Issues assigned to you show up here.",
            ),
        }
    };
    container(
        column![
            container(mono(glyph).size(size::TITLE).color(c))
                .center_x(Length::Fixed(space::XXL * 2.0))
                .center_y(Length::Fixed(space::XXL * 2.0))
                .style(theme::empty_ring(c)),
            text(title).size(size::TITLE).font(theme::SANS_SEMIBOLD),
            muted(body),
        ]
        .spacing(space::MD)
        .align_x(Alignment::Center),
    )
    .center(Length::Fill)
    .into()
}

fn fact<'a>(label: &'a str, value: Element<'a, Message>) -> Element<'a, Message> {
    row![
        text(label)
            .size(size::SMALL)
            .color(color::TEXT_MUTED)
            .width(Length::Fixed(layout::LEAD * 1.5)),
        value
    ]
    .spacing(space::SM)
    .align_y(Alignment::Center)
    .into()
}

fn detail(app: &App) -> Option<Element<'_, Message>> {
    let r = app.sel_gh.as_ref()?;
    let s = app.resolve(r)?;
    let mut c = Column::new().spacing(space::LG);
    match s {
        Sel::Pr(i) => {
            let p = &app.snap.pull_requests[i as usize];
            let (chip_label, chip_color) = review_chip(p);
            c = c
                .push(small_caps("PULL REQUEST"))
                .push(text(&p.title).size(size::TITLE).font(theme::SANS_BOLD))
                .push(
                    mono(format!("{}#{}", p.repo, p.number))
                        .size(size::SMALL)
                        .color(color::CYAN),
                )
                .push(
                    column![
                        fact("Review", chip(chip_label, chip_color)),
                        fact(
                            "Checks",
                            row![
                                dot(theme::ci_color(&p.ci), theme::ci_glows(&p.ci)),
                                text(ci_label(&p.ci)).size(size::SMALL)
                            ]
                            .spacing(space::SM)
                            .align_y(Alignment::Center)
                            .into()
                        ),
                        fact("Author", text(&p.author).size(size::SMALL).into()),
                        fact(
                            "Updated",
                            mono(&app.derived.prs[i as usize].updated)
                                .size(size::SMALL)
                                .into()
                        ),
                    ]
                    .spacing(space::MD),
                );
        }
        Sel::Issue(i) => {
            let x = &app.snap.issues[i as usize];
            let mut labels = row![].spacing(space::XS);
            for l in &x.labels {
                labels = labels.push(chip(l, label_color(l)));
            }
            c = c
                .push(small_caps("ISSUE"))
                .push(text(&x.title).size(size::TITLE).font(theme::SANS_BOLD))
                .push(
                    mono(format!("{}#{}", x.repo, x.number))
                        .size(size::SMALL)
                        .color(color::CYAN),
                )
                .push(
                    column![
                        fact("Labels", labels.into()),
                        fact(
                            "Updated",
                            mono(&app.derived.issues[i as usize].updated)
                                .size(size::SMALL)
                                .into()
                        ),
                    ]
                    .spacing(space::MD),
                );
        }
        _ => return None,
    }
    c = c
        .push(
            container(iced::widget::space())
                .height(Length::Fixed(overlay::RULE))
                .width(Length::Fill)
                .style(theme::section_rule),
        )
        .push(
            row![
                ghost("Open on GitHub", Some(Message::Open(s))),
                ghost("Copy link", Some(Message::CopyLink(s))),
            ]
            .spacing(space::SM),
        )
        .push(ai_button(Message::AiFor(s)))
        .push(
            row![
                super::widgets::keys("↵"),
                muted("open"),
                super::widgets::keys("a"),
                muted("ask AI"),
            ]
            .spacing(space::SM)
            .align_y(Alignment::Center),
        );
    Some(
        container(c)
            .padding(space::XL)
            .width(Length::Fixed(layout::DETAIL_W))
            .style(theme::card)
            .into(),
    )
}

fn header(app: &App) -> Element<'_, Message> {
    let d = &app.derived;
    let failing = app
        .snap
        .pull_requests
        .iter()
        .filter(|p| p.role == PrRole::Authored && p.ci == CiState::Failing)
        .count();
    let repos = {
        let mut r: Vec<&str> = app
            .snap
            .pull_requests
            .iter()
            .map(|p| p.repo.as_str())
            .chain(app.snap.issues.iter().map(|x| x.repo.as_str()))
            .collect();
        r.sort_unstable();
        r.dedup();
        r.len()
    };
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
        column![
            small_caps("PULL REQUESTS AND ISSUES"),
            text("GitHub")
                .size(overlay::PAGE_TITLE)
                .font(theme::SANS_BOLD),
        ]
        .spacing(space::XS),
        iced::widget::space::horizontal(),
        stat(d.prs_review.len(), "to review", color::MAGENTA),
        stat(
            failing,
            "failing",
            if failing > 0 {
                color::ORANGE
            } else {
                color::TEXT_MUTED
            }
        ),
        stat(repos, "repos", color::CYAN),
    ]
    .spacing(space::XL)
    .align_y(Alignment::End)
    .into()
}

pub fn view(app: &App) -> Element<'_, Message> {
    let mut body = row![list(app)].spacing(space::LG);
    if let Some(det) = detail(app) {
        body = body.push(det);
    } else if !tab_items(app, app.gh_tab).is_empty() {
        body = body.push(
            container(
                column![
                    small_caps("NOTHING SELECTED"),
                    muted("Pick a row to see checks, review state and actions."),
                    row![
                        super::widgets::keys("j"),
                        super::widgets::keys("k"),
                        muted("move"),
                        super::widgets::keys("↵"),
                        muted("open on GitHub"),
                    ]
                    .spacing(space::SM)
                    .align_y(Alignment::Center),
                ]
                .spacing(space::MD),
            )
            .padding(space::XL)
            .width(Length::Fixed(layout::DETAIL_W))
            .style(theme::inset),
        );
    }
    container(
        column![header(app), tabs(app), body]
            .spacing(space::XL)
            .height(Length::Fill),
    )
    .padding(space::XXL)
    .height(Length::Fill)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_chip_by_role_and_draft() {
        let mut p = daily_core::fixtures::pull_requests()[0].clone();
        p.role = PrRole::ReviewRequested;
        assert_eq!(review_chip(&p).0, "Needs your review");
        p.draft = true;
        assert_eq!(review_chip(&p).0, "Draft");
        p.draft = false;
        p.role = PrRole::Authored;
        assert_eq!(review_chip(&p).0, "Awaiting review");
    }
}
