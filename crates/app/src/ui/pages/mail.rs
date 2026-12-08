//! Mejl: a virtualised list (only the rows in view are built), and a reading
//! pane with the AI priority/insight, the body and a reply-draft editor.
//! Daily never sends mail; the draft is copied into the user's mail client.

use crate::ui::derived::{MailFilter, priority_label};
use crate::ui::widgets::{ai_button, ghost, line, mono, muted, pill};
use crate::ui::{App, Message, Sel};
use crate::theme::{self, color, layout, size, space};
use crate::vlist;
use iced::widget::{button, column, container, row, scrollable, text, text_editor};
use iced::{Alignment, Element, Length};

pub const LIST_ID: &str = "mail-list";

/// The offset that brings row `pos` fully into view, if it is not.
pub fn offset_to_show(s: vlist::Scroll, pos: usize) -> Option<f32> {
    let h = if s.viewport_h > 0.0 {
        s.viewport_h
    } else {
        1600.0
    };
    let top = pos as f32 * layout::MAIL_ROW;
    let bottom = top + layout::MAIL_ROW;
    if top < s.offset_y {
        Some(top)
    } else if bottom > s.offset_y + h {
        Some(bottom - h)
    } else {
        None
    }
}

fn filters(app: &App) -> Element<'_, Message> {
    let mut r = row![].spacing(space::SM);
    for f in MailFilter::ALL {
        let n = app.derived.mail_list(f).len();
        r = r.push(
            button(
                row![
                    text(f.label()).size(size::SMALL),
                    mono(n.to_string()).size(size::CAPTION)
                ]
                .spacing(space::XS)
                .align_y(Alignment::Center),
            )
            .padding([space::XS, space::MD])
            .style(theme::chip(app.mail_filter == f))
            .on_press(Message::MailFilter(f)),
        );
    }
    r.into()
}

fn mail_row(app: &App, i: u32) -> Element<'_, Message> {
    let m = &app.snap.mail[i as usize];
    let r = &app.derived.mail[i as usize];
    let selected = app.sel_mail.as_deref() == Some(m.id.as_str());
    let from = line(&m.from_name).size(size::BODY).font(if m.unread {
        theme::SANS_SEMIBOLD
    } else {
        theme::SANS
    });
    let mut top = row![
        mono(if m.unread { "●" } else { " " })
            .size(size::CAPTION)
            .color(color::CYAN),
        container(from).width(Length::Fill).clip(true),
    ]
    .spacing(space::SM)
    .align_y(Alignment::Center);
    if let Some(p) = r.priority.filter(|p| *p >= daily_core::Priority::High) {
        top = top.push(pill(priority_label(p), theme::priority_color(p)));
    }
    top = top.push(mono(&r.time).size(size::CAPTION).color(color::TEXT_MUTED));
    button(
        column![
            top,
            line(&m.subject).size(size::SMALL),
            line(&m.snippet)
                .size(size::CAPTION)
                .color(color::TEXT_MUTED),
        ]
        .spacing(space::XXS)
        .clip(true),
    )
    .width(Length::Fill)
    .height(Length::Fixed(layout::MAIL_ROW))
    .padding([space::SM, space::MD])
    .style(theme::row_item(selected))
    .on_press(Message::Select(Sel::Mail(i)))
    .into()
}

fn list(app: &App) -> Element<'_, Message> {
    let ids = app.derived.mail_list(app.mail_filter);
    if ids.is_empty() {
        return container(muted(match app.mail_filter {
            MailFilter::Important => "Inget viktigt väntar. Skönt.",
            MailFilter::All => "Inga mejl i cachen än.",
            MailFilter::Unread => "Inga olästa mejl.",
        }))
        .padding(space::LG)
        .into();
    }
    container(vlist::view(
        LIST_ID.into(),
        ids,
        layout::MAIL_ROW,
        app.mail_scroll,
        |&i| mail_row(app, i),
        |v| Message::MailScrolled(vlist::Scroll::from_viewport(&v)),
    ))
    .padding([0.0, space::SM])
    .height(Length::Fill)
    .into()
}

fn detail(app: &App) -> Element<'_, Message> {
    let sel = app
        .sel_mail
        .as_deref()
        .and_then(|id| app.snap.mail.iter().position(|m| m.id == id));
    let Some(i) = sel else {
        return container(
            column![
                text("Välj ett mejl").size(size::TITLE),
                muted("j / k bläddrar · a låter AI skriva ett svarsutkast"),
            ]
            .spacing(space::SM)
            .align_x(Alignment::Center),
        )
        .center(Length::Fill)
        .into();
    };
    let m = &app.snap.mail[i];
    let r = &app.derived.mail[i];

    let mut head = row![
        text(&m.from_name)
            .size(size::BODY)
            .font(theme::SANS_SEMIBOLD),
        mono(&r.time).size(size::SMALL).color(color::TEXT_MUTED),
    ]
    .spacing(space::SM)
    .align_y(Alignment::Center);
    if m.needs_reply {
        head = head.push(pill("Behöver svar", color::MAGENTA));
    }
    let mut c = column![
        text(&m.subject).size(size::HEADLINE).font(theme::SANS_BOLD),
        head
    ]
    .spacing(space::MD);

    if let Some(ins) = r.insight.map(|x| &app.snap.insights[x as usize]) {
        c = c.push(
            container(
                column![
                    row![
                        text("✦ AI").size(size::SMALL).color(color::MAGENTA),
                        pill(
                            priority_label(ins.priority),
                            theme::priority_color(ins.priority)
                        ),
                    ]
                    .spacing(space::SM)
                    .align_y(Alignment::Center),
                    text(&ins.why).size(size::BODY),
                ]
                .spacing(space::SM),
            )
            .padding(space::MD)
            .width(Length::Fill)
            .style(theme::inset),
        );
    }

    let body: Element<'_, Message> = match &app.mail_body {
        Some((id, Ok(b))) if *id == m.id => text(b).size(size::BODY).into(),
        Some((id, Err(_))) if *id == m.id => column![
            text(&m.snippet).size(size::BODY),
            muted("Visar förhandsvisningen; hela mejlet kunde inte läsas."),
        ]
        .spacing(space::SM)
        .into(),
        // Body still loading: the snippet stands in (no spinner).
        _ => text(&m.snippet).size(size::BODY).into(),
    };
    c = c.push(
        container(body)
            .padding(space::MD)
            .width(Length::Fill)
            .style(theme::inset),
    );

    c = c.push(
        column![
            row![
                text("Svarsutkast")
                    .size(size::TITLE)
                    .font(theme::SANS_SEMIBOLD),
                iced::widget::space::horizontal(),
                ghost(
                    "Kopiera",
                    (!app.draft.is_empty()).then_some(Message::CopyDraft)
                ),
                ai_button(Message::AiFor(Sel::Mail(i as u32))),
            ]
            .spacing(space::SM)
            .align_y(Alignment::Center),
            text_editor(&app.draft)
                .placeholder("Skriv ett svar, eller låt AI skriva ett utkast …")
                .on_action(Message::DraftEdit)
                .height(Length::Fixed(layout::EDITOR_H))
                .padding(space::MD)
                .style(theme::editor),
            muted("Daily skickar inget själv: kopiera utkastet till ditt mejlprogram."),
        ]
        .spacing(space::SM),
    );

    scrollable(c.padding(space::XXL).spacing(space::LG))
        .height(Length::Fill)
        .into()
}

pub fn view(app: &App) -> Element<'_, Message> {
    let t = app.scroll_bench.is_some().then(std::time::Instant::now);
    let page = page(app);
    if let (Some(t), Ok(mut v)) = (t, crate::ui::bench::VIEW_MS.lock()) {
        v.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    page
}

fn page(app: &App) -> Element<'_, Message> {
    let left = container(
        column![
            column![
                text("Mejl").size(size::HEADLINE).font(theme::SANS_BOLD),
                filters(app)
            ]
            .spacing(space::MD)
            .padding(iced::Padding::from([space::XL, space::LG]).bottom(space::MD)),
            list(app),
        ]
        .height(Length::Fill),
    )
    .width(Length::Fixed(layout::MAIL_LIST))
    .height(Length::Fill)
    .style(theme::rail);
    row![left, detail(app)].height(Length::Fill).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offset_to_show_scrolls_minimally() {
        let s = vlist::Scroll {
            offset_y: layout::MAIL_ROW * 10.0,
            viewport_h: layout::MAIL_ROW * 5.0,
        };
        assert_eq!(offset_to_show(s, 12), None);
        assert_eq!(offset_to_show(s, 9), Some(layout::MAIL_ROW * 9.0));
        assert_eq!(offset_to_show(s, 15), Some(layout::MAIL_ROW * 11.0));
    }
}
