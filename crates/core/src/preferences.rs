//! Settings > Behavior (v0.8.0): what the user wants their agent to keep in mind. Stored in
//! `~/.nod/preferences.json` and sent as top-level `preferences` in every outgoing request.
//! Nod itself never auto-approves anything; `confirm` only tells the agent when to ask.

use chrono::{DateTime, NaiveTime, Utc};
use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 1;
pub const MAX_INSTRUCTIONS: usize = 4000;
pub const MAX_LIST: usize = 100;
pub const MAX_ENTRY: usize = 200;
pub const DEFAULT_QUIET_START: &str = "22:00";
pub const DEFAULT_QUIET_END: &str = "07:00";

/// The whole object, exactly as sent (`"preferences":{...}`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub version: u32,
    /// Free text the agent should keep in mind (<= 4000 chars).
    pub instructions: String,
    /// `"auto"` (reply in the thread's language) or a BCP 47 tag such as `"sv"`, `"en-GB"`.
    pub language: String,
    pub tone: Tone,
    pub surface: Lists,
    pub mute: Lists,
    pub quiet_hours: QuietHours,
    pub confirm: Confirm,
    /// When the user last saved them (`null` before the first save).
    pub updated_at: Option<DateTime<Utc>>,
}

/// How replies and drafts should sound.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    /// "Short and direct".
    #[default]
    Direct,
    /// "More formal".
    Formal,
}

/// People (addresses), mail domains and project names.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lists {
    pub people: Vec<String>,
    pub domains: Vec<String>,
    pub projects: Vec<String>,
}

/// Local time of this Mac, `HH:MM`; the window may cross midnight.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QuietHours {
    pub enabled: bool,
    pub start: String,
    pub end: String,
}

impl Default for QuietHours {
    fn default() -> Self {
        Self {
            enabled: false,
            start: DEFAULT_QUIET_START.into(),
            end: DEFAULT_QUIET_END.into(),
        }
    }
}

impl QuietHours {
    /// Start and end as times (the defaults if unparsable).
    pub fn window(&self) -> (NaiveTime, NaiveTime) {
        let p = |s: &str, d: &str| {
            NaiveTime::parse_from_str(s, "%H:%M")
                .or_else(|_| NaiveTime::parse_from_str(d, "%H:%M"))
                .unwrap_or_default()
        };
        (
            p(&self.start, DEFAULT_QUIET_START),
            p(&self.end, DEFAULT_QUIET_END),
        )
    }
}

/// When the agent must ask before an externally visible action.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Confirm {
    pub policy: ConfirmPolicy,
    /// With `kinds`: the action kinds that always ask (others may go without asking).
    pub kinds: Vec<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfirmPolicy {
    /// Ask before every action that sends or changes something (default).
    #[default]
    Always,
    /// Ask only for the listed kinds.
    Kinds,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            version: VERSION,
            instructions: String::new(),
            language: "auto".into(),
            tone: Tone::Direct,
            surface: Lists::default(),
            mute: Lists::default(),
            quiet_hours: QuietHours::default(),
            confirm: Confirm::default(),
            updated_at: None,
        }
    }
}

/// A BCP 47-shaped tag: `ll`, `lll`, `ll-RR`, `zh-Hant-TW`, ...
fn is_language_tag(s: &str) -> bool {
    let mut parts = s.split('-');
    let first = parts.next().unwrap_or_default();
    (2..=8).contains(&first.len())
        && first.chars().all(|c| c.is_ascii_alphabetic())
        && parts.all(|p| (1..=8).contains(&p.len()) && p.chars().all(|c| c.is_ascii_alphanumeric()))
}

fn hhmm(s: &str) -> Option<String> {
    NaiveTime::parse_from_str(s.trim(), "%H:%M")
        .ok()
        .map(|t| t.format("%H:%M").to_string())
}

/// Trim, drop empty and over-long entries, dedupe (case-insensitively; addresses and domains
/// lowercased), keep the first 100.
fn clean_list(v: &mut Vec<String>, lower: bool, check: impl Fn(&str) -> bool) {
    let mut seen = std::collections::HashSet::new();
    let items = std::mem::take(v);
    for x in items {
        let mut x = x.split_whitespace().collect::<Vec<_>>().join(" ");
        if lower {
            x = x.to_lowercase();
        }
        if x.is_empty() || x.chars().count() > MAX_ENTRY || !check(&x) {
            continue;
        }
        if seen.insert(x.to_lowercase()) && v.len() < MAX_LIST {
            v.push(x);
        }
    }
}

fn clean_lists(l: &mut Lists) {
    clean_list(&mut l.people, true, |p| !p.contains(char::is_whitespace));
    clean_list(&mut l.domains, true, |d| {
        let d = d.trim_start_matches('@');
        d.contains('.') && !d.contains(char::is_whitespace) && !d.contains('/')
    });
    for d in &mut l.domains {
        *d = d.trim_start_matches('@').to_owned();
    }
    clean_list(&mut l.projects, false, |_| true);
}

impl Preferences {
    /// Bring any input to the documented limits (never fails: bad values fall back to the
    /// defaults, lists are trimmed, deduped and capped).
    pub fn normalize(&mut self) {
        self.version = VERSION;
        self.instructions = self
            .instructions
            .trim()
            .chars()
            .take(MAX_INSTRUCTIONS)
            .collect();
        let lang = self.language.trim();
        self.language = if lang.eq_ignore_ascii_case("auto") || !is_language_tag(lang) {
            "auto".into()
        } else {
            lang.to_owned()
        };
        clean_lists(&mut self.surface);
        clean_lists(&mut self.mute);
        self.quiet_hours.start =
            hhmm(&self.quiet_hours.start).unwrap_or_else(|| DEFAULT_QUIET_START.into());
        self.quiet_hours.end =
            hhmm(&self.quiet_hours.end).unwrap_or_else(|| DEFAULT_QUIET_END.into());
        clean_list(&mut self.confirm.kinds, true, |k| {
            k.len() <= 64
                && k.chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c))
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_exact_shape() {
        let v = serde_json::to_value(Preferences::default()).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"version": 1, "instructions": "", "language": "auto", "tone": "direct",
                "surface": {"people": [], "domains": [], "projects": []},
                "mute": {"people": [], "domains": [], "projects": []},
                "quiet_hours": {"enabled": false, "start": "22:00", "end": "07:00"},
                "confirm": {"policy": "always", "kinds": []}, "updated_at": null})
        );
        // Missing fields read as defaults (older or hand-written files).
        let p: Preferences = serde_json::from_str(r#"{"tone":"formal"}"#).unwrap();
        assert_eq!((p.tone, p.language.as_str()), (Tone::Formal, "auto"));
    }

    #[test]
    fn normalize_limits() {
        let mut p = Preferences {
            instructions: format!("  {}  ", "x".repeat(5000)),
            language: "not a tag!".into(),
            ..Preferences::default()
        };
        p.surface.people = vec![
            " Anna@Example.invalid ".into(),
            "anna@example.invalid".into(),
            "".into(),
        ];
        p.surface.domains = vec!["@Example.invalid".into(), "no-dot".into(), "x".repeat(201)];
        p.mute.projects = (0..150).map(|i| format!("Project {i}")).collect();
        p.quiet_hours.start = "25:99".into();
        p.quiet_hours.end = "6:05".into();
        p.confirm.kinds = vec!["mail.send".into(), "Mail Send".into(), "mail.send".into()];
        p.normalize();
        assert_eq!(p.instructions.chars().count(), MAX_INSTRUCTIONS);
        assert_eq!(p.language, "auto");
        assert_eq!(p.surface.people, ["anna@example.invalid"]);
        assert_eq!(p.surface.domains, ["example.invalid"]);
        assert_eq!(p.mute.projects.len(), MAX_LIST);
        assert_eq!(
            (p.quiet_hours.start.as_str(), p.quiet_hours.end.as_str()),
            ("22:00", "06:05")
        );
        assert_eq!(p.confirm.kinds, ["mail.send"]);
        for (tag, ok) in [
            ("sv", true),
            ("en-GB", true),
            ("zh-Hant-TW", true),
            ("e", false),
            ("en_GB", false),
        ] {
            let mut p = Preferences {
                language: tag.into(),
                ..Preferences::default()
            };
            p.normalize();
            assert_eq!(p.language == tag, ok, "{tag}");
        }
    }
}
