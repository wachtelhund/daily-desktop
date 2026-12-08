//! First-run screen: ONE button and nothing else ("Connect your local agent").
//! After the click: one line of feedback and the open-agent actions; once the
//! agent talks to the control socket, its progress.
//!
//! Extension point owned by the agentlink/link agent. The rest of the UI keeps
//! a [`State`], routes the first-run messages to [`State::update`], feeds bus
//! events to [`State::on_setup_changed`] / [`State::on_agent_contact`], and
//! shows [`view`] (and nothing else) while [`State::is_first_run`].

use super::Message;
use super::widgets::{mono, muted};
use crate::theme::{self, color, size, space};
use daily_agentlink::{AgentOpened, AgentTarget, SetupEvent, SetupPhase};
use daily_core::Snapshot;
use iced::widget::{button, column, container, row, text};
use iced::{Alignment, Element, Length, Task};

pub type HandshakeResult = Result<daily_agentlink::Handshake, String>;

pub struct State {
    /// First-run state machine (only `Complete` is persisted, as `snap.setup_complete`).
    phase: SetupPhase,
    /// The last handshake (its prompt feeds the open-agent actions).
    handshake: Option<daily_agentlink::Handshake>,
    /// One line of feedback under the first-run button.
    note: Option<Result<String, String>>,
}

impl State {
    pub fn new(setup_complete: bool) -> Self {
        Self {
            phase: SetupPhase::initial(setup_complete),
            handshake: None,
            note: None,
        }
    }

    pub fn is_first_run(&self) -> bool {
        self.phase.is_first_run()
    }

    pub fn on_setup_changed(&mut self, complete: bool) {
        self.phase = self.phase.next(if complete {
            SetupEvent::SetupCompleted
        } else {
            SetupEvent::Reset
        });
    }

    pub fn on_agent_contact(&mut self) {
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
                        "Terminal opened with Claude Code. Waiting for it to set Daily up.".into(),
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

pub fn view<'a>(state: &'a State, snap: &'a Snapshot) -> Element<'a, Message> {
    let mut col = column![
        button(
            text("Connect your local agent")
                .size(size::TITLE)
                .font(theme::SANS_SEMIBOLD)
        )
        .padding([space::MD, space::XL])
        .style(theme::button_primary)
        .on_press(Message::ConnectAgent),
    ]
    .spacing(space::LG)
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
            col = col.push(actions);
        }
        SetupPhase::AgentConnected => {
            let (green, total) = daily_agentlink::state::progress(&snap.sources);
            col = col.push(
                row![
                    text("Agent connected").size(size::SMALL).color(color::CYAN),
                    mono(format!("{green}/{total}"))
                        .size(size::SMALL)
                        .color(color::CYAN),
                    muted("sources ready"),
                ]
                .spacing(space::SM)
                .align_y(Alignment::Center),
            );
        }
    }
    // Feedback appears only after a click.
    match &state.note {
        Some(Ok(line)) if state.phase != SetupPhase::AgentConnected => {
            col = col.push(muted(line.as_str()))
        }
        Some(Err(e)) => col = col.push(text(e.as_str()).size(size::SMALL).color(color::ORANGE)),
        _ => {}
    }
    container(col).center(Length::Fill).into()
}
