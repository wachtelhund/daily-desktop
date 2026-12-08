//! AI jobs: their inputs, typed outputs, and validation of model answers.
//!
//! Parsing is lenient about form (fences, prose, Swedish priority words,
//! wrapped arrays) and strict about content: unknown ids and refs are
//! dropped, scores are clamped, lists are capped, empty answers are errors.

use crate::error::{AiError, AiResult};
use crate::parse::{extract_json_value, truncate_chars};
use chrono::Utc;
use daily_core::{
    AiContext, Brief, BriefPriority, CalendarEvent, Insight, Issue, ItemRef, MailItem, Priority,
    PullRequest, Timestamp,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

/// Owned context for queued jobs (the borrowed [`AiContext`] cannot cross threads).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Context {
    pub mail: Vec<MailItem>,
    pub events: Vec<CalendarEvent>,
    pub pull_requests: Vec<PullRequest>,
    pub issues: Vec<Issue>,
    pub now: Timestamp,
}

impl Context {
    pub fn from_ai_context(c: &AiContext<'_>) -> Self {
        Self {
            mail: c.mail.to_vec(),
            events: c.events.to_vec(),
            pull_requests: c.pull_requests.to_vec(),
            issues: c.issues.to_vec(),
            now: c.now.unwrap_or_else(Utc::now),
        }
    }

    /// Resolve a `kind:id` ref from a model answer; `None` unless it names an
    /// item that really is in this context.
    pub fn resolve(&self, r: &str) -> Option<ItemRef> {
        let (kind, id) = r.trim().split_once(':')?;
        let found = match kind {
            "mail" => self.mail.iter().any(|m| m.id == id),
            "event" => self.events.iter().any(|e| e.id == id),
            "pr" => self.pull_requests.iter().any(|p| p.id == id),
            "issue" => self.issues.iter().any(|i| i.id == id),
            _ => false,
        };
        if !found {
            return None;
        }
        let id = id.to_owned();
        Some(match kind {
            "mail" => ItemRef::Mail(id),
            "event" => ItemRef::Event(id),
            "pr" => ItemRef::PullRequest(id),
            _ => ItemRef::Issue(id),
        })
    }
}

/// The prompt-side ref for an item (`mail:<id>`, ...), the inverse of [`Context::resolve`].
pub fn item_ref_str(r: &ItemRef) -> String {
    match r {
        ItemRef::Mail(id) => format!("mail:{id}"),
        ItemRef::Event(id) => format!("event:{id}"),
        ItemRef::PullRequest(id) => format!("pr:{id}"),
        ItemRef::Issue(id) => format!("issue:{id}"),
    }
}

/// One unit of AI work.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Job {
    /// Score + reason per mail (batched internally).
    Prioritize { mail: Vec<MailItem> },
    /// Summary / key points for one mail.
    MailInsight { mail: MailItem, body: String },
    /// Swedish reply draft (plain text, streamed).
    DraftReply {
        mail: MailItem,
        body: String,
        instructions: Option<String>,
    },
    /// The overview brief for today.
    DayOverview { ctx: Context },
    /// "Låt AI fixa": free-text task -> proposed actions. Never executes anything.
    Fix {
        task: String,
        focus: Option<ItemRef>,
        ctx: Context,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    Prioritize,
    MailInsight,
    DraftReply,
    DayOverview,
    Fix,
}

impl JobKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Prioritize => "prioritize",
            Self::MailInsight => "mail_insight",
            Self::DraftReply => "draft_reply",
            Self::DayOverview => "day_overview",
            Self::Fix => "fix",
        }
    }

    /// Swedish label for status chips.
    pub fn label_sv(self) -> &'static str {
        match self {
            Self::Prioritize => "Prioriterar mejl",
            Self::MailInsight => "Sammanfattar",
            Self::DraftReply => "Utkast till svar",
            Self::DayOverview => "Dagens översikt",
            Self::Fix => "Låt AI fixa",
        }
    }

    /// Cheap, high-volume jobs may run on a faster model.
    pub fn is_light(self) -> bool {
        matches!(self, Self::Prioritize | Self::MailInsight)
    }
}

impl Job {
    pub fn kind(&self) -> JobKind {
        match self {
            Job::Prioritize { .. } => JobKind::Prioritize,
            Job::MailInsight { .. } => JobKind::MailInsight,
            Job::DraftReply { .. } => JobKind::DraftReply,
            Job::DayOverview { .. } => JobKind::DayOverview,
            Job::Fix { .. } => JobKind::Fix,
        }
    }
}

/// Typed result of a [`Job`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum JobOutput {
    Priorities(Vec<MailPriority>),
    MailInsight(MailInsight),
    Draft(String),
    Overview(Brief),
    Plan(ActionPlan),
}

// ---------------------------------------------------------------------------
// Priority parsing
// ---------------------------------------------------------------------------

/// Accepts English and Swedish words, any case.
pub fn parse_priority(s: &str) -> Option<Priority> {
    Some(match s.trim().to_lowercase().as_str() {
        "urgent" | "brådskande" | "akut" | "kritisk" => Priority::Urgent,
        "high" | "hög" | "viktig" => Priority::High,
        "normal" | "medium" | "medel" => Priority::Normal,
        "low" | "låg" => Priority::Low,
        _ => return None,
    })
}

/// The documented score bands.
pub fn priority_for_score(score: u8) -> Priority {
    match score {
        85.. => Priority::Urgent,
        60..=84 => Priority::High,
        30..=59 => Priority::Normal,
        _ => Priority::Low,
    }
}

fn score_for_priority(p: Priority) -> u8 {
    match p {
        Priority::Urgent => 90,
        Priority::High => 70,
        Priority::Normal => 45,
        Priority::Low => 15,
    }
}

fn str_field<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a str> {
    keys.iter()
        .find_map(|k| v.get(*k).and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Optional text field; `null`, empty and "null" become `None`.
fn opt_text(v: &Value, key: &str, max: usize) -> Option<String> {
    str_field(v, &[key])
        .filter(|s| !s.eq_ignore_ascii_case("null"))
        .map(|s| truncate_chars(s, max).to_owned())
}

const MAX_WHY: usize = 240;
const MAX_TEXT: usize = 2_000;

// ---------------------------------------------------------------------------
// Prioritisation
// ---------------------------------------------------------------------------

/// AI priority for one mail: 0–100 score, band, and a short Swedish reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailPriority {
    pub id: String,
    pub score: u8,
    pub priority: Priority,
    pub why: String,
}

impl MailPriority {
    pub fn into_insight(self, created: Timestamp) -> Insight {
        Insight {
            item: ItemRef::Mail(self.id),
            priority: self.priority,
            why: self.why,
            draft: None,
            created,
        }
    }
}

/// Validate a prioritisation answer against the mail that was sent. Ids that
/// were not asked about are dropped; duplicates keep the first.
pub fn parse_priorities(text: &str, mail: &[MailItem]) -> AiResult<Vec<MailPriority>> {
    let v = extract_json_value(text)?;
    let rows = match &v {
        Value::Array(a) => a,
        Value::Object(o) => o
            .get("items")
            .or_else(|| o.values().find(|x| x.is_array()))
            .and_then(Value::as_array)
            .ok_or_else(|| AiError::Parse("no items array".into()))?,
        _ => return Err(AiError::Parse("expected an array of priorities".into())),
    };
    let known: HashSet<&str> = mail.iter().map(|m| m.id.as_str()).collect();
    let mut seen = HashSet::new();
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let Some(id) = str_field(r, &["id", "ref"]).map(|s| s.strip_prefix("mail:").unwrap_or(s))
        else {
            continue;
        };
        if !known.contains(id) || !seen.insert(id.to_owned()) {
            continue;
        }
        let score = r
            .get("score")
            .and_then(|s| s.as_f64().or_else(|| s.as_str()?.trim().parse().ok()))
            .map(|s| s.clamp(0.0, 100.0).round() as u8);
        let prio = str_field(r, &["priority", "prioritet"]).and_then(parse_priority);
        let (score, priority) = match (score, prio) {
            (Some(s), Some(p)) => (s, p),
            (Some(s), None) => (s, priority_for_score(s)),
            (None, Some(p)) => (score_for_priority(p), p),
            (None, None) => continue,
        };
        let why = str_field(r, &["why", "reason", "motivering"]).unwrap_or("");
        out.push(MailPriority {
            id: id.to_owned(),
            score,
            priority,
            why: truncate_chars(why, MAX_WHY).to_owned(),
        });
    }
    if out.is_empty() && !mail.is_empty() {
        return Err(AiError::Parse("no usable priorities".into()));
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Mail insight
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailInsight {
    pub summary: String,
    pub key_points: Vec<String>,
    pub needs_reply: bool,
    pub suggested_action: Option<String>,
    pub priority: Priority,
}

impl MailInsight {
    /// As the shared [`Insight`] the overview shows ("Varför" = summary).
    pub fn into_insight(self, mail_id: &str, created: Timestamp) -> Insight {
        Insight {
            item: ItemRef::Mail(mail_id.to_owned()),
            priority: self.priority,
            why: truncate_chars(&self.summary, MAX_WHY).to_owned(),
            draft: None,
            created,
        }
    }
}

pub fn parse_mail_insight(text: &str) -> AiResult<MailInsight> {
    let v = extract_json_value(text)?;
    let summary = str_field(&v, &["summary", "sammanfattning"])
        .ok_or_else(|| AiError::Parse("insight without summary".into()))?;
    let key_points = v
        .get("key_points")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .take(4)
                .map(|s| truncate_chars(s, MAX_WHY).to_owned())
                .collect()
        })
        .unwrap_or_default();
    Ok(MailInsight {
        summary: truncate_chars(summary, MAX_TEXT).to_owned(),
        key_points,
        needs_reply: v
            .get("needs_reply")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        suggested_action: opt_text(&v, "suggested_action", MAX_WHY),
        priority: str_field(&v, &["priority"])
            .and_then(parse_priority)
            .unwrap_or(Priority::Normal),
    })
}

// ---------------------------------------------------------------------------
// Reply draft
// ---------------------------------------------------------------------------

/// Clean a plain-text draft: drop code fences, wrapping quotes and a leading
/// "Ämne:" line the model sometimes adds anyway.
pub fn clean_draft(text: &str) -> AiResult<String> {
    let mut s = text.trim();
    if let Some(rest) = s.strip_prefix("```") {
        let rest = rest.split_once('\n').map(|(_, b)| b).unwrap_or("");
        s = rest.trim_end().strip_suffix("```").unwrap_or(rest).trim();
    }
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        s = s[1..s.len() - 1].trim();
    }
    if let Some((first, rest)) = s.split_once('\n')
        && first.trim_start().to_lowercase().starts_with("ämne:")
    {
        s = rest.trim();
    }
    if s.is_empty() {
        return Err(AiError::Parse("empty draft".into()));
    }
    Ok(s.to_owned())
}

// ---------------------------------------------------------------------------
// Overview brief
// ---------------------------------------------------------------------------

pub fn parse_overview(text: &str, ctx: &Context) -> AiResult<Brief> {
    let v = extract_json_value(text)?;
    let body = str_field(&v, &["text", "brief"])
        .ok_or_else(|| AiError::Parse("brief without text".into()))?;
    let priorities = v
        .get("priorities")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|p| {
                    let title = str_field(p, &["title"])?;
                    Some(BriefPriority {
                        title: truncate_chars(title, MAX_WHY).to_owned(),
                        why: opt_text(p, "why", MAX_WHY),
                        item: str_field(p, &["ref", "item_ref"]).and_then(|r| ctx.resolve(r)),
                    })
                })
                .take(3)
                .collect()
        })
        .unwrap_or_default();
    Ok(Brief {
        text: truncate_chars(body, MAX_TEXT).to_owned(),
        priorities,
        created: Utc::now(),
    })
}

// ---------------------------------------------------------------------------
// "Låt AI fixa"
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActionKind {
    Reply,
    Schedule,
    Review,
    FollowUp,
    Read,
    Other,
}

impl ActionKind {
    fn parse(s: &str) -> Self {
        match s.trim().to_lowercase().replace(['-', ' '], "_").as_str() {
            "reply" | "svara" => Self::Reply,
            "schedule" | "boka" => Self::Schedule,
            "review" | "granska" => Self::Review,
            "follow_up" | "followup" | "påminn" => Self::FollowUp,
            "read" | "läs" => Self::Read,
            _ => Self::Other,
        }
    }

    pub fn label_sv(self) -> &'static str {
        match self {
            Self::Reply => "Svara",
            Self::Schedule => "Boka",
            Self::Review => "Granska",
            Self::FollowUp => "Följ upp",
            Self::Read => "Läs",
            Self::Other => "Övrigt",
        }
    }
}

/// One suggested step. Daily only ever *shows* these; the user acts on them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposedAction {
    pub kind: ActionKind,
    pub title: String,
    pub detail: Option<String>,
    /// Validated against the context; `None` if the model named an unknown item.
    pub item: Option<ItemRef>,
    /// Ready-to-use reply text for `Reply` actions.
    pub draft: Option<String>,
}

/// Answer to "Låt AI fixa": a proposal, never executed automatically.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActionPlan {
    pub summary: String,
    pub actions: Vec<ProposedAction>,
}

pub const MAX_ACTIONS: usize = 8;

pub fn parse_plan(text: &str, ctx: &Context) -> AiResult<ActionPlan> {
    let v = extract_json_value(text)?;
    let actions: Vec<ProposedAction> = v
        .get("actions")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    let title = str_field(x, &["title"])?;
                    Some(ProposedAction {
                        kind: str_field(x, &["kind"])
                            .map(ActionKind::parse)
                            .unwrap_or(ActionKind::Other),
                        title: truncate_chars(title, MAX_WHY).to_owned(),
                        detail: opt_text(x, "detail", MAX_TEXT),
                        item: str_field(x, &["ref", "item_ref"]).and_then(|r| ctx.resolve(r)),
                        draft: opt_text(x, "draft", MAX_TEXT),
                    })
                })
                .take(MAX_ACTIONS)
                .collect()
        })
        .unwrap_or_default();
    let summary = str_field(&v, &["summary"]).unwrap_or("");
    if summary.is_empty() && actions.is_empty() {
        return Err(AiError::Parse("empty plan".into()));
    }
    Ok(ActionPlan {
        summary: truncate_chars(summary, MAX_TEXT).to_owned(),
        actions,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use daily_core::fixtures;

    fn ctx() -> Context {
        Context {
            mail: fixtures::mail(),
            events: fixtures::events(),
            pull_requests: fixtures::pull_requests(),
            issues: fixtures::issues(),
            now: fixtures::now(),
        }
    }

    #[test]
    fn priorities_are_validated() {
        let mail = fixtures::mail();
        let (a, b) = (&mail[0].id, &mail[1].id);
        let text = format!(
            r#"```json
{{"items":[
 {{"id":"{a}","score":97,"priority":"urgent","why":"Deadline fredag"}},
 {{"id":"mail:{b}","score":"20","priority":"LÅG","why":"Lunch"}},
 {{"id":"{a}","score":1,"priority":"low","why":"dubblett"}},
 {{"id":"okänd","score":50,"priority":"normal","why":"x"}},
 {{"id":"{b}2","score":120}}
]}}
```"#
        );
        let v = parse_priorities(&text, &mail).unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].priority, Priority::Urgent);
        assert_eq!(v[0].score, 97);
        assert_eq!(&v[1].id, b);
        assert_eq!(v[1].priority, Priority::Low);
    }

    #[test]
    fn priorities_fill_missing_band_or_score() {
        let mail = fixtures::mail();
        let text = format!(
            r#"[{{"id":"{}","score":150}},{{"id":"{}","priority":"high"}}]"#,
            mail[0].id, mail[1].id
        );
        let v = parse_priorities(&text, &mail).unwrap();
        assert_eq!((v[0].score, v[0].priority), (100, Priority::Urgent));
        assert_eq!((v[1].score, v[1].priority), (70, Priority::High));
        assert!(parse_priorities("[]", &mail).is_err());
        assert!(parse_priorities("[]", &[]).unwrap().is_empty());
    }

    #[test]
    fn score_bands() {
        assert_eq!(priority_for_score(85), Priority::Urgent);
        assert_eq!(priority_for_score(84), Priority::High);
        assert_eq!(priority_for_score(30), Priority::Normal);
        assert_eq!(priority_for_score(29), Priority::Low);
    }

    #[test]
    fn insight_parses_and_converts() {
        let i = parse_mail_insight(
            r#"{"summary":"Anna vill ha svar.","key_points":["Fredag"," ",1],"needs_reply":true,"suggested_action":null,"priority":"hög"}"#,
        )
        .unwrap();
        assert_eq!(i.key_points, ["Fredag"]);
        assert!(i.needs_reply && i.suggested_action.is_none());
        let ins = i.into_insight("m1", fixtures::now());
        assert_eq!(ins.priority, Priority::High);
        assert_eq!(ins.item, ItemRef::Mail("m1".into()));
        assert!(parse_mail_insight(r#"{"summary":""}"#).is_err());
    }

    #[test]
    fn draft_cleanup() {
        assert_eq!(clean_draft("```\nHej Anna!\n```").unwrap(), "Hej Anna!");
        assert_eq!(clean_draft("\"Hej!\"").unwrap(), "Hej!");
        assert_eq!(
            clean_draft("Ämne: Sv: Avtal\nHej Anna,\nTack!").unwrap(),
            "Hej Anna,\nTack!"
        );
        assert!(clean_draft("  ").is_err());
    }

    #[test]
    fn overview_resolves_only_known_refs() {
        let c = ctx();
        let mail_id = &c.mail[0].id;
        let text = format!(
            r#"{{"text":"Lugn dag.","priorities":[{{"title":"Svara Anna","why":"Deadline","ref":"mail:{mail_id}"}},{{"title":"X","why":null,"ref":"mail:påhittad"}},{{"title":"","ref":null}},{{"title":"3"}},{{"title":"4"}}]}}"#
        );
        let b = parse_overview(&text, &c).unwrap();
        assert_eq!(b.priorities.len(), 3);
        assert_eq!(b.priorities[0].item, Some(ItemRef::Mail(mail_id.clone())));
        assert_eq!(b.priorities[1].item, None);
        assert!(parse_overview(r#"{"priorities":[]}"#, &c).is_err());
    }

    #[test]
    fn plan_parses_and_caps() {
        let c = ctx();
        let pr = &c.pull_requests[0].id;
        let mut actions = vec![format!(
            r#"{{"kind":"review","title":"Granska PR","detail":null,"ref":"pr:{pr}","draft":null}}"#
        )];
        actions.push(r#"{"kind":"svara","title":"Svara","draft":"Hej!","ref":"mail:nej"}"#.into());
        actions.push(r#"{"kind":"teleport","title":"Okänt"}"#.into());
        for _ in 0..10 {
            actions.push(r#"{"kind":"read","title":"Läs"}"#.into());
        }
        let text = format!(r#"{{"summary":"Plan.","actions":[{}]}}"#, actions.join(","));
        let p = parse_plan(&text, &c).unwrap();
        assert_eq!(p.actions.len(), MAX_ACTIONS);
        assert_eq!(p.actions[0].item, Some(ItemRef::PullRequest(pr.clone())));
        assert_eq!(p.actions[1].kind, ActionKind::Reply);
        assert_eq!(p.actions[1].item, None);
        assert_eq!(p.actions[2].kind, ActionKind::Other);
        assert!(parse_plan(r#"{"summary":"","actions":[]}"#, &c).is_err());
    }

    #[test]
    fn refs_roundtrip() {
        let c = ctx();
        for r in [
            ItemRef::Mail(c.mail[0].id.clone()),
            ItemRef::Event(c.events[0].id.clone()),
            ItemRef::PullRequest(c.pull_requests[0].id.clone()),
            ItemRef::Issue(c.issues[0].id.clone()),
        ] {
            assert_eq!(c.resolve(&item_ref_str(&r)), Some(r));
        }
        assert_eq!(c.resolve("nope"), None);
        assert_eq!(c.resolve("calendar:x"), None);
    }
}
