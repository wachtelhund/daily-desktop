//! Live "Agent activity": every request Daily sent to the user's agent, with
//! its delivery state, the agent's progress and (for `fix`) each proposed
//! action's status and link. Fed by `SyncEvent::AgentRequest` /
//! `SyncEvent::AgentResult`; newest first.

use super::Message;
use super::widgets::{faint, fit, fit_owned, mono, muted, section};
use crate::motion;
use crate::theme::{self, color, layout, size, space};
use chrono::{DateTime, Local};
use daily_core::{
    ActionStatus, AgentDelivery, AgentItem, AgentItemType, AgentKind, AgentResult, Snapshot,
    Timestamp,
};
use iced::widget::{Column, button, column, container, row, text};
use iced::{Alignment, Color, Element, Length};

/// Entries kept (oldest dropped).
const KEEP: usize = 50;
/// Entries shown on Home.
const SHOWN: usize = 8;

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub request_id: String,
    pub kind: AgentKind,
    pub item: Option<AgentItem>,
    /// When Daily first saw the request (elapsed time is measured from here).
    pub started: Timestamp,
    pub delivery: Option<AgentDelivery>,
    pub result: Option<AgentResult>,
}

/// Where a request is, as one word on screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Queued,
    Retrying(u32),
    /// No `~/.daily/agent.json` yet: waits in the outbox.
    NoAgent,
    Sent,
    Running,
    Done,
    Failed,
}

impl Phase {
    pub fn label(self) -> String {
        match self {
            Phase::Queued => "queued".into(),
            Phase::Retrying(n) => format!("retrying ({n})"),
            Phase::NoAgent => "waiting for agent setup".into(),
            Phase::Sent => "sent".into(),
            Phase::Running => "working".into(),
            Phase::Done => "done".into(),
            Phase::Failed => "failed".into(),
        }
    }

    pub fn color(self) -> Color {
        match self {
            Phase::Done => color::CYAN,
            Phase::Failed | Phase::Retrying(_) => color::ORANGE,
            Phase::NoAgent => color::TEXT_FAINT,
            Phase::Queued | Phase::Sent | Phase::Running => color::MAGENTA,
        }
    }

    /// Still moving: animated.
    pub fn live(self) -> bool {
        matches!(
            self,
            Phase::Queued | Phase::Retrying(_) | Phase::Sent | Phase::Running
        )
    }
}

impl Entry {
    pub fn phase(&self) -> Phase {
        if let Some(r) = &self.result {
            if r.status.is_failure() {
                return Phase::Failed;
            }
            // A finished fix whose approved actions still run is not done yet.
            let acting = r.proposal.as_ref().is_some_and(|p| {
                p.actions.iter().any(|a| {
                    matches!(
                        a.status,
                        ActionStatus::Approved | ActionStatus::Running | ActionStatus::Sending
                    )
                })
            });
            return if r.status.is_final() && !acting {
                Phase::Done
            } else {
                Phase::Running
            };
        }
        match &self.delivery {
            None | Some(AgentDelivery::Queued) => Phase::Queued,
            Some(AgentDelivery::Retrying { attempts, .. }) => Phase::Retrying(*attempts),
            Some(AgentDelivery::NotConfigured) => Phase::NoAgent,
            Some(AgentDelivery::Delivered | AgentDelivery::Answered) => Phase::Sent,
        }
    }

    fn link(&self) -> Option<&str> {
        self.result
            .as_ref()
            .and_then(|r| r.link.as_deref())
            .filter(|l| crate::jobs::is_openable(l))
    }
}

#[derive(Debug, Default)]
pub struct Feed {
    entries: Vec<Entry>,
}

impl Feed {
    fn slot(&mut self, id: &str, kind: AgentKind, now: Timestamp) -> &mut Entry {
        if let Some(i) = self.entries.iter().position(|e| e.request_id == id) {
            return &mut self.entries[i];
        }
        self.entries.insert(
            0,
            Entry {
                request_id: id.to_owned(),
                kind,
                item: None,
                started: now,
                delivery: None,
                result: None,
            },
        );
        self.entries.truncate(KEEP);
        &mut self.entries[0]
    }

    pub fn on_request(&mut self, id: &str, kind: AgentKind, state: AgentDelivery, now: Timestamp) {
        self.slot(id, kind, now).delivery = Some(state);
    }

    /// A request Daily just queued (the worker reports delivery later).
    pub fn on_queued(
        &mut self,
        id: &str,
        kind: AgentKind,
        item: Option<AgentItem>,
        state: AgentDelivery,
        now: Timestamp,
    ) {
        let e = self.slot(id, kind, now);
        if item.is_some() {
            e.item = item;
        }
        e.delivery = Some(state);
    }

    /// A `fix` for this item is still moving (the Fix button shows it, no double send).
    pub fn fixing(&self, item: &AgentItem) -> bool {
        self.entries
            .iter()
            .any(|e| e.kind == AgentKind::Fix && e.item.as_ref() == Some(item) && e.phase().live())
    }

    pub fn on_result(&mut self, r: AgentResult, now: Timestamp) {
        let e = self.slot(&r.request_id, r.kind, now);
        if e.item.is_none() {
            e.item.clone_from(&r.item);
        }
        e.result = Some(r);
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// Anything still moving (keeps the frame clock running for the pulse).
    pub fn live(&self) -> bool {
        self.entries.iter().any(|e| e.phase().live())
    }
}

fn kind_label(k: AgentKind) -> &'static str {
    match k {
        AgentKind::MarkRead => "Mark read",
        AgentKind::MarkUnread => "Mark unread",
        AgentKind::DraftReply => "Draft reply",
        AgentKind::Ask => "Ask",
        AgentKind::Fix => "Fix",
        AgentKind::Act => "Act",
        AgentKind::Approve => "Approve",
        AgentKind::Dismiss => "Dismiss",
        AgentKind::DoIt => "Do it for me",
        AgentKind::StepDone => "Step done",
        AgentKind::StepUndone => "Step undone",
        AgentKind::Sync => "Sync",
    }
}

/// The item's title from the snapshot ("Fix" etc. if unknown).
fn title(snap: &Snapshot, e: &Entry) -> String {
    let found = e.item.as_ref().and_then(|it| {
        let id = it.id.as_str();
        match it.kind {
            AgentItemType::Mail => snap.mail.iter().find(|m| m.id == id).map(|m| &m.subject),
            AgentItemType::Event => snap.events.iter().find(|x| x.id == id).map(|x| &x.title),
            AgentItemType::Pr => snap
                .pull_requests
                .iter()
                .find(|x| x.id == id)
                .map(|x| &x.title),
            AgentItemType::Issue => snap.issues.iter().find(|x| x.id == id).map(|x| &x.title),
            AgentItemType::Arc => snap.arc.iter().find(|x| x.id == id).map(|x| &x.name),
            AgentItemType::Matter => snap.matters.iter().find(|x| x.id == id).map(|x| &x.title),
        }
    });
    match found {
        Some(t) => t.clone(),
        None => match e.result.as_ref().and_then(|r| r.summary.as_deref()) {
            Some(s) if e.kind == AgentKind::Ask => s.to_owned(),
            _ => kind_label(e.kind).to_owned(),
        },
    }
}

/// "now", "42s", "12m", "3h", "2d".
pub fn elapsed(since: Timestamp, now: DateTime<Local>) -> String {
    let s = (now.with_timezone(&chrono::Utc) - since)
        .num_seconds()
        .max(0);
    match s {
        0..5 => "now".into(),
        5..60 => format!("{s}s"),
        60..3600 => format!("{}m", s / 60),
        3600..86400 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86400),
    }
}

fn action_phase(s: ActionStatus) -> (&'static str, Color, bool) {
    match s {
        ActionStatus::Proposed => ("proposed", color::VIOLET_LIGHT, false),
        ActionStatus::Approved => ("approved", color::MAGENTA, true),
        ActionStatus::Running => ("running", color::MAGENTA, true),
        ActionStatus::Sending => ("sending", color::MAGENTA, true),
        ActionStatus::Sent => ("sent", color::CYAN, false),
        ActionStatus::Done => ("done", color::CYAN, false),
        ActionStatus::Failed => ("failed", color::ORANGE, false),
        ActionStatus::Dismissed => ("dismissed", color::TEXT_FAINT, false),
    }
}

/// A status dot; live ones breathe (still under Reduce motion).
fn dot<'a>(c: Color, live: bool, pulse: f32) -> Element<'a, Message> {
    let c = if live {
        theme::alpha(c, 0.45 + 0.55 * pulse)
    } else {
        c
    };
    container(iced::widget::space())
        .width(Length::Fixed(layout::DOT))
        .height(Length::Fixed(layout::DOT))
        .style(theme::status_dot(c, true, live))
        .into()
}

fn open<'a>(url: &str) -> Element<'a, Message> {
    button(text("open ↗").size(size::CAPTION).color(color::CYAN))
        .padding(0)
        .style(theme::button_link)
        .on_press(Message::OpenLink(url.to_owned()))
        .into()
}

fn entry_view<'a>(
    snap: &'a Snapshot,
    e: &'a Entry,
    now: DateTime<Local>,
    pulse: f32,
) -> Element<'a, Message> {
    let ph = e.phase();
    let title = title(snap, e);
    // No item title: the kind is already the title, so the line under it is just the phase.
    let sub = if title == kind_label(e.kind) {
        ph.label()
    } else {
        format!("{} · {}", kind_label(e.kind), ph.label())
    };
    let mut head = row![
        dot(ph.color(), ph.live(), pulse),
        column![
            fit_owned(title, size::SMALL, color::TEXT),
            fit_owned(sub, size::CAPTION, ph.color()),
        ]
        .spacing(space::XXS)
        .width(Length::Fill),
        mono(elapsed(e.started, now))
            .size(size::CAPTION)
            .color(color::TEXT_FAINT)
            .wrapping(text::Wrapping::None),
    ]
    .spacing(space::MD)
    .align_y(Alignment::Center);
    if let Some(l) = e.link() {
        head = head.push(open(l));
    }
    let mut col = column![head].spacing(space::XS);
    if let Some(err) = e.result.as_ref().and_then(|r| r.error.as_deref()) {
        col = col.push(
            container(fit(err, size::CAPTION, theme::SANS, color::ORANGE))
                .padding(iced::Padding::ZERO.left(layout::DOT + space::MD)),
        );
    }
    if let Some(p) = e.result.as_ref().and_then(|r| r.proposal.as_ref()) {
        for a in &p.actions {
            let (label, c, live) = action_phase(a.status);
            let mut r = row![
                dot(c, live, pulse),
                container(fit(&a.title, size::CAPTION, theme::SANS, color::TEXT_MUTED))
                    .width(Length::Fill),
                text(label)
                    .size(size::CAPTION)
                    .color(c)
                    .wrapping(text::Wrapping::None),
            ]
            .spacing(space::SM)
            .align_y(Alignment::Center);
            if let Some(l) = a.link.as_deref().filter(|l| crate::jobs::is_openable(l)) {
                r = r.push(open(l));
            }
            col = col.push(container(r).padding(iced::Padding::ZERO.left(layout::DOT + space::MD)));
        }
    }
    container(col)
        .padding([space::SM, space::MD])
        .width(Length::Fill)
        .style(theme::inset)
        .into()
}

/// The Home rail card.
pub fn view<'a>(
    feed: &'a Feed,
    snap: &'a Snapshot,
    now: DateTime<Local>,
    clock: &motion::Clock,
) -> Element<'a, Message> {
    let entries = feed.entries();
    let body: Element<'a, Message> = if entries.is_empty() {
        column![
            muted("No agent activity yet."),
            faint(
                "Press Act or Fix on anything in Do next. Your agent's proposals, approvals and runs show up here live."
            ),
        ]
        .spacing(space::SM)
        .into()
    } else {
        let pulse = motion::breathe(clock.boot, clock.now);
        Column::with_children(
            entries
                .iter()
                .take(SHOWN)
                .map(|e| entry_view(snap, e, now, pulse)),
        )
        .spacing(space::SM)
        .into()
    };
    let live = entries.iter().filter(|e| e.phase().live()).count();
    let count: Option<Element<'a, Message>> =
        (live > 0).then(|| faint(format!("{live} running")).into());
    section("AGENT ACTIVITY", count, body).into()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use chrono::Duration;
    use daily_core::{Proposal, ProposalAction, ProposalActionType, ResultStatus};

    fn result(id: &str, status: ResultStatus) -> AgentResult {
        AgentResult {
            request_id: id.into(),
            kind: AgentKind::Fix,
            status,
            summary: None,
            draft: None,
            error: None,
            link: None,
            actions: Vec::new(),
            proposal: None,
            item: None,
            matter_id: None,
            received_at: chrono::Utc::now(),
            error_code: None,
        }
    }

    pub fn action(
        id: &str,
        title: &str,
        status: ActionStatus,
        link: Option<&str>,
    ) -> ProposalAction {
        ProposalAction {
            action_id: id.into(),
            kind: ProposalActionType::Other,
            title: title.into(),
            preview: String::new(),
            editable_text: None,
            to: Vec::new(),
            cc: Vec::new(),
            subject: None,
            target: None,
            status,
            link: link.map(Into::into),
            error: None,
            error_code: None,
            exec: None,
            wire: None,
            reply_guard: None,
        }
    }

    #[test]
    fn request_then_result_moves_through_phases() {
        let now = chrono::Utc::now();
        let mut f = Feed::default();
        f.on_request("r1", AgentKind::Fix, AgentDelivery::Queued, now);
        assert_eq!(f.entries()[0].phase(), Phase::Queued);
        f.on_request("r1", AgentKind::Fix, AgentDelivery::Delivered, now);
        assert_eq!(f.entries()[0].phase(), Phase::Sent);
        let mut r = result("r1", ResultStatus::Done);
        r.proposal = Some(Proposal {
            summary: "s".into(),
            actions: vec![action("a", "Forward", ActionStatus::Running, None)],
            proposed_at: None,
        });
        f.on_result(r.clone(), now);
        assert_eq!(
            f.entries()[0].phase(),
            Phase::Running,
            "an action still runs"
        );
        assert!(f.live());
        r.proposal.as_mut().unwrap().actions[0].status = ActionStatus::Done;
        f.on_result(r, now);
        assert_eq!(f.entries()[0].phase(), Phase::Done);
        assert!(!f.live());
        assert_eq!(f.entries().len(), 1, "upsert by request_id");
    }

    #[test]
    fn failures_retries_and_missing_agent() {
        let now = chrono::Utc::now();
        let mut f = Feed::default();
        f.on_request("a", AgentKind::Ask, AgentDelivery::NotConfigured, now);
        f.on_request(
            "b",
            AgentKind::Ask,
            AgentDelivery::Retrying {
                attempts: 3,
                next_attempt: now,
                error: "timeout".into(),
            },
            now,
        );
        f.on_result(result("c", ResultStatus::Error), now);
        let ph: Vec<Phase> = f.entries().iter().map(Entry::phase).collect();
        assert_eq!(ph, [Phase::Failed, Phase::Retrying(3), Phase::NoAgent]);
    }

    #[test]
    fn a_live_fix_blocks_a_second_one_for_the_same_item() {
        let now = chrono::Utc::now();
        let item = AgentItem {
            kind: AgentItemType::Mail,
            id: "m1".into(),
        };
        let other = AgentItem {
            kind: AgentItemType::Pr,
            id: "m1".into(),
        };
        let mut f = Feed::default();
        f.on_queued(
            "r1",
            AgentKind::Fix,
            Some(item.clone()),
            AgentDelivery::Queued,
            now,
        );
        assert!(f.fixing(&item));
        assert!(!f.fixing(&other), "same id, other source");
        f.on_result(result("r1", ResultStatus::Failed), now);
        assert!(!f.fixing(&item), "a failed fix can be retried");
        assert_eq!(
            f.entries()[0].item.as_ref(),
            Some(&item),
            "item kept from the request"
        );
    }

    #[test]
    fn elapsed_is_short() {
        let now = super::super::demo::now();
        let t = |s: i64| now.with_timezone(&chrono::Utc) - Duration::seconds(s);
        assert_eq!(elapsed(t(2), now), "now");
        assert_eq!(elapsed(t(42), now), "42s");
        assert_eq!(elapsed(t(720), now), "12m");
        assert_eq!(elapsed(t(3 * 3600 + 5), now), "3h");
    }

    #[test]
    fn feed_is_capped() {
        let now = chrono::Utc::now();
        let mut f = Feed::default();
        for i in 0..(KEEP + 10) {
            f.on_request(
                &format!("r{i}"),
                AgentKind::MarkRead,
                AgentDelivery::Queued,
                now,
            );
        }
        assert_eq!(f.entries().len(), KEEP);
        assert_eq!(f.entries()[0].request_id, format!("r{}", KEEP + 9));
    }
}
