//! Agent-defined actions (v0.5.3): what the generic action card shows.
//!
//! The agent defines every action (`kind` is its own free string); Nod shows
//! the label, the kind as a muted tag, the full description, the editable
//! fields and the confirm button, and hands the action back unchanged on
//! Approve. Nothing here branches on `kind`.
//!
//! Until dd-link's action model lands, [`view_of`] also normalizes the legacy
//! shape (`type`, `title`, `preview`, `editable_text`, `to`/`cc`/`subject`) as
//! SETUP.md's "Backward compatibility" paragraph describes.

use super::fix::Action;

/// One editable input of an action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub name: String,
    pub label: String,
    /// `textarea` (else `text`).
    pub multiline: bool,
    /// The agent's value (the user's edit, if any, is kept by the card).
    pub value: String,
    pub required: bool,
}

/// An action as the card renders it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    pub label: String,
    pub kind: String,
    pub description: String,
    pub fields: Vec<Field>,
    pub confirm_text: String,
    pub danger: bool,
}

fn people(v: &[daily_core::Recipient]) -> String {
    v.iter()
        .map(|r| match &r.name {
            Some(n) => format!("{n} <{}>", r.email),
            None => r.email.clone(),
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The card's view of `a`.
pub fn view_of(a: &Action) -> View {
    // Legacy normalization (dd-link's ingest does this once its model lands).
    let kind = serde_json::to_value(a.kind)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| "action".into());
    let mut description = a.preview.clone();
    if !a.to.is_empty() {
        description.push_str(&format!("\nTo: {}", people(&a.to)));
    }
    if !a.cc.is_empty() {
        description.push_str(&format!("\nCc: {}", people(&a.cc)));
    }
    let mut fields = Vec::new();
    if let Some(s) = a.subject.as_deref().filter(|s| !s.is_empty()) {
        fields.push(Field {
            name: "subject".into(),
            label: "Subject".into(),
            multiline: false,
            value: s.to_owned(),
            required: false,
        });
    }
    if let Some(t) = &a.editable_text {
        fields.push(Field {
            name: "body".into(),
            label: "Message".into(),
            multiline: true,
            value: t.clone(),
            required: true,
        });
    }
    View {
        label: a.title.clone(),
        kind,
        description,
        fields,
        confirm_text: if a.kind.sends_mail() {
            "Approve & send".into()
        } else {
            "Approve".into()
        },
        danger: false,
    }
}
