//! Agent connection: the onboarding sheet (one button, "Copy connection
//! link") and the Settings > Agent status card (v0.8.0): agent name, webhook
//! host, last answer, last delivery, pending/retrying, Test connection, and
//! the link again to re-pair. The link is the only way to connect from the
//! UI (`nod agent connect` stays for ops).

use super::Message;
use super::widgets::{faint, ghost, mono, muted, primary};
use crate::theme::{self, color, size, space};
use crate::ui::widgets::text;
use chrono::{DateTime, Local, Utc};
use iced::widget::{Space, column, container, row};
use iced::{Alignment, Element, Length};

/// A secret (or a link with a pairing code) in memory: never printed.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Hidden(String);

impl Hidden {
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Hidden {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Hidden(…)")
    }
}

/// One "Test connection" answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ping {
    pub ok: bool,
    pub http: Option<u16>,
    pub latency_ms: u64,
    pub error: Option<String>,
}

impl Ping {
    pub fn line(&self) -> String {
        match (self.ok, self.http, &self.error) {
            (true, Some(h), _) => format!("Connected · HTTP {h} · {} ms", self.latency_ms),
            (true, None, _) => format!("Connected · {} ms", self.latency_ms),
            (false, Some(h), _) => format!("Your agent answered HTTP {h}"),
            (false, None, Some(e)) => format!("No answer: {e}"),
            (false, None, None) => "No answer".to_owned(),
        }
    }
}

/// The last delivery attempt from the outbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delivery {
    pub ok: bool,
    pub at: DateTime<Utc>,
    pub error: Option<String>,
}

/// What the status card shows (no secret, no full URL).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Status {
    pub name: String,
    /// The webhook URL's host only.
    pub host: Option<String>,
    /// The last result received from the agent.
    pub last_answered: Option<DateTime<Utc>>,
    pub last_delivery: Option<Delivery>,
    pub pending: usize,
    pub retrying: usize,
}

#[derive(Debug, Clone)]
pub enum Msg {
    /// Close the onboarding sheet ("Later" / "Done").
    Close,
    Loaded(Option<Status>),
    /// "Test connection": one signed ping now.
    Test,
    Tested(Result<Ping, String>),
}

/// The connection status and the ping. Blocking: the app calls them off the
/// UI thread. Never returns a secret or the full webhook URL.
pub mod backend {
    use super::{Ping, Status};

    /// `None`: no agent connected.
    #[cfg(not(test))]
    pub fn status() -> Option<Status> {
        let c = daily_connection::load(&crate::agent::dir())
            .ok()
            .flatten()?;
        let counts = daily_store::Store::open(&daily_store::default_path())
            .and_then(|s| s.outbox_counts())
            .ok();
        let host = daily_connection::pair::host_of(&c.webhook_url);
        Some(Status {
            name: c.display_name(),
            host: (!host.is_empty()).then_some(host),
            // Last answer / last delivery outcome: dd-link's status data.
            last_answered: None,
            last_delivery: counts
                .as_ref()
                .and_then(|c| c.last_delivery)
                .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
                .map(|at| super::Delivery {
                    ok: true,
                    at,
                    error: None,
                }),
            pending: counts.as_ref().map_or(0, |c| c.pending),
            retrying: counts.as_ref().map_or(0, |c| c.retrying),
        })
    }

    #[cfg(not(test))]
    pub fn ping() -> Result<Ping, String> {
        let v = crate::connect::ping().map_err(|e| e.to_string())?;
        Ok(Ping {
            ok: v["ok"].as_bool().unwrap_or(false),
            http: v["http"].as_u64().and_then(|h| u16::try_from(h).ok()),
            latency_ms: v["latency_ms"].as_u64().unwrap_or(0),
            error: v["error"].as_str().map(str::to_owned),
        })
    }

    // Tests and snapshots never touch ~/.nod, the Keychain or the network.
    #[cfg(test)]
    pub fn status() -> Option<Status> {
        None
    }

    #[cfg(test)]
    pub fn ping() -> Result<Ping, String> {
        Err("not in tests".into())
    }
}

// --- View -------------------------------------------------------------------------------

/// "Last delivery: ok 2m ago" / "Last delivery failed 3m ago: …".
pub fn delivery_line(d: &Delivery, now: DateTime<Local>) -> String {
    let ago = super::ongoing::ago(d.at, now);
    match (d.ok, &d.error) {
        (true, _) => format!("Last delivery: ok {ago}"),
        (false, Some(e)) => format!("Last delivery failed {ago}: {e}"),
        (false, None) => format!("Last delivery failed {ago}"),
    }
}

/// "2 pending · 1 retrying" (`None` when nothing waits).
pub fn queue_line(s: &Status) -> Option<String> {
    let mut parts = Vec::new();
    if s.pending > 0 {
        parts.push(format!("{} pending", s.pending));
    }
    if s.retrying > 0 {
        parts.push(format!("{} retrying", s.retrying));
    }
    (!parts.is_empty()).then(|| parts.join(" · "))
}

fn dot<'a>(c: iced::Color) -> Element<'a, Message> {
    container(Space::new().width(8).height(8))
        .style(move |_: &iced::Theme| container::Style {
            background: Some(c.into()),
            border: iced::border::rounded(4),
            ..container::Style::default()
        })
        .into()
}

/// Settings > Agent with an agent connected.
pub fn status_card<'a>(
    s: &'a Status,
    ping: Option<&'a Option<Result<Ping, String>>>,
    pair: &'a super::pair::Pair,
    now: DateTime<Local>,
) -> Element<'a, Message> {
    let failed = s.last_delivery.as_ref().is_some_and(|d| !d.ok);
    let mut head = row![
        dot(if failed {
            color::URGENT.get()
        } else {
            color::OK.get()
        }),
        text(s.name.as_str())
            .size(size::BODY)
            .font(theme::SANS_SEMIBOLD),
    ]
    .spacing(space::SM)
    .align_y(Alignment::Center);
    if let Some(h) = &s.host {
        head = head.push(mono(h.as_str()).size(size::SMALL).color(color::TEXT_FAINT));
    }
    let answered = match s.last_answered {
        Some(t) => format!("Last answered {}", super::ongoing::ago(t, now)),
        None => "No answer from your agent yet".to_owned(),
    };
    let mut facts = column![muted(answered).size(size::SMALL)].spacing(space::XXS);
    if let Some(d) = &s.last_delivery {
        facts = facts.push(
            text(delivery_line(d, now))
                .size(size::SMALL)
                .color(if d.ok {
                    color::TEXT_MUTED
                } else {
                    color::URGENT
                }),
        );
    }
    if let Some(q) = queue_line(s) {
        facts = facts.push(faint(q).size(size::SMALL));
    }
    let testing = matches!(ping, Some(None));
    let result: Element<'a, Message> = match ping {
        Some(None) => faint("Testing…").size(size::SMALL).into(),
        Some(Some(Ok(p))) => text(p.line())
            .size(size::SMALL)
            .color(if p.ok { color::OK } else { color::URGENT })
            .into(),
        Some(Some(Err(e))) => text(e.as_str())
            .size(size::SMALL)
            .color(color::URGENT)
            .into(),
        None => Space::new().into(),
    };
    column![
        head,
        facts,
        row![
            ghost(
                "Test connection",
                (!testing).then_some(Message::Connect(Msg::Test))
            ),
            result,
        ]
        .spacing(space::MD)
        .align_y(Alignment::Center),
        // Re-pair / rotate the secret: a new link any time.
        super::pair::view(pair, false),
    ]
    .spacing(space::MD)
    .into()
}

/// The onboarding sheet (first start without an agent): the link only.
pub fn sheet<'a>(pair: &'a super::pair::Pair) -> Element<'a, Message> {
    use crate::theme::{layout, overlay, radius};
    let connected = matches!(pair.state, super::pair::State::Connected { .. });
    let close = if connected {
        primary("Done", Some(Message::Connect(Msg::Close)))
    } else {
        ghost("Later", Some(Message::Connect(Msg::Close)))
    };
    let body = column![
        column![
            text("Connect your agent")
                .size(size::PAGE)
                .font(theme::SANS_BOLD),
            muted(
                "Copy the link and paste it to your agent (Grok Bot, Claude, …). It sets \
                 itself up. Nothing happens outside Quest! until you approve it."
            )
            .size(size::BODY),
        ]
        .spacing(space::XS),
        super::pair::view(pair, true),
        row![Space::new().width(Length::Fill), close],
    ]
    .spacing(space::XL);
    container(
        container(body)
            .padding(space::XL)
            .width(Length::Fill)
            .style(theme::glass(radius::LG)),
    )
    .padding(overlay::EDGE_W)
    .width(Length::Fixed(layout::HELP_W))
    .style(theme::gradient_edge(radius::LG, true))
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(min: i64) -> (DateTime<Utc>, DateTime<Local>) {
        let now = DateTime::from_timestamp(1_765_000_000, 0).unwrap();
        (
            now - chrono::Duration::minutes(min),
            now.with_timezone(&Local),
        )
    }

    #[test]
    fn delivery_lines_say_ok_or_why_it_failed() {
        let (t, now) = at(3);
        let ok = Delivery {
            ok: true,
            at: t,
            error: None,
        };
        assert!(delivery_line(&ok, now).starts_with("Last delivery: ok "));
        let bad = Delivery {
            ok: false,
            at: t,
            error: Some("HTTP 502".into()),
        };
        let l = delivery_line(&bad, now);
        assert!(
            l.starts_with("Last delivery failed ") && l.ends_with(": HTTP 502"),
            "{l}"
        );
    }

    #[test]
    fn the_queue_line_shows_only_what_is_waiting() {
        let mut s = Status::default();
        assert_eq!(queue_line(&s), None);
        s.pending = 2;
        assert_eq!(queue_line(&s).as_deref(), Some("2 pending"));
        s.retrying = 1;
        assert_eq!(queue_line(&s).as_deref(), Some("2 pending · 1 retrying"));
    }

    #[test]
    fn a_link_is_never_printed() {
        assert_eq!(
            format!("{:?}", Hidden::new("https://x.invalid/#nod-pair=NODP")),
            "Hidden(…)"
        );
    }

    #[test]
    fn ping_lines() {
        let p = Ping {
            ok: true,
            http: Some(200),
            latency_ms: 142,
            error: None,
        };
        assert_eq!(p.line(), "Connected · HTTP 200 · 142 ms");
        let p = Ping {
            ok: false,
            http: None,
            latency_ms: 0,
            error: Some("timed out".into()),
        };
        assert_eq!(p.line(), "No answer: timed out");
    }
}
