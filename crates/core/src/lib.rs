//! Shared domain types and the source traits every Daily crate implements.
//!
//! This crate has no IO apart from [`process::run`], the bounded subprocess
//! helper shared by the CLI-backed sources. Sources (`mail`, `calendar`, `github`), the AI runner
//! (`ai`) and the cache (`store`) depend on it; the `app` wires them together.
//!
//! Threading contract: every trait method here is *blocking* and is only ever
//! called from a background worker thread, never from the UI thread. Workers
//! report progress through [`SyncEvent`]s on a channel.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::time::Duration;

/// The product name the user sees (v0.9.0): window title, menu bar, About, notifications,
/// System Settings, the dmg. Everything technical keeps "nod" (see docs/NAMING.md).
pub const APP_NAME: &str = "Quest!";

pub mod fixtures;
pub mod format;
pub mod matters;
pub mod migrate;
pub mod preferences;
pub mod process;
pub mod rank;
pub mod sources;
pub mod text;
pub mod tools;

/// Unix timestamp wrapper used across the crate boundary.
pub type Timestamp = DateTime<Utc>;

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The source has not been set up by the agent yet.
    #[error("source not configured: {0}")]
    NotConfigured(SourceKind),
    /// A macOS privacy permission (TCC) blocks access.
    #[error("permission needed: {permission} for {binary}")]
    PermissionDenied {
        permission: Permission,
        binary: String,
    },
    /// A local tool the source relies on (e.g. `gh`) is missing or not
    /// signed in, or Mail has no account. The user's agent has to fix it;
    /// `hint` says how, in one short English sentence.
    #[error("setup needed: {tool}: {hint}")]
    SetupNeeded { tool: String, hint: String },
    #[error("timed out after {0:?}")]
    Timeout(Duration),
    #[error("external command failed: {0}")]
    Command(String),
    #[error("parse error: {0}")]
    Parse(String),
    #[error("storage error: {0}")]
    Storage(String),
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error::Parse(e.to_string())
    }
}

// ---------------------------------------------------------------------------
// Sources and status
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    Mail,
    Calendar,
    Github,
    Ai,
    /// Projects and sites from Arc, pushed by the agent (`daily ingest arc`). Read-only.
    Arc,
}

impl SourceKind {
    pub const ALL: [SourceKind; 5] = [
        Self::Mail,
        Self::Calendar,
        Self::Github,
        Self::Ai,
        Self::Arc,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mail => "mail",
            Self::Calendar => "calendar",
            Self::Github => "github",
            Self::Ai => "ai",
            Self::Arc => "arc",
        }
    }

    /// Display label (UI, CLI).
    pub fn label(self) -> &'static str {
        match self {
            Self::Mail => "Mail",
            Self::Calendar => "Calendar",
            Self::Github => "GitHub",
            Self::Ai => "AI",
            Self::Arc => "Arc",
        }
    }
}

impl std::fmt::Display for SourceKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for SourceKind {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self> {
        match s {
            "mail" => Ok(Self::Mail),
            "calendar" => Ok(Self::Calendar),
            "github" => Ok(Self::Github),
            "ai" => Ok(Self::Ai),
            "arc" => Ok(Self::Arc),
            other => Err(Error::Parse(format!("unknown source: {other}"))),
        }
    }
}

/// macOS privacy permissions Daily may need. Never bypassed; only reported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    Calendar,
    FullDiskAccess,
    Automation,
}

impl std::fmt::Display for Permission {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Calendar => "Calendar",
            Self::FullDiskAccess => "Full Disk Access",
            Self::Automation => "Automation",
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum SourceState {
    /// Not configured by the agent yet.
    Off,
    /// Configured; last sync succeeded.
    Ok,
    /// Currently syncing in the background.
    Syncing,
    /// Blocked on a macOS permission that `binary` (the app macOS holds
    /// responsible: `Daily.app`, or the terminal running `daily`) must get.
    /// Stored statuses from before the rename (`needs_permission`) still load.
    #[serde(alias = "needs_permission")]
    PermissionNeeded {
        permission: Permission,
        #[serde(default)]
        binary: String,
    },
    /// A local tool or account is missing (`gh` not installed or signed out,
    /// `claude` missing, Mail without an account). `hint` is the fix.
    SetupNeeded { tool: String, hint: String },
    /// Last sync failed; cached data is still shown.
    Error { message: String },
}

impl SourceState {
    /// The state a failed sync leaves behind.
    pub fn from_error(e: &Error) -> Self {
        match e {
            Error::PermissionDenied { permission, binary } => Self::PermissionNeeded {
                permission: *permission,
                binary: binary.clone(),
            },
            Error::SetupNeeded { tool, hint } => Self::SetupNeeded {
                tool: tool.clone(),
                hint: hint.clone(),
            },
            other => Self::Error {
                message: other.to_string(),
            },
        }
    }

    /// Needs something from the user or their agent (not just a retry).
    pub fn needs_action(&self) -> bool {
        matches!(
            self,
            Self::PermissionNeeded { .. } | Self::SetupNeeded { .. }
        )
    }

    /// One plain line (UI, `daily status`, agents).
    pub fn describe(&self) -> String {
        match self {
            Self::Off => "off".into(),
            Self::Ok => "ok".into(),
            Self::Syncing => "syncing".into(),
            Self::PermissionNeeded { permission, binary } if binary.is_empty() => {
                format!("needs {permission}")
            }
            Self::PermissionNeeded { permission, binary } => {
                format!("needs {permission} for {binary}")
            }
            Self::SetupNeeded { hint, .. } => format!("setup needed: {hint}"),
            Self::Error { message } => format!("error: {message}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceStatus {
    pub kind: SourceKind,
    pub enabled: bool,
    pub state: SourceState,
    pub last_sync: Option<Timestamp>,
    pub item_count: u32,
}

impl SourceStatus {
    pub fn off(kind: SourceKind) -> Self {
        Self {
            kind,
            enabled: false,
            state: SourceState::Off,
            last_sync: None,
            item_count: 0,
        }
    }
}

// ---------------------------------------------------------------------------
// Domain items
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailItem {
    /// Stable id (Mail.app message ROWID or Message-ID header).
    pub id: String,
    pub thread_id: Option<String>,
    pub from_name: String,
    pub from_addr: String,
    pub subject: String,
    /// Short plain-text preview, never the full body.
    pub snippet: String,
    pub received: Timestamp,
    pub unread: bool,
    pub flagged: bool,
    /// The last message in the thread is not from the user.
    pub needs_reply: bool,
    pub mailbox: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Attendance {
    Accepted,
    Tentative,
    Declined,
    NeedsAction,
    Organizer,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalendarEvent {
    /// EventKit `eventIdentifier` (+ occurrence start for recurring events).
    pub id: String,
    pub calendar: String,
    pub title: String,
    pub start: Timestamp,
    pub end: Timestamp,
    pub all_day: bool,
    pub location: Option<String>,
    pub video_url: Option<String>,
    pub attendance: Attendance,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CiState {
    Passing,
    Failing,
    Pending,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PrRole {
    /// Someone asked the user for a review.
    ReviewRequested,
    /// The user's own open PR.
    Authored,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequest {
    /// `owner/repo#number`.
    pub id: String,
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub author: String,
    pub url: String,
    pub role: PrRole,
    pub draft: bool,
    pub ci: CiState,
    pub updated: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    /// `owner/repo#number`.
    pub id: String,
    pub repo: String,
    pub number: u64,
    pub title: String,
    pub url: String,
    pub labels: Vec<String>,
    pub updated: Timestamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Priority {
    Low,
    Normal,
    High,
    Urgent,
}

/// What an [`Insight`] is about.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "id", rename_all = "snake_case")]
pub enum ItemRef {
    Mail(String),
    Event(String),
    PullRequest(String),
    Issue(String),
}

/// AI output attached to an item: priority, one-line reason, optional draft.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Insight {
    pub item: ItemRef,
    pub priority: Priority,
    /// Short English explanation ("Why").
    pub why: String,
    /// Suggested reply/next step, if the AI produced one.
    pub draft: Option<String>,
    pub created: Timestamp,
}

/// The overview's lead paragraph ("Today in brief").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Brief {
    pub text: String,
    pub priorities: Vec<BriefPriority>,
    pub created: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BriefPriority {
    pub title: String,
    pub why: Option<String>,
    pub item: Option<ItemRef>,
}

/// Everything the UI needs for a frame. Loaded from `store` at startup
/// (synchronously, < a few ms) and then patched by [`SyncEvent`]s.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub setup_complete: bool,
    pub mail: Vec<MailItem>,
    pub events: Vec<CalendarEvent>,
    pub pull_requests: Vec<PullRequest>,
    pub issues: Vec<Issue>,
    pub insights: Vec<Insight>,
    pub brief: Option<Brief>,
    pub sources: Vec<SourceStatus>,
    /// Arc projects and sites (pushed by the agent), sorted by due date, then name.
    #[serde(default)]
    pub arc: Vec<ArcItem>,
    /// What is going on (pushed by the agent), in agent order ([`matters::sort_matters`]).
    #[serde(default)]
    pub matters: Vec<matters::Matter>,
    /// Declared sources (Settings > Sources, matter chips), in display order. See [`sources`].
    #[serde(default)]
    pub declared: Vec<sources::DeclaredSource>,
    /// Generic evidence items referenced by the loaded matters (see [`Snapshot::evidence_for`]).
    #[serde(default)]
    pub evidence: Vec<sources::EvidenceItem>,
}

// ---------------------------------------------------------------------------
// Arc (read-only projects and sites, pushed by the agent)
// ---------------------------------------------------------------------------

/// What an Arc item is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArcKind {
    Project,
    Site,
}

/// A project or site from Arc. `url` always starts with the Arc base URL configured on this Mac
/// (`daily sources configure arc --base-url <https url>`; never in the repo).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArcItem {
    pub id: String,
    pub kind: ArcKind,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_step: Option<String>,
    /// Due date. A `YYYY-MM-DD` due is local midnight and `due_all_day` is true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<DateTime<Utc>>,
    #[serde(default)]
    pub due_all_day: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// The site a project belongs to (free text from Arc).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub site: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<DateTime<Utc>>,
    pub url: String,
}

// ---------------------------------------------------------------------------
// The user's agent (signed webhook out, `daily ingest agent` back)
// ---------------------------------------------------------------------------

/// What Daily asks the user's agent to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentKind {
    MarkRead,
    MarkUnread,
    DraftReply,
    /// A free question, or "Let AI fix it" from the AI panel (answer: summary + hint actions).
    Ask,
    /// "Fix" on any item: the agent answers with a [`Proposal`] of 1-3 actions.
    Fix,
    /// The user approved one proposed action (optionally with edited text).
    Approve,
    /// The user dismissed a proposal or one of its actions.
    Dismiss,
    /// "Act" on any item: the user typed what to do; answered like `fix` (a proposal).
    Act,
    /// "Do it for me" on a matter or one of its steps.
    DoIt,
    /// The user ticked a matter's next step (batched like read marks).
    StepDone,
    /// The user unticked a matter's next step.
    StepUndone,
    /// "Sync now": refresh everything the agent feeds Daily (`scope: "all"`).
    Sync,
}

impl AgentKind {
    pub const ALL: [AgentKind; 12] = [
        Self::MarkRead,
        Self::MarkUnread,
        Self::DraftReply,
        Self::Ask,
        Self::Fix,
        Self::Approve,
        Self::Dismiss,
        Self::Act,
        Self::DoIt,
        Self::StepDone,
        Self::StepUndone,
        Self::Sync,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::MarkRead => "mark_read",
            Self::MarkUnread => "mark_unread",
            Self::DraftReply => "draft_reply",
            Self::Ask => "ask",
            Self::Fix => "fix",
            Self::Approve => "approve",
            Self::Dismiss => "dismiss",
            Self::Act => "act",
            Self::DoIt => "do_it",
            Self::StepDone => "step_done",
            Self::StepUndone => "step_undone",
            Self::Sync => "sync",
        }
    }

    /// Background bookkeeping (read marks, step ticks): not listed in the activity tray.
    pub fn is_bookkeeping(self) -> bool {
        matches!(
            self,
            Self::MarkRead | Self::MarkUnread | Self::StepDone | Self::StepUndone
        )
    }

    /// Answered with a proposal of actions the user approves (`fix`, `act`).
    pub fn proposes(self) -> bool {
        matches!(self, Self::Fix | Self::Act | Self::DoIt)
    }
}

/// The kind of item a request is about (`item.type` on the wire).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentItemType {
    Mail,
    Event,
    Pr,
    Issue,
    Arc,
    /// A matter (`act` on a matter).
    Matter,
}

/// `{"type": "mail|event|pr|issue|arc|matter", "id": ".."}`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentItem {
    #[serde(rename = "type")]
    pub kind: AgentItemType,
    pub id: String,
}

impl From<&ItemRef> for AgentItem {
    fn from(r: &ItemRef) -> Self {
        let (kind, id) = match r {
            ItemRef::Mail(id) => (AgentItemType::Mail, id),
            ItemRef::Event(id) => (AgentItemType::Event, id),
            ItemRef::PullRequest(id) => (AgentItemType::Pr, id),
            ItemRef::Issue(id) => (AgentItemType::Issue, id),
        };
        Self {
            kind,
            id: id.clone(),
        }
    }
}

/// One hint in an `ask` answer (legacy list, kept).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentAction {
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tag: String,
}

/// Where a request stands on the agent's side (`status` in `daily ingest agent`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResultStatus {
    /// `proposed` / `approved` are accepted as the same.
    #[serde(alias = "proposed", alias = "approved")]
    Pending,
    /// `sending` is accepted as the same.
    #[serde(alias = "sending")]
    Running,
    /// `sent` / `dismissed` are accepted as the same.
    #[serde(alias = "sent", alias = "dismissed")]
    Done,
    Failed,
    /// Same as `done` (v1 short form).
    Ok,
    /// Same as `failed` (v1 short form).
    Error,
    /// The agent needs the user: a question or an approval.
    NeedsYou,
}

impl ResultStatus {
    /// Finished (done or failed): nothing more is expected for the request itself.
    pub fn is_final(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Ok | Self::Error)
    }
    pub fn is_failure(self) -> bool {
        matches!(self, Self::Failed | Self::Error)
    }
}

/// What a proposed action does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProposalActionType {
    ForwardMail,
    ReplyMail,
    StartAgents,
    ArcNote,
    CalendarReply,
    /// A new mail (needs `to` and `editable_text`; `subject`, `cc` optional).
    SendMail,
    Other,
}

impl ProposalActionType {
    /// Sends mail when approved ("Approve & send"): recipients and text are shown and editable.
    pub fn sends_mail(self) -> bool {
        matches!(self, Self::ReplyMail | Self::ForwardMail | Self::SendMail)
    }

    /// The wire name (`send_mail`, ...): a legacy action's `kind`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ForwardMail => "forward_mail",
            Self::ReplyMail => "reply_mail",
            Self::StartAgents => "start_agents",
            Self::ArcNote => "arc_note",
            Self::CalendarReply => "calendar_reply",
            Self::SendMail => "send_mail",
            Self::Other => "other",
        }
    }
}

/// Lifecycle of one proposed action.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionStatus {
    /// Waiting for the user (`needs_you` is accepted as the same).
    #[serde(alias = "needs_you")]
    #[default]
    Proposed,
    Approved,
    /// `pending` is accepted as the same.
    #[serde(alias = "pending")]
    Running,
    /// A mail action is being sent.
    Sending,
    /// A mail action was sent (`link` points at the thread).
    Sent,
    /// `ok` is accepted as the same.
    #[serde(alias = "ok")]
    Done,
    /// `error` is accepted as the same.
    #[serde(alias = "error")]
    Failed,
    Dismissed,
    /// Local to Nod (v0.10.10): the user asked the agent for changes ("Ask for changes"); a
    /// revised proposal replaces this one. Not a dismissal: it never counts as dismissed.
    Superseded,
}

impl ActionStatus {
    /// Nothing more will happen to the action: sent, done, dismissed, superseded or failed.
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            Self::Sent | Self::Done | Self::Dismissed | Self::Superseded | Self::Failed
        )
    }
    /// Approved and not finished yet.
    pub fn in_motion(self) -> bool {
        matches!(self, Self::Approved | Self::Running | Self::Sending)
    }
}

/// A mail recipient in a proposed forward/reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Recipient {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub email: String,
}

/// An editable input of an action (`fields[]`): its final value goes back as
/// `approve.inputs[name]`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionField {
    pub name: String,
    pub label: String,
    #[serde(rename = "type", default)]
    pub kind: FieldType,
    #[serde(default)]
    pub value: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub required: bool,
}

/// How an action field is edited.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldType {
    #[default]
    Text,
    Textarea,
}

/// An action defined by the agent (v0.5.3): in a result's `proposal.actions[]` or a matter's
/// `actions[]`. Nod never interprets `kind` or `params`: it shows the action generically and
/// hands it back unchanged on approve.
///
/// Legacy actions (`type`, `title`, `preview`, `exec`, ...) are kept in the `legacy_*` / old
/// fields and normalized into the new ones by [`ProposalAction::normalize`] (on ingest and
/// whenever a stored proposal or matter is read).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposalAction {
    /// The action's `id` on the wire (legacy: `action_id`).
    #[serde(alias = "id")]
    pub action_id: String,
    /// Free string chosen by the agent (e.g. `mail.reply`); shown as a muted tag only.
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub label: String,
    /// Exactly what will happen (plain text, shown in full before Approve).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Opaque to Nod; returned unchanged as `approve.params`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub params: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<ActionField>,
    /// The approve button's label (default "Approve").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirm_text: Option<String>,
    /// Confirm button in the warning tone, with a second "Confirm" click.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub danger: bool,
    #[serde(default)]
    pub status: ActionStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Machine-readable error, e.g. [`PROPOSAL_EXPIRED`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    /// The action object exactly as the agent sent it (minus status/link/error/error_code;
    /// later updates merged key by key). Sent as `approve.action`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wire: Option<serde_json::Map<String, serde_json::Value>>,
    /// Set by Nod for legacy mail actions only: this reply must not be sent ("Already replied").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_guard: Option<ReplyGuard>,
    /// Local to Nod (v0.10.10): what the user asked to change when this action was superseded
    /// ("Ask for changes"). Never sent back to the agent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changes_asked: Option<String>,
    // --- legacy shape (Nod < 0.5.3); for new actions `title`/`preview` mirror label/description.
    /// Legacy `type`; `None` for agent-defined actions.
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub legacy_type: Option<ProposalActionType>,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub preview: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editable_text: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub to: Vec<Recipient>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cc: Vec<Recipient>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<AgentItem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exec: Option<serde_json::Value>,
}

/// The button label when an action has no `confirm_text`.
pub const DEFAULT_CONFIRM_TEXT: &str = "Approve";

impl ProposalAction {
    /// The approve button's label.
    pub fn confirm_label(&self) -> &str {
        self.confirm_text.as_deref().unwrap_or(DEFAULT_CONFIRM_TEXT)
    }

    /// The field values as edited (`inputs` start from these).
    pub fn default_inputs(&self) -> serde_json::Map<String, serde_json::Value> {
        self.fields
            .iter()
            .map(|f| (f.name.clone(), serde_json::Value::String(f.value.clone())))
            .collect()
    }

    // --- the legacy normalizer: the only place Nod looks at action types. ------------------

    /// A legacy mail action (send/reply/forward): its approve result means "sent", and the
    /// "Already replied" guard applies. Always false for agent-defined actions.
    pub fn legacy_sends_mail(&self) -> bool {
        self.legacy_type.is_some_and(ProposalActionType::sends_mail)
    }

    /// Fill the new fields from a legacy action: id, kind=type, label=title, description=preview
    /// plus recipients/target lines (the subject is a field), params=exec, fields=[subject?, body=editable_text],
    /// confirm_text "Approve & send" for mail. For new actions, mirror label/description into
    /// `title`/`preview` for older views. Idempotent.
    pub fn normalize(&mut self) {
        let Some(t) = self.legacy_type else {
            self.title.clone_from(&self.label);
            self.preview = self.description.clone().unwrap_or_default();
            return;
        };
        self.kind = t.as_str().to_owned();
        self.label.clone_from(&self.title);
        let people = |v: &[Recipient]| {
            v.iter()
                .map(|r| match &r.name {
                    Some(n) if !n.is_empty() => format!("{n} <{}>", r.email),
                    _ => r.email.clone(),
                })
                .collect::<Vec<_>>()
                .join(", ")
        };
        let mut lines = vec![self.preview.clone()];
        if !self.to.is_empty() {
            lines.push(format!("To: {}", people(&self.to)));
        }
        if !self.cc.is_empty() {
            lines.push(format!("Cc: {}", people(&self.cc)));
        }
        // The subject is an editable field below: not repeated in the description.
        if let Some(x) = &self.target {
            let kind = serde_json::to_value(x.kind)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default();
            lines.push(format!("Target: {kind} {}", x.id));
        }
        let d = lines
            .into_iter()
            .filter(|l| !l.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        self.description = (!d.is_empty()).then_some(d);
        self.params.clone_from(&self.exec);
        let mut fields = Vec::new();
        if let Some(s) = &self.subject {
            fields.push(ActionField {
                name: "subject".into(),
                label: "Subject".into(),
                kind: FieldType::Text,
                value: s.clone(),
                required: false,
            });
        }
        if let Some(b) = &self.editable_text {
            fields.push(ActionField {
                name: "body".into(),
                label: "Message".into(),
                kind: FieldType::Textarea,
                value: b.clone(),
                required: true,
            });
        }
        self.fields = fields;
        self.confirm_text = self
            .legacy_sends_mail()
            .then(|| "Approve & send".to_owned());
    }
}

/// `deserialize_with` for action lists: every read of a stored proposal or matter normalizes
/// legacy actions.
pub fn normalized_actions<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Vec<ProposalAction>, D::Error> {
    let mut v = <Vec<ProposalAction> as Deserialize>::deserialize(d)?;
    for a in &mut v {
        a.normalize();
    }
    Ok(v)
}

/// Why a proposed reply is blocked ("Already replied").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReplyGuard {
    /// The thread's latest known message is from the user (an address in the local "me" list).
    RepliedByYou,
    /// The thread has a message newer than the proposal: it was written without seeing it.
    NewerMessage,
}

impl ReplyGuard {
    /// The label the views show on the disabled action.
    pub fn label(self) -> &'static str {
        "Already replied"
    }

    /// A one-line explanation (tooltip / secondary text).
    pub fn reason(self) -> &'static str {
        match self {
            Self::RepliedByYou => "You already sent the latest message in this thread.",
            Self::NewerMessage => "The thread has a newer message than this proposal.",
        }
    }

    /// The dedupe check for a reply/send action on a thread: `latest` is the thread's newest
    /// known message, `me` the user's own addresses (lowercase), `proposed_at` when the proposal
    /// arrived.
    pub fn check(
        latest: Option<&MailItem>,
        me: &[String],
        proposed_at: DateTime<Utc>,
    ) -> Option<Self> {
        let m = latest?;
        let from = m.from_addr.trim().to_ascii_lowercase();
        if !from.is_empty() && me.contains(&from) {
            Some(Self::RepliedByYou)
        } else if m.received > proposed_at {
            Some(Self::NewerMessage)
        } else {
            None
        }
    }
}

impl ProposalActionType {
    /// Replies to an existing thread (the dedupe guard applies).
    pub fn replies(self) -> bool {
        matches!(self, Self::ReplyMail | Self::SendMail)
    }
}

/// `error_code` for an approve the agent can no longer execute: Daily offers "Run Fix again".
pub const PROPOSAL_EXPIRED: &str = "proposal_expired";

/// Does this error (code or text) say the proposal expired?
pub fn is_expired_error(code: Option<&str>, text: Option<&str>) -> bool {
    code == Some(PROPOSAL_EXPIRED)
        || text.is_some_and(|t| t.to_ascii_lowercase().contains("proposal expired"))
}

/// The agent's plan for a `fix` request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proposal {
    pub summary: String,
    #[serde(deserialize_with = "normalized_actions")]
    pub actions: Vec<ProposalAction>,
    /// When Daily first received this proposal (for the reply dedupe guard).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposed_at: Option<DateTime<Utc>>,
}

/// The agent's answer to one request (`daily ingest agent`), merged over earlier pushes for the
/// same `request_id`: later pushes update the status and per-action statuses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentResult {
    pub request_id: String,
    pub kind: AgentKind,
    pub status: ResultStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub draft: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<AgentAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proposal: Option<Proposal>,
    /// The item the request was about, when Daily knows it (fix, draft_reply).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<AgentItem>,
    /// The matter the result belongs to (agent-reported, or the request's matter).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub matter_id: Option<String>,
    /// Machine-readable error, e.g. [`PROPOSAL_EXPIRED`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    /// How summary/draft/proposal text reads (v0.8.2; absent = markdown).
    #[serde(default, skip_serializing_if = "format::MessageFormat::is_markdown")]
    pub format: format::MessageFormat,
    pub received_at: DateTime<Utc>,
}

impl AgentResult {
    /// The agent said the proposal (or one of its actions) expired: the user can run the
    /// original fix/act/do_it again.
    pub fn is_expired(&self) -> bool {
        (self.status.is_failure()
            && is_expired_error(self.error_code.as_deref(), self.error.as_deref()))
            || self.proposal.as_ref().is_some_and(|p| {
                p.actions.iter().any(|a| {
                    a.status == ActionStatus::Failed
                        && is_expired_error(a.error_code.as_deref(), a.error.as_deref())
                })
            })
    }

    /// v0.10.10: the one rule for which agent text shows where, used live and when the
    /// activity list is rebuilt from the store after a restart. The agent's latest result:
    /// its summary, else the proposal's, else the error (never empty, never cut). A failed
    /// run leads with its error (the proposal stays in the drawer).
    pub fn result_text(&self) -> Option<String> {
        let failed = self.status.is_failure();
        [
            self.error.as_deref().filter(|_| failed),
            self.summary.as_deref(),
            self.proposal.as_ref().map(|p| p.summary.as_str()),
            self.error.as_deref(),
        ]
        .into_iter()
        .flatten()
        .find(|s| !s.trim().is_empty())
        .map(str::to_owned)
    }

    /// The proposal's own summary, when it has one (the Review text).
    pub fn proposal_text(&self) -> Option<String> {
        self.proposal
            .as_ref()
            .map(|p| p.summary.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
    }
}

/// Where the UI is about a waiting proposal (Review / Accept / Dismiss, the card's line):
/// the proposal's summary, else the result text. Same rule live and after a restart.
pub fn review_text<'a>(result: Option<&'a str>, proposal: Option<&'a str>) -> Option<&'a str> {
    proposal.or(result)
}

/// The proposal summary the matter page shows as its own block under the result text:
/// only when it exists and differs from that text.
pub fn extra_proposal<'a>(result: Option<&str>, proposal: Option<&'a str>) -> Option<&'a str> {
    proposal.filter(|p| result.is_none_or(|r| r.trim() != p.trim()))
}

// ---------------------------------------------------------------------------
// Events: background workers -> UI
// ---------------------------------------------------------------------------

/// Sent by background sync workers. The UI applies these to its [`Snapshot`];
/// the worker has already persisted the data to `store` before sending.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
#[allow(
    clippy::large_enum_variant,
    reason = "a few events per second at most; boxing AgentResult would change every UI match"
)]
pub enum SyncEvent {
    SourceStatus(SourceStatus),
    Mail(Vec<MailItem>),
    Events(Vec<CalendarEvent>),
    PullRequests(Vec<PullRequest>),
    Issues(Vec<Issue>),
    Insights(Vec<Insight>),
    Brief(Brief),
    SetupChanged {
        complete: bool,
    },
    /// Mail pushed or streamed in: upsert each item by id (stable ids). `new` lists the ids the
    /// app had not seen before, so the UI can animate their arrival; the rest are updates.
    MailUpserted {
        items: Vec<MailItem>,
        new: Vec<String>,
    },
    /// Events pushed or streamed in (see [`SyncEvent::MailUpserted`]).
    EventsUpserted {
        items: Vec<CalendarEvent>,
        new: Vec<String>,
    },
    /// Items removed by id (tombstones, or a `replace` that dropped them).
    Removed {
        feed: Feed,
        ids: Vec<String>,
    },
    /// Matters pushed in (see [`SyncEvent::MailUpserted`]); a `replace` push first removes
    /// what it dropped with `Removed { feed: Matters }`. Local step ticks are already applied.
    MattersUpserted {
        items: Vec<matters::Matter>,
        new: Vec<String>,
    },
    /// Arc items pushed in (see [`SyncEvent::MailUpserted`]).
    ArcUpserted {
        items: Vec<ArcItem>,
        new: Vec<String>,
    },
    /// The agent answered a request (`daily ingest agent`). The UI matches `request_id` with
    /// the request it made; the result is also kept in the store for later lookups.
    AgentResult(AgentResult),
    /// A request to the agent changed delivery state (queued, delivered, retrying, failed).
    AgentRequest {
        request_id: String,
        kind: AgentKind,
        state: AgentDelivery,
    },
    /// The declared source list changed (agent declaration, adapter, local sync): the full
    /// list in display order.
    SourcesDeclared(Vec<sources::DeclaredSource>),
    /// Generic evidence items pushed in (`nod ingest items`); `new` holds their keys
    /// ([`sources::evidence_key`]) the app had not seen before. Removals come as
    /// `Removed { feed: Evidence, ids: keys }`.
    EvidenceUpserted {
        items: Vec<sources::EvidenceItem>,
        new: Vec<String>,
    },
}

/// Where a request to the agent is on its way out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum AgentDelivery {
    /// In the outbox, not sent yet (or waiting for the batch window).
    Queued,
    /// The webhook answered 2xx; the result comes later via `daily ingest agent`.
    Delivered,
    /// The last attempt failed; retried at `next_attempt`.
    Retrying {
        attempts: u32,
        next_attempt: DateTime<Utc>,
        error: String,
    },
    /// No agent configured (no `agent.json` in the Nod home): kept until one is.
    NotConfigured,
    /// The agent's result arrived.
    Answered,
}

/// A per-item collection in [`SyncEvent::Removed`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Feed {
    Mail,
    Events,
    Arc,
    Matters,
    /// Generic evidence items; ids are keys (`source_id:id`).
    Evidence,
}

fn upsert_by_id<T: Clone>(list: &mut Vec<T>, items: Vec<T>, id: impl Fn(&T) -> &str) {
    for it in items {
        match list.iter_mut().find(|x| id(x) == id(&it)) {
            Some(slot) => *slot = it,
            None => list.push(it),
        }
    }
}

/// Arc order: due first (soonest first, undated last), then name.
pub fn sort_arc(v: &mut [ArcItem]) {
    v.sort_by(|a, b| {
        (a.due.is_none(), a.due, a.name.to_lowercase()).cmp(&(
            b.due.is_none(),
            b.due,
            b.name.to_lowercase(),
        ))
    });
}

impl Snapshot {
    /// Apply a live update in place.
    pub fn apply(&mut self, event: SyncEvent) {
        match event {
            SyncEvent::SourceStatus(s) => {
                match self.sources.iter_mut().find(|x| x.kind == s.kind) {
                    Some(slot) => *slot = s,
                    None => self.sources.push(s),
                }
            }
            SyncEvent::Mail(v) => self.mail = v,
            SyncEvent::Events(v) => self.events = v,
            SyncEvent::PullRequests(v) => self.pull_requests = v,
            SyncEvent::Issues(v) => self.issues = v,
            SyncEvent::Insights(v) => {
                for i in v {
                    match self.insights.iter_mut().find(|x| x.item == i.item) {
                        Some(slot) => *slot = i,
                        None => self.insights.push(i),
                    }
                }
            }
            SyncEvent::Brief(b) => self.brief = Some(b),
            SyncEvent::SetupChanged { complete } => self.setup_complete = complete,
            SyncEvent::MailUpserted { items, .. } => {
                upsert_by_id(&mut self.mail, items, |m| &m.id);
                self.mail.sort_by_key(|m| std::cmp::Reverse(m.received));
            }
            SyncEvent::EventsUpserted { items, .. } => {
                upsert_by_id(&mut self.events, items, |e| &e.id);
                self.events.sort_by_key(|e| e.start);
            }
            SyncEvent::Removed { feed, ids } => match feed {
                Feed::Mail => self.mail.retain(|m| !ids.contains(&m.id)),
                Feed::Events => self.events.retain(|e| !ids.contains(&e.id)),
                Feed::Arc => self.arc.retain(|a| !ids.contains(&a.id)),
                Feed::Matters => self.matters.retain(|m| !ids.contains(&m.id)),
                Feed::Evidence => self.evidence.retain(|e| !ids.contains(&e.key())),
            },
            SyncEvent::SourcesDeclared(v) => self.declared = v,
            SyncEvent::EvidenceUpserted { items, .. } => {
                for it in items {
                    let k = it.key();
                    match self.evidence.iter_mut().find(|x| x.key() == k) {
                        Some(slot) => *slot = it,
                        None => self.evidence.push(it),
                    }
                }
            }
            SyncEvent::MattersUpserted { items, .. } => {
                upsert_by_id(&mut self.matters, items, |m| &m.id);
                matters::sort_matters(&mut self.matters);
            }
            SyncEvent::ArcUpserted { items, .. } => {
                upsert_by_id(&mut self.arc, items, |a| &a.id);
                sort_arc(&mut self.arc);
            }
            // Requests and results belong to the views that made them.
            SyncEvent::AgentResult(_) | SyncEvent::AgentRequest { .. } => {}
        }
    }

    pub fn insight_for(&self, item: &ItemRef) -> Option<&Insight> {
        self.insights.iter().find(|i| &i.item == item)
    }

    /// The declared source with this id.
    pub fn declared_source(&self, id: &str) -> Option<&sources::DeclaredSource> {
        self.declared.iter().find(|d| d.id == id)
    }

    /// The generic evidence item a matter ref points at, if Nod has it.
    pub fn evidence_for(&self, s: &matters::MatterSource) -> Option<&sources::EvidenceItem> {
        let sid = s.source_id()?;
        self.evidence
            .iter()
            .find(|e| e.source_id == sid && e.id == s.reference)
    }
}

// ---------------------------------------------------------------------------
// Source traits (implemented by the `mail`, `calendar`, `github`, `ai` crates)
// ---------------------------------------------------------------------------

/// A half-open time window `[from, to)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    pub from: Timestamp,
    pub to: Timestamp,
}

/// Implemented in `crates/mail` (`LocalMail`, `FixtureMail`).
pub trait MailSource: Send + Sync {
    /// Most recent inbox messages, newest first, at most `limit`.
    fn recent(&self, limit: usize) -> Result<Vec<MailItem>>;
    /// Plain-text body for one message (for AI and the reading pane).
    fn body(&self, id: &str) -> Result<String>;
}

/// Implemented in `crates/calendar` (`EventKitCalendar`, `FixtureCalendar`).
pub trait CalendarSource: Send + Sync {
    /// Events overlapping `window`, sorted by start.
    fn events(&self, window: Window) -> Result<Vec<CalendarEvent>>;
}

// ---------------------------------------------------------------------------
// Providers: where a source's data comes from
// ---------------------------------------------------------------------------

/// Where mail and calendar data come from. Chosen per source and stored in
/// the cache (`provider.<source>`); no credentials are ever involved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProviderId {
    /// The default: the user's agent pushes data (e.g. from Gmail and Google
    /// Calendar, through its own connections) with `daily ingest` or the
    /// `ingest.*` socket methods. Daily never talks to Google itself.
    AgentBridge,
    /// The Mac's own Mail store / EventKit. Off unless chosen explicitly.
    MacosLocal,
}

impl ProviderId {
    pub const ALL: [ProviderId; 2] = [Self::AgentBridge, Self::MacosLocal];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::AgentBridge => "agent-bridge",
            Self::MacosLocal => "macos-local",
        }
    }

    /// Providers a source can use (empty: the source has a single built-in backend).
    pub fn available_for(kind: SourceKind) -> &'static [ProviderId] {
        match kind {
            SourceKind::Mail | SourceKind::Calendar => &Self::ALL,
            SourceKind::Arc => &[Self::AgentBridge],
            SourceKind::Github | SourceKind::Ai => &[],
        }
    }

    /// The provider a source uses until one is chosen.
    pub fn default_for(kind: SourceKind) -> Option<ProviderId> {
        Self::available_for(kind).first().copied()
    }

    /// Data arrives by push (ingest) rather than by the app polling.
    pub fn is_push(self) -> bool {
        matches!(self, Self::AgentBridge)
    }
}

impl std::fmt::Display for ProviderId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for ProviderId {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self> {
        match s {
            "agent-bridge" => Ok(Self::AgentBridge),
            "macos-local" => Ok(Self::MacosLocal),
            other => Err(Error::Parse(format!(
                "unknown provider: {other} (expected agent-bridge or macos-local)"
            ))),
        }
    }
}

/// A mail backend selectable per source. Pull providers are polled by the
/// sync scheduler; push providers serve what the agent ingested.
pub trait MailProvider: MailSource {
    fn provider(&self) -> ProviderId;
}

/// A calendar backend selectable per source (see [`MailProvider`]).
pub trait CalendarProvider: CalendarSource {
    fn provider(&self) -> ProviderId;
}

/// Implemented in `crates/github` (`GhCli`, `FixtureGithub`).
pub trait GithubSource: Send + Sync {
    fn pull_requests(&self) -> Result<Vec<PullRequest>>;
    fn issues(&self) -> Result<Vec<Issue>>;
}

/// Context handed to AI jobs.
#[derive(Debug, Clone, Default)]
pub struct AiContext<'a> {
    pub mail: &'a [MailItem],
    pub events: &'a [CalendarEvent],
    pub pull_requests: &'a [PullRequest],
    pub issues: &'a [Issue],
    pub now: Option<Timestamp>,
}

/// What the user asks for in the "Let AI fix it" sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiAction {
    /// "Fix it": take the next step for the item.
    Fix,
    /// "Draft reply": a reply draft (mail).
    DraftReply,
    /// "Summarize".
    Summarize,
    /// "Review": review (pull requests).
    Review,
}

impl AiAction {
    pub const ALL: [AiAction; 4] = [Self::Fix, Self::DraftReply, Self::Summarize, Self::Review];

    /// Display label (UI).
    pub fn label(self) -> &'static str {
        match self {
            Self::Fix => "Fix it",
            Self::DraftReply => "Draft reply",
            Self::Summarize => "Summarize",
            Self::Review => "Review",
        }
    }
}

/// One "Let AI fix it" request: the item, what to do, and the user's extra words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AiTask {
    pub item: ItemRef,
    pub action: AiAction,
    /// Item title (mail subject, event title, PR title).
    pub title: String,
    /// Plain-text context the UI already has (sender, snippet or body, repo, times).
    pub context: String,
    /// Optional instructions from the user ("ton, deadline …").
    pub extra: String,
}

/// Implemented in `crates/ai` (`ClaudeCli`, `FixtureAi`). Every call must be
/// bounded by a timeout and must never block the UI thread.
pub trait AiEngine: Send + Sync {
    /// Priority + one-line reason for each mail item.
    fn prioritize(&self, mail: &[MailItem]) -> Result<Vec<Insight>>;
    /// A reply draft for one mail, given its body.
    fn draft_reply(&self, mail: &MailItem, body: &str) -> Result<String>;
    /// The overview brief for today.
    fn brief(&self, ctx: &AiContext<'_>) -> Result<Brief>;
    /// "Let AI fix it": free-form help with one item; returns English plain text.
    /// Engines that do not support it yet keep this default.
    fn assist(&self, task: &AiTask) -> Result<String> {
        Err(Error::Command(format!(
            "AI action not supported yet: {:?}",
            task.action
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_kind_roundtrip() {
        for k in SourceKind::ALL {
            assert_eq!(k.as_str().parse::<SourceKind>().unwrap(), k);
        }
        assert!("nope".parse::<SourceKind>().is_err());
    }

    #[test]
    fn apply_events_patches_snapshot() {
        let mut s = Snapshot::default();
        s.apply(SyncEvent::Mail(fixtures::mail()));
        assert_eq!(s.mail.len(), fixtures::mail().len());

        let mut st = SourceStatus::off(SourceKind::Mail);
        s.apply(SyncEvent::SourceStatus(st.clone()));
        st.state = SourceState::Ok;
        s.apply(SyncEvent::SourceStatus(st));
        assert_eq!(s.sources.len(), 1);
        assert_eq!(s.sources[0].state, SourceState::Ok);

        let ins = fixtures::insights();
        s.apply(SyncEvent::Insights(ins.clone()));
        s.apply(SyncEvent::Insights(ins.clone()));
        assert_eq!(s.insights.len(), ins.len());
        assert!(s.insight_for(&ins[0].item).is_some());
    }

    #[test]
    fn assist_defaults_to_unsupported() {
        struct Bare;
        impl AiEngine for Bare {
            fn prioritize(&self, _: &[MailItem]) -> Result<Vec<Insight>> {
                Ok(vec![])
            }
            fn draft_reply(&self, _: &MailItem, _: &str) -> Result<String> {
                Ok(String::new())
            }
            fn brief(&self, _: &AiContext<'_>) -> Result<Brief> {
                Ok(fixtures::brief())
            }
        }
        let task = AiTask {
            item: ItemRef::Mail("fixture-mail-1".into()),
            action: AiAction::Summarize,
            title: "t".into(),
            context: String::new(),
            extra: String::new(),
        };
        assert!(Bare.assist(&task).is_err());
        assert_eq!(
            serde_json::to_string(&AiAction::DraftReply).unwrap(),
            r#""draft_reply""#
        );
        assert_eq!(AiAction::DraftReply.label(), "Draft reply");
    }

    #[test]
    fn source_state_from_errors_and_legacy_json() {
        let s = SourceState::from_error(&Error::PermissionDenied {
            permission: Permission::FullDiskAccess,
            binary: "Daily.app".into(),
        });
        assert_eq!(
            serde_json::to_string(&s).unwrap(),
            r#"{"state":"permission_needed","permission":"full_disk_access","binary":"Daily.app"}"#
        );
        assert!(s.needs_action());
        assert_eq!(s.describe(), "needs Full Disk Access for Daily.app");

        let s = SourceState::from_error(&Error::SetupNeeded {
            tool: "mail".into(),
            hint: "open Mail and add an account".into(),
        });
        assert_eq!(s.describe(), "setup needed: open Mail and add an account");
        assert!(matches!(
            SourceState::from_error(&Error::Parse("x".into())),
            SourceState::Error { .. }
        ));

        // Statuses stored before the rename still load.
        let old: SourceState =
            serde_json::from_str(r#"{"state":"needs_permission","permission":"calendar"}"#)
                .unwrap();
        assert_eq!(
            old,
            SourceState::PermissionNeeded {
                permission: Permission::Calendar,
                binary: String::new()
            }
        );
    }

    #[test]
    fn providers() {
        for p in ProviderId::ALL {
            assert_eq!(p.as_str().parse::<ProviderId>().unwrap(), p);
            assert_eq!(serde_json::to_value(p).unwrap(), p.as_str());
        }
        assert!("gmail".parse::<ProviderId>().is_err());
        assert_eq!(
            ProviderId::default_for(SourceKind::Mail),
            Some(ProviderId::AgentBridge)
        );
        assert_eq!(
            ProviderId::default_for(SourceKind::Calendar),
            Some(ProviderId::AgentBridge)
        );
        assert_eq!(ProviderId::default_for(SourceKind::Github), None);
        assert!(ProviderId::AgentBridge.is_push() && !ProviderId::MacosLocal.is_push());
    }

    #[test]
    fn per_item_events_patch_in_place() {
        let mut s = Snapshot::default();
        let mut mail = fixtures::mail();
        s.apply(SyncEvent::Mail(mail.clone()));
        let n = s.mail.len();
        mail[0].subject = "Changed".into();
        let mut fresh = mail[0].clone();
        fresh.id = "new-1".into();
        fresh.received += chrono::Duration::days(1);
        s.apply(SyncEvent::MailUpserted {
            items: vec![mail[0].clone(), fresh],
            new: vec!["new-1".into()],
        });
        assert_eq!(s.mail.len(), n + 1);
        assert_eq!(s.mail[0].id, "new-1", "newest first");
        assert!(s.mail.iter().any(|m| m.subject == "Changed"));
        s.apply(SyncEvent::Removed {
            feed: Feed::Mail,
            ids: vec!["new-1".into()],
        });
        assert_eq!(s.mail.len(), n);
        let j = serde_json::to_value(SyncEvent::Removed {
            feed: Feed::Events,
            ids: vec!["e".into()],
        })
        .unwrap();
        assert_eq!(j["event"], "removed");
        assert_eq!(j["feed"], "events");
    }

    #[test]
    fn sync_event_json_shape() {
        let e = SyncEvent::SetupChanged { complete: true };
        let j = serde_json::to_string(&e).unwrap();
        assert_eq!(j, r#"{"event":"setup_changed","complete":true}"#);
    }
}

#[cfg(test)]
mod reply_guard_tests {
    use super::*;

    fn mail(from: &str, at: DateTime<Utc>) -> MailItem {
        MailItem {
            id: "m".into(),
            thread_id: Some("t".into()),
            from_name: String::new(),
            from_addr: from.into(),
            subject: "s".into(),
            snippet: String::new(),
            received: at,
            unread: false,
            flagged: false,
            needs_reply: false,
            mailbox: "INBOX".into(),
        }
    }

    #[test]
    fn already_replied_check() {
        let t = Utc::now();
        let me = vec!["you@example.invalid".to_owned()];
        let older = t - chrono::Duration::minutes(5);
        let newer = t + chrono::Duration::minutes(5);
        assert_eq!(ReplyGuard::check(None, &me, t), None);
        assert_eq!(
            ReplyGuard::check(Some(&mail("sam@example.invalid", older)), &me, t),
            None
        );
        assert_eq!(
            ReplyGuard::check(Some(&mail(" You@Example.invalid ", older)), &me, t),
            Some(ReplyGuard::RepliedByYou)
        );
        assert_eq!(
            ReplyGuard::check(Some(&mail("sam@example.invalid", newer)), &me, t),
            Some(ReplyGuard::NewerMessage)
        );
        assert_eq!(ReplyGuard::RepliedByYou.label(), "Already replied");
        assert!(
            ProposalActionType::SendMail.replies() && !ProposalActionType::ForwardMail.replies()
        );
    }
}
