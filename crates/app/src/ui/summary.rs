//! The summary box at the top of every Act / chat view (v0.8.1): what you
//! are acting on, built locally from data already pushed (no agent call).
//!
//! A matter shows its title, status line, state, blocking / waiting on / due
//! when present, its steps (done ones struck) and source chips. An item shows
//! its kind, title and one context line. Both show the latest reply or
//! proposal from the agent when there is one. Expanded while the thread is
//! empty; collapsed by default once it has content ("Show summary").

use super::fix::{self, Kind, State};
use super::sources::Ref;
use super::widgets::{faint, muted};
use super::{App, Message};
use crate::theme::{self, color, layout, size, space};
use crate::ui::widgets::text;
use iced::widget::{Column, Row, button, column, container, mouse_area, row, scrollable};
use iced::{Alignment, Element, Length};

/// Longest title in the input placeholder before it is ellipsized.
pub const PLACEHOLDER_TITLE: usize = 48;
/// "Latest from your agent": about two lines of the panel.
pub const LATEST_CHARS: usize = 160;

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub text: String,
    pub done: bool,
}

/// Everything the box shows, already as display text.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Summary {
    /// "MATTER · WAITING", "MAIL", "EVENT".
    pub kind: String,
    pub title: String,
    /// The matter's status line, or an item's context line (sender, time).
    pub status: Option<String>,
    /// "Blocking: …", "Waiting on: …", "Due …" (only those present).
    pub facts: Vec<String>,
    pub steps: Vec<Step>,
    pub sources: Vec<Ref>,
    /// The latest reply or proposal from the agent, as written (markdown by
    /// default; shown as a short formatted excerpt).
    pub latest: Option<String>,
    /// How `latest` reads (markdown unless the agent said otherwise).
    pub latest_format: super::rich::Format,
}

/// "What should I do about <title>?", the title ellipsized when long.
pub fn placeholder(title: &str) -> String {
    let t = title.trim();
    if t.is_empty() {
        return "What should I do about this?".into();
    }
    format!(
        "What should I do about {}?",
        super::widgets::ellipsize(t, PLACEHOLDER_TITLE)
    )
}

/// The agent's own text, kept as written (it is formatted when shown).
fn raw(s: &str) -> Option<String> {
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_owned())
}

fn short(s: &str) -> Option<String> {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    (!s.is_empty()).then(|| super::widgets::ellipsize(&s, LATEST_CHARS).into_owned())
}

/// What the agent last said or proposed in a live request, if settled.
fn latest_of(fixes: &fix::Fixes, f: &fix::Fix) -> Option<(String, super::rich::Format)> {
    match &f.state {
        State::Proposal { summary, actions } => raw(summary)
            .map(|s| (s, fixes.format_of(&f.request_id)))
            .or_else(|| {
                actions
                    .first()
                    .and_then(|a| short(&format!("Proposed: {}", a.label)))
                    .map(|s| (s, super::rich::Format::Text))
            }),
        _ => None,
    }
}

/// The matter's summary; `None` when it is no longer in the snapshot.
pub fn for_matter(app: &App, matter_id: &str) -> Option<Summary> {
    let m = app.snap.matters.iter().find(|m| m.id == matter_id)?;
    let mut facts = Vec::new();
    let mut push = |k: &str, v: &Option<String>| {
        if let Some(v) = v.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
            facts.push(format!("{k}: {v}"));
        }
    };
    push("Blocking", &m.blocking);
    push("Waiting on", &m.waiting_on);
    if let Some(d) = m.due {
        facts.push(super::ongoing::due_label(d, app.now));
    }
    let steps = (0..m.next_steps.len())
        .map(|i| Step {
            text: m.next_steps[i].text.clone(),
            done: super::ongoing::step_done(app, m, i),
        })
        .collect();
    // Newest first: this session's requests, then the stored thread, then a
    // proposal the agent pushed on the matter itself.
    let live = app
        .fixes
        .list
        .iter()
        .rev()
        .filter(|f| f.target.kind == Kind::Matter && f.target.id == m.id)
        .find_map(|f| latest_of(&app.fixes, f));
    let stored = || {
        app.chat
            .as_ref()
            .filter(|c| c.matter_id == m.id)
            .and_then(|c| {
                c.history
                    .iter()
                    .rev()
                    .find(|t| t.role == super::chat::Role::Agent)
            })
            .and_then(|t| raw(&t.text).map(|s| (s, t.format)))
    };
    let pushed = || {
        m.actions
            .iter()
            .find(|a| a.status == daily_core::ActionStatus::Proposed)
            .and_then(|a| short(&format!("Proposed: {}", a.label)))
            .map(|s| (s, super::rich::Format::Text))
    };
    let latest = live.or_else(stored).or_else(pushed);
    Some(Summary {
        kind: format!("MATTER · {}", super::ongoing::state_label(m.state)),
        title: daily_core::text::decode_entities(&m.title).into_owned(),
        status: short(&m.status)
            .map(|_| daily_core::text::decode_entities(m.status.trim()).into_owned()),
        facts,
        steps,
        sources: super::sources::refs_of(&m.sources),
        latest: latest.as_ref().map(|l| l.0.clone()),
        latest_format: latest.map(|l| l.1).unwrap_or_default(),
    })
}

/// An item's summary: kind, title, its context line, and the latest
/// proposal of an Act on it (index into `App::fixes`).
pub fn for_item(app: &App, kind: &str, title: &str, sub: &str, fix: Option<usize>) -> Summary {
    let latest = fix
        .and_then(|i| app.fixes.list.get(i))
        .and_then(|f| latest_of(&app.fixes, f));
    Summary {
        kind: kind.to_owned(),
        title: title.to_owned(),
        status: short(sub),
        latest: latest.as_ref().map(|l| l.0.clone()),
        latest_format: latest.map(|l| l.1).unwrap_or_default(),
        ..Default::default()
    }
}

/// The box shows expanded: as chosen, else while the thread is empty.
pub fn expanded(choice: Option<bool>, thread_empty: bool) -> bool {
    choice.unwrap_or(thread_empty)
}

/// The title on the collapsed summary row: one line, cut with "…" to the
/// width the row leaves it ([`crate::theme::chat_style::header_title_w`]).
pub fn row_title(title: &str) -> String {
    let t = title.split_whitespace().collect::<Vec<_>>().join(" ");
    super::textfit::fit(
        &t,
        crate::theme::chat_style::header_title_w(),
        size::SMALL.get(),
        super::textfit::SANS_EM,
    )
    .into_owned()
}

fn toggle<'a>(open: bool) -> Element<'a, Message> {
    button(
        text(if open { "Hide summary" } else { "Show summary" })
            .size(size::SMALL)
            .color(color::TEXT_MUTED),
    )
    .padding(0)
    .style(theme::button_link)
    .on_press(Message::ToggleSummary)
    .into()
}

/// What "Latest from your agent" shows: the excerpt, or the whole text.
#[derive(Debug, PartialEq)]
pub struct Latest {
    pub blocks: Vec<super::rich::Block>,
    /// There is more than the excerpt: offer "Show more" / "Show less".
    pub more: bool,
}

pub fn latest_blocks(l: &str, format: super::rich::Format, open: bool) -> Latest {
    let full = super::rich::parse(l, format);
    let short = super::rich::excerpt(&full, LATEST_CHARS);
    let more = short != full;
    Latest {
        blocks: if open && more { full } else { short },
        more,
    }
}

fn latest<'a>(l: &str, format: super::rich::Format, open: bool) -> Element<'a, Message> {
    let shown = latest_blocks(l, format, open);
    let body = super::rich::view(&shown.blocks, size::SMALL.get(), color::TEXT.get());
    let mut head = row![
        faint("Latest from your agent")
            .size(size::SMALL)
            .width(Length::Fill)
    ]
    .align_y(Alignment::Center);
    if !shown.more {
        return column![head, body].spacing(space::XXS).into();
    }
    head = head.push(
        button(
            text(if open { "Show less" } else { "Show more" })
                .size(size::SMALL)
                .color(color::TEXT_MUTED),
        )
        .padding(0)
        .style(theme::button_link)
        .on_press(Message::ToggleLatest),
    );
    let body: Element<'a, Message> = if open {
        // Long text scrolls inside the box; the box stays put.
        container(
            scrollable(container(body).padding(iced::Padding::ZERO.right(space::MD)))
                .style(theme::scrollbar),
        )
        .max_height(layout::LATEST_MAX)
        .into()
    } else {
        // The excerpt itself opens the whole text.
        mouse_area(body)
            .on_press(Message::ToggleLatest)
            .interaction(iced::mouse::Interaction::Pointer)
            .into()
    };
    column![head, body].spacing(space::XXS).into()
}

fn chip<'a>(app: &App, r: &Ref) -> Element<'a, Message> {
    let mut c = row![].spacing(space::XS).align_y(Alignment::Center);
    if let Some(d) = super::sources::source_of(app, r) {
        c = c.push(super::icons::icon(d.icon, color::TEXT_MUTED.get()));
    }
    c = c.push(
        text(super::widgets::ellipsize(&r.label, 40).into_owned())
            .size(size::SMALL)
            .color(color::TEXT_MUTED)
            .wrapping(text::Wrapping::None),
    );
    container(c)
        .padding([space::XXS, space::SM])
        .style(theme::pill(color::TEXT_MUTED.get()))
        .into()
}

/// The box. `collapsible`: the thread has content, so it can fold away.
/// `latest_open`: the agent's latest text is shown whole, not as an excerpt.
pub fn view<'a>(
    app: &App,
    s: &Summary,
    open: bool,
    collapsible: bool,
    latest_open: bool,
) -> Element<'a, Message> {
    let head = {
        let mut r = row![
            text(s.kind.clone())
                .size(size::SMALL)
                .font(theme::SANS_SEMIBOLD)
                .color(color::TEXT_MUTED)
                .width(Length::Fill)
        ]
        .align_y(Alignment::Center);
        if collapsible {
            r = r.push(toggle(open));
        }
        r
    };
    if !open {
        // The title takes the rest of the row on one line, cut with "…" to
        // fit and clipped; the toggle keeps its own width, never overlapped.
        let body = row![
            container(
                text(row_title(&s.title))
                    .size(size::SMALL)
                    .wrapping(text::Wrapping::None),
            )
            .width(Length::Fill)
            .clip(true),
            toggle(false),
        ]
        .spacing(space::MD)
        .align_y(Alignment::Center);
        return container(body)
            .padding([space::SM, space::MD])
            .width(Length::Fill)
            .style(theme::inset)
            .into();
    }
    let mut c = Column::new().spacing(space::SM).push(head).push(
        text(s.title.clone())
            .size(size::BODY)
            .font(theme::SANS_SEMIBOLD)
            .wrapping(text::Wrapping::WordOrGlyph),
    );
    if let Some(st) = &s.status {
        c = c.push(
            muted(st.clone())
                .size(size::SMALL)
                .wrapping(text::Wrapping::WordOrGlyph),
        );
    }
    if !s.facts.is_empty() {
        c = c.push(faint(s.facts.join(" · ")).size(size::SMALL));
    }
    if !s.steps.is_empty() {
        let mut steps = Column::new().spacing(space::XXS);
        for st in &s.steps {
            let tone = if st.done {
                color::TEXT_FAINT
            } else {
                color::TEXT
            };
            steps = steps.push(
                row![
                    container(if st.done {
                        text("✓").size(size::SMALL).color(color::TEXT_ON_ACCENT)
                    } else {
                        text("")
                    })
                    .center_x(Length::Fixed(layout::CHECK))
                    .center_y(Length::Fixed(layout::CHECK))
                    .style(theme::checkbox(st.done)),
                    super::anim::strike(
                        text(st.text.clone())
                            .size(size::SMALL)
                            .color(tone)
                            .wrapping(text::Wrapping::WordOrGlyph),
                        if st.done { 1.0 } else { 0.0 },
                        color::TEXT_FAINT.get()
                    ),
                ]
                .spacing(space::SM)
                .align_y(Alignment::Center),
            );
        }
        c = c.push(
            column![faint(super::names::steps()).size(size::SMALL), steps].spacing(space::XS),
        );
    }
    if !s.sources.is_empty() {
        let mut chips = Row::new().spacing(space::XS);
        for r in &s.sources {
            chips = chips.push(chip(app, r));
        }
        c = c.push(chips.wrap().vertical_spacing(space::XS));
    }
    if let Some(l) = &s.latest {
        c = c.push(latest(l, s.latest_format, latest_open));
    }
    container(c)
        .padding(space::MD)
        .width(Length::Fill)
        .style(theme::inset)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// v0.10.4: the collapsed summary row's title is one line that fits the
    /// width the row leaves it next to "Show summary", in both looks.
    #[test]
    fn row_title_fits_beside_the_toggle() {
        let long = "Some Company: several questions about the customer contract before \
                    the meeting";
        for k in [crate::theme::Kind::Classic, crate::theme::Kind::Quest] {
            crate::theme::set_kind(k);
            let t = row_title(long);
            assert!(t.starts_with("Some Company: several"), "{t}");
            assert!(t.ends_with('…'), "{t}");
            assert!(!t.contains('\n'));
            let w = t.chars().count() as f32 * size::SMALL.get() * super::super::textfit::SANS_EM;
            assert!(
                w <= crate::theme::chat_style::header_title_w() + size::SMALL.get(),
                "{t}"
            );
            assert_eq!(row_title("  Harbor   Street "), "Harbor Street");
        }
        crate::theme::set_kind(crate::theme::Kind::Classic);
    }

    #[test]
    fn placeholder_is_contextual_and_short() {
        assert_eq!(
            placeholder("Harbor Street grid"),
            "What should I do about Harbor Street grid?"
        );
        let long = placeholder(&"Northwind pilot contract ".repeat(5));
        assert!(long.ends_with("…?"), "{long}");
        assert!(long.chars().count() <= "What should I do about ?".len() + PLACEHOLDER_TITLE + 1);
        assert_eq!(placeholder("  "), "What should I do about this?");
    }

    use crate::ui::{chat, demo, snap::demo_app};
    use std::time::Instant;

    fn live(id: &str, kind: Kind, target: &str, state: State) -> fix::Fix {
        fix::Fix {
            request_id: id.into(),
            target: fix::Target {
                kind,
                id: target.into(),
            },
            title: "t".into(),
            prompt: Some("Chase the offer".into()),
            label: "ACT",
            step_id: None,
            step_ids: Vec::new(),
            since: Instant::now(),
            state,
        }
    }

    /// The demo app with a matter's chat open; the matter has no actions.
    fn with_chat(mi: usize) -> (App, String) {
        let mut app = demo_app(demo::snapshot());
        app.snap.matters[mi].actions.clear();
        let m = &app.snap.matters[mi];
        let id = m.id.clone();
        app.chat = Some(chat::Chat::open(id.clone(), m.title.clone()));
        if let Some(c) = app.chat.as_mut() {
            c.history.clear();
        }
        (app, id)
    }

    #[test]
    fn empty_thread_shows_the_full_summary_and_a_contextual_placeholder() {
        let (app, id) = with_chat(0);
        let c = app.chat.as_ref().unwrap();
        assert!(chat::thread_empty(&app, c));
        assert!(expanded(c.summary_open, chat::thread_empty(&app, c)));
        let s = for_matter(&app, &id).unwrap();
        let m = &app.snap.matters[0];
        assert!(s.kind.starts_with("MATTER · "));
        assert_eq!(s.title, m.title);
        assert!(s.status.is_some());
        assert_eq!(s.steps.len(), m.next_steps.len());
        assert_eq!(s.sources.len(), m.sources.len());
        assert_eq!(
            placeholder(&c.title),
            format!("What should I do about {}?", m.title)
        );
    }

    #[test]
    fn a_matter_without_steps_has_no_steps_section() {
        let (mut app, id) = with_chat(0);
        app.snap.matters[0].next_steps.clear();
        app.snap.matters[0].blocking = None;
        app.snap.matters[0].waiting_on = Some("  ".into());
        app.snap.matters[0].due = None;
        let s = for_matter(&app, &id).unwrap();
        assert!(s.steps.is_empty());
        assert!(
            s.facts.is_empty(),
            "blank values add nothing: {:?}",
            s.facts
        );
        // Done steps stay listed, marked done (the user's tick wins).
        let (mut app, id) = with_chat(0);
        let sid = app.snap.matters[0].next_steps[0].id.clone();
        app.step_overrides.insert((id.clone(), sid), true);
        assert!(for_matter(&app, &id).unwrap().steps[0].done);
    }

    #[test]
    fn item_variant_shows_kind_title_context_and_proposal() {
        let mut app = demo_app(demo::snapshot());
        let s = for_item(&app, "MAIL", "Invoice 1042", "Example Person · 09:12", None);
        assert_eq!(
            (s.kind.as_str(), s.title.as_str()),
            ("MAIL", "Invoice 1042")
        );
        assert_eq!(s.status.as_deref(), Some("Example Person · 09:12"));
        assert!(s.steps.is_empty() && s.sources.is_empty() && s.latest.is_none());
        app.fixes.list.push(live(
            "r1",
            Kind::Mail,
            "mail-1",
            State::Proposal {
                summary: "Pay it this week; the amount matches the order.".into(),
                actions: Vec::new(),
            },
        ));
        let s = for_item(&app, "MAIL", "Invoice 1042", "x", Some(0));
        assert_eq!(
            s.latest.as_deref(),
            Some("Pay it this week; the amount matches the order.")
        );
    }

    #[test]
    fn summary_collapses_once_the_thread_has_content_and_toggles() {
        let (mut app, id) = with_chat(0);
        app.fixes
            .list
            .push(live("r1", Kind::Matter, &id, State::Pending));
        let c = app.chat.as_ref().unwrap();
        assert!(!chat::thread_empty(&app, c));
        assert!(!expanded(c.summary_open, false), "collapsed by default");
        let _ = app.update(Message::ToggleSummary);
        assert_eq!(app.chat.as_ref().unwrap().summary_open, Some(true));
        let _ = app.update(Message::ToggleSummary);
        assert_eq!(app.chat.as_ref().unwrap().summary_open, Some(false));
    }

    #[test]
    fn latest_agent_reply_or_proposal_is_shown() {
        let (mut app, id) = with_chat(0);
        assert_eq!(for_matter(&app, &id).unwrap().latest, None);
        // A stored agent turn.
        app.chat.as_mut().unwrap().history.push(chat::Turn {
            format: super::super::rich::Format::Text,
            role: chat::Role::Agent,
            text: "I asked the grid operator for a date.".into(),
            ts: chrono::Utc::now(),
            request_id: "r0".into(),
        });
        assert_eq!(
            for_matter(&app, &id).unwrap().latest.as_deref(),
            Some("I asked the grid operator for a date.")
        );
        // ...in the turn's own format.
        assert_eq!(
            for_matter(&app, &id).unwrap().latest_format,
            super::super::rich::Format::Text
        );
        // A live proposal is newer and wins; a long one is shortened.
        app.fixes.list.push(live(
            "r1",
            Kind::Matter,
            &id,
            State::Proposal {
                summary: "word ".repeat(80),
                actions: Vec::new(),
            },
        ));
        let l = for_matter(&app, &id).unwrap().latest.unwrap();
        assert_eq!(l, "word ".repeat(80).trim());
        let shown = super::super::rich::plain(&super::super::rich::excerpt(
            &super::super::rich::parse(&l, super::super::rich::Format::Markdown),
            LATEST_CHARS,
        ));
        assert!(shown.ends_with('…') && shown.chars().count() <= LATEST_CHARS);
    }

    #[test]
    fn expanded_follows_the_thread_unless_chosen() {
        assert!(expanded(None, true));
        assert!(!expanded(None, false));
        assert!(expanded(Some(true), false));
        assert!(!expanded(Some(false), true));
    }

    #[test]
    fn result_format_is_kept_per_request() {
        let mut app = demo_app(demo::snapshot());
        assert_eq!(app.fixes.format_of("r9"), fix::MessageFormat::Markdown);
        app.fixes.apply(fix::Update {
            format: fix::MessageFormat::Html,
            request_id: "r9".into(),
            working: false,
            failed: None,
            summary: Some("<p>x</p>".into()),
            actions: Vec::new(),
        });
        assert_eq!(app.fixes.format_of("r9"), fix::MessageFormat::Html);
    }

    #[test]
    fn long_latest_is_cut_with_show_more_and_toggles() {
        let long = format!(
            "**Short version:** accepted.\n\n{}\n\n- send rev C\n- book the survey next week",
            "The operator usually answers within five working days. ".repeat(4)
        );
        let fmt = super::super::rich::Format::Markdown;
        let full = super::super::rich::parse(&long, fmt);
        // Collapsed: an excerpt, with more to show.
        let cut = latest_blocks(&long, fmt, false);
        assert!(cut.more);
        let shown = super::super::rich::plain(&cut.blocks);
        assert!(
            shown.ends_with('…') && shown.chars().count() <= LATEST_CHARS + 2,
            "{shown}"
        );
        // Expanded: the whole text, formatted (the list is a list).
        let open = latest_blocks(&long, fmt, true);
        assert_eq!(open.blocks, full);
        assert!(
            open.blocks
                .iter()
                .any(|b| matches!(b, super::super::rich::Block::List { .. }))
        );
        // Short text has nothing more to show.
        let short = latest_blocks("Sent the diagram.", fmt, false);
        assert!(!short.more);

        // The toggle: per open chat, back and forth.
        let (mut app, _) = with_chat(1);
        assert!(!app.chat.as_ref().unwrap().latest_open);
        let _ = app.update(Message::ToggleLatest);
        assert!(app.chat.as_ref().unwrap().latest_open);
        let _ = app.update(Message::ToggleLatest);
        assert!(!app.chat.as_ref().unwrap().latest_open);
    }
}
