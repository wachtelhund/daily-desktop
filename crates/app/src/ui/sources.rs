//! Agent-declared sources and generic evidence items (v0.6.0), as the UI sees
//! them. Nod has no built-in source list: Settings, the top-bar sync label,
//! onboarding and matter chips show only what the agent declared
//! (`nod ingest sources`), and evidence is a generic item (`nod ingest items`)
//! unless the source's kind is `mail` or `calendar`.
//!
//! The JSON types below match the ingest schema (docs, "Agent-declared
//! sources"). Until the store carries the registry, [`declared`] falls back to
//! the sources this install already has (the legacy statuses), which is also
//! what an existing install shows before its agent declares anything.

use super::App;
use chrono::{DateTime, Utc};
use daily_core::matters::{MatterSource, MatterSourceType as T};
use daily_core::{SourceKind, SourceState, SourceStatus};
use serde::Deserialize;

/// Health of a declared source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Ok,
    Error,
    Stale,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::Ok => "ok",
            Status::Error => "error",
            Status::Stale => "stale",
        }
    }
}

/// The fixed icon set (unknown names fall back to [`Icon::Dot`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Mail,
    Calendar,
    Code,
    Ticket,
    Folder,
    Doc,
    Chat,
    People,
    Bolt,
    Dot,
}

impl Icon {
    pub fn parse(s: &str) -> Self {
        match s {
            "mail" => Icon::Mail,
            "calendar" => Icon::Calendar,
            "code" => Icon::Code,
            "ticket" => Icon::Ticket,
            "folder" => Icon::Folder,
            "doc" => Icon::Doc,
            "chat" => Icon::Chat,
            "people" => Icon::People,
            "bolt" => Icon::Bolt,
            _ => Icon::Dot,
        }
    }
}

fn icon_de<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Icon, D::Error> {
    Ok(Option::<String>::deserialize(d)?.map_or(Icon::Dot, |s| Icon::parse(&s)))
}

fn dot() -> Icon {
    Icon::Dot
}

/// One declared source (`sources[]` in `nod ingest sources`).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Declared {
    pub id: String,
    pub label: String,
    pub kind: String,
    #[serde(default = "dot", deserialize_with = "icon_de")]
    pub icon: Icon,
    pub status: Status,
    #[serde(default)]
    pub item_count: u32,
    #[serde(default)]
    pub synced_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
}

impl Declared {
    /// Nod's special evidence views exist only for these kinds.
    pub fn is_mail(&self) -> bool {
        self.kind == "mail"
    }
    pub fn is_calendar(&self) -> bool {
        self.kind == "calendar"
    }
}

/// `nod ingest sources --json` document.
// Parsed by the store wiring when the registry lands (dd-mail); today by
// the fixtures and tests only.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, Deserialize)]
pub struct SourcesDoc {
    pub schema: String,
    #[serde(default)]
    pub mode: Option<String>,
    pub sources: Vec<Declared>,
    #[serde(default)]
    pub deleted: Vec<String>,
}

/// One evidence item (`items[]` in `nod ingest items`); `source_id` comes
/// from the document.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Item {
    #[serde(default)]
    pub source_id: String,
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub subtitle: Option<String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub timestamp: Option<DateTime<Utc>>,
    /// Flat string map, shown as a table in key order.
    #[serde(default)]
    pub fields: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub body: Option<String>,
}

/// `nod ingest items --json` document.
// Parsed by the store wiring when the registry lands (dd-mail); today by
// the fixtures and tests only.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, Deserialize)]
pub struct ItemsDoc {
    pub schema: String,
    pub source_id: String,
    #[serde(default)]
    pub mode: Option<String>,
    pub items: Vec<Item>,
    #[serde(default)]
    pub deleted: Vec<String>,
}

#[cfg_attr(not(test), allow(dead_code))]
impl ItemsDoc {
    /// The items with their `source_id` filled in.
    pub fn into_items(self) -> Vec<Item> {
        let sid = self.source_id;
        self.items
            .into_iter()
            .map(|mut i| {
                i.source_id = sid.clone();
                i
            })
            .collect()
    }
}

/// A matter's evidence ref: `{source_id, id, label?}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ref {
    /// Empty for a url-only ref (legacy `other`, discord, doc).
    pub source_id: String,
    pub id: String,
    pub label: String,
    pub url: Option<String>,
}

/// Legacy `{type, ref, label, url}` refs map to source ids
/// mail / calendar / github / arc; anything else is url-only.
pub fn ref_of(s: &MatterSource) -> Ref {
    let source_id = match s.kind {
        T::Mail | T::Thread => "mail",
        T::Event => "calendar",
        T::Pr | T::Issue => "github",
        T::Arc => "arc",
        T::Discord | T::Doc | T::Other => "",
    };
    Ref {
        source_id: source_id.to_owned(),
        id: s.reference.clone(),
        label: s.label.clone(),
        url: s.url.clone(),
    }
}

/// What an install already has, as declarations (before the agent declares
/// its own): enabled legacy sources only.
pub fn from_legacy(sources: &[SourceStatus]) -> Vec<Declared> {
    sources
        .iter()
        .filter(|s| s.enabled && s.state != SourceState::Off)
        .map(|s| {
            let (id, label, kind, icon) = match s.kind {
                SourceKind::Mail => ("mail", "Mail", "mail", Icon::Mail),
                SourceKind::Calendar => ("calendar", "Calendar", "calendar", Icon::Calendar),
                SourceKind::Github => ("github", "GitHub", "github", Icon::Code),
                SourceKind::Ai => ("ai", "Local AI", "ai", Icon::Bolt),
                SourceKind::Arc => ("arc", "Arc", "projects", Icon::Folder),
            };
            let (status, error) = match &s.state {
                SourceState::Ok | SourceState::Syncing | SourceState::Off => (Status::Ok, None),
                st => (Status::Error, Some(st.describe())),
            };
            Declared {
                id: id.into(),
                label: label.into(),
                kind: kind.into(),
                icon,
                status,
                item_count: s.item_count,
                synced_at: s.last_sync,
                error,
                url: None,
            }
        })
        .collect()
}

/// The sources Nod shows: the agent's declaration, else what this install has.
pub fn declared(app: &App) -> Vec<Declared> {
    match &app.declared {
        Some(d) => d.clone(),
        None => from_legacy(&app.snap.sources),
    }
}

/// A matter's evidence refs, in chip order: its stored sources (legacy refs
/// mapped to source ids) plus any refs attached in the new `{source_id, id}`
/// form (stub until the store carries them).
pub fn refs_of(app: &App, matter_id: &str, sources: &[MatterSource]) -> Vec<Ref> {
    let mut v: Vec<Ref> = sources.iter().map(ref_of).collect();
    v.extend(
        app.extra_refs
            .iter()
            .filter(|(m, _)| m == matter_id)
            .map(|(_, r)| r.clone()),
    );
    v
}

/// The declared source a ref points at.
pub fn source_of(app: &App, r: &Ref) -> Option<Declared> {
    if r.source_id.is_empty() {
        return None;
    }
    declared(app).into_iter().find(|d| d.id == r.source_id)
}

/// A generic evidence item for `r`: an ingested item, else (legacy) a local
/// PR / issue / project record shown generically.
pub fn item(app: &App, r: &Ref) -> Option<Item> {
    if let Some(i) = app
        .items
        .iter()
        .find(|i| i.source_id == r.source_id && i.id == r.id)
    {
        return Some(i.clone());
    }
    legacy_item(app, r)
}

fn legacy_item(app: &App, r: &Ref) -> Option<Item> {
    let s = &app.snap;
    let url = r.url.as_deref();
    let when = |t: DateTime<Utc>| Some(t);
    let mut fields = std::collections::BTreeMap::new();
    let mut put = |k: &str, v: &str| {
        if !v.trim().is_empty() {
            fields.insert(k.to_owned(), v.to_owned());
        }
    };
    let id = r.id.as_str();
    match r.source_id.as_str() {
        "github" => {
            if let Some(p) = s.pull_requests.iter().find(|p| {
                p.id == id
                    || format!("{}#{}", p.repo, p.number) == id
                    || Some(p.url.as_str()) == url
            }) {
                put("Repository", &p.repo);
                put("Number", &p.number.to_string());
                put("Author", &p.author);
                return Some(Item {
                    source_id: r.source_id.clone(),
                    id: r.id.clone(),
                    title: p.title.clone(),
                    subtitle: Some(format!("{}#{}", p.repo, p.number)),
                    url: Some(p.url.clone()),
                    timestamp: when(p.updated),
                    fields,
                    body: None,
                });
            }
            let x = s.issues.iter().find(|x| {
                x.id == id
                    || format!("{}#{}", x.repo, x.number) == id
                    || Some(x.url.as_str()) == url
            })?;
            put("Repository", &x.repo);
            put("Number", &x.number.to_string());
            put("Labels", &x.labels.join(", "));
            Some(Item {
                source_id: r.source_id.clone(),
                id: r.id.clone(),
                title: x.title.clone(),
                subtitle: Some(format!("{}#{}", x.repo, x.number)),
                url: Some(x.url.clone()),
                timestamp: when(x.updated),
                fields,
                body: None,
            })
        }
        "arc" => {
            let a = s
                .arc
                .iter()
                .find(|a| a.id == id || Some(a.url.as_str()) == url)?;
            let o = |v: &Option<String>| v.clone().unwrap_or_default();
            put("Status", &o(&a.status));
            put("Phase", &o(&a.phase));
            put("Next step", &o(&a.next_step));
            put("Owner", &o(&a.owner));
            Some(Item {
                source_id: r.source_id.clone(),
                id: r.id.clone(),
                title: a.name.clone(),
                subtitle: None,
                url: Some(a.url.clone()),
                timestamp: None,
                fields,
                body: None,
            })
        }
        _ => None,
    }
}

/// Fabricated example declarations and items (demo, snapshots, tests):
/// neutral names only.
#[cfg(test)]
pub mod fixtures {
    use super::*;

    pub fn sources() -> Vec<Declared> {
        let d: SourcesDoc = serde_json::from_str(include_str!("../../fixtures/sources.json"))
            .expect("fixtures/sources.json");
        d.sources
    }

    pub fn items() -> Vec<Item> {
        let d: ItemsDoc = serde_json::from_str(include_str!("../../fixtures/items.json"))
            .expect("fixtures/items.json");
        d.into_items()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readme_examples_parse() {
        let s: SourcesDoc = serde_json::from_str(
            r#"{"schema":"v1","source":"agent","mode":"replace","sources":[
              {"id":"mail","label":"Mail","kind":"mail","icon":"mail","status":"ok","item_count":72,
               "synced_at":"2026-12-09T08:00:00Z"},
              {"id":"tracker","label":"Tracker","kind":"tickets","icon":"sparkles","status":"error",
               "item_count":0,"synced_at":"2026-12-09T07:00:00Z","error":"Token expired",
               "url":"https://tracker.example.invalid/org"}
             ],"deleted":[]}"#,
        )
        .unwrap();
        assert_eq!(
            (s.schema.as_str(), s.mode.as_deref()),
            ("v1", Some("replace"))
        );
        assert!(s.deleted.is_empty());
        assert_eq!(s.sources.len(), 2);
        assert!(s.sources[0].is_mail());
        assert_eq!(
            s.sources[1].icon,
            Icon::Dot,
            "unknown icon falls back to dot"
        );
        assert_eq!(s.sources[1].status, Status::Error);
        let i: ItemsDoc = serde_json::from_str(
            r#"{"schema":"v1","source_id":"tracker","mode":"merge","items":[
              {"id":"T-123","title":"Fix meter rounding","subtitle":"Board · Active",
               "url":"https://tracker.example.invalid/t/123","timestamp":"2026-12-09T07:40:00Z",
               "fields":{"State":"Active","Author":"Example Person"},"body":"plain text"}
             ],"deleted":[]}"#,
        )
        .unwrap();
        assert_eq!(
            (i.schema.as_str(), i.mode.as_deref()),
            ("v1", Some("merge"))
        );
        assert!(i.deleted.is_empty());
        let items = i.into_items();
        assert_eq!(items[0].source_id, "tracker");
        assert_eq!(items[0].fields.len(), 2);
    }

    #[test]
    fn fixtures_parse_and_stay_neutral() {
        let s = fixtures::sources();
        assert_eq!(s.len(), 3);
        assert!(
            s.iter()
                .any(|d| d.status == Status::Error && d.error.is_some())
        );
        assert!(!fixtures::items().is_empty());
        let raw = [
            include_str!("../../fixtures/sources.json"),
            include_str!("../../fixtures/items.json"),
        ]
        .concat()
        .to_lowercase();
        let words: Vec<&str> = raw.split(|c: char| !c.is_ascii_alphanumeric()).collect();
        for word in ["sourceful", "arc", "github"] {
            assert!(!words.contains(&word), "fixture mentions {word}");
        }
    }

    #[test]
    fn legacy_refs_map_to_source_ids() {
        let r = |kind| {
            ref_of(&MatterSource {
                kind,
                reference: "x".into(),
                label: "l".into(),
                url: None,
            })
            .source_id
        };
        assert_eq!(r(T::Thread), "mail");
        assert_eq!(r(T::Event), "calendar");
        assert_eq!(r(T::Issue), "github");
        assert_eq!(r(T::Arc), "arc");
        assert_eq!(r(T::Other), "");
    }

    #[test]
    fn legacy_statuses_show_only_enabled_sources() {
        let mut v = vec![
            SourceStatus::off(SourceKind::Mail),
            SourceStatus::off(SourceKind::Arc),
        ];
        v[0].enabled = true;
        v[0].state = SourceState::Ok;
        let d = from_legacy(&v);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].id, "mail");
    }
}
