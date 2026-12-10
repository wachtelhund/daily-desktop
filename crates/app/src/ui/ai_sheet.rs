//! "Let AI fix it": a sheet that slides in from the right. A prompt box
//! (with quick suggestions), a streaming result area, and a list of proposed
//! actions. Daily never executes anything the AI proposes: every action is a
//! button the user presses (show the item, copy a draft).
//!
//! "Plan next steps" (and every free question) is an `ask` request to the
//! user's agent through the signed webhook: the panel shows "<agent> is
//! working on it…" until `ingest agent` delivers the summary and actions.
//! Only "Offline draft" (mail) still runs locally on a job thread
//! (`jobs::ai_stream`), streaming in as `Message::AiEvent`.

use super::widgets::{keys, mono, muted};
use super::{App, Message, Sel};
use crate::jobs::{AiEvent, AiRequest};
use crate::theme::{self, color, overlay, radius, size, space};
use crate::ui::widgets::text;
use daily_ai::{ActionKind, ActionPlan, CancelToken};
use daily_core::{ItemRef, MailItem, PrRole};
use iced::widget::{Column, button, column, container, row, scrollable, text_editor};
use iced::{Alignment, Color, Element, Length, keyboard};

pub const PROMPT_ID: &str = "ai-prompt";

/// Item text may carry raw HTML entities: decode once when the sheet opens.
fn dec(s: &str) -> String {
    daily_core::text::decode_entities(s).into_owned()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Stream a reply draft (mail only).
    Draft,
    /// Summary + proposed actions.
    Plan,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Status {
    Idle,
    Working,
    Done,
    Failed(String),
}

#[derive(Debug)]
struct Focus {
    kind: &'static str,
    title: String,
    sub: String,
}

#[derive(Debug)]
pub struct Sheet {
    focus: Option<Focus>,
    mail: Option<MailItem>,
    pub mode: Mode,
    pub prompt: text_editor::Content,
    suggestions: &'static [&'static str],
    status: Status,
    /// Streamed text so far (draft, or the plan summary as it arrives).
    stream: String,
    plan: Option<ActionPlan>,
    seq: u64,
    cancel: Option<CancelToken>,
    /// Counts for the unfocused context line.
    counts: [usize; 4],
    /// The fix proposal shown at the top (index into `App::fixes`).
    pub fix: Option<usize>,
    /// The item the panel is about (for the `ask` request's `item`).
    pub sel: Option<Sel>,
    /// The outstanding `ask` request: id and when it was sent.
    ask: Option<(String, std::time::Instant)>,
    /// The summary box: shown / hidden by the user (`None`: by the thread).
    pub summary_open: Option<bool>,
    /// "Latest from your agent" shown whole (not the excerpt).
    pub latest_open: bool,
}

/// What Run produced: a local offline draft, or an `ask` for the agent.
pub enum Submit {
    Local(AiRequest),
    Ask { prompt: String },
}

const MAIL_SUGGEST: &[&str] = &[
    "Reply briefly and confirm the deadline",
    "Summarize what they need from me",
    "Decline politely",
];
const PR_SUGGEST: &[&str] = &[
    "What should I check in this review?",
    "Why are the checks failing?",
    "Summarize the change",
];
const EVENT_SUGGEST: &[&str] = &[
    "Help me prepare for this meeting",
    "Find a better time this week",
];
const ISSUE_SUGGEST: &[&str] = &["Plan a fix", "Summarize the issue"];
const ANY_SUGGEST: &[&str] = &[
    "What should I do first today?",
    "Which mail can wait until tomorrow?",
    "Clear my review queue",
];

impl Sheet {
    pub fn new(app: &App, s: Option<Sel>) -> Self {
        let snap = &app.snap;
        let d = &app.derived;
        let counts = [
            snap.mail.len(),
            snap.events.len(),
            snap.pull_requests.len(),
            snap.issues.len(),
        ];
        let (focus, mail, suggestions) = match s.and_then(|s| Some((s, app.item_ref(s)?))) {
            Some((Sel::Mail(i), _)) => {
                let m = &snap.mail[i as usize];
                (
                    Some(Focus {
                        kind: "MAIL",
                        title: dec(m.subject.as_str()),
                        sub: format!("{} · {}", dec(&m.from_name), d.mail[i as usize].time),
                    }),
                    Some(m.clone()),
                    MAIL_SUGGEST,
                )
            }
            Some((Sel::Event(i), _)) => {
                let e = &snap.events[i as usize];
                let (st, en) = (
                    e.start.with_timezone(&chrono::Local),
                    e.end.with_timezone(&chrono::Local),
                );
                let when = if e.all_day {
                    st.format("%a %-d %b · All day").to_string()
                } else {
                    format!(
                        "{} · {}–{}",
                        st.format("%a %-d %b"),
                        st.format("%H:%M"),
                        en.format("%H:%M")
                    )
                };
                (
                    Some(Focus {
                        kind: "EVENT",
                        title: dec(e.title.as_str()),
                        sub: when,
                    }),
                    None,
                    EVENT_SUGGEST,
                )
            }
            Some((Sel::Pr(i), _)) => {
                let p = &snap.pull_requests[i as usize];
                (
                    Some(Focus {
                        kind: if p.role == PrRole::ReviewRequested {
                            "REVIEW REQUESTED"
                        } else {
                            "YOUR PULL REQUEST"
                        },
                        title: dec(p.title.as_str()),
                        sub: format!("{}#{} · {}", p.repo, p.number, p.author),
                    }),
                    None,
                    PR_SUGGEST,
                )
            }
            Some((Sel::Issue(i), _)) => {
                let x = &snap.issues[i as usize];
                (
                    Some(Focus {
                        kind: "ISSUE",
                        title: dec(x.title.as_str()),
                        sub: format!("{}#{}", x.repo, x.number),
                    }),
                    None,
                    ISSUE_SUGGEST,
                )
            }
            None => (None, None, ANY_SUGGEST),
        };
        let mode = if mail.as_ref().is_some_and(|m| m.needs_reply) {
            Mode::Draft
        } else {
            Mode::Plan
        };
        Self {
            focus,
            mail,
            mode,
            prompt: text_editor::Content::new(),
            suggestions,
            status: Status::Idle,
            stream: String::new(),
            plan: None,
            seq: 0,
            cancel: None,
            counts,
            fix: None,
            sel: s,
            ask: None,
            summary_open: None,
            latest_open: false,
        }
    }

    pub fn is_working(&self) -> bool {
        self.status == Status::Working
    }

    pub fn set_mode(&mut self, m: Mode) {
        if m == Mode::Draft && self.mail.is_none() {
            return;
        }
        self.mode = m;
    }

    pub fn suggest(&mut self, i: usize) {
        if let Some(s) = self.suggestions.get(i) {
            self.prompt = text_editor::Content::with_text(s);
        }
    }

    /// The request to run, unless one is already running.
    pub fn submit(&mut self, seq: u64) -> Option<Submit> {
        if self.is_working() {
            return None;
        }
        let words = self.prompt.text().trim().to_owned();
        let req = match (self.mode, &self.mail) {
            (Mode::Draft, Some(m)) => Submit::Local(AiRequest::Draft {
                mail: m.clone(),
                instructions: (!words.is_empty()).then_some(words),
            }),
            _ => Submit::Ask {
                prompt: if words.is_empty() {
                    match &self.focus {
                        Some(_) => "Propose the next steps for this item.".to_owned(),
                        None => "What should I do next today? Propose the next steps.".to_owned(),
                    }
                } else {
                    words
                },
            },
        };
        self.cancel();
        self.status = Status::Working;
        self.stream.clear();
        self.plan = None;
        self.seq = seq;
        Some(req)
    }

    /// The focused item's title (for the activity tray's title).
    pub fn focus_title(&self) -> Option<String> {
        self.focus.as_ref().map(|f| f.title.clone())
    }

    /// The `ask` went to the outbox as `request_id`.
    pub fn asked(&mut self, request_id: String, now: std::time::Instant) {
        self.ask = Some((request_id, now));
    }

    /// The agent's answer to our `ask` (ignored for other requests).
    pub fn on_agent(&mut self, r: &daily_core::AgentResult) -> bool {
        if self.ask.as_ref().is_none_or(|(id, _)| *id != r.request_id) || !self.is_working() {
            return false;
        }
        if r.status.is_failure() {
            self.status = Status::Failed(
                r.error
                    .clone()
                    .unwrap_or_else(|| "The agent reported a failure.".into()),
            );
            self.ask = None;
            return true;
        }
        if !r.status.is_final() && r.summary.is_none() && r.actions.is_empty() {
            return true; // pending/running: keep waiting
        }
        let summary = r.summary.clone().unwrap_or_default();
        self.stream = summary.clone();
        self.plan = Some(ActionPlan {
            summary,
            actions: r
                .actions
                .iter()
                .map(|a| daily_ai::ProposedAction {
                    kind: tag_kind(&a.tag),
                    title: a.title.clone(),
                    detail: (!a.detail.is_empty()).then(|| a.detail.clone()),
                    item: None,
                    draft: None,
                })
                .collect(),
        });
        self.status = Status::Done;
        self.ask = None;
        true
    }

    pub fn started(&mut self, cancel: CancelToken) {
        self.cancel = Some(cancel);
    }

    /// Stop a running request (also called when the sheet closes). An `ask`
    /// already in the outbox is not recalled; its late answer is ignored.
    pub fn cancel(&mut self) {
        self.ask = None;
        if let Some(c) = self.cancel.take() {
            c.cancel();
        }
        if self.is_working() {
            self.status = Status::Failed("Stopped.".into());
        }
    }

    pub fn on_event(&mut self, seq: u64, ev: AiEvent) {
        if seq != self.seq || !self.is_working() {
            return;
        }
        match ev {
            AiEvent::Partial(d) => self.stream.push_str(&d),
            AiEvent::Draft { text, .. } => {
                self.stream = text;
                self.status = Status::Done;
                self.cancel = None;
            }
            AiEvent::Plan(p) => {
                self.stream = p.summary.clone();
                self.plan = Some(p);
                self.status = Status::Done;
                self.cancel = None;
            }
            AiEvent::Failed(e) => {
                self.status = Status::Failed(e);
                self.cancel = None;
            }
        }
    }

    /// The finished draft / summary text (Copy).
    pub fn result_text(&self) -> Option<&str> {
        (self.status == Status::Done && !self.stream.is_empty()).then_some(self.stream.as_str())
    }

    pub fn action_draft(&self, i: usize) -> Option<&str> {
        self.plan.as_ref()?.actions.get(i)?.draft.as_deref()
    }

    pub fn action_item(&self, i: usize) -> Option<&ItemRef> {
        self.plan.as_ref()?.actions.get(i)?.item.as_ref()
    }
}

/// Shown while no agent is configured: requests wait in the outbox.
pub fn connect_hint<'a>() -> Element<'a, Message> {
    container(
        column![
            text("Connect your agent")
                .size(size::BODY)
                .font(theme::SANS_SEMIBOLD)
                .color(color::URGENT),
            muted("Quest! sends questions and fixes to your own agent over a signed webhook. Add ~/.nod/agent.json with your webhook_url; until then requests wait in the outbox.")
                .size(size::SMALL),
        ]
        .spacing(space::XS),
    )
    .padding(space::LG)
    .width(Length::Fill)
    .style(theme::update_pill(color::URGENT.get(), false))
    .into()
}

/// Map the agent's free-form action tag onto a chip.
fn tag_kind(tag: &str) -> ActionKind {
    let t = tag.to_ascii_lowercase();
    if t.contains("reply") || t.contains("mail") {
        ActionKind::Reply
    } else if t.contains("schedul") || t.contains("calendar") || t.contains("meet") {
        ActionKind::Schedule
    } else if t.contains("review") || t.contains("pr") {
        ActionKind::Review
    } else if t.contains("follow") {
        ActionKind::FollowUp
    } else if t.contains("read") {
        ActionKind::Read
    } else {
        ActionKind::Other
    }
}

fn kind_label(k: ActionKind) -> (&'static str, Color) {
    match k {
        ActionKind::Reply => ("Reply", color::ACCENT.get()),
        ActionKind::Schedule => ("Schedule", color::ACCENT.get()),
        ActionKind::Review => ("Review", color::ACCENT.get()),
        ActionKind::FollowUp => ("Follow up", color::URGENT.get()),
        ActionKind::Read => ("Read", color::ACCENT.get()),
        ActionKind::Other => ("Next step", color::TEXT_MUTED.get()),
    }
}

fn small_caps<'a>(s: &'a str) -> text::Text<'a> {
    text(s)
        .size(size::SMALL)
        .font(theme::SANS_SEMIBOLD)
        .color(color::TEXT_MUTED)
}

fn chip<'a>(label: &'a str, c: Color) -> Element<'a, Message> {
    container(text(label).size(size::SMALL).font(theme::SANS_SEMIBOLD))
        .padding([space::XXS, space::SM])
        .style(theme::pill(c))
        .into()
}

fn skeleton<'a>() -> Element<'a, Message> {
    let bar = |w: f32| {
        container(iced::widget::space())
            .width(Length::FillPortion((w * 100.0) as u16))
            .height(Length::Fixed(overlay::SKELETON_H))
            .style(theme::skeleton)
    };
    let line = |w: f32| {
        row![
            bar(w),
            iced::widget::space().width(Length::FillPortion(((1.0 - w) * 100.0) as u16))
        ]
    };
    column![line(0.92), line(0.78), line(0.85), line(0.4)]
        .spacing(space::MD)
        .into()
}

fn context_block(s: &Sheet) -> Element<'_, Message> {
    let inner: Element<'_, Message> = match &s.focus {
        Some(f) => column![
            small_caps(f.kind),
            text(&f.title).size(size::BODY).font(theme::SANS_SEMIBOLD),
            // One line: sheet width minus the sheet and card padding.
            mono(super::textfit::fit(
                &f.sub,
                overlay::SIDE_SHEET_W - 2.0 * (space::XL + space::LG),
                size::SMALL.get(),
                super::textfit::MONO_EM,
            ))
            .size(size::SMALL)
            .color(color::TEXT_MUTED)
            .wrapping(text::Wrapping::None),
        ]
        .spacing(space::XS)
        .into(),
        None => {
            let [m, e, p, i] = s.counts;
            column![
                small_caps("CONTEXT"),
                text("Everything Quest! has cached")
                    .size(size::BODY)
                    .font(theme::SANS_SEMIBOLD),
                row![
                    mono(m.to_string()).size(size::SMALL).color(color::TEXT),
                    muted("mail"),
                    mono(e.to_string()).size(size::SMALL).color(color::TEXT),
                    muted("events"),
                    mono(p.to_string()).size(size::SMALL).color(color::TEXT),
                    muted("PRs"),
                    mono(i.to_string()).size(size::SMALL).color(color::TEXT),
                    muted("issues"),
                ]
                .spacing(space::XS)
                .align_y(Alignment::Center),
            ]
            .spacing(space::XS)
            .into()
        }
    };
    container(inner)
        .padding(space::LG)
        .width(Length::Fill)
        .style(theme::inset)
        .into()
}

fn prompt_block(s: &Sheet) -> Element<'_, Message> {
    let mut c = Column::new().spacing(space::SM);
    if s.mail.is_some() {
        let mut modes = row![].spacing(space::SM);
        for (m, label) in [
            (Mode::Plan, "Ask your agent"),
            (Mode::Draft, "Offline draft"),
        ] {
            modes = modes.push(
                button(text(label).size(size::SMALL))
                    .padding([space::XS, space::MD])
                    .style(theme::chip(s.mode == m))
                    .on_press(Message::AiMode(m)),
            );
        }
        c = c.push(modes);
    }
    let placeholder = match (s.mode, &s.focus) {
        (Mode::Draft, _) => "Anything the reply should say? Tone, dates, a yes or a no…",
        (Mode::Plan, Some(_)) => "What do you want done with this?",
        (Mode::Plan, None) => "Ask for anything: “clear my review queue”, “what can wait?”…",
    };
    c = c.push(
        text_editor(&s.prompt)
            .font(crate::theme::SANS.get())
            .id(PROMPT_ID)
            .placeholder(placeholder)
            .on_action(Message::AiPrompt)
            .key_binding(|kp| {
                // ⌘↵ submits (handled by the shortcut listener), never a newline.
                if kp.modifiers.command()
                    && matches!(kp.key, keyboard::Key::Named(keyboard::key::Named::Enter))
                {
                    None
                } else {
                    text_editor::Binding::from_key_press(kp)
                }
            })
            .height(Length::Fixed(overlay::PROMPT_H))
            .padding(space::MD)
            .style(theme::editor),
    );
    let mut sugg = row![].spacing(space::XS);
    for (i, t) in s.suggestions.iter().enumerate() {
        sugg = sugg.push(
            button(text(*t).size(size::SMALL))
                .padding([space::XXS, space::SM])
                .style(theme::chip(false))
                .on_press(Message::AiSuggest(i)),
        );
    }
    c = c.push(sugg.wrap());

    let (label, msg) = match s.status {
        Status::Idle => (
            if s.mode == Mode::Draft {
                "Write offline draft"
            } else {
                "Ask your agent"
            },
            Some(Message::AiSubmit),
        ),
        Status::Working => ("Working…", None),
        Status::Done | Status::Failed(_) => ("Run again", Some(Message::AiSubmit)),
    };
    let mut run = row![keys("⌘ ↵"), muted("run"), iced::widget::space::horizontal()]
        .spacing(space::SM)
        .align_y(Alignment::Center);
    if s.is_working() {
        run = run.push(super::widgets::ghost("Stop", Some(Message::AiStop)));
    }
    run = run.push(
        button(
            row![text(label).size(size::BODY).font(theme::SANS_SEMIBOLD)]
                .spacing(space::SM)
                .align_y(Alignment::Center),
        )
        .padding([space::SM, space::LG])
        .style(theme::button_primary)
        .on_press_maybe(msg),
    );
    c.push(run).into()
}

fn result_block<'a>(app: &'a App, s: &'a Sheet) -> Option<Element<'a, Message>> {
    let streaming = s.is_working();
    let body: Element<'_, Message> = match &s.status {
        Status::Idle => return None,
        Status::Working if s.ask.is_some() => {
            let since = s.ask.as_ref().map_or(app.clock.now, |a| a.1);
            let secs = app.clock.now.saturating_duration_since(since).as_secs();
            column![
                row![
                    text(format!("{} is working on it…", super::fix::agent_name(app)))
                        .size(size::BODY)
                        .color(color::ACCENT)
                        .width(Length::Fill),
                    mono(format!("{secs}s"))
                        .size(size::SMALL)
                        .color(color::TEXT_MUTED),
                ]
                .align_y(Alignment::Center),
                super::fix::sweep(since, app.clock.now),
                muted("Sent to your agent. The answer appears here as soon as it lands.")
                    .size(size::SMALL),
            ]
            .spacing(space::MD)
            .into()
        }
        Status::Working if s.stream.is_empty() => column![
            row![
                container(iced::widget::space())
                    .width(Length::Fixed(theme::layout::DOT))
                    .height(Length::Fixed(theme::layout::DOT))
                    .style(theme::status_dot(color::ACCENT.get(), true)),
                text("Reading your context…")
                    .size(size::SMALL)
                    .color(color::ACCENT),
            ]
            .spacing(space::SM)
            .align_y(Alignment::Center),
            skeleton(),
        ]
        .spacing(space::LG)
        .into(),
        Status::Working | Status::Done => {
            let title = match (s.mode, streaming) {
                (Mode::Draft, true) => "WRITING DRAFT",
                (Mode::Draft, false) => "DRAFT",
                (Mode::Plan, true) => "THINKING",
                (Mode::Plan, false) => "SUMMARY",
            };
            let mut head = row![small_caps(title), iced::widget::space::horizontal()]
                .align_y(Alignment::Center)
                .spacing(space::SM);
            if !streaming {
                head = head.push(super::widgets::ghost("Copy", Some(Message::AiCopy)));
            } else {
                head = head.push(
                    container(iced::widget::space())
                        .width(Length::Fixed(theme::layout::DOT))
                        .height(Length::Fixed(theme::layout::DOT))
                        .style(theme::status_dot(color::ACCENT.get(), true)),
                );
            }
            let mut text_row = row![text(&s.stream).size(size::BODY)];
            if streaming {
                text_row = text_row.push(mono("▍").size(size::BODY).color(color::ACCENT));
            }
            let mut c = column![head, text_row].spacing(space::MD);
            if !streaming && s.mode == Mode::Draft {
                c = c.push(muted(
                    "Offline draft, saved as this mail's draft in the thread's language. Nothing was sent.",
                ));
            }
            c.into()
        }
        Status::Failed(e) => column![
            text(if s.mode == Mode::Draft {
                "The offline draft could not be written."
            } else {
                "Your agent could not answer this time."
            })
            .size(size::SMALL)
            .font(theme::SANS_SEMIBOLD)
            .color(color::URGENT),
            muted(e.as_str()),
        ]
        .spacing(space::XS)
        .into(),
    };
    Some(
        container(body)
            .padding(space::LG)
            .width(Length::Fill)
            .style(theme::result_panel(streaming))
            .into(),
    )
}

fn actions_block(s: &Sheet) -> Option<Element<'_, Message>> {
    let plan = s.plan.as_ref()?;
    let mut c = column![
        row![
            small_caps("PROPOSED ACTIONS"),
            mono(plan.actions.len().to_string())
                .size(size::SMALL)
                .color(color::ACCENT),
        ]
        .spacing(space::SM)
        .align_y(Alignment::Center)
    ]
    .spacing(space::SM);
    if plan.actions.is_empty() {
        c = c.push(muted("Nothing to do here. Enjoy the quiet."));
    }
    for (i, a) in plan.actions.iter().enumerate() {
        let (label, kc) = kind_label(a.kind);
        let mut col = column![
            row![
                mono(format!("{:02}", i + 1))
                    .size(size::SMALL)
                    .color(color::TEXT_MUTED),
                chip(label, kc),
            ]
            .spacing(space::SM)
            .align_y(Alignment::Center),
            text(&a.title).size(size::BODY).font(theme::SANS_SEMIBOLD),
        ]
        .spacing(space::XS);
        if let Some(d) = &a.detail {
            col = col.push(muted(d.as_str()));
        }
        let mut btns = row![].spacing(space::SM);
        if a.item.is_some() {
            btns = btns.push(super::widgets::ghost("Show item", Some(Message::AiShow(i))));
        }
        if a.draft.is_some() {
            btns = btns.push(super::widgets::ghost(
                "Copy draft",
                Some(Message::AiCopyAction(i)),
            ));
        }
        col = col.push(btns);
        c = c.push(
            container(col)
                .padding(space::MD)
                .width(Length::Fill)
                .style(theme::action_card),
        );
    }
    c = c.push(muted("Proposals only. Nothing happens until you approve."));
    Some(c.into())
}

pub fn view<'a>(app: &'a App, s: &'a Sheet) -> Element<'a, Message> {
    view_with(app, s, app.chat.as_ref(), app.fixes.compose.as_ref())
}

/// [`view`] with the chat and Act box given: the open panel passes the live
/// ones, a closing panel the snapshot it took when it closed (v0.10.4), so it
/// slides out with its content instead of empty.
pub fn view_with<'a>(
    app: &'a App,
    s: &'a Sheet,
    chat: Option<&'a super::chat::Chat>,
    compose: Option<&'a super::fix::Compose>,
) -> Element<'a, Message> {
    if let Some(c) = chat {
        return frame(super::chat::view(app, c));
    }
    let head = row![
        column![
            text("Let AI fix it")
                .size(size::BODY)
                .font(theme::SANS_BOLD),
            muted("It proposes. You decide.")
        ]
        .spacing(space::XXS),
        iced::widget::space::horizontal(),
        keys("esc"),
    ]
    .spacing(space::MD)
    .align_y(Alignment::Center);

    let quest = theme::quest();
    let mut c = if quest { Column::new() } else { column![head] }.spacing(space::XL);
    // An item: what you are acting on, always first.
    if let Some(f) = &s.focus {
        let sum = super::summary::for_item(app, f.kind, &f.title, &f.sub, s.fix);
        let has_thread = s.fix.is_some();
        c = c.push(super::summary::view(
            app,
            &sum,
            super::summary::expanded(s.summary_open, !has_thread),
            has_thread,
            s.latest_open,
        ));
    }
    if let Some(box_) = compose {
        c = c.push(super::fix::compose_box(box_));
    } else if let Some(fi) = s.fix {
        c = c.push(super::fix::card(
            &app.fixes,
            fi,
            super::fix::agent_name(app),
            app.clock.now,
        ));
    } else {
        c = c.push(context_block(s));
    }
    // The Act box is the prompt while it is open.
    if compose.is_none() {
        c = c.push(prompt_block(s));
    }
    if app.agent_missing && s.mode == Mode::Plan {
        c = c.push(connect_hint());
    }
    if let Some(r) = result_block(app, s) {
        c = c.push(r);
    }
    if let Some(a) = actions_block(s) {
        c = c.push(a);
    }
    if quest {
        let banner =
            super::quest_window::banner(super::fix::agent_name(app), Some(Message::CloseModal));
        let c = column![
            super::quest_window::title_block(
                "Let AI fix it",
                Some("It proposes. You decide.".into())
            ),
            c
        ]
        .spacing(space::LG);
        let body = scrollable(c.padding(iced::Padding::ZERO.right(space::MD)))
            .style(theme::scrollbar)
            .height(Length::Fill)
            .width(Length::Fill);
        let foot = super::quest_window::footer(Vec::new(), Vec::new());
        return frame(super::quest_window::window(banner, body, Some(foot), true));
    }
    frame(
        scrollable(c.padding(space::XL))
            .height(Length::Fill)
            .width(Length::Fill)
            .into(),
    )
}

/// The side sheet around the panel's content.
fn frame(body: Element<'_, Message>) -> Element<'_, Message> {
    // Quest: the body is a quest window already (its own frame).
    if theme::quest() {
        return container(body)
            .padding(overlay::EDGE_W)
            .width(Length::Fixed(overlay::SIDE_SHEET_W))
            .height(Length::Fill)
            .into();
    }
    container(
        container(body)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(theme::glass(radius::LG)),
    )
    .padding(overlay::EDGE_W)
    .width(Length::Fixed(overlay::SIDE_SHEET_W))
    .height(Length::Fill)
    .style(theme::gradient_edge(radius::LG, true))
    .into()
}
