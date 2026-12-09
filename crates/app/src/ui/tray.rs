//! The global activity tray: everything Daily has asked the user's agent to
//! do, so nothing set in motion is lost when a panel closes.
//!
//! - [`pill`]: always in the top bar ("2 running · 1 needs you", animated
//!   running glyph, badge = unseen finished + needs you).
//! - [`panel`]: the tray, grouped Needs you / Running / Queued / Failed /
//!   Earlier today (done, 24 h): human title, kind icon, live elapsed time,
//!   summary and result link. A row reopens its Fix/Act card or answer.
//!
//! Entries are recorded when a request is queued ([`Tray::record`]) and
//! moved along by the bus (`AgentRequest` delivery, `AgentResult`).
//! Closing any panel never cancels a request.

use super::widgets::{mono, muted};
use super::{App, Message};
use crate::motion;
use crate::theme::{self, color, overlay, size, space};
use chrono::{DateTime, Local, Utc};
use daily_core::{AgentDelivery, AgentKind, AgentResult, ResultStatus};
use iced::widget::{Column, button, column, container, row, scrollable, text};
use iced::{Alignment, Color, Element, Length};
use std::time::{Duration, Instant};

/// Finished requests stay in the tray this long.
pub const KEEP: Duration = Duration::from_secs(24 * 3600);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    NeedsYou,
    Running,
    Sent,
    Queued,
    Failed,
    Done,
}

impl State {
    fn label(self) -> &'static str {
        match self {
            State::NeedsYou => "Needs you",
            State::Running => "Running",
            State::Sent => "Sent",
            State::Queued => "Queued",
            State::Failed => "Failed",
            State::Done => "Done",
        }
    }

    fn color(self) -> Color {
        match self {
            State::NeedsYou => color::ACCENT,
            State::Running | State::Sent => color::OK,
            State::Queued => color::ACCENT,
            State::Failed => color::URGENT,
            State::Done => color::TEXT_MUTED,
        }
    }

    fn finished(self) -> bool {
        matches!(self, State::Done | State::Failed)
    }

    /// Still with the agent (the running glyph animates).
    pub fn live(self) -> bool {
        matches!(self, State::Running | State::Sent | State::Queued)
    }
}

/// What a tray row reopens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Opens {
    /// A Fix/Act card (index into `App::fixes`).
    Card(usize),
    /// Nothing beyond the row (answer shown inline).
    Inline,
}

#[derive(Debug, Clone)]
pub struct Entry {
    pub request_id: String,
    pub title: String,
    pub kind: AgentKind,
    pub created_at: DateTime<Utc>,
    pub since: Instant,
    pub state: State,
    pub finished: Option<Instant>,
    pub summary: Option<String>,
    pub link: Option<String>,
    pub opens: Opens,
    /// Finished (or needs you) and not looked at in the tray yet.
    pub unseen: bool,
    /// The agent said the proposal expired: offer "Run Fix again".
    pub expired: bool,
    /// Already run again as this request.
    pub retried_as: Option<String>,
    /// A result for it was rejected or ignored (shown, never silent).
    pub warning: Option<String>,
}

#[derive(Debug, Default)]
pub struct Tray {
    pub list: Vec<Entry>,
    /// The expanded row (its full summary).
    pub expanded: Option<usize>,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Open,
    Row(usize),
    Link(usize),
    /// Re-send the original request of card N (its proposal expired).
    Rerun(usize),
    /// Re-send the original request behind tray row N (no card for it,
    /// e.g. after a restart).
    RetryRow(usize),
}

/// A human title for a request: kind + subject + the first words of a prompt.
pub fn title(kind: AgentKind, subject: Option<&str>, prompt: Option<&str>) -> String {
    let words = |p: &str| {
        let w: Vec<&str> = p.split_whitespace().collect();
        let mut s = w.iter().take(7).copied().collect::<Vec<_>>().join(" ");
        if w.len() > 7 {
            s.push('…');
        }
        s
    };
    let subj = subject.map(str::trim).filter(|s| !s.is_empty());
    let mut t = match (kind, subj, prompt.map(str::trim).filter(|p| !p.is_empty())) {
        (AgentKind::Act, Some(s), Some(p)) => format!("{s}: {}", capital(&words(p))),
        (AgentKind::Act, Some(s), None) => format!("Acting on {s}"),
        (AgentKind::Fix, Some(s), _) => format!("Fixing {s}"),
        (AgentKind::DraftReply, Some(s), _) => format!("Drafting reply: {s}"),
        (AgentKind::Ask, _, Some(p)) => format!("Asked: {}", words(p)),
        (AgentKind::Approve, Some(s), _) => format!("Approved: {s}"),
        (AgentKind::Dismiss, Some(s), _) => format!("Dismissed: {s}"),
        (_, Some(s), _) => s.to_owned(),
        (_, None, Some(p)) => capital(&words(p)),
        (k, None, None) => capital(&k.as_str().replace('_', " ")),
    };
    if t.chars().count() > 90 {
        t = t.chars().take(89).collect::<String>() + "…";
    }
    t
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

impl Tray {
    /// A request was queued.
    pub fn record(&mut self, request_id: String, kind: AgentKind, title: String, opens: Opens) {
        if self.list.iter().any(|e| e.request_id == request_id) {
            return;
        }
        self.list.push(Entry {
            request_id,
            title,
            kind,
            created_at: Utc::now(),
            since: Instant::now(),
            state: State::Queued,
            finished: None,
            summary: None,
            link: None,
            opens,
            unseen: false,
            expired: false,
            retried_as: None,
            warning: None,
        });
    }

    fn find(&mut self, id: &str) -> Option<&mut Entry> {
        self.list.iter_mut().find(|e| e.request_id == id)
    }

    /// Merge the persisted activity list (dd-link's outbox + results): it
    /// survives restarts and knows titles and seen marks. Rows this session
    /// already has keep what they reopen.
    pub fn load(&mut self, entries: Vec<daily_core::matters::ActivityEntry>, now: Instant) {
        use daily_core::matters::ActivityState as A;
        let ago = |t: DateTime<Utc>| {
            (Utc::now() - t)
                .to_std()
                .map_or(now, |d| now.checked_sub(d).unwrap_or(now))
        };
        for e in entries {
            let state = match e.state {
                A::Queued => State::Queued,
                A::Sent => State::Sent,
                A::Running => State::Running,
                A::NeedsYou => State::NeedsYou,
                A::Done => State::Done,
                A::Failed => State::Failed,
            };
            let summary = e
                .summary
                .or_else(|| e.delivery_error.as_ref().map(|x| format!("Retrying: {x}")));
            let unseen = !e.seen && (state.finished() || state == State::NeedsYou);
            match self.list.iter_mut().find(|x| x.request_id == e.request_id) {
                Some(x) => {
                    x.state = state;
                    if summary.is_some() {
                        x.summary = summary;
                    }
                    if e.link.is_some() {
                        x.link = e.link;
                    }
                    if state.finished() && x.finished.is_none() {
                        x.finished = Some(e.finished_at.map_or(now, ago));
                    }
                    x.unseen = unseen;
                    x.expired = e.expired;
                    x.warning = e.warning;
                    if e.retried_as.is_some() {
                        x.retried_as = e.retried_as;
                    }
                }
                None => self.list.push(Entry {
                    request_id: e.request_id,
                    title: e.title,
                    kind: e.kind,
                    created_at: e.created_at,
                    since: ago(e.created_at),
                    state,
                    finished: e.finished_at.filter(|_| state.finished()).map(ago),
                    summary,
                    link: e.link,
                    opens: Opens::Inline,
                    unseen,
                    expired: e.expired,
                    retried_as: e.retried_as,
                    warning: e.warning,
                }),
            }
        }
    }

    /// Delivery progress from the outbox.
    pub fn on_delivery(&mut self, id: &str, d: &AgentDelivery) {
        let Some(e) = self.find(id) else { return };
        if e.state.finished() || e.state == State::NeedsYou {
            return;
        }
        e.state = match d {
            AgentDelivery::Delivered => State::Sent,
            AgentDelivery::Queued | AgentDelivery::NotConfigured => State::Queued,
            AgentDelivery::Retrying { error, .. } => {
                e.summary = Some(format!("Retrying: {error}"));
                State::Queued
            }
            AgentDelivery::Answered => e.state,
        };
    }

    /// The agent's result (or a later push of it).
    pub fn on_result(&mut self, r: &AgentResult) {
        let Some(e) = self.find(&r.request_id) else {
            return;
        };
        let needs_you = r.proposal.as_ref().is_some_and(|p| {
            p.actions
                .iter()
                .any(|a| a.status == daily_core::ActionStatus::Proposed)
        });
        let state = match r.status {
            ResultStatus::NeedsYou => State::NeedsYou,
            ResultStatus::Pending => State::Sent,
            ResultStatus::Running => State::Running,
            ResultStatus::Failed | ResultStatus::Error => State::Failed,
            _ if needs_you => State::NeedsYou,
            ResultStatus::Done | ResultStatus::Ok => State::Done,
        };
        if let Some(s) = r
            .proposal
            .as_ref()
            .map(|p| p.summary.clone())
            .or_else(|| r.summary.clone())
            .or_else(|| r.error.clone())
            .filter(|s| !s.is_empty())
        {
            e.summary = Some(s);
        }
        if r.link.is_some() {
            e.link = r.link.clone();
        }
        if state != e.state {
            e.unseen = state.finished() || state == State::NeedsYou;
            e.expired = r.is_expired();
            if state.finished() {
                e.finished = Some(Instant::now());
            }
            e.state = state;
        }
    }

    /// Needs-you entries that the user has since handled move on.
    pub fn set_state(&mut self, id: &str, s: State) {
        if let Some(e) = self.find(id)
            && e.state != s
        {
            e.state = s;
            if s.finished() {
                e.finished = Some(Instant::now());
            }
        }
    }

    pub fn count(&self, s: State) -> usize {
        self.list.iter().filter(|e| e.state == s).count()
    }

    /// Badge: unseen finished + everything that needs you.
    pub fn badge(&self) -> usize {
        self.list
            .iter()
            .filter(|e| e.state == State::NeedsYou || (e.unseen && e.state.finished()))
            .count()
    }

    pub fn animating(&self) -> bool {
        self.list.iter().any(|e| e.state.live())
    }

    /// The tray was looked at: finished entries are seen.
    pub fn seen(&mut self) {
        for e in &mut self.list {
            if e.state.finished() {
                e.unseen = false;
            }
        }
    }

    /// Drop finished entries older than [`KEEP`].
    pub fn prune(&mut self, now: Instant) {
        self.list.retain(|e| {
            e.finished
                .is_none_or(|t| now.saturating_duration_since(t) < KEEP)
        });
    }
}

// --- View -------------------------------------------------------------------------------

/// Small monochrome text label for a request kind (no glyphs).
fn kind_label(k: AgentKind) -> &'static str {
    match k {
        AgentKind::Fix => "Fix",
        AgentKind::Act => "Act",
        AgentKind::Ask => "Ask",
        AgentKind::DraftReply => "Draft",
        AgentKind::Approve => "Approve",
        AgentKind::Dismiss => "Dismiss",
        AgentKind::MarkRead | AgentKind::MarkUnread => "Mail",
        AgentKind::DoIt => "Do it",
        AgentKind::StepDone | AgentKind::StepUndone => "Step",
        AgentKind::Sync => "Sync",
    }
}

fn elapsed(e: &Entry, now: Instant) -> String {
    let end = e.finished.unwrap_or(now);
    let s = end.saturating_duration_since(e.since).as_secs();
    let t = if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        format!("{}m {:02}s", s / 60, s % 60)
    } else {
        format!("{}h {:02}m", s / 3600, (s % 3600) / 60)
    };
    if e.state.finished() {
        let at = e.created_at.with_timezone(&Local).format("%H:%M");
        format!("{at} · took {t}")
    } else {
        t
    }
}

/// The running glyph: a rotating quarter (static when motion is reduced).
pub fn spinner(app: &App) -> &'static str {
    const F: [&str; 4] = ["◐", "◓", "◑", "◒"];
    let p = motion::cycle(app.page_since, motion::dur::BREATHE, app.clock.now);
    F[((p * 4.0) as usize).min(3)]
}

/// The always-visible pill. `None` when nothing was ever asked.
pub fn pill(app: &App) -> Option<Element<'_, Message>> {
    let a = &app.tray;
    if a.list.is_empty() {
        return None;
    }
    let running = a.list.iter().filter(|e| e.state.live()).count();
    let needs = a.count(State::NeedsYou);
    let failed = a
        .list
        .iter()
        .filter(|e| e.state == State::Failed && e.unseen)
        .count();
    let mut parts: Vec<Element<'_, Message>> = Vec::new();
    if running > 0 {
        parts.push(
            row![
                mono(spinner(app))
                    .size(size::SMALL)
                    .color(color::TEXT_MUTED),
                mono(format!("{running} running"))
                    .size(size::SMALL)
                    .color(color::TEXT),
            ]
            .spacing(space::XS)
            .align_y(Alignment::Center)
            .into(),
        );
    }
    if needs > 0 {
        parts.push(
            mono(format!("{needs} needs you"))
                .size(size::SMALL)
                .color(color::ACCENT)
                .into(),
        );
    }
    if failed > 0 {
        parts.push(
            mono(format!("{failed} failed"))
                .size(size::SMALL)
                .color(color::URGENT)
                .into(),
        );
    }
    if parts.is_empty() {
        parts.push(
            text("Activity")
                .size(size::SMALL)
                .color(color::TEXT_MUTED)
                .into(),
        );
    }
    let mut r = row![].spacing(space::SM).align_y(Alignment::Center);
    for (i, p) in parts.into_iter().enumerate() {
        if i > 0 {
            r = r.push(mono("·").size(size::SMALL).color(color::TEXT_FAINT));
        }
        r = r.push(p);
    }
    let badge = a.badge();
    if badge > 0 {
        r = r.push(
            container(
                mono(badge.to_string())
                    .size(size::SMALL)
                    .color(color::TEXT_ON_ACCENT),
            )
            .padding([0.0, space::XS + space::XXS])
            .style(theme::activity_badge),
        );
    }
    let hot = needs > 0 || running > 0;
    Some(
        button(r)
            .padding([space::XS, space::MD])
            .style(theme::activity_pill(if hot {
                color::ACCENT
            } else {
                color::TEXT_FAINT
            }))
            .on_press(Message::Tray(Msg::Open))
            .into(),
    )
}

fn section<'a>(label: &'a str, n: usize, c: Color) -> Element<'a, Message> {
    row![
        text(label)
            .size(size::SMALL)
            .font(theme::SANS_SEMIBOLD)
            .color(c),
        mono(n.to_string())
            .size(size::SMALL)
            .color(color::TEXT_MUTED),
    ]
    .spacing(space::SM)
    .align_y(Alignment::Center)
    .into()
}

fn entry_row<'a>(app: &'a App, i: usize, e: &'a Entry) -> Element<'a, Message> {
    let now = app.clock.now;
    // Leading mark: a static dot while live, else the kind as quiet text.
    let mark: Element<'a, Message> = if e.state.live() {
        container(
            container(iced::widget::Space::new())
                .width(Length::Fixed(theme::layout::DOT))
                .height(Length::Fixed(theme::layout::DOT))
                .style(theme::status_dot(e.state.color(), true)),
        )
        .center_x(Length::Fixed(theme::layout::LEAD))
        .into()
    } else {
        text(kind_label(e.kind))
            .size(size::SMALL)
            .font(theme::SANS_SEMIBOLD)
            .color(color::TEXT_MUTED)
            .width(Length::Fixed(theme::layout::LEAD))
            .into()
    };
    let mut head = row![
        mark,
        column![
            text(e.title.as_str())
                .size(size::BODY)
                .font(theme::SANS_SEMIBOLD)
                .wrapping(text::Wrapping::WordOrGlyph),
            row![
                text(e.state.label())
                    .size(size::SMALL)
                    .font(theme::SANS_SEMIBOLD)
                    .color(e.state.color()),
                mono(elapsed(e, now))
                    .size(size::SMALL)
                    .color(color::TEXT_MUTED),
            ]
            .spacing(space::SM)
            .align_y(Alignment::Center),
        ]
        .spacing(space::XXS)
        .width(Length::Fill),
    ]
    .spacing(space::MD)
    .align_y(Alignment::Center);
    if e.unseen {
        head = head.push(
            container(iced::widget::Space::new())
                .width(Length::Fixed(theme::layout::DOT))
                .height(Length::Fixed(theme::layout::DOT))
                .style(theme::status_dot(e.state.color(), true)),
        );
    }
    let mut col = column![head].spacing(space::SM);
    let expanded = app.tray.expanded == Some(i);
    if let Some(s) = &e.summary {
        let s = if expanded || s.chars().count() <= 140 {
            s.clone()
        } else {
            s.chars().take(139).collect::<String>() + "…"
        };
        col = col.push(
            container(
                text(s)
                    .size(size::SMALL)
                    .color(color::TEXT_MUTED)
                    .wrapping(text::Wrapping::WordOrGlyph),
            )
            .padding(iced::Padding::ZERO.left(theme::layout::LEAD + space::MD)),
        );
    }
    if let Some(w) = &e.warning {
        col = col.push(
            container(
                text(format!("⚠ Nod could not use a result: {w}"))
                    .size(size::SMALL)
                    .color(color::URGENT)
                    .wrapping(text::Wrapping::WordOrGlyph),
            )
            .padding(iced::Padding::ZERO.left(theme::layout::LEAD + space::MD)),
        );
    }
    let mut links = row![].spacing(space::MD).align_y(Alignment::Center);
    let expired = match e.opens {
        // One retry per card: on the fix/act/do-it row, not the approve.
        Opens::Card(fi) if e.state == State::Failed && e.kind != AgentKind::Approve => {
            app.fixes.list.get(fi).filter(|f| f.expired())
        }
        _ => None,
    };
    if let Some(f) = expired {
        col = col.push(
            container(
                text("The proposal expired before it was approved. Run it again for a fresh one.")
                    .size(size::SMALL)
                    .color(color::URGENT)
                    .wrapping(text::Wrapping::WordOrGlyph),
            )
            .padding(iced::Padding::ZERO.left(theme::layout::LEAD + space::MD)),
        );
        if let Opens::Card(fi) = e.opens {
            links = links.push(super::widgets::primary(
                f.rerun_label(),
                Some(Message::Tray(Msg::Rerun(fi))),
            ));
        }
    }
    if expired.is_none() && matches!(e.opens, Opens::Inline) && e.expired {
        match &e.retried_as {
            None => {
                links = links.push(super::widgets::primary(
                    if e.kind == AgentKind::Act {
                        "Run Act again"
                    } else if e.kind == AgentKind::DoIt {
                        "Run it again"
                    } else {
                        "Run Fix again"
                    },
                    Some(Message::Tray(Msg::RetryRow(i))),
                ));
            }
            Some(_) => {
                links = links.push(
                    text("Ran again: see the newer request above.")
                        .size(size::SMALL)
                        .color(color::TEXT_MUTED),
                );
            }
        }
    }
    if matches!(e.opens, Opens::Card(_)) {
        links = links.push(super::widgets::link(
            if e.state == State::NeedsYou {
                "Review proposal →"
            } else {
                "Open card →"
            },
            Message::Tray(Msg::Row(i)),
        ));
    }
    if e.link.is_some() {
        links = links.push(super::widgets::link(
            "Open result ↗",
            Message::Tray(Msg::Link(i)),
        ));
    }
    col = col
        .push(container(links).padding(iced::Padding::ZERO.left(theme::layout::LEAD + space::MD)));
    let row_el: Element<'a, Message> = button(col)
        .width(Length::Fill)
        .padding(space::MD)
        .style(theme::row_item(expanded))
        .on_press(Message::Tray(Msg::Row(i)))
        .into();
    // A request that just arrived slides in.
    let p =
        motion::Tween::new(e.since, motion::dur::ENTER, motion::ease::out_cubic).at(app.clock.now);
    super::anim::slide_from(row_el, p, color::SURFACE, -motion::dist::STREAM)
}

/// The tray panel (docked right like the AI panel).
pub fn panel(app: &App) -> Element<'_, Message> {
    let a = &app.tray;
    let head = row![
        column![
            text("Activity").size(size::BODY).font(theme::SANS_BOLD),
            muted("Everything you asked your agent to do."),
        ]
        .spacing(space::XXS),
        iced::widget::space::horizontal(),
        super::widgets::keys("esc"),
    ]
    .spacing(space::MD)
    .align_y(Alignment::Center);
    let mut c = Column::new().spacing(space::LG).push(head);
    if a.list.is_empty() {
        c = c.push(muted(
            "Nothing yet. Fix, Act, Do it for me and questions to your agent show up here, \
             and stay here when you close a panel.",
        ));
    }
    let groups: [(&str, &[State], Color); 5] = [
        ("NEEDS YOU", &[State::NeedsYou], color::ACCENT),
        ("RUNNING", &[State::Running, State::Sent], color::OK),
        ("QUEUED", &[State::Queued], color::TEXT_MUTED),
        ("FAILED", &[State::Failed], color::URGENT),
        ("EARLIER TODAY", &[State::Done], color::TEXT_MUTED),
    ];
    for (label, states, col) in groups {
        let mut idx: Vec<usize> = (0..a.list.len())
            .filter(|&i| states.contains(&a.list[i].state))
            .collect();
        if idx.is_empty() {
            continue;
        }
        // Newest first.
        idx.sort_by_key(|&i| std::cmp::Reverse(a.list[i].since));
        let mut g = Column::new()
            .spacing(space::XXS)
            .push(container(section(label, idx.len(), col)).padding([0.0, space::XS]));
        for i in idx {
            g = g.push(entry_row(app, i, &a.list[i]));
        }
        c = c.push(g);
    }
    c = c.push(
        row![
            muted("Closing a panel never cancels a request. Finished items stay 24 hours.")
                .size(size::SMALL)
        ]
        .align_y(Alignment::Center),
    );
    container(
        container(
            scrollable(c.padding(space::XL))
                .height(Length::Fill)
                .width(Length::Fill)
                .style(theme::scrollbar),
        )
        .width(Length::Fixed(overlay::SIDE_SHEET_W))
        .height(Length::Fill)
        .style(theme::glass(theme::radius::LG)),
    )
    .padding(overlay::EDGE_W)
    .style(theme::gradient_edge(theme::radius::LG, true))
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn result(id: &str, status: ResultStatus) -> AgentResult {
        AgentResult {
            request_id: id.into(),
            matter_id: None,
            error_code: None,
            kind: AgentKind::Ask,
            status,
            summary: Some("ok".into()),
            draft: None,
            error: None,
            link: None,
            actions: vec![],
            proposal: None,
            item: None,
            received_at: Utc::now(),
        }
    }

    #[test]
    fn titles_are_human() {
        assert_eq!(
            title(
                AgentKind::Act,
                Some("Lakeside depot"),
                Some("add a note that the meter is swapped tomorrow morning please")
            ),
            "Lakeside depot: Add a note that the meter is…"
        );
        assert_eq!(
            title(AgentKind::Fix, Some("Harbor Street 12"), None),
            "Fixing Harbor Street 12"
        );
        assert_eq!(
            title(AgentKind::Ask, None, Some("what can wait?")),
            "Asked: what can wait?"
        );
    }

    #[test]
    fn lifecycle_and_badge() {
        let mut a = Tray::default();
        a.record("r1".into(), AgentKind::Ask, "Asked".into(), Opens::Inline);
        a.record("r1".into(), AgentKind::Ask, "dup".into(), Opens::Inline);
        assert_eq!(a.list.len(), 1);
        assert!(a.animating());
        a.on_delivery("r1", &AgentDelivery::Delivered);
        assert_eq!(a.list[0].state, State::Sent);
        a.on_result(&result("r1", ResultStatus::Running));
        assert_eq!(a.list[0].state, State::Running);
        assert_eq!(a.badge(), 0);
        a.on_result(&result("r1", ResultStatus::Done));
        assert_eq!(a.list[0].state, State::Done);
        assert_eq!(a.badge(), 1);
        // A late delivery event never moves a finished entry back.
        a.on_delivery("r1", &AgentDelivery::Queued);
        assert_eq!(a.list[0].state, State::Done);
        a.seen();
        assert_eq!(a.badge(), 0);
        a.prune(Instant::now() + KEEP + Duration::from_secs(1));
        assert!(a.list.is_empty());
    }

    #[test]
    fn persisted_list_survives_restart_and_keeps_seen_marks() {
        use daily_core::matters::{ActivityEntry, ActivityState as A};
        let e = |id: &str, state: A, seen: bool| ActivityEntry {
            request_id: id.into(),
            title: format!("Request {id}"),
            kind: AgentKind::Act,
            created_at: Utc::now() - chrono::Duration::minutes(5),
            state,
            finished_at: Some(Utc::now() - chrono::Duration::minutes(1)),
            delivery_error: None,
            link: None,
            summary: Some("Note added".into()),
            item: None,
            matter_id: None,
            has_proposal: false,
            seen,
            expired: false,
            retried_as: None,
            retry_of: None,
            warning: None,
            answered_later: false,
            target: daily_core::matters::RowTarget::Request {
                request_id: id.into(),
            },
        };
        // A fresh app (after a restart) gets the list back.
        let mut t = Tray::default();
        t.load(
            vec![
                e("a", A::Running, true),
                e("b", A::Done, false),
                e("c", A::Done, true),
            ],
            Instant::now(),
        );
        assert_eq!(t.list.len(), 3);
        assert_eq!(t.list[0].state, State::Running);
        assert!(t.list[0].since < Instant::now());
        assert_eq!(t.badge(), 1);
        // A later load updates in place.
        t.load(vec![e("a", A::Done, false)], Instant::now());
        assert_eq!(t.list.len(), 3);
        assert_eq!(t.list[0].state, State::Done);
        assert_eq!(t.badge(), 2);
    }

    #[test]
    fn open_proposal_needs_you() {
        let mut a = Tray::default();
        a.record(
            "f1".into(),
            AgentKind::Fix,
            "Fixing x".into(),
            Opens::Card(0),
        );
        let mut r = result("f1", ResultStatus::Done);
        r.kind = AgentKind::Fix;
        r.proposal = Some(daily_core::Proposal {
            proposed_at: None,
            summary: "Two steps".into(),
            actions: vec![],
        });
        a.on_result(&r);
        assert_eq!(a.list[0].state, State::Done);
        a.set_state("f1", State::NeedsYou);
        assert_eq!(a.badge(), 1);
    }
}
