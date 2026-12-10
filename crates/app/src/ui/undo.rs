//! The 5-second Undo toast (v0.10.4): after Resolve (Quest: Complete) and
//! after Snooze, a small toast at the bottom, `Resolved · Undo`,
//! `Snoozed · Undo` (Quest: `Completed · Undo`). Clicking Undo or `⌘Z`
//! restores the exact state from before: the matter's state, its snooze, the
//! open matter page and the list focus (the list order follows from the
//! stable keys, so the card is back in its place).
//!
//! Nothing is sent to the agent by either action: a resolve is the store's
//! close record plus the matter shown done (the agent reads it from the
//! store), a snooze is local only. So Undo reverts locally and completely;
//! there is nothing to defer and no compensating message (see
//! `agent::reopen_matter_in`). One toast at a time: a new action replaces it.
//! The toast fades in and out (instant under Reduce motion).

use super::widgets::{muted, text};
use super::{App, Message};
use crate::motion;
use crate::snooze::Snooze;
use crate::theme::{self, color, size, space};
use chrono::{DateTime, Utc};
use daily_core::matters::MatterState;
use iced::widget::{button, container, row};
use iced::{Alignment, Element, Length};
use std::time::{Duration, Instant};

/// How long the toast offers Undo.
pub const WINDOW: Duration = Duration::from_secs(5);

/// What Undo puts back.
#[derive(Debug, Clone, PartialEq)]
pub enum Undone {
    /// A resolve: the matter's state and `updated_at` from before.
    Resolve {
        state: MatterState,
        updated_at: DateTime<Utc>,
    },
    /// A snooze: the snooze from before (`None`: it was not snoozed).
    Snooze { prev: Option<Snooze> },
}

/// The one toast on screen.
#[derive(Debug, Clone)]
pub struct Toast {
    pub id: String,
    pub what: Undone,
    /// The matter page that was open (by id), and the list focus.
    pub open: Option<String>,
    pub focus: Option<String>,
    pub since: Instant,
}

impl Toast {
    pub fn live(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.since) < WINDOW
    }

    /// `Resolved · Undo` / `Completed · Undo` (Quest) / `Snoozed · Undo`.
    pub fn label(&self) -> &'static str {
        match self.what {
            Undone::Resolve { .. } if theme::quest() => "Completed",
            Undone::Resolve { .. } => "Resolved",
            Undone::Snooze { .. } => "Snoozed",
        }
    }
}

impl App {
    /// Offer Undo for `what` on matter `id` (replaces any toast).
    pub(super) fn offer_undo(&mut self, id: &str, what: Undone, open: Option<String>) {
        let now = Instant::now();
        self.undo = Some(Toast {
            id: id.to_owned(),
            what,
            open,
            focus: self.find.focus.clone(),
            since: now,
        });
        // The toast replaces the top bar's short notice for this action.
        self.notice = None;
        self.clock.keep_until(now + motion::dur::PANEL);
    }

    /// Drop the toast once its 5 s are up (every tick / second); in its
    /// last second keep the frame clock running for the fade-out.
    pub(super) fn expire_undo(&mut self, now: Instant) {
        let Some(t) = &self.undo else { return };
        if !t.live(now) {
            self.undo = None;
        } else if WINDOW.saturating_sub(now.saturating_duration_since(t.since))
            <= Duration::from_millis(1200)
        {
            self.clock.keep_until(t.since + WINDOW);
        }
    }

    /// Undo (the toast's button or `⌘Z`): put everything back.
    pub(super) fn undo_last(&mut self) {
        let Some(t) = self.undo.take().filter(|t| t.live(Instant::now())) else {
            return;
        };
        match t.what {
            Undone::Resolve { state, updated_at } => {
                let Some(m) = self.snap.matters.iter().find(|m| m.id == t.id) else {
                    return;
                };
                let shown = if self.agent_live {
                    match crate::agent::reopen_matter(&t.id, state, updated_at) {
                        Ok(m) => m,
                        Err(e) => {
                            log::warn!("undo resolve: {e}");
                            self.notice = Some("Could not undo");
                            return;
                        }
                    }
                } else {
                    // Demo / tests: no store; show it as it was.
                    let mut m = m.clone();
                    m.state = state;
                    m.updated_at = updated_at;
                    Some(m)
                };
                if let Some(m) = shown {
                    self.show_matter(m);
                }
            }
            Undone::Snooze { prev } => {
                match prev {
                    Some(s) => self.snooze.all.insert(t.id.clone(), s),
                    None => self.snooze.all.remove(&t.id),
                };
                self.snoozes_changed();
            }
        }
        // Back where the user was: the matter page, the focus ring.
        if let Some(id) = &t.open
            && self.matter_open.as_deref() != Some(id.as_str())
            && let Some(mi) = self.snap.matters.iter().position(|m| &m.id == id)
        {
            let _ = self.update(Message::OpenMatter(mi as u32));
        }
        if t.focus.is_some() {
            self.find.focus = t.focus;
        }
        self.notice = None;
    }
}

/// The toast (bottom centre, over the page): `Resolved · Undo`. Takes no
/// clicks outside its own pill.
pub fn view(app: &App) -> Option<Element<'_, Message>> {
    let t = app.undo.as_ref().filter(|t| t.live(app.clock.now))?;
    let undo = button(
        text("Undo")
            .size(size::SMALL)
            .font(theme::SANS_SEMIBOLD)
            .color(color::ACCENT),
    )
    .padding([space::XXS, space::SM])
    .style(theme::button_ghost)
    .on_press(Message::Undo);
    let body = row![
        text(t.label()).size(size::SMALL).font(theme::SANS_SEMIBOLD),
        muted("·").size(size::SMALL),
        undo,
        super::widgets::keys("⌘Z"),
    ]
    .spacing(space::SM)
    .align_y(Alignment::Center);
    let pill: Element<'_, Message> = container(body)
        .padding(iced::Padding {
            top: space::XS,
            bottom: space::XS,
            left: space::MD,
            right: space::SM,
        })
        .style(theme::undo_toast)
        .into();
    // Fade in, and out over the last moments (opacity only; instant under
    // Reduce motion).
    let a = if motion::reduced() {
        1.0
    } else {
        let age = app.clock.now.saturating_duration_since(t.since);
        let fade = motion::dur::PANEL;
        let inn = (age.as_secs_f32() / fade.as_secs_f32()).clamp(0.0, 1.0);
        let left = WINDOW.saturating_sub(age);
        let out = (left.as_secs_f32() / fade.as_secs_f32()).clamp(0.0, 1.0);
        inn.min(out)
    };
    let pill = super::anim::enter(pill, a, color::BG.get());
    Some(
        container(pill)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(iced::alignment::Horizontal::Center)
            .align_y(iced::alignment::Vertical::Bottom)
            .padding(space::XL)
            .into(),
    )
}

/// Snap screens (v0.10.4): the toast after a resolve and after a snooze,
/// shown 1 s in (fully faded in).
#[cfg(test)]
pub fn screens() -> Vec<(&'static str, &'static str, App)> {
    use super::demo;
    use super::snap::demo_app;
    let settle = |mut a: App| {
        let now = a.clock.now;
        if let Some(t) = &mut a.undo {
            t.since = now - Duration::from_secs(1);
        }
        a
    };
    let resolved = {
        let mut a = demo_app(demo::snapshot());
        let mi = super::ongoing::split(&a).0[0];
        let _ = a.update(Message::Resolve(mi));
        settle(a)
    };
    let snoozed = {
        let mut a = demo_app(demo::snapshot());
        a.snooze.fake_now = Some(demo::now());
        let mi = super::ongoing::split(&a).0[0];
        let _ = a.update(Message::Snooze(super::snooze::Msg::Menu(mi)));
        let _ = a.update(Message::Snooze(super::snooze::Msg::Pick(
            crate::snooze::Preset::Tomorrow,
        )));
        settle(a)
    };
    vec![
        (
            "undo-resolved",
            "v0.10.4: Resolved · Undo toast (5 s, ⌘Z)",
            resolved,
        ),
        (
            "undo-snoozed",
            "v0.10.4: Snoozed · Undo toast (5 s, ⌘Z)",
            snoozed,
        ),
    ]
}
