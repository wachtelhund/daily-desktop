//! The update pill in the sidebar (v0.10.4: one click). Only what needs the
//! user shows: a downloaded update is one calm pill, `Update 0.x.y ready ·
//! Restart`, and the whole pill installs and relaunches (Message::Restart).
//! Checking, downloading and "available" take no space; a restart in
//! progress, a rollback and a failure are quiet one-liners. Never blocks: the
//! install itself is the updater's job.

use super::Message;
use crate::theme::{self, color, layout, size, space};
use crate::ui::widgets::text;
use daily_updater::UpdateState;
use iced::widget::{button, column, container, row};
use iced::{Alignment, Color, Element, Length};

/// What the pill shows for a state (`None`: nothing, no space taken).
#[derive(Debug, PartialEq)]
enum Look {
    /// One click: install + restart.
    Ready(String),
    /// Quiet status: (accent, title, detail).
    Quiet(Color, &'static str, Option<String>),
}

fn look(s: &UpdateState) -> Option<Look> {
    Some(match s {
        UpdateState::Idle
        | UpdateState::UpToDate { .. }
        | UpdateState::Checking
        | UpdateState::Available { .. }
        | UpdateState::Downloading { .. } => return None,
        UpdateState::Ready { version } => Look::Ready(format!("Update {version} ready")),
        UpdateState::Installing { version } => Look::Quiet(
            color::ACCENT.get(),
            "Restarting…",
            Some(format!("{version}")),
        ),
        UpdateState::RolledBack { from, to } => Look::Quiet(
            color::URGENT.get(),
            "Rolled back",
            Some(format!("{from} did not start, back on {to}")),
        ),
        UpdateState::Failed { message } => {
            Look::Quiet(color::URGENT.get(), "Update failed", Some(short(message)))
        }
    })
}

fn short(s: &str) -> String {
    const MAX: usize = 48;
    match s.char_indices().nth(MAX) {
        Some((i, _)) => format!("{}…", &s[..i]),
        None => s.to_owned(),
    }
}

fn dot<'a>(c: Color) -> Element<'a, Message> {
    container(iced::widget::space())
        .width(Length::Fixed(layout::DOT))
        .height(Length::Fixed(layout::DOT))
        .style(theme::status_dot(c, true))
        .into()
}

pub fn view<'a>(s: &UpdateState) -> Option<Element<'a, Message>> {
    Some(match look(s)? {
        Look::Ready(title) => {
            let c = color::ACCENT.get();
            button(
                row![
                    dot(c),
                    text(title)
                        .size(size::SMALL)
                        .font(theme::SANS_SEMIBOLD)
                        .wrapping(iced::widget::text::Wrapping::None),
                    iced::widget::space::horizontal(),
                    text("Restart")
                        .size(size::SMALL)
                        .font(theme::SANS_SEMIBOLD)
                        .wrapping(iced::widget::text::Wrapping::None),
                ]
                .spacing(space::SM)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([space::SM, space::MD])
            .style(theme::update_pill_button(c))
            .on_press(Message::Restart)
            .into()
        }
        Look::Quiet(c, title, detail) => {
            let head = row![
                dot(c),
                text(title).size(size::SMALL).font(theme::SANS_SEMIBOLD)
            ]
            .spacing(space::SM)
            .align_y(Alignment::Center);
            let mut col = column![head].spacing(space::XS);
            if let Some(d) = detail {
                col = col.push(text(d).size(size::SMALL).color(color::TEXT_MUTED));
            }
            container(col)
                .padding([space::SM, space::MD])
                .width(Length::Fill)
                .style(theme::update_pill(c, false))
                .into()
        }
    })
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
        // Only ready, restarting, rolled back and failed take space.
        assert_eq!(
            shown,
            [false, false, false, false, false, true, true, true, true]
        );
        assert_eq!(
            look(&states[5]),
            Some(Look::Ready("Update 0.2.1 ready".into()))
        );
        assert!(short(&"x".repeat(200)).chars().count() <= 61);
    }
}
