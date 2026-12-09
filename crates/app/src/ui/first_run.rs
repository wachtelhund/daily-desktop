//! First-run screen: ONE button and nothing else ("Connect your local agent").
//! After the click: one line of feedback and the open-agent actions; once the
//! agent talks to the control socket, its progress.
//!
//! Extension point owned by the agentlink/link agent. The rest of the UI keeps
//! a [`State`], routes the first-run messages to [`State::update`], feeds bus
//! events to [`State::on_setup_changed`] / [`State::on_agent_contact`], and
//! shows [`view`] (and nothing else) while [`State::is_first_run`].

use super::Message;
use super::quest_frame;
use super::sources::{Declared, Status};
use super::widgets::{mono, muted};
use crate::theme::{self, color, layout, size, space};
use crate::ui::widgets::text;
use daily_agentlink::{AgentOpened, AgentTarget, SetupEvent, SetupPhase};
use daily_core::SourceState;
use iced::widget::{Space, button, column, container, row};
use iced::{Alignment, Element, Length, Task};

pub type HandshakeResult = Result<daily_agentlink::Handshake, String>;

pub struct State {
    /// First-run state machine (only `Complete` is persisted, as `snap.setup_complete`).
    phase: SetupPhase,
    /// The last handshake (its prompt feeds the open-agent actions).
    handshake: Option<daily_agentlink::Handshake>,
    /// One line of feedback under the first-run button.
    note: Option<Result<String, String>>,
    /// The agent's webhook is configured (`agent.json` in the Nod home and its
    /// secret in the Keychain, see `agent::webhook_configured`): AI actions
    /// (drafts, "Let AI fix it", ask) can reach the agent.
    pub webhook: bool,
}

/// Whether the agent's webhook is configured (the resolved Nod home, `~/.nod` or
/// `NOD_HOME`, plus the Keychain). Tests and screenshots never look at the real home.
fn webhook_configured() -> bool {
    #[cfg(test)]
    {
        false
    }
    #[cfg(not(test))]
    {
        crate::agent::webhook_configured()
    }
}

impl State {
    pub fn new(setup_complete: bool) -> Self {
        Self {
            phase: SetupPhase::initial(setup_complete),
            handshake: None,
            note: None,
            webhook: webhook_configured(),
        }
    }

    /// Re-check the webhook config (on agent contact / setup changes: cheap stat).
    pub fn refresh_webhook(&mut self) {
        self.webhook = webhook_configured();
    }

    pub fn is_first_run(&self) -> bool {
        self.phase.is_first_run()
    }

    pub fn on_setup_changed(&mut self, complete: bool) {
        self.refresh_webhook();
        self.phase = self.phase.next(if complete {
            SetupEvent::SetupCompleted
        } else {
            SetupEvent::Reset
        });
    }

    /// Screenshots: the state right after the click (prompt copied).
    #[cfg(test)]
    pub fn force_prompt_ready(&mut self) {
        self.phase = SetupPhase::PromptReady { copied: true };
        self.note = Some(Ok("Setup prompt copied. Paste it into your agent.".into()));
    }

    /// Screenshots: jump straight to the live checklist.
    #[cfg(test)]
    pub fn force_connected(&mut self) {
        self.phase = SetupPhase::AgentConnected;
    }

    pub fn on_agent_contact(&mut self) {
        self.refresh_webhook();
        self.phase = self.phase.next(SetupEvent::AgentContact);
    }

    /// Handles `ConnectAgent`, `Handshake`, `OpenAgent`, `AgentOpened`.
    pub fn update(&mut self, msg: Message) -> Task<Message> {
        match msg {
            Message::ConnectAgent => {
                // Writes one small file and runs `pbcopy`: fast, but keep it off the UI thread anyway.
                return Task::perform(
                    async {
                        daily_agentlink::handshake(
                            &daily_agentlink::setup_dir(),
                            &daily_agentlink::current_cli(),
                        )
                        .map_err(|e| e.to_string())
                    },
                    Message::Handshake,
                );
            }
            Message::Handshake(r) => {
                let (ev, note) = match &r {
                    Ok(hs) => (
                        SetupEvent::HandshakeDone { copied: hs.copied },
                        Ok(if hs.copied {
                            "Prompt copied. Paste it into your agent (Claude Code, Codex, Grok Bot, …)."
                                .to_owned()
                        } else {
                            format!("Ask your agent to follow {}.", hs.setup_file)
                        }),
                    ),
                    Err(e) => (SetupEvent::HandshakeFailed, Err(e.clone())),
                };
                self.phase = self.phase.next(ev);
                self.note = Some(note);
                self.handshake = r.ok();
            }
            Message::OpenAgent(target) => {
                let Some(prompt) = self.handshake.as_ref().map(|h| h.prompt.clone()) else {
                    return Task::none();
                };
                // Writes a small file and runs `open`/`pbcopy`: keep it off the UI thread.
                return Task::perform(
                    async move {
                        daily_agentlink::open_agent(target, &daily_agentlink::setup_dir(), &prompt)
                            .map_err(|e| e.to_string())
                    },
                    move |r| Message::AgentOpened(target, r),
                );
            }
            Message::AgentOpened(target, r) => {
                self.note = Some(match r {
                    Ok(AgentOpened::Terminal) => Ok(
                        "Terminal opened with Claude Code. Waiting for it to set Quest! up.".into(),
                    ),
                    Ok(AgentOpened::Copied) => Ok(format!(
                        "Prompt copied for {}. Paste it there.",
                        match target {
                            AgentTarget::Codex => "Codex",
                            AgentTarget::GrokBot => "Grok Bot",
                            AgentTarget::ClaudeCode => "Claude Code",
                        }
                    )),
                    Err(e) => Err(e),
                });
            }
            _ => {}
        }
        Task::none()
    }
}

/// How a source looks in the first-run checklist.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mark {
    pub color: iced::Color,
    /// Filled dot (done / needs action / error) or ring (waiting).
    pub filled: bool,
    /// Syncing right now: the active row.
    pub active: bool,
}

/// Checklist palette: cyan = ok/syncing, magenta = waiting or needs action,
/// hot orange only for errors.
pub fn checklist_mark(s: &SourceState) -> Mark {
    let (color, filled, active) = match s {
        SourceState::Ok => (color::OK.get(), true, false),
        SourceState::Syncing => (color::OK.get(), true, true),
        SourceState::Off => (color::ACCENT.get(), false, false),
        SourceState::PermissionNeeded { .. } | SourceState::SetupNeeded { .. } => {
            (color::ACCENT.get(), true, false)
        }
        SourceState::Error { .. } => (color::URGENT.get(), true, false),
    };
    Mark {
        color,
        filled,
        active,
    }
}

/// The live checklist while the agent configures Nod: one row per source the
/// agent has declared (none are built in), then the agent webhook. Nothing
/// to click.
fn setup_checklist<'a>(declared: &[Declared], webhook: bool) -> Element<'a, Message> {
    let green = declared.iter().filter(|d| d.status == Status::Ok).count();
    let quest = theme::quest();
    let header = row![
        // Quest: the title sits in the window's banner instead.
        text(if quest { "" } else { CHECKLIST_TITLE })
            .size(size::BODY)
            .font(theme::SANS_SEMIBOLD)
            .width(Length::Fill),
        // No counter until there is something to count.
        (!declared.is_empty()).then(|| {
            container(
                mono(format!("{green}/{}", declared.len()))
                    .size(size::BODY)
                    .font(theme::MONO_BOLD),
            )
            .padding([space::XXS, space::MD])
            .style(theme::counter)
        }),
    ]
    .spacing(space::MD)
    .align_y(Alignment::Center);
    let mut col = column![].spacing(space::MD);
    // Quest with nothing to count: the header would be an empty row.
    if !(quest && declared.is_empty()) {
        col = col.push(header);
    }
    if declared.is_empty() {
        col = col.push(
            column![
                quest_frame::body(super::settings::NO_SOURCES).size(size::BODY),
                quest_frame::body(
                    "It declares the sources it reads for you; each one shows up here."
                )
                .size(size::SMALL)
                .color(color::TEXT_FAINT),
            ]
            .spacing(space::XS),
        );
    }
    for d in declared {
        let (c, detail, detail_color) = match d.status {
            Status::Ok => (color::OK.get(), "ok".to_owned(), color::TEXT_MUTED.get()),
            Status::Stale => (
                color::TEXT_MUTED.get(),
                "stale".to_owned(),
                color::TEXT_MUTED.get(),
            ),
            Status::Error => (
                color::URGENT.get(),
                d.error.clone().unwrap_or_else(|| "error".to_owned()),
                color::URGENT.get(),
            ),
        };
        col = col.push(
            row![
                container(iced::widget::space())
                    .width(Length::Fixed(layout::DOT))
                    .height(Length::Fixed(layout::DOT))
                    .style(theme::status_dot(c, true)),
                quest_frame::body(d.label.clone())
                    .size(size::BODY)
                    .width(Length::Fixed(space::CHECKLIST_LABEL)),
                super::widgets::fit_owned(detail, size::SMALL.get(), detail_color),
            ]
            .spacing(space::MD)
            .align_y(Alignment::Center),
        );
    }
    // The agent webhook: where AI actions (drafts, "Let AI fix it", ask) go.
    let (m, detail, detail_color) = if webhook {
        (
            checklist_mark(&SourceState::Ok),
            "webhook configured".to_owned(),
            color::TEXT_MUTED.get(),
        )
    } else {
        (
            checklist_mark(&SourceState::Off),
            "webhook not set yet".to_owned(),
            color::TEXT_MUTED.get(),
        )
    };
    col = col.push(super::widgets::divider_h());
    col = col.push(
        row![
            container(iced::widget::space())
                .width(Length::Fixed(layout::DOT))
                .height(Length::Fixed(layout::DOT))
                .style(theme::status_dot(m.color, m.filled)),
            quest_frame::body("Agent")
                .size(size::BODY)
                .width(Length::Fixed(space::CHECKLIST_LABEL)),
            super::widgets::fit_owned(detail, size::SMALL.get(), detail_color),
        ]
        .spacing(space::MD)
        .align_y(Alignment::Center),
    );
    if !webhook {
        col = col.push(
            quest_frame::body(
                "Drafts and \"Let AI fix it\" go to your agent. Ask it to save its webhook in \
                 ~/.nod/agent.json; Quest! signs every request.",
            )
            .size(size::SMALL)
            .color(color::TEXT_FAINT),
        );
    }
    if quest {
        return quest_frame::window(CHECKLIST_TITLE, col, space::CHECKLIST);
    }
    container(col)
        .padding(space::XL)
        .width(Length::Fixed(space::CHECKLIST))
        .style(theme::card)
        .into()
}

/// The setup checklist's title (Quest: its window banner).
const CHECKLIST_TITLE: &str = "Your agent is setting up Quest!";
/// The app name on the first-run hero (Quest: its window banner).
const HERO_NAME: &str = daily_core::APP_NAME;
/// Width of the Quest first-run window.
const HERO_WINDOW_W: f32 = 640.0;

/// Centre `el` on the plain window background (v0.5.2: no backdrop art).
fn centred<'a>(el: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(el)
        .center(Length::Fill)
        .padding(space::LG)
        .style(quest_frame::backdrop)
        .into()
}

/// The first-run hero: logo, tagline and the ONE button.
/// `clock` drives the boot reveal.
pub fn view<'a>(
    state: &'a State,
    declared: &[Declared],
    clock: &crate::motion::Clock,
) -> Element<'a, Message> {
    use super::anim;
    use crate::motion;
    if state.phase == SetupPhase::AgentConnected {
        return centred(setup_checklist(declared, state.webhook));
    }
    let reveal = |i: usize| motion::stagger(clock.boot, i + 2, clock.now);
    let logo = container(text("◆").size(size::BODY).color(color::TEXT_ON_ACCENT))
        .center(Length::Fixed(layout::HERO_LOGO))
        .style(theme::logo_hero);
    let quest = theme::quest();
    let title = column![
        // Quest: the name sits in the window's banner instead.
        (!quest).then(|| text(HERO_NAME).size(size::PAGE).font(theme::SANS_BOLD)),
        quest_frame::body("Mail, calendar and code, triaged by your own local AI.")
            .size(size::BODY)
            .color(color::TEXT_MUTED),
    ]
    .spacing(space::SM)
    .align_x(Alignment::Center);
    let cta = button(
        text("Connect your local agent")
            .size(size::BODY)
            .font(theme::SANS_SEMIBOLD),
    )
    .padding([space::MD, space::XL])
    .style(theme::button_primary)
    .on_press(Message::ConnectAgent);
    let mut col = column![
        anim::enter(logo, reveal(0), color::BG.get()),
        Space::new().height(Length::Fixed(space::XL)),
        anim::enter(title, reveal(1), color::BG.get()),
        Space::new().height(Length::Fixed(space::XXL)),
        anim::enter(cta, reveal(2), color::BG.get()),
    ]
    .align_x(Alignment::Center);

    match state.phase {
        SetupPhase::FirstRun | SetupPhase::Complete => {}
        SetupPhase::PromptReady { .. } => {
            let mut actions = row![].spacing(space::SM);
            for t in AgentTarget::ALL {
                actions = actions.push(
                    button(text(t.label()).size(size::SMALL))
                        .padding([space::XS, space::MD])
                        .style(theme::button_ghost)
                        .on_press(Message::OpenAgent(t)),
                );
            }
            col = col.push(Space::new().height(Length::Fixed(space::LG)));
            col = col.push(actions);
        }
        SetupPhase::AgentConnected => {}
    }
    // Feedback appears only after a click.
    match &state.note {
        Some(Ok(line)) => {
            col = col.push(Space::new().height(Length::Fixed(space::MD)));
            col = col.push(muted(line.as_str()).font(theme::SANS));
        }
        Some(Err(e)) => {
            col = col.push(Space::new().height(Length::Fixed(space::MD)));
            col = col.push(text(e.as_str()).size(size::SMALL).color(color::URGENT));
        }
        _ => {}
    }
    // After the click: where AI actions will go.
    if !state.webhook && matches!(state.phase, SetupPhase::PromptReady { .. }) {
        col = col.push(Space::new().height(Length::Fixed(space::MD)));
        col = col.push(
            quest_frame::body(
                "Your agent also saves its webhook in ~/.nod/agent.json, \
                 so drafts and Fix go to it.",
            )
            .size(size::SMALL)
            .color(color::TEXT_FAINT),
        );
    }
    if quest {
        return centred(quest_frame::window(
            HERO_NAME,
            container(col).center_x(Length::Fill),
            HERO_WINDOW_W,
        ));
    }
    centred(col)
}

#[cfg(test)]
mod tests {
    use super::*;
    use daily_core::Permission;

    #[test]
    fn checklist_palette() {
        assert_eq!(checklist_mark(&SourceState::Ok).color, color::OK.get());
        let syncing = checklist_mark(&SourceState::Syncing);
        assert!(syncing.active && syncing.color == color::OK.get());
        let waiting = checklist_mark(&SourceState::Off);
        assert!(!waiting.filled && waiting.color == color::ACCENT.get());
        let perm = SourceState::PermissionNeeded {
            permission: Permission::Calendar,
            binary: String::new(),
        };
        assert_eq!(checklist_mark(&perm).color, color::ACCENT.get());
        let err = SourceState::Error {
            message: "x".into(),
        };
        assert_eq!(checklist_mark(&err).color, color::URGENT.get());
        // Only the syncing row is active.
        assert!(!checklist_mark(&perm).active && !checklist_mark(&err).active);
    }
}
