//! "Sync now" (v0.4.1): one button in the top bar (and the palette command)
//! that syncs every source and asks the agent for fresh matters.
//!
//! It is disabled while a sync is in flight and for [`COOLDOWN`] after the
//! last one, with a live countdown; the request shows in the activity tray
//! as "Syncing everything".

use std::time::{Duration, Instant};

use crate::ui::widgets::text;
use iced::widget::{button, container, row, tooltip};
use iced::{Alignment, Element};

use super::widgets::mono;
use super::{App, Message};
use crate::motion;
use crate::theme::{self, color, size, space};

/// The shortest gap between two syncs started by hand.
pub const COOLDOWN: Duration = Duration::from_secs(120);

/// "Syncing…" holds at most this long without the agent's result for the request
/// (then "No answer · Retry"). Matches dd-link's `agent::SYNC_STALE_SECS`.
pub const TIMEOUT: Duration = Duration::from_secs(120);

/// Title of the tray row for a sync.
pub const TITLE: &str = "Syncing everything";

#[derive(Debug, Default)]
pub struct SyncNow {
    /// When the last sync was started from here.
    pub started: Option<Instant>,
    /// Its request id (tray row), if it went through the agent outbox.
    pub request_id: Option<String>,
    /// Running at the last look (to catch running -> finished).
    pub was_running: bool,
    /// When the last sync finished: the button shows a check for a moment.
    pub finished: Option<Instant>,
}

/// Can "Sync now" run?
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    Ready,
    /// A sync is in flight.
    Running,
    /// Wait this long.
    Cooling(Duration),
    /// The last sync failed: offer a retry.
    Failed,
    /// No result for the request within [`TIMEOUT`]: offer a retry.
    TimedOut,
}

impl Gate {
    /// A press would send a new request.
    pub fn accepts_press(self) -> bool {
        matches!(self, Gate::Ready | Gate::Failed | Gate::TimedOut)
    }
}

impl SyncNow {
    /// The button's state, from the request this button sent (`request_id`) and its tray
    /// row's state only. Never from polled source status, outbox depth or freshness: those
    /// change on their own (background syncs) and made the label flip (0.7.0 bug).
    pub fn gate(&self, now: Instant, row: Option<super::tray::State>) -> Gate {
        let Some(t) = self.started else {
            return Gate::Ready;
        };
        let age = now.saturating_duration_since(t);
        if self.request_id.is_some() {
            match row {
                Some(super::tray::State::Failed) => return Gate::Failed,
                // Sent, no result yet (or the row is not loaded yet right after the press).
                Some(s) if s.live() => {
                    return if age < TIMEOUT {
                        Gate::Running
                    } else {
                        Gate::TimedOut
                    };
                }
                None if age < TIMEOUT => return Gate::Running,
                _ => {}
            }
        }
        if age < COOLDOWN {
            Gate::Cooling(COOLDOWN - age)
        } else {
            Gate::Ready
        }
    }
}

/// "12s", "1m 05s".
pub fn elapsed(d: Duration) -> String {
    let s = d.as_secs();
    if s < 60 {
        format!("{s}s")
    } else {
        format!("{}m {:02}s", s / 60, s % 60)
    }
}

/// "1:42" (rounded up to whole seconds).
pub fn countdown(d: Duration) -> String {
    let s = d.as_secs() + u64::from(d.subsec_nanos() > 0);
    format!("{}:{:02}", s / 60, s % 60)
}

/// The top-bar button: "↻ Sync now", "Syncing…" or "Sync now · 1:42".
pub fn button_view(app: &App) -> Element<'_, Message> {
    let gate = app.sync_gate(app.clock.now);
    let (glyph, label, tip) = match gate {
        Gate::Ready => (
            "↻".to_owned(),
            "Sync now".to_owned(),
            "Sync every source and ask your agent for fresh matters".to_owned(),
        ),
        Gate::Running => (
            super::tray::spinner(app).to_owned(),
            match app.sync_now.started {
                Some(t) => format!(
                    "Syncing… {}",
                    elapsed(app.clock.now.saturating_duration_since(t))
                ),
                None => "Syncing…".to_owned(),
            },
            "A full sync takes a few minutes. It shows in Activity as \u{201c}Syncing everything\u{201d}."
                .to_owned(),
        ),
        Gate::TimedOut => (
            "!".to_owned(),
            "No answer · Retry".to_owned(),
            "Your agent did not answer within 2 minutes. You can try again.".to_owned(),
        ),
        Gate::Failed => (
            "!".to_owned(),
            "Sync failed · Retry".to_owned(),
            app.sync_error()
                .map_or_else(|| "The last sync failed.".to_owned(), |e| format!("The last sync failed: {e}")),
        ),
        Gate::Cooling(d) => (
            "↻".to_owned(),
            format!("Sync now · {}", countdown(d)),
            format!(
                "Synced moments ago. You can sync again in {}.",
                countdown(d)
            ),
        ),
    };
    // Just finished: spinner -> check for a moment.
    let check = app.sync_now.finished.filter(|&t| {
        app.clock.now.saturating_duration_since(t) < motion::dur::DONE_HOLD && gate != Gate::Running
    });
    let ready = gate.accepts_press() && check.is_none();
    let c = if gate == Gate::Running {
        color::ACCENT.get()
    } else if gate == Gate::TimedOut {
        color::TEXT_MUTED.get()
    } else if gate == Gate::Failed {
        color::URGENT.get()
    } else if ready {
        color::ACCENT.get()
    } else {
        color::TEXT_FAINT.get()
    };
    let (glyph, label, c): (Element<'_, Message>, String, iced::Color) = match check {
        Some(_) => (
            mono("✓").size(size::SMALL).color(color::OK.get()).into(),
            "Synced just now".to_owned(),
            color::OK.get(),
        ),
        None => (mono(glyph).size(size::SMALL).color(c).into(), label, c),
    };
    let b = button(
        row![
            glyph,
            text(label).size(size::SMALL).color(if ready {
                color::TEXT
            } else {
                color::TEXT_MUTED
            }),
        ]
        .spacing(space::XS + space::XXS)
        .align_y(Alignment::Center),
    )
    .padding([space::XS, space::MD])
    .style(theme::activity_pill(c))
    .on_press_maybe(ready.then_some(Message::SyncNow));
    tooltip(
        b,
        container(text(tip).size(size::SMALL))
            .padding([space::XS, space::SM])
            .style(theme::tooltip),
        tooltip::Position::Bottom,
    )
    .gap(space::XS)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    use super::super::tray::State as S;

    #[test]
    fn gate_and_countdown() {
        let t = Instant::now();
        let mut s = SyncNow::default();
        assert_eq!(s.gate(t, None), Gate::Ready);
        assert_eq!(
            s.gate(t, Some(S::Running)),
            Gate::Ready,
            "no press, no syncing"
        );
        s.started = Some(t);
        assert_eq!(
            s.gate(t + Duration::from_secs(18), None),
            Gate::Cooling(Duration::from_secs(102))
        );
        assert_eq!(s.gate(t + COOLDOWN, None), Gate::Ready);
        assert_eq!(countdown(Duration::from_secs(102)), "1:42");
        assert_eq!(countdown(Duration::from_millis(59_200)), "1:00");
        assert_eq!(countdown(Duration::from_secs(5)), "0:05");
    }

    /// 0.7.0 bug: the label flipped with polled state. It now holds "Syncing…" across
    /// every tick while the request is in flight, whatever else changes.
    #[test]
    fn stable_while_in_flight_then_result_or_timeout() {
        let t = Instant::now();
        let s = SyncNow {
            started: Some(t),
            request_id: Some("r1".into()),
            ..SyncNow::default()
        };
        for tick in 0..TIMEOUT.as_secs() {
            let now = t + Duration::from_secs(tick);
            for row in [None, Some(S::Queued), Some(S::Sent), Some(S::Running)] {
                assert_eq!(s.gate(now, row), Gate::Running, "tick {tick} {row:?}");
            }
        }
        // The result for that request: back to normal (cooldown, then Sync now).
        assert_eq!(
            s.gate(t + Duration::from_secs(30), Some(S::Done)),
            Gate::Cooling(Duration::from_secs(90))
        );
        assert_eq!(s.gate(t + COOLDOWN, Some(S::Done)), Gate::Ready);
        assert_eq!(
            s.gate(t + Duration::from_secs(5), Some(S::Failed)),
            Gate::Failed
        );
        // No result in time: a calm "No answer · Retry"; the row gone: plain Sync now.
        assert_eq!(s.gate(t + TIMEOUT, Some(S::Sent)), Gate::TimedOut);
        assert_eq!(s.gate(t + TIMEOUT, None), Gate::Ready);
        assert!(Gate::TimedOut.accepts_press() && !Gate::Running.accepts_press());
    }
}
