//! "Copy connection link" (v0.7.0): one button in onboarding and Settings >
//! Agent. The link (with a one-time pairing code) goes straight to the
//! clipboard and is never shown; the user pastes it to their agent, which
//! pairs itself with `nod agent pair` on this Mac. Meanwhile the button area
//! counts down and waits, then shows who connected, or that the link expired.
//!
//! [`Pair`] is pure state; the app runs [`backend`] (dd-update's pairing
//! store) off the UI thread and feeds the answers back.

use super::Message;
use super::connect::Hidden;
use super::widgets::{faint, ghost, mono, primary};
use crate::theme::{color, size, space};
use crate::ui::widgets::text;
use chrono::{DateTime, Utc};
use iced::widget::{Space, column, container, row};
use iced::{Alignment, Element, Length};
use std::time::{Duration, Instant};

/// How often a waiting link asks whether the agent has paired.
pub const POLL: Duration = Duration::from_secs(2);

/// What the pairing store says about the active link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Waiting,
    /// Paired: the agent's name and its webhook host (never the secret).
    Connected {
        name: String,
        host: Option<String>,
    },
    Expired,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum State {
    #[default]
    Idle,
    /// Asking for a link.
    Starting,
    /// Copied; valid until then.
    Waiting {
        until: DateTime<Utc>,
    },
    Connected {
        name: String,
        host: Option<String>,
    },
    Expired,
    Failed(String),
}

#[derive(Debug, Default)]
pub struct Pair {
    pub state: State,
    /// Wall clock for the countdown (moved on every second while waiting).
    pub now: Option<DateTime<Utc>>,
    last_poll: Option<Instant>,
    polling: bool,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Copy,
    /// A new link (to the clipboard) valid until then.
    Started(Result<(Hidden, DateTime<Utc>), String>),
    Status(Result<Status, String>),
}

impl Pair {
    pub fn waiting(&self) -> bool {
        matches!(self.state, State::Waiting { .. })
    }

    /// "Copy connection link" pressed: ask for a link (not twice at once).
    /// A new link always replaces the old one (the store invalidates it).
    pub fn start(&mut self) -> bool {
        if self.state == State::Starting {
            return false;
        }
        self.state = State::Starting;
        self.polling = false;
        self.last_poll = None;
        true
    }

    /// The link is ready (the app puts it on the clipboard).
    pub fn started(&mut self, r: Result<DateTime<Utc>, String>, now: DateTime<Utc>) {
        self.now = Some(now);
        self.state = match r {
            Ok(until) => State::Waiting { until },
            Err(e) => State::Failed(e),
        };
    }

    /// Once a second while waiting: expire on time; `true` = poll now.
    pub fn second(&mut self, wall: DateTime<Utc>, now: Instant) -> bool {
        self.now = Some(wall);
        let State::Waiting { until } = self.state else {
            return false;
        };
        if wall >= until {
            self.state = State::Expired;
            return false;
        }
        let due = self
            .last_poll
            .is_none_or(|t| now.saturating_duration_since(t) >= POLL);
        if due && !self.polling {
            self.polling = true;
            self.last_poll = Some(now);
            return true;
        }
        false
    }

    /// The store's answer. Returns the connected agent's name once.
    pub fn status(&mut self, r: Result<Status, String>) -> Option<String> {
        self.polling = false;
        // Only a waiting link moves on (a new Copy may have started since).
        if !self.waiting() {
            return None;
        }
        match r {
            // A failed poll is retried on the next one.
            Err(_) | Ok(Status::Waiting) => None,
            Ok(Status::Expired) => {
                self.state = State::Expired;
                None
            }
            Ok(Status::Connected { name, host }) => {
                self.state = State::Connected {
                    name: name.clone(),
                    host,
                };
                Some(name)
            }
        }
    }

    /// Time left on a waiting link.
    pub fn remaining(&self) -> Option<Duration> {
        let State::Waiting { until } = self.state else {
            return None;
        };
        let now = self.now?;
        Some((until - now).to_std().unwrap_or_default())
    }
}

/// `14:05`.
pub fn mmss(d: Duration) -> String {
    let s = d.as_secs();
    format!("{}:{:02}", s / 60, s % 60)
}

/// dd-update's pairing store (`pair.start`, `pair.status`). Blocking: the app
/// calls it off the UI thread. The link is only ever handed to the clipboard.
pub mod backend {
    use super::Status;
    use crate::ui::connect::Hidden;
    use chrono::{DateTime, Utc};

    /// A new one-time link (the previous one stops working at once).
    #[cfg(not(test))]
    pub fn start() -> Result<(Hidden, DateTime<Utc>), String> {
        let now = Utc::now().timestamp();
        let s =
            daily_connection::pair::start(&crate::agent::dir(), now).map_err(|e| e.to_string())?;
        let until = DateTime::from_timestamp(s.expires_at, 0).ok_or("bad expiry time")?;
        Ok((Hidden::new(s.link), until))
    }

    #[cfg(not(test))]
    pub fn status() -> Result<Status, String> {
        use daily_connection::pair::Status as S;
        let now = Utc::now().timestamp();
        Ok(
            match daily_connection::pair::status(&crate::agent::dir(), now)
                .map_err(|e| e.to_string())?
            {
                S::Waiting { .. } => Status::Waiting,
                S::Connected {
                    agent_name, host, ..
                } => Status::Connected {
                    name: agent_name,
                    host: (!host.is_empty()).then_some(host),
                },
                // Expired, burned by wrong codes, or cleared: copy a new one.
                S::Expired { .. } | S::None => Status::Expired,
            },
        )
    }

    // Tests and snapshots never touch ~/.nod.
    #[cfg(test)]
    pub fn start() -> Result<(Hidden, DateTime<Utc>), String> {
        Err("not in tests".into())
    }

    #[cfg(test)]
    pub fn status() -> Result<Status, String> {
        Err("not in tests".into())
    }
}

// --- View -------------------------------------------------------------------------------

/// The button and its state lines. `lead`: the main action here (a primary
/// button); otherwise a quiet one (Settings with an agent connected).
pub fn view<'a>(p: &'a Pair, lead: bool) -> Element<'a, Message> {
    let label = match p.state {
        State::Waiting { .. } | State::Expired => "Copy a new link",
        _ => "Copy connection link",
    };
    let press = (p.state != State::Starting).then_some(Message::Pair(Msg::Copy));
    let button = if lead && !matches!(p.state, State::Connected { .. }) {
        primary(label, press)
    } else {
        ghost(label, press)
    };
    let small = |s: String, c: iced::Color| -> Element<'a, Message> {
        text(s).size(size::SMALL).color(c).into()
    };
    let lines: Element<'a, Message> = match &p.state {
        State::Idle => {
            faint("Paste it to your agent. It sets itself up; you approve what it does.")
                .size(size::SMALL)
                .into()
        }
        State::Starting => small("Creating a link…".into(), color::TEXT_MUTED.get()),
        State::Waiting { .. } => column![
            small(
                "Link copied. Valid 15 minutes, one use.".into(),
                color::TEXT.get()
            ),
            row![
                text("Waiting for your agent…")
                    .size(size::SMALL)
                    .color(color::TEXT_MUTED),
                mono(p.remaining().map(mmss).unwrap_or_default())
                    .size(size::SMALL)
                    .color(color::TEXT_FAINT),
            ]
            .spacing(space::SM)
            .align_y(Alignment::Center),
        ]
        .spacing(space::XXS)
        .into(),
        State::Connected { name, host } => {
            let mut r = row![
                container(Space::new().width(8).height(8)).style(|_: &iced::Theme| {
                    container::Style {
                        background: Some(color::OK.into()),
                        border: iced::border::rounded(4),
                        ..container::Style::default()
                    }
                }),
                text(format!("Connected: {name}")).size(size::BODY),
            ]
            .spacing(space::SM)
            .align_y(Alignment::Center);
            if let Some(h) = host {
                r = r.push(mono(h.as_str()).size(size::SMALL).color(color::TEXT_FAINT));
            }
            r.into()
        }
        State::Expired => small(
            "Link expired. Copy a new one.".into(),
            color::TEXT_MUTED.get(),
        ),
        State::Failed(e) => small(e.clone(), color::URGENT.get()),
    };
    column![row![button].width(Length::Fill), lines]
        .spacing(space::SM)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t0() -> DateTime<Utc> {
        DateTime::from_timestamp(1_765_000_000, 0).unwrap()
    }

    fn waiting() -> (Pair, Instant) {
        let mut p = Pair::default();
        assert!(p.start());
        assert!(!p.start(), "not twice while starting");
        p.started(Ok(t0() + chrono::Duration::minutes(15)), t0());
        (p, Instant::now())
    }

    #[test]
    fn copy_waits_with_a_countdown_and_polls_every_two_seconds() {
        let (mut p, i) = waiting();
        assert_eq!(p.remaining().map(mmss).as_deref(), Some("15:00"));
        assert!(p.second(t0() + chrono::Duration::seconds(1), i));
        // In flight: no second poll; answered, then due again after POLL.
        assert!(!p.second(t0() + chrono::Duration::seconds(2), i + POLL));
        assert_eq!(p.status(Ok(Status::Waiting)), None);
        assert!(!p.second(t0(), i + Duration::from_secs(1)));
        assert!(p.second(t0() + chrono::Duration::seconds(3), i + POLL));
        assert_eq!(p.remaining().map(mmss).as_deref(), Some("14:57"));
    }

    #[test]
    fn pairing_completes_once_with_the_agents_name() {
        let (mut p, i) = waiting();
        p.second(t0(), i);
        let done = Status::Connected {
            name: "Atlas".into(),
            host: Some("agent.example.invalid".into()),
        };
        assert_eq!(p.status(Ok(done.clone())), Some("Atlas".into()));
        assert!(matches!(&p.state, State::Connected { name, .. } if name == "Atlas"));
        // No longer waiting: no more polls, a late answer changes nothing.
        assert!(!p.second(t0(), i + POLL));
        assert_eq!(p.status(Ok(done)), None);
    }

    #[test]
    fn a_link_expires_on_time_or_when_the_store_says_so() {
        let (mut p, i) = waiting();
        assert!(!p.second(t0() + chrono::Duration::minutes(15), i));
        assert_eq!(p.state, State::Expired);
        let (mut p, i) = waiting();
        p.second(t0(), i);
        p.status(Ok(Status::Expired));
        assert_eq!(p.state, State::Expired);
        // Copy again: a new link.
        assert!(p.start());
        assert_eq!(p.state, State::Starting);
    }

    #[test]
    fn a_failed_start_says_why_and_a_failed_poll_retries() {
        let mut p = Pair::default();
        p.start();
        p.started(Err("Nod is not running".into()), t0());
        assert_eq!(p.state, State::Failed("Nod is not running".into()));
        let (mut p, i) = waiting();
        p.second(t0(), i);
        assert_eq!(p.status(Err("socket busy".into())), None);
        assert!(p.waiting());
        assert!(p.second(t0(), i + POLL));
    }

    #[test]
    fn the_link_is_never_printed() {
        let m = Msg::Started(Ok((
            Hidden::new("https://x.invalid/#nod-pair=NODP-TEST"),
            t0(),
        )));
        assert!(!format!("{m:?}").contains("NODP"));
    }
}
