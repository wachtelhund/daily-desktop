//! Agent-declared sources and generic evidence items (v0.6.0), as the UI sees
//! them. Nod has no built-in source list: Settings, the top-bar sync label,
//! onboarding and matter chips show only what the agent declared
//! (`nod ingest sources`), and evidence is a generic item (`nod ingest items`)
//! unless the source's kind is `mail` or `calendar`.
//!
//! The registry lives in the store (`daily_core::sources`): the snapshot
//! carries the declared list (before the agent declares, the store derives it
//! from this install's enabled local sources) and the generic items the loaded
//! matters cite.

use super::App;
use chrono::{DateTime, Utc};
use daily_core::matters::MatterSource;
pub use daily_core::sources::{
    DeclStatus as Status, DeclaredSource as Declared, EvidenceField, EvidenceItem as Item,
    SourceIcon as Icon,
};

pub fn status_label(s: Status) -> &'static str {
    match s {
        Status::Ok => "ok",
        Status::Error => "error",
        Status::Stale => "stale",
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

/// A stored ref as a chip: new-form refs carry their `source_id`, legacy
/// `{type, ref}` refs map to mail / calendar / github / arc
/// (`daily_core::sources::legacy_source_id`); anything else is url-only.
pub fn ref_of(s: &MatterSource) -> Ref {
    Ref {
        source_id: s.source_id().unwrap_or_default().to_owned(),
        id: s.reference.clone(),
        label: s.label.clone(),
        url: s.url.clone(),
    }
}

/// The sources Nod shows, in the agent's order.
pub fn declared(app: &App) -> &[Declared] {
    &app.snap.declared
}

/// A matter's evidence refs, in chip order.
pub fn refs_of(sources: &[MatterSource]) -> Vec<Ref> {
    sources.iter().map(ref_of).collect()
}

/// The declared source a ref points at.
pub fn source_of<'a>(app: &'a App, r: &Ref) -> Option<&'a Declared> {
    if r.source_id.is_empty() {
        return None;
    }
    app.snap.declared_source(&r.source_id)
}

/// A generic evidence item for `r`: an ingested item, else (legacy) a local
/// PR / issue / project record shown generically.
pub fn item(app: &App, r: &Ref) -> Option<Item> {
    if let Some(i) = app
        .snap
        .evidence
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
    let mut fields = Vec::new();
    let mut put = |k: &str, v: &str| {
        if !v.trim().is_empty() {
            fields.push(EvidenceField {
                key: k.to_owned(),
                value: v.to_owned(),
            });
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
/// neutral names only, parsed by the real ingest validation.
#[cfg(test)]
pub mod fixtures {
    use super::*;
    use daily_agentlink::ingest::sources::{parse_items, parse_sources};

    fn json(s: &str) -> serde_json::Value {
        serde_json::from_str(s).expect("fixture json")
    }

    pub fn sources() -> Vec<Declared> {
        let mut v = parse_sources(&json(include_str!("../../fixtures/sources.json")))
            .expect("fixtures/sources.json")
            .sources;
        for (i, d) in v.iter_mut().enumerate() {
            d.order = i as u32;
        }
        v
    }

    pub fn items() -> Vec<Item> {
        parse_items(&json(include_str!("../../fixtures/items.json")))
            .expect("fixtures/items.json")
            .items
    }

    /// A new-form ref to the fixture tracker item.
    pub fn tracker_ref() -> MatterSource {
        MatterSource {
            kind: daily_core::sources::ref_type_for("tracker", Some("tickets")),
            reference: "T-123".into(),
            label: "T-123 Meter rounding".into(),
            url: None,
            source_id: Some("tracker".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use daily_core::matters::MatterSourceType as T;

    #[test]
    fn fixtures_parse_and_stay_neutral() {
        let s = fixtures::sources();
        assert_eq!(s.len(), 3);
        assert!(
            s.iter()
                .any(|d| d.status == Status::Error && d.error.is_some())
        );
        let items = fixtures::items();
        assert_eq!(items[0].source_id, "tracker");
        assert_eq!(items[0].fields.len(), 4);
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
    fn refs_map_to_source_ids() {
        let r = |kind| {
            ref_of(&MatterSource {
                kind,
                reference: "x".into(),
                label: "l".into(),
                url: None,
                source_id: None,
            })
            .source_id
        };
        assert_eq!(r(T::Thread), "mail");
        assert_eq!(r(T::Event), "calendar");
        assert_eq!(r(T::Issue), "github");
        assert_eq!(r(T::Arc), "arc");
        assert_eq!(r(T::Other), "");
        assert_eq!(ref_of(&fixtures::tracker_ref()).source_id, "tracker");
    }
}
