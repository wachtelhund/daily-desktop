//! The global activity tray: everything Daily has asked the user's agent to
//! do, so nothing set in motion is lost when a panel closes.
//!
//! - [`pill`]: always in the top bar, in a fixed slot (v0.10.4: the most
//!   urgent state, "1 needs you" / "2 running" / "1 failed", animated running
//!   glyph, badge = unseen finished + needs you).
//! - [`panel`]: the tray, grouped Needs you / Running / Queued / Failed /
//!   Earlier today (done, 24 h): human title, kind icon, live elapsed time,
//!   summary and result link. A row reopens its Fix/Act card or answer.
//!
//! Entries are recorded when a request is queued ([`Tray::record`]) and
//! moved along by the bus (`AgentRequest` delivery, `AgentResult`).
//! Closing any panel never cancels a request.
//!
//! v0.5.3 rows: every row opens something (`App::open_row`); a "needs you"
//! answered by a later request on the same matter reads "Answered later"
//! and stops counting; finished or stale rows can be dismissed (hover
//! "Dismiss", right-click menu, Delete key) and "Clear finished" hides the
//! finished ones. Dismissing is local bookkeeping, not a request.
//!
//! v0.9.0: in the Quest look the panel and pill are dressed by [`quest`]
//! (stone frame, gold title plate, vignetted parchment); content is the same.

use super::widgets::{mono, muted};
use super::{App, Message};
use crate::motion;
use crate::theme::{self, color, overlay, size, space};
use crate::ui::widgets::text;
use chrono::{DateTime, Local, Utc};
use daily_core::{AgentDelivery, AgentKind, AgentResult};
use iced::widget::{Column, button, column, container, mouse_area, row, scrollable};
use iced::{Alignment, Color, Element, Length};
use std::time::{Duration, Instant};

#[path = "tray_quest.rs"]
pub mod quest;

/// Finished requests stay in the tray this long.
pub const KEEP: Duration = Duration::from_secs(24 * 3600);

/// A delivered request with no news from the agent for this long reads "No answer": it stops
/// counting as running (pill, spinner, redraws) and can be dismissed. A later answer still
/// moves it on as usual.
pub const NO_ANSWER: Duration = Duration::from_secs(3600);

/// The tray state for a persisted activity state.
fn from_activity(s: daily_core::matters::ActivityState) -> State {
    use daily_core::matters::ActivityState as A;
    match s {
        A::Queued => State::Queued,
        A::Sent => State::Sent,
        A::Running => State::Running,
        A::NeedsYou => State::NeedsYou,
        A::Done => State::Done,
        A::Failed => State::Failed,
    }
}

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
            State::NeedsYou => color::ACCENT.get(),
            State::Running | State::Sent => color::OK.get(),
            State::Queued => color::ACCENT.get(),
            State::Failed => color::URGENT.get(),
            State::Done => color::TEXT_MUTED.get(),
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
    /// The agent's latest result text (`AgentResult::result_text`), or the
    /// delivery error.
    pub summary: Option<String>,
    /// The proposal's own summary (`AgentResult::proposal_text`, v0.10.10):
    /// kept apart so live and reloaded rows show the same text.
    pub proposal: Option<String>,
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
    /// The matter it concerns (for approve/dismiss: the proposal's).
    pub matter_id: Option<String>,
    /// The item it concerns (Fix / Act on mail, an event, a PR...).
    pub item: Option<daily_core::AgentItem>,
    /// It carries a proposal (actions to approve or dismiss).
    pub has_proposal: bool,
    /// "Needs you", but answered later (the same request finished, or a
    /// later request on the same matter): shown as "Answered later" with the
    /// finished rows, not counted. dd-link derives it on every read.
    pub answered_later: bool,
    /// What the row opens (dd-link's activity list; `None` for rows this
    /// session recorded before the list knew them).
    pub target: Option<daily_core::matters::RowTarget>,
    /// When the row entered its current state (rows first seen in the
    /// persisted list: their creation time).
    pub changed: Instant,
}

impl Entry {
    /// The row's text: about the request's proposal when it has one
    /// (`daily_core::review_text`), else the result; a failed run shows its
    /// error. Same live and reloaded.
    pub fn text(&self) -> Option<&str> {
        if self.shown() == State::Failed {
            return self.summary.as_deref();
        }
        daily_core::review_text(self.summary.as_deref(), self.proposal.as_deref())
    }

    /// The state the tray shows and counts.
    pub fn shown(&self) -> State {
        if self.answered_later && self.state == State::NeedsYou {
            State::Done
        } else {
            self.state
        }
    }

    fn label(&self, now: Instant) -> &'static str {
        if self.answered_later {
            "Answered later"
        } else if self.no_answer(now) {
            "No answer"
        } else {
            self.state.label()
        }
    }

    /// Delivered, and nothing heard from the agent for [`NO_ANSWER`].
    pub fn no_answer(&self, now: Instant) -> bool {
        matches!(self.state, State::Sent | State::Running)
            && now.saturating_duration_since(self.changed) >= NO_ANSWER
    }

    /// Counted and animated as running.
    pub fn in_flight(&self, now: Instant) -> bool {
        self.state.live() && !self.no_answer(now)
    }

    /// Finished, stale or unanswered: it can be dismissed.
    pub fn dismissable(&self, now: Instant) -> bool {
        !self.state.live() || self.warning.is_some() || self.no_answer(now)
    }

    /// Move to `s`, noting when (a repeat of the same state is no change).
    fn set(&mut self, s: State, now: Instant) {
        if s != self.state {
            self.state = s;
            self.changed = now;
        }
    }
}

#[derive(Debug, Default)]
pub struct Tray {
    pub list: Vec<Entry>,
    /// The expanded row (its full summary).
    pub expanded: Option<usize>,
    /// Rows the user dismissed (request ids): never shown again.
    pub dismissed: std::collections::HashSet<String>,
    /// How each request's summary text reads (absent: markdown).
    pub formats: std::collections::HashMap<String, daily_core::format::MessageFormat>,
    /// Keyboard focus (Up/Down, Enter opens, Delete dismisses).
    pub focus: Option<usize>,
    /// The row under the pointer (reveals its "Dismiss").
    pub hover: Option<usize>,
    /// The row whose right-click menu is open.
    pub menu: Option<usize>,
    /// Snoozed matters (v0.10.0): their "needs you" rows do not count.
    pub snoozed: std::collections::HashSet<String>,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Open,
    Row(usize),
    /// Pointer entered (Some) / left (None) a row.
    Hover(Option<usize>),
    /// Right-click on a row: its menu.
    Menu(usize),
    /// Hide a row (local; dismisses its still-proposed actions too).
    Dismiss(usize),
    /// Hide every finished row (local).
    ClearFinished,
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
        // v0.10.10: a Nudge reads as one ("Nudge: <matter>").
        (AgentKind::Act, Some(s), Some(p)) if p.starts_with(super::waiting::PROMPT_PREFIX) => {
            format!("Nudge: {s}")
        }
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
        if self.list.iter().any(|e| e.request_id == request_id)
            || self.dismissed.contains(&request_id)
        {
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
            proposal: None,
            link: None,
            opens,
            unseen: false,
            expired: false,
            retried_as: None,
            warning: None,
            matter_id: None,
            item: None,
            has_proposal: false,
            answered_later: false,
            target: None,
            changed: Instant::now(),
        });
    }

    /// The matter request `id` works on, known when Nod enqueues it (an
    /// agent result can still fill it in later).
    pub fn set_matter(&mut self, id: &str, matter: Option<String>) {
        if let (Some(e), Some(m)) = (self.find(id), matter) {
            e.matter_id = Some(m);
        }
    }

    fn find(&mut self, id: &str) -> Option<&mut Entry> {
        self.list.iter_mut().find(|e| e.request_id == id)
    }

    /// Merge the persisted activity list (dd-link's outbox + results): it
    /// survives restarts and knows titles and seen marks. Rows this session
    /// already has keep what they reopen.
    pub fn load(&mut self, entries: Vec<daily_core::matters::ActivityEntry>, now: Instant) {
        let ago = |t: DateTime<Utc>| {
            (Utc::now() - t)
                .to_std()
                .map_or(now, |d| now.checked_sub(d).unwrap_or(now))
        };
        for e in entries {
            if self.dismissed.contains(&e.request_id) {
                continue;
            }
            let state = from_activity(e.state);
            let summary = e
                .summary
                .or_else(|| e.delivery_error.as_ref().map(|x| format!("Retrying: {x}")));
            let unseen = !e.seen && (state.finished() || state == State::NeedsYou);
            match self.list.iter_mut().find(|x| x.request_id == e.request_id) {
                Some(x) => {
                    x.set(state, now);
                    if summary.is_some() {
                        x.summary = summary;
                    }
                    if e.proposal_summary.is_some() {
                        x.proposal = e.proposal_summary;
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
                    x.has_proposal |= e.has_proposal;
                    x.answered_later = e.answered_later;
                    x.target = row_target(e.target);
                    if e.matter_id.is_some() {
                        x.matter_id = e.matter_id;
                    }
                    if e.item.is_some() {
                        x.item = e.item;
                    }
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
                    proposal: e.proposal_summary,
                    link: e.link,
                    opens: Opens::Inline,
                    unseen,
                    expired: e.expired,
                    retried_as: e.retried_as,
                    warning: e.warning,
                    matter_id: e.matter_id,
                    item: e.item,
                    has_proposal: e.has_proposal,
                    answered_later: e.answered_later,
                    target: row_target(e.target),
                    changed: ago(e.created_at),
                }),
            }
        }
    }

    /// Rows in the order the panel shows them (by group, newest first).
    pub fn order(&self) -> Vec<usize> {
        let mut v = Vec::new();
        for (_, states, _) in groups() {
            let mut idx: Vec<usize> = (0..self.list.len())
                .filter(|&i| states.contains(&self.list[i].shown()))
                .collect();
            idx.sort_by_key(|&i| std::cmp::Reverse(self.list[i].since));
            v.extend(idx);
        }
        v
    }

    /// Hide row `i` for good (this session; persisted by the store).
    pub fn dismiss(&mut self, i: usize) -> Option<Entry> {
        if i >= self.list.len() {
            return None;
        }
        let e = self.list.remove(i);
        self.dismissed.insert(e.request_id.clone());
        self.expanded = None;
        self.menu = None;
        self.hover = None;
        // Keep the keyboard on the next row.
        self.focus = self
            .focus
            .filter(|_| !self.list.is_empty())
            .map(|f| f.min(self.list.len() - 1));
        Some(e)
    }

    /// Hide every finished row (done, failed, answered later). Returns their ids.
    pub fn clear_finished(&mut self) -> Vec<String> {
        let gone: Vec<String> = self
            .list
            .iter()
            .filter(|e| e.shown().finished())
            .map(|e| e.request_id.clone())
            .collect();
        self.list.retain(|e| !e.shown().finished());
        self.dismissed.extend(gone.iter().cloned());
        self.expanded = None;
        self.menu = None;
        self.hover = None;
        self.focus = None;
        gone
    }

    /// Any row "Clear finished" would hide.
    pub fn any_finished(&self) -> bool {
        self.list.iter().any(|e| e.shown().finished())
    }

    /// Move the keyboard focus one row up or down (panel order).
    pub fn step_focus(&mut self, down: bool) {
        let order = self.order();
        if order.is_empty() {
            self.focus = None;
            return;
        }
        let pos = self.focus.and_then(|f| order.iter().position(|&i| i == f));
        let next = match (pos, down) {
            (None, _) => 0,
            (Some(p), true) => (p + 1).min(order.len() - 1),
            (Some(p), false) => p.saturating_sub(1),
        };
        self.focus = Some(order[next]);
    }

    /// Delivery progress from the outbox.
    pub fn on_delivery(&mut self, id: &str, d: &AgentDelivery) {
        let Some(e) = self.find(id) else { return };
        if e.state.finished() || e.state == State::NeedsYou {
            return;
        }
        let s = match d {
            // A delivered sync runs until the agent reports (as the persisted list says).
            AgentDelivery::Delivered if e.kind == AgentKind::Sync => State::Running,
            AgentDelivery::Delivered => State::Sent,
            AgentDelivery::Queued | AgentDelivery::NotConfigured => State::Queued,
            AgentDelivery::Retrying { error, .. } => {
                e.summary = Some(format!("Retrying: {error}"));
                State::Queued
            }
            AgentDelivery::Answered => e.state,
        };
        e.set(s, Instant::now());
    }

    /// The agent's result (or a later push of it).
    pub fn on_result(&mut self, r: &AgentResult) {
        self.formats.insert(r.request_id.clone(), r.format);
        let Some(e) = self.find(&r.request_id) else {
            return;
        };
        if e.matter_id.is_none() {
            e.matter_id = r.matter_id.clone();
        }
        e.has_proposal |= r.proposal.is_some();
        // The persisted list's rule, so a reload never moves the row to another group.
        let state = from_activity(crate::agent::result_state(r));
        // The persisted list's rule too (`activity_in`), so a restart shows the same text.
        if let Some(s) = r.result_text() {
            e.summary = Some(s);
        }
        if let Some(p) = r.proposal_text() {
            e.proposal = Some(p);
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
            e.set(state, Instant::now());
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
        self.list
            .iter()
            .filter(|e| e.shown() == s && !(s == State::NeedsYou && self.asleep(e)))
            .count()
    }

    /// Badge: unseen finished + everything that needs you (but not about a
    /// snoozed matter).
    pub fn badge(&self) -> usize {
        self.list
            .iter()
            .filter(|e| {
                (e.shown() == State::NeedsYou && !self.asleep(e))
                    || (e.unseen && e.shown().finished())
            })
            .count()
    }

    /// The row is about a matter the user snoozed.
    fn asleep(&self, e: &Entry) -> bool {
        e.matter_id
            .as_ref()
            .is_some_and(|m| self.snoozed.contains(m))
    }

    pub fn animating(&self, now: Instant) -> bool {
        self.list.iter().any(|e| e.in_flight(now))
    }

    /// The tray was looked at: finished entries are seen.
    pub fn seen(&mut self) {
        for e in &mut self.list {
            if e.shown().finished() {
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
    // Answered by a later request: just when it was asked.
    if e.answered_later {
        return e
            .created_at
            .with_timezone(&Local)
            .format("%H:%M")
            .to_string();
    }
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

/// What the top-bar pill shows (v0.10.4): one state, most urgent first, and
/// the badge. The full picture is in the tray.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PillState {
    /// Nothing was ever asked: an empty slot (the bar never shifts).
    Idle,
    /// Asked before, nothing live now.
    Quiet,
    NeedsYou(usize),
    Running(usize),
    Failed(usize),
}

/// The pill's state and badge count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PillModel {
    pub state: PillState,
    pub badge: usize,
}

impl PillModel {
    pub fn of(app: &App) -> Self {
        let a = &app.tray;
        if a.list.is_empty() {
            return Self {
                state: PillState::Idle,
                badge: 0,
            };
        }
        let running = a.list.iter().filter(|e| e.in_flight(app.clock.now)).count();
        let needs = a.count(State::NeedsYou);
        let failed = a
            .list
            .iter()
            .filter(|e| e.state == State::Failed && e.unseen)
            .count();
        let state = if needs > 0 {
            PillState::NeedsYou(needs)
        } else if running > 0 {
            PillState::Running(running)
        } else if failed > 0 {
            PillState::Failed(failed)
        } else {
            PillState::Quiet
        };
        Self {
            state,
            badge: a.badge(),
        }
    }

    /// The pill's label (counts over 99 read "99+").
    pub fn label(&self) -> String {
        match self.state {
            PillState::Idle => String::new(),
            PillState::Quiet => "Activity".to_owned(),
            PillState::NeedsYou(n) => format!("{} needs you", count(n)),
            PillState::Running(n) => format!("{} running", count(n)),
            PillState::Failed(n) => format!("{} failed", count(n)),
        }
    }

    fn hot(&self) -> bool {
        matches!(self.state, PillState::NeedsYou(_) | PillState::Running(_))
    }
}

/// A count as shown in the pill: at most "99+".
pub fn count(n: usize) -> String {
    if n > 99 {
        "99+".to_owned()
    } else {
        n.to_string()
    }
}

/// The pill's fixed slot (v0.10.4): wide enough for the longest label
/// ("99+ needs you", [`LABEL_CHARS`] glyphs) and a 3-glyph badge at a
/// conservative glyph width, so the controls beside it never move when the
/// state or a count changes, in either look.
pub const LABEL_CHARS: f32 = 13.0;
pub const BADGE_CHARS: f32 = 3.0;

/// The badge cell's width (right-anchored in the slot).
pub fn badge_w() -> f32 {
    BADGE_CHARS * size::SMALL.get() * super::textfit::MONO_EM + 2.0 * (space::XS + space::XXS)
}

/// The label's budget inside the slot.
pub fn label_w() -> f32 {
    LABEL_CHARS * size::SMALL.get() * super::textfit::MONO_EM
}

/// The whole slot's width.
pub fn slot_w() -> f32 {
    2.0 * space::MD + label_w() + space::SM + badge_w()
}

/// A pill text colour (Quest: crisp ink on the parchment plate; Classic
/// unchanged).
fn pill_ink(c: theme::Tok) -> Color {
    if theme::quest() {
        quest::pill_ink(c)
    } else {
        c.get()
    }
}

/// The always-visible pill, in a fixed slot (empty when nothing was ever
/// asked).
pub fn pill(app: &App) -> Element<'_, Message> {
    pill_view(PillModel::of(app), spinner(app))
}

/// The pill for `m` (`glyph`: the running glyph).
pub fn pill_view<'a>(m: PillModel, glyph: &'static str) -> Element<'a, Message> {
    if m.state == PillState::Idle {
        return iced::widget::Space::new()
            .width(Length::Fixed(slot_w()))
            .into();
    }
    let label = m.label();
    let label: Element<'a, Message> = match m.state {
        PillState::Running(_) => row![
            mono(glyph)
                .size(size::SMALL)
                .color(pill_ink(color::TEXT_MUTED)),
            mono(label).size(size::SMALL).color(pill_ink(color::TEXT)),
        ]
        .spacing(space::XS)
        .align_y(Alignment::Center)
        .into(),
        PillState::NeedsYou(_) => mono(label)
            .size(size::SMALL)
            .color(pill_ink(color::ACCENT))
            .into(),
        PillState::Failed(_) => mono(label)
            .size(size::SMALL)
            .color(pill_ink(color::URGENT))
            .into(),
        _ => text(label)
            .size(size::SMALL)
            .color(pill_ink(color::TEXT_MUTED))
            .into(),
    };
    // The badge sits right-anchored in its own cell (empty without one).
    let badge: Element<'a, Message> = if m.badge > 0 {
        let digits = mono(count(m.badge)).size(size::SMALL);
        let digits = if theme::quest() {
            digits.color(quest::BADGE_INK)
        } else {
            digits.color(color::TEXT_ON_ACCENT)
        };
        container(
            container(digits)
                .padding([0.0, space::XS + space::XXS])
                .style(if theme::quest() {
                    quest::badge
                } else {
                    theme::activity_badge
                }),
        )
        .align_right(Length::Fixed(badge_w()))
        .into()
    } else {
        iced::widget::Space::new()
            .width(Length::Fixed(badge_w()))
            .into()
    };
    let r = row![container(label).width(Length::Fill).clip(true), badge]
        .spacing(space::SM)
        .align_y(Alignment::Center);
    let hot = m.hot();
    let pill = button(r)
        .padding([space::XS, space::MD])
        .width(Length::Fixed(slot_w()));
    let pill = if theme::quest() {
        pill.style(quest::pill(hot))
    } else {
        pill.style(theme::activity_pill(if hot {
            color::ACCENT.get()
        } else {
            color::TEXT_FAINT.get()
        }))
    };
    pill.on_press(Message::Tray(Msg::Open)).into()
}

/// A known row target (lists saved before v0.5.3 have an empty one).
fn row_target(t: daily_core::matters::RowTarget) -> Option<daily_core::matters::RowTarget> {
    match &t {
        daily_core::matters::RowTarget::Request { request_id } if request_id.is_empty() => None,
        _ => Some(t),
    }
}

/// The panel's groups: label, the shown states in it, label colour.
fn groups() -> [(&'static str, &'static [State], Color); 5] {
    [
        ("NEEDS YOU", &[State::NeedsYou], color::ACCENT.get()),
        ("RUNNING", &[State::Running, State::Sent], color::OK.get()),
        ("QUEUED", &[State::Queued], color::TEXT_MUTED.get()),
        ("FAILED", &[State::Failed], color::URGENT.get()),
        ("EARLIER TODAY", &[State::Done], color::TEXT_MUTED.get()),
    ]
}

/// A quiet text button (Dismiss, Clear finished, menu entries).
fn quiet<'a>(label: &'a str, msg: Message) -> Element<'a, Message> {
    button(text(label).size(size::SMALL).color(color::TEXT_MUTED))
        .padding(0)
        .style(theme::button_link)
        .on_press(msg)
        .into()
}

fn section<'a>(label: &'a str, n: usize, c: Color) -> Element<'a, Message> {
    if theme::quest() {
        return quest::section(label, n, c);
    }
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
    let mark: Element<'a, Message> = if e.in_flight(now) {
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
                text(e.label(now))
                    .size(size::SMALL)
                    .font(theme::SANS_SEMIBOLD)
                    .color(if e.answered_later || e.no_answer(now) {
                        color::TEXT_MUTED.get()
                    } else if theme::quest() {
                        quest::ink(e.state.color())
                    } else {
                        e.state.color()
                    }),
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
    // "Dismiss" shows on the row under the pointer or the keyboard.
    let reveal = app.tray.hover == Some(i) || app.tray.focus == Some(i);
    if reveal && e.dismissable(now) && app.tray.menu != Some(i) {
        head = head.push(quiet("Dismiss", Message::Tray(Msg::Dismiss(i))));
    }
    if e.unseen && e.shown() != State::Done {
        head = head.push(
            container(iced::widget::Space::new())
                .width(Length::Fixed(theme::layout::DOT))
                .height(Length::Fixed(theme::layout::DOT))
                .style(theme::status_dot(e.state.color(), true)),
        );
    }
    let mut col = column![head].spacing(space::SM);
    // Right-click menu.
    if app.tray.menu == Some(i) {
        let mut m = column![quiet("Open", Message::Tray(Msg::Row(i)))].spacing(space::SM);
        if e.dismissable(now) {
            m = m.push(quiet("Dismiss", Message::Tray(Msg::Dismiss(i))));
        }
        col = col.push(
            container(
                container(m)
                    .padding([space::SM, space::MD])
                    .style(if theme::quest() {
                        quest::menu
                    } else {
                        theme::tooltip
                    }),
            )
            .padding(iced::Padding::ZERO.left(theme::layout::LEAD + space::MD)),
        );
    }
    let expanded = app.tray.expanded == Some(i);
    if let Some(s) = e.text() {
        // The agent's text is markdown unless the result says otherwise:
        // formatted when expanded, a one-line excerpt otherwise.
        let fmt = app
            .tray
            .formats
            .get(&e.request_id)
            .copied()
            .unwrap_or_default();
        let blocks = super::rich::parse(s, fmt);
        let body: Element<'_, Message> = if expanded {
            super::rich::view(&blocks, size::SMALL.get(), color::TEXT_MUTED.get())
        } else {
            text(super::rich::plain(&super::rich::excerpt(&blocks, 140)))
                .size(size::SMALL)
                .color(color::TEXT_MUTED)
                .wrapping(text::Wrapping::WordOrGlyph)
                .into()
        };
        col = col.push(
            container(body).padding(iced::Padding::ZERO.left(theme::layout::LEAD + space::MD)),
        );
    }
    if let Some(w) = &e.warning {
        col = col.push(
            container(
                text(format!("⚠ Quest! could not use a result: {w}"))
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
    let row_btn = button(col).width(Length::Fill).padding(space::MD);
    let row_btn = if theme::quest() {
        row_btn.style(quest::row_item(expanded))
    } else {
        row_btn.style(theme::row_item(expanded))
    }
    .on_press(Message::Tray(Msg::Row(i)));
    let row_el: Element<'a, Message> = mouse_area(row_btn)
        .on_enter(Message::Tray(Msg::Hover(Some(i))))
        .on_exit(Message::Tray(Msg::Hover(None)))
        .on_right_press(Message::Tray(Msg::Menu(i)))
        .into();
    // Keyboard focus: a visible ring.
    let row_el: Element<'a, Message> = if app.tray.focus == Some(i) {
        container(row_el)
            .style(if theme::quest() {
                quest::focus_ring
            } else {
                theme::focus_ring
            })
            .into()
    } else {
        row_el
    };
    // A request that just arrived slides in.
    let p =
        motion::Tween::new(e.since, motion::dur::ENTER, motion::ease::out_cubic).at(app.clock.now);
    // The veil matches what the row slides over (Quest: the parchment page).
    let under = if theme::quest() {
        theme::quest::PARCHMENT
    } else {
        color::SURFACE.get()
    };
    super::anim::slide_from(row_el, p, under, -motion::dist::STREAM)
}

/// The tray panel (docked right like the AI panel).
pub fn panel(app: &App) -> Element<'_, Message> {
    let a = &app.tray;
    let quest = theme::quest();
    // Quest: the title sits on the frame's gold plate instead.
    let mut intro = Column::new().spacing(space::XXS);
    if !quest {
        intro = intro.push(text("Activity").size(size::BODY).font(theme::SANS_BOLD));
    }
    let head = row![
        intro.push(muted("Everything you asked your agent to do.")),
        iced::widget::space::horizontal(),
    ]
    .spacing(space::MD)
    .align_y(Alignment::Center);
    let mut head = head;
    if a.any_finished() {
        head = head.push(quiet("Clear finished", Message::Tray(Msg::ClearFinished)));
    }
    let head = head.push(super::widgets::keys("esc"));
    let mut c = Column::new().spacing(space::LG).push(head);
    if a.list.is_empty() {
        c = c.push(muted(
            "Nothing yet. Fix, Act, Do it for me and questions to your agent show up here, \
             and stay here when you close a panel.",
        ));
    }
    for (label, states, col) in groups() {
        let mut idx: Vec<usize> = (0..a.list.len())
            .filter(|&i| states.contains(&a.list[i].shown()))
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
    let list = scrollable(c.padding(space::XL))
        .height(Length::Fill)
        .width(Length::Fill)
        .style(theme::scrollbar);
    if quest {
        return container(quest::frame("Activity", list.into(), overlay::SIDE_SHEET_W))
            .padding(overlay::EDGE_W)
            .into();
    }
    container(
        container(list)
            .width(Length::Fixed(overlay::SIDE_SHEET_W))
            .height(Length::Fill)
            .style(theme::glass(theme::radius::LG)),
    )
    .padding(overlay::EDGE_W)
    .style(theme::gradient_edge(theme::radius::LG, true))
    .into()
}

#[cfg(test)]
pub(crate) mod tests {

    /// v0.10.4: the pill's slot is the same width in every state and for
    /// every count 0-99 (badge too), in both looks, so the control after it
    /// never moves; and every label fits its budget.
    #[test]
    fn pill_slot_is_stable_across_states_and_counts() {
        use iced::widget::{row, text};
        for kind in [theme::Kind::Classic, theme::Kind::Quest] {
            theme::set_kind(kind);
            let want = slot_w();
            let mut ends = std::collections::HashSet::new();
            for n in 0..=99usize {
                let states = [
                    PillState::Idle,
                    PillState::Quiet,
                    PillState::NeedsYou(n.max(1)),
                    PillState::Running(n.max(1)),
                    PillState::Failed(n.max(1)),
                ];
                for state in states {
                    let m = PillModel { state, badge: n };
                    let el = row![pill_view(m, "◐"), text("END")];
                    let mut sim = iced_test::Simulator::with_size(
                        crate::ui::snap::settings(),
                        crate::ui::snap::SIZE,
                        el,
                    );
                    let end = sim.find("END").expect("marker").bounds().x;
                    ends.insert(end.to_bits());
                    assert!((end - want).abs() < 0.01, "{kind:?} {m:?}: {end} vs {want}");
                    let label = m.label();
                    if !label.is_empty() {
                        let w = sim.find(label.as_str()).expect("label").bounds().width;
                        let budget = label_w()
                            - if matches!(state, PillState::Running(_)) {
                                size::SMALL.get() * super::super::textfit::MONO_EM + space::XS
                            } else {
                                0.0
                            };
                        assert!(w <= budget, "{kind:?} {label:?}: {w} > {budget}");
                    }
                }
            }
            assert_eq!(ends.len(), 1, "{kind:?}: the next control never moves");
        }
        theme::set_kind(theme::Kind::Classic);
        assert_eq!(count(7), "7");
        assert_eq!(count(120), "99+");
    }

    use super::*;
    use daily_core::ResultStatus;

    fn result(id: &str, status: ResultStatus) -> AgentResult {
        AgentResult {
            format: Default::default(),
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
        assert!(a.animating(Instant::now()));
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

    fn with_actions(status: ResultStatus, actions: &[daily_core::ActionStatus]) -> AgentResult {
        let mut r = result("r1", status);
        r.proposal = Some(daily_core::Proposal {
            summary: "Follow up".into(),
            actions: actions
                .iter()
                .enumerate()
                .map(|(i, s)| daily_core::ProposalAction {
                    action_id: format!("a{i}"),
                    kind: "mail.reply".into(),
                    label: "Reply".into(),
                    status: *s,
                    ..Default::default()
                })
                .collect(),
            proposed_at: None,
        });
        r
    }

    /// Bug: the live tray derived a row's state from a result differently
    /// than the persisted activity list, so rows jumped between groups (and
    /// the pill count changed) whenever the list was reloaded.
    #[test]
    fn live_results_land_where_a_reload_puts_them() {
        use daily_core::ActionStatus as A;
        let cases = [
            (result("r1", ResultStatus::Pending), State::Running),
            (
                with_actions(ResultStatus::Running, &[A::Proposed]),
                State::NeedsYou,
            ),
            (
                with_actions(ResultStatus::Running, &[A::Sent, A::Done]),
                State::Done,
            ),
            (
                with_actions(ResultStatus::Done, &[A::Running]),
                State::Running,
            ),
            (result("r1", ResultStatus::Error), State::Failed),
        ];
        for (r, want) in cases {
            let mut a = Tray::default();
            a.record("r1".into(), AgentKind::Fix, "Fix".into(), Opens::Inline);
            a.on_delivery("r1", &AgentDelivery::Delivered);
            a.on_result(&r);
            assert_eq!(a.list[0].state, want, "{:?}", r.status);
            // The persisted list says the same: a reload changes nothing.
            let persisted = crate::agent::result_state(&r);
            assert_eq!(from_activity(persisted), want);
            a.load(
                vec![activity("r1", AgentKind::Fix, persisted, None, 1)],
                Instant::now(),
            );
            assert_eq!(a.list[0].state, want);
        }
        // A delivered sync runs until the agent reports, live and persisted.
        let mut a = Tray::default();
        a.record("s1".into(), AgentKind::Sync, "Sync".into(), Opens::Inline);
        a.on_delivery("s1", &AgentDelivery::Delivered);
        assert_eq!(a.list[0].state, State::Running);
    }

    /// Bug: a delivered request the agent never answered stayed "Sent" (or
    /// "Running") for days: counted in the pill, kept the app redrawing every
    /// frame, and could not be dismissed.
    #[test]
    fn unanswered_requests_read_no_answer_and_can_be_dismissed() {
        let t0 = Instant::now();
        let mut a = Tray::default();
        a.record("r1".into(), AgentKind::Ask, "Asked".into(), Opens::Inline);
        a.on_delivery("r1", &AgentDelivery::Delivered);
        let e = &a.list[0];
        let soon = t0 + NO_ANSWER - Duration::from_secs(60);
        assert!(e.in_flight(soon) && !e.dismissable(soon) && a.animating(soon));
        assert_eq!(e.label(soon), "Sent");
        let late = t0 + NO_ANSWER + Duration::from_secs(1);
        assert!(e.no_answer(late) && !e.in_flight(late) && e.dismissable(late));
        assert!(!a.animating(late));
        assert_eq!(e.label(late), "No answer");
        // An answer after all moves it on as usual.
        a.on_result(&result("r1", ResultStatus::Running));
        assert!(a.list[0].in_flight(t0 + Duration::from_secs(5)));
        assert_eq!(a.list[0].label(Instant::now()), "Running");
        // Hours in the outbox (no agent connected) do not count: the clock
        // starts at delivery.
        let mut b = Tray::default();
        b.record("q1".into(), AgentKind::Ask, "Asked".into(), Opens::Inline);
        b.list[0].changed = t0.checked_sub(3 * NO_ANSWER).unwrap_or(t0);
        b.list[0].since = b.list[0].changed;
        b.on_delivery("q1", &AgentDelivery::Delivered);
        assert!(b.list[0].in_flight(Instant::now()));
        // Queued rows (delivery retrying) are never "No answer".
        let mut c = Tray::default();
        c.record("q2".into(), AgentKind::Ask, "Asked".into(), Opens::Inline);
        assert!(c.list[0].in_flight(t0 + 3 * NO_ANSWER));
    }

    /// An activity row as dd-link's list gives it (fabricated ids).
    pub(crate) fn activity(
        id: &str,
        kind: AgentKind,
        state: daily_core::matters::ActivityState,
        matter: Option<&str>,
        mins_ago: i64,
    ) -> daily_core::matters::ActivityEntry {
        daily_core::matters::ActivityEntry {
            request_id: id.into(),
            title: format!("Request {id}"),
            kind,
            created_at: Utc::now() - chrono::Duration::minutes(mins_ago),
            state,
            finished_at: Some(Utc::now() - chrono::Duration::minutes(mins_ago - 1)),
            delivery_error: None,
            link: None,
            summary: None,
            proposal_summary: None,
            item: None,
            matter_id: matter.map(Into::into),
            has_proposal: state == daily_core::matters::ActivityState::NeedsYou,
            seen: true,
            expired: false,
            retried_as: None,
            retry_of: None,
            warning: None,
            answered_later: false,
            target: match (kind, matter) {
                (AgentKind::Sync, _) => daily_core::matters::RowTarget::SyncHealth,
                (_, Some(m)) => daily_core::matters::RowTarget::MatterChat {
                    matter_id: m.into(),
                    request_id: Some(id.into()),
                },
                _ => daily_core::matters::RowTarget::Request {
                    request_id: id.into(),
                },
            },
        }
    }

    /// v0.5.3 bug: dd-link marks a "needs you" answered by a later request
    /// on the same matter (done + answered_later). It reads "Answered
    /// later", lists with the finished rows and stops counting.
    #[test]
    fn answered_later_rows_read_so_and_stop_counting() {
        use daily_core::matters::ActivityState as A;
        let m = Some("m-example-contract");
        let mut old = activity("act-1", AgentKind::Act, A::Done, m, 71);
        old.answered_later = true;
        old.has_proposal = true;
        let mut t = Tray::default();
        t.load(
            vec![
                old,
                activity("act-2", AgentKind::Act, A::Done, m, 50),
                activity("other", AgentKind::Act, A::NeedsYou, Some("m-other"), 60),
            ],
            Instant::now(),
        );
        let e = t.list.iter().find(|e| e.request_id == "act-1").unwrap();
        assert_eq!(e.shown(), State::Done);
        assert_eq!(e.label(Instant::now()), "Answered later");
        assert_eq!(t.count(State::NeedsYou), 1);
        assert_eq!(t.badge(), 1);
        let order: Vec<&str> = t
            .order()
            .iter()
            .map(|&i| t.list[i].request_id.as_str())
            .collect();
        assert_eq!(order[0], "other");
    }

    #[test]
    fn needs_you_moves_on_with_a_later_result_for_the_same_request() {
        let mut t = Tray::default();
        t.record("r1".into(), AgentKind::Act, "Act".into(), Opens::Inline);
        t.on_result(&result("r1", ResultStatus::NeedsYou));
        assert_eq!(t.badge(), 1);
        t.on_result(&result("r1", ResultStatus::Done));
        assert_eq!(t.list[0].shown(), State::Done);
        assert_eq!(t.count(State::NeedsYou), 0);
    }

    #[test]
    fn dismissed_rows_stay_hidden_and_stop_counting() {
        use daily_core::matters::ActivityState as A;
        let list = || {
            vec![
                activity("n", AgentKind::Act, A::NeedsYou, Some("m-a"), 30),
                activity("f", AgentKind::Approve, A::Failed, None, 20 * 60),
                activity("d", AgentKind::Ask, A::Done, None, 10),
            ]
        };
        let mut t = Tray::default();
        t.load(list(), Instant::now());
        assert_eq!(t.badge(), 1);
        let n = t.list.iter().position(|e| e.request_id == "n").unwrap();
        assert!(t.list[n].dismissable(Instant::now()));
        t.dismiss(n);
        assert_eq!(t.badge(), 0);
        // The next reload (the store still lists it) keeps it hidden.
        t.load(list(), Instant::now());
        assert!(t.list.iter().all(|e| e.request_id != "n"));
        // Clear finished: the old failed approve and the done question go.
        assert!(t.any_finished());
        let gone = t.clear_finished();
        assert_eq!(gone.len(), 2);
        assert!(t.list.is_empty());
        t.load(list(), Instant::now());
        assert!(t.list.is_empty(), "hidden after a reload too");
    }

    #[test]
    fn keyboard_focus_walks_the_panel_order() {
        use daily_core::matters::ActivityState as A;
        let mut t = Tray::default();
        t.load(
            vec![
                activity("done", AgentKind::Ask, A::Done, None, 10),
                activity("needs", AgentKind::Act, A::NeedsYou, Some("m-a"), 5),
            ],
            Instant::now(),
        );
        t.step_focus(true);
        assert_eq!(t.list[t.focus.unwrap()].request_id, "needs");
        t.step_focus(true);
        assert_eq!(t.list[t.focus.unwrap()].request_id, "done");
        t.step_focus(true);
        assert_eq!(
            t.list[t.focus.unwrap()].request_id,
            "done",
            "stays on the last row"
        );
        t.step_focus(false);
        assert_eq!(t.list[t.focus.unwrap()].request_id, "needs");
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
            proposal_summary: None,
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
