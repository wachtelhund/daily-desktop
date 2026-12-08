//! First-run screen: ONE button and nothing else ("Connect your local agent").
//!
//! Extension point owned by the agentlink agent. The rest of the UI only calls
//! [`view`] (while `snapshot.setup_complete` is false) and [`connect`] (on
//! `Message::ConnectAgent`), and stores the result in `Message::Handshake`.
//! The live switch to the overview happens through
//! `SyncEvent::SetupChanged { complete: true }` on the bus; nothing else here.

use super::Message;
use super::widgets::muted;
use crate::theme::{self, color, size, space};
use iced::widget::{button, column, container, text};
use iced::{Alignment, Element, Length};

pub type HandshakeResult = Result<daily_agentlink::Handshake, String>;

/// Runs the handshake off the UI thread (writes ~/.daily/SETUP.md, copies the prompt).
pub async fn connect() -> HandshakeResult {
    let cli = std::env::current_exe()
        .ok()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|| "daily".into());
    daily_agentlink::handshake(&daily_agentlink::setup_dir(), &cli).map_err(|e| e.to_string())
}

pub fn view(handshake: Option<&HandshakeResult>) -> Element<'_, Message> {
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
    // Feedback appears only after the click.
    match handshake {
        Some(Ok(hs)) => {
            let line = if hs.copied {
                "Prompt copied. Paste it into your agent (Claude Code, Codex, …). Waiting for it to finish setup."
            } else {
                "Ask your agent to follow ~/.daily/SETUP.md. Waiting for it to finish setup."
            };
            col = col.push(muted(line));
        }
        Some(Err(e)) => col = col.push(text(e).size(size::SMALL).color(color::ORANGE)),
        None => {}
    }
    container(col).center(Length::Fill).into()
}
