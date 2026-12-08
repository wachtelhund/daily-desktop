//! Mail: three panes.
//!
//! - List: virtualised (only rows in view are built), fixed-height rows with
//!   avatar, unread dot, star, AI priority badge.
//! - Thread: subject, earlier messages in the thread (collapsed), the message.
//! - AI insight: priority badge, why it matters, the reply-draft editor.
//!
//! Mail is sent only when the user approves it (through their agent); a draft can also be
//! copied into the mail client.

use super::mail_body::{Rendered, Seg};
use super::{avatar, dec, dot_soft, empty_state, fit, hline, label, priority_badge};
use crate::theme::{self, color, layout, size, space};
use crate::ui::derived::MailFilter;
use crate::ui::widgets::{ghost, keys, mono, muted};
use crate::ui::{App, DraftSource, FixSubject, Message, Sel};
use crate::vlist;
use chrono::{Datelike, Local};
use iced::widget::{Column, button, column, container, row, scrollable, text, text_editor};
use iced::{Alignment, Element, Length, Padding};
use std::time::Instant;

pub const LIST_ID: &str = "mail-list";

/// Earlier messages of a thread shown above the open one, at most.
const THREAD_MAX: usize = 6;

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

pub fn view(app: &App) -> Element<'_, Message> {
    let t = app.scroll_bench.is_some().then(std::time::Instant::now);
    let page = page(app);
    if let (Some(t), Ok(mut v)) = (t, crate::ui::bench::VIEW_MS.lock()) {
        v.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    page
}

fn page(app: &App) -> Element<'_, Message> {
    if app.snap.mail.is_empty() {
        return empty_state(
            "✉",
            color::CYAN,
            "No mail yet",
            "Your agent pushes mail into Daily with daily ingest. It shows up here the moment it lands.",
            Some("daily ingest mail --json <file>"),
        );
    }
    iced::widget::responsive(move |avail| {
        if avail.width >= layout::MAIL_LIST + layout::INSIGHT_W + layout::READ_MIN {
            row![
                list_pane(app, layout::MAIL_LIST),
                thread_pane(app, true),
                insight_pane(app)
            ]
            .height(Length::Fill)
            .into()
        } else {
            // Narrow window: list + one scrolling reader with the insight below.
            let list_w = (avail.width * 0.45).clamp(layout::MAIL_LIST_MIN, layout::MAIL_LIST);
            let reader: Element<'_, Message> = if selected(app).is_some() {
                scrollable(
                    column![
                        thread_pane(app, false),
                        container(insight_column(app))
                            .padding(Padding::from([0.0, space::XL]).bottom(space::XL))
                    ]
                    .width(Length::Fill),
                )
                .height(Length::Fill)
                .into()
            } else {
                thread_pane(app, true)
            };
            row![list_pane(app, list_w), reader]
                .height(Length::Fill)
                .into()
        }
    })
    .into()
}

// ---------------------------------------------------------------------------
// List
// ---------------------------------------------------------------------------

fn header(app: &App) -> Element<'_, Message> {
    let unread = app.derived.mail_list(MailFilter::Unread).len();
    let reply = app.derived.kpi.to_answer;
    let mut filters = row![].spacing(space::XS);
    for f in MailFilter::ALL {
        let n = app.derived.mail_list(f).len();
        let on = app.mail_filter == f;
        filters = filters.push(
            button(
                row![
                    text(f.label()).size(size::SMALL),
                    mono(n.to_string()).size(size::CAPTION).color(if on {
                        color::CYAN
                    } else {
                        color::TEXT_MUTED
                    })
                ]
                .spacing(space::XS + 2.0)
                .align_y(Alignment::Center),
            )
            .padding([space::XS + 1.0, space::MD - 2.0])
            .style(theme::chip(on))
            .on_press(Message::MailFilter(f)),
        );
    }
    column![
        row![
            text("Inbox").size(size::HEADLINE).font(theme::SANS_BOLD),
            iced::widget::space::horizontal(),
            column![
                row![
                    mono(unread.to_string())
                        .size(size::SMALL)
                        .font(theme::MONO_BOLD)
                        .color(color::CYAN),
                    muted("unread"),
                ]
                .spacing(space::XS)
                .align_y(Alignment::Center),
                row![
                    mono(reply.to_string())
                        .size(size::SMALL)
                        .font(theme::MONO_BOLD)
                        .color(color::MAGENTA),
                    muted("need reply"),
                ]
                .spacing(space::XS)
                .align_y(Alignment::Center),
            ]
            .align_x(Alignment::End),
        ]
        .align_y(Alignment::Center),
        filters.wrap().vertical_spacing(space::XS),
    ]
    .spacing(space::LG)
    .padding(Padding::from([space::XL, space::LG]).bottom(space::MD))
    .into()
}

fn mail_row(app: &App, i: u32) -> Element<'_, Message> {
    let m = &app.snap.mail[i as usize];
    let r = &app.derived.mail[i as usize];
    let selected = app.sel_mail.as_deref() == Some(m.id.as_str());
    let strong = if m.unread {
        color::TEXT
    } else {
        color::TEXT_MUTED
    };

    // Fixed-width unread slot: the dot's glow never reaches the name.
    let unread_mark: Element<'_, Message> = container(if m.unread {
        dot_soft(color::CYAN, 6.0)
    } else {
        iced::widget::space().into()
    })
    .center_x(Length::Fixed(layout::UNREAD_SLOT))
    .into();
    let mut top = row![
        unread_mark,
        fit(
            &m.from_name,
            size::BODY,
            if m.unread {
                theme::SANS_SEMIBOLD
            } else {
                theme::SANS
            },
            strong,
        ),
    ]
    .spacing(space::XS)
    .align_y(Alignment::Center);
    if m.flagged {
        top = top.push(text("★").size(size::SMALL).color(color::MAGENTA));
    }
    top = top.push(
        mono(&r.time)
            .size(size::CAPTION)
            .color(if m.unread {
                color::CYAN
            } else {
                color::TEXT_MUTED
            })
            .wrapping(text::Wrapping::None),
    );

    let mut subject = row![
        iced::widget::space().width(Length::Fixed(layout::UNREAD_SLOT)),
        fit(&m.subject, size::SMALL, theme::SANS, strong)
    ]
    .spacing(space::XS)
    .align_y(Alignment::Center);
    if let Some(p) = r.priority.filter(|p| *p >= daily_core::Priority::High) {
        subject = subject.push(priority_badge(p));
    }

    button(
        row![
            avatar(&m.from_name, layout::AVATAR),
            column![
                top,
                subject,
                row![
                    iced::widget::space().width(Length::Fixed(layout::UNREAD_SLOT)),
                    fit(&m.snippet, size::CAPTION, theme::SANS, color::TEXT_MUTED)
                ]
                .spacing(space::XS),
            ]
            .spacing(space::XXS + 1.0)
            .width(Length::Fill),
        ]
        .spacing(space::SM)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fixed(layout::MAIL_ROW - space::XS))
    .padding([space::SM, space::MD])
    .style(theme::mail_row(selected, m.unread))
    .on_press(Message::Select(Sel::Mail(i)))
    .into()
}

fn list(app: &App) -> Element<'_, Message> {
    let ids = app.derived.mail_list(app.mail_filter);
    if ids.is_empty() {
        let (title, body) = match app.mail_filter {
            MailFilter::Important => (
                "Nothing urgent",
                "No mail needs a reply or was flagged by the AI. Enjoy it.",
            ),
            MailFilter::Unread => ("Inbox zero", "Every message has been read."),
            MailFilter::Starred => ("No starred mail", "Star mail in your mail client."),
            MailFilter::All => ("No mail", "Your agent pushes mail via daily ingest."),
        };
        return container(
            column![
                text(title).size(size::BODY).font(theme::SANS_SEMIBOLD),
                muted(body).align_x(Alignment::Center),
            ]
            .spacing(space::XS)
            .align_x(Alignment::Center),
        )
        .padding(space::XL)
        .center_x(Length::Fill)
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

fn list_pane(app: &App, width: f32) -> Element<'_, Message> {
    container(column![header(app), list(app)].height(Length::Fill))
        .width(Length::Fixed(width))
        .height(Length::Fill)
        .style(theme::rail)
        .into()
}

// ---------------------------------------------------------------------------
// Thread
// ---------------------------------------------------------------------------

fn selected(app: &App) -> Option<usize> {
    let id = app.sel_mail.as_deref()?;
    app.snap.mail.iter().position(|m| m.id == id)
}

/// "Tue 8 Dec 2026".
fn long_date(t: chrono::DateTime<Local>) -> String {
    use crate::ui::derived::{MONTHS_SHORT, WEEKDAYS_SHORT};
    format!(
        "{} {} {} {}",
        WEEKDAYS_SHORT[t.weekday().num_days_from_monday() as usize],
        t.day(),
        MONTHS_SHORT[t.month0() as usize],
        t.year()
    )
}

/// Earlier messages in the same thread (oldest first), excluding `i`.
fn thread_of(app: &App, i: usize) -> Vec<usize> {
    let m = &app.snap.mail[i];
    let Some(tid) = m.thread_id.as_deref() else {
        return Vec::new();
    };
    let mut v: Vec<usize> = app
        .snap
        .mail
        .iter()
        .enumerate()
        .filter(|(j, x)| *j != i && x.thread_id.as_deref() == Some(tid) && x.received <= m.received)
        .map(|(j, _)| j)
        .collect();
    v.sort_by_key(|&j| app.snap.mail[j].received);
    let skip = v.len().saturating_sub(THREAD_MAX);
    v.split_off(skip)
}

fn thread_stub(app: &App, j: usize) -> Element<'_, Message> {
    let m = &app.snap.mail[j];
    button(
        row![
            avatar(&m.from_name, 24.0),
            container(fit(
                &m.from_name,
                size::SMALL,
                theme::SANS_SEMIBOLD,
                color::TEXT
            ))
            .width(Length::FillPortion(1)),
            container(fit(&m.snippet, size::SMALL, theme::SANS, color::TEXT_MUTED))
                .width(Length::FillPortion(3)),
            mono(&app.derived.mail[j].time)
                .size(size::CAPTION)
                .color(color::TEXT_MUTED)
                .wrapping(text::Wrapping::None),
        ]
        .spacing(space::MD)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([space::SM, space::MD])
    .style(theme::thread_stub)
    .on_press(Message::Select(Sel::Mail(j as u32)))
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
                .color(color::CYAN)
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
pub(crate) fn rendered_body(r: &Rendered, show_quoted: bool) -> Element<'_, Message> {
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
                    .padding(Padding::ZERO.left(space::MD))
                    .style(theme::quote_rail),
            );
        }
    }
    c.into()
}

/// The reader. `fill`: the message card takes the remaining height and its
/// body scrolls (wide layout); otherwise everything flows in an outer scroll.
fn thread_pane(app: &App, fill: bool) -> Element<'_, Message> {
    let Some(i) = selected(app) else {
        return container(
            column![
                text("Pick a message")
                    .size(size::TITLE)
                    .font(theme::SANS_SEMIBOLD),
                row![
                    keys("j"),
                    keys("k"),
                    muted("to move"),
                    iced::widget::space().width(space::SM),
                    keys("u"),
                    muted("to mark unread"),
                ]
                .spacing(space::XS)
                .align_y(Alignment::Center),
            ]
            .spacing(space::MD)
            .align_x(Alignment::Center),
        )
        .center(Length::Fill)
        .into();
    };
    let m = &app.snap.mail[i];
    let received = m.received.with_timezone(&Local);

    let mut tags = row![].spacing(space::SM).align_y(Alignment::Center);
    tags = tags.push(crate::ui::widgets::pill(&m.mailbox, color::TEXT_MUTED));
    if m.needs_reply {
        tags = tags.push(crate::ui::widgets::pill("Needs reply", color::MAGENTA));
    }
    if m.flagged {
        tags = tags.push(crate::ui::widgets::pill("★ Starred", color::MAGENTA));
    }
    if m.unread {
        tags = tags.push(crate::ui::widgets::pill("Unread", color::CYAN));
    }
    // Tags wrap in the flexible part; "Mark unread" keeps its width.
    let mut tags = row![container(tags.wrap().vertical_spacing(space::XS)).width(Length::Fill)]
        .spacing(space::SM)
        .align_y(Alignment::Start);
    if let Some(i) = selected(app) {
        tags = tags.push(crate::ui::fix::act_button(Message::ActFor(
            crate::ui::FixSubject::Item(Sel::Mail(i as u32)),
        )));
    }
    if !m.unread {
        tags = tags.push(
            button(
                row![
                    text("Mark unread")
                        .size(size::SMALL)
                        .wrapping(text::Wrapping::None),
                    keys("u")
                ]
                .spacing(space::SM)
                .align_y(Alignment::Center),
            )
            .padding([space::XXS, space::SM])
            .style(theme::button_ghost)
            .on_press(Message::MarkUnread),
        );
    }

    let mut c = Column::new().spacing(space::LG).max_width(layout::READ_W);
    if fill {
        c = c.height(Length::Fill);
    }
    c = c.push(tags);
    c = c.push(
        text(
            super::ellipsize(
                &dec(&m.subject),
                layout::READ_W * 1.5,
                size::HEADLINE,
                theme::SANS_BOLD,
            )
            .into_owned(),
        )
        .size(size::HEADLINE)
        .font(theme::SANS_BOLD)
        .line_height(1.25),
    );

    let earlier = thread_of(app, i);
    if !earlier.is_empty() {
        let mut t = Column::new().spacing(space::XS);
        t = t.push(label(if earlier.len() == 1 {
            "1 EARLIER MESSAGE"
        } else {
            "EARLIER MESSAGES"
        }));
        for j in earlier {
            t = t.push(thread_stub(app, j));
        }
        c = c.push(t);
    }

    let para = |s: &str| {
        text(dec(s).into_owned())
            .size(size::BODY)
            .line_height(1.6)
            .width(Length::Fill)
    };
    let body: Element<'_, Message> = match &app.mail_body {
        Some((id, Ok(_)))
            if *id == m.id && app.mail_render.as_ref().is_some_and(|(r, _)| r == id) =>
        {
            let (_, rd) = app.mail_render.as_ref().expect("checked");
            rendered_body(rd, app.show_quoted)
        }
        Some((id, Err(_))) if *id == m.id => column![
            para(&m.snippet),
            muted("Showing the preview; the full message could not be read."),
        ]
        .spacing(space::SM)
        .into(),
        // Body still loading (or empty): the snippet stands in, no spinner.
        _ => para(&m.snippet).into(),
    };

    // Sender (flexible, ellipsis) | date (fixed width, right-aligned).
    let head = row![
        avatar(&m.from_name, layout::AVATAR_LG),
        column![
            fit(&m.from_name, size::BODY, theme::SANS_SEMIBOLD, color::TEXT),
            fit(&m.from_addr, size::CAPTION, theme::MONO, color::TEXT_MUTED),
        ]
        .spacing(space::XXS)
        .width(Length::Fill),
        column![
            mono(long_date(received))
                .size(size::CAPTION)
                .color(color::TEXT_MUTED)
                .wrapping(text::Wrapping::None),
            mono(received.format("%H:%M").to_string())
                .size(size::SMALL)
                .color(color::CYAN)
                .wrapping(text::Wrapping::None),
        ]
        .spacing(space::XXS)
        .width(Length::Fixed(layout::DATE_COL))
        .align_x(Alignment::End),
    ]
    .spacing(space::MD)
    .align_y(Alignment::Center);

    let body: Element<'_, Message> = if fill {
        // The message card takes the remaining height; its body scrolls.
        scrollable(body)
            .height(Length::Fill)
            .width(Length::Fill)
            .direction(scrollable::Direction::Vertical(
                scrollable::Scrollbar::new()
                    .width(3.0)
                    .scroller_width(3.0)
                    .spacing(space::SM),
            ))
            .into()
    } else {
        body
    };
    let mut card = container(column![head, hline(), body].spacing(space::LG))
        .padding(space::XL)
        .width(Length::Fill)
        .style(theme::card);
    if fill {
        card = card.height(Length::Fill);
    }
    c = c.push(card);

    let outer = container(c)
        .padding([space::XL, space::XL])
        .center_x(Length::Fill);
    if fill {
        outer.height(Length::Fill).into()
    } else {
        outer.into()
    }
}

// ---------------------------------------------------------------------------
// AI insight
// ---------------------------------------------------------------------------

fn insight_pane(app: &App) -> Element<'_, Message> {
    container(scrollable(insight_column(app).padding(space::LG)).height(Length::Fill))
        .width(Length::Fixed(layout::INSIGHT_W))
        .height(Length::Fill)
        .style(theme::side_panel)
        .into()
}

fn insight_column(app: &App) -> Column<'_, Message> {
    let head = row![
        text("✦").size(size::TITLE).color(color::MAGENTA),
        text("AI insight")
            .size(size::TITLE)
            .font(theme::SANS_SEMIBOLD),
        iced::widget::space::horizontal(),
        keys("a"),
    ]
    .spacing(space::SM)
    .align_y(Alignment::Center);

    let mut c = Column::new().spacing(space::LG).push(head);

    match selected(app) {
        None => {
            c = c.push(muted(
                "Select a message to see why it matters and a suggested reply.",
            ));
        }
        Some(i) => {
            let r = &app.derived.mail[i];
            let ins = r.insight.map(|x| &app.snap.insights[x as usize]);
            match ins {
                Some(ins) => {
                    c = c.push(
                        container(
                            column![
                                row![
                                    label("PRIORITY"),
                                    iced::widget::space::horizontal(),
                                    priority_badge(ins.priority),
                                ]
                                .align_y(Alignment::Center),
                                hline(),
                                label("WHY IT MATTERS"),
                                text(dec(&ins.why).into_owned())
                                    .size(size::BODY)
                                    .line_height(1.5),
                            ]
                            .spacing(space::MD),
                        )
                        .padding(space::LG)
                        .width(Length::Fill)
                        .style(theme::insight_card),
                    );
                }
                None => {
                    c = c.push(
                        container(
                            column![
                                label("NOT ANALYSED YET"),
                                muted(
                                    "Daily asks the AI in the background. Run it now for a priority and a draft."
                                ),
                            ]
                            .spacing(space::SM),
                        )
                        .padding(space::LG)
                        .width(Length::Fill)
                        .style(theme::inset),
                    );
                }
            }

            // A fix proposal for this mail (ui3's component), inline.
            let target = crate::ui::fix::Target {
                kind: crate::ui::fix::Kind::Mail,
                id: app.snap.mail[i].id.clone(),
            };
            if let Some(fi) = app.fixes.for_target(&target) {
                c = c.push(crate::ui::fix::card(
                    &app.fixes,
                    fi,
                    crate::ui::fix::agent_name(app),
                    app.clock.now,
                ));
            }
            c = c.push(draft_section(app, i));
        }
    }

    c
}

/// "REPLY DRAFT": who wrote it, the agent's pending / failed state, the
/// editor, and the actions (draft with the agent, copy, fix).
fn draft_section(app: &App, i: usize) -> Element<'_, Message> {
    let agent = crate::ui::fix::agent_name(app);
    let source: Element<'_, Message> = match app.draft_source {
        DraftSource::Offline => crate::ui::widgets::pill("Offline draft", color::TEXT_MUTED),
        DraftSource::Agent => crate::ui::widgets::pill("From your agent", color::CYAN),
        DraftSource::None => iced::widget::space::horizontal().width(0).into(),
    };
    let mut c = Column::new().spacing(space::SM).push(
        row![
            label("REPLY DRAFT"),
            iced::widget::space::horizontal(),
            source
        ]
        .align_y(Alignment::Center),
    );

    let req = app
        .draft_req
        .as_ref()
        .filter(|d| app.sel_mail.as_deref() == Some(d.mail_id.as_str()));
    match req {
        Some(d) if d.error.is_none() => c = c.push(drafting_card(agent, d.since, app.clock.now)),
        Some(d) => {
            c = c.push(
                container(
                    column![
                        row![
                            text("!").size(size::SMALL).color(color::ROSE),
                            text(format!("{agent} could not draft a reply"))
                                .size(size::SMALL)
                                .font(theme::SANS_SEMIBOLD),
                        ]
                        .spacing(space::SM),
                        muted(dec(d.error.as_deref().unwrap_or_default()).into_owned())
                            .size(size::CAPTION),
                        row![
                            iced::widget::space::horizontal(),
                            ghost("Retry", Some(Message::AgentDraft))
                        ],
                    ]
                    .spacing(space::SM),
                )
                .padding(space::MD)
                .width(Length::Fill)
                .style(theme::fix_card(color::ROSE, false)),
            );
        }
        None => {}
    }

    let drafting = req.is_some_and(|d| d.error.is_none());
    c = c.push(
        text_editor(&app.draft)
            .placeholder("Write a reply, or ask your agent to draft one …")
            .on_action(Message::DraftEdit)
            .height(Length::Fixed(layout::EDITOR_H * 1.5))
            .padding(space::MD)
            .size(size::SMALL)
            .style(theme::editor),
    );
    let ask = if app.draft_source == DraftSource::Agent {
        "Redraft"
    } else {
        "Draft reply"
    };
    c = c.push(
        row![
            ghost(
                "Copy draft",
                (!app.draft.is_empty()).then_some(Message::CopyDraft)
            ),
            iced::widget::space::horizontal(),
            crate::ui::fix::act_button(Message::ActFor(crate::ui::FixSubject::Item(Sel::Mail(
                i as u32
            )))),
            crate::ui::fix::button(Message::FixFor(FixSubject::Item(Sel::Mail(i as u32)))),
            crate::ui::widgets::primary(ask, (!drafting).then_some(Message::AgentDraft)),
        ]
        .spacing(space::SM)
        .align_y(Alignment::Center),
    );
    c.push(
        muted(if !app.agent_missing {
            "Sends only when you approve. Or copy the draft into your mail client."
        } else {
            "Connect your agent in ~/.daily/agent.json to get drafts. Sends only when you approve."
        })
        .size(size::CAPTION),
    )
    .into()
}

/// "<agent> is drafting…": the shared synthwave sweep, breathing dots and the
/// time waited. Static under reduce motion (the sweep and dots hold still).
fn drafting_card<'a>(agent: &str, since: Instant, now: Instant) -> Element<'a, Message> {
    let dots = (0..3).fold(row![].spacing(space::XXS), |r, k| {
        let a = if crate::motion::reduced() {
            0.7
        } else {
            let phase = since + std::time::Duration::from_millis(180 * k);
            0.25 + 0.75 * crate::motion::breathe(phase, now)
        };
        r.push(
            text("●")
                .size(size::CAPTION)
                .color(theme::alpha(color::MAGENTA, a)),
        )
    });
    let secs = now.saturating_duration_since(since).as_secs();
    container(
        column![
            row![
                dots,
                text(format!("{agent} is drafting…"))
                    .size(size::SMALL)
                    .font(theme::SANS_SEMIBOLD),
                iced::widget::space::horizontal(),
                mono(format!("{secs}s"))
                    .size(size::CAPTION)
                    .color(color::TEXT_MUTED),
            ]
            .spacing(space::SM)
            .align_y(Alignment::Center),
            crate::ui::fix::sweep(since, now),
            muted("The draft lands here when your agent answers. Keep reading meanwhile.")
                .size(size::CAPTION),
        ]
        .spacing(space::SM),
    )
    .padding(space::MD)
    .width(Length::Fill)
    .style(theme::fix_card(color::MAGENTA, true))
    .into()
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
