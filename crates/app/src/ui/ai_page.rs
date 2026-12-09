//! AI: today's brief and every AI insight on cached items, newest first.

use super::derived::priority_label;
use super::page::Header;
use super::widgets::{empty, item_row, rows, section};
use super::{App, Message, Sel};
use crate::theme::{self, color, space};
use crate::ui::widgets::text;
use daily_core::ItemRef;
use iced::Element;
use iced::widget::column;

pub fn header(app: &App) -> Option<Header<'_>> {
    let n = app.snap.insights.len();
    Some(Header {
        title: "AI",
        subtitle: format!(
            "{n} insight{} from your local Claude",
            if n == 1 { "" } else { "s" }
        )
        .into(),
        actions: None,
    })
}

pub fn view(app: &App) -> Element<'_, Message> {
    let brief: Element<'_, Message> = match &app.snap.brief {
        Some(b) => text(&b.text).size(theme::size::BODY).into(),
        None => empty("The brief is written once the AI source is connected."),
    };
    let insights: Element<'_, Message> = if app.snap.insights.is_empty() {
        empty("No insights yet. They appear here as the AI reads your mail.")
    } else {
        rows(app.snap.insights.iter().filter_map(|ins| {
            let ItemRef::Mail(id) = &ins.item else {
                return None;
            };
            let i = app.snap.mail.iter().position(|m| &m.id == id)?;
            let m = &app.snap.mail[i];
            Some(item_row(
                &app.derived.mail[i].time,
                color::TEXT_MUTED.get(),
                &m.subject,
                &ins.why,
                Some((
                    priority_label(ins.priority),
                    theme::priority_color(ins.priority),
                )),
                Message::Show(Sel::Mail(i as u32)),
                false,
            ))
        }))
    };
    column![
        section("TODAY IN BRIEF", None, brief),
        section("INSIGHTS", None, insights),
    ]
    .spacing(space::XL)
    .into()
}
