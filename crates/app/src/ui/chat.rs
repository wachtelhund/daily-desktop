//! Act on a matter: a chat thread that keeps the matter's context (v0.5.2).
//!
//! The conversation is the matter's stored turns (dd-link's thread store,
//! earlier sessions) followed by this session's Act and "Do it for me"
//! requests on the matter. Live requests render with their proposal inline
//! (Approve / Approve & send / Dismiss as on the Fix card); stored turns are
//! plain text. You just type the next message: there is no "Run again" or
//! "New instruction" here.

use super::fix::{self, Fixes, Kind, State};
use super::widgets::{faint, keys, muted};
use super::{App, Message};
use crate::theme::{chat_style, color, radius, size, space};
use crate::ui::widgets::text;
use chrono::{DateTime, Local};
use iced::widget::{Column, Space, button, column, container, row, scrollable, text_editor};
use iced::{Alignment, Background, Element, Length, Theme, keyboard};

pub const INPUT_ID: &str = "act-chat-input";
pub const SCROLL_ID: &str = "act-chat-scroll";

pub use daily_core::matters::{Turn, TurnRole as Role};

/// The open chat: which matter, its stored history, the message being typed.
#[derive(Debug)]
pub struct Chat {
    pub matter_id: String,
    pub title: String,
    pub content: text_editor::Content,
    pub history: Vec<Turn>,
    /// "Decisions & facts" for the matter.
    pub memory: super::memory::Panel,
    /// The summary box: shown / hidden by the user (`None`: by the thread).
    pub summary_open: Option<bool>,
    /// "Latest from your agent" shown whole (not the excerpt).
    pub latest_open: bool,
}

impl Chat {
    pub fn open(matter_id: String, title: String) -> Self {
        let history = history(&matter_id);
        let memory = super::memory::Panel::open(&matter_id);
        Self {
            memory,
            matter_id,
            title,
            content: text_editor::Content::new(),
            history,
            summary_open: None,
            latest_open: false,
        }
    }

    pub fn target(&self) -> fix::Target {
        fix::Target {
            kind: Kind::Matter,
            id: self.matter_id.clone(),
        }
    }
}

/// The matter's stored turns, oldest first (dd-link's thread store).
pub fn history(matter_id: &str) -> Vec<Turn> {
    crate::agent::thread(matter_id)
}

#[derive(Debug, Clone)]
pub enum Msg {
    Edit(text_editor::Action),
    Send,
    /// The "Decisions & facts" section.
    Memory(super::memory::Msg),
}

/// One row of the conversation, oldest first.
enum Entry<'a> {
    Stored(&'a Turn),
    /// A request made this session (index into `Fixes::list`).
    Live(usize),
}

fn is_turn(f: &fix::Fix, matter_id: &str) -> bool {
    f.target.kind == Kind::Matter
        && f.target.id == matter_id
        && matches!(f.label, "ACT" | "DO IT FOR ME" | fix::READY)
}

fn entries<'a>(fixes: &'a Fixes, c: &'a Chat) -> Vec<Entry<'a>> {
    let live: Vec<usize> = (0..fixes.list.len())
        .filter(|&i| is_turn(&fixes.list[i], &c.matter_id))
        .collect();
    // A stored turn for a request that is live here renders live (statuses move).
    let mut v: Vec<Entry<'a>> = c
        .history
        .iter()
        .filter(|t| {
            !live
                .iter()
                .any(|&i| fixes.list[i].request_id == t.request_id)
        })
        .map(Entry::Stored)
        .collect();
    v.extend(live.into_iter().map(Entry::Live));
    v
}

// --- Style ------------------------------------------------------------------------------
// Calm: neutral surfaces, no shadow, no glow, nothing moves on hover.

fn composer_box(_: &Theme) -> container::Style {
    // The field sits on the dock: Classic a step darker, Quest the light card.
    let fill = if crate::theme::quest() {
        color::SURFACE.get()
    } else {
        color::BG.get()
    };
    container::Style {
        background: Some(Background::Color(fill)),
        border: iced::Border {
            color: color::BORDER.get(),
            width: 1.0,
            radius: radius::MD.into(),
        },
        ..Default::default()
    }
}

fn input(_: &Theme, _: text_editor::Status) -> text_editor::Style {
    text_editor::Style {
        background: Background::Color(iced::Color::TRANSPARENT),
        border: iced::Border::default(),
        placeholder: color::TEXT_FAINT.get(),
        value: color::TEXT.get(),
        selection: iced::Color {
            a: 0.35,
            ..color::ACCENT.get()
        },
    }
}

// --- View -------------------------------------------------------------------------------

fn clock(t: DateTime<Local>) -> String {
    t.format("%H:%M").to_string()
}

fn meta<'a>(who: String, when: String) -> Element<'a, Message> {
    row![
        text(who)
            .size(size::SMALL)
            .font(crate::theme::SANS_SEMIBOLD)
            .color(color::TEXT_MUTED),
        faint(when).size(size::SMALL),
    ]
    .spacing(space::SM)
    .align_y(Alignment::Center)
    .into()
}

/// One of your turns: a tinted surface to the right, at most 5/6 wide.
fn user<'a>(t: String, when: String) -> Element<'a, Message> {
    let bubble = container(
        column![
            meta("You".into(), when),
            text(t)
                .size(size::BODY)
                .wrapping(text::Wrapping::WordOrGlyph),
        ]
        .spacing(space::XXS),
    )
    .padding([space::SM, space::MD])
    .style(|_: &Theme| chat_style::user_turn());
    row![
        Space::new().width(Length::FillPortion(1)),
        container(bubble).align_right(Length::FillPortion(5)),
    ]
    .into()
}

/// One of the agent's turns: a raised surface across the width.
fn agent<'a>(name: &str, when: String, body: Element<'a, Message>) -> Element<'a, Message> {
    container(
        column![meta(name.to_owned(), when), body]
            .spacing(space::XS)
            .width(Length::Fill),
    )
    .padding([space::SM, space::MD])
    .width(Length::Fill)
    .style(|_: &Theme| chat_style::agent_turn())
    .into()
}

/// The header zone, capped at [`chat_style::HEAD_MAX_H`]: it scrolls on its
/// own past that, so the conversation and the dock keep their room.
fn header_zone(head: Element<'_, Message>) -> Element<'_, Message> {
    container(
        scrollable(container(head).padding(iced::Padding {
            right: space::MD,
            ..Default::default()
        }))
        .style(crate::theme::scrollbar)
        .width(Length::Fill),
    )
    .max_height(chat_style::HEAD_MAX_H)
    .into()
}

/// The hairline between the drawer's zones.
fn rule<'a>() -> Element<'a, Message> {
    container(Space::new())
        .width(Length::Fill)
        .height(crate::theme::stroke::HAIRLINE)
        .style(|_: &Theme| chat_style::rule())
        .into()
}

/// The composer's placeholder: "What should I do about <title>?", wrapped
/// in the box and cut with "…" when the title is so long it would need more
/// lines than the empty box shows ([`chat_style::PLACEHOLDER_LINES`]).
pub fn composer_placeholder(title: &str) -> String {
    let p = super::summary::placeholder(title);
    super::textfit::fit(
        &p,
        chat_style::composer_text_w() * chat_style::PLACEHOLDER_LINES,
        size::BODY.get(),
        super::textfit::SANS_EM,
    )
    .into_owned()
}

/// One body line in the editor (iced's default 1.3 line height).
fn composer_line() -> f32 {
    size::BODY.get() * 1.3
}

/// The editor's padding: generous, the text never touches the edge.
const COMPOSER_PAD: [f32; 2] = [space::MD, space::LG];

/// The editor's least height: [`chat_style::COMPOSER_MIN_LINES`] lines and
/// its padding, so the placeholder (wrapped) and the first lines are never cut.
fn composer_min_h() -> f32 {
    (composer_line() * chat_style::COMPOSER_MIN_LINES + 2.0 * COMPOSER_PAD[0]).ceil()
}

/// The editor's most height: it grows with the text up to
/// [`chat_style::COMPOSER_MAX_LINES`] lines, then scrolls.
fn composer_max_h() -> f32 {
    (composer_line() * chat_style::COMPOSER_MAX_LINES + 2.0 * COMPOSER_PAD[0]).ceil()
}

/// An agent message in its format (per result / turn; markdown by default).
fn formatted<'a>(t: &str, format: super::rich::Format) -> Element<'a, Message> {
    super::rich::render(t, format, size::BODY.get(), color::TEXT.get())
}

/// The agent's side of a live request: working line, proposal or failure.
fn answer<'a>(app: &'a App, fi: usize) -> Element<'a, Message> {
    let fixes = &app.fixes;
    let f = &fixes.list[fi];
    let name = fix::agent_name(app);
    let now = app.clock.now;
    match &f.state {
        State::Pending => muted(format!("{name} is working… {}", fix::elapsed(f.since, now)))
            .size(size::SMALL)
            .into(),
        State::Failed { error, proposal } => column![
            text(format!("{name} could not finish this. {error}"))
                .size(size::BODY)
                .color(color::URGENT)
                .wrapping(text::Wrapping::WordOrGlyph),
            fix::failed_proposal(proposal.as_deref(), fixes.format_of(&f.request_id)),
            row![super::widgets::ghost(
                "Try again",
                Some(Message::Fix(fix::Msg::Retry(fi)))
            )],
        ]
        .spacing(space::SM)
        .into(),
        State::Dismissed => muted("Proposal dismissed. Nothing was done.")
            .size(size::SMALL)
            .into(),
        State::Proposal { summary, actions } => {
            let mut c = Column::new().spacing(space::SM);
            if !summary.is_empty() {
                c = c.push(formatted(summary, fixes.format_of(&f.request_id)));
            } else if actions.is_empty() {
                // Finished without a word: still never "working" (v0.10.5).
                c = c.push(muted(format!("{name} finished.")).size(size::SMALL));
            }
            for (ai, a) in actions.iter().enumerate() {
                c = c.push(fix::action_card(
                    fixes,
                    fix::Slot::Fix(fi, ai),
                    &f.request_id,
                    a,
                    f.since,
                    now,
                ));
            }
            c.into()
        }
    }
}

/// When a live request started, on the wall clock.
fn started(app: &App, f: &fix::Fix) -> DateTime<Local> {
    let ago = app.clock.now.saturating_duration_since(f.since);
    app.now - chrono::Duration::from_std(ago).unwrap_or_default()
}

fn empty<'a>(name: &str) -> Element<'a, Message> {
    container(
        column![
            text("Start the conversation")
                .size(size::BODY)
                .font(crate::theme::SANS_SEMIBOLD),
            muted(format!(
                "Tell {name} what to do about this matter. It keeps the context of the whole \
                 conversation, and you approve every action."
            ))
            .size(size::SMALL)
            .align_x(iced::alignment::Horizontal::Center)
            .wrapping(text::Wrapping::WordOrGlyph),
        ]
        .spacing(space::SM)
        .align_x(Alignment::Center),
    )
    .padding(space::XL)
    .center_x(Length::Fill)
    .center_y(Length::Fill)
    .into()
}

/// Nothing in the conversation yet (no turns, no actions on the matter).
pub fn thread_empty(app: &App, c: &Chat) -> bool {
    entries(&app.fixes, c).is_empty()
        && app
            .snap
            .matters
            .iter()
            .position(|m| m.id == c.matter_id)
            .and_then(|mi| super::ongoing::action_cards(app, mi as u32))
            .is_none()
}

fn composer(c: &Chat) -> Element<'_, Message> {
    let ready = !c.content.text().trim().is_empty();
    // At least three lines (the placeholder wraps inside them), growing with
    // what you type up to six, then it scrolls.
    let editor = text_editor(&c.content)
        .font(crate::theme::SANS.get())
        .id(INPUT_ID)
        .placeholder(composer_placeholder(&c.title))
        .wrapping(text::Wrapping::WordOrGlyph)
        .on_action(|a| Message::Chat(Msg::Edit(a)))
        .key_binding(|kp| {
            let enter = matches!(kp.key, keyboard::Key::Named(keyboard::key::Named::Enter));
            if enter && !kp.modifiers.shift() {
                Some(text_editor::Binding::Custom(Message::Chat(Msg::Send)))
            } else {
                text_editor::Binding::from_key_press(kp)
            }
        })
        .size(size::BODY)
        .min_height(composer_min_h())
        .max_height(composer_max_h())
        .padding(COMPOSER_PAD)
        .style(input);
    let send: Element<'_, Message> = if crate::theme::quest() {
        super::quest_window::action("Send", ready.then_some(Message::Chat(Msg::Send)))
    } else {
        button(
            text("Send")
                .size(size::SMALL)
                .font(crate::theme::SANS_SEMIBOLD),
        )
        .padding([space::XS, space::MD])
        .style(crate::theme::button_primary)
        .on_press_maybe(ready.then_some(Message::Chat(Msg::Send)))
        .into()
    };
    column![
        container(
            // One line (or the placeholder): Send beside it; more lines:
            // Send stays at the bottom, by the cursor.
            row![editor, send]
                .spacing(space::SM)
                .align_y(Alignment::End)
        )
        .padding(space::XS)
        .style(composer_box),
        faint("Enter sends · Shift+Enter adds a line · You approve every action").size(size::SMALL),
    ]
    .spacing(space::XS)
    .into()
}

/// "Do it for me" for the matter, when the agent offers it (always live:
/// a dismissed proposal never blocks asking again).
fn do_it<'a>(app: &'a App, c: &Chat) -> Element<'a, Message> {
    let Some((mi, m)) = app
        .snap
        .matters
        .iter()
        .enumerate()
        .find(|(_, m)| m.id == c.matter_id)
    else {
        return Space::new().into();
    };
    // Single flight (v0.10.5): locked while a run is in flight; hidden while
    // its reply or proposal waits here in the drawer.
    let offer = app.offer(&m.id, false);
    if matches!(offer, super::Offer::Review(_)) {
        return Space::new().into();
    }
    let working = matches!(offer, super::Offer::Working(_));
    match &m.do_it {
        Some(_) if working && crate::theme::quest() => {
            super::quest_window::action(super::names::WORKING, None)
        }
        Some(_) if working => button(
            text(super::names::WORKING)
                .size(size::SMALL)
                .font(crate::theme::SANS_SEMIBOLD)
                .wrapping(text::Wrapping::None),
        )
        .padding([space::SM, space::LG])
        .style(crate::theme::button_cta)
        .into(),
        Some(d) if crate::theme::quest() => {
            let l = super::names::do_it(&d.label);
            let m = Some(Message::DoIt(mi as u32, None));
            if super::names::is_accept(&l) {
                super::quest_window::action_tip(l, m, super::names::ACCEPT_TIP)
            } else {
                super::quest_window::action(l, m)
            }
        }
        // The offer is the panel's primary (v0.10.2).
        Some(d) => button(
            text(d.label.as_str())
                .size(size::SMALL)
                .font(crate::theme::SANS_SEMIBOLD)
                .wrapping(text::Wrapping::None),
        )
        .padding([space::SM, space::LG])
        .style(crate::theme::button_cta)
        .on_press(Message::DoIt(mi as u32, None))
        .into(),
        None => Space::new().into(),
    }
}

/// The one-tap actions for the chat's matter (v0.10.2), above the composer.
fn quick<'a>(app: &'a App, c: &Chat) -> Option<Element<'a, Message>> {
    let m = app.snap.matters.iter().find(|m| m.id == c.matter_id)?;
    Some(super::quick::view(m, app.matter_busy(&m.id)))
}

/// The chat panel body: header, conversation (scrolls), input pinned below.
pub fn view<'a>(app: &'a App, c: &'a Chat) -> Element<'a, Message> {
    let name = fix::agent_name(app);
    let head = row![
        column![
            text(c.title.as_str())
                .size(size::BODY)
                .font(crate::theme::SANS_SEMIBOLD)
                .wrapping(text::Wrapping::WordOrGlyph),
            muted(format!("Conversation with {name}")).size(size::SMALL),
        ]
        .spacing(space::XXS)
        .width(Length::Fill),
        do_it(app, c),
        keys("esc"),
    ]
    .spacing(space::MD)
    .align_y(Alignment::Start);

    let list = entries(&app.fixes, c);
    // The matter's own actions follow the conversation (newest at the bottom).
    let actions = app
        .snap
        .matters
        .iter()
        .position(|m| m.id == c.matter_id)
        .and_then(|mi| super::ongoing::action_cards(app, mi as u32));
    let list_empty = list.is_empty() && actions.is_none();
    let body: Element<'a, Message> = if list_empty {
        empty(name)
    } else {
        let mut col = Column::new().spacing(space::LG);
        for e in list {
            let rid: &'a str = match &e {
                Entry::Stored(t) => t.request_id.as_str(),
                Entry::Live(fi) => app.fixes.list[*fi].request_id.as_str(),
            };
            let turn: Element<'a, Message> = match e {
                Entry::Stored(t) => {
                    let when = clock(t.ts.with_timezone(&Local));
                    match t.role {
                        Role::User => user(t.text.clone(), when),
                        Role::Agent => agent(name, when, formatted(&t.text, t.format)),
                    }
                }
                Entry::Live(fi) => {
                    let f = &app.fixes.list[fi];
                    let when = clock(started(app, f));
                    let said = match (f.label, f.prompt.as_deref()) {
                        ("DO IT FOR ME", Some(step)) => format!("Do it for me: {step}"),
                        ("DO IT FOR ME", None) => "Do it for me".to_owned(),
                        (_, p) => p.unwrap_or_default().to_owned(),
                    };
                    // A proactive proposal: the agent spoke first (v0.10.8).
                    if f.label == fix::READY {
                        agent(name, when, answer(app, fi))
                    } else {
                        column![user(said, when.clone()), agent(name, when, answer(app, fi))]
                            .spacing(space::LG)
                            .into()
                    }
                }
            };
            // The request an Activity row opened the chat at: outlined.
            let turn = if app.chat_focus.as_deref() == Some(rid) {
                container(turn)
                    .padding(space::SM)
                    .style(crate::theme::focus_ring)
                    .into()
            } else {
                turn
            };
            col = col.push(super::shift::shift(turn, false, move |b| {
                app.note_turn(rid, b);
                Some(iced::Vector::ZERO)
            }));
        }
        if let Some(cards) = actions {
            col = col.push(
                column![faint("Actions on this matter").size(size::SMALL), cards]
                    .spacing(space::SM),
            );
        }
        let content = super::shift::shift(
            container(col).padding(iced::Padding {
                right: space::MD,
                ..Default::default()
            }),
            false,
            move |b| {
                app.note_turn("__content", b);
                Some(iced::Vector::ZERO)
            },
        );
        let view: Element<'a, Message> = scrollable(content)
            .id(SCROLL_ID)
            .anchor_bottom()
            .height(Length::Fill)
            .into();
        super::shift::shift(view, false, move |b| {
            app.note_turn("__view", b);
            Some(iced::Vector::ZERO)
        })
    };
    // What you are acting on, above the thread (even an empty one).
    let summary: Element<'a, Message> = match super::summary::for_matter(app, &c.matter_id) {
        Some(s) => {
            let empty = list_empty;
            super::summary::view(
                app,
                &s,
                super::summary::expanded(c.summary_open, empty),
                !empty,
                c.latest_open,
            )
        }
        None => Space::new().into(),
    };
    // The bottom action dock: one-tap actions and the composer, on its own
    // surface under a hairline.
    let dock_body = Column::new()
        .push(quick(app, c).unwrap_or_else(|| Space::new().into()))
        .push(composer(c))
        .spacing(space::MD);
    if crate::theme::quest() {
        // The same panel as a quest window: the title on the plate, with
        // Accept and the close X; the conversation on the parchment, the
        // dock a warm inset below it.
        let banner = super::quest_window::banner(name, Some(Message::CloseModal));
        let foot = super::quest_window::footer(vec![do_it(app, c)], Vec::new());
        let rest = column![
            header_zone(
                column![
                    super::quest_window::title_block(
                        &c.title,
                        Some(format!("Conversation with {name}"))
                    ),
                    summary,
                    super::memory::view(app, &c.memory),
                ]
                .spacing(space::LG)
                .into()
            ),
            rule(),
            container(body).height(Length::Fill),
            container(dock_body)
                .padding(space::MD)
                .width(Length::Fill)
                .style(|_: &Theme| chat_style::dock()),
        ]
        .spacing(space::LG)
        .height(Length::Fill);
        return super::quest_window::window(banner, rest, Some(foot), true);
    }
    column![
        container(header_zone(
            column![head, summary, super::memory::view(app, &c.memory)]
                .spacing(space::LG)
                .into()
        ))
        .padding(iced::Padding {
            top: space::XL,
            right: space::XL,
            bottom: space::LG,
            left: space::XL,
        }),
        rule(),
        container(body)
            .padding([space::LG, space::XL])
            .height(Length::Fill),
        rule(),
        container(dock_body)
            .padding([space::LG, space::XL])
            .width(Length::Fill)
            .style(|_: &Theme| chat_style::dock()),
    ]
    .height(Length::Fill)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use std::time::Instant;

    fn fix(id: &str, matter: &str, label: &'static str) -> fix::Fix {
        fix::Fix {
            request_id: id.into(),
            target: fix::Target {
                kind: Kind::Matter,
                id: matter.into(),
            },
            title: "Harbor Street".into(),
            prompt: Some("Ask for the diagram".into()),
            label,
            step_id: None,
            step_ids: Vec::new(),
            since: Instant::now(),
            state: State::Pending,
        }
    }

    /// v0.10.4: the composer starts at three lines and grows to six; its
    /// placeholder wraps within the empty box (never clipped), in both looks.
    #[test]
    fn composer_is_comfortable_and_its_placeholder_fits() {
        let long = "Harbor Street bus depot: grid connection, transformer survey, revised \
                    single-line diagram and the second charging bay extension";
        for k in [crate::theme::Kind::Classic, crate::theme::Kind::Quest] {
            crate::theme::set_kind(k);
            let line = size::BODY.get() * 1.3;
            let pad = 2.0 * COMPOSER_PAD[0];
            assert!(composer_min_h() >= 3.0 * line + pad);
            assert!(composer_max_h() >= 6.0 * line + pad);
            assert!(composer_max_h() < 7.0 * line + pad);
            let p = composer_placeholder(long);
            assert!(p.starts_with("What should I do about Harbor"), "{p}");
            // Its glyphs take at most two lines of the box, so with wrap
            // slack it stays inside the three lines the empty box shows.
            let w = p.chars().count() as f32 * size::BODY.get() * super::super::textfit::SANS_EM;
            assert!(
                w <= chat_style::composer_text_w() * chat_style::PLACEHOLDER_LINES
                    + size::BODY.get(),
                "{p}"
            );
            assert_eq!(
                composer_placeholder("Short"),
                "What should I do about Short?"
            );
        }
        crate::theme::set_kind(crate::theme::Kind::Classic);
    }

    #[test]
    fn thread_is_history_then_this_matters_live_turns() {
        let mut fixes = Fixes::default();
        fixes.list.push(fix("r1", "m-a", "ACT"));
        fixes.list.push(fix("r2", "m-b", "ACT"));
        fixes.list.push(fix("r3", "m-a", "DO IT FOR ME"));
        fixes.list.push(fix("r4", "m-a", "FIX"));
        let turn = |rid: &str, role| Turn {
            format: Default::default(),
            role,
            text: "t".into(),
            ts: Utc::now(),
            request_id: rid.into(),
        };
        let mut c = Chat::open("m-a".into(), "Harbor Street".into());
        // r1 is stored and live: it shows once, live.
        c.history = vec![
            turn("r0", Role::User),
            turn("r0", Role::Agent),
            turn("r1", Role::User),
        ];
        let got: Vec<String> = entries(&fixes, &c)
            .iter()
            .map(|e| match e {
                Entry::Stored(t) => format!("s:{}", t.request_id),
                Entry::Live(i) => format!("l:{}", fixes.list[*i].request_id),
            })
            .collect();
        assert_eq!(got, ["s:r0", "s:r0", "l:r1", "l:r3"]);
    }
}
