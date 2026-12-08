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

pub mod fixtures;
pub mod process;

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
}

impl SourceKind {
    pub const ALL: [SourceKind; 4] = [Self::Mail, Self::Calendar, Self::Github, Self::Ai];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mail => "mail",
            Self::Calendar => "calendar",
            Self::Github => "github",
            Self::Ai => "ai",
        }
    }

    /// English label (first-run screen, CLI).
    pub fn label_en(self) -> &'static str {
        match self {
            Self::Mail => "Mail",
            Self::Calendar => "Calendar",
            Self::Github => "GitHub",
            Self::Ai => "AI",
        }
    }

    /// Swedish label for the UI.
    pub fn label_sv(self) -> &'static str {
        match self {
            Self::Mail => "Mejl",
            Self::Calendar => "Kalender",
            Self::Github => "GitHub",
            Self::Ai => "AI",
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

    /// One plain English line (`daily status`, agents).
    pub fn describe_en(&self) -> String {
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

    /// One plain Swedish line (the UI).
    pub fn describe_sv(&self) -> String {
        match self {
            Self::Off => "av".into(),
            Self::Ok => "klar".into(),
            Self::Syncing => "synkar".into(),
            Self::PermissionNeeded { permission, binary } => {
                let p = match permission {
                    Permission::Calendar => "Kalender-åtkomst",
                    Permission::FullDiskAccess => "Fullständig skivåtkomst",
                    Permission::Automation => "Automatisering",
                };
                if binary.is_empty() {
                    format!("behöver {p}")
                } else {
                    format!("behöver {p} för {binary}")
                }
            }
            Self::SetupNeeded { tool, .. } => match tool.as_str() {
                "gh" => "gh saknas eller är inte inloggat".into(),
                "claude" => "claude saknas eller är inte inloggat".into(),
                "mail" => "Mail har inget konto: öppna Mail och lägg till ett".into(),
                other => format!("{other} behöver ställas in"),
            },
            Self::Error { message } => format!("fel: {message}"),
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
    /// Short Swedish explanation ("Varför").
    pub why: String,
    /// Suggested reply/next step, if the AI produced one.
    pub draft: Option<String>,
    pub created: Timestamp,
}

/// The overview's lead paragraph ("Det här väntar på dig i dag").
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
}

// ---------------------------------------------------------------------------
// Events: background workers -> UI
// ---------------------------------------------------------------------------

/// Sent by background sync workers. The UI applies these to its [`Snapshot`];
/// the worker has already persisted the data to `store` before sending.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum SyncEvent {
    SourceStatus(SourceStatus),
    Mail(Vec<MailItem>),
    Events(Vec<CalendarEvent>),
    PullRequests(Vec<PullRequest>),
    Issues(Vec<Issue>),
    Insights(Vec<Insight>),
    Brief(Brief),
    SetupChanged { complete: bool },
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
        }
    }

    pub fn insight_for(&self, item: &ItemRef) -> Option<&Insight> {
        self.insights.iter().find(|i| &i.item == item)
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

/// What the user asks for in the "Låt AI fixa" sheet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiAction {
    /// "Fixa": take the next step for the item.
    Fix,
    /// "Utkast till svar": a reply draft (mail).
    DraftReply,
    /// "Sammanfatta".
    Summarize,
    /// "Granska": review (pull requests).
    Review,
}

impl AiAction {
    pub const ALL: [AiAction; 4] = [Self::Fix, Self::DraftReply, Self::Summarize, Self::Review];

    /// Swedish label for the UI.
    pub fn label_sv(self) -> &'static str {
        match self {
            Self::Fix => "Fixa",
            Self::DraftReply => "Utkast till svar",
            Self::Summarize => "Sammanfatta",
            Self::Review => "Granska",
        }
    }
}

/// One "Låt AI fixa" request: the item, what to do, and the user's extra words.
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
    /// "Låt AI fixa": free-form help with one item; returns Swedish plain text.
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
        assert_eq!(AiAction::DraftReply.label_sv(), "Utkast till svar");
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
        assert_eq!(s.describe_en(), "needs Full Disk Access for Daily.app");
        assert!(s.describe_sv().contains("Fullständig skivåtkomst"));

        let s = SourceState::from_error(&Error::SetupNeeded {
            tool: "mail".into(),
            hint: "open Mail and add an account".into(),
        });
        assert_eq!(
            s.describe_en(),
            "setup needed: open Mail and add an account"
        );
        assert!(s.describe_sv().contains("öppna Mail"));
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
    fn sync_event_json_shape() {
        let e = SyncEvent::SetupChanged { complete: true };
        let j = serde_json::to_string(&e).unwrap();
        assert_eq!(j, r#"{"event":"setup_changed","complete":true}"#);
    }
}
