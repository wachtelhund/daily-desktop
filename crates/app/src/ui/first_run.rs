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
use crate::theme::{self, color, layout, radius, size, space};
use daily_agentlink::{AgentOpened, AgentTarget, SetupEvent, SetupPhase};
use daily_core::{Snapshot, SourceState};
use iced::widget::{Space, button, column, container, row, stack, text};
use iced::{Alignment, Element, Length, Task};

pub type HandshakeResult = Result<daily_agentlink::Handshake, String>;

pub struct State {
    /// First-run state machine (only `Complete` is persisted, as `snap.setup_complete`).
    phase: SetupPhase,
    /// The last handshake (its prompt feeds the open-agent actions).
    handshake: Option<daily_agentlink::Handshake>,
    /// One line of feedback under the first-run button.
    note: Option<Result<String, String>>,
    /// The agent's webhook config (`~/.daily/agent.json`) exists: AI actions
    /// (drafts, "Let AI fix it", ask) can reach the agent. Presence only; the
    /// file is never read here.
    pub webhook: bool,
}

/// Whether `~/.daily/agent.json` exists (follows `DAILY_HOME`). Tests and
/// screenshots never look at the real home.
fn webhook_configured() -> bool {
    #[cfg(test)]
    {
        false
    }
    #[cfg(not(test))]
    {
        daily_agentlink::setup::home_dir()
            .join("agent.json")
            .is_file()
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

/// How a source looks in the first-run checklist.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Mark {
    pub color: iced::Color,
    /// Filled dot (done / needs action / error) or ring (waiting).
    pub filled: bool,
    /// Syncing right now: the active row, its dot glows.
    pub active: bool,
}

/// Checklist palette: cyan = ok/syncing, magenta = waiting or needs action,
/// hot orange only for errors.
pub fn checklist_mark(s: &SourceState) -> Mark {
    let (color, filled, active) = match s {
        SourceState::Ok => (color::CYAN, true, false),
        SourceState::Syncing => (color::CYAN, true, true),
        SourceState::Off => (color::MAGENTA, false, false),
        SourceState::PermissionNeeded { .. } | SourceState::SetupNeeded { .. } => {
            (color::MAGENTA, true, false)
        }
        SourceState::Error { .. } => (color::ORANGE, true, false),
    };
    Mark {
        color,
        filled,
        active,
    }
}

/// The live checklist while the agent configures Daily: one row per source, nothing to click.
fn setup_checklist(snap: &Snapshot, webhook: bool) -> Element<'_, Message> {
    let (green, total) = daily_agentlink::state::progress(&snap.sources);
    let mut col = column![
        row![
            text("Your agent is setting up Daily")
                .size(size::TITLE)
                .font(theme::SANS_SEMIBOLD)
                .width(Length::Fill),
            container(
                mono(format!("{green}/{total}"))
                    .size(size::TITLE)
                    .font(theme::MONO_BOLD)
            )
            .padding([space::XXS, space::MD])
            .style(theme::counter),
        ]
        .spacing(space::MD)
        .align_y(Alignment::Center)
    ]
    .spacing(space::MD);
    for kind in daily_core::SourceKind::ALL {
        let status = snap.sources.iter().find(|s| s.kind == kind);
        let state = status
            .filter(|s| s.enabled)
            .map_or(SourceState::Off, |s| s.state.clone());
        let m = checklist_mark(&state);
        let detail = if state == SourceState::Off {
            "waiting".to_owned()
        } else {
            state.describe()
        };
        let detail_color = match state {
            SourceState::Error { .. } => color::ORANGE,
            _ if state.needs_action() => color::MAGENTA,
            _ => color::TEXT_MUTED,
        };
        col = col.push(
            row![
                container(iced::widget::space())
                    .width(Length::Fixed(layout::DOT))
                    .height(Length::Fixed(layout::DOT))
                    .style(theme::status_dot(m.color, m.filled, m.active)),
                text(kind.label())
                    .size(size::BODY)
                    .width(Length::Fixed(space::CHECKLIST_LABEL)),
                super::widgets::fit_owned(detail, size::SMALL, detail_color),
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
            color::TEXT_MUTED,
        )
    } else {
        (
            checklist_mark(&SourceState::Off),
            "webhook not set yet".to_owned(),
            color::TEXT_MUTED,
        )
    };
    col = col.push(super::widgets::divider_h());
    col = col.push(
        row![
            container(iced::widget::space())
                .width(Length::Fixed(layout::DOT))
                .height(Length::Fixed(layout::DOT))
                .style(theme::status_dot(m.color, m.filled, m.active)),
            text("Agent")
                .size(size::BODY)
                .width(Length::Fixed(space::CHECKLIST_LABEL)),
            super::widgets::fit_owned(detail, size::SMALL, detail_color),
        ]
        .spacing(space::MD)
        .align_y(Alignment::Center),
    );
    if !webhook {
        col = col.push(
            text(
                "Drafts and \"Let AI fix it\" go to your agent. Ask it to save its webhook in \
                 ~/.daily/agent.json; Daily signs every request.",
            )
            .size(size::CAPTION)
            .color(color::TEXT_FAINT),
        );
    }
    container(col)
        .padding(space::XL)
        .width(Length::Fixed(space::CHECKLIST))
        .style(theme::card)
        .into()
}

/// Centre `el` in the sky above the horizon (the horizon frames it).
fn above_horizon<'a>(el: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    let sky = (super::horizon::HORIZON * 1000.0) as u16;
    column![
        container(el)
            .center(Length::Fill)
            .padding(space::LG)
            .height(Length::FillPortion(sky)),
        Space::new().height(Length::FillPortion(1000 - sky)),
    ]
    .into()
}

/// The first-run hero: logo, tagline and the ONE button over the horizon.
/// `clock` drives the boot reveal, grid drift and the button's flowing edge.
pub fn view<'a>(
    state: &'a State,
    snap: &'a Snapshot,
    clock: &crate::motion::Clock,
) -> Element<'a, Message> {
    use super::anim;
    use crate::motion::{self, dur};
    let phase = motion::cycle(clock.boot, dur::DRIFT, clock.now);
    let bg = super::horizon::view(phase);
    if state.phase == SetupPhase::AgentConnected {
        let content = above_horizon(setup_checklist(snap, state.webhook));
        return stack![bg, content].into();
    }
    let reveal = |i: usize| motion::stagger(clock.boot, i + 2, clock.now);
    let logo = container(text("◆").size(size::HEADLINE).color(color::TEXT_ON_ACCENT))
        .center(Length::Fixed(layout::HERO_LOGO))
        .style(theme::logo_hero);
    let title = column![
        text("daily").size(size::DISPLAY).font(theme::SANS_BOLD),
        text("Mail, calendar and code, triaged by your own local AI.")
            .size(size::SUBTITLE)
            .color(color::TEXT_MUTED),
    ]
    .spacing(space::SM)
    .align_x(Alignment::Center);
    let flow = motion::cycle(clock.boot, dur::FLOW, clock.now);
    let cta = container(
        button(
            text("Connect your local agent")
                .size(size::TITLE)
                .font(theme::SANS_SEMIBOLD),
        )
        .padding([space::MD, space::XXL])
        .style(theme::button_primary)
        .on_press(Message::ConnectAgent),
    )
    .padding(1.5)
    .style(theme::edge_flow(flow, radius::MD + 1.5));
    let mut col = column![
        anim::rise(logo, reveal(0)),
        Space::new().height(Length::Fixed(space::XL)),
        anim::rise(title, reveal(1)),
        Space::new().height(Length::Fixed(space::XXL)),
        anim::rise(cta, reveal(2)),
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
            col = col.push(muted(line.as_str()));
        }
        Some(Err(e)) => {
            col = col.push(Space::new().height(Length::Fixed(space::MD)));
            col = col.push(text(e.as_str()).size(size::SMALL).color(color::ORANGE));
        }
        _ => {}
    }
    // After the click: where AI actions will go.
    if !state.webhook && matches!(state.phase, SetupPhase::PromptReady { .. }) {
        col = col.push(Space::new().height(Length::Fixed(space::MD)));
        col = col.push(
            text(
                "Your agent also saves its webhook in ~/.daily/agent.json, \
                 so drafts and Fix go to it.",
            )
            .size(size::CAPTION)
            .color(color::TEXT_FAINT),
        );
    }
    let content = above_horizon(col);
    stack![bg, content].into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use daily_core::Permission;

    #[test]
    fn checklist_palette() {
        assert_eq!(checklist_mark(&SourceState::Ok).color, color::CYAN);
        let syncing = checklist_mark(&SourceState::Syncing);
        assert!(syncing.active && syncing.color == color::CYAN);
        let waiting = checklist_mark(&SourceState::Off);
        assert!(!waiting.filled && waiting.color == color::MAGENTA);
        let perm = SourceState::PermissionNeeded {
            permission: Permission::Calendar,
            binary: String::new(),
        };
        assert_eq!(checklist_mark(&perm).color, color::MAGENTA);
        let err = SourceState::Error {
            message: "x".into(),
        };
        assert_eq!(checklist_mark(&err).color, color::ORANGE);
        // Only the syncing dot glows.
        assert!(!checklist_mark(&perm).active && !checklist_mark(&err).active);
    }
}
