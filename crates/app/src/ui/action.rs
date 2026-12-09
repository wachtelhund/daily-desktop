//! Agent-defined actions (v0.5.3): what the generic action card shows.
//!
//! The agent defines every action (`kind` is its own free string); Nod shows
//! the label, the kind as a muted tag, the full description, the editable
//! fields and the confirm button, and hands the action back unchanged on
//! Approve. Nothing here branches on `kind`. Legacy actions arrive already
//! normalized by dd-link (`ProposalAction::normalize`).

use super::fix::Action;
use daily_core::FieldType;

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

/// The card's view of `a`: a plain mapping of the action's own fields.
pub fn view_of(a: &Action) -> View {
    View {
        label: a.label.clone(),
        kind: a.kind.clone(),
        description: a.description.clone().unwrap_or_default(),
        fields: a
            .fields
            .iter()
            .map(|f| Field {
                name: f.name.clone(),
                label: f.label.clone(),
                multiline: f.kind == FieldType::Textarea,
                value: f.value.clone(),
                required: f.required,
            })
            .collect(),
        confirm_text: a.confirm_label().to_owned(),
        danger: a.danger,
    }
}
