//! Command palette (⌘K, `/`): a centered glass panel with a glowing input.
//! Fuzzy results (computed once per keystroke in `update`, never in `view`)
//! are grouped: Go to, Actions, Mail, Events, PRs & issues. ↑/↓ move, ↵ runs,
//! ⌘↵ copies a PR/issue link. Also the "?" shortcut overlay.

use super::derived::{Entry, Group, Target};
use super::fuzzy;
use super::keys::HELP;
use super::widgets::{keys, mono, muted};
use super::{App, Message};
use crate::theme::{self, color, layout, overlay, radius, size, space};
use iced::widget::text::Span;
use iced::widget::{Column, button, column, container, rich_text, row, text, text_input};
use iced::{Alignment, Color, Element, Font, Length};

pub const INPUT_ID: &str = "palette-input";

fn verb(t: Target) -> &'static str {
    match t {
        Target::Page(_) => "Go",
        Target::Refresh | Target::Help | Target::Ai | Target::ReduceMotion => "Run",
        Target::RawSources => "Open",
        Target::Mail(_)
        | Target::Event(_)
        | Target::Pr(_)
        | Target::Issue(_)
        | Target::Arc(_)
        | Target::Matter(_) => "Open",
    }
}

/// Leading glyph and accent per result kind.
fn glyph(e: &Entry) -> (&'static str, Color) {
    match (e.group, e.target) {
        (_, Target::Ai) => ("✦", color::MAGENTA),
        (_, Target::Refresh) => ("↻", color::CYAN),
        (_, Target::Help) => ("?", color::TEXT_MUTED),
        (Group::Matters, _) => ("◉", color::MAGENTA),
        (Group::GoTo, _) => ("→", color::CYAN),
        (Group::Mail, _) => ("@", color::MAGENTA),
        (Group::Calendar, _) => ("◆", color::VIOLET),
        (Group::Arc, _) => ("◭", color::MINT),
        (Group::Github, _) | (Group::Actions, _) => ("#", color::CYAN),
    }
}

/// `s` split into spans, with the fuzzy-matched characters lit in cyan;
/// one line, ending in "…" when it does not fit the row.
fn highlighted<'a>(s: &'a str, query: &str, base: Color, size_px: f32) -> Element<'a, Message> {
    let q = query.trim().to_lowercase();
    let hits = if q.is_empty() {
        Vec::new()
    } else {
        fuzzy::positions(&q, s)
    };
    container(
        iced::widget::responsive(move |area| {
            let max = super::widgets::chars_for(area.width, size_px, false);
            let shown = super::widgets::ellipsize(s, max);
            let shown: &str = &shown;
            let mut spans: Vec<Span<'a, (), Font>> = Vec::with_capacity(hits.len() * 2 + 1);
            let mut run_start = 0usize;
            let mut run_lit = false;
            for (ci, (bi, _)) in shown.char_indices().enumerate() {
                let lit = hits.contains(&ci);
                if lit != run_lit && bi > run_start {
                    spans.push(span_of(shown[run_start..bi].to_owned(), run_lit, base));
                    run_start = bi;
                }
                run_lit = lit;
            }
            if run_start < shown.len() {
                spans.push(span_of(shown[run_start..].to_owned(), run_lit, base));
            }
            rich_text(spans)
                .size(size_px)
                .wrapping(text::Wrapping::None)
                .into()
        })
        .height(Length::Fixed((size_px * super::widgets::LINE).ceil())),
    )
    .width(Length::Fill)
    .clip(true)
    .into()
}

fn span_of<'a>(s: String, lit: bool, base: Color) -> Span<'a, (), Font> {
    let sp = Span::new(s);
    if lit {
        sp.color(color::CYAN).font(theme::SANS_BOLD)
    } else {
        sp.color(base)
    }
}

pub fn view(app: &App) -> Element<'_, Message> {
    let count = app.results.len();
    let input = container(
        row![
            mono("›")
                .size(size::TITLE)
                .font(theme::MONO_BOLD)
                .color(color::MAGENTA),
            text_input(
                "Search matters, mail, events, PRs or type a command…",
                &app.query
            )
            .id(INPUT_ID)
            .on_input(Message::PaletteQuery)
            .on_submit(Message::PaletteSubmit)
            .size(size::TITLE)
            .padding([space::SM, 0.0])
            .style(theme::input_bare),
            mono(if app.query.trim().is_empty() {
                String::new()
            } else {
                format!("{count}")
            })
            .size(size::SMALL)
            .color(color::CYAN),
            keys("esc"),
        ]
        .spacing(space::MD)
        .align_y(Alignment::Center),
    )
    .padding([space::XS, space::LG])
    .style(theme::input_glow);

    let mut list = Column::new().spacing(space::XXS);
    let mut last_group: Option<Group> = None;
    for (pos, &i) in app.results.iter().take(layout::PALETTE_ROWS).enumerate() {
        let e = &app.derived.palette[i as usize];
        if last_group != Some(e.group) {
            last_group = Some(e.group);
            list = list.push(
                container(
                    text(e.group.label())
                        .size(size::CAPTION)
                        .font(theme::SANS_SEMIBOLD)
                        .color(color::TEXT_MUTED),
                )
                .padding(iced::Padding {
                    top: if pos == 0 { space::XS } else { space::MD },
                    bottom: space::XS,
                    left: space::MD,
                    right: space::MD,
                }),
            );
        }
        list = list.push(result_row(app, e, pos));
    }
    if app.results.is_empty() {
        list = list.push(
            container(
                column![
                    text("No matches")
                        .size(size::BODY)
                        .font(theme::SANS_SEMIBOLD),
                    muted("Try fewer letters, a sender, a repo or a PR number."),
                ]
                .spacing(space::XS)
                .align_x(Alignment::Center),
            )
            .center_x(Length::Fill)
            .padding(space::XL),
        );
    }

    let footer = row![
        keys("↑ ↓"),
        muted("move"),
        keys("↵"),
        muted("open"),
        keys("⌘ ↵"),
        muted("copy link"),
        iced::widget::space::horizontal(),
        mono(format!(
            "{}/{}",
            count.min(layout::PALETTE_ROWS),
            app.derived.palette.len()
        ))
        .size(size::CAPTION)
        .color(color::TEXT_MUTED),
    ]
    .spacing(space::SM)
    .align_y(Alignment::Center)
    .padding([space::SM, space::LG]);

    let body = column![
        container(input).padding(space::MD),
        container(list).padding([0.0, space::SM]),
        container(iced::widget::space())
            .height(Length::Fixed(overlay::RULE))
            .width(Length::Fill)
            .style(theme::section_rule),
        footer,
    ]
    .spacing(space::XS);

    container(
        container(body)
            .width(Length::Fill)
            .style(theme::glass(radius::LG)),
    )
    .padding(overlay::EDGE_W)
    .width(Length::Fixed(overlay::PALETTE_W))
    .style(theme::gradient_edge(radius::LG, true))
    .into()
}

fn result_row<'a>(app: &'a App, e: &'a Entry, pos: usize) -> Element<'a, Message> {
    let selected = pos == app.palette_sel;
    let (g, gc) = glyph(e);
    let icon = container(mono(g).size(size::SMALL).color(gc))
        .center_x(Length::Fixed(overlay::ICON_W))
        .center_y(Length::Fixed(overlay::ICON_W))
        .style(theme::pill(gc));
    let mut main = column![highlighted(&e.title, &app.query, color::TEXT, size::BODY)]
        .spacing(space::XXS)
        .width(Length::Fill);
    if !e.sub.is_empty() {
        main = main.push(highlighted(
            &e.sub,
            &app.query,
            color::TEXT_MUTED,
            size::SMALL,
        ));
    }
    let hint: Element<'a, Message> = if selected {
        row![
            text(verb(e.target))
                .size(size::CAPTION)
                .font(theme::SANS_SEMIBOLD)
                .color(color::CYAN),
            keys("↵")
        ]
        .spacing(space::XS)
        .align_y(Alignment::Center)
        .into()
    } else if !e.keys.is_empty() {
        keys(e.keys)
    } else {
        iced::widget::space().into()
    };
    button(
        row![icon, main, hint]
            .spacing(space::MD)
            .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([space::SM, space::MD])
    .style(theme::row_item(selected))
    .on_press(Message::PaletteRun(pos))
    .into()
}

pub fn help<'a>() -> Element<'a, Message> {
    let mut c = column![
        row![
            text("Keyboard shortcuts")
                .size(size::TITLE)
                .font(theme::SANS_BOLD),
            iced::widget::space::horizontal(),
            keys("esc")
        ]
        .align_y(Alignment::Center)
    ]
    .spacing(space::LG);
    for (group, items) in HELP {
        let mut g = column![
            text(*group)
                .size(size::CAPTION)
                .font(theme::SANS_SEMIBOLD)
                .color(color::TEXT_MUTED)
        ]
        .spacing(space::XS);
        for (k, label) in items.iter() {
            g = g.push(
                row![text(*label).size(size::BODY).width(Length::Fill), keys(k)]
                    .align_y(Alignment::Center),
            );
        }
        c = c.push(g);
    }
    container(
        container(c)
            .padding(space::XL)
            .width(Length::Fill)
            .style(theme::glass(radius::LG)),
    )
    .padding(overlay::EDGE_W)
    .width(Length::Fixed(layout::HELP_W))
    .style(theme::gradient_edge(radius::LG, true))
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlight_builds_for_unicode() {
        let _ = highlighted("Über – roadmap ✦", "road", color::TEXT, size::BODY);
        let _ = highlighted("plain", "", color::TEXT, size::BODY);
    }
}
