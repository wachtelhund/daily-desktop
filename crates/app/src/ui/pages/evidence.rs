//! Evidence: one item behind a matter, opened from the matter's source chips.
//! Read-only, with a way back to the matter. Raw items are never a
//! destination of their own.
//!
//! v0.6.0: a ref is `{source_id, id}`. Mail and calendar items get their own
//! views only when the declared source's kind is `mail` / `calendar`; every
//! other item is generic (title, subtitle, fields, body, open url).

use super::mail_body::{Rendered, Seg};
use super::{avatar, dec, fit, hline, label};
use crate::theme::{self, color, layout, size, space};
use crate::ui::page::Header;
use crate::ui::sources::{self, Ref};
use crate::ui::widgets::text;
use crate::ui::widgets::{ghost, mono, muted};
use crate::ui::{App, Message};
use chrono::Local;
use daily_core::Snapshot;
use iced::widget::{Column, button, column, container, row, scrollable};
use iced::{Alignment, Element, Length};

/// What a ref points at.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Mail(usize),
    Event(usize),
    Generic(sources::Item),
}

/// A mail by id, or a thread id's latest message.
fn mail_index(snap: &Snapshot, id: &str) -> Option<usize> {
    if let Some(i) = snap.mail.iter().position(|m| m.id == id) {
        return Some(i);
    }
    snap.mail
        .iter()
        .enumerate()
        .filter(|(_, m)| m.thread_id.as_deref() == Some(id))
        .max_by_key(|(_, m)| m.received)
        .map(|(i, _)| i)
}

/// Find what `r` refers to. `None`: Nod has no local copy (the agent read it
/// elsewhere; the chip may still carry a link).
pub fn resolve(app: &App, r: &Ref) -> Option<Item> {
    match sources::source_of(app, r) {
        Some(d) if d.is_mail() => mail_index(&app.snap, &r.id).map(Item::Mail),
        Some(d) if d.is_calendar() => app
            .snap
            .events
            .iter()
            .position(|e| e.id == r.id)
            .map(Item::Event),
        _ => sources::item(app, r).map(Item::Generic),
    }
}

/// The open evidence: (matter index, its ref), if both still exist.
pub fn open(app: &App) -> Option<(usize, Ref)> {
    let (mid, si) = app.evidence.as_ref()?;
    let mi = app.snap.matters.iter().position(|m| m.id == *mid)?;
    let m = &app.snap.matters[mi];
    let r = sources::refs_of(&m.sources).into_iter().nth(*si)?;
    Some((mi, r))
}

/// The open ref's label, borrowed from the matter.
fn ref_label(app: &App, mi: usize) -> &str {
    let si = app.evidence.as_ref().map_or(0, |e| e.1);
    app.snap.matters[mi]
        .sources
        .get(si)
        .map_or("", |s| s.label.as_str())
}

pub fn header(app: &App) -> Option<Header<'_>> {
    let (mi, _) = open(app)?;
    let m = &app.snap.matters[mi];
    let back = button(
        text(format!(
            "← {}",
            super::ellipsize(&dec(&m.title), 260.0, size::SMALL.get(), theme::SANS.get())
        ))
        .size(size::SMALL)
        .color(color::ACCENT),
    )
    .padding([space::XS, space::MD])
    .style(theme::chip(false))
    .on_press(Message::CloseEvidence);
    Some(Header {
        title: ref_label(app, mi),
        subtitle: format!("Evidence for: {}", dec(&m.title)).into(),
        actions: Some(back.into()),
    })
}

pub fn view(app: &App) -> Element<'_, Message> {
    let Some((_, r)) = open(app) else {
        return muted("This source is no longer part of the matter.").into();
    };
    let item = resolve(app, &r);
    let body: Element<'_, Message> = match &item {
        Some(Item::Mail(i)) => mail(app, *i),
        Some(Item::Event(i)) => event(app, *i),
        Some(Item::Generic(it)) => generic(it),
        None => muted(if r.url.as_deref().is_some_and(crate::jobs::is_openable) {
            "Quest! has no local copy of this item. Your agent read it; open the original to see it."
        } else {
            "Quest! has no local copy of this item and no link to it. Your agent read it; ask it with Act on the matter."
        })
        .into(),
    };
    let original = r
        .url
        .clone()
        .or_else(|| match &item {
            Some(Item::Generic(it)) => it.url.clone(),
            _ => None,
        })
        .filter(|u| crate::jobs::is_openable(u));
    let mut actions = row![ghost("Back to the matter", Some(Message::CloseEvidence))]
        .spacing(space::SM)
        .align_y(Alignment::Center);
    if let Some(u) = original {
        actions = actions.push(ghost("Open original ↗", Some(Message::OpenLink(u))));
    }
    // Which source this came from: the declared source's icon and label.
    let mut from = row![].spacing(space::SM).align_y(Alignment::Center);
    match sources::source_of(app, &r) {
        Some(d) => {
            from = from
                .push(crate::ui::icons::icon(d.icon, color::TEXT_MUTED.get()))
                .push(
                    text(d.label.to_uppercase())
                        .size(size::SMALL)
                        .font(theme::SANS_SEMIBOLD)
                        .color(color::TEXT_MUTED),
                );
        }
        None => from = from.push(label("SOURCE")),
    }
    let card = container(
        column![
            row![
                from,
                iced::widget::space::horizontal(),
                mono(r.id.clone())
                    .size(size::SMALL)
                    .color(color::TEXT_FAINT),
            ]
            .align_y(Alignment::Center),
            hline(),
            body,
        ]
        .spacing(space::LG),
    )
    .padding(space::XL)
    .width(Length::Fill)
    .max_width(layout::READ_W)
    .style(theme::card);
    scrollable(
        column![card, actions]
            .spacing(space::LG)
            .padding(iced::Padding::ZERO.right(space::MD)),
    )
    .height(Length::Fill)
    .into()
}

/// A generic item: title, subtitle and time, the fields table, the body.
fn generic<'a>(it: &sources::Item) -> Element<'a, Message> {
    let mut c = Column::new().spacing(space::LG);
    let mut top = column![
        text(dec(&it.title).into_owned())
            .size(size::BODY)
            .font(theme::SANS_SEMIBOLD)
    ]
    .spacing(space::XS);
    let mut sub = row![].spacing(space::MD).align_y(Alignment::Center);
    if let Some(st) = it.subtitle.as_deref().filter(|v| !v.trim().is_empty()) {
        sub = sub.push(
            text(dec(st).into_owned())
                .size(size::SMALL)
                .color(color::TEXT_MUTED),
        );
    }
    if let Some(t) = it.timestamp {
        sub = sub.push(
            mono(
                t.with_timezone(&Local)
                    .format("%a %-d %b %H:%M")
                    .to_string(),
            )
            .size(size::SMALL)
            .color(color::TEXT_FAINT),
        );
    }
    top = top.push(sub);
    c = c.push(top);
    if !it.fields.is_empty() {
        let rows: Vec<(String, String)> = it
            .fields
            .iter()
            .map(|f| (f.key.clone(), f.value.clone()))
            .collect();
        c = c.push(table(rows));
    }
    if let Some(b) = it.body.as_deref().filter(|b| !b.trim().is_empty()) {
        let mut paras = Column::new().spacing(space::MD);
        for p in b.split("\n\n").filter(|p| !p.trim().is_empty()) {
            paras = paras.push(
                text(dec(p.trim()).into_owned())
                    .size(size::BODY)
                    .line_height(1.6),
            );
        }
        c = c.push(column![hline(), paras].spacing(space::LG));
    }
    c.into()
}

/// Label/value rows (empty values skipped).
fn table<'a>(rows: Vec<(String, String)>) -> Element<'a, Message> {
    let mut c = Column::new().spacing(space::SM);
    for (k, v) in rows.into_iter().filter(|(_, v)| !v.trim().is_empty()) {
        c = c.push(
            row![
                text(k)
                    .size(size::SMALL)
                    .color(color::TEXT_MUTED)
                    .width(Length::Fixed(layout::DATE_COL)),
                text(dec(&v).into_owned())
                    .size(size::SMALL)
                    .width(Length::Fill),
            ]
            .spacing(space::MD),
        );
    }
    c.into()
}

/// A title and label/value rows (empty values skipped).
fn fields<'a>(title: &str, rows: Vec<(&'static str, String)>) -> Element<'a, Message> {
    column![
        text(dec(title).into_owned())
            .size(size::BODY)
            .font(theme::SANS_SEMIBOLD),
        table(rows.into_iter().map(|(k, v)| (k.to_owned(), v)).collect()),
    ]
    .spacing(space::SM)
    .into()
}

fn event(app: &App, i: usize) -> Element<'_, Message> {
    let e = &app.snap.events[i];
    let (s, t) = (e.start.with_timezone(&Local), e.end.with_timezone(&Local));
    let when = if e.all_day {
        s.format("%a %-d %b, all day").to_string()
    } else {
        format!("{}–{}", s.format("%a %-d %b %H:%M"), t.format("%H:%M"))
    };
    fields(
        &e.title,
        vec![
            ("When", when),
            ("Calendar", e.calendar.clone()),
            ("Location", e.location.clone().unwrap_or_default()),
        ],
    )
}

/// One mail, read-only: sender, date, subject and the rendered body (the
/// snippet while the body loads or when it cannot be read).
fn mail(app: &App, i: usize) -> Element<'_, Message> {
    let m = &app.snap.mail[i];
    let head = row![
        avatar(&m.from_name, layout::AVATAR_LG),
        column![
            fit(
                &m.from_name,
                size::BODY.get(),
                theme::SANS_SEMIBOLD.get(),
                color::TEXT.get()
            ),
            fit(
                &m.from_addr,
                size::SMALL.get(),
                theme::MONO.get(),
                color::TEXT_MUTED.get()
            ),
        ]
        .spacing(space::XXS)
        .width(Length::Fill),
        mono(
            m.received
                .with_timezone(&Local)
                .format("%a %-d %b %H:%M")
                .to_string()
        )
        .size(size::SMALL)
        .color(color::TEXT_MUTED),
    ]
    .spacing(space::MD)
    .align_y(Alignment::Center);
    let body: Element<'_, Message> = match &app.mail_render {
        Some((id, r)) if *id == m.id => body_of(r, app.show_quoted),
        _ => text(dec(&m.snippet).into_owned())
            .size(size::BODY)
            .line_height(1.6)
            .into(),
    };
    column![
        text(dec(&m.subject).into_owned())
            .size(size::BODY)
            .font(theme::SANS_SEMIBOLD),
        head,
        body,
    ]
    .spacing(space::LG)
    .into()
}

/// One paragraph as rich text: bold spans, clickable links (https only).
fn para_view(p: &[Seg], c: iced::Color) -> Element<'_, Message> {
    let spans: Vec<iced::widget::text::Span<'_, String>> = p
        .iter()
        .map(|s| match s {
            Seg::Text(t) => iced::widget::span(t.as_str()).color(c),
            Seg::Bold(b) => iced::widget::span(b.as_str())
                .font(theme::SANS_BOLD)
                .color(c),
            Seg::Link { label, url } => iced::widget::span(label.as_str())
                .color(color::ACCENT)
                .underline(true)
                .link(url.clone()),
        })
        .collect();
    iced::widget::rich_text(spans)
        .on_link_click(Message::OpenLink)
        .size(size::BODY)
        .line_height(1.6)
        .width(Length::Fill)
        .into()
}

/// The rendered body: paragraphs, dimmed signature, collapsible quotes.
fn body_of(r: &Rendered, show_quoted: bool) -> Element<'_, Message> {
    let mut c = Column::new().spacing(space::MD).width(Length::Fill);
    for p in &r.main {
        c = c.push(para_view(p, color::TEXT.get()));
    }
    if !r.signature.is_empty() {
        let mut sig = Column::new().spacing(space::XS);
        for p in &r.signature {
            sig = sig.push(para_view(p, color::TEXT_MUTED.get()));
        }
        c = c.push(column![label("--"), sig].spacing(space::XS));
    }
    if r.has_quoted() {
        c = c.push(
            button(
                row![
                    mono("···").size(size::SMALL).color(color::TEXT_MUTED),
                    text(if show_quoted {
                        "Hide quoted text"
                    } else {
                        "Show quoted text"
                    })
                    .size(size::SMALL),
                ]
                .spacing(space::SM)
                .align_y(Alignment::Center),
            )
            .padding([space::XS, space::MD])
            .style(theme::thread_stub)
            .on_press(Message::ToggleQuoted),
        );
        if show_quoted {
            let mut q = Column::new().spacing(space::SM);
            for p in &r.quoted {
                q = q.push(para_view(p, color::TEXT_MUTED.get()));
            }
            c = c.push(
                container(q)
                    .padding(iced::Padding::ZERO.left(space::MD))
                    .style(theme::quote_rail),
            );
        }
    }
    c.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::sources::{Ref, fixtures};

    fn r(source_id: &str, id: &str) -> Ref {
        Ref {
            source_id: source_id.into(),
            id: id.into(),
            label: "x".into(),
            url: None,
        }
    }

    #[test]
    fn refs_resolve_by_declared_kind() {
        let mut app = crate::ui::snap::demo_app(crate::ui::demo::snapshot());
        app.snap.declared = fixtures::sources();
        app.snap.evidence = fixtures::items();
        // Kind mail / calendar: the special views.
        assert_eq!(
            resolve(&app, &r("mail", "demo-mail-2")),
            Some(Item::Mail(2))
        );
        assert_eq!(
            resolve(&app, &r("mail", "demo-thread-0")),
            Some(Item::Mail(0))
        );
        let ev = app.snap.events[0].id.clone();
        assert_eq!(resolve(&app, &r("calendar", &ev)), Some(Item::Event(0)));
        // Anything else: a generic item, or nothing.
        assert!(matches!(
            resolve(&app, &r("tracker", "T-123")),
            Some(Item::Generic(i)) if i.fields.len() == 4
        ));
        assert_eq!(resolve(&app, &r("tracker", "nope")), None);
        // Mail is only special when a source of kind mail is declared.
        app.snap.declared.clear();
        assert_eq!(resolve(&app, &r("mail", "demo-mail-2")), None);
    }
}
