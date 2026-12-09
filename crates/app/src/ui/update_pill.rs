//! The small update indicator in the sidebar, one look per updater state.
//! Only the actionable "ready" state is emphasised; errors use hot orange. Never
//! blocks: the restart is a button, the install itself is the updater's job.

use super::Message;
use super::widgets::mono;
use crate::theme::{self, color, layout, size, space};
use crate::ui::widgets::text;
use daily_updater::UpdateState;
use iced::widget::{button, column, container, row};
use iced::{Alignment, Color, Element, Length};

/// (accent, live, title, version line, detail, restart button)
struct Look {
    c: Color,
    live: bool,
    title: &'static str,
    version: Option<String>,
    detail: Option<String>,
    restart: bool,
}

fn look(s: &UpdateState) -> Option<Look> {
    let l = |c, live, title, version: Option<String>, detail: Option<String>, restart| Look {
        c,
        live,
        title,
        version,
        detail,
        restart,
    };
    Some(match s {
        UpdateState::Idle | UpdateState::UpToDate { .. } => return None,
        UpdateState::Checking => l(
            color::ACCENT.get(),
            false,
            "Checking for updates",
            None,
            None,
            false,
        ),
        UpdateState::Available { version } => l(
            color::ACCENT.get(),
            false,
            "Update available",
            Some(format!("v{version}")),
            Some("Install the app bundle to update in place".into()),
            false,
        ),
        UpdateState::Downloading { version } => l(
            color::ACCENT.get(),
            false,
            "Downloading",
            Some(format!("v{version}")),
            None,
            false,
        ),
        UpdateState::Ready { version } => l(
            color::ACCENT.get(),
            true,
            "Update ready",
            Some(format!("v{version}")),
            None,
            true,
        ),
        UpdateState::Installing { version } => l(
            color::ACCENT.get(),
            true,
            "Restarting",
            Some(format!("v{version}")),
            None,
            false,
        ),
        UpdateState::RolledBack { from, to } => l(
            color::URGENT.get(),
            false,
            "Rolled back",
            Some(format!("v{to}")),
            Some(format!("v{from} did not start")),
            false,
        ),
        UpdateState::Failed { message } => l(
            color::URGENT.get(),
            false,
            "Update failed",
            None,
            Some(short(message)),
            false,
        ),
    })
}

fn short(s: &str) -> String {
    const MAX: usize = 48;
    match s.char_indices().nth(MAX) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_owned(),
    }
}

pub fn view<'a>(s: &UpdateState) -> Option<Element<'a, Message>> {
    let lk = look(s)?;
    let dot = container(iced::widget::space())
        .width(Length::Fixed(layout::DOT))
        .height(Length::Fixed(layout::DOT))
        .style(theme::status_dot(lk.c, true));
    let mut head = row![
        dot,
        text(lk.title).size(size::SMALL).font(theme::SANS_SEMIBOLD)
    ]
    .spacing(space::SM)
    .align_y(Alignment::Center);
    if let Some(v) = lk.version {
        head = head.push(iced::widget::space::horizontal());
        head = head.push(mono(v).size(size::SMALL).font(theme::MONO_BOLD));
    }
    let mut c = column![head].spacing(space::SM);
    if let Some(d) = lk.detail {
        c = c.push(text(d).size(size::SMALL).color(color::TEXT_MUTED));
    }
    if lk.restart {
        c = c.push(
            button(
                row![
                    text("Restart now")
                        .size(size::SMALL)
                        .font(theme::SANS_SEMIBOLD),
                    iced::widget::space::horizontal(),
                    mono("↻").size(size::SMALL),
                ]
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([space::XS, space::MD])
            .style(theme::button_pill(lk.c))
            .on_press(Message::Restart),
        );
    }
    Some(
        container(c)
            .padding([space::SM, space::MD])
            .width(Length::Fill)
            .style(theme::update_pill(lk.c, lk.live))
            .into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_state_has_a_look_or_hides() {
        let v: daily_updater::Version = "0.2.1".parse().expect("version");
        let states = [
            UpdateState::Idle,
            UpdateState::Checking,
            UpdateState::UpToDate {
                checked: "now".into(),
            },
            UpdateState::Available { version: v.clone() },
            UpdateState::Downloading { version: v.clone() },
            UpdateState::Ready { version: v.clone() },
            UpdateState::Installing { version: v.clone() },
            UpdateState::RolledBack {
                from: v.clone(),
                to: "0.2.0".parse().expect("version"),
            },
            UpdateState::Failed {
                message: "x".repeat(200),
            },
        ];
        let shown: Vec<bool> = states.iter().map(|s| view(s).is_some()).collect();
        assert_eq!(
            shown,
            [false, true, false, true, true, true, true, true, true]
        );
        assert!(look(&states[5]).is_some_and(|l| l.restart && l.live));
        assert!(short(&"x".repeat(200)).chars().count() <= 61);
    }
}
