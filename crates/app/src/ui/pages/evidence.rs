//! Evidence: one raw item (a mail, event, PR/issue or Arc item) behind a
//! matter, opened from the matter's Sources chips. Read-only, with a way back
//! to the matter. Raw items are never a destination of their own.

use super::mail_body::{Rendered, Seg};
use super::{avatar, dec, fit, hline, label};
use crate::theme::{self, color, layout, size, space};
use crate::ui::page::Header;
use crate::ui::widgets::{ghost, mono, muted};
use crate::ui::{App, Message};
use chrono::Local;
use daily_core::Snapshot;
use daily_core::matters::{MatterSource, MatterSourceType as T};
use iced::widget::{Column, button, column, container, row, scrollable, text};
use iced::{Alignment, Element, Length};

/// What a source points at in Daily's local data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Mail(usize),
    Event(usize),
    Pr(usize),
    Issue(usize),
    Arc(usize),
}

/// Find the local item a matter source refers to (by id, `repo#number`,
/// thread id or url). `None`: Daily has no local copy (Discord, docs, …).
pub fn resolve(snap: &Snapshot, s: &MatterSource) -> Option<Item> {
    let r = s.reference.as_str();
    let url = s.url.as_deref();
    match s.kind {
        T::Mail | T::Thread => {
            if let Some(i) = snap.mail.iter().position(|m| m.id == r) {
                return Some(Item::Mail(i));
            }
            // A thread: its latest message.
            snap.mail
                .iter()
                .enumerate()
                .filter(|(_, m)| m.thread_id.as_deref() == Some(r))
                .max_by_key(|(_, m)| m.received)
                .map(|(i, _)| Item::Mail(i))
        }
        T::Event => snap.events.iter().position(|e| e.id == r).map(Item::Event),
        T::Pr => snap
            .pull_requests
            .iter()
            .position(|p| {
                p.id == r || format!("{}#{}", p.repo, p.number) == r || Some(p.url.as_str()) == url
            })
            .map(Item::Pr),
        T::Issue => snap
            .issues
            .iter()
            .position(|x| {
                x.id == r || format!("{}#{}", x.repo, x.number) == r || Some(x.url.as_str()) == url
            })
            .map(Item::Issue),
        T::Arc => snap
            .arc
            .iter()
            .position(|a| a.id == r || Some(a.url.as_str()) == url)
            .map(Item::Arc),
        T::Discord | T::Doc | T::Other => None,
    }
}

fn kind_label(k: T) -> &'static str {
    match k {
        T::Mail => "MAIL",
        T::Thread => "MAIL THREAD",
        T::Pr => "PULL REQUEST",
        T::Issue => "ISSUE",
        T::Arc => "ARC",
        T::Event => "EVENT",
        T::Discord => "DISCORD",
        T::Doc => "DOCUMENT",
        T::Other => "SOURCE",
    }
}

/// The open evidence: (matter index, source index), if both still exist.
fn open(app: &App) -> Option<(usize, usize)> {
    let (mid, si) = app.evidence.as_ref()?;
    let mi = app.snap.matters.iter().position(|m| m.id == *mid)?;
    (*si < app.snap.matters[mi].sources.len()).then_some((mi, *si))
}

pub fn header(app: &App) -> Option<Header<'_>> {
    let (mi, si) = open(app)?;
    let m = &app.snap.matters[mi];
    let s = &m.sources[si];
    let back = button(
        text(format!(
            "← {}",
            super::ellipsize(&dec(&m.title), 260.0, size::SMALL, theme::SANS)
        ))
        .size(size::SMALL)
        .color(color::ACCENT),
    )
    .padding([space::XS, space::MD])
    .style(theme::chip(false))
    .on_press(Message::CloseEvidence);
    Some(Header {
        title: s.label.as_str(),
        subtitle: format!("Evidence for: {}", dec(&m.title)).into(),
        actions: Some(back.into()),
    })
}

pub fn view(app: &App) -> Element<'_, Message> {
    let Some((mi, si)) = open(app) else {
        return muted("This source is no longer part of the matter.").into();
    };
    let s = &app.snap.matters[mi].sources[si];
    let item = resolve(&app.snap, s);
    let body: Element<'_, Message> = match item {
        Some(Item::Mail(i)) => mail(app, i),
        Some(Item::Event(i)) => event(app, i),
        Some(Item::Pr(i)) => {
            let p = &app.snap.pull_requests[i];
            fields(
                &p.title,
                vec![
                    ("Repository", format!("{}#{}", p.repo, p.number)),
                    ("Author", p.author.clone()),
                    ("Updated", p.updated.with_timezone(&Local).format("%a %-d %b %H:%M").to_string()),
                ],
            )
        }
        Some(Item::Issue(i)) => {
            let x = &app.snap.issues[i];
            fields(
                &x.title,
                vec![
                    ("Repository", format!("{}#{}", x.repo, x.number)),
                    ("Labels", x.labels.join(", ")),
                    ("Updated", x.updated.with_timezone(&Local).format("%a %-d %b %H:%M").to_string()),
                ],
            )
        }
        Some(Item::Arc(i)) => {
            let a = &app.snap.arc[i];
            let opt = |o: &Option<String>| o.as_deref().map(|v| dec(v).into_owned()).unwrap_or_default();
            fields(
                &a.name,
                vec![
                    ("Status", opt(&a.status)),
                    ("Phase", opt(&a.phase)),
                    ("Next step", opt(&a.next_step)),
                    ("Owner", opt(&a.owner)),
                ],
            )
        }
        None => muted(if s.url.as_deref().is_some_and(crate::jobs::is_openable) {
            "Nod has no local copy of this source. Your agent read it; open the original to see it."
        } else {
            "Nod has no local copy of this source and no link to it. Your agent read it; ask it with Act on the matter."
        })
        .into(),
    };
    let original = s
        .url
        .as_deref()
        .filter(|u| crate::jobs::is_openable(u))
        .or_else(|| match item {
            Some(Item::Pr(i)) => Some(app.snap.pull_requests[i].url.as_str()),
            Some(Item::Issue(i)) => Some(app.snap.issues[i].url.as_str()),
            Some(Item::Arc(i)) => Some(app.snap.arc[i].url.as_str()),
            _ => None,
        })
        .filter(|u| crate::jobs::is_openable(u));
    let mut actions = row![ghost("Back to the matter", Some(Message::CloseEvidence))]
        .spacing(space::SM)
        .align_y(Alignment::Center);
    if let Some(u) = original {
        actions = actions.push(ghost(
            "Open original ↗",
            Some(Message::OpenLink(u.to_owned())),
        ));
    }
    let card = container(
        column![
            row![
                label(kind_label(s.kind)),
                iced::widget::space::horizontal(),
                mono(s.reference.as_str())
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

/// A title and label/value rows (empty values skipped).
fn fields<'a>(title: &str, rows: Vec<(&'static str, String)>) -> Element<'a, Message> {
    let mut c = Column::new().spacing(space::SM).push(
        text(dec(title).into_owned())
            .size(size::BODY)
            .font(theme::SANS_SEMIBOLD),
    );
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
            fit(&m.from_name, size::BODY, theme::SANS_SEMIBOLD, color::TEXT),
            fit(&m.from_addr, size::SMALL, theme::MONO, color::TEXT_MUTED),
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
        c = c.push(para_view(p, color::TEXT));
    }
    if !r.signature.is_empty() {
        let mut sig = Column::new().spacing(space::XS);
        for p in &r.signature {
            sig = sig.push(para_view(p, color::TEXT_MUTED));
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
                q = q.push(para_view(p, color::TEXT_MUTED));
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

    fn src(kind: T, r: &str) -> MatterSource {
        MatterSource {
            kind,
            reference: r.into(),
            label: "x".into(),
            url: None,
            source_id: None,
        }
    }

    #[test]
    fn sources_resolve_to_local_items() {
        let snap = crate::ui::demo::snapshot();
        assert_eq!(
            resolve(&snap, &src(T::Mail, "demo-mail-2")),
            Some(Item::Mail(2))
        );
        assert_eq!(
            resolve(&snap, &src(T::Thread, "demo-thread-0")),
            Some(Item::Mail(0))
        );
        let p = &snap.pull_requests[0];
        assert_eq!(
            resolve(&snap, &src(T::Pr, &format!("{}#{}", p.repo, p.number))),
            Some(Item::Pr(0))
        );
        assert_eq!(
            resolve(&snap, &src(T::Arc, "projects/northwind-pilot"))
                .map(|i| matches!(i, Item::Arc(_))),
            Some(true)
        );
        assert_eq!(resolve(&snap, &src(T::Discord, "#ops")), None);
        assert_eq!(resolve(&snap, &src(T::Mail, "nope")), None);
        // The demo matters' mail/thread/event sources point at real demo items.
        for m in &snap.matters {
            for s in &m.sources {
                if matches!(s.kind, T::Mail | T::Thread | T::Event)
                    && s.reference.starts_with("demo-")
                {
                    assert!(resolve(&snap, s).is_some(), "{} -> {}", m.id, s.reference);
                }
            }
        }
    }
}
