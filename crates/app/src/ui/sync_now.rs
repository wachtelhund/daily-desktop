//! "Sync now" (v0.4.1): one button in the top bar (and the palette command)
//! that syncs every source and asks the agent for fresh matters.
//!
//! It is disabled while a sync is in flight and for [`COOLDOWN`] after the
//! last one, with a live countdown; the request shows in the activity tray
//! as "Syncing everything".

use std::time::{Duration, Instant};

use iced::widget::{button, container, row, text, tooltip};
use iced::{Alignment, Element};

use super::widgets::mono;
use super::{App, Message};
use crate::motion;
use crate::theme::{self, color, size, space};

/// The shortest gap between two syncs started by hand.
pub const COOLDOWN: Duration = Duration::from_secs(120);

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
}

impl SyncNow {
    pub fn gate(&self, now: Instant, in_flight: bool) -> Gate {
        if in_flight {
            return Gate::Running;
        }
        match self.started {
            Some(t) if now.saturating_duration_since(t) < COOLDOWN => {
                Gate::Cooling(COOLDOWN - now.saturating_duration_since(t))
            }
            _ => Gate::Ready,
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
    // Just finished: spinner -> check for a moment (it pops in).
    let check = app.sync_now.finished.and_then(|t| {
        let since = app.clock.now.saturating_duration_since(t);
        (since < motion::dur::DONE_HOLD && gate != Gate::Running).then(|| {
            motion::Tween::new(t, motion::dur::CHECK, motion::ease::out_back).at(app.clock.now)
        })
    });
    let ready = matches!(gate, Gate::Ready | Gate::Failed) && check.is_none();
    let c = if gate == Gate::Running {
        color::CYAN
    } else if gate == Gate::Failed {
        color::ORANGE
    } else if ready {
        color::VIOLET_LIGHT
    } else {
        color::TEXT_FAINT
    };
    let (glyph, label, c): (Element<'_, Message>, String, iced::Color) = match check {
        Some(p) => (
            super::anim::pop(mono("✓").size(size::SMALL).color(color::CYAN), p),
            "Synced just now".to_owned(),
            color::CYAN,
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
        super::press::press(b),
        container(text(tip).size(size::CAPTION))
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

    #[test]
    fn gate_and_countdown() {
        let t = Instant::now();
        let mut s = SyncNow::default();
        assert_eq!(s.gate(t, false), Gate::Ready);
        assert_eq!(s.gate(t, true), Gate::Running);
        s.started = Some(t);
        assert_eq!(
            s.gate(t + Duration::from_secs(18), false),
            Gate::Cooling(Duration::from_secs(102))
        );
        assert_eq!(s.gate(t + COOLDOWN, false), Gate::Ready);
        assert_eq!(countdown(Duration::from_secs(102)), "1:42");
        assert_eq!(countdown(Duration::from_millis(59_200)), "1:00");
        assert_eq!(countdown(Duration::from_secs(5)), "0:05");
    }
}
