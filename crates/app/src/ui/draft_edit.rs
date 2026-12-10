//! Inline draft editing before Approve (v0.10.4).
//!
//! A pending action's text fields (a mail body, a subject, a comment, a note
//! ...) show as a quiet preview; "Edit" turns one into an editable field in
//! place, "Reset" brings back the agent's draft. The user's text is kept per
//! (owner, action, field) in memory only, together with the agent's text it
//! was edited from: when the agent pushes a new revision of the draft, the
//! old edit no longer applies and the new draft shows instead.
//!
//! On Approve the final values go out as `approve.inputs` exactly as before;
//! dd-link adds `approve.edited_fields` (+ a plain note) only for fields that
//! differ from the agent's draft, so an unedited approve is unchanged.

use super::action::{Field, View};
use std::collections::{BTreeMap, HashMap};

/// One editable field of one action: the action's owner (a fix request id or
/// a matter id), the action id and the field's `name`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Key {
    pub owner: String,
    pub action: String,
    pub field: String,
}

impl Key {
    pub fn new(owner: &str, action: &str, field: &str) -> Self {
        Self {
            owner: owner.to_owned(),
            action: action.to_owned(),
            field: field.to_owned(),
        }
    }
}

/// The user's text and the agent's draft it was edited from.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Edit {
    base: String,
    text: String,
}

/// Same text for the user: trailing whitespace (an editor's final newline)
/// does not count as an edit.
pub fn same(a: &str, b: &str) -> bool {
    a.trim_end() == b.trim_end()
}

/// The fields of an action the user can edit inline: its text fields. An
/// action without fields shows nothing extra.
pub fn editable(view: &View) -> &[Field] {
    &view.fields
}

/// Every inline edit, in memory until reset (or the draft changes).
#[derive(Debug, Default)]
pub struct Drafts {
    map: HashMap<Key, Edit>,
}

impl Drafts {
    /// The user's text for `key`, while the agent's draft is still `base`.
    pub fn get(&self, key: &Key, base: &str) -> Option<&str> {
        self.map
            .get(key)
            .filter(|e| e.base == base)
            .map(|e| e.text.as_str())
    }

    /// The text to show and send: the user's edit, else the agent's draft.
    pub fn shown<'a>(&'a self, key: &Key, base: &'a str) -> &'a str {
        self.get(key, base).unwrap_or(base)
    }

    /// The user changed this field (and the agent's draft has not moved on).
    pub fn modified(&self, key: &Key, base: &str) -> bool {
        self.get(key, base).is_some()
    }

    /// Store the user's text; back to the draft's text means "not edited".
    pub fn set(&mut self, key: Key, base: &str, text: String) {
        if same(&text, base) {
            self.map.remove(&key);
        } else {
            self.map.insert(
                key,
                Edit {
                    base: base.to_owned(),
                    text,
                },
            );
        }
    }

    /// Back to the agent's draft. `true` when there was an edit.
    pub fn reset(&mut self, key: &Key) -> bool {
        self.map.remove(key).is_some()
    }

    /// Drop every edit of `owner` (its request ran again or its card closed).
    pub fn forget(&mut self, owner: &str) {
        self.map.retain(|k, _| k.owner != owner);
    }

    /// Final field values by name for action `action` of `owner`: the
    /// user's edit, else the agent's value.
    pub fn inputs(&self, owner: &str, action: &str, view: &View) -> BTreeMap<String, String> {
        view.fields
            .iter()
            .map(|f| {
                let k = Key::new(owner, action, &f.name);
                (f.name.clone(), self.shown(&k, &f.value).to_owned())
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(fields: &[(&str, &str, bool)]) -> View {
        View {
            label: "Reply".into(),
            kind: "mail.reply".into(),
            description: String::new(),
            fields: fields
                .iter()
                .map(|(n, v, multi)| Field {
                    name: (*n).into(),
                    label: (*n).into(),
                    multiline: *multi,
                    value: (*v).into(),
                    required: false,
                })
                .collect(),
            confirm_text: "Approve".into(),
            danger: false,
        }
    }

    #[test]
    fn only_text_fields_are_editable() {
        assert!(editable(&view(&[])).is_empty());
        let v = view(&[("subject", "Re: Offer", false), ("body", "Hi", true)]);
        let e = editable(&v);
        assert_eq!(e.len(), 2);
        assert!(!e[0].multiline && e[1].multiline);
    }

    #[test]
    fn overrides_merge_over_the_agents_values() {
        let v = view(&[("subject", "Re: Offer", false), ("body", "Hi", true)]);
        let mut d = Drafts::default();
        assert_eq!(d.inputs("m1", "a1", &v)["body"], "Hi");
        d.set(Key::new("m1", "a1", "body"), "Hi", "Hello there".into());
        let i = d.inputs("m1", "a1", &v);
        assert_eq!(i["body"], "Hello there");
        assert_eq!(i["subject"], "Re: Offer", "unedited field keeps the draft");
        assert!(d.modified(&Key::new("m1", "a1", "body"), "Hi"));
        // Another action of the same matter is not touched.
        assert_eq!(d.inputs("m1", "a2", &v)["body"], "Hi");
    }

    #[test]
    fn editing_back_to_the_draft_is_not_an_edit() {
        let mut d = Drafts::default();
        let k = Key::new("m1", "a1", "body");
        d.set(k.clone(), "Hi", "Hi\n".into());
        assert!(!d.modified(&k, "Hi"));
        d.set(k.clone(), "Hi", "Hey".into());
        assert!(d.modified(&k, "Hi"));
        d.set(k.clone(), "Hi", "Hi".into());
        assert!(!d.modified(&k, "Hi"));
    }

    #[test]
    fn a_new_draft_revision_invalidates_the_edit() {
        let mut d = Drafts::default();
        let k = Key::new("m1", "a1", "body");
        d.set(k.clone(), "Draft v1", "Mine".into());
        assert_eq!(d.shown(&k, "Draft v1"), "Mine");
        // The agent pushed a new draft: it shows, the old edit is gone.
        assert_eq!(d.shown(&k, "Draft v2"), "Draft v2");
        assert!(!d.modified(&k, "Draft v2"));
    }

    #[test]
    fn reset_and_forget() {
        let mut d = Drafts::default();
        let k = Key::new("r1", "a1", "body");
        d.set(k.clone(), "Hi", "Hey".into());
        assert!(d.reset(&k));
        assert!(!d.reset(&k));
        d.set(k.clone(), "Hi", "Hey".into());
        d.set(Key::new("r2", "a1", "body"), "Hi", "Yo".into());
        d.forget("r1");
        assert!(!d.modified(&k, "Hi"));
        assert!(d.modified(&Key::new("r2", "a1", "body"), "Hi"));
    }
}
