//! "Låt AI fixa": what the AI gets, what to do with it, anything to add, and
//! one button. Runs as a background job (`jobs::ai`); progress is shown as
//! Skickad → AI jobbar → Klar, without a spinner.

use super::widgets::{ghost, keys, mono, muted};
use super::{App, Message, Sel};
use crate::jobs::{AiJob, AiOutcome};
use crate::theme::{self, color, layout, size, space};
use daily_core::{AiAction, AiTask, ItemRef, MailItem, PrRole};
use iced::widget::{button, column, container, row, scrollable, text, text_editor};
use iced::{Alignment, Element, Length, keyboard};

pub const EXTRA_ID: &str = "ai-extra";

#[derive(Debug, Clone, PartialEq, Eq)]
enum Status {
    Idle,
    Working,
    Done(String),
    Failed(String),
}

#[derive(Debug)]
pub struct Sheet {
    item: ItemRef,
    title: String,
    sub: String,
    context: String,
    mail: Option<MailItem>,
    pub action: AiAction,
    actions: &'static [AiAction],
    suggestion: Option<String>,
    pub extra: text_editor::Content,
    status: Status,
    seq: u64,
}

const MAIL_ACTIONS: &[AiAction] = &[AiAction::DraftReply, AiAction::Summarize, AiAction::Fix];
const PR_ACTIONS: &[AiAction] = &[AiAction::Review, AiAction::Summarize, AiAction::Fix];
const OTHER_ACTIONS: &[AiAction] = &[AiAction::Fix, AiAction::Summarize];

impl Sheet {
    pub fn new(app: &App, s: Sel) -> Option<Self> {
        let item = app.item_ref(s)?;
        let d = &app.derived;
        let (title, sub, context, mail, actions, action, suggestion) = match s {
            Sel::Mail(i) => {
                let m = &app.snap.mail[i as usize];
                let r = &d.mail[i as usize];
                (
                    m.subject.clone(),
                    format!("Från {} · {}", m.from_name, r.time),
                    format!(
                        "Mejl\nFrån: {}\nÄmne: {}\nMottaget: {}\nBehöver svar: {}",
                        m.from_name,
                        m.subject,
                        m.received.to_rfc3339(),
                        if m.needs_reply { "ja" } else { "nej" }
                    ),
                    Some(m.clone()),
                    MAIL_ACTIONS,
                    AiAction::DraftReply,
                    r.insight.map(|x| app.snap.insights[x as usize].why.clone()),
                )
            }
            Sel::Event(i) => {
                let e = &app.snap.events[i as usize];
                let r = &d.events[i as usize];
                (
                    e.title.clone(),
                    format!("{} · {}", r.day, r.span),
                    format!(
                        "Kalenderhändelse\nTitel: {}\nTid: {} {}\nKalender: {}\nPlats: {}\nSvar: {:?}",
                        e.title,
                        r.day,
                        r.span,
                        e.calendar,
                        e.location.as_deref().unwrap_or("-"),
                        e.attendance
                    ),
                    None,
                    OTHER_ACTIONS,
                    AiAction::Fix,
                    None,
                )
            }
            Sel::Pr(i) => {
                let p = &app.snap.pull_requests[i as usize];
                let review = p.role == PrRole::ReviewRequested;
                (
                    p.title.clone(),
                    format!("{}#{} · {}", p.repo, p.number, p.author),
                    format!(
                        "Pull request {}#{}\nTitel: {}\nFörfattare: {}\nCI: {:?}\nUtkast: {}\nRoll: {}\nLänk: {}",
                        p.repo,
                        p.number,
                        p.title,
                        p.author,
                        p.ci,
                        p.draft,
                        if review {
                            "användaren ombeds granska"
                        } else {
                            "användarens egen PR"
                        },
                        p.url
                    ),
                    None,
                    PR_ACTIONS,
                    if review {
                        AiAction::Review
                    } else {
                        AiAction::Fix
                    },
                    None,
                )
            }
            Sel::Issue(i) => {
                let x = &app.snap.issues[i as usize];
                (
                    x.title.clone(),
                    format!("{}#{}", x.repo, x.number),
                    format!(
                        "Ärende {}#{}\nTitel: {}\nEtiketter: {}\nLänk: {}",
                        x.repo,
                        x.number,
                        x.title,
                        x.labels.join(", "),
                        x.url
                    ),
                    None,
                    OTHER_ACTIONS,
                    AiAction::Fix,
                    None,
                )
            }
        };
        Some(Self {
            item,
            title,
            sub,
            context,
            mail,
            action,
            actions,
            suggestion,
            extra: text_editor::Content::new(),
            status: Status::Idle,
            seq: 0,
        })
    }

    /// Start a job, unless one is already running.
    pub fn submit(&mut self, seq: u64) -> Option<AiJob> {
        if self.status == Status::Working {
            return None;
        }
        self.status = Status::Working;
        self.seq = seq;
        Some(AiJob {
            task: AiTask {
                item: self.item.clone(),
                action: self.action,
                title: self.title.clone(),
                context: self.context.clone(),
                extra: self.extra.text().trim().to_owned(),
            },
            mail: self.mail.clone(),
        })
    }

    pub fn finish(&mut self, seq: u64, r: Result<AiOutcome, String>) {
        if seq != self.seq {
            return;
        }
        self.status = match r {
            Ok(o) => Status::Done(o.text),
            Err(e) => Status::Failed(e),
        };
    }

    pub fn result_text(&self) -> Option<&str> {
        match &self.status {
            Status::Done(t) => Some(t),
            _ => None,
        }
    }
}

fn progress(status: &Status) -> Element<'_, Message> {
    // Reached step: 0 sent, 1 working, 2 done.
    let reached = match status {
        Status::Idle => return iced::widget::space().into(),
        Status::Working => 1,
        Status::Done(_) | Status::Failed(_) => 2,
    };
    let failed = matches!(status, Status::Failed(_));
    let mut r = row![].spacing(space::SM).align_y(Alignment::Center);
    for (n, label) in ["Skickad", "AI jobbar", "Klar"].into_iter().enumerate() {
        let c = if n < reached || (n == 2 && !failed && reached == 2) {
            color::CYAN
        } else if n == reached {
            if failed {
                color::ORANGE
            } else {
                color::MAGENTA
            }
        } else {
            color::TEXT_MUTED
        };
        let label = if n == 2 && failed {
            "Misslyckades"
        } else {
            label
        };
        let mark = if n < reached || (n == 2 && reached == 2 && !failed) {
            "✓"
        } else {
            ["1", "2", "3"][n]
        };
        r = r.push(mono(mark).size(size::CAPTION).color(c));
        r = r.push(text(label).size(size::SMALL).color(c));
        if n < 2 {
            r = r.push(mono("→").size(size::CAPTION).color(color::TEXT_MUTED));
        }
    }
    r.into()
}

pub fn view(s: &Sheet) -> Element<'_, Message> {
    let head = row![
        text("✦").size(size::TITLE).color(color::MAGENTA),
        column![
            text("Låt AI fixa").size(size::TITLE).font(theme::SANS_BOLD),
            muted(&s.sub)
        ],
        iced::widget::space::horizontal(),
        keys("esc"),
    ]
    .spacing(space::MD)
    .align_y(Alignment::Center);

    let mut c = column![
        head,
        text(&s.title).size(size::BODY).font(theme::SANS_SEMIBOLD)
    ]
    .spacing(space::LG);

    if let (Some(why), Status::Idle) = (&s.suggestion, &s.status) {
        c = c.push(
            container(
                row![
                    text("✦").size(size::SMALL).color(color::MAGENTA),
                    text(why).size(size::SMALL)
                ]
                .spacing(space::SM),
            )
            .padding(space::MD)
            .width(Length::Fill)
            .style(theme::inset),
        );
    }

    let mut chips = row![].spacing(space::SM);
    for &a in s.actions {
        chips = chips.push(
            button(text(a.label_sv()).size(size::SMALL))
                .padding([space::XS, space::MD])
                .style(theme::chip(s.action == a))
                .on_press(Message::AiPick(a)),
        );
    }
    c = c.push(column![muted("Vad ska AI:n göra?"), chips].spacing(space::SM));

    c = c.push(
        column![
            muted("Något AI:n bör veta? (valfritt)"),
            text_editor(&s.extra)
                .id(EXTRA_ID)
                .placeholder("T.ex. ton, deadline eller vad du redan har gjort.")
                .on_action(Message::AiExtra)
                .key_binding(|kp| {
                    // ⌘↵ submits (handled by the shortcut listener), never a newline.
                    if kp.modifiers.command()
                        && matches!(kp.key, keyboard::Key::Named(keyboard::key::Named::Enter))
                    {
                        None
                    } else {
                        text_editor::Binding::from_key_press(kp)
                    }
                })
                .height(Length::Fixed(layout::EXTRA_H))
                .padding(space::MD)
                .style(theme::editor),
        ]
        .spacing(space::SM),
    );

    c = c.push(progress(&s.status));
    match &s.status {
        Status::Done(t) => {
            let mut res = column![
                scrollable(text(t).size(size::BODY)).height(Length::Shrink),
                row![
                    iced::widget::space::horizontal(),
                    ghost("Kopiera", Some(Message::AiCopy))
                ]
            ]
            .spacing(space::SM);
            if matches!(s.item, ItemRef::Mail(_)) && s.action == AiAction::DraftReply {
                res = res.push(muted("Utkastet ligger också i mejlvyn."));
            }
            c = c.push(
                container(res)
                    .padding(space::MD)
                    .width(Length::Fill)
                    .style(theme::inset),
            );
        }
        Status::Failed(e) => {
            c = c.push(
                column![
                    text("Det gick inte just nu. Försök igen om en stund.")
                        .size(size::SMALL)
                        .color(color::ORANGE),
                    muted(e)
                ]
                .spacing(space::XS),
            );
        }
        Status::Idle | Status::Working => {}
    }

    let (label, enabled) = match s.status {
        Status::Idle => ("Skicka till AI", true),
        Status::Working => ("Skickar …", false),
        Status::Done(_) | Status::Failed(_) => ("Skicka igen", true),
    };
    c = c.push(
        row![
            keys("⌘ ↵"),
            muted("skickar"),
            iced::widget::space::horizontal(),
            button(text(label).size(size::BODY).font(theme::SANS_SEMIBOLD))
                .padding([space::SM, space::LG])
                .style(theme::button_primary)
                .on_press_maybe(enabled.then_some(Message::AiSubmit)),
        ]
        .spacing(space::SM)
        .align_y(Alignment::Center),
    );

    container(c)
        .padding(space::XL)
        .width(Length::Fixed(layout::SHEET_W))
        .style(theme::sheet)
        .into()
}
