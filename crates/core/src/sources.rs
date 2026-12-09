//! Agent-declared sources and generic evidence items (Nod >= 0.6.0).
//!
//! Nod has no built-in source list. The user's agent declares which sources exist
//! (`nod ingest sources`) and pushes evidence items for them (`nod ingest items`). Settings and
//! matter chips show only declared sources. Nod special-cases only the kinds `mail` and
//! `calendar` (their own evidence views); every other kind is rendered generically.
//!
//! Backward compatibility:
//! - `nod ingest mail|calendar|arc` are adapters into the sources `mail`, `calendar`, `arc`
//!   and declare that source if it is not declared yet ([`DeclOrigin::Adapter`]);
//! - an install from before 0.6.0 keeps showing its current sources, derived from its local
//!   source statuses ([`DeclOrigin::Legacy`]), until the agent declares sources;
//! - legacy matter refs `{type, ref, label, url}` map to source ids with [`legacy_source_id`].

use crate::matters::MatterSourceType;
use crate::{SourceKind, SourceState, SourceStatus, Timestamp};
use serde::{Deserialize, Serialize};

pub const MAX_SOURCE_ID: usize = 40;
pub const MAX_SOURCE_LABEL: usize = 40;
pub const MAX_SOURCE_KIND: usize = 40;
pub const MAX_SOURCE_ERROR: usize = 300;
pub const MAX_ITEM_ID: usize = 200;
pub const MAX_ITEM_TITLE: usize = 300;
pub const MAX_ITEM_SUBTITLE: usize = 300;
pub const MAX_ITEM_FIELDS: usize = 20;
pub const MAX_FIELD_KEY: usize = 60;
pub const MAX_FIELD_VALUE: usize = 500;
pub const MAX_ITEM_BODY: usize = 20_000;

/// Source ids: `[a-z0-9._-]{1,40}`.
pub fn valid_source_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_SOURCE_ID
        && id.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        })
}

/// The fixed icon set. Unknown names become [`SourceIcon::Dot`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceIcon {
    Mail,
    Calendar,
    Code,
    Ticket,
    Folder,
    Doc,
    Chat,
    People,
    Bolt,
    #[default]
    Dot,
}

impl SourceIcon {
    pub const ALL: [SourceIcon; 10] = [
        Self::Mail,
        Self::Calendar,
        Self::Code,
        Self::Ticket,
        Self::Folder,
        Self::Doc,
        Self::Chat,
        Self::People,
        Self::Bolt,
        Self::Dot,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Mail => "mail",
            Self::Calendar => "calendar",
            Self::Code => "code",
            Self::Ticket => "ticket",
            Self::Folder => "folder",
            Self::Doc => "doc",
            Self::Chat => "chat",
            Self::People => "people",
            Self::Bolt => "bolt",
            Self::Dot => "dot",
        }
    }

    /// Lenient: unknown names map to [`SourceIcon::Dot`].
    pub fn parse(s: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|i| i.as_str() == s)
            .unwrap_or(Self::Dot)
    }
}

/// A declared source's health.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeclStatus {
    #[default]
    Ok,
    Error,
    Stale,
}

/// Who declared a source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeclOrigin {
    /// `nod ingest sources`: the agent's declaration wins over everything else.
    #[default]
    Agent,
    /// Declared on first use by `nod ingest mail|calendar|arc` or a local sync of that source.
    Adapter,
    /// Derived from a pre-0.6.0 install's local source statuses; never stored.
    Legacy,
}

/// One source in the registry (Settings > Sources, matter chips).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeclaredSource {
    pub id: String,
    pub label: String,
    /// Free text; Nod special-cases only `mail` and `calendar`.
    pub kind: String,
    #[serde(default)]
    pub icon: SourceIcon,
    #[serde(default)]
    pub status: DeclStatus,
    #[serde(default)]
    pub item_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub synced_at: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default)]
    pub origin: DeclOrigin,
    /// Display order (the agent's list order).
    #[serde(default)]
    pub order: u32,
}

/// The built-in source an adapter feeds: `(id, label, kind, icon)`. `None` for AI, which is
/// not an evidence source.
pub fn adapter_source(
    kind: SourceKind,
) -> Option<(&'static str, &'static str, &'static str, SourceIcon)> {
    match kind {
        SourceKind::Mail => Some(("mail", "Mail", "mail", SourceIcon::Mail)),
        SourceKind::Calendar => Some(("calendar", "Calendar", "calendar", SourceIcon::Calendar)),
        SourceKind::Arc => Some(("arc", "Arc", "projects", SourceIcon::Folder)),
        SourceKind::Github => Some(("github", "GitHub", "github", SourceIcon::Code)),
        SourceKind::Ai => None,
    }
}

impl DeclaredSource {
    /// A fresh declaration for a built-in source (see [`adapter_source`]).
    pub fn for_kind(kind: SourceKind, origin: DeclOrigin) -> Option<Self> {
        let (id, label, k, icon) = adapter_source(kind)?;
        Some(Self {
            id: id.into(),
            label: label.into(),
            kind: k.into(),
            icon,
            status: DeclStatus::Ok,
            item_count: 0,
            synced_at: None,
            error: None,
            url: None,
            origin,
            order: 0,
        })
    }

    /// Copy health and counts from a local source status (local syncs and adapters).
    /// `Off` and `Syncing` leave the status as it is.
    pub fn absorb(&mut self, s: &SourceStatus) {
        self.item_count = s.item_count;
        if s.last_sync.is_some() {
            self.synced_at = s.last_sync;
        }
        match &s.state {
            SourceState::Ok => {
                self.status = DeclStatus::Ok;
                self.error = None;
            }
            SourceState::Error { message } => {
                self.status = DeclStatus::Error;
                self.error = Some(cut(message, MAX_SOURCE_ERROR));
            }
            SourceState::PermissionNeeded { permission, .. } => {
                self.status = DeclStatus::Error;
                self.error = Some(format!("Needs the {permission} permission"));
            }
            SourceState::SetupNeeded { hint, .. } => {
                self.status = DeclStatus::Error;
                self.error = Some(cut(hint, MAX_SOURCE_ERROR));
            }
            SourceState::Off | SourceState::Syncing => {}
        }
    }

    /// Nod has a special evidence view for this kind.
    pub fn is_mail(&self) -> bool {
        self.kind == "mail"
    }

    pub fn is_calendar(&self) -> bool {
        self.kind == "calendar"
    }
}

fn cut(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// One labelled value in an evidence item's fields table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceField {
    pub key: String,
    pub value: String,
}

/// A generic evidence item of a declared source (`nod ingest items`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EvidenceItem {
    pub source_id: String,
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<Timestamp>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<EvidenceField>,
    /// Plain text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
}

/// Store key of an evidence item: `source_id:id` (source ids never contain `:`).
pub fn evidence_key(source_id: &str, id: &str) -> String {
    format!("{source_id}:{id}")
}

impl EvidenceItem {
    pub fn key(&self) -> String {
        evidence_key(&self.source_id, &self.id)
    }
}

/// Legacy matter ref type -> source id: mail|thread -> mail, event -> calendar,
/// pr|issue -> github, arc -> arc; anything else is a url-only chip (`None`).
pub fn legacy_source_id(t: MatterSourceType) -> Option<&'static str> {
    match t {
        MatterSourceType::Mail | MatterSourceType::Thread => Some("mail"),
        MatterSourceType::Event => Some("calendar"),
        MatterSourceType::Pr | MatterSourceType::Issue => Some("github"),
        MatterSourceType::Arc => Some("arc"),
        MatterSourceType::Discord | MatterSourceType::Doc | MatterSourceType::Other => None,
    }
}

/// The ref type shown for a new-style `{source_id, id}` ref (keeps chip glyphs and the
/// mail/calendar evidence views working). Other sources are [`MatterSourceType::Other`].
pub fn ref_type_for(source_id: &str, source_kind: Option<&str>) -> MatterSourceType {
    if source_id == "arc" {
        return MatterSourceType::Arc;
    }
    match source_kind.unwrap_or(source_id) {
        "mail" => MatterSourceType::Mail,
        "calendar" => MatterSourceType::Event,
        _ => MatterSourceType::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Permission;

    #[test]
    fn ids_and_icons() {
        assert!(valid_source_id("azdo"));
        assert!(valid_source_id("a.b_c-9"));
        assert!(!valid_source_id(""));
        assert!(!valid_source_id("Azdo"));
        assert!(!valid_source_id("a:b"));
        assert!(!valid_source_id(&"x".repeat(41)));
        assert_eq!(SourceIcon::parse("ticket"), SourceIcon::Ticket);
        assert_eq!(SourceIcon::parse("rocket"), SourceIcon::Dot);
        let j = serde_json::to_string(&SourceIcon::People).unwrap();
        assert_eq!(j, "\"people\"");
    }

    #[test]
    fn legacy_refs_map_to_source_ids() {
        use MatterSourceType as T;
        assert_eq!(legacy_source_id(T::Thread), Some("mail"));
        assert_eq!(legacy_source_id(T::Event), Some("calendar"));
        assert_eq!(legacy_source_id(T::Issue), Some("github"));
        assert_eq!(legacy_source_id(T::Arc), Some("arc"));
        assert_eq!(legacy_source_id(T::Doc), None);
        assert_eq!(ref_type_for("mail", Some("mail")), T::Mail);
        assert_eq!(ref_type_for("work-cal", Some("calendar")), T::Event);
        assert_eq!(ref_type_for("arc", Some("projects")), T::Arc);
        assert_eq!(ref_type_for("azdo", Some("azure-devops")), T::Other);
    }

    #[test]
    fn absorbs_local_status() {
        let mut d = DeclaredSource::for_kind(SourceKind::Mail, DeclOrigin::Adapter).unwrap();
        let mut s = SourceStatus::off(SourceKind::Mail);
        s.enabled = true;
        s.item_count = 7;
        s.state = SourceState::PermissionNeeded {
            permission: Permission::FullDiskAccess,
            binary: String::new(),
        };
        d.absorb(&s);
        assert_eq!(d.status, DeclStatus::Error);
        assert_eq!(d.item_count, 7);
        assert!(d.error.as_deref().unwrap().contains("Full Disk Access"));
        s.state = SourceState::Ok;
        d.absorb(&s);
        assert_eq!((d.status, d.error.clone()), (DeclStatus::Ok, None));
        assert!(DeclaredSource::for_kind(SourceKind::Ai, DeclOrigin::Adapter).is_none());
    }

    #[test]
    fn declared_source_json_defaults() {
        let d: DeclaredSource =
            serde_json::from_str(r#"{"id":"x","label":"X","kind":"notes"}"#).unwrap();
        assert_eq!(
            (d.icon, d.status, d.origin),
            (SourceIcon::Dot, DeclStatus::Ok, DeclOrigin::Agent)
        );
        assert_eq!(evidence_key("azdo", "PR-1"), "azdo:PR-1");
    }
}
