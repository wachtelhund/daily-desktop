//! `nod ingest sources` and `nod ingest items` (schema `v1`, Nod >= 0.6.0): the agent declares
//! which sources exist and pushes generic evidence items for them. Pure validation; see
//! `daily_core::sources` for the model.
//!
//! ```json
//! {"schema":"v1","source":"agent","mode":"replace","sources":[
//!   {"id":"tracker","label":"Tracker","kind":"issue-tracker","icon":"ticket","status":"ok",
//!    "item_count":12,"synced_at":"2026-12-09T08:00:00Z"}],"deleted":[]}
//! {"schema":"v1","source_id":"tracker","mode":"merge","items":[
//!   {"id":"T-1","title":"Example task","subtitle":"Open","url":"https://tracker.example.invalid/T-1",
//!    "timestamp":"2026-12-09T07:40:00Z","fields":{"State":"Open"},"body":"plain text"}],
//!  "deleted":[]}
//! ```

use super::{Errs, IngestError, Mode, SCHEMA, check_link, check_source, one_line};
use chrono::{DateTime, Utc};
use daily_core::sources::{
    DeclOrigin, DeclStatus, DeclaredSource, EvidenceField, EvidenceItem, MAX_FIELD_KEY,
    MAX_FIELD_VALUE, MAX_ITEM_BODY, MAX_ITEM_FIELDS, MAX_ITEM_ID, MAX_ITEM_SUBTITLE,
    MAX_ITEM_TITLE, MAX_SOURCE_ERROR, MAX_SOURCE_KIND, MAX_SOURCE_LABEL, SourceIcon,
    valid_source_id,
};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::HashSet;

/// At most this many declared sources.
pub const MAX_SOURCES: usize = 100;
/// At most this many evidence items per push.
pub const MAX_EVIDENCE_ITEMS: usize = 5_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourcesEnvelope {
    schema: Option<String>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    mode: Mode,
    #[serde(default)]
    sources: Vec<Value>,
    #[serde(default)]
    deleted: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SourceV1 {
    id: String,
    label: String,
    kind: String,
    #[serde(default)]
    icon: Option<String>,
    #[serde(default)]
    status: Option<DeclStatus>,
    #[serde(default)]
    item_count: Option<u64>,
    #[serde(default)]
    synced_at: Option<String>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    url: Option<String>,
}

/// A validated `nod ingest sources` payload.
#[derive(Debug, Clone, PartialEq)]
pub struct SourcesBatch {
    pub source: Option<String>,
    pub mode: Mode,
    pub sources: Vec<DeclaredSource>,
    pub deleted: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ItemsEnvelope {
    schema: Option<String>,
    source_id: Option<String>,
    #[serde(default)]
    mode: Mode,
    #[serde(default)]
    items: Vec<Value>,
    #[serde(default)]
    deleted: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ItemV1 {
    id: String,
    title: String,
    #[serde(default)]
    subtitle: Option<String>,
    #[serde(default)]
    url: Option<String>,
    #[serde(default)]
    timestamp: Option<String>,
    #[serde(default)]
    fields: Map<String, Value>,
    #[serde(default)]
    body: Option<String>,
}

/// A validated `nod ingest items` payload (one source).
#[derive(Debug, Clone, PartialEq)]
pub struct ItemsBatch {
    pub source_id: String,
    pub mode: Mode,
    pub items: Vec<EvidenceItem>,
    /// Item ids (not keys).
    pub deleted: Vec<String>,
    pub warnings: Vec<String>,
}

fn schema(e: &mut Errs, s: Option<&str>) {
    match s {
        Some(SCHEMA) => {}
        Some(other) => e.push(
            "schema",
            format!("unsupported version {other:?}; this Nod speaks \"{SCHEMA}\""),
        ),
        None => e.push("schema", format!("missing; set \"schema\": \"{SCHEMA}\"")),
    }
}

fn envelope<T: serde::de::DeserializeOwned>(v: &Value) -> Result<T, IngestError> {
    let mut e = Errs(Vec::new());
    if !v.is_object() {
        e.push("$", "expected a JSON object");
        return Err(IngestError { errors: e.0 });
    }
    serde_json::from_value(v.clone()).map_err(|err| {
        e.push("$", err);
        IngestError { errors: e.0 }
    })
}

fn time(e: &mut Errs, path: &str, s: Option<&str>) -> Option<DateTime<Utc>> {
    let s = s?;
    match DateTime::parse_from_rfc3339(s) {
        Ok(t) => Some(t.with_timezone(&Utc)),
        Err(_) => {
            e.push(path, format!("{s:?} is not an RFC 3339 timestamp"));
            None
        }
    }
}

/// One-line text, required or not, at most `max` characters.
fn text(e: &mut Errs, path: &str, s: &str, max: usize, required: bool) -> String {
    let t = one_line(s);
    if required && t.is_empty() {
        e.push(path, "must not be empty");
    } else if t.chars().count() > max {
        e.push(path, format!("longer than {max} characters"));
    }
    t
}

fn check_source_id(e: &mut Errs, path: &str, id: &str) {
    if !valid_source_id(id) {
        e.push(
            path,
            format!("{id:?} is not a source id: use 1-40 of a-z 0-9 . _ -"),
        );
    }
}

/// Validate `nod ingest sources`.
pub fn parse_sources(v: &Value) -> Result<SourcesBatch, IngestError> {
    let env: SourcesEnvelope = envelope(v)?;
    let mut e = Errs(Vec::new());
    schema(&mut e, env.schema.as_deref());
    check_source(&mut e, &env.source);
    if env.sources.len() > MAX_SOURCES {
        e.push("sources", format!("at most {MAX_SOURCES} sources"));
    }
    let mut warnings = Vec::new();
    let mut ids = HashSet::new();
    let mut sources = Vec::with_capacity(env.sources.len().min(MAX_SOURCES));
    for (i, raw) in env.sources.into_iter().enumerate().take(MAX_SOURCES) {
        let p = |f: &str| format!("sources[{i}].{f}");
        let s: SourceV1 = match serde_json::from_value(raw) {
            Ok(s) => s,
            Err(err) => {
                e.push(format!("sources[{i}]"), err);
                continue;
            }
        };
        check_source_id(&mut e, &p("id"), &s.id);
        if !ids.insert(s.id.clone()) {
            e.push(p("id"), format!("duplicate id {:?}", s.id));
        }
        let label = text(&mut e, &p("label"), &s.label, MAX_SOURCE_LABEL, true);
        let kind = text(&mut e, &p("kind"), &s.kind, MAX_SOURCE_KIND, true);
        let icon = match s.icon.as_deref() {
            None => SourceIcon::Dot,
            Some(name) => {
                let icon = SourceIcon::parse(name);
                if icon.as_str() != name {
                    warnings.push(format!(
                        "{}: unknown icon {name:?}; using \"dot\"",
                        p("icon")
                    ));
                }
                icon
            }
        };
        let status = s.status.unwrap_or_default();
        let error = s
            .error
            .map(|m| text(&mut e, &p("error"), &m, MAX_SOURCE_ERROR, false))
            .filter(|m| !m.is_empty());
        if status == DeclStatus::Error && error.is_none() {
            warnings.push(format!(
                "{}: status error without an error message",
                p("status")
            ));
        }
        check_link(&mut e, &p("url"), &s.url);
        let item_count = match s.item_count {
            None => 0,
            Some(n) => u32::try_from(n).unwrap_or_else(|_| {
                e.push(p("item_count"), "too large");
                0
            }),
        };
        sources.push(DeclaredSource {
            synced_at: time(&mut e, &p("synced_at"), s.synced_at.as_deref()),
            id: s.id,
            label,
            kind,
            icon,
            status,
            item_count,
            error,
            url: s.url,
            origin: DeclOrigin::Agent,
            order: i as u32,
        });
    }
    let mut deleted = Vec::new();
    for (i, id) in env.deleted.into_iter().enumerate() {
        check_source_id(&mut e, &format!("deleted[{i}]"), &id);
        if ids.contains(&id) {
            e.push(
                format!("deleted[{i}]"),
                format!("{id:?} is both declared and deleted"),
            );
        }
        if !deleted.contains(&id) {
            deleted.push(id);
        }
    }
    if env.mode == Mode::Replace && !deleted.is_empty() {
        warnings.push("deleted is ignored with mode replace (the list is the full set)".into());
    }
    e.finish()?;
    Ok(SourcesBatch {
        source: env.source,
        mode: env.mode,
        sources,
        deleted,
        warnings,
    })
}

/// Validate `nod ingest items`. Whether `source_id` is declared is the app's check.
pub fn parse_items(v: &Value) -> Result<ItemsBatch, IngestError> {
    let env: ItemsEnvelope = envelope(v)?;
    let mut e = Errs(Vec::new());
    schema(&mut e, env.schema.as_deref());
    let source_id = env.source_id.unwrap_or_default();
    if source_id.is_empty() {
        e.push(
            "source_id",
            "required: the declared source these items belong to",
        );
    } else {
        check_source_id(&mut e, "source_id", &source_id);
    }
    if env.items.len() > MAX_EVIDENCE_ITEMS {
        e.push(
            "items",
            format!("at most {MAX_EVIDENCE_ITEMS} items per push"),
        );
    }
    let mut warnings = Vec::new();
    let mut ids = HashSet::new();
    let mut items = Vec::with_capacity(env.items.len().min(MAX_EVIDENCE_ITEMS));
    for (i, raw) in env.items.into_iter().enumerate().take(MAX_EVIDENCE_ITEMS) {
        let p = |f: &str| format!("items[{i}].{f}");
        let it: ItemV1 = match serde_json::from_value(raw) {
            Ok(it) => it,
            Err(err) => {
                e.push(format!("items[{i}]"), err);
                continue;
            }
        };
        if it.id.trim().is_empty() || it.id.chars().count() > MAX_ITEM_ID {
            e.push(p("id"), format!("must be 1-{MAX_ITEM_ID} characters"));
        } else if it.id.chars().any(char::is_control) {
            e.push(p("id"), "contains control characters");
        } else if !ids.insert(it.id.clone()) {
            e.push(p("id"), format!("duplicate id {:?} in this batch", it.id));
        }
        let title = text(&mut e, &p("title"), &it.title, MAX_ITEM_TITLE, true);
        let subtitle = it
            .subtitle
            .map(|s| text(&mut e, &p("subtitle"), &s, MAX_ITEM_SUBTITLE, false))
            .filter(|s| !s.is_empty());
        check_link(&mut e, &p("url"), &it.url);
        if it.fields.len() > MAX_ITEM_FIELDS {
            e.push(p("fields"), format!("at most {MAX_ITEM_FIELDS} entries"));
        }
        let mut fields = Vec::with_capacity(it.fields.len().min(MAX_ITEM_FIELDS));
        for (k, val) in it.fields.into_iter().take(MAX_ITEM_FIELDS) {
            let q = p(&format!("fields.{k}"));
            let key = one_line(&k);
            if key.is_empty() || key.chars().count() > MAX_FIELD_KEY {
                e.push(&q, format!("names are 1-{MAX_FIELD_KEY} characters"));
            }
            let Value::String(val) = val else {
                e.push(&q, "must be a string");
                continue;
            };
            let value = text(&mut e, &q, &val, MAX_FIELD_VALUE, false);
            fields.push(EvidenceField { key, value });
        }
        let body = it.body.filter(|b| !b.trim().is_empty()).map(|b| {
            if b.chars().count() > MAX_ITEM_BODY {
                warnings.push(format!("{}: cut to {MAX_ITEM_BODY} characters", p("body")));
                b.chars().take(MAX_ITEM_BODY).collect()
            } else {
                b
            }
        });
        items.push(EvidenceItem {
            source_id: source_id.clone(),
            timestamp: time(&mut e, &p("timestamp"), it.timestamp.as_deref()),
            id: it.id,
            title,
            subtitle,
            url: it.url,
            fields,
            body,
        });
    }
    let mut deleted = Vec::new();
    for (i, id) in env.deleted.into_iter().enumerate() {
        if id.trim().is_empty() || id.chars().count() > MAX_ITEM_ID {
            e.push(format!("deleted[{i}]"), "invalid id");
        } else if ids.contains(&id) {
            e.push(
                format!("deleted[{i}]"),
                format!("{id:?} is both in items and deleted"),
            );
        } else if !deleted.contains(&id) {
            deleted.push(id);
        }
    }
    e.finish()?;
    Ok(ItemsBatch {
        source_id,
        mode: env.mode,
        items,
        deleted,
        warnings,
    })
}

/// Fabricated example payloads (docs and tests).
pub fn sample_sources() -> Value {
    serde_json::json!({
        "schema": "v1", "source": "agent", "mode": "replace",
        "sources": [
            {"id": "mail", "label": "Mail", "kind": "mail", "icon": "mail", "status": "ok",
             "item_count": 72, "synced_at": "2026-12-09T08:00:00Z"},
            {"id": "tracker", "label": "Tracker", "kind": "issue-tracker", "icon": "ticket",
             "status": "error", "item_count": 0, "synced_at": "2026-12-09T07:00:00Z",
             "error": "Token expired", "url": "https://tracker.example.invalid/team"}
        ],
        "deleted": []
    })
}

pub fn sample_items() -> Value {
    serde_json::json!({
        "schema": "v1", "source_id": "tracker", "mode": "merge",
        "items": [
            {"id": "T-123", "title": "Fix meter rounding", "subtitle": "Open · Example team",
             "url": "https://tracker.example.invalid/T-123", "timestamp": "2026-12-09T07:40:00Z",
             "fields": {"State": "Open", "Owner": "Example Person"}, "body": "Plain text, optional."}
        ],
        "deleted": []
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn errs(v: &Value, f: fn(&Value) -> Result<(), IngestError>) -> String {
        f(v).unwrap_err().errors.join("\n")
    }

    fn sources_err(v: &Value) -> Result<(), IngestError> {
        parse_sources(v).map(|_| ())
    }

    fn items_err(v: &Value) -> Result<(), IngestError> {
        parse_items(v).map(|_| ())
    }

    #[test]
    fn sample_sources_parse() {
        let b = parse_sources(&sample_sources()).unwrap();
        assert_eq!(b.mode, Mode::Replace);
        assert_eq!(b.sources.len(), 2);
        let t = &b.sources[1];
        assert_eq!(
            (t.id.as_str(), t.icon, t.status),
            ("tracker", SourceIcon::Ticket, DeclStatus::Error)
        );
        assert_eq!(t.error.as_deref(), Some("Token expired"));
        assert_eq!(t.order, 1);
        assert_eq!(
            t.synced_at.unwrap().to_rfc3339(),
            "2026-12-09T07:00:00+00:00"
        );
        assert!(b.warnings.is_empty());
    }

    #[test]
    fn sources_validation() {
        let mut v = sample_sources();
        v["sources"][0]["id"] = json!("Bad Id");
        v["sources"][1]["label"] = json!("x".repeat(41));
        v["sources"][1]["url"] = json!("http://tracker.example.invalid/");
        v["sources"][1]["synced_at"] = json!("yesterday");
        let e = errs(&v, sources_err);
        for want in [
            "sources[0].id",
            "sources[1].label",
            "sources[1].url",
            "sources[1].synced_at",
        ] {
            assert!(e.contains(want), "{want} in {e}");
        }
        let mut v = sample_sources();
        v["sources"][1]["id"] = json!("mail");
        assert!(errs(&v, sources_err).contains("duplicate"));
        let mut v = sample_sources();
        v["sources"][0]["colour"] = json!("red");
        assert!(errs(&v, sources_err).contains("colour"));
        assert!(errs(&json!({"sources": []}), sources_err).contains("schema"));
    }

    #[test]
    fn unknown_icon_is_dot_with_warning() {
        let mut v = sample_sources();
        v["sources"][0]["icon"] = json!("rocket");
        v["sources"][0].as_object_mut().unwrap().remove("status");
        let b = parse_sources(&v).unwrap();
        assert_eq!(b.sources[0].icon, SourceIcon::Dot);
        assert_eq!(b.sources[0].status, DeclStatus::Ok);
        assert_eq!(b.warnings.len(), 1);
    }

    #[test]
    fn merge_with_deleted() {
        let v = json!({"schema": "v1", "mode": "merge", "sources": [], "deleted": ["old", "old"]});
        let b = parse_sources(&v).unwrap();
        assert_eq!(b.deleted, ["old"]);
        let v = json!({"schema": "v1", "mode": "merge", "sources": [], "deleted": ["No"]});
        assert!(errs(&v, sources_err).contains("deleted[0]"));
    }

    #[test]
    fn sample_items_parse() {
        let b = parse_items(&sample_items()).unwrap();
        assert_eq!(b.source_id, "tracker");
        let it = &b.items[0];
        assert_eq!(it.key(), "tracker:T-123");
        assert_eq!(it.fields.len(), 2);
        assert!(
            it.fields
                .iter()
                .any(|f| f.key == "State" && f.value == "Open")
        );
        assert_eq!(it.body.as_deref(), Some("Plain text, optional."));
    }

    #[test]
    fn items_validation() {
        let mut v = sample_items();
        v["items"][0]["title"] = json!("");
        v["items"][0]["url"] = json!("ftp://x");
        v["items"][0]["fields"]["Count"] = json!(3);
        v["items"][0]["timestamp"] = json!("09:00");
        let e = errs(&v, items_err);
        for want in [
            "items[0].title",
            "items[0].url",
            "fields.Count",
            "items[0].timestamp",
        ] {
            assert!(e.contains(want), "{want} in {e}");
        }
        let mut v = sample_items();
        v.as_object_mut().unwrap().remove("source_id");
        assert!(errs(&v, items_err).contains("source_id"));
        let mut v = sample_items();
        let many: Map<String, Value> = (0..21).map(|i| (format!("k{i}"), json!("v"))).collect();
        v["items"][0]["fields"] = Value::Object(many);
        assert!(errs(&v, items_err).contains("at most 20"));
        let mut v = sample_items();
        v["deleted"] = json!(["T-123"]);
        assert!(errs(&v, items_err).contains("both"));
    }

    #[test]
    fn matter_refs_new_and_legacy() {
        use daily_core::matters::MatterSourceType as T;
        let mut v = crate::ingest::sample_matters();
        v["items"][0]["sources"] = json!([
            {"source_id": "tracker", "id": "T-123", "label": "T 123"},
            {"source_id": "mail", "id": "m-1"},
            {"type": "pr", "ref": "example/repo#1", "label": "PR 1"}
        ]);
        let b = crate::ingest::parse_matters(&v).unwrap();
        let m = b.items.iter().find(|m| m.sources.len() == 3).unwrap();
        let s = &m.sources;
        assert_eq!(
            (s[0].source_id(), s[0].reference.as_str(), s[0].kind),
            (Some("tracker"), "T-123", T::Other)
        );
        assert_eq!((s[1].label.as_str(), s[1].kind), ("m-1", T::Mail));
        assert_eq!(
            (s[2].source_id(), s[2].source_id.as_deref()),
            (Some("github"), None)
        );

        let bad = |src: Value| {
            let mut v = crate::ingest::sample_matters();
            v["items"][0]["sources"] = json!([src]);
            crate::ingest::parse_matters(&v)
                .unwrap_err()
                .errors
                .join("\n")
        };
        assert!(bad(json!({"source_id": "Tracker", "id": "x"})).contains("source_id"));
        assert!(bad(json!({"source_id": "t"})).contains(".id"));
        assert!(bad(json!({"source_id": "t", "id": "x", "type": "pr"})).contains("not both"));
        assert!(bad(json!({"id": "x"})).contains("needs source_id"));
        assert!(bad(json!({"label": "x"})).contains("needs {source_id, id}"));
    }

    #[test]
    fn long_body_is_cut_with_warning() {
        let mut v = sample_items();
        v["items"][0]["body"] = json!("a".repeat(MAX_ITEM_BODY + 5));
        let b = parse_items(&v).unwrap();
        assert_eq!(b.items[0].body.as_ref().unwrap().len(), MAX_ITEM_BODY);
        assert_eq!(b.warnings.len(), 1);
    }
}
