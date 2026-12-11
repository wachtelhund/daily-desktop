//! Matters (v0.4.0): what is going on, abstracted by the user's agent from its own research
//! (mail threads, issues, Arc sites, chat). Daily shows these on its home ("Ongoing") instead of
//! mirroring the underlying mails or issues. Pushed with `daily ingest matters`.
//!
//! Also the activity model: every request Daily sent to the agent, with a human title and a
//! state, kept across modal closes and restarts.

use crate::{AgentItem, AgentKind};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Where a matter stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatterState {
    Active,
    Waiting,
    Blocked,
    /// Fades out 24 h after `updated_at` ([`Matter::visible_at`]).
    Done,
}

/// A concrete step for the user. `done` is local state once the user toggled it (kept across
/// pushes by matter id + step id).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NextStep {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub done: bool,
    /// The agent can do this step ("Do it" on the step).
    #[serde(default)]
    pub do_it: bool,
}

/// The "Do it for me" offer on a matter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DoIt {
    pub label: String,
    /// What the agent will do.
    pub preview: String,
}

/// Most one-tap actions a matter may suggest for Act (`suggested_actions`, v0.10.2).
pub const MAX_SUGGESTED_ACTIONS: usize = 4;
/// Longest label of a suggested action, in characters (longer ones are cut with "…").
pub const MAX_SUGGESTED_LABEL: usize = 40;
/// Longest prompt of a suggested action, in characters (longer ones are cut).
pub const MAX_SUGGESTED_PROMPT: usize = 1000;

/// A one-tap action the agent suggests for a matter's Act panel (v0.10.2): the button shows
/// `label`, pressing it sends `prompt` as an Act request on the matter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SuggestedAction {
    pub label: String,
    pub prompt: String,
}

impl SuggestedAction {
    /// Trimmed and capped (label on one line, at most [`MAX_SUGGESTED_LABEL`] chars; prompt at
    /// most [`MAX_SUGGESTED_PROMPT`]). `None` when the label is blank; a blank prompt becomes
    /// the label.
    pub fn clean(label: &str, prompt: &str) -> Option<Self> {
        let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
        if label.is_empty() {
            return None;
        }
        let label = if label.chars().count() > MAX_SUGGESTED_LABEL {
            let mut l: String = label.chars().take(MAX_SUGGESTED_LABEL - 1).collect();
            l = l.trim_end().to_owned();
            l.push('…');
            l
        } else {
            label
        };
        let prompt = prompt.trim();
        let prompt = if prompt.is_empty() {
            label.clone()
        } else {
            prompt.chars().take(MAX_SUGGESTED_PROMPT).collect()
        };
        Some(Self { label, prompt })
    }
}

/// What kind of thing a matter source is (shown as a small chip with an icon).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatterSourceType {
    Mail,
    Thread,
    Pr,
    Issue,
    Arc,
    Event,
    Discord,
    Doc,
    Other,
}

/// A reference behind a matter: a label and maybe a link, never the content itself.
///
/// Two wire forms (`nod ingest matters`): `{source_id, id, label?}` (0.6.0, points at an item of
/// a declared source) and the legacy `{type, ref, label, url?}`, whose source id is derived
/// from `type` ([`crate::sources::legacy_source_id`]). Stored matters from before 0.6.0 have
/// no `source_id` and resolve the same way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatterSource {
    #[serde(rename = "type")]
    pub kind: MatterSourceType,
    /// The item id (new form) or the legacy reference.
    #[serde(rename = "ref")]
    pub reference: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The declared source this ref points into (new form).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
}

impl MatterSource {
    /// The source this ref belongs to: explicit, else mapped from the legacy type. `None` is
    /// a url-only chip.
    pub fn source_id(&self) -> Option<&str> {
        self.source_id
            .as_deref()
            .or_else(|| crate::sources::legacy_source_id(self.kind))
    }
}

/// One matter, as the agent described it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Matter {
    pub id: String,
    pub title: String,
    /// One-line current status.
    pub status: String,
    pub state: MatterState,
    /// 1 = most important (agent-ordered); ties by `updated_at`, newest first.
    pub priority: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    /// Progress in per-mille (0 ..= 1000); the wire carries 0.0 ..= 1.0. See [`Matter::progress`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress_permille: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocking: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_on: Option<String>,
    /// Since when it waits on `waiting_on` (v0.10.10): from the agent's push, else kept by Nod
    /// across pushes for the same party ([`carry_waiting_since`]); `None` when not waiting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting_since: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub next_steps: Vec<NextStep>,
    /// Absent = no "Do it for me" button.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub do_it: Option<DoIt>,
    /// Agent-defined actions on the matter itself (v0.5.3), upserted by action id.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "crate::normalized_actions"
    )]
    pub actions: Vec<crate::ProposalAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<DateTime<Utc>>,
    #[serde(default)]
    pub due_all_day: bool,
    pub updated_at: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<MatterSource>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// How much it matters to this user (v0.8.2); missing or unknown = common.
    #[serde(default, skip_serializing_if = "Rarity::is_common")]
    pub rarity: Rarity,
    /// One-tap actions the agent suggests for Act (v0.10.2, at most
    /// [`MAX_SUGGESTED_ACTIONS`]); empty = Nod's defaults for the matter's kind.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub suggested_actions: Vec<SuggestedAction>,
}

/// A matter's rarity (v0.8.2): the card's glow colour. Unknown values read as `common`.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Rarity {
    Rare,
    Epic,
    Legendary,
    /// Routine / FYI (default; also any value Nod does not know).
    #[default]
    #[serde(other)]
    Common,
}

impl Rarity {
    pub fn is_common(&self) -> bool {
        *self == Self::Common
    }

    /// `"common" | "rare" | "epic" | "legendary"` (case-insensitive); else `None`.
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "common" => Some(Self::Common),
            "rare" => Some(Self::Rare),
            "epic" => Some(Self::Epic),
            "legendary" => Some(Self::Legendary),
            _ => None,
        }
    }

    /// The glow colour (sRGB hex): common neutral, rare blue, epic purple, legendary orange.
    pub fn hex(self) -> &'static str {
        match self {
            Self::Common => "#e8e8e8",
            Self::Rare => "#0070dd",
            Self::Epic => "#a335ee",
            Self::Legendary => "#ff8000",
        }
    }
}

/// Done matters stay this long after their last update.
pub const DONE_VISIBLE_HOURS: i64 = 24;

/// Id prefix of the hand-made matters Nod 0.10.0 kept. Matters are agent-driven only since
/// 0.10.1: stored rows with it are dropped when the store opens, and pushed matters with it
/// are ignored with a warning, so the prefix stays reserved.
pub const RETIRED_ID_PREFIX: &str = "user-";

/// Whether `id` is reserved by [`RETIRED_ID_PREFIX`].
pub fn is_retired_id(id: &str) -> bool {
    id.starts_with(RETIRED_ID_PREFIX)
}

impl Matter {
    /// Progress as a fraction 0.0 ..= 1.0 (for a progress bar).
    pub fn progress(&self) -> Option<f32> {
        self.progress_permille
            .map(|p| f32::from(p.min(1000)) / 1000.0)
    }

    /// Shown at `now`: everything but done matters older than [`DONE_VISIBLE_HOURS`].
    pub fn visible_at(&self, now: DateTime<Utc>) -> bool {
        self.state != MatterState::Done
            || now - self.updated_at < chrono::Duration::hours(DONE_VISIBLE_HOURS)
    }
}

/// The party a matter waits on, compared loosely: whitespace collapsed, case folded, so a
/// reworded push for the same party ("Grid  co" / "grid co") keeps the clock.
fn party_key(s: &str) -> String {
    s.split_whitespace()
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

impl Matter {
    /// The party it waits on, when it is still waiting (not done, `waiting_on` not blank).
    pub fn waiting_party(&self) -> Option<&str> {
        if self.state == MatterState::Done {
            return None;
        }
        self.waiting_on
            .as_deref()
            .map(str::trim)
            .filter(|w| !w.is_empty())
    }
}

/// Set `new.waiting_since` from the stored version of the matter (v0.10.10). A time the agent
/// pushed wins; else the stored clock is kept while the matter waits on the same party
/// ([`party_key`]), and starts at `now` when it starts waiting or waits on someone else. It is
/// cleared when the matter no longer waits (blank `waiting_on`, or done).
pub fn carry_waiting_since(prev: Option<&Matter>, new: &mut Matter, now: DateTime<Utc>) {
    let Some(party) = new.waiting_party().map(party_key) else {
        new.waiting_since = None;
        return;
    };
    if new.waiting_since.is_some() {
        return;
    }
    let kept = prev.and_then(|p| {
        let same = p.waiting_party().map(party_key).as_deref() == Some(party.as_str());
        p.waiting_since.filter(|_| same)
    });
    new.waiting_since = Some(kept.unwrap_or(now));
}

/// Default "stalled" threshold for waiting matters, in days ([`crate::preferences`]).
pub const STALLED_DEFAULT_DAYS: u32 = 3;

/// Whole days between `since` and `now` in local calendar days (0 = today, 1 = yesterday).
pub fn waiting_days<Tz: chrono::TimeZone>(
    since: DateTime<Utc>,
    now: DateTime<Utc>,
    tz: &Tz,
) -> i64 {
    let a = since.with_timezone(tz).date_naive();
    let b = now.with_timezone(tz).date_naive();
    (b - a).num_days().max(0)
}

/// Compact age for a card: "today", "1d", "3d".
pub fn waiting_age_short(days: i64) -> String {
    if days <= 0 {
        "today".into()
    } else {
        format!("{days}d")
    }
}

/// Long age for the matter page: "today", "yesterday", "3 days".
pub fn waiting_age_long(days: i64) -> String {
    match days {
        d if d <= 0 => "today".into(),
        1 => "yesterday".into(),
        d => format!("{d} days"),
    }
}

/// Waiting longer than `threshold_days` (`None` = Off): the matter is stalled. Snoozed
/// matters are filtered by the caller.
pub fn is_stalled(m: &Matter, days: Option<i64>, threshold_days: Option<u32>) -> bool {
    match (m.waiting_party(), days, threshold_days) {
        (Some(_), Some(d), Some(t)) => d >= i64::from(t),
        _ => false,
    }
}

/// Agent order: priority ascending, then most recently updated, then id.
pub fn sort_matters(v: &mut [Matter]) {
    v.sort_by(|a, b| {
        a.priority
            .cmp(&b.priority)
            .then(b.updated_at.cmp(&a.updated_at))
            .then(a.id.cmp(&b.id))
    });
}

/// Who wrote a turn of a matter's Act chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnRole {
    /// The user.
    User,
    /// The user's agent.
    Agent,
}

/// One turn of a matter's Act chat (stored in `~/.nod/threads/`, sent as `thread` on matter
/// `act` requests). A user turn and the agent's answer share `request_id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Turn {
    pub role: TurnRole,
    pub text: String,
    /// RFC 3339 UTC.
    pub ts: DateTime<Utc>,
    pub request_id: String,
    /// How `text` reads (v0.8.2): the agent's result format; the user's own turns are text.
    #[serde(
        default,
        skip_serializing_if = "crate::format::MessageFormat::is_markdown"
    )]
    pub format: crate::format::MessageFormat,
}

/// Who wrote a memory entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MemorySource {
    User,
    Agent,
}

/// A decision in a matter's memory: `{"id":"d-<uuid>","text","ts","source","request_id"}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Decision {
    pub id: String,
    pub text: String,
    pub ts: DateTime<Utc>,
    pub source: MemorySource,
    /// The result that added it (`null` for the user's own entries).
    pub request_id: Option<String>,
}

/// A fact in a matter's memory: `{"id":"f-<uuid>","key","text","ts","source","request_id"}`.
/// Facts with the same `key` in a matter replace each other.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fact {
    pub id: String,
    /// Optional short label (<= 80 chars), `null` when none.
    pub key: Option<String>,
    pub text: String,
    pub ts: DateTime<Utc>,
    pub source: MemorySource,
    pub request_id: Option<String>,
}

/// A matter's memory as sent on requests: `{"decisions":[...],"facts":[...]}`, newest last.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Memory {
    pub decisions: Vec<Decision>,
    pub facts: Vec<Fact>,
}

/// A decision to add or update (`memory_add.decisions[]`, `nod ingest memory`). Absent fields
/// are filled by Nod: a new `d-<uuid>`, the result time, `source: "agent"`, the result's
/// `request_id`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DecisionIn {
    pub id: Option<String>,
    pub text: String,
    pub ts: Option<DateTime<Utc>>,
    pub source: Option<MemorySource>,
    pub request_id: Option<String>,
}

/// A fact to add or update; without `id`, a fact with the same `key` is replaced.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FactIn {
    pub id: Option<String>,
    pub key: Option<String>,
    pub text: String,
    pub ts: Option<DateTime<Utc>>,
    pub source: Option<MemorySource>,
    pub request_id: Option<String>,
}

/// Memory changes for one matter: adds/updates, then removals by id.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemoryChange {
    pub decisions: Vec<DecisionIn>,
    pub facts: Vec<FactIn>,
    pub remove: Vec<String>,
}

impl MemoryChange {
    pub fn is_empty(&self) -> bool {
        self.decisions.is_empty() && self.facts.is_empty() && self.remove.is_empty()
    }
}

/// Longest decision/fact text.
pub const MEMORY_TEXT_MAX: usize = 1000;
/// Longest fact key.
pub const MEMORY_KEY_MAX: usize = 80;
/// Newest decisions / facts sent on a request (each).
pub const MEMORY_SEND_MAX: usize = 50;

/// Most turns sent in a request's `thread`.
pub const THREAD_SEND_MAX: usize = 20;
/// Longest turn text sent (longer is cut with "…").
pub const TURN_TEXT_MAX: usize = 4000;

/// `{"id": "m-..", "step_id"?: "s1"}` in `do_it` / `step_done` / `step_undone` requests.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MatterRef {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_id: Option<String>,
}

// ---------------------------------------------------------------------------
// Activity
// ---------------------------------------------------------------------------

/// Where a request is, as the activity tray shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivityState {
    /// In the outbox (not delivered yet, retrying, or no agent configured).
    Queued,
    /// Delivered; no result yet.
    Sent,
    /// The agent reported pending/running.
    Running,
    /// The agent needs the user (a question or an approval).
    NeedsYou,
    Done,
    Failed,
}

impl ActivityState {
    pub fn is_finished(self) -> bool {
        matches!(self, Self::Done | Self::Failed)
    }
}

/// One request in the activity list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityEntry {
    pub request_id: String,
    /// Human title, e.g. "Drafting reply to Kalmar Energi".
    pub title: String,
    pub kind: AgentKind,
    pub created_at: DateTime<Utc>,
    pub state: ActivityState,
    /// When it reached done/failed/needs_you (for elapsed time and "Earlier today").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<DateTime<Utc>>,
    /// Retrying delivery: the last error (never the URL).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery_error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    /// The agent's latest result text ([`crate::AgentResult::result_text`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// v0.10.10: the proposal's own summary ([`crate::AgentResult::proposal_text`]), so a
    /// reload shows the same Review text as the live view. Absent in older lists.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal_summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<AgentItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matter_id: Option<String>,
    /// The result has a proposal to show (fix/act/do_it).
    #[serde(default)]
    pub has_proposal: bool,
    /// The user has seen it since it finished (or needed them).
    #[serde(default)]
    pub seen: bool,
    /// The agent said the proposal expired: offer "Run Fix again" (`agent::retry`).
    #[serde(default)]
    pub expired: bool,
    /// It was run again as this request (the new proposal).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retried_as: Option<String>,
    /// The fix/act/do_it or approve request this one re-ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_of: Option<String>,
    /// The latest result for this request that Nod rejected or ignored (shown, never silent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    /// It needed the user, but a later result answered it (the same request finished, or a later
    /// act/ask/do_it/fix on the same matter): shown muted as "Answered later" in the done group;
    /// `state` is then `Done` and it no longer counts as needs-you.
    #[serde(default)]
    pub answered_later: bool,
    /// What clicking (or Enter on) the row opens.
    #[serde(default)]
    pub target: RowTarget,
}

/// What an activity row opens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RowTarget {
    /// The matter's Act chat, scrolled to this request's turn (`request_id`).
    MatterChat {
        matter_id: String,
        request_id: Option<String>,
    },
    /// The item's evidence/result card for this request.
    Item { item: AgentItem, request_id: String },
    /// The request's own result card (a free question).
    Request { request_id: String },
    /// Settings > Sync health.
    SyncHealth,
}

impl Default for RowTarget {
    /// Unknown (lists saved before v0.5.3): the request's own card, resolved by id.
    fn default() -> Self {
        Self::Request {
            request_id: String::new(),
        }
    }
}

/// Counts for the tray pill and the dock badge.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityCounts {
    pub queued: usize,
    pub sent: usize,
    pub running: usize,
    pub needs_you: usize,
    pub done: usize,
    pub failed: usize,
    /// Finished (done/failed) and needs_you entries the user has not seen yet.
    pub unseen: usize,
    /// Entries with a rejected/ignored result ([`ActivityEntry::warning`]).
    pub warnings: usize,
}

impl ActivityCounts {
    pub fn of(entries: &[ActivityEntry]) -> Self {
        let mut c = Self::default();
        for e in entries {
            match e.state {
                ActivityState::Queued => c.queued += 1,
                ActivityState::Sent => c.sent += 1,
                ActivityState::Running => c.running += 1,
                ActivityState::NeedsYou => c.needs_you += 1,
                ActivityState::Done => c.done += 1,
                ActivityState::Failed => c.failed += 1,
            }
            if e.warning.is_some() {
                c.warnings += 1;
            }
            if !e.seen && (e.state.is_finished() || e.state == ActivityState::NeedsYou) {
                c.unseen += 1;
            }
        }
        c
    }

    /// Requests still in progress (queued, sent or running).
    pub fn in_flight(&self) -> usize {
        self.queued + self.sent + self.running
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(id: &str, prio: u32, hours_ago: i64, state: MatterState) -> Matter {
        Matter {
            rarity: Rarity::Common,
            id: id.into(),
            title: format!("Matter {id}"),
            status: "ok".into(),
            state,
            priority: prio,
            phase: None,
            progress_permille: None,
            blocking: None,
            waiting_on: None,
            waiting_since: None,
            next_steps: Vec::new(),
            do_it: None,
            due: None,
            due_all_day: false,
            updated_at: Utc::now() - chrono::Duration::hours(hours_ago),
            sources: Vec::new(),
            tags: Vec::new(),
            actions: Vec::new(),
            suggested_actions: Vec::new(),
        }
    }

    #[test]
    fn suggested_actions_are_trimmed_capped_and_optional() {
        // Absent: parses unchanged, and is not written back.
        let v = serde_json::to_value(m("a", 1, 0, MatterState::Active)).unwrap();
        assert!(v.get("suggested_actions").is_none());
        let back: Matter = serde_json::from_value(v).unwrap();
        assert!(back.suggested_actions.is_empty());
        // Blank labels are dropped; a blank prompt reads as the label.
        assert_eq!(SuggestedAction::clean("  \n ", "x"), None);
        assert_eq!(
            SuggestedAction::clean("  Call   the\nvendor ", "  "),
            Some(SuggestedAction {
                label: "Call the vendor".into(),
                prompt: "Call the vendor".into()
            })
        );
        // Oversized: cut.
        let long = SuggestedAction::clean(&"word ".repeat(30), &"p".repeat(5000)).unwrap();
        assert!(long.label.chars().count() <= MAX_SUGGESTED_LABEL);
        assert!(long.label.ends_with('…'));
        assert_eq!(long.prompt.chars().count(), MAX_SUGGESTED_PROMPT);
    }

    #[test]
    fn waiting_since_follows_the_party() {
        let t0 = Utc::now() - chrono::Duration::days(4);
        let now = Utc::now();
        let waiting = |who: Option<&str>| {
            let mut x = m("w", 1, 0, MatterState::Waiting);
            x.waiting_on = who.map(str::to_owned);
            x
        };
        // First waiting_on: starts now.
        let mut a = waiting(Some("Example Grid Co"));
        carry_waiting_since(None, &mut a, t0);
        assert_eq!(a.waiting_since, Some(t0));
        // Reworded (case, spacing) for the same party: kept.
        let mut b = waiting(Some("  example   grid co "));
        carry_waiting_since(Some(&a), &mut b, now);
        assert_eq!(b.waiting_since, Some(t0));
        // A different party: reset.
        let mut c = waiting(Some("Site owner"));
        carry_waiting_since(Some(&b), &mut c, now);
        assert_eq!(c.waiting_since, Some(now));
        // Cleared, blank or done: gone.
        for mut d in [waiting(None), waiting(Some("  ")), {
            let mut x = waiting(Some("Site owner"));
            x.state = MatterState::Done;
            x
        }] {
            carry_waiting_since(Some(&c), &mut d, now);
            assert_eq!(d.waiting_since, None);
        }
        // Waiting again after a clear starts over.
        let mut e = waiting(Some("Site owner"));
        carry_waiting_since(Some(&waiting(None)), &mut e, now);
        assert_eq!(e.waiting_since, Some(now));
        // The agent's own time wins over the stored clock.
        let mut f = waiting(Some("Example Grid Co"));
        f.waiting_since = Some(t0 - chrono::Duration::days(10));
        carry_waiting_since(Some(&a), &mut f, now);
        assert_eq!(f.waiting_since, Some(t0 - chrono::Duration::days(10)));
        // It round-trips (and is absent when not waiting).
        let back: Matter = serde_json::from_value(serde_json::to_value(&b).unwrap()).unwrap();
        assert_eq!(back.waiting_since, Some(t0));
        let v = serde_json::to_value(waiting(None)).unwrap();
        assert!(v.get("waiting_since").is_none());
    }

    #[test]
    fn waiting_age_and_stalled_threshold() {
        let tz = chrono::FixedOffset::east_opt(3600).unwrap();
        let at = |d: u32, h: u32| {
            tz.with_ymd_and_hms(2026, 12, d, h, 0, 0)
                .unwrap()
                .with_timezone(&Utc)
        };
        use chrono::TimeZone;
        // Calendar days on this Mac: late yesterday is 1 day, earlier today 0.
        assert_eq!(waiting_days(at(9, 8), at(9, 23), &tz), 0);
        assert_eq!(waiting_days(at(8, 23), at(9, 1), &tz), 1);
        assert_eq!(waiting_days(at(6, 12), at(9, 12), &tz), 3);
        assert_eq!(waiting_days(at(9, 12), at(8, 12), &tz), 0);
        assert_eq!(waiting_age_long(0), "today");
        assert_eq!(waiting_age_long(1), "yesterday");
        assert_eq!(waiting_age_long(4), "4 days");
        assert_eq!(waiting_age_short(0), "today");
        assert_eq!(waiting_age_short(2), "2d");
        let mut w = m("w", 1, 0, MatterState::Waiting);
        w.waiting_on = Some("Example Grid Co".into());
        assert!(!is_stalled(&w, Some(2), Some(3)));
        assert!(is_stalled(&w, Some(3), Some(3)));
        assert!(!is_stalled(&w, Some(30), None), "Off");
        assert!(!is_stalled(&w, None, Some(3)), "no known since");
        w.state = MatterState::Done;
        assert!(!is_stalled(&w, Some(30), Some(3)));
    }

    #[test]
    fn order_and_done_fade() {
        let mut v = vec![
            m("c", 2, 1, MatterState::Active),
            m("a", 1, 5, MatterState::Waiting),
            m("b", 1, 2, MatterState::Blocked),
        ];
        sort_matters(&mut v);
        let ids: Vec<&str> = v.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["b", "a", "c"]);
        let now = Utc::now();
        assert!(m("d", 1, 23, MatterState::Done).visible_at(now));
        assert!(!m("d", 1, 25, MatterState::Done).visible_at(now));
        assert!(m("e", 1, 99, MatterState::Active).visible_at(now));
    }
}
