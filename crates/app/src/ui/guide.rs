//! First-time bot setup guide (v0.10.8, Quest look only): three plain steps on a parchment
//! window instead of an empty Quest Log, for someone who has never connected a bot.
//!
//! 1. `Copy setup prompt`: a self-contained prompt for any bot that can run CLI commands
//!    (`daily_agentlink::bot_prompt`, after the usual setup files are written).
//! 2. Paste it to your bot.
//! 3. A live status: `Waiting for your bot…`, then `Connected!` on the first contact (any
//!    local CLI/socket call or pushed data; no network), and `Open Quest Log` lands.
//!
//! `Skip for now` is always there. Once connected or skipped it never comes back by itself
//! (`crate::onboarding`); Settings > `Bot setup guide` re-opens it with the current status.
//! Classic never shows it (its first-run screen is unchanged).

use super::Message;
use super::quest_frame;
use super::widgets::{mono, muted};
use crate::onboarding::Done;
use crate::theme::{self, color, layout, size, space};
use iced::widget::{Space, button, column, container, row};
use iced::{Alignment, Element, Length, Task};

/// The window's title (its banner).
pub const TITLE: &str = "Welcome to Quest!";
/// Step 3 while nothing has arrived yet.
pub const WAITING: &str = "Waiting for your bot…";
/// Step 3 once the bot made contact.
pub const CONNECTED: &str = "Connected!";
/// Step 1's button.
pub const COPY: &str = "Copy setup prompt";
/// The way out before connecting.
pub const SKIP: &str = "Skip for now";
/// The way in once connected.
pub const LAND: &str = "Open Quest Log";
/// The way back when opened from Settings.
pub const CLOSE: &str = "Close";
/// The Settings entry that re-opens the guide.
pub const SETTINGS_ENTRY: &str = "Bot setup guide";

const WIDTH: f32 = 640.0;

#[derive(Debug, Clone)]
pub enum Msg {
    /// Step 1: write the setup files and build the prompt (off the UI thread).
    Copy,
    /// The prompt is ready (then it goes on the clipboard).
    Prompt(Result<String, String>),
    Skip,
    /// "Open Quest Log" after Connected!
    Land,
    /// Settings > Bot setup guide.
    Reopen,
    /// Close the re-opened guide.
    Close,
}

#[derive(Debug, Default)]
pub struct Guide {
    /// How it ended (persisted); `None`: never decided.
    pub done: Option<Done>,
    /// Re-opened from Settings.
    pub reopened: bool,
    /// The prompt is on the clipboard.
    pub copied: bool,
    pub error: Option<String>,
    /// The bot made contact while the guide was up: it shows Connected! until "Open Quest Log".
    pub landing: bool,
}

impl Guide {
    /// Whether the guide is the screen: Quest look, and re-opened, just connected, or a
    /// brand-new user (`fresh`: no agent, no matters) who never finished or skipped it.
    pub fn visible(&self, quest: bool, fresh: bool) -> bool {
        quest && (self.reopened || self.landing || (self.done.is_none() && fresh))
    }

    /// The bot made contact (any local call or pushed data). Returns whether this ended the
    /// guide (to persist it). Shows Connected! when the guide is up.
    pub fn contact(&mut self, shown: bool) -> bool {
        if shown && !self.landing {
            self.landing = true;
        }
        if self.done.is_none() {
            self.done = Some(Done::Connected);
            return true;
        }
        false
    }

    /// Handle a guide message; `Some(done)` = persist this.
    pub fn update(&mut self, msg: Msg) -> (Task<Message>, Option<Done>) {
        match msg {
            Msg::Copy => {
                self.error = None;
                return (
                    Task::perform(async { prompt() }, |r| Message::Guide(Msg::Prompt(r))),
                    None,
                );
            }
            Msg::Prompt(Ok(p)) => {
                self.copied = true;
                return (iced::clipboard::write(p), None);
            }
            Msg::Prompt(Err(e)) => self.error = Some(e),
            Msg::Skip => {
                self.reopened = false;
                if self.done.is_none() {
                    self.done = Some(Done::Skipped);
                    return (Task::none(), Some(Done::Skipped));
                }
            }
            Msg::Land | Msg::Close => {
                self.landing = false;
                self.reopened = false;
            }
            Msg::Reopen => {
                self.reopened = true;
                self.copied = false;
                self.error = None;
            }
        }
        (Task::none(), None)
    }
}

/// Write SETUP.md / setup.json as the first-run flow does, then the guide's prompt.
fn prompt() -> Result<String, String> {
    let dir = daily_agentlink::setup_dir();
    let cli = daily_agentlink::current_cli();
    let hs =
        daily_agentlink::setup::write_setup_files(&dir, &cli, &daily_agentlink::setup::home_dir())
            .map_err(|e| e.to_string())?;
    let shown = daily_agentlink::tilde(&dir);
    Ok(daily_agentlink::bot_prompt(&hs.cli, &shown))
}

/// One numbered step: the number (mono), the line, and what goes under it.
fn step<'a>(n: u8, line: &'a str, under: Element<'a, Message>) -> Element<'a, Message> {
    row![
        container(mono(n.to_string()).size(size::BODY).font(theme::MONO_BOLD))
            .width(Length::Fixed(space::XL)),
        column![
            quest_frame::body(line)
                .size(size::BODY)
                .font(theme::SANS_SEMIBOLD),
            under,
        ]
        .spacing(space::SM)
        .width(Length::Fill),
    ]
    .spacing(space::MD)
    .into()
}

/// The guide. `connected`: the bot is connected now (contact, an agent or matters).
pub fn view(g: &Guide, connected: bool) -> Element<'_, Message> {
    let copy: Element<'_, Message> = {
        let mut c = column![super::quest_window::action(
            COPY,
            Some(Message::Guide(Msg::Copy))
        )]
        .spacing(space::SM);
        if g.copied {
            c = c.push(muted("Copied. It has everything your bot needs."));
        }
        if let Some(e) = &g.error {
            c = c.push(
                quest_frame::body(e.as_str())
                    .size(size::SMALL)
                    .color(color::URGENT),
            );
        }
        c.into()
    };
    let paste = muted(
        "Works with any agent that can run commands on this Mac, \
         such as a chat assistant or a coding agent.",
    )
    .into();
    let (dot, status) = if connected {
        (color::OK.get(), CONNECTED)
    } else {
        (color::ACCENT.get(), WAITING)
    };
    let live = row![
        container(Space::new())
            .width(Length::Fixed(layout::DOT))
            .height(Length::Fixed(layout::DOT))
            .style(theme::status_dot(dot, connected)),
        quest_frame::body(status)
            .size(size::BODY)
            .font(theme::SANS_SEMIBOLD),
    ]
    .spacing(space::MD)
    .align_y(Alignment::Center)
    .into();
    let way_out: Element<'_, Message> = if g.landing || (connected && !g.reopened) {
        super::quest_window::action(LAND, Some(Message::Guide(Msg::Land)))
    } else {
        let (l, m) = if g.reopened {
            (CLOSE, Msg::Close)
        } else {
            (SKIP, Msg::Skip)
        };
        button(quest_frame::body(l).size(size::SMALL))
            .padding([space::XS, space::MD])
            .style(theme::button_ghost)
            .on_press(Message::Guide(m))
            .into()
    };
    let body = column![
        quest_frame::body("Connect your own bot and it fills your quest log for you.")
            .size(size::BODY),
        step(1, "Copy the setup prompt", copy),
        step(2, "Paste it to your bot", paste),
        step(3, "Check the connection", live),
        container(way_out).center_x(Length::Fill),
    ]
    .spacing(space::XL);
    container(quest_frame::window(TITLE, body, WIDTH))
        .center(Length::Fill)
        .padding(space::LG)
        .style(quest_frame::backdrop)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visible_only_for_new_quest_users_until_done() {
        let mut g = Guide::default();
        assert!(g.visible(true, true));
        assert!(!g.visible(false, true), "never in Classic");
        assert!(
            !g.visible(true, false),
            "an agent or matters: straight to the log"
        );
        let (_, save) = g.update(Msg::Skip);
        assert_eq!(save, Some(Done::Skipped));
        assert!(!g.visible(true, true));
        let _ = g.update(Msg::Reopen);
        assert!(g.visible(true, false));
        let _ = g.update(Msg::Close);
        assert!(!g.visible(true, true));
    }

    #[test]
    fn contact_shows_connected_then_lands() {
        let mut g = Guide::default();
        assert!(g.contact(true));
        assert_eq!(g.done, Some(Done::Connected));
        // Connected! stays up even though the user is no longer fresh.
        assert!(g.visible(true, false));
        assert!(!g.contact(true), "persisted once");
        let _ = g.update(Msg::Land);
        assert!(!g.visible(true, false));
    }

    #[test]
    fn the_prompt_is_self_contained_and_generic() {
        let p = daily_agentlink::bot_prompt("/opt/example/nod", "~/.nod");
        for want in [
            "/opt/example/nod setup",
            "~/.nod/SETUP.md",
            "status --json",
            "ingest matters",
            "ingest agent",
            "proactive-",
        ] {
            assert!(p.contains(want), "{want} missing in {p}");
        }
        assert!(!p.contains("http"), "no URLs");
    }
}
