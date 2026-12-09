//! Agent connection: onboarding sheet and Settings > Agent (v0.6.0).
//! Name, webhook URL, auth mode (HMAC signature or a custom header), the
//! secret pasted or generated (a generated one is shown once, then lives only
//! in the Keychain), Test connection (explicit only), Done.
//!
//! The form is pure state: [`Form::update`] returns an [`Effect`] the app
//! runs against [`backend`] (dd-update's connection layer) off the UI thread.

use super::Message;
use super::widgets::{faint, ghost, mono, muted, primary};
use crate::theme::{self, color, size, space};
use iced::widget::{Space, button, column, container, row, text, text_input};
use iced::{Alignment, Element, Length};

/// A secret in memory: never printed (Debug shows dots), dropped with the form.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Hidden(String);

impl Hidden {
    pub fn new(s: impl Into<String>) -> Self {
        Self(s.into())
    }
    pub fn expose(&self) -> &str {
        &self.0
    }
    pub fn is_empty(&self) -> bool {
        self.0.trim().is_empty()
    }
}

impl std::fmt::Debug for Hidden {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Hidden(…)")
    }
}

/// The saved connection, as Settings shows it (no secret).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Current {
    pub name: String,
    pub url: String,
    /// `Some(header name)` in header mode, `None` for HMAC.
    pub header: Option<String>,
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

/// What to save.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub name: String,
    pub url: String,
    /// `Some(header name)` in header mode.
    pub header: Option<String>,
    /// `None`: generate an HMAC secret.
    pub secret: Option<Hidden>,
}

/// What happens after a save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum After {
    Stay,
    Test,
    Close,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Busy {
    Saving,
    Testing,
}

#[derive(Debug, Clone)]
pub enum Msg {
    /// Open the form: the onboarding sheet, or inline in Settings.
    Open {
        onboarding: bool,
    },
    Name(String),
    Url(String),
    /// `true` = header mode.
    Header(bool),
    HeaderName(String),
    Secret(Hidden),
    Generate,
    Test,
    Done,
    /// Close without saving (onboarding: "Later").
    Cancel,
    /// Onboarding: show the manual form (`true`) or the connection link.
    Manual(bool),
    CopySecret,
    Saved(Result<Option<Hidden>, String>, After),
    Tested(Result<Ping, String>),
    /// Settings, form closed: test the saved connection.
    PingSaved,
}

/// Work for the app.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    Save(Request, After),
    Ping,
    Close,
    Copy(Hidden),
}

#[derive(Debug, Default)]
pub struct Form {
    pub onboarding: bool,
    /// Onboarding: the manual form instead of the connection link.
    pub manual: bool,
    pub name: String,
    pub url: String,
    pub header: bool,
    pub header_name: String,
    pub secret: Hidden,
    /// A generated HMAC secret, shown once (until the form closes).
    pub generated: Option<Hidden>,
    /// The values on screen are saved.
    pub saved: bool,
    pub busy: Option<Busy>,
    pub test: Option<Result<Ping, String>>,
    pub error: Option<String>,
}

pub const URL_ID: &str = "connect-url";
pub const NAME_ID: &str = "connect-name";

/// A webhook URL Nod will post to: https, or http on this Mac only.
fn url_ok(u: &str) -> bool {
    let u = u.trim();
    let rest = u
        .strip_prefix("https://")
        .or_else(|| {
            ["http://127.0.0.1", "http://localhost", "http://[::1]"]
                .iter()
                .find(|p| u.starts_with(**p))
                .map(|_| u)
        })
        .unwrap_or("");
    !rest.is_empty() && !rest.contains(char::is_whitespace)
}

impl Form {
    pub fn new(onboarding: bool, current: Option<Current>) -> Self {
        let mut f = Self {
            onboarding,
            header_name: "Authorization".into(),
            ..Self::default()
        };
        if let Some(c) = current {
            f.name = c.name;
            f.url = c.url;
            if let Some(h) = c.header {
                f.header = true;
                f.header_name = h;
            }
        }
        f
    }

    /// Why the values can't be saved yet (shown under the form).
    pub fn problem(&self) -> Option<&'static str> {
        if self.name.trim().is_empty() {
            Some("Give your agent a name.")
        } else if !url_ok(&self.url) {
            Some(
                "The webhook URL starts with https:// (or http://127.0.0.1 for an agent on this Mac).",
            )
        } else if self.header && self.header_name.trim().is_empty() {
            Some("Name the header your agent checks, e.g. Authorization.")
        } else {
            None
        }
    }

    fn request(&self, secret: Option<Hidden>) -> Request {
        Request {
            name: self.name.trim().to_owned(),
            url: self.url.trim().to_owned(),
            header: self.header.then(|| self.header_name.trim().to_owned()),
            secret,
        }
    }

    /// Save with the pasted (or just generated) secret, then `after`.
    fn save(&mut self, after: After) -> Option<Effect> {
        if let Some(p) = self.problem() {
            self.error = Some(p.to_owned());
            return None;
        }
        let secret = if !self.secret.is_empty() {
            Hidden::new(self.secret.expose().trim())
        } else if let Some(g) = self.generated.clone().filter(|_| !self.header) {
            g
        } else {
            self.error = Some(if self.header {
                "Paste the header value your agent gave you.".to_owned()
            } else {
                "Paste the secret from your agent, or generate one.".to_owned()
            });
            return None;
        };
        self.busy = Some(Busy::Saving);
        Some(Effect::Save(self.request(Some(secret)), after))
    }

    fn changed(&mut self) {
        self.saved = false;
        self.test = None;
        self.error = None;
    }

    pub fn update(&mut self, msg: Msg) -> Option<Effect> {
        if self.busy.is_some() && !matches!(msg, Msg::Saved(..) | Msg::Tested(_)) {
            return None;
        }
        match msg {
            Msg::Open { .. } | Msg::PingSaved => None,
            Msg::Name(s) => {
                self.name = s;
                self.changed();
                None
            }
            Msg::Url(s) => {
                self.url = s;
                self.changed();
                None
            }
            Msg::Header(h) => {
                if self.header != h {
                    self.header = h;
                    self.secret = Hidden::default();
                    self.changed();
                }
                None
            }
            Msg::HeaderName(s) => {
                self.header_name = s;
                self.changed();
                None
            }
            Msg::Secret(s) => {
                self.secret = s;
                self.changed();
                None
            }
            Msg::Generate => {
                if self.header {
                    return None;
                }
                if let Some(p) = self.problem() {
                    self.error = Some(p.to_owned());
                    return None;
                }
                self.secret = Hidden::default();
                self.changed();
                self.busy = Some(Busy::Saving);
                Some(Effect::Save(self.request(None), After::Stay))
            }
            Msg::Test => {
                if self.saved {
                    self.busy = Some(Busy::Testing);
                    self.test = None;
                    Some(Effect::Ping)
                } else {
                    self.save(After::Test)
                }
            }
            Msg::Done => {
                if self.saved {
                    Some(Effect::Close)
                } else {
                    self.save(After::Close)
                }
            }
            Msg::Cancel => Some(Effect::Close),
            Msg::Manual(m) => {
                self.manual = m;
                None
            }
            Msg::CopySecret => self.generated.clone().map(Effect::Copy),
            Msg::Saved(r, after) => {
                self.busy = None;
                match r {
                    Err(e) => {
                        self.error = Some(e);
                        None
                    }
                    Ok(generated) => {
                        self.saved = true;
                        self.error = None;
                        // The pasted value now lives in the Keychain only.
                        self.secret = Hidden::default();
                        if generated.is_some() {
                            self.generated = generated;
                        }
                        match after {
                            After::Stay => None,
                            After::Close => Some(Effect::Close),
                            After::Test => {
                                self.busy = Some(Busy::Testing);
                                Some(Effect::Ping)
                            }
                        }
                    }
                }
            }
            Msg::Tested(r) => {
                self.busy = None;
                self.test = Some(r);
                None
            }
        }
    }
}

/// dd-update's connection layer (Keychain + ~/.nod/agent.json). Blocking:
/// the app calls it off the UI thread. Never logs or returns a stored secret;
/// only a freshly generated one comes back (shown once).
pub mod backend {
    use super::{Current, Hidden, Ping, Request};

    /// The saved connection (agent.json), without its secret.
    #[cfg(not(test))]
    pub fn current() -> Option<Current> {
        let c = daily_connection::load(&crate::agent::dir())
            .ok()
            .flatten()?;
        Some(Current {
            name: c.agent_name.clone().unwrap_or_default(),
            url: c.webhook_url.clone(),
            header: match &c.auth {
                daily_connection::AuthMode::Header { name } => Some(name.clone()),
                daily_connection::AuthMode::Hmac => None,
            },
        })
    }

    /// Save to agent.json + Keychain; returns a generated secret (shown once).
    #[cfg(not(test))]
    pub fn save(r: Request) -> Result<Option<Hidden>, String> {
        use crate::connect::{ConnectArgs, SecretSource};
        let v = crate::connect::connect(ConnectArgs {
            url: r.url,
            name: Some(r.name),
            auth: match r.header {
                Some(name) => daily_connection::AuthMode::Header { name },
                None => daily_connection::AuthMode::Hmac,
            },
            secret: match r.secret {
                Some(s) => SecretSource::Stdin(s.expose().to_owned()),
                None => SecretSource::Generate,
            },
        })
        .map_err(|e| e.to_string())?;
        Ok(v["generated_secret"].as_str().map(Hidden::new))
    }

    /// One signed ping now (explicit "Test connection" only).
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

    // Tests and snapshots never touch the Keychain, ~/.nod or the network.
    #[cfg(test)]
    pub fn current() -> Option<Current> {
        None
    }

    #[cfg(test)]
    pub fn save(_r: Request) -> Result<Option<Hidden>, String> {
        Err("not in tests".into())
    }

    #[cfg(test)]
    pub fn ping() -> Result<Ping, String> {
        Err("not in tests".into())
    }
}

// --- View -------------------------------------------------------------------------------

fn field_label<'a>(s: &'a str) -> Element<'a, Message> {
    text(s)
        .size(size::SMALL)
        .font(theme::SANS_SEMIBOLD)
        .color(color::TEXT_MUTED)
        .into()
}

fn input<'a>(
    id: Option<&'static str>,
    placeholder: &'a str,
    value: &'a str,
    on: impl Fn(String) -> Msg + 'a,
) -> text_input::TextInput<'a, Message> {
    let mut t = text_input(placeholder, value)
        .on_input(move |s| Message::Connect(on(s)))
        .size(size::BODY)
        .padding([space::SM, space::MD])
        .style(super::memory::field);
    if let Some(id) = id {
        t = t.id(id);
    }
    t
}

fn mode<'a>(label: &'a str, selected: bool, header: bool) -> Element<'a, Message> {
    button(text(label).size(size::SMALL))
        .padding([space::XS, space::MD])
        .style(theme::chip(selected))
        .on_press(Message::Connect(Msg::Header(header)))
        .into()
}

/// The status line under the form: working, the test result, or what's missing.
fn status<'a>(f: &'a Form) -> Element<'a, Message> {
    let line = |s: String, c: iced::Color| -> Element<'a, Message> {
        text(s).size(size::SMALL).color(c).into()
    };
    match (&f.busy, &f.test, &f.error) {
        (Some(Busy::Saving), ..) => line("Saving to the Keychain…".into(), color::TEXT_MUTED),
        (Some(Busy::Testing), ..) => line("Testing…".into(), color::TEXT_MUTED),
        (_, _, Some(e)) => line(e.clone(), color::URGENT),
        (_, Some(Ok(p)), _) => line(p.line(), if p.ok { color::OK } else { color::URGENT }),
        (_, Some(Err(e)), _) => line(e.clone(), color::URGENT),
        _ if f.saved => line(
            "Saved. The secret is in your Keychain.".into(),
            color::TEXT_MUTED,
        ),
        _ => Space::new().into(),
    }
}

/// The form body (shared by the onboarding sheet and Settings).
pub fn form<'a>(f: &'a Form) -> Element<'a, Message> {
    let secret: Element<'a, Message> = match &f.generated {
        Some(g) if !f.header => column![
            field_label("Secret (generated)"),
            container(
                row![
                    mono(g.expose())
                        .size(size::SMALL)
                        .width(Length::Fill)
                        .wrapping(text::Wrapping::Glyph),
                    ghost("Copy", Some(Message::Connect(Msg::CopySecret))),
                ]
                .spacing(space::MD)
                .align_y(Alignment::Center),
            )
            .padding([space::SM, space::MD])
            .style(theme::preview),
            faint("Shown once. Give it to your agent; Nod keeps it only in the Keychain.")
                .size(size::SMALL),
        ]
        .spacing(space::XS)
        .into(),
        _ => {
            let (label, hint) = match (f.header, f.saved) {
                (_, true) => (
                    if f.header { "Header value" } else { "Secret" },
                    "Saved in your Keychain (paste to replace)",
                ),
                (true, false) => ("Header value", "e.g. Bearer … (from your agent)"),
                (false, false) => ("Secret", "Paste the secret from your agent"),
            };
            let mut r = row![
                input(None, hint, f.secret.expose(), |s| Msg::Secret(Hidden::new(
                    s
                )))
                .secure(true)
                .width(Length::Fill)
            ]
            .spacing(space::SM)
            .align_y(Alignment::Center);
            if !f.header {
                r = r.push(ghost(
                    "Generate HMAC secret",
                    f.busy.is_none().then_some(Message::Connect(Msg::Generate)),
                ));
            }
            column![
                field_label(label),
                r,
                faint("Stored only in your Mac's Keychain, never in a file.").size(size::SMALL),
            ]
            .spacing(space::XS)
            .into()
        }
    };
    let mut auth = column![
        field_label("Authentication"),
        row![
            mode("HMAC signature", !f.header, false),
            mode("Header", f.header, true),
        ]
        .spacing(space::SM),
    ]
    .spacing(space::XS);
    if f.header {
        auth = auth.push(
            column![
                field_label("Header name"),
                input(None, "Authorization", &f.header_name, Msg::HeaderName),
            ]
            .spacing(space::XS)
            .padding(iced::Padding::ZERO.top(space::SM)),
        );
    }
    let idle = f.busy.is_none();
    let mut actions = row![
        ghost(
            "Test connection",
            idle.then_some(Message::Connect(Msg::Test))
        ),
        Space::new().width(Length::Fill),
    ]
    .spacing(space::SM)
    .align_y(Alignment::Center);
    let cancel = if f.onboarding { "Later" } else { "Cancel" };
    actions = actions.push(ghost(cancel, idle.then_some(Message::Connect(Msg::Cancel))));
    actions = actions.push(primary("Done", idle.then_some(Message::Connect(Msg::Done))));
    column![
        column![
            field_label("Agent name"),
            input(Some(NAME_ID), "e.g. Atlas", &f.name, Msg::Name),
        ]
        .spacing(space::XS),
        column![
            field_label("Webhook URL"),
            input(Some(URL_ID), "https://…", &f.url, Msg::Url),
        ]
        .spacing(space::XS),
        auth,
        secret,
        status(f),
        actions,
    ]
    .spacing(space::LG)
    .into()
}

/// The onboarding sheet (first start without an agent).
pub fn sheet<'a>(f: &'a Form, pair: &'a super::pair::Pair) -> Element<'a, Message> {
    use crate::theme::{layout, overlay, radius};
    let lead = if f.manual {
        "Enter your agent's webhook and secret."
    } else {
        "Copy the link and paste it to your agent (Grok Bot, Claude, …). It sets \
         itself up. Nothing happens outside Nod until you approve it."
    };
    let main: Element<'a, Message> = if f.manual {
        column![
            form(f),
            super::widgets::link(
                "Use a connection link instead",
                Message::Connect(Msg::Manual(false))
            ),
        ]
        .spacing(space::LG)
        .into()
    } else {
        let connected = matches!(pair.state, super::pair::State::Connected { .. });
        let close = if connected {
            primary("Done", Some(Message::Connect(Msg::Cancel)))
        } else {
            ghost("Later", Some(Message::Connect(Msg::Cancel)))
        };
        column![
            super::pair::view(pair, true),
            row![
                super::widgets::link(
                    "Enter details manually",
                    Message::Connect(Msg::Manual(true))
                ),
                Space::new().width(Length::Fill),
                close,
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(space::XL)
        .into()
    };
    let body = column![
        column![
            text("Connect your agent")
                .size(size::PAGE)
                .font(theme::SANS_BOLD),
            muted(lead).size(size::BODY),
        ]
        .spacing(space::XS),
        main,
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

    fn filled(header: bool) -> Form {
        let mut f = Form::new(true, None);
        f.update(Msg::Name("Atlas".into()));
        f.update(Msg::Url("https://agent.example.invalid/nod".into()));
        f.update(Msg::Header(header));
        f
    }

    #[test]
    fn nothing_is_saved_until_the_form_is_complete() {
        let mut f = Form::new(true, None);
        assert_eq!(f.update(Msg::Done), None);
        assert_eq!(f.error.as_deref(), Some("Give your agent a name."));
        f.update(Msg::Name("Atlas".into()));
        f.update(Msg::Url("http://agent.example.invalid/nod".into()));
        assert_eq!(f.update(Msg::Test), None);
        assert!(f.error.as_deref().unwrap().starts_with("The webhook URL"));
        f.update(Msg::Url("http://127.0.0.1:8765/nod".into()));
        // No secret yet.
        assert_eq!(f.update(Msg::Done), None);
        assert!(f.error.as_deref().unwrap().starts_with("Paste the secret"));
    }

    #[test]
    fn generate_saves_once_and_shows_the_secret_until_close() {
        let mut f = filled(false);
        let Some(Effect::Save(r, After::Stay)) = f.update(Msg::Generate) else {
            panic!("no save")
        };
        assert_eq!(r.secret, None);
        assert_eq!(r.header, None);
        // Busy: a second press does nothing.
        assert_eq!(f.update(Msg::Generate), None);
        let g = Hidden::new("demo-generated-value");
        f.update(Msg::Saved(Ok(Some(g.clone())), After::Stay));
        assert!(f.saved);
        assert_eq!(f.update(Msg::CopySecret), Some(Effect::Copy(g)));
        // Saved: Test pings without saving again, Done just closes.
        assert_eq!(f.update(Msg::Test), Some(Effect::Ping));
        f.update(Msg::Tested(Ok(Ping {
            ok: true,
            http: Some(200),
            latency_ms: 140,
            error: None,
        })));
        assert_eq!(f.update(Msg::Done), Some(Effect::Close));
        // Never printed.
        assert!(!format!("{f:?}").contains("demo-generated-value"));
    }

    #[test]
    fn header_mode_saves_the_pasted_value_then_tests() {
        let mut f = filled(true);
        f.update(Msg::HeaderName("X-Agent-Key".into()));
        f.update(Msg::Secret(Hidden::new("  test-value  ")));
        assert_eq!(f.update(Msg::Generate), None);
        let Some(Effect::Save(r, After::Test)) = f.update(Msg::Test) else {
            panic!("no save")
        };
        assert_eq!(r.header.as_deref(), Some("X-Agent-Key"));
        assert_eq!(r.secret.as_ref().map(Hidden::expose), Some("test-value"));
        assert_eq!(
            f.update(Msg::Saved(Ok(None), After::Test)),
            Some(Effect::Ping)
        );
        assert!(f.secret.is_empty());
        f.update(Msg::Tested(Ok(Ping {
            ok: false,
            http: Some(401),
            latency_ms: 80,
            error: None,
        })));
        assert_eq!(
            f.test.as_ref().unwrap().as_ref().unwrap().line(),
            "Your agent answered HTTP 401"
        );
        // An edit means unsaved again.
        f.update(Msg::Url("https://agent.example.invalid/nod2".into()));
        assert!(!f.saved && f.test.is_none());
    }

    #[test]
    fn a_failed_save_shows_why_and_stays_open() {
        let mut f = filled(false);
        f.update(Msg::Secret(Hidden::new("pasted")));
        assert!(matches!(
            f.update(Msg::Done),
            Some(Effect::Save(_, After::Close))
        ));
        assert_eq!(
            f.update(Msg::Saved(Err("Keychain is locked".into()), After::Close)),
            None
        );
        assert_eq!(f.error.as_deref(), Some("Keychain is locked"));
        assert!(!f.saved);
    }
}
