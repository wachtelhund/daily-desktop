//! GitHub: three tabs (Review requested / My PRs / Issues), rows grouped by
//! repository, review-state chips, CI dots (glow only when failing or
//! running) and a detail panel with "Open on GitHub", "Copy link" and
//! "Let AI fix it". Read-only: Daily never writes to GitHub.

use super::derived::Derived;
use super::textfit;
use super::widgets::{ghost, mono, muted};
use super::{App, Message, Sel};
use crate::theme::{self, color, layout, overlay, size, space};
use daily_core::rank::DoKind;
use daily_core::text::decode_entities as decode;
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

/// "Fix" for a GitHub row: the same message Home's Do-next rows send, with
/// the webhook item (`pr` / `issue`, id `<owner>/<repo>#<number>`).
pub fn fix_msg(app: &App, s: Sel) -> Option<Message> {
    match s {
        Sel::Pr(i) => app
            .snap
            .pull_requests
            .get(i as usize)
            .map(|p| Message::Fix(DoKind::Pr, p.id.clone())),
        Sel::Issue(i) => app
            .snap
            .issues
            .get(i as usize)
            .map(|x| Message::Fix(DoKind::Issue, x.id.clone())),
        _ => None,
    }
}

/// The stored reference behind a GitHub Fix (for rows not in Do-next).
pub fn fix_ref(kind: DoKind, id: String) -> Option<ItemRef> {
    match kind {
        DoKind::Pr => Some(ItemRef::PullRequest(id)),
        DoKind::Issue => Some(ItemRef::Issue(id)),
        _ => None,
    }
}

/// Compact Fix button at the end of a row (same style as Home's).
fn fix_button<'a>(msg: Option<Message>) -> Element<'a, Message> {
    let b = button(
        row![
            text("✦").size(size::CAPTION),
            text("Fix").size(size::SMALL).font(theme::SANS_SEMIBOLD)
        ]
        .spacing(space::XS)
        .align_y(Alignment::Center),
    )
    .padding([space::XS, space::MD])
    .style(theme::button_fix);
    container(match msg {
        Some(m) => b.on_press(m),
        None => b,
    })
    .width(Length::Fixed(FIX_W))
    .align_x(Alignment::End)
    .into()
}

/// The detail panel's Fix: the primary action, neon like other primaries.
fn fix_primary<'a>(msg: Option<Message>) -> Element<'a, Message> {
    let b = button(
        row![
            text("✦").size(size::SMALL),
            text("Fix").size(size::SMALL).font(theme::SANS_SEMIBOLD)
        ]
        .spacing(space::XS)
        .align_y(Alignment::Center),
    )
    .padding([space::XS + space::XXS, space::LG])
    .style(theme::button_primary);
    match msg {
        Some(m) => b.on_press(m).into(),
        None => b.into(),
    }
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

fn chip<'a>(label: impl text::IntoFragment<'a>, c: Color) -> Element<'a, Message> {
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

/// Column widths for one list layout, from the width the list really has.
#[derive(Debug, Clone, Copy)]
struct Geo {
    /// Width of the title/meta column (px).
    title_w: f32,
    /// Room for the "Checks passed" text column.
    ci_text: bool,
    /// Room for a Fix button on each row (the detail panel always has one).
    fix: bool,
}

/// Narrower lists keep Fix in the detail panel only, so titles stay readable.
const FIX_MIN_LIST_W: f32 = 600.0;

/// Fixed columns of a row: dot, number, gaps, padding.
const ROW_FIXED: f32 = layout::DOT
    + 2.0 * space::XS
    + overlay::NUMBER_W
    + 2.0 * space::MD
    + 2.0 * space::MD
    + 2.0 * space::SM
    + space::MD;
/// The Fix button column.
const FIX_W: f32 = 72.0;
/// The CI text column ("Checks running") and the draft chip.
const CI_W: f32 = 116.0;
const DRAFT_W: f32 = 56.0;

impl Geo {
    fn new(list_w: f32) -> Self {
        let ci_text = list_w >= 560.0;
        let fix = list_w >= FIX_MIN_LIST_W;
        let mut title_w = list_w - ROW_FIXED;
        if ci_text {
            title_w -= CI_W + space::MD;
        }
        if fix {
            title_w -= FIX_W + space::MD;
        }
        Self {
            title_w: title_w.max(80.0),
            ci_text,
            fix,
        }
    }
}

fn fitted<'a>(s: &'a str, w: f32, px: f32) -> text::Text<'a> {
    text(textfit::fit_decoded(s, w, px, textfit::SANS_EM)).size(px)
}

fn pr_row(app: &App, i: u32, g: Geo) -> Element<'_, Message> {
    let p = &app.snap.pull_requests[i as usize];
    let selected = matches!(&app.sel_gh, Some(ItemRef::PullRequest(id)) if *id == p.id);
    let (chip_label, chip_color) = review_chip(p);
    let ci = theme::ci_color(&p.ci);
    let title_w = if p.draft {
        g.title_w - DRAFT_W - space::MD
    } else {
        g.title_w
    };
    let updated = &app.derived.prs[i as usize].updated;
    let author_w = (title_w
        - (updated.chars().count() as f32 + 3.0) * size::SMALL * textfit::MONO_EM)
        .max(40.0);
    let meta = row![
        fitted(&p.author, author_w, size::SMALL).color(color::TEXT_MUTED),
        mono("·").size(size::SMALL).color(color::TEXT_MUTED),
        mono(updated)
            .size(size::SMALL)
            .color(color::TEXT_MUTED)
            .wrapping(text::Wrapping::None),
    ]
    .spacing(space::XS);
    let mut body = row![
        container(dot(ci, theme::ci_glows(&p.ci))).padding([0.0, space::XS]),
        mono(&app.derived.prs[i as usize].number)
            .size(size::SMALL)
            .color(color::CYAN)
            .width(Length::Fixed(overlay::NUMBER_W)),
        container(
            column![
                fitted(&p.title, title_w, size::BODY).wrapping(text::Wrapping::None),
                meta
            ]
            .spacing(space::XXS)
        )
        .width(Length::Fill)
        .clip(true),
    ]
    .spacing(space::MD)
    .align_y(Alignment::Center);
    // The tab already says the review state; only a draft is news here.
    if p.draft {
        body = body.push(
            container(chip(chip_label, chip_color))
                .width(Length::Fixed(DRAFT_W))
                .align_x(Alignment::End),
        );
    }
    if g.ci_text {
        body = body.push(
            text(ci_label(&p.ci))
                .size(size::CAPTION)
                .color(if matches!(p.ci, CiState::Failing) {
                    color::ORANGE
                } else {
                    color::TEXT_MUTED
                })
                .wrapping(text::Wrapping::None)
                .width(Length::Fixed(CI_W))
                .align_x(iced::alignment::Horizontal::Right),
        );
    }
    if g.fix {
        body = body.push(fix_button(fix_msg(app, Sel::Pr(i))));
    }
    button(body)
        .width(Length::Fill)
        .padding([space::SM + space::XXS, space::MD])
        .style(theme::row_item(selected))
        .on_press(Message::Select(Sel::Pr(i)))
        .into()
}

fn issue_row(app: &App, i: u32, g: Geo) -> Element<'_, Message> {
    let x = &app.snap.issues[i as usize];
    let r = &app.derived.issues[i as usize];
    let selected = matches!(&app.sel_gh, Some(ItemRef::Issue(id)) if *id == x.id);
    // Labels sit in the fixed right column (at most two).
    let mut labels = row![].spacing(space::XS);
    if g.ci_text {
        for l in x.labels.iter().take(2) {
            labels = labels.push(chip(
                textfit::fit_decoded(l, CI_W / 2.0 - space::LG, size::CAPTION, textfit::SANS_EM),
                label_color(l),
            ));
        }
    }
    let mut body = row![
        container(dot(color::VIOLET, false)).padding([0.0, space::XS]),
        mono(&r.number)
            .size(size::SMALL)
            .color(color::CYAN)
            .width(Length::Fixed(overlay::NUMBER_W)),
        container(
            column![
                fitted(&x.title, g.title_w, size::BODY).wrapping(text::Wrapping::None),
                {
                    let mut meta = row![].spacing(space::XS);
                    // Narrow: the time alone; the tab already says "assigned".
                    if g.title_w >= 260.0 {
                        meta = meta
                            .push(
                                text("Assigned to you")
                                    .size(size::SMALL)
                                    .color(color::TEXT_MUTED)
                                    .wrapping(text::Wrapping::None),
                            )
                            .push(mono("·").size(size::SMALL).color(color::TEXT_MUTED));
                    }
                    meta.push(
                        mono(&r.updated)
                            .size(size::SMALL)
                            .color(color::TEXT_MUTED)
                            .wrapping(text::Wrapping::None),
                    )
                }
            ]
            .spacing(space::XXS),
        )
        .width(Length::Fill)
        .clip(true),
    ]
    .spacing(space::MD)
    .align_y(Alignment::Center);
    if g.ci_text {
        body = body.push(
            container(labels)
                .width(Length::Fixed(CI_W))
                .align_x(Alignment::End)
                .clip(true),
        );
    }
    if g.fix {
        body = body.push(fix_button(fix_msg(app, Sel::Issue(i))));
    }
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

fn repo_header(repo: &str, n: usize, w: f32) -> Element<'_, Message> {
    let (owner, name) = repo.split_once('/').unwrap_or(("", repo));
    // Name first: the owner gets at most 40 % and gives back what it does not use.
    let budget = w - space::XXL - space::LG;
    let owner_w = (owner.chars().count() as f32 * size::SMALL * textfit::SANS_EM).min(budget * 0.4);
    let name_w = budget - owner_w - space::SM;
    container(
        row![
            fitted(owner, owner_w, size::SMALL).color(color::TEXT_MUTED),
            text("/").size(size::SMALL).color(color::TEXT_MUTED),
            fitted(name, name_w, size::SMALL)
                .font(theme::SANS_SEMIBOLD)
                .wrapping(text::Wrapping::None),
            iced::widget::space::horizontal(),
            mono(n.to_string())
                .size(size::CAPTION)
                .color(color::TEXT_MUTED),
        ]
        .spacing(space::XXS)
        .align_y(Alignment::Center),
    )
    .padding([space::XS, space::MD])
    .clip(true)
    .into()
}

fn list(app: &App) -> Element<'_, Message> {
    if tab_items(app, app.gh_tab).is_empty() {
        return empty_state(app);
    }
    iced::widget::responsive(move |size| {
        let list_w = size.width - space::MD;
        let g = Geo::new(list_w);
        let items = tab_items(app, app.gh_tab);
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
            let mut grp =
                Column::new()
                    .spacing(space::XXS)
                    .push(repo_header(repo, end - start, list_w));
            for &s in &items[start..end] {
                let r = match s {
                    Sel::Pr(i) => pr_row(app, i, g),
                    Sel::Issue(i) => issue_row(app, i, g),
                    _ => continue,
                };
                grp = grp.push(r);
            }
            groups = groups.push(
                container(grp)
                    .padding(space::SM)
                    .width(Length::Fill)
                    .style(theme::group_card),
            );
            start = end;
        }
        scrollable(groups.padding(iced::Padding::ZERO.right(space::MD)))
            .style(theme::scrollbar)
            .height(Length::Fill)
            .width(Length::Fill)
            .into()
    })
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

fn detail(app: &App, w: f32) -> Option<Element<'_, Message>> {
    let inner_w = w - 2.0 * space::XL;
    let r = app.sel_gh.as_ref()?;
    let s = app.resolve(r)?;
    let mut c = Column::new().spacing(space::LG);
    match s {
        Sel::Pr(i) => {
            let p = &app.snap.pull_requests[i as usize];
            let (chip_label, chip_color) = review_chip(p);
            c = c
                .push(small_caps("PULL REQUEST"))
                .push(
                    text(decode(&p.title))
                        .size(size::TITLE)
                        .font(theme::SANS_BOLD),
                )
                .push(
                    mono(textfit::fit_owned(
                        format!("{}#{}", p.repo, p.number),
                        inner_w,
                        size::SMALL,
                    ))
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
                        fact(
                            "Author",
                            fitted(&p.author, inner_w - layout::LEAD * 1.5, size::SMALL).into()
                        ),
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
            for l in x.labels.iter().take(3) {
                labels = labels.push(chip(
                    textfit::fit(
                        l,
                        inner_w / 3.0 - space::LG,
                        size::CAPTION,
                        textfit::SANS_EM,
                    ),
                    label_color(l),
                ));
            }
            c = c
                .push(small_caps("ISSUE"))
                .push(
                    text(decode(&x.title))
                        .size(size::TITLE)
                        .font(theme::SANS_BOLD),
                )
                .push(
                    mono(textfit::fit_owned(
                        format!("{}#{}", x.repo, x.number),
                        inner_w,
                        size::SMALL,
                    ))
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
            .spacing(space::SM)
            .wrap(),
        )
        // Fix hands the item to the user's agent (it replaces "Let AI fix it").
        .push(fix_primary(fix_msg(app, s)))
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
        container(
            scrollable(c.padding(space::XL))
                .style(theme::scrollbar)
                .height(Length::Shrink),
        )
        .width(Length::Fixed(w))
        .style(theme::card)
        .into(),
    )
}

/// No shell header: the page draws its own so the list can fill the height
/// and scroll by itself (the shell's header layout scrolls the whole page).
pub fn header(_: &App) -> Option<super::page::Header<'_>> {
    None
}

fn stats(app: &App) -> Element<'_, Message> {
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
    let head = super::shell::page_header(super::page::Header {
        title: "GitHub",
        subtitle: "Pull requests and issues".into(),
        actions: Some(stats(app)),
    });
    let body = iced::widget::responsive(move |size| {
        // Narrow windows: a slimmer detail panel so the list keeps room.
        let det_w = (size.width * 0.36).clamp(layout::DETAIL_W - 2.0 * space::XL, layout::DETAIL_W);
        let mut r = row![list(app)].spacing(space::LG).height(Length::Fill);
        if let Some(det) = detail(app, det_w) {
            r = r.push(det);
        } else if !tab_items(app, app.gh_tab).is_empty() {
            r = r.push(
                container(
                    column![
                        small_caps("NOTHING SELECTED"),
                        muted("Pick a row to see checks, review state and actions."),
                        row![
                            super::widgets::keys("j"),
                            super::widgets::keys("k"),
                            muted("move"),
                            super::widgets::keys("↵"),
                            muted("open"),
                        ]
                        .spacing(space::SM)
                        .align_y(Alignment::Center),
                    ]
                    .spacing(space::MD),
                )
                .padding(space::XL)
                .width(Length::Fixed(det_w))
                .style(theme::inset),
            );
        }
        r.into()
    });
    container(
        column![head, tabs(app), body]
            .spacing(space::XL)
            .height(Length::Fill)
            .max_width(layout::CONTENT_MAX),
    )
    .padding([space::XXL, space::XXL + space::SM])
    .center_x(Length::Fill)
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

    #[test]
    fn fix_ref_round_trips_wire_kinds() {
        assert_eq!(DoKind::Pr.wire(), "pr");
        assert_eq!(DoKind::Issue.wire(), "issue");
        assert_eq!(
            fix_ref(DoKind::Pr, "example/daily#42".into()),
            Some(ItemRef::PullRequest("example/daily#42".into()))
        );
        assert_eq!(
            fix_ref(DoKind::Issue, "example/daily#40".into()),
            Some(ItemRef::Issue("example/daily#40".into()))
        );
        assert_eq!(fix_ref(DoKind::Mail, "m".into()), None);
    }

    #[test]
    fn fix_msg_targets_rows_outside_do_next() {
        let app = super::super::snap::demo_app(daily_core::fixtures::snapshot());
        // A PR the ranking skips (own PR, CI not failing) still gets Fix.
        let i = app
            .snap
            .pull_requests
            .iter()
            .position(|p| p.role == PrRole::Authored && p.ci != CiState::Failing)
            .unwrap_or(0) as u32;
        let id = app.snap.pull_requests[i as usize].id.clone();
        let Some(Message::Fix(kind, got)) = fix_msg(&app, Sel::Pr(i)) else {
            panic!("no Fix message for a PR row");
        };
        assert_eq!((kind, got.as_str()), (DoKind::Pr, id.as_str()));
        assert_eq!(app.resolve(&fix_ref(kind, got).unwrap()), Some(Sel::Pr(i)));

        let Some(Message::Fix(kind, got)) = fix_msg(&app, Sel::Issue(0)) else {
            panic!("no Fix message for an issue row");
        };
        assert_eq!(kind, DoKind::Issue);
        assert_eq!(got, app.snap.issues[0].id);
        assert!(fix_msg(&app, Sel::Issue(99)).is_none());
    }

    #[test]
    fn row_geometry_keeps_room_for_fix() {
        // Narrowest list still leaves a usable title column next to Fix.
        let narrow = Geo::new(520.0);
        assert!(!narrow.fix, "narrow rows leave Fix to the detail panel");
        assert!(narrow.title_w >= 300.0);
        let wide = Geo::new(900.0);
        assert!(wide.ci_text && wide.fix);
        assert!(wide.title_w + ROW_FIXED + CI_W + FIX_W + 2.0 * space::MD <= 900.5);
        assert!(wide.title_w >= 300.0);
    }
}
