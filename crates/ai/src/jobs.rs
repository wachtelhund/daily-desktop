//! AI jobs: their inputs, typed outputs, and validation of model answers.
//!
//! Parsing is lenient about form (fences, prose, any-case priority words,
//! wrapped arrays) and strict about content: unknown ids and refs are
//! dropped, scores are clamped, lists are capped, empty answers are errors,
//! and answers that are not in English are rejected (they get one rewrite).

use crate::error::{AiError, AiResult};
use crate::input::{EventInput, MailInput, event_inputs, mail_inputs};
use crate::language::looks_non_english;
use crate::parse::{extract_json_value, truncate_chars};
use chrono::Utc;
use daily_core::{
    AiContext, AiTask, Brief, BriefPriority, Insight, Issue, ItemRef, Priority, PullRequest,
    Timestamp,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;

/// Owned context for queued jobs (the borrowed [`AiContext`] cannot cross threads).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Context {
    pub mail: Vec<MailInput>,
    pub events: Vec<EventInput>,
    pub pull_requests: Vec<PullRequest>,
    pub issues: Vec<Issue>,
    pub now: Timestamp,
}

impl Context {
    pub fn from_ai_context(c: &AiContext<'_>) -> Self {
        Self {
            mail: mail_inputs(c.mail),
            events: event_inputs(c.events),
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
    Prioritize { mail: Vec<MailInput> },
    /// Summary / key points for one mail (uses its body when present).
    MailInsight { mail: MailInput },
    /// Reply draft (plain text, streamed). English unless `instructions` ask otherwise.
    DraftReply {
        mail: MailInput,
        instructions: Option<String>,
    },
    /// The overview brief for today.
    DayOverview { ctx: Context },
    /// "Let AI fix it": free-text task -> proposed actions. Never executes anything.
    Fix {
        task: String,
        focus: Option<ItemRef>,
        ctx: Context,
    },
    /// One item from the AI sheet (summarise / draft / review / fix), plain text.
    Assist { task: AiTask },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobKind {
    Prioritize,
    MailInsight,
    DraftReply,
    DayOverview,
    Fix,
    Assist,
}

impl JobKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Prioritize => "prioritize",
            Self::MailInsight => "mail_insight",
            Self::DraftReply => "draft_reply",
            Self::DayOverview => "day_overview",
            Self::Fix => "fix",
            Self::Assist => "assist",
        }
    }

    /// Label for status chips.
    pub fn label(self) -> &'static str {
        match self {
            Self::Prioritize => "Prioritising mail",
            Self::MailInsight => "Summarising",
            Self::DraftReply => "Drafting reply",
            Self::DayOverview => "Today in brief",
            Self::Fix => "Let AI fix it",
            Self::Assist => "AI assist",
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
            Job::Assist { .. } => JobKind::Assist,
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
    /// Plain-text answer (assist).
    Text(String),
}

// ---------------------------------------------------------------------------
// Priority parsing
// ---------------------------------------------------------------------------

/// Any case; a few common synonyms.
pub fn parse_priority(s: &str) -> Option<Priority> {
    Some(match s.trim().to_lowercase().as_str() {
        "urgent" | "critical" => Priority::Urgent,
        "high" | "important" => Priority::High,
        "normal" | "medium" => Priority::Normal,
        "low" => Priority::Low,
        _ => return None,
    })
}

/// Reject an answer whose text reads as another language.
fn ensure_english<'a>(parts: impl IntoIterator<Item = &'a str>) -> AiResult<()> {
    let text = parts.into_iter().collect::<Vec<_>>().join(" ");
    if looks_non_english(&text) {
        return Err(AiError::Parse("answer is not in English".into()));
    }
    Ok(())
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

/// AI priority for one mail: 0-100 score, band, and a short English reason.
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
pub fn parse_priorities(text: &str, mail: &[MailInput]) -> AiResult<Vec<MailPriority>> {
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
        let prio = str_field(r, &["priority"]).and_then(parse_priority);
        let (score, priority) = match (score, prio) {
            (Some(s), Some(p)) => (s, p),
            (Some(s), None) => (s, priority_for_score(s)),
            (None, Some(p)) => (score_for_priority(p), p),
            (None, None) => continue,
        };
        let why = str_field(r, &["why", "reason"]).unwrap_or("");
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
    ensure_english(out.iter().map(|p| p.why.as_str()))?;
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
    /// As the shared [`Insight`] the overview shows ("why" = summary).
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
    let summary = str_field(&v, &["summary"])
        .ok_or_else(|| AiError::Parse("insight without summary".into()))?;
    let key_points: Vec<String> = v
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
    let suggested_action = opt_text(&v, "suggested_action", MAX_WHY);
    ensure_english(
        std::iter::once(summary)
            .chain(key_points.iter().map(String::as_str))
            .chain(suggested_action.as_deref()),
    )?;
    Ok(MailInsight {
        summary: truncate_chars(summary, MAX_TEXT).to_owned(),
        key_points,
        needs_reply: v
            .get("needs_reply")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        suggested_action,
        priority: str_field(&v, &["priority"])
            .and_then(parse_priority)
            .unwrap_or(Priority::Normal),
    })
}

// ---------------------------------------------------------------------------
// Reply draft
// ---------------------------------------------------------------------------

/// Clean a plain-text draft: drop code fences, wrapping quotes and a leading
/// "Subject:" line the model sometimes adds anyway.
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
        && first.trim_start().to_lowercase().starts_with("subject:")
    {
        s = rest.trim();
    }
    if s.is_empty() {
        return Err(AiError::Parse("empty draft".into()));
    }
    Ok(s.to_owned())
}

/// [`clean_draft`] plus the English check, unless the user asked for something
/// else (any instructions disable the check: they may name a language).
pub fn parse_text(text: &str, user_instructions: Option<&str>) -> AiResult<String> {
    let s = clean_draft(text)?;
    if user_instructions.is_none_or(|i| i.trim().is_empty()) {
        ensure_english([s.as_str()])?;
    }
    Ok(s)
}

// ---------------------------------------------------------------------------
// Overview brief
// ---------------------------------------------------------------------------

pub fn parse_overview(text: &str, ctx: &Context) -> AiResult<Brief> {
    let v = extract_json_value(text)?;
    let body = str_field(&v, &["text", "brief"])
        .ok_or_else(|| AiError::Parse("brief without text".into()))?;
    let priorities: Vec<BriefPriority> = v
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
    ensure_english(std::iter::once(body).chain(
        priorities.iter().flat_map(|p: &BriefPriority| {
            std::iter::once(p.title.as_str()).chain(p.why.as_deref())
        }),
    ))?;
    Ok(Brief {
        text: truncate_chars(body, MAX_TEXT).to_owned(),
        priorities,
        created: Utc::now(),
    })
}

// ---------------------------------------------------------------------------
// "Let AI fix it"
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
            "reply" | "respond" => Self::Reply,
            "schedule" | "book" => Self::Schedule,
            "review" => Self::Review,
            "follow_up" | "followup" | "remind" => Self::FollowUp,
            "read" => Self::Read,
            _ => Self::Other,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Reply => "Reply",
            Self::Schedule => "Schedule",
            Self::Review => "Review",
            Self::FollowUp => "Follow up",
            Self::Read => "Read",
            Self::Other => "Other",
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

/// Answer to "Let AI fix it": a proposal, never executed automatically.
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
    // Drafts are excluded: the user's task may ask for another language.
    ensure_english(std::iter::once(summary).chain(actions.iter().flat_map(
        |a: &ProposedAction| std::iter::once(a.title.as_str()).chain(a.detail.as_deref()),
    )))?;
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
            mail: mail_inputs(&fixtures::mail()),
            events: event_inputs(&fixtures::events()),
            pull_requests: fixtures::pull_requests(),
            issues: fixtures::issues(),
            now: fixtures::now(),
        }
    }

    /// "Waits for your reply." / "Anna wants you to check the contract before Friday."
    const SV_WHY: &str = "V\u{e4}ntar p\u{e5} ditt svar."; // english-check: allow-swedish-fixture
    const SV_SUMMARY: &str = "Anna vill att du tittar p\u{e5} avtalet innan fredag."; // english-check: allow-swedish-fixture

    #[test]
    fn priorities_are_validated() {
        let mail = ctx().mail;
        let (a, b) = (&mail[0].id, &mail[1].id);
        let text = format!(
            r#"```json
{{"items":[
 {{"id":"{a}","score":97,"priority":"urgent","why":"Deadline on Friday"}},
 {{"id":"mail:{b}","score":"20","priority":"LOW","why":"Lunch invite"}},
 {{"id":"{a}","score":1,"priority":"low","why":"duplicate"}},
 {{"id":"unknown","score":50,"priority":"normal","why":"x"}},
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
        let mail = ctx().mail;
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
    fn non_english_answers_are_rejected() {
        let mail = ctx().mail;
        let prio = format!(
            r#"[{{"id":"{}","score":80,"priority":"high","why":"{SV_WHY}"}}]"#,
            mail[0].id
        );
        assert!(matches!(
            parse_priorities(&prio, &mail),
            Err(AiError::Parse(_))
        ));
        let insight = format!(
            r#"{{"summary":"{SV_SUMMARY}","key_points":[],"needs_reply":true,"suggested_action":null,"priority":"high"}}"#
        );
        assert!(parse_mail_insight(&insight).is_err());
        let brief = format!(r#"{{"text":"{SV_SUMMARY}","priorities":[]}}"#);
        assert!(parse_overview(&brief, &ctx()).is_err());
        let plan = format!(r#"{{"summary":"{SV_SUMMARY}","actions":[]}}"#);
        assert!(parse_plan(&plan, &ctx()).is_err());
        assert!(parse_text(SV_SUMMARY, None).is_err());
        // The user asked for something specific: their call.
        assert!(parse_text(SV_SUMMARY, Some("reply in Swedish")).is_ok());
        // Plan drafts may be in the language the task asked for.
        let plan = format!(
            r#"{{"summary":"Reply to Anna.","actions":[{{"kind":"reply","title":"Reply to Anna","draft":"{SV_SUMMARY}"}}]}}"#
        );
        assert!(parse_plan(&plan, &ctx()).is_ok());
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
            r#"{"summary":"Anna wants an answer.","key_points":["Friday"," ",1],"needs_reply":true,"suggested_action":null,"priority":"High"}"#,
        )
        .unwrap();
        assert_eq!(i.key_points, ["Friday"]);
        assert!(i.needs_reply && i.suggested_action.is_none());
        let ins = i.into_insight("m1", fixtures::now());
        assert_eq!(ins.priority, Priority::High);
        assert_eq!(ins.item, ItemRef::Mail("m1".into()));
        assert!(parse_mail_insight(r#"{"summary":""}"#).is_err());
    }

    #[test]
    fn draft_cleanup() {
        assert_eq!(clean_draft("```\nHi Anna!\n```").unwrap(), "Hi Anna!");
        assert_eq!(clean_draft("\"Hi!\"").unwrap(), "Hi!");
        assert_eq!(
            clean_draft("Subject: Re: Contract\nHi Anna,\nThanks!").unwrap(),
            "Hi Anna,\nThanks!"
        );
        assert!(clean_draft("  ").is_err());
    }

    #[test]
    fn overview_resolves_only_known_refs() {
        let c = ctx();
        let mail_id = &c.mail[0].id;
        let text = format!(
            r#"{{"text":"A calm day.","priorities":[{{"title":"Reply to Anna","why":"Deadline","ref":"mail:{mail_id}"}},{{"title":"X","why":null,"ref":"mail:made-up"}},{{"title":"","ref":null}},{{"title":"3"}},{{"title":"4"}}]}}"#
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
            r#"{{"kind":"review","title":"Review the PR","detail":null,"ref":"pr:{pr}","draft":null}}"#
        )];
        actions.push(r#"{"kind":"respond","title":"Reply","draft":"Hi!","ref":"mail:no"}"#.into());
        actions.push(r#"{"kind":"teleport","title":"Unknown"}"#.into());
        for _ in 0..10 {
            actions.push(r#"{"kind":"read","title":"Read"}"#.into());
        }
        let text = format!(r#"{{"summary":"Plan.","actions":[{}]}}"#, actions.join(","));
        let p = parse_plan(&text, &c).unwrap();
        assert_eq!(p.actions.len(), MAX_ACTIONS);
        assert_eq!(p.actions[0].item, Some(ItemRef::PullRequest(pr.clone())));
        assert_eq!(p.actions[1].kind, ActionKind::Reply);
        assert_eq!(p.actions[1].item, None);
        assert_eq!(p.actions[2].kind, ActionKind::Other);
        assert_eq!(p.actions[0].kind.label(), "Review");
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
