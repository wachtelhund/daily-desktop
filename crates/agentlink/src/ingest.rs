//! The agent-bridge ingest schema, version `v1`: what the user's agent pushes with
//! `nod ingest mail|calendar --json <file|->` or the `ingest.mail` / `ingest.calendar` methods.
//!
//! This module is pure: it parses and validates a payload into core domain items and reports
//! precise errors (`items[3].date: …`). Writing to the cache is the app's job.
//!
//! ```json
//! { "schema": "v1", "source": "gmail", "mode": "merge",
//!   "items": [ { "id": "m-1", "thread_id": "t-1",
//!                "from": { "name": "Ada Example", "email": "ada@example.com" },
//!                "to": [ { "email": "me@example.com" } ],
//!                "subject": "Quarterly plan", "snippet": "Short preview",
//!                "body_text": "Plain text body", "date": "2026-12-08T09:30:00Z",
//!                "unread": true, "starred": false, "labels": ["INBOX"] } ],
//!   "deleted": ["m-0"] }
//! ```
//!
//! Rules: every item has a unique `id`; upserts are idempotent by id; `mode: "replace"` makes the
//! batch the complete set (for calendar optionally only inside `window`); `deleted` lists ids to
//! remove (tombstones). Unknown fields are rejected so typos surface at once.

use chrono::{DateTime, Local, NaiveDate, TimeZone, Utc};
use daily_core::matters::{
    DoIt, MAX_SUGGESTED_ACTIONS, Matter, MatterSource, MatterSourceType, MatterState, NextStep,
    SuggestedAction, sort_matters,
};
use daily_core::text::decode_entities;
use daily_core::{
    ActionField, ActionStatus, AgentAction, AgentItem, AgentKind, AgentResult, ArcItem, ArcKind,
    Attendance, CalendarEvent, FieldType, MailItem, Proposal, ProposalAction, ProposalActionType,
    Recipient, ResultStatus, Window,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashSet;

pub mod sources;

pub use sources::{
    ItemsBatch, SourcesBatch, parse_items, parse_sources, sample_items, sample_sources,
};

pub const SCHEMA: &str = "v1";
/// Largest accepted payload (the socket line limit follows it).
pub const MAX_PAYLOAD_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_ITEMS: usize = 5_000;
pub const MAX_DELETED: usize = 20_000;
pub const MAX_ID_LEN: usize = 512;
/// Bodies longer than this are cut (with a warning), not rejected.
pub const MAX_BODY_BYTES: usize = 256 * 1024;
pub const MAX_SNIPPET_CHARS: usize = 300;
pub const MAX_TEXT_CHARS: usize = 1_000;
pub const MAX_LABELS: usize = 50;
/// Errors listed before the rest are summarised.
const MAX_ERRORS: usize = 25;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Upsert the items, delete `deleted`, keep everything else.
    #[default]
    Merge,
    /// The items are the complete set: everything else is removed (calendar: inside `window`).
    Replace,
}

/// Extra v1 fields the core domain types do not carry; the app keeps them next to the item.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Meta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attendees_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MailBatch {
    pub source: Option<String>,
    pub mode: Mode,
    pub items: Vec<MailItem>,
    /// `(id, body_text)` for items that sent one.
    pub bodies: Vec<(String, String)>,
    pub meta: Vec<(String, Meta)>,
    pub deleted: Vec<String>,
    pub warnings: Vec<String>,
    /// Ids that sent `needs_reply` explicitly. For the others an existing item keeps its stored
    /// value (absent = keep); only new items get the default heuristic.
    pub needs_reply_given: HashSet<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EventBatch {
    pub source: Option<String>,
    pub mode: Mode,
    pub items: Vec<CalendarEvent>,
    pub meta: Vec<(String, Meta)>,
    pub deleted: Vec<String>,
    /// For `replace`: only events overlapping this window are replaced.
    pub window: Option<Window>,
    pub warnings: Vec<String>,
    /// Ids that sent `response` explicitly (absent = keep the stored attendance).
    pub response_given: HashSet<String>,
}

impl Meta {
    /// Field by field: what the new push sent wins, what it left out is kept.
    pub fn merged_over(self, old: Meta) -> Meta {
        Meta {
            source: self.source.or(old.source),
            labels: if self.labels.is_empty() {
                old.labels
            } else {
                self.labels
            },
            to_count: self.to_count.or(old.to_count),
            attendees_count: self.attendees_count.or(old.attendees_count),
            color: self.color.or(old.color),
        }
    }
}

/// Every problem found, each prefixed with its JSON path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IngestError {
    pub errors: Vec<String>,
}

impl std::fmt::Display for IngestError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "invalid {SCHEMA} payload: {}", self.errors.join("; "))
    }
}

impl std::error::Error for IngestError {}

struct Errs(Vec<String>);

impl Errs {
    fn push(&mut self, path: impl std::fmt::Display, msg: impl std::fmt::Display) {
        self.0.push(format!("{path}: {msg}"));
    }
    fn finish(mut self) -> Result<(), IngestError> {
        if self.0.is_empty() {
            return Ok(());
        }
        if self.0.len() > MAX_ERRORS {
            let more = self.0.len() - MAX_ERRORS;
            self.0.truncate(MAX_ERRORS);
            self.0.push(format!("… and {more} more"));
        }
        Err(IngestError { errors: self.0 })
    }
}

// ---------------------------------------------------------------------------
// Wire types (strict)
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    schema: Option<String>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    mode: Mode,
    #[serde(default)]
    items: Vec<Value>,
    #[serde(default)]
    deleted: Vec<String>,
    #[serde(default)]
    window: Option<WindowV1>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WindowV1 {
    from: String,
    to: String,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum PersonV1 {
    Full {
        #[serde(default)]
        name: Option<String>,
        email: String,
    },
    Email(String),
}

impl PersonV1 {
    fn email(&self) -> &str {
        match self {
            Self::Full { email, .. } | Self::Email(email) => email,
        }
    }
    fn name(&self) -> Option<&str> {
        match self {
            Self::Full { name, .. } => name.as_deref().filter(|n| !n.trim().is_empty()),
            Self::Email(_) => None,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MailV1 {
    id: String,
    #[serde(default)]
    thread_id: Option<String>,
    from: PersonV1,
    #[serde(default)]
    to: Vec<PersonV1>,
    #[serde(default)]
    subject: String,
    #[serde(default)]
    snippet: Option<String>,
    #[serde(default)]
    body_text: Option<String>,
    date: String,
    #[serde(default)]
    unread: bool,
    #[serde(default)]
    starred: bool,
    #[serde(default)]
    labels: Vec<String>,
    /// Optional: defaults to `unread`.
    #[serde(default)]
    needs_reply: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EventV1 {
    id: String,
    #[serde(default)]
    calendar: String,
    #[serde(default)]
    title: String,
    start: String,
    end: String,
    #[serde(default)]
    all_day: bool,
    #[serde(default)]
    location: Option<String>,
    #[serde(default)]
    attendees_count: Option<u32>,
    #[serde(default)]
    meeting_url: Option<String>,
    #[serde(default)]
    color: Option<String>,
    /// Optional: accepted | tentative | declined | needs_action | organizer (default accepted).
    #[serde(default)]
    response: Option<Attendance>,
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// RFC 3339 timestamp, or a bare `YYYY-MM-DD` date (local midnight; for all-day events).
pub fn parse_time(s: &str) -> Result<DateTime<Utc>, String> {
    if let Ok(t) = DateTime::parse_from_rfc3339(s) {
        return Ok(t.with_timezone(&Utc));
    }
    if let Ok(d) = NaiveDate::parse_from_str(s, "%Y-%m-%d") {
        let midnight = d.and_hms_opt(0, 0, 0).ok_or("invalid date")?;
        return Local
            .from_local_datetime(&midnight)
            .earliest()
            .map(|t| t.with_timezone(&Utc))
            .ok_or_else(|| format!("{s:?} does not exist in the local time zone"));
    }
    Err(format!(
        "{s:?} is not an RFC 3339 timestamp (e.g. 2026-12-08T09:30:00Z) or a YYYY-MM-DD date"
    ))
}

fn cut_chars(s: &str, max: usize) -> (String, bool) {
    match s.char_indices().nth(max) {
        Some((i, _)) => (s[..i].to_owned(), true),
        None => (s.to_owned(), false),
    }
}

fn cut_bytes(s: &str, max: usize) -> (String, bool) {
    if s.len() <= max {
        return (s.to_owned(), false);
    }
    let mut i = max;
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    (s[..i].to_owned(), true)
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn check_id(e: &mut Errs, path: &str, id: &str, seen: &mut HashSet<String>) {
    if id.trim().is_empty() {
        e.push(path, "must not be empty");
    } else if id.len() > MAX_ID_LEN {
        e.push(path, format!("longer than {MAX_ID_LEN} bytes"));
    } else if id.chars().any(char::is_control) {
        e.push(path, "contains control characters");
    } else if !seen.insert(id.to_owned()) {
        e.push(path, format!("duplicate id {id:?} in this batch"));
    }
}

fn check_source(e: &mut Errs, source: &Option<String>) {
    if let Some(s) = source
        && (s.is_empty()
            || s.len() > 32
            || !s
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "-_.".contains(c)))
    {
        e.push(
            "source",
            "use a short lowercase name such as \"gmail\" or \"gcal\"",
        );
    }
}

fn envelope(v: &Value, e: &mut Errs) -> Option<Envelope> {
    let Value::Object(_) = v else {
        e.push("$", "expected a JSON object");
        return None;
    };
    match serde_json::from_value::<Envelope>(v.clone()) {
        Ok(env) => {
            match env.schema.as_deref() {
                Some(SCHEMA) => {}
                Some(other) => e.push(
                    "schema",
                    format!("unsupported version {other:?}; this Nod speaks \"{SCHEMA}\""),
                ),
                None => e.push("schema", format!("missing; set \"schema\": \"{SCHEMA}\"")),
            }
            check_source(e, &env.source);
            if env.items.len() > MAX_ITEMS {
                e.push(
                    "items",
                    format!(
                        "{} items; at most {MAX_ITEMS} per batch (send several batches with mode \"merge\")",
                        env.items.len()
                    ),
                );
            }
            if env.deleted.len() > MAX_DELETED {
                e.push("deleted", format!("at most {MAX_DELETED} ids per batch"));
            }
            Some(env)
        }
        Err(err) => {
            e.push("$", err);
            None
        }
    }
}

fn item_err(e: &mut Errs, i: usize, err: serde_json::Error) {
    e.push(format!("items[{i}]"), err);
}

fn tombstones(e: &mut Errs, deleted: Vec<String>, ids: &HashSet<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    for (i, id) in deleted.iter().enumerate() {
        let p = format!("deleted[{i}]");
        if id.trim().is_empty() || id.len() > MAX_ID_LEN {
            e.push(&p, "invalid id");
        } else if ids.contains(id) {
            e.push(&p, format!("{id:?} is both in items and deleted"));
        }
        seen.insert(id.as_str());
    }
    let mut v: Vec<String> = seen.into_iter().map(str::to_owned).collect();
    v.sort();
    v
}

// ---------------------------------------------------------------------------
// Mail
// ---------------------------------------------------------------------------

/// Validate a mail payload.
pub fn parse_mail(v: &Value) -> Result<MailBatch, IngestError> {
    let mut e = Errs(Vec::new());
    let mut needs_reply_given = HashSet::new();
    let Some(env) = envelope(v, &mut e) else {
        return Err(IngestError { errors: e.0 });
    };
    if env.window.is_some() {
        e.push("window", "only calendar payloads take a window");
    }
    let mut warnings = Vec::new();
    let mut ids = HashSet::new();
    let mut items = Vec::with_capacity(env.items.len());
    let mut bodies = Vec::new();
    let mut meta = Vec::new();
    for (i, raw) in env.items.into_iter().enumerate() {
        let m: MailV1 = match serde_json::from_value(raw) {
            Ok(m) => m,
            Err(err) => {
                item_err(&mut e, i, err);
                continue;
            }
        };
        let p = |f: &str| format!("items[{i}].{f}");
        check_id(&mut e, &p("id"), &m.id, &mut ids);
        let received = match parse_time(&m.date) {
            Ok(t) => t,
            Err(msg) => {
                e.push(p("date"), msg);
                continue;
            }
        };
        let email = m.from.email().trim();
        if !email.contains('@') || email.len() > 320 {
            e.push(p("from.email"), "not an email address");
        }
        for (j, t) in m.to.iter().enumerate() {
            if !t.email().contains('@') {
                e.push(p(&format!("to[{j}].email")), "not an email address");
            }
        }
        if m.labels.len() > MAX_LABELS {
            e.push(p("labels"), format!("at most {MAX_LABELS} labels"));
        }
        let (subject, cut_s) = cut_chars(&one_line(&decode_entities(&m.subject)), MAX_TEXT_CHARS);
        let body = m
            .body_text
            .as_deref()
            .map(|b| cut_bytes(&decode_entities(b), MAX_BODY_BYTES));
        if cut_s {
            warnings.push(format!(
                "{}: subject cut to {MAX_TEXT_CHARS} chars",
                p("subject")
            ));
        }
        if body.as_ref().is_some_and(|(_, c)| *c) {
            warnings.push(format!(
                "{}: body cut to {MAX_BODY_BYTES} bytes",
                p("body_text")
            ));
        }
        let snippet_src = m
            .snippet
            .as_deref()
            .map(decode_entities)
            .or(body.as_ref().map(|(b, _)| b.as_str().into()))
            .unwrap_or_default();
        let (snippet, _) = cut_chars(&one_line(&snippet_src), MAX_SNIPPET_CHARS);
        let mailbox =
            if m.labels.iter().any(|l| l.eq_ignore_ascii_case("INBOX")) || m.labels.is_empty() {
                "INBOX".to_owned()
            } else {
                m.labels[0].clone()
            };
        let from_name = m
            .from
            .name()
            .map(|n| cut_chars(&one_line(&decode_entities(n)), 200).0)
            .unwrap_or_else(|| email.to_owned());
        if let Some((b, _)) = body {
            bodies.push((m.id.clone(), b));
        }
        if m.needs_reply.is_some() {
            needs_reply_given.insert(m.id.clone());
        }
        let needs_reply = m
            .needs_reply
            .unwrap_or_else(|| m.unread && !is_automated(email, &m.labels));
        let mt = Meta {
            source: env.source.clone(),
            labels: m.labels.into_iter().take(MAX_LABELS).collect(),
            to_count: (!m.to.is_empty()).then_some(m.to.len() as u32),
            ..Meta::default()
        };
        meta.push((m.id.clone(), mt));
        items.push(MailItem {
            needs_reply,
            id: m.id,
            thread_id: m.thread_id.filter(|t| !t.is_empty()),
            from_name,
            from_addr: email.to_owned(),
            subject,
            snippet,
            received,
            unread: m.unread,
            flagged: m.starred,
            mailbox,
        });
    }
    let deleted = tombstones(&mut e, env.deleted, &ids);
    e.finish()?;
    Ok(MailBatch {
        source: env.source,
        mode: env.mode,
        items,
        bodies,
        meta,
        deleted,
        warnings,
        needs_reply_given,
    })
}

// ---------------------------------------------------------------------------
// Calendar
// ---------------------------------------------------------------------------

fn valid_color(c: &str) -> bool {
    let h = c.strip_prefix('#').unwrap_or("");
    (h.len() == 6 || h.len() == 3) && h.chars().all(|c| c.is_ascii_hexdigit())
}

/// Validate a calendar payload.
pub fn parse_events(v: &Value) -> Result<EventBatch, IngestError> {
    let mut e = Errs(Vec::new());
    let mut response_given = HashSet::new();
    let Some(env) = envelope(v, &mut e) else {
        return Err(IngestError { errors: e.0 });
    };
    let window = match &env.window {
        None => None,
        Some(w) => match (parse_time(&w.from), parse_time(&w.to)) {
            (Ok(from), Ok(to)) if from < to => Some(Window { from, to }),
            (Ok(_), Ok(_)) => {
                e.push("window", "from must be before to");
                None
            }
            (a, b) => {
                for (f, r) in [("window.from", a), ("window.to", b)] {
                    if let Err(msg) = r {
                        e.push(f, msg);
                    }
                }
                None
            }
        },
    };
    if window.is_some() && env.mode != Mode::Replace {
        e.push("window", "only used with mode \"replace\"");
    }
    let mut warnings = Vec::new();
    let mut ids = HashSet::new();
    let mut items = Vec::with_capacity(env.items.len());
    let mut meta = Vec::new();
    for (i, raw) in env.items.into_iter().enumerate() {
        let ev: EventV1 = match serde_json::from_value(raw) {
            Ok(ev) => ev,
            Err(err) => {
                item_err(&mut e, i, err);
                continue;
            }
        };
        let p = |f: &str| format!("items[{i}].{f}");
        check_id(&mut e, &p("id"), &ev.id, &mut ids);
        let (start, end) = match (parse_time(&ev.start), parse_time(&ev.end)) {
            (Ok(s), Ok(t)) => (s, t),
            (a, b) => {
                for (f, r) in [("start", a), ("end", b)] {
                    if let Err(msg) = r {
                        e.push(p(f), msg);
                    }
                }
                continue;
            }
        };
        if end < start {
            e.push(p("end"), "is before start");
        }
        // An all-day event sent with end == start (an inclusive end date) lasts that day; a
        // zero-length event falls out of every day's window.
        let end = if ev.all_day && end <= start {
            start + chrono::Duration::days(1)
        } else {
            end
        };
        if let Some(u) = &ev.meeting_url
            && !u.starts_with("https://")
        {
            e.push(p("meeting_url"), "must be an https:// URL");
        }
        if let Some(c) = &ev.color
            && !valid_color(c)
        {
            e.push(p("color"), "must be a hex colour like #00f0ff");
        }
        let (title, cut) = cut_chars(&one_line(&decode_entities(&ev.title)), MAX_TEXT_CHARS);
        if cut {
            warnings.push(format!(
                "{}: title cut to {MAX_TEXT_CHARS} chars",
                p("title")
            ));
        }
        meta.push((
            ev.id.clone(),
            Meta {
                source: env.source.clone(),
                attendees_count: ev.attendees_count,
                color: ev.color.map(|c| c.to_ascii_lowercase()),
                ..Meta::default()
            },
        ));
        if ev.response.is_some() {
            response_given.insert(ev.id.clone());
        }
        items.push(CalendarEvent {
            id: ev.id,
            calendar: if ev.calendar.trim().is_empty() {
                "Calendar".to_owned()
            } else {
                cut_chars(&one_line(&ev.calendar), 200).0
            },
            title,
            start,
            end,
            all_day: ev.all_day,
            location: ev
                .location
                .map(|l| decode_entities(&l).trim().to_owned())
                .filter(|l| !l.is_empty()),
            video_url: ev.meeting_url,
            attendance: ev.response.unwrap_or(Attendance::Accepted),
        });
    }
    let deleted = tombstones(&mut e, env.deleted, &ids);
    e.finish()?;
    Ok(EventBatch {
        source: env.source,
        mode: env.mode,
        items,
        meta,
        deleted,
        window,
        warnings,
        response_given,
    })
}

/// A fabricated example payload (SETUP.md, tests). Never real data.
/// Sender local parts that never expect a reply.
const AUTOMATED_SENDERS: [&str; 7] = [
    "noreply",
    "no-reply",
    "donotreply",
    "do-not-reply",
    "notifications",
    "newsletter",
    "mailer-daemon",
];

/// Gmail category labels for bulk mail.
const AUTOMATED_LABELS: [&str; 4] = [
    "CATEGORY_PROMOTIONS",
    "CATEGORY_UPDATES",
    "CATEGORY_FORUMS",
    "CATEGORY_SOCIAL",
];

/// Mail that does not want a reply even when unread: automated senders
/// (`noreply@`, `notifications@`, `newsletter@`, `mailer-daemon@`, also as `noreply+x@` or
/// `x.noreply@`) or Gmail's bulk categories. Used only when the agent omits `needs_reply`.
pub fn is_automated(email: &str, labels: &[String]) -> bool {
    let local = email
        .rsplit_once('@')
        .map_or(email, |(l, _)| l)
        .to_ascii_lowercase();
    let local = local.split('+').next().unwrap_or("");
    let sender = AUTOMATED_SENDERS.iter().any(|p| {
        local == *p
            || local.split(['.', '_', '-']).any(|part| part == *p)
            || local.ends_with(&format!("-{p}"))
            || local.ends_with(&format!(".{p}"))
            || local.starts_with(&format!("{p}-"))
            || local.starts_with(&format!("{p}."))
    });
    sender
        || labels
            .iter()
            .any(|l| AUTOMATED_LABELS.iter().any(|a| l.eq_ignore_ascii_case(a)))
}

pub fn sample_mail() -> Value {
    serde_json::json!({
        "schema": SCHEMA,
        "source": "gmail",
        "mode": "merge",
        "items": [{
            "id": "msg-18c2f0a1",
            "thread_id": "thr-18c2f0a1",
            "from": { "name": "Ada Example", "email": "ada@example.com" },
            "to": [{ "name": "You", "email": "you@example.com" }],
            "subject": "Draft of the Q1 roadmap",
            "snippet": "Could you look at the timeline before Friday?",
            "body_text": "Hi,\n\nCould you look at the timeline before Friday?\n\nAda",
            "date": "2026-12-08T09:30:00Z",
            "unread": true,
            "starred": false,
            "labels": ["INBOX", "IMPORTANT"]
        }],
        "deleted": ["msg-17aa0b22"]
    })
}

/// A fabricated example payload (SETUP.md, tests). Never real data.
pub fn sample_calendar() -> Value {
    serde_json::json!({
        "schema": SCHEMA,
        "source": "gcal",
        "mode": "replace",
        "window": { "from": "2026-12-07T00:00:00Z", "to": "2026-12-22T00:00:00Z" },
        "items": [{
            "id": "evt-5k2m9",
            "calendar": "Work",
            "title": "Design review",
            "start": "2026-12-08T13:00:00Z",
            "end": "2026-12-08T13:45:00Z",
            "all_day": false,
            "location": "Room 4",
            "attendees_count": 5,
            "meeting_url": "https://meet.example.com/abc-defg-hij",
            "color": "#8a2bff"
        }, {
            "id": "evt-7q1x0",
            "calendar": "Personal",
            "title": "Dentist",
            "start": "2026-12-09",
            "end": "2026-12-10",
            "all_day": true
        }]
    })
}

/// Wrap ingest params for the command framing (`{"cmd":"ingest_mail","batch":{…}}`).
pub fn as_params(batch: Value) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("batch".into(), batch);
    m
}

// ---------------------------------------------------------------------------
// Arc (read-only projects and sites)
// ---------------------------------------------------------------------------

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ArcV1 {
    id: String,
    kind: ArcKind,
    name: String,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    phase: Option<String>,
    #[serde(default)]
    next_step: Option<String>,
    #[serde(default)]
    due: Option<String>,
    #[serde(default)]
    owner: Option<String>,
    #[serde(default)]
    site: Option<String>,
    #[serde(default)]
    updated_at: Option<String>,
    url: String,
}

/// A validated Arc payload.
#[derive(Debug, Clone, PartialEq)]
pub struct ArcBatch {
    pub source: Option<String>,
    pub mode: Mode,
    pub items: Vec<ArcItem>,
    pub deleted: Vec<String>,
    pub warnings: Vec<String>,
}

/// Is `base` usable as the Arc URL prefix (`https://host/`)?
pub fn valid_arc_base(base: &str) -> bool {
    base.starts_with("https://")
        && base.ends_with('/')
        && base.len() > "https://x/".len()
        && !base.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// An agent's message text (result / proposal summary): entities decoded,
/// line endings normalized, outer whitespace trimmed, cut at `max` chars.
/// Line breaks are kept: the text is markdown by default (lists, paragraphs).
fn message(s: Option<String>, max: usize) -> Option<String> {
    s.map(|x| {
        let t = decode_entities(&x)
            .replace("\r\n", "\n")
            .replace('\r', "\n");
        cut_chars(t.trim(), max).0
    })
    .filter(|x| !x.is_empty())
}

fn short(s: Option<String>, max: usize) -> Option<String> {
    s.map(|x| cut_chars(&one_line(&decode_entities(&x)), max).0)
        .filter(|x| !x.is_empty())
}

/// Validate an Arc payload. `base` is the allowed URL prefix configured on this Mac
/// (`nod sources configure arc --base-url`); items whose `url` does not start with it are
/// rejected with a warning (the rest of the batch still lands).
pub fn parse_arc(v: &Value, base: Option<&str>) -> Result<ArcBatch, IngestError> {
    let mut e = Errs(Vec::new());
    let Some(env) = envelope(v, &mut e) else {
        return Err(IngestError { errors: e.0 });
    };
    let base = match base {
        Some(b) if valid_arc_base(b) => Some(b),
        _ => {
            e.push(
                "$",
                "the Arc base URL is not configured on this Mac: run `nod sources configure arc --base-url https://<arc host>/` first",
            );
            None
        }
    };
    if env.window.is_some() {
        e.push("window", "not used for arc");
    }
    let mut warnings = Vec::new();
    let mut ids = HashSet::new();
    let mut items = Vec::with_capacity(env.items.len());
    for (i, raw) in env.items.into_iter().enumerate() {
        let a: ArcV1 = match serde_json::from_value(raw) {
            Ok(a) => a,
            Err(err) => {
                item_err(&mut e, i, err);
                continue;
            }
        };
        let p = |f: &str| format!("items[{i}].{f}");
        check_id(&mut e, &p("id"), &a.id, &mut ids);
        let name = cut_chars(&one_line(&decode_entities(&a.name)), MAX_TEXT_CHARS).0;
        if name.is_empty() {
            e.push(p("name"), "must not be empty");
        }
        let mut due_all_day = false;
        let due = match a.due.as_deref() {
            None => None,
            Some(d) => {
                due_all_day = NaiveDate::parse_from_str(d, "%Y-%m-%d").is_ok();
                match parse_time(d) {
                    Ok(t) => Some(t),
                    Err(m) => {
                        e.push(p("due"), m);
                        None
                    }
                }
            }
        };
        let updated_at = match a.updated_at.as_deref() {
            None => None,
            Some(d) => match DateTime::parse_from_rfc3339(d) {
                Ok(t) => Some(t.with_timezone(&Utc)),
                Err(_) => {
                    e.push(
                        p("updated_at"),
                        format!("{d:?} is not an RFC 3339 timestamp"),
                    );
                    None
                }
            },
        };
        if let Some(b) = base
            && (!a.url.starts_with(b)
                || a.url.len() > 2048
                || a.url.chars().any(|c| c.is_whitespace() || c.is_control()))
        {
            warnings.push(format!(
                "{}: rejected, the url is not an Arc link on the configured host",
                p("url")
            ));
            ids.remove(&a.id);
            continue;
        }
        items.push(ArcItem {
            id: a.id,
            kind: a.kind,
            name,
            status: short(a.status, 200),
            phase: short(a.phase, 200),
            next_step: short(a.next_step, MAX_TEXT_CHARS),
            due,
            due_all_day,
            owner: short(a.owner, 200),
            site: short(a.site, 200),
            updated_at,
            url: a.url,
        });
    }
    let deleted = tombstones(&mut e, env.deleted, &ids);
    e.finish()?;
    Ok(ArcBatch {
        source: env.source,
        mode: env.mode,
        items,
        deleted,
        warnings,
    })
}

/// Fabricated example payload (`base` is the configured Arc URL prefix).
pub fn sample_arc(base: &str) -> Value {
    serde_json::json!({
        "schema": "v1",
        "source": "arc",
        "mode": "replace",
        "items": [
            {
                "id": "proj-1042",
                "kind": "project",
                "name": "Battery retrofit, Example Street 12",
                "status": "active",
                "phase": "installation",
                "next_step": "Confirm inverter delivery date",
                "due": "2026-12-12",
                "owner": "Ada Example",
                "site": "Example Street 12",
                "updated_at": "2026-12-08T08:15:00Z",
                "url": format!("{base}projects/proj-1042")
            },
            {
                "id": "site-77",
                "kind": "site",
                "name": "Example Street 12",
                "status": "live",
                "url": format!("{base}sites/site-77")
            }
        ]
    })
}

// ---------------------------------------------------------------------------
// Matters (`nod ingest matters`): what is going on, abstracted by the agent
// ---------------------------------------------------------------------------

pub const MAX_MATTERS: usize = 200;
pub const MAX_MATTER_TITLE: usize = 200;
pub const MAX_MATTER_STATUS: usize = 300;
pub const MAX_MATTER_STEPS: usize = 20;
pub const MAX_MATTER_SOURCES: usize = 30;
const MAX_MATTER_TAGS: usize = 20;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MattersEnvelope {
    schema: Option<String>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    mode: Mode,
    #[serde(default)]
    generated_at: Option<String>,
    #[serde(default)]
    items: Vec<Value>,
    #[serde(default)]
    deleted: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StepV1 {
    id: String,
    text: String,
    #[serde(default)]
    done: bool,
    #[serde(default)]
    do_it: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DoItV1 {
    label: String,
    preview: String,
}

/// A matter's evidence ref: `{source_id, id, label?}` (0.6.0) or the legacy
/// `{type, ref, label, url?}`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MatterSourceV1 {
    #[serde(default)]
    source_id: Option<String>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default, rename = "type")]
    kind: Option<MatterSourceType>,
    #[serde(default, rename = "ref")]
    reference: Option<String>,
    #[serde(default)]
    label: Option<String>,
    #[serde(default)]
    url: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MatterV1 {
    id: String,
    title: String,
    status: String,
    state: MatterState,
    priority: u32,
    #[serde(default)]
    phase: Option<String>,
    #[serde(default)]
    progress: Option<f64>,
    #[serde(default)]
    blocking: Option<String>,
    #[serde(default)]
    waiting_on: Option<String>,
    /// v0.10.10: since when it waits on `waiting_on` (RFC 3339); absent = Nod keeps the clock.
    #[serde(default)]
    waiting_since: Option<String>,
    #[serde(default)]
    next_steps: Vec<StepV1>,
    #[serde(default)]
    do_it: Option<DoItV1>,
    #[serde(default)]
    due: Option<String>,
    updated_at: String,
    #[serde(default)]
    sources: Vec<MatterSourceV1>,
    #[serde(default)]
    tags: Vec<String>,
    /// Agent-defined actions, upserted by id over the stored ones (absent = keep them).
    #[serde(default)]
    actions: Option<Vec<Value>>,
    /// v0.8.0: reopen a matter the user closed (else Nod keeps it closed).
    #[serde(default)]
    reopen: bool,
    /// v0.8.2: common | rare | epic | legendary (missing or unknown: common).
    #[serde(default)]
    rarity: Option<String>,
    /// v0.10.2: one-tap actions for Act, `[{label, prompt}]` (see [`suggested_actions`]).
    #[serde(default)]
    suggested_actions: Option<Vec<Value>>,
}

/// A matter's `suggested_actions` (v0.10.2), leniently: entries that are not
/// `{label, prompt?}` objects or have a blank label are skipped, labels and prompts are
/// trimmed and capped, and only the first [`MAX_SUGGESTED_ACTIONS`] are kept, each with a
/// warning, never an error (an older or sloppy agent must not lose its whole push).
pub fn suggested_actions(
    matter_id: &str,
    raw: Option<Vec<Value>>,
    warnings: &mut Vec<String>,
) -> Vec<SuggestedAction> {
    let mut out = Vec::new();
    let raw = raw.unwrap_or_default();
    for (j, v) in raw.iter().enumerate() {
        let label = v.get("label").and_then(Value::as_str);
        let prompt = v.get("prompt").and_then(Value::as_str).unwrap_or("");
        match label.and_then(|l| SuggestedAction::clean(&decode_entities(l), prompt)) {
            Some(a) if out.len() < MAX_SUGGESTED_ACTIONS => out.push(a),
            Some(_) => {
                warnings.push(format!(
                    "{matter_id}: suggested_actions has {} entries; kept the first {MAX_SUGGESTED_ACTIONS}",
                    raw.len()
                ));
                break;
            }
            None => warnings.push(format!(
                "{matter_id}: suggested_actions[{j}] needs a non-empty \"label\"; skipped"
            )),
        }
    }
    out
}

/// A validated matters payload.
#[derive(Debug, Clone, PartialEq)]
pub struct MattersBatch {
    pub source: Option<String>,
    pub mode: Mode,
    pub generated_at: Option<DateTime<Utc>>,
    pub items: Vec<Matter>,
    pub deleted: Vec<String>,
    pub warnings: Vec<String>,
    /// Matter id -> action updates (`items[].actions`), merged over the stored actions by id
    /// (the matters in `items` carry `actions: []`).
    pub actions: std::collections::BTreeMap<String, Vec<ActionUpdate>>,
    /// Matter ids pushed with `"reopen": true` (v0.8.0; see [`reopens`]).
    pub reopen: std::collections::BTreeSet<String>,
}

/// Prefix of a matter status that reopens a matter the user closed.
pub const REOPENED_PREFIX: &str = "Reopened:";

/// Does this pushed matter reopen one the user closed? Only `"reopen": true` or a status
/// starting with "Reopened:" (v0.8.0 "closed stays closed").
pub fn reopens(b: &MattersBatch, m: &Matter) -> bool {
    b.reopen.contains(&m.id) || m.status.trim_start().starts_with(REOPENED_PREFIX)
}

/// One-line text: entities decoded, whitespace collapsed; error when longer than `max` chars
/// (titles and statuses are the agent's own abstraction: too long is a mistake, not cut).
fn line(e: &mut Errs, path: &str, s: &str, max: usize, required: bool) -> String {
    let t = one_line(&decode_entities(s));
    if required && t.is_empty() {
        e.push(path, "must not be empty");
    } else if t.chars().count() > max {
        e.push(path, format!("longer than {max} characters"));
    }
    t
}

fn opt_line(e: &mut Errs, path: &str, s: Option<String>, max: usize) -> Option<String> {
    s.map(|s| line(e, path, &s, max, false))
        .filter(|s| !s.is_empty())
}

/// Validate a `nod ingest matters` payload. `replace` replaces the whole set.
pub fn parse_matters(v: &Value) -> Result<MattersBatch, IngestError> {
    let mut e = Errs(Vec::new());
    let Value::Object(_) = v else {
        e.push("$", "expected a JSON object");
        return Err(IngestError { errors: e.0 });
    };
    let env: MattersEnvelope = match serde_json::from_value(v.clone()) {
        Ok(env) => env,
        Err(err) => {
            e.push("$", err);
            return Err(IngestError { errors: e.0 });
        }
    };
    match env.schema.as_deref() {
        Some(SCHEMA) => {}
        Some(other) => e.push(
            "schema",
            format!("unsupported version {other:?}; this Nod speaks \"{SCHEMA}\""),
        ),
        None => e.push("schema", format!("missing; set \"schema\": \"{SCHEMA}\"")),
    }
    check_source(&mut e, &env.source);
    if env.items.len() > MAX_MATTERS {
        e.push(
            "items",
            format!("{} matters; at most {MAX_MATTERS}", env.items.len()),
        );
    }
    if env.deleted.len() > MAX_DELETED {
        e.push("deleted", format!("at most {MAX_DELETED} ids per batch"));
    }
    let generated_at =
        env.generated_at
            .as_deref()
            .and_then(|g| match DateTime::parse_from_rfc3339(g) {
                Ok(t) => Some(t.with_timezone(&Utc)),
                Err(_) => {
                    e.push(
                        "generated_at",
                        format!("{g:?} is not an RFC 3339 timestamp"),
                    );
                    None
                }
            });
    let mut ids = HashSet::new();
    let mut items = Vec::with_capacity(env.items.len().min(MAX_MATTERS));
    let mut warnings = Vec::new();
    let mut actions = std::collections::BTreeMap::new();
    let mut reopen = std::collections::BTreeSet::new();
    for (i, raw) in env.items.into_iter().enumerate().take(MAX_MATTERS) {
        let m: MatterV1 = match serde_json::from_value(raw) {
            Ok(m) => m,
            Err(err) => {
                item_err(&mut e, i, err);
                continue;
            }
        };
        let p = |f: &str| format!("items[{i}].{f}");
        check_id(&mut e, &p("id"), &m.id, &mut ids);
        let title = line(&mut e, &p("title"), &m.title, MAX_MATTER_TITLE, true);
        let status = line(&mut e, &p("status"), &m.status, MAX_MATTER_STATUS, true);
        let progress_permille = match m.progress {
            None => None,
            Some(x) if (0.0..=1.0).contains(&x) => Some((x * 1000.0).round() as u16),
            Some(_) => {
                e.push(p("progress"), "must be between 0.0 and 1.0");
                None
            }
        };
        let (due, due_all_day) = match m.due.as_deref() {
            None => (None, false),
            Some(d) => match parse_time(d) {
                Ok(t) => (Some(t), NaiveDate::parse_from_str(d, "%Y-%m-%d").is_ok()),
                Err(msg) => {
                    e.push(p("due"), msg);
                    (None, false)
                }
            },
        };
        let updated_at = match DateTime::parse_from_rfc3339(&m.updated_at) {
            Ok(t) => t.with_timezone(&Utc),
            Err(_) => {
                e.push(
                    p("updated_at"),
                    format!("{:?} is not an RFC 3339 timestamp", m.updated_at),
                );
                Utc::now()
            }
        };
        if m.next_steps.len() > MAX_MATTER_STEPS {
            e.push(p("next_steps"), format!("at most {MAX_MATTER_STEPS} steps"));
        }
        let mut step_ids = HashSet::new();
        let next_steps = m
            .next_steps
            .into_iter()
            .take(MAX_MATTER_STEPS)
            .enumerate()
            .map(|(j, s)| {
                check_id(
                    &mut e,
                    &p(&format!("next_steps[{j}].id")),
                    &s.id,
                    &mut step_ids,
                );
                NextStep {
                    text: line(
                        &mut e,
                        &p(&format!("next_steps[{j}].text")),
                        &s.text,
                        MAX_MATTER_STATUS,
                        true,
                    ),
                    id: s.id,
                    done: s.done,
                    do_it: s.do_it,
                }
            })
            .collect();
        let do_it = m.do_it.map(|d| DoIt {
            label: line(&mut e, &p("do_it.label"), &d.label, 60, true),
            preview: line(
                &mut e,
                &p("do_it.preview"),
                &d.preview,
                MAX_TEXT_CHARS,
                true,
            ),
        });
        if m.sources.len() > MAX_MATTER_SOURCES {
            e.push(
                p("sources"),
                format!("at most {MAX_MATTER_SOURCES} sources"),
            );
        }
        let sources = m
            .sources
            .into_iter()
            .take(MAX_MATTER_SOURCES)
            .enumerate()
            .map(|(j, s)| matter_ref(&mut e, &p(&format!("sources[{j}]")), s))
            .collect();
        if m.tags.len() > MAX_MATTER_TAGS {
            e.push(p("tags"), format!("at most {MAX_MATTER_TAGS} tags"));
        }
        let tags = m
            .tags
            .iter()
            .take(MAX_MATTER_TAGS)
            .map(|t| one_line(t))
            .filter(|t| !t.is_empty() && t.chars().count() <= 40)
            .collect();
        if let Some(raw) = &m.actions {
            if raw.len() > MAX_MATTER_ACTIONS {
                e.push(
                    p("actions"),
                    format!("at most {MAX_MATTER_ACTIONS} actions"),
                );
            }
            actions.insert(
                m.id.clone(),
                parse_actions(&p("actions"), raw, &mut warnings),
            );
        }
        if m.reopen {
            reopen.insert(m.id.clone());
        }
        let rarity = match m.rarity.as_deref() {
            None => daily_core::matters::Rarity::Common,
            Some(r) => daily_core::matters::Rarity::parse(r).unwrap_or_else(|| {
                warnings.push(format!(
                    "{}: rarity {r:?} unknown; read as common (common, rare, epic, legendary)",
                    m.id
                ));
                daily_core::matters::Rarity::Common
            }),
        };
        let suggested_actions = suggested_actions(&m.id, m.suggested_actions, &mut warnings);
        let waiting_since =
            m.waiting_since
                .as_deref()
                .and_then(|w| match DateTime::parse_from_rfc3339(w.trim()) {
                    Ok(t) => Some(t.with_timezone(&Utc)),
                    Err(_) => {
                        warnings.push(format!(
                            "{}: waiting_since {w:?} is not an RFC 3339 timestamp; ignored",
                            m.id
                        ));
                        None
                    }
                });
        items.push(Matter {
            rarity,
            suggested_actions,
            actions: Vec::new(),
            title,
            status,
            state: m.state,
            priority: m.priority,
            phase: opt_line(&mut e, &p("phase"), m.phase, 80),
            progress_permille,
            blocking: opt_line(&mut e, &p("blocking"), m.blocking, MAX_MATTER_STATUS),
            waiting_on: opt_line(&mut e, &p("waiting_on"), m.waiting_on, MAX_MATTER_TITLE),
            waiting_since,
            next_steps,
            do_it,
            due,
            due_all_day,
            updated_at,
            sources,
            tags,
            id: m.id,
        });
    }
    let deleted = tombstones(&mut e, env.deleted, &ids);
    e.finish()?;
    sort_matters(&mut items);
    Ok(MattersBatch {
        source: env.source,
        mode: env.mode,
        generated_at,
        items,
        deleted,
        warnings,
        actions,
        reopen,
    })
}

/// Validate one matter evidence ref (either wire form).
fn matter_ref(e: &mut Errs, path: &str, s: MatterSourceV1) -> MatterSource {
    let q = |f: &str| format!("{path}.{f}");
    check_link(e, &q("url"), &s.url);
    if let Some(sid) = s.source_id {
        // New form: {source_id, id, label?}.
        if s.kind.is_some() || s.reference.is_some() {
            e.push(
                path,
                "use either {source_id, id} or the legacy {type, ref}, not both",
            );
        }
        if !daily_core::sources::valid_source_id(&sid) {
            e.push(q("source_id"), format!("{sid:?} is not a source id"));
        }
        let id = s.id.unwrap_or_default();
        if id.trim().is_empty() || id.chars().count() > daily_core::sources::MAX_ITEM_ID {
            e.push(q("id"), "required: the item id within that source");
        }
        let label = s
            .label
            .map(|l| line(e, &q("label"), &l, MAX_MATTER_TITLE, false))
            .filter(|l| !l.is_empty())
            .unwrap_or_else(|| id.clone());
        return MatterSource {
            kind: daily_core::sources::ref_type_for(&sid, None),
            reference: id,
            label,
            url: s.url,
            source_id: Some(sid),
        };
    }
    if s.id.is_some() {
        e.push(q("id"), "needs source_id (or use the legacy {type, ref})");
    }
    let Some(kind) = s.kind else {
        e.push(
            path,
            "needs {source_id, id} or the legacy {type, ref, label}",
        );
        return MatterSource {
            kind: MatterSourceType::Other,
            reference: String::new(),
            label: String::new(),
            url: None,
            source_id: None,
        };
    };
    let reference = s.reference.unwrap_or_default();
    if reference.trim().is_empty() || reference.len() > MAX_ID_LEN {
        e.push(q("ref"), "must be a short, non-empty reference");
    }
    MatterSource {
        kind,
        label: line(
            e,
            &q("label"),
            s.label.as_deref().unwrap_or(""),
            MAX_MATTER_TITLE,
            true,
        ),
        reference,
        url: s.url,
        source_id: None,
    }
}

/// Fabricated example payload.
pub fn sample_matters() -> Value {
    serde_json::json!({
        "schema": "v1",
        "source": "agent",
        "mode": "replace",
        "generated_at": "2026-12-08T09:00:00Z",
        "items": [
            {
                "id": "m-example-grid",
                "title": "Example Street depot: grid connection",
                "status": "Waiting for the grid operator to confirm the connection date",
                "state": "waiting",
                "priority": 1,
                "phase": "Grid application",
                "progress": 0.4,
                "waiting_on": "Example Grid Co",
                "next_steps": [
                    {"id": "s1", "text": "Send the signed single-line diagram", "done": false, "do_it": true},
                    {"id": "s2", "text": "Call the site owner about access on Friday", "done": false}
                ],
                "do_it": {"label": "Do it for me", "preview": "Reply to the grid operator with the signed diagram and ask for a date"},
                "due": "2026-12-15",
                "updated_at": "2026-12-08T08:30:00Z",
                "sources": [
                    {"type": "thread", "ref": "thread-123", "label": "Grid operator thread", "url": "https://mail.example.invalid/thread/123"},
                    {"type": "arc", "ref": "site-77", "label": "Site 77"}
                ],
                "tags": ["bess"]
            }
        ]
    })
}

// ---------------------------------------------------------------------------
// Agent results (`nod ingest agent`)
// ---------------------------------------------------------------------------

/// Longest draft or editable text the agent may send.
pub const MAX_DRAFT_BYTES: usize = 64 * 1024;
/// An agent result's summary (and a proposal's) is the full text the matter
/// page shows, kept whole (v0.10.9; was 4000 / 1000 chars, cut silently).
/// Only a sanity bound, same size as a draft; cards shorten at render time.
pub const MAX_SUMMARY_CHARS: usize = MAX_DRAFT_BYTES;
/// Most actions in one proposal.
pub const MAX_PROPOSAL_ACTIONS: usize = 3;
/// Most actions on one matter.
pub const MAX_MATTER_ACTIONS: usize = 10;
/// Most hint actions in an `ask` answer.
pub const MAX_HINTS: usize = 10;

#[derive(Deserialize)]
struct AgentEnvelope {
    schema: Option<String>,
    #[serde(default)]
    source: Option<String>,
    #[serde(default)]
    items: Vec<Value>,
    /// Anything else at the top level (`kind`, `request_id` beside the envelope, ...): ignored
    /// with a note (v0.8.2; was a rejection).
    #[serde(flatten)]
    extra: Map<String, Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct HintV1 {
    title: String,
    #[serde(default)]
    detail: Option<String>,
    #[serde(default)]
    tag: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RecipientV1 {
    #[serde(default)]
    name: Option<String>,
    email: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ActionV1 {
    action_id: String,
    #[serde(rename = "type", default)]
    kind: Option<ProposalActionType>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    preview: Option<String>,
    #[serde(default)]
    editable_text: Option<String>,
    #[serde(default)]
    to: Option<Vec<RecipientV1>>,
    #[serde(default)]
    cc: Option<Vec<RecipientV1>>,
    #[serde(default)]
    subject: Option<String>,
    #[serde(default)]
    target: Option<AgentItem>,
    #[serde(default)]
    status: Option<ActionStatus>,
    #[serde(default)]
    link: Option<String>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    error_code: Option<String>,
    #[serde(default)]
    exec: Option<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProposalV1 {
    #[serde(default)]
    summary: Option<String>,
    /// Parsed one by one by [`parse_actions`] (a bad action is a warning).
    #[serde(default)]
    #[allow(dead_code, reason = "read from the raw payload")]
    actions: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct AgentV1 {
    request_id: String,
    kind: AgentKind,
    /// Required by the protocol; when missing, derived from the content (v0.8.2).
    #[serde(default)]
    status: Option<ResultStatus>,
    /// `markdown` (default) | `text` | `html`.
    #[serde(default)]
    format: Option<String>,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    draft: Option<String>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    link: Option<String>,
    #[serde(default)]
    actions: Option<Vec<HintV1>>,
    #[serde(default)]
    proposal: Option<ProposalV1>,
    #[serde(default)]
    matter_id: Option<String>,
    #[serde(default)]
    step_id: Option<String>,
    #[serde(default)]
    error_code: Option<String>,
    /// Parsed leniently by [`memory_change`]: a bad entry is a warning, not a rejection.
    #[serde(default)]
    memory_add: Option<Value>,
    #[serde(default)]
    memory_remove: Option<Value>,
}

/// One action update: fields the agent sent (absent = keep what Nod has). New-shape actions
/// fill `kind`..`danger`; legacy ones `legacy_type`..`exec` (normalized when merged).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActionUpdate {
    pub action_id: String,
    pub kind: Option<String>,
    pub label: Option<String>,
    pub description: Option<String>,
    pub params: Option<Value>,
    pub fields: Option<Vec<ActionField>>,
    pub confirm_text: Option<String>,
    pub danger: Option<bool>,
    pub legacy_type: Option<ProposalActionType>,
    pub title: Option<String>,
    pub preview: Option<String>,
    pub editable_text: Option<String>,
    pub to: Option<Vec<Recipient>>,
    pub cc: Option<Vec<Recipient>>,
    pub subject: Option<String>,
    pub target: Option<AgentItem>,
    pub exec: Option<Value>,
    pub status: Option<ActionStatus>,
    pub link: Option<String>,
    pub error: Option<String>,
    pub error_code: Option<String>,
    /// The action object as received, minus status/link/error/error_code.
    pub wire: Map<String, Value>,
}

/// One result update, merged over what Nod has for `request_id` ([`merge_result`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentUpdate {
    pub request_id: String,
    pub kind: AgentKind,
    pub status: ResultStatus,
    pub summary: Option<String>,
    pub draft: Option<String>,
    pub error: Option<String>,
    pub link: Option<String>,
    pub actions: Option<Vec<AgentAction>>,
    pub proposal_summary: Option<String>,
    pub proposal_actions: Option<Vec<ActionUpdate>>,
    pub matter_id: Option<String>,
    /// The matter step this result completes (Daily ticks it once an action is done/sent).
    pub step_id: Option<String>,
    pub error_code: Option<String>,
    /// `memory_add` / `memory_remove` (absent = keep everything).
    pub memory: Option<daily_core::matters::MemoryChange>,
    /// Actions and memory entries that were skipped or cut (the rest of the result is kept).
    pub item_warnings: Vec<String>,
    /// Tolerated slips (status derived, unknown format): reported in the ingest output only,
    /// never as a warning on the Activity row.
    pub notes: Vec<String>,
    /// `status` was missing and derived from the content: it never undoes a final status.
    pub status_derived: bool,
    /// The result's text format, when the agent named one (absent = keep; new = markdown).
    pub format: Option<daily_core::format::MessageFormat>,
}

/// A validated `nod ingest agent` payload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentBatch {
    pub items: Vec<AgentUpdate>,
    pub warnings: Vec<String>,
    /// Answers to connection tests (`kind: "ping"`): no tray row, no notification; they only
    /// count as "last answered".
    pub pings: Vec<PingAnswer>,
}

/// The agent answered a `ping`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PingAnswer {
    pub request_id: String,
    pub status: ResultStatus,
    pub error: Option<String>,
}

fn check_link(e: &mut Errs, path: &str, link: &Option<String>) {
    if let Some(l) = link
        && (!l.starts_with("https://")
            || l.len() > 2048
            || l.chars().any(|c| c.is_whitespace() || c.is_control()))
    {
        e.push(path, "must be an https:// URL");
    }
}

fn long_text(e: &mut Errs, path: &str, t: Option<String>) -> Option<String> {
    let t = t.map(|t| decode_entities(&t).into_owned())?;
    if t.len() > MAX_DRAFT_BYTES {
        e.push(path, format!("longer than {} KiB", MAX_DRAFT_BYTES / 1024));
    }
    Some(t)
}

/// Largest `exec` object (serialized) and deepest nesting.
pub const MAX_EXEC_BYTES: usize = 32 * 1024;
pub const MAX_EXEC_DEPTH: usize = 8;

fn depth(v: &Value) -> usize {
    match v {
        Value::Object(m) => 1 + m.values().map(depth).max().unwrap_or(0),
        Value::Array(a) => 1 + a.iter().map(depth).max().unwrap_or(0),
        _ => 0,
    }
}

/// `exec` is opaque: only its shape is checked (object, size, depth).
fn check_exec(e: &mut Errs, path: &str, v: &Value) {
    if !v.is_object() {
        e.push(path, "must be a JSON object");
    } else if serde_json::to_vec(v).map_or(usize::MAX, |b| b.len()) > MAX_EXEC_BYTES {
        e.push(path, format!("larger than {} KiB", MAX_EXEC_BYTES / 1024));
    } else if depth(v) > MAX_EXEC_DEPTH {
        e.push(path, format!("nested deeper than {MAX_EXEC_DEPTH} levels"));
    }
}

/// A short machine-readable code such as `proposal_expired`.
fn code(e: &mut Errs, path: &str, c: Option<String>) -> Option<String> {
    let c = c?;
    if c.is_empty()
        || c.len() > 64
        || !c
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '_')
    {
        e.push(
            path,
            "use a short snake_case code such as \"proposal_expired\"",
        );
    }
    Some(c)
}

/// v0.10.8: a proposing item (`do_it`, `fix`, `act`) without `proposal` whose top-level
/// `actions` are proposal actions (`id`/`label`/`kind`, never a hint's `title`), as proactive
/// sync pushes send them: read them as `proposal.actions`. Hints are left alone.
fn lift_proposal_actions(raw: &mut Value) {
    let Some(o) = raw.as_object_mut() else {
        return;
    };
    let proposes = matches!(
        o.get("kind").and_then(Value::as_str),
        Some("do_it" | "fix" | "act")
    );
    if !proposes || o.contains_key("proposal") {
        return;
    }
    let lift = o.get("actions").and_then(Value::as_array).is_some_and(|a| {
        !a.is_empty()
            && a.iter().all(|x| {
                x.as_object().is_some_and(|x| {
                    !x.contains_key("title") && (x.contains_key("id") || x.contains_key("label"))
                })
            })
    });
    if lift && let Some(actions) = o.remove("actions") {
        let summary = o.get("summary").cloned().unwrap_or(Value::Null);
        o.insert(
            "proposal".into(),
            serde_json::json!({ "summary": summary, "actions": actions }),
        );
    }
}

/// Validate a `nod ingest agent` payload. Whether each `request_id` is known is checked by
/// the app (unknown ones are warned about and ignored).
pub fn parse_agent(v: &Value) -> Result<AgentBatch, IngestError> {
    let mut e = Errs(Vec::new());
    let Value::Object(_) = v else {
        e.push("$", "expected a JSON object");
        return Err(IngestError { errors: e.0 });
    };
    let env: AgentEnvelope = match serde_json::from_value(v.clone()) {
        Ok(env) => env,
        Err(err) => {
            e.push("$", err);
            return Err(IngestError { errors: e.0 });
        }
    };
    match env.schema.as_deref() {
        Some(SCHEMA) => {}
        Some(other) => e.push("schema", format!("unsupported version {other:?}")),
        None => e.push("schema", format!("missing; set \"schema\": \"{SCHEMA}\"")),
    }
    if env.source.as_deref().is_some_and(|s| s != "agent") {
        e.push("source", "must be \"agent\"");
    }
    if env.items.len() > MAX_ITEMS {
        e.push("items", format!("at most {MAX_ITEMS} per batch"));
    }
    let mut batch_notes = Vec::new();
    if !env.extra.is_empty() {
        let keys: Vec<&str> = env.extra.keys().map(String::as_str).collect();
        batch_notes.push(format!(
            "top-level {} ignored: request_id, kind and status belong inside each item",
            keys.iter()
                .map(|k| format!("`{k}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    let mut ids = HashSet::new();
    let mut items = Vec::new();
    let mut pings = Vec::new();
    for (i, raw) in env.items.into_iter().enumerate() {
        if raw.get("kind").and_then(Value::as_str) == Some("ping") {
            let p = |f: &str| format!("items[{i}].{f}");
            let id = raw
                .get("request_id")
                .and_then(Value::as_str)
                .unwrap_or_default();
            check_id(&mut e, &p("request_id"), id, &mut ids);
            match raw
                .get("status")
                .cloned()
                .map(serde_json::from_value::<ResultStatus>)
            {
                Some(Ok(status)) => pings.push(PingAnswer {
                    request_id: id.to_owned(),
                    status,
                    error: short(
                        raw.get("error").and_then(Value::as_str).map(str::to_owned),
                        MAX_TEXT_CHARS,
                    ),
                }),
                _ => e.push(
                    p("status"),
                    "a ping answer needs status \"ok\" (or done/failed)",
                ),
            }
            continue;
        }
        let mut item_warnings = Vec::new();
        let mut raw = raw;
        lift_proposal_actions(&mut raw);
        let raw_actions: Vec<Value> = raw
            .pointer("/proposal/actions")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let a: AgentV1 = match serde_json::from_value(raw) {
            Ok(a) => a,
            Err(err) => {
                item_err(&mut e, i, err);
                continue;
            }
        };
        let p = |f: &str| format!("items[{i}].{f}");
        check_id(&mut e, &p("request_id"), &a.request_id, &mut ids);
        check_link(&mut e, &p("link"), &a.link);
        let mut notes = Vec::new();
        let has_text = |s: &Option<String>| s.as_deref().is_some_and(|s| !s.trim().is_empty());
        let (status, status_derived) = match a.status {
            Some(s) => (s, false),
            None if a.proposal.is_some() || has_text(&a.draft) || a.actions.is_some() => {
                notes.push("status missing; read as \"needs_you\" (status is required)".into());
                (ResultStatus::NeedsYou, true)
            }
            None if has_text(&a.summary) => {
                notes.push("status missing; read as \"done\" (status is required)".into());
                (ResultStatus::Done, true)
            }
            None => {
                e.push(
                    p("status"),
                    "missing; one of pending, running, needs_you, done, failed (or ok, error)",
                );
                (ResultStatus::Done, true)
            }
        };
        let format = match a.format.as_deref() {
            None => None,
            Some(f) => match daily_core::format::MessageFormat::parse(f) {
                Some(f) => Some(f),
                None => {
                    notes.push(format!(
                        "format {f:?} unknown; read as markdown (markdown, text or html)"
                    ));
                    Some(daily_core::format::MessageFormat::Markdown)
                }
            },
        };
        let actions = a.actions.map(|v| {
            if v.len() > MAX_HINTS {
                e.push(p("actions"), format!("at most {MAX_HINTS}"));
            }
            v.into_iter()
                .take(MAX_HINTS)
                .map(|h| AgentAction {
                    title: cut_chars(&one_line(&decode_entities(&h.title)), 200).0,
                    detail: short(h.detail, MAX_TEXT_CHARS).unwrap_or_default(),
                    tag: short(h.tag, 40).unwrap_or_default(),
                })
                .collect()
        });
        let (mut proposal_summary, mut proposal_actions) = (None, None);
        if let Some(pr) = a.proposal {
            if !a.kind.proposes() {
                e.push(
                    p("proposal"),
                    "only for kinds \"fix\", \"act\" and \"do_it\"",
                );
            }
            if raw_actions.len() > MAX_PROPOSAL_ACTIONS {
                e.push(
                    p("proposal.actions"),
                    format!("at most {MAX_PROPOSAL_ACTIONS} actions"),
                );
            }
            proposal_summary = message(pr.summary, MAX_SUMMARY_CHARS);
            proposal_actions = Some(parse_actions(
                &p("proposal.actions"),
                &raw_actions,
                &mut item_warnings,
            ));
        }
        items.push(AgentUpdate {
            request_id: a.request_id,
            kind: a.kind,
            status,
            status_derived,
            format,
            notes,
            summary: message(a.summary, MAX_SUMMARY_CHARS),
            draft: long_text(&mut e, &p("draft"), a.draft),
            error: short(a.error, MAX_TEXT_CHARS),
            link: a.link,
            actions,
            proposal_summary,
            proposal_actions,
            error_code: code(&mut e, &p("error_code"), a.error_code),
            step_id: a
                .step_id
                .filter(|s| !s.trim().is_empty() && s.len() <= MAX_ID_LEN),
            matter_id: a
                .matter_id
                .filter(|m| !m.trim().is_empty() && m.len() <= MAX_ID_LEN),
            memory: (a.memory_add.is_some() || a.memory_remove.is_some()).then(|| {
                memory_change(
                    &p(""),
                    a.memory_add.as_ref(),
                    a.memory_remove.as_ref(),
                    &mut item_warnings,
                )
            }),
            item_warnings,
        });
    }
    e.finish()?;
    Ok(AgentBatch {
        items,
        warnings: batch_notes,
        pings,
    })
}

/// Limits of an agent-defined action (v0.5.3).
pub const MAX_ACTION_LABEL: usize = 120;
pub const MAX_ACTION_KIND: usize = 64;
pub const MAX_ACTION_DESCRIPTION: usize = 2000;
pub const MAX_ACTION_FIELDS: usize = 5;
pub const MAX_CONFIRM_TEXT: usize = 60;
/// Keys of the new action shape and of the legacy one (an action may not mix them).
const NEW_KEYS: &[&str] = &[
    "id",
    "label",
    "kind",
    "description",
    "params",
    "fields",
    "confirm_text",
    "danger",
];
const LEGACY_KEYS: &[&str] = &[
    "action_id",
    "type",
    "title",
    "preview",
    "exec",
    "editable_text",
    "subject",
    "to",
    "cc",
    "target",
];
const STATUS_KEYS: &[&str] = &["status", "link", "error", "error_code"];

/// Parse `proposal.actions[]` / a matter's `actions[]`: each action in the new shape or the
/// legacy one. A bad action is skipped with a warning; the rest are kept.
pub fn parse_actions(path: &str, raw: &[Value], warnings: &mut Vec<String>) -> Vec<ActionUpdate> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (j, v) in raw.iter().enumerate() {
        let q = format!("{path}[{j}]");
        let mut e = Errs(Vec::new());
        let u = parse_action(&mut e, &q, v, warnings);
        if let Some(u) = &u
            && !seen.insert(u.action_id.clone())
        {
            e.push(format!("{q}.id"), "duplicate id");
        }
        match (u, e.0.is_empty()) {
            (Some(u), true) => out.push(u),
            _ => warnings.extend(e.0.into_iter().map(|m| format!("{m}; action skipped"))),
        }
    }
    out
}

fn status_fields(e: &mut Errs, q: &str, o: &Map<String, Value>, u: &mut ActionUpdate) {
    if let Some(v) = o.get("status").filter(|v| !v.is_null()) {
        match serde_json::from_value::<ActionStatus>(v.clone()) {
            Ok(s) => u.status = Some(s),
            Err(_) => e.push(
                format!("{q}.status"),
                "use proposed|approved|running|sending|sent|done|failed|dismissed",
            ),
        }
    }
    let text = |e: &mut Errs, k: &str| -> Option<String> {
        match o.get(k) {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(_) => {
                e.push(format!("{q}.{k}"), "must be a string");
                None
            }
        }
    };
    u.link = text(e, "link");
    check_link(e, &format!("{q}.link"), &u.link);
    u.error = short(text(e, "error"), MAX_TEXT_CHARS);
    let c = text(e, "error_code");
    u.error_code = code(e, &format!("{q}.error_code"), c);
}

fn parse_action(
    e: &mut Errs,
    q: &str,
    v: &Value,
    warnings: &mut Vec<String>,
) -> Option<ActionUpdate> {
    let Some(o) = v.as_object() else {
        e.push(q, "must be an object");
        return None;
    };
    let has = |keys: &[&str]| keys.iter().any(|k| o.contains_key(*k));
    let (new, legacy) = (has(NEW_KEYS), has(LEGACY_KEYS));
    if new && legacy {
        e.push(
            q,
            "mixes legacy keys (action_id, type, title, ...) and new ones (id, label, kind, ...)",
        );
        return None;
    }
    let mut wire = o.clone();
    for k in STATUS_KEYS {
        wire.remove(*k);
    }
    if legacy || !new {
        return parse_legacy_action(e, q, v, wire);
    }
    let mut u = ActionUpdate {
        wire,
        ..ActionUpdate::default()
    };
    for k in o.keys() {
        if !NEW_KEYS.contains(&k.as_str()) && !STATUS_KEYS.contains(&k.as_str()) {
            warnings.push(format!("{q}.{k}: unknown field; ignored"));
        }
    }
    let str_of = |e: &mut Errs, k: &str| -> Option<String> {
        match o.get(k) {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(_) => {
                e.push(format!("{q}.{k}"), "must be a string");
                None
            }
        }
    };
    match str_of(e, "id") {
        Some(id) if !id.trim().is_empty() && id.len() <= MAX_ID_LEN => u.action_id = id,
        _ => e.push(format!("{q}.id"), "required: a short unique string"),
    }
    if let Some(l) = str_of(e, "label") {
        let l = one_line(&decode_entities(&l));
        if l.is_empty() || l.chars().count() > MAX_ACTION_LABEL {
            e.push(
                format!("{q}.label"),
                format!("1 to {MAX_ACTION_LABEL} characters"),
            );
        }
        u.label = Some(l);
    }
    if let Some(k) = str_of(e, "kind") {
        if k.is_empty()
            || k.len() > MAX_ACTION_KIND
            || !k
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || "._-".contains(c))
        {
            e.push(
                format!("{q}.kind"),
                format!("1 to {MAX_ACTION_KIND} characters of [a-z0-9._-], e.g. \"mail.reply\""),
            );
        }
        u.kind = Some(k);
    }
    if let Some(d) = str_of(e, "description") {
        let d = decode_entities(&d).trim().to_owned();
        if d.chars().count() > MAX_ACTION_DESCRIPTION {
            e.push(
                format!("{q}.description"),
                format!("longer than {MAX_ACTION_DESCRIPTION} characters"),
            );
        }
        u.description = Some(d);
    }
    if let Some(p) = o.get("params").filter(|v| !v.is_null()) {
        check_exec(e, &format!("{q}.params"), p);
        u.params = Some(p.clone());
    }
    if let Some(f) = o.get("fields").filter(|v| !v.is_null()) {
        u.fields = Some(parse_fields(e, &format!("{q}.fields"), f));
    }
    if let Some(c) = str_of(e, "confirm_text") {
        let c = one_line(&c);
        if c.is_empty() || c.chars().count() > MAX_CONFIRM_TEXT {
            e.push(
                format!("{q}.confirm_text"),
                format!("1 to {MAX_CONFIRM_TEXT} characters"),
            );
        }
        u.confirm_text = Some(c);
    }
    match o.get("danger") {
        None | Some(Value::Null) => {}
        Some(Value::Bool(b)) => u.danger = Some(*b),
        Some(_) => e.push(format!("{q}.danger"), "must be true or false"),
    }
    status_fields(e, q, o, &mut u);
    Some(u)
}

fn parse_fields(e: &mut Errs, q: &str, v: &Value) -> Vec<ActionField> {
    let Some(a) = v.as_array() else {
        e.push(q, "must be an array");
        return Vec::new();
    };
    if a.len() > MAX_ACTION_FIELDS {
        e.push(q, format!("at most {MAX_ACTION_FIELDS} fields"));
    }
    let mut names = HashSet::new();
    let mut out = Vec::new();
    for (k, f) in a.iter().enumerate() {
        let p = format!("{q}[{k}]");
        let Some(o) = f.as_object() else {
            e.push(&p, "must be an object");
            continue;
        };
        let s = |k: &str| o.get(k).and_then(Value::as_str).map(str::to_owned);
        let name = s("name").unwrap_or_default();
        if name.trim().is_empty() || name.len() > 64 || !names.insert(name.clone()) {
            e.push(
                format!("{p}.name"),
                "required, unique, at most 64 characters",
            );
        }
        let label = one_line(&decode_entities(
            &s("label").unwrap_or_else(|| name.clone()),
        ));
        if label.chars().count() > MAX_ACTION_LABEL {
            e.push(
                format!("{p}.label"),
                format!("longer than {MAX_ACTION_LABEL} characters"),
            );
        }
        let kind = match o.get("type").and_then(Value::as_str) {
            None | Some("text") => FieldType::Text,
            Some("textarea") => FieldType::Textarea,
            Some(_) => {
                e.push(format!("{p}.type"), "use \"text\" or \"textarea\"");
                FieldType::Text
            }
        };
        let value = match o.get("value") {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(v)) => decode_entities(v).into_owned(),
            Some(_) => {
                e.push(format!("{p}.value"), "must be a string");
                String::new()
            }
        };
        if value.len() > MAX_DRAFT_BYTES {
            e.push(
                format!("{p}.value"),
                format!("longer than {} KiB", MAX_DRAFT_BYTES / 1024),
            );
        }
        let required = match o.get("required") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => {
                e.push(format!("{p}.required"), "must be true or false");
                false
            }
        };
        out.push(ActionField {
            name,
            label,
            kind,
            value,
            required,
        });
    }
    out
}

/// A legacy action (`action_id`, `type`, `title`, `preview`, `exec`, ...).
fn parse_legacy_action(
    e: &mut Errs,
    q: &str,
    v: &Value,
    wire: Map<String, Value>,
) -> Option<ActionUpdate> {
    let x: ActionV1 = match serde_json::from_value(v.clone()) {
        Ok(x) => x,
        Err(err) => {
            e.push(q, err);
            return None;
        }
    };
    if x.action_id.trim().is_empty() || x.action_id.len() > MAX_ID_LEN {
        e.push(format!("{q}.action_id"), "required: a short unique string");
    }
    check_link(e, &format!("{q}.link"), &x.link);
    let mut people = |field: &str, v: Option<Vec<RecipientV1>>| {
        v.map(|v| {
            v.into_iter()
                .enumerate()
                .map(|(k, r)| {
                    let email = r.email.trim().to_owned();
                    if !email.contains('@') || email.len() > 320 {
                        e.push(format!("{q}.{field}[{k}].email"), "not an email address");
                    }
                    Recipient {
                        name: short(r.name, 200),
                        email,
                    }
                })
                .collect::<Vec<_>>()
        })
    };
    let to = people("to", x.to);
    let cc = people("cc", x.cc);
    if let Some(ex) = &x.exec {
        check_exec(e, &format!("{q}.exec"), ex);
    }
    Some(ActionUpdate {
        action_id: x.action_id,
        legacy_type: x.kind,
        title: short(x.title, 200),
        preview: x
            .preview
            .map(|t| cut_chars(decode_entities(&t).trim(), MAX_SNIPPET_CHARS * 10).0),
        editable_text: long_text(e, &format!("{q}.editable_text"), x.editable_text),
        to,
        cc,
        subject: short(x.subject, MAX_TEXT_CHARS),
        target: x.target,
        status: x.status,
        link: x.link,
        error: short(x.error, MAX_TEXT_CHARS),
        error_code: code(e, &format!("{q}.error_code"), x.error_code),
        exec: x.exec,
        wire,
        ..ActionUpdate::default()
    })
}

/// Apply an update to a known action: present fields win; a later agent status wins, but
/// nothing goes back to `proposed` once the user acted (or the agent moved it). Then normalized.
pub fn update_action(a: &mut ProposalAction, x: ActionUpdate) {
    macro_rules! set {
        ($($f:ident),*) => {$(
            if let Some(v) = x.$f {
                a.$f = v;
            }
        )*};
    }
    macro_rules! set_opt {
        ($($f:ident),*) => {$(
            if x.$f.is_some() {
                a.$f = x.$f;
            }
        )*};
    }
    set!(kind, label, fields, danger, title, preview, to, cc);
    set_opt!(
        description,
        params,
        confirm_text,
        editable_text,
        subject,
        target,
        exec,
        link,
        error,
        error_code
    );
    if x.legacy_type.is_some() {
        a.legacy_type = x.legacy_type;
    }
    if let Some(v) = x.status
        && !(v == ActionStatus::Proposed && a.status != ActionStatus::Proposed)
    {
        a.status = v;
    }
    let w = a.wire.get_or_insert_with(Map::new);
    for (k, v) in x.wire {
        w.insert(k, v);
    }
    a.normalize();
}

/// A new action from its first push: new shape needs `kind` and `label`; legacy needs `type`,
/// `title` and `preview` (and a `send_mail` needs `to` and `editable_text`).
pub fn new_action(x: ActionUpdate) -> Result<ProposalAction, String> {
    if x.legacy_type.is_none() {
        if x.kind.is_none() || x.label.is_none() {
            return Err(format!(
                "new action {:?} needs kind and label (legacy: type, title and preview)",
                x.action_id
            ));
        }
    } else {
        if x.title.is_none() || x.preview.is_none() {
            return Err(format!(
                "new action {:?} needs type, title and preview",
                x.action_id
            ));
        }
        if x.legacy_type == Some(ProposalActionType::SendMail)
            && (x.to.as_ref().is_none_or(Vec::is_empty) || x.editable_text.is_none())
        {
            return Err(format!(
                "send_mail action {:?} needs to and editable_text",
                x.action_id
            ));
        }
    }
    let mut a = ProposalAction {
        action_id: x.action_id.clone(),
        ..ProposalAction::default()
    };
    update_action(&mut a, x);
    Ok(a)
}

/// Upsert an update into a list of actions (by id). Err = a warning: the update is ignored.
pub fn upsert_action(
    list: &mut Vec<ProposalAction>,
    x: ActionUpdate,
    max: usize,
) -> Result<(), String> {
    match list.iter_mut().find(|a| a.action_id == x.action_id) {
        Some(a) => update_action(a, x),
        None => {
            if list.len() >= max {
                return Err(format!("at most {max} actions"));
            }
            list.push(new_action(x)?);
        }
    }
    Ok(())
}

fn memory_ts(v: Option<&Value>) -> Option<DateTime<Utc>> {
    v.and_then(Value::as_str)
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|t| t.with_timezone(&Utc))
}

fn memory_source(v: Option<&Value>) -> Option<daily_core::matters::MemorySource> {
    match v.and_then(Value::as_str) {
        Some("user") => Some(daily_core::matters::MemorySource::User),
        Some("agent") => Some(daily_core::matters::MemorySource::Agent),
        _ => None,
    }
}

/// One memory entry: `None` (with a warning) when it can't be used. Unknown fields are ignored.
fn memory_entry(
    path: &str,
    v: &Value,
    prefix: &str,
    warnings: &mut Vec<String>,
) -> Option<(Option<String>, Option<String>, daily_core::matters::FactIn)> {
    use daily_core::matters::{FactIn, MEMORY_KEY_MAX, MEMORY_TEXT_MAX};
    let Some(o) = v.as_object() else {
        warnings.push(format!("{path}: not an object; skipped"));
        return None;
    };
    let text = o
        .get("text")
        .and_then(Value::as_str)
        .map(|t| decode_entities(t).trim().to_owned())
        .unwrap_or_default();
    if text.is_empty() {
        warnings.push(format!("{path}.text: missing or empty; skipped"));
        return None;
    }
    let text = if text.chars().count() > MEMORY_TEXT_MAX {
        warnings.push(format!(
            "{path}.text: longer than {MEMORY_TEXT_MAX} characters; cut"
        ));
        text.chars().take(MEMORY_TEXT_MAX).collect()
    } else {
        text
    };
    let id = match o.get("id") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s.starts_with(prefix) && s.len() <= MAX_ID_LEN => Some(s.clone()),
        Some(_) => {
            warnings.push(format!(
                "{path}.id: must be a string starting with {prefix:?}; skipped"
            ));
            return None;
        }
    };
    let key = match o.get("key") {
        Some(Value::String(k)) if !k.trim().is_empty() => {
            let k = k.trim();
            if k.chars().count() > MEMORY_KEY_MAX {
                warnings.push(format!(
                    "{path}.key: longer than {MEMORY_KEY_MAX} characters; cut"
                ));
            }
            Some(k.chars().take(MEMORY_KEY_MAX).collect())
        }
        _ => None,
    };
    let request_id = o
        .get("request_id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= MAX_ID_LEN)
        .map(str::to_owned);
    Some((
        id.clone(),
        key.clone(),
        FactIn {
            id,
            key,
            text,
            ts: memory_ts(o.get("ts")),
            source: memory_source(o.get("source")),
            request_id,
        },
    ))
}

/// `{"decisions":[...],"facts":[...]}` + a list of ids to remove, parsed leniently: bad
/// entries are skipped with a warning, the rest is kept.
pub fn memory_change(
    path: &str,
    add: Option<&Value>,
    remove: Option<&Value>,
    warnings: &mut Vec<String>,
) -> daily_core::matters::MemoryChange {
    use daily_core::matters::{DecisionIn, MemoryChange};
    let path = path.trim_end_matches('.');
    let mut out = MemoryChange::default();
    let list = |v: Option<&Value>, f: &str, warnings: &mut Vec<String>| -> Vec<Value> {
        match v {
            None | Some(Value::Null) => Vec::new(),
            Some(Value::Array(a)) => a.clone(),
            Some(_) => {
                warnings.push(format!("{path}.{f}: not an array; ignored"));
                Vec::new()
            }
        }
    };
    if let Some(add) = add.filter(|v| !v.is_null()) {
        if add.is_object() {
            for (k, v) in list(add.get("decisions"), "memory_add.decisions", warnings)
                .iter()
                .enumerate()
            {
                let q = format!("{path}.memory_add.decisions[{k}]");
                if let Some((_, _, x)) = memory_entry(&q, v, "d-", warnings) {
                    out.decisions.push(DecisionIn {
                        id: x.id,
                        text: x.text,
                        ts: x.ts,
                        source: x.source,
                        request_id: x.request_id,
                    });
                }
            }
            for (k, v) in list(add.get("facts"), "memory_add.facts", warnings)
                .iter()
                .enumerate()
            {
                let q = format!("{path}.memory_add.facts[{k}]");
                if let Some((_, _, x)) = memory_entry(&q, v, "f-", warnings) {
                    out.facts.push(x);
                }
            }
        } else {
            warnings.push(format!("{path}.memory_add: not an object; ignored"));
        }
    }
    for (k, v) in list(remove, "memory_remove", warnings).iter().enumerate() {
        match v.as_str() {
            Some(s) if (s.starts_with("d-") || s.starts_with("f-")) && s.len() <= MAX_ID_LEN => {
                out.remove.push(s.to_owned());
            }
            _ => warnings.push(format!(
                "{path}.memory_remove[{k}]: not a \"d-...\" or \"f-...\" id; skipped"
            )),
        }
    }
    out
}

/// One matter of a `nod ingest memory` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryMatter {
    pub matter_id: String,
    pub change: daily_core::matters::MemoryChange,
}

/// A parsed `nod ingest memory` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryBatch {
    /// The file's top-level `source` (`"agent"` unless `"user"`).
    pub source: daily_core::matters::MemorySource,
    pub matters: Vec<MemoryMatter>,
    pub warnings: Vec<String>,
}

/// Validate a `nod ingest memory` file: `{"schema":1,"source":"agent","mode":"merge",
/// "matters":[{"matter_id","decisions","facts","remove"}]}`. The envelope is strict; entries
/// are lenient (a bad one is a warning).
pub fn parse_memory(v: &Value) -> Result<MemoryBatch, IngestError> {
    let mut e = Errs(Vec::new());
    let Some(o) = v.as_object() else {
        e.push("$", "expected a JSON object");
        return Err(IngestError { errors: e.0 });
    };
    match o.get("schema") {
        Some(Value::Number(n)) if n.as_u64() == Some(1) => {}
        Some(Value::String(s)) if s == SCHEMA || s == "1" => {}
        Some(_) => e.push("schema", "unsupported version; use 1"),
        None => e.push("schema", "missing; set \"schema\": 1"),
    }
    match o.get("mode").and_then(Value::as_str) {
        None | Some("merge") => {}
        Some(_) => e.push("mode", "only \"merge\" is supported"),
    }
    let source = match o.get("source") {
        None | Some(Value::Null) => daily_core::matters::MemorySource::Agent,
        v => memory_source(v).unwrap_or_else(|| {
            e.push("source", "must be \"agent\" or \"user\"");
            daily_core::matters::MemorySource::Agent
        }),
    };
    let mut warnings = Vec::new();
    let mut matters = Vec::new();
    match o.get("matters") {
        Some(Value::Array(a)) => {
            if a.len() > MAX_ITEMS {
                e.push("matters", format!("at most {MAX_ITEMS} per file"));
            }
            for (i, m) in a.iter().enumerate() {
                let p = format!("matters[{i}]");
                let Some(mid) = m
                    .get("matter_id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty() && s.len() <= MAX_ID_LEN)
                else {
                    e.push(format!("{p}.matter_id"), "required (the matter's id)");
                    continue;
                };
                let add = serde_json::json!({
                    "decisions": m.get("decisions").cloned().unwrap_or(Value::Null),
                    "facts": m.get("facts").cloned().unwrap_or(Value::Null),
                });
                let mut change = memory_change(&p, Some(&add), m.get("remove"), &mut warnings);
                // The file's paths read `matters[i].decisions`, not `memory_add.decisions`.
                for w in &mut warnings {
                    *w = w
                        .replace(".memory_add.", ".")
                        .replace(".memory_remove", ".remove");
                }
                for x in &mut change.decisions {
                    x.source = x.source.or(Some(source));
                }
                for x in &mut change.facts {
                    x.source = x.source.or(Some(source));
                }
                matters.push(MemoryMatter {
                    matter_id: mid.to_owned(),
                    change,
                });
            }
        }
        _ => e.push(
            "matters",
            "required: an array of {matter_id, decisions, facts, remove}",
        ),
    }
    e.finish()?;
    Ok(MemoryBatch {
        source,
        matters,
        warnings,
    })
}

/// Merge an update over the stored result for the same request (upsert by `request_id`, then
/// by `action_id`). A new action needs `type`, `title` and `preview`; its status defaults to
/// `proposed`. Err = a warning: the update is ignored.
pub fn merge_result(
    prev: Option<AgentResult>,
    u: AgentUpdate,
    now: DateTime<Utc>,
) -> Result<AgentResult, String> {
    let had_prev = prev.is_some();
    let mut r = prev.unwrap_or_else(|| AgentResult {
        format: Default::default(),
        request_id: u.request_id.clone(),
        kind: u.kind,
        status: u.status,
        summary: None,
        draft: None,
        error: None,
        link: None,
        actions: Vec::new(),
        proposal: None,
        item: None,
        matter_id: None,
        error_code: None,
        received_at: now,
    });
    if r.kind != u.kind {
        return Err(format!(
            "{}: kind {:?} does not match the request ({:?})",
            u.request_id,
            u.kind.as_str(),
            r.kind.as_str()
        ));
    }
    // A derived status (the agent left it out) never undoes a final one.
    if !(u.status_derived && had_prev && r.status.is_final()) {
        r.status = u.status;
    }
    r.received_at = now;
    if let Some(f) = u.format {
        r.format = f;
    }
    // HTML is stored sanitized only (the allowlist), whatever the agent sent.
    let clean = |s: String| r.format.clean(&s);
    if u.summary.is_some() {
        r.summary = u.summary.map(clean);
    }
    if u.draft.is_some() {
        r.draft = u.draft.map(clean);
    }
    if u.error.is_some() {
        r.error = u.error;
    }
    if u.link.is_some() {
        r.link = u.link;
    }
    if let Some(a) = u.actions {
        r.actions = a;
    }
    if u.matter_id.is_some() {
        r.matter_id = u.matter_id;
    }
    if u.error_code.is_some() {
        r.error_code = u.error_code;
    } else if !r.status.is_failure() {
        r.error_code = None;
    }
    if u.proposal_summary.is_some() || u.proposal_actions.is_some() {
        let mut p = r.proposal.take().unwrap_or(Proposal {
            summary: String::new(),
            actions: Vec::new(),
            proposed_at: Some(now),
        });
        if let Some(s) = u.proposal_summary {
            p.summary = r.format.clean(&s);
        }
        for x in u.proposal_actions.into_iter().flatten() {
            let id = x.action_id.clone();
            upsert_action(&mut p.actions, x, MAX_PROPOSAL_ACTIONS)
                .map_err(|w| format!("{}: action {id:?}: {w}", u.request_id))?;
        }
        r.proposal = Some(p);
    }
    Ok(r)
}

/// Fabricated example: the agent answers a `fix` request with a proposal.
pub fn sample_agent() -> Value {
    serde_json::json!({
        "schema": "v1",
        "source": "agent",
        "items": [{
            "request_id": "6f1c2a9e-3b4d-4e5f-8a7b-0c1d2e3f4a5b",
            "kind": "fix",
            "status": "done",
            "summary": "The supplier asks for a delivery date; Ada handles deliveries.",
            "proposal": {
                "summary": "Forward to Ada and confirm receipt to the sender.",
                "actions": [{
                    "id": "a1",
                    "label": "Forward to Ada",
                    "kind": "mail.forward",
                    "description": "Forwards \"Delivery date?\" to ada@example.com with the note below.",
                    "params": {"thread_id": "thr-77", "message_id": "msg-18c2f0a1", "to": ["ada@example.com"]},
                    "fields": [{"name": "body", "label": "Note", "type": "textarea",
                                "value": "Hi Ada, could you confirm the delivery date? Thanks!", "required": true}],
                    "confirm_text": "Approve & send",
                    "status": "proposed"
                }]
            }
        }]
    })
}

/// The same answer with a legacy (Nod < 0.5.3) action: still accepted, normalized on ingest.
pub fn sample_agent_legacy() -> Value {
    serde_json::json!({
        "schema": "v1",
        "source": "agent",
        "items": [{
            "request_id": "6f1c2a9e-3b4d-4e5f-8a7b-0c1d2e3f4a5b",
            "kind": "fix",
            "status": "done",
            "summary": "The supplier asks for a delivery date; Ada handles deliveries.",
            "proposal": {
                "summary": "Forward to Ada and confirm receipt to the sender.",
                "actions": [{
                    "action_id": "a1",
                    "type": "forward_mail",
                    "title": "Forward to Ada",
                    "preview": "Forward \"Delivery date?\" to ada@example.com with a one-line note.",
                    "editable_text": "Hi Ada, could you confirm the delivery date? Thanks!",
                    "to": [{"name": "Ada Example", "email": "ada@example.com"}],
                    "exec": {"thread_id": "thr-77", "message_id": "msg-18c2f0a1"},
                    "status": "proposed"
                }]
            }
        }]
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn errs(r: Result<impl std::fmt::Debug, IngestError>) -> Vec<String> {
        r.unwrap_err().errors
    }

    /// v0.10.9: a long multi-line summary (and a proposal's) is kept whole:
    /// no 4000 / 1000 char cut, line breaks and bullets intact.
    #[test]
    fn long_summaries_are_kept_whole() {
        let long: String = (1..=60)
            .map(|i| format!("- Item {i}: call the installer about cabinet slot {i}\n"))
            .collect::<String>()
            + "\nLast paragraph.";
        assert!(long.chars().count() > 3000);
        let b = parse_agent(&json!({"schema": "v1", "source": "agent", "items": [
            {"request_id": "r-1", "kind": "do_it", "status": "done", "summary": long},
            {"request_id": "r-2", "kind": "do_it", "status": "needs_you",
             "proposal": {"summary": long, "actions": []}}]}))
        .unwrap();
        assert_eq!(b.items[0].summary.as_deref(), Some(long.as_str()));
        assert_eq!(b.items[1].proposal_summary.as_deref(), Some(long.as_str()));
        // Only a sanity bound remains.
        let huge = "x".repeat(MAX_SUMMARY_CHARS + 10);
        let b = parse_agent(&json!({"schema": "v1", "source": "agent", "items": [
            {"request_id": "r-3", "kind": "do_it", "status": "done", "summary": huge}]}))
        .unwrap();
        assert_eq!(
            b.items[0].summary.as_ref().map(|s| s.chars().count()),
            Some(MAX_SUMMARY_CHARS)
        );
    }

    /// v0.10.8: a proactive do_it with top-level proposal actions reads them as its
    /// proposal; hints (`title`) stay hints.
    #[test]
    fn top_level_proposal_actions_are_lifted() {
        let b = parse_agent(&json!({"schema": "v1", "source": "agent", "items": [
            {"request_id": "proactive-1", "kind": "do_it", "status": "needs_you",
             "matter_id": "m-1", "summary": "Follow up.",
             "actions": [{"id": "a1", "label": "Send follow-up", "kind": "mail.send"}]},
            {"request_id": "r-2", "kind": "do_it", "status": "done",
             "actions": [{"title": "Check the reply tomorrow"}]}]}))
        .unwrap();
        let p = &b.items[0];
        assert_eq!(p.proposal_summary.as_deref(), Some("Follow up."));
        let acts = p.proposal_actions.as_ref().unwrap();
        assert_eq!(acts[0].label.as_deref(), Some("Send follow-up"));
        assert!(p.actions.is_none());
        assert!(b.items[1].proposal_actions.is_none());
        assert_eq!(b.items[1].actions.as_ref().unwrap().len(), 1);
    }

    /// Payload errors, or (a bad action is not one) the warnings of the kept items.
    fn problems(v: &Value) -> String {
        match parse_agent(v) {
            Err(e) => e.errors.join("\n"),
            Ok(b) => b
                .items
                .iter()
                .flat_map(|u| u.item_warnings.clone())
                .collect::<Vec<_>>()
                .join("\n"),
        }
    }

    const BASE: &str = "https://arc.example.invalid/";

    /// Addendum 2: act proposals, mail sends through approve (cc, subject, sending -> sent).
    #[test]
    fn act_and_send_mail_results() {
        let now = Utc::now();
        let v = json!({"schema": "v1", "source": "agent", "items": [{
            "request_id": "r-act", "kind": "act", "status": "done",
            "proposal": {"summary": "Reply and loop in Bo.", "actions": [{
                "action_id": "s1", "type": "send_mail", "title": "Send the reply",
                "preview": "Send to ada@example.com, cc bo@example.com",
                "subject": "Re: Delivery &amp; dates", "editable_text": "Hi Ada, Thursday works.",
                "to": [{"name": "Ada Example", "email": "ada@example.com"}],
                "cc": [{"email": "bo@example.com"}], "status": "proposed"
            }]}
        }]});
        let u = parse_agent(&v).unwrap().items.remove(0);
        let r = merge_result(None, u, now).unwrap();
        let a = &r.proposal.as_ref().unwrap().actions[0];
        assert_eq!(a.legacy_type, Some(ProposalActionType::SendMail));
        assert_eq!(a.kind, "send_mail");
        assert!(a.legacy_sends_mail());
        assert_eq!(a.cc[0].email, "bo@example.com");
        assert_eq!(a.subject.as_deref(), Some("Re: Delivery & dates"));

        let mut prev = r;
        for st in ["approved", "sending", "sent"] {
            let mut x = json!({"action_id": "s1", "status": st});
            if st == "sent" {
                x["link"] = json!("https://mail.example.invalid/thread/9");
            }
            let v = json!({"schema": "v1", "items": [{"request_id": "r-act", "kind": "act",
                "status": "running", "proposal": {"actions": [x]}}]});
            prev = merge_result(Some(prev), parse_agent(&v).unwrap().items.remove(0), now).unwrap();
        }
        let a = &prev.proposal.as_ref().unwrap().actions[0];
        assert_eq!(a.status, ActionStatus::Sent);
        assert_eq!(a.cc.len(), 1, "absent cc keeps the stored one");
        assert_eq!(
            a.link.as_deref(),
            Some("https://mail.example.invalid/thread/9")
        );

        // A new send_mail action without recipients or text is ignored with a reason.
        let v = json!({"schema": "v1", "items": [{"request_id": "r-act", "kind": "act",
            "status": "done", "proposal": {"actions": [{"action_id": "s2", "type": "send_mail",
            "title": "Send", "preview": "Send it"}]}}]});
        let u = parse_agent(&v).unwrap().items.remove(0);
        assert!(
            merge_result(Some(prev), u, now)
                .unwrap_err()
                .contains("needs to and editable_text")
        );
        // cc addresses are checked; proposals stay limited to fix and act.
        let mut bad = v.clone();
        bad["items"][0]["proposal"]["actions"][0]["cc"] = json!([{"email": "nobody"}]);
        let w = problems(&bad);
        assert!(
            w.contains("cc[0].email") && w.contains("action skipped"),
            "{w}"
        );
        bad["items"][0]["kind"] = json!("ask");
        assert!(
            errs(parse_agent(&bad))
                .join("\n")
                .contains("only for kinds")
        );
    }

    #[test]
    fn arc_payloads_validate_and_reject_foreign_links() {
        let b = parse_arc(&sample_arc(BASE), Some(BASE)).unwrap();
        assert_eq!(b.items.len(), 2);
        assert_eq!(b.mode, Mode::Replace);
        let p = &b.items[0];
        assert_eq!(p.kind, ArcKind::Project);
        assert!(p.due.is_some() && p.due_all_day);
        assert_eq!(p.phase.as_deref(), Some("installation"));

        // Not configured: the whole batch is refused with the command to fix it.
        let e = errs(parse_arc(&sample_arc(BASE), None)).join("\n");
        assert!(e.contains("nod sources configure arc --base-url"), "{e}");
        assert!(parse_arc(&sample_arc(BASE), Some("http://arc.example.invalid/")).is_err());

        // A link to another host: that item is rejected, the rest lands.
        let mut v = sample_arc(BASE);
        v["items"][1]["url"] = json!("https://evil.example.invalid/sites/site-77");
        let b = parse_arc(&v, Some(BASE)).unwrap();
        assert_eq!(b.items.len(), 1);
        assert!(b.warnings[0].contains("items[1].url"), "{:?}", b.warnings);

        let mut v = sample_arc(BASE);
        v["items"][0]["due"] = json!("soon");
        v["items"][0]["extra"] = json!(1);
        v["items"][1]["kind"] = json!("portfolio");
        let e = errs(parse_arc(&v, Some(BASE))).join("\n");
        assert!(e.contains("items[0]") && e.contains("items[1]"), "{e}");
        let mut v = sample_arc(BASE);
        v["items"][0]["due"] = json!("next week");
        assert!(errs(parse_arc(&v, Some(BASE)))[0].starts_with("items[0].due"));
        v["window"] = json!({"from": "2026-12-01", "to": "2026-12-02"});
        assert!(parse_arc(&v, Some(BASE)).is_err());
    }

    #[test]
    fn agent_results_validate_strictly() {
        let b = parse_agent(&sample_agent_legacy()).unwrap();
        let u = &b.items[0];
        assert_eq!(u.kind, AgentKind::Fix);
        assert_eq!(
            u.proposal_actions.as_ref().unwrap()[0].to.as_ref().unwrap()[0].email,
            "ada@example.com"
        );

        let bad = |patch: &dyn Fn(&mut Value)| {
            let mut v = sample_agent_legacy();
            patch(&mut v);
            problems(&v)
        };
        assert!(bad(&|v| v["items"][0]["status"] = json!("maybe")).contains("items[0]"));
        assert!(
            bad(&|v| v["items"][0]["link"] = json!("http://x.example.invalid"))
                .contains("items[0].link")
        );
        assert!(
            bad(&|v| v["items"][0]["proposal"]["actions"][0]["type"] = json!("delete_everything"))
                .contains("items[0]")
        );
        assert!(
            bad(&|v| v["items"][0]["proposal"]["actions"][0]["link"] = json!("ftp://x"))
                .contains("actions[0].link")
        );
        assert!(
            bad(&|v| v["items"][0]["proposal"]["actions"][0]["surprise"] = json!(1))
                .contains("items[0]")
        );
        assert!(
            bad(&|v| v["items"][0]["kind"] = json!("ask"))
                .contains("only for kinds \"fix\", \"act\" and \"do_it\"")
        );
        assert!(bad(&|v| v["source"] = json!("gmail")).contains("source"));
        // v0.8.2: extra top-level fields are ignored with a note, not rejected.
        let mut v = sample_agent_legacy();
        v["mode"] = json!("replace");
        assert!(parse_agent(&v).unwrap().warnings[0].contains("`mode`"));
        assert!(
            bad(&|v| {
                let a = v["items"][0]["proposal"]["actions"][0].clone();
                v["items"][0]["proposal"]["actions"] = json!([a.clone(), a]);
            })
            .contains("duplicate")
        );

        // Plain ask answers with the legacy hint list and the short statuses.
        let v = json!({"schema": "v1", "source": "agent", "items": [{
            "request_id": "r-ask", "kind": "ask", "status": "ok", "summary": "Two things &amp; a note",
            "actions": [{"title": "Reply to Ada", "detail": "she asked twice", "tag": "mail"}]
        }]});
        let b = parse_agent(&v).unwrap();
        assert_eq!(b.items[0].summary.as_deref(), Some("Two things & a note"));
        assert_eq!(b.items[0].actions.as_ref().unwrap()[0].tag, "mail");
    }

    #[test]
    fn results_merge_by_request_and_action() {
        let now = Utc::now();
        let first = parse_agent(&sample_agent_legacy()).unwrap().items.remove(0);
        let r = merge_result(None, first, now).unwrap();
        let p = r.proposal.as_ref().unwrap();
        assert_eq!(p.actions[0].status, ActionStatus::Proposed);
        assert_eq!(
            p.summary,
            "Forward to Ada and confirm receipt to the sender."
        );

        // approved -> running -> done with a link, sending only what changed.
        let mut prev = r;
        for (st, link) in [
            ("approved", None),
            ("running", None),
            ("done", Some("https://mail.example.invalid/sent/1")),
        ] {
            let mut a = json!({"action_id": "a1", "status": st});
            if let Some(l) = link {
                a["link"] = json!(l);
            }
            let v = json!({"schema": "v1", "items": [{
                "request_id": prev.request_id, "kind": "fix", "status": "running",
                "proposal": {"actions": [a]}
            }]});
            let u = parse_agent(&v).unwrap().items.remove(0);
            prev = merge_result(Some(prev), u, now).unwrap();
        }
        let a = &prev.proposal.as_ref().unwrap().actions[0];
        assert_eq!(a.status, ActionStatus::Done);
        assert_eq!(
            a.link.as_deref(),
            Some("https://mail.example.invalid/sent/1")
        );
        assert_eq!(a.title, "Forward to Ada", "untouched fields are kept");
        assert_eq!(
            prev.proposal.as_ref().unwrap().summary,
            "Forward to Ada and confirm receipt to the sender."
        );

        // A new action without its description, or a kind mismatch: ignored with a reason.
        let v = json!({"schema": "v1", "items": [{
            "request_id": prev.request_id, "kind": "fix", "status": "running",
            "proposal": {"actions": [{"action_id": "a2", "status": "proposed"}]}
        }]});
        let u = parse_agent(&v).unwrap().items.remove(0);
        let w = merge_result(Some(prev.clone()), u, now).unwrap_err();
        assert!(w.contains("needs kind and label"), "{w}");
        let v = json!({"schema": "v1", "items": [{"request_id": prev.request_id, "kind": "ask", "status": "ok"}]});
        let u = parse_agent(&v).unwrap().items.remove(0);
        assert!(
            merge_result(Some(prev), u, now)
                .unwrap_err()
                .contains("does not match")
        );
    }

    #[test]
    fn html_entities_are_decoded_at_ingest() {
        let mut v = sample_mail();
        let m = &mut v["items"][0];
        m["subject"] = json!("Q&amp;A: &lt;draft&gt; it&#39;s &quot;done&quot;");
        m["snippet"] = json!("see&nbsp;&amp;lt;b&amp;gt; &#x27;x&#x27;");
        m["body_text"] = json!("a &amp;amp; b\n&lt;tag&gt;");
        m["from"] = json!({"name": "Ada &amp; Co", "email": "ada@example.com"});
        let b = parse_mail(&v).unwrap();
        assert_eq!(b.items[0].subject, "Q&A: <draft> it's \"done\"");
        assert_eq!(b.items[0].snippet, "see <b> 'x'");
        assert_eq!(b.items[0].from_name, "Ada & Co");
        assert_eq!(b.bodies[0].1, "a & b\n<tag>");

        let mut v = sample_calendar();
        v["items"][0]["title"] = json!("R&amp;D &ndash; 1:1");
        v["items"][0]["location"] = json!("Room&nbsp;4 &amp;amp; 5");
        let b = parse_events(&v).unwrap();
        assert_eq!(b.items[0].title, "R&D \u{2013} 1:1");
        assert_eq!(b.items[0].location.as_deref(), Some("Room 4 & 5"));
        // Plain text with a bare ampersand is untouched.
        v["items"][0]["title"] = json!("AT&T sync");
        assert_eq!(parse_events(&v).unwrap().items[0].title, "AT&T sync");
    }

    #[test]
    fn needs_reply_defaults_skip_automated_mail() {
        let reply = |from: &str, labels: Value, unread: bool, explicit: Option<bool>| {
            let mut v = sample_mail();
            let m = &mut v["items"][0];
            m["from"] = json!({ "email": from });
            m["labels"] = labels;
            m["unread"] = json!(unread);
            match explicit {
                Some(x) => m["needs_reply"] = json!(x),
                None => {
                    m.as_object_mut().unwrap().remove("needs_reply");
                }
            }
            parse_mail(&v).unwrap().items[0].needs_reply
        };
        let inbox = || json!(["INBOX"]);
        assert!(reply("ada@example.com", inbox(), true, None));
        assert!(!reply("ada@example.com", inbox(), false, None));
        for sender in [
            "noreply@example.com",
            "no-reply@example.com",
            "NoReply+abc@example.com",
            "billing.noreply@example.com",
            "donotreply@example.com",
            "do-not-reply@example.com",
            "notifications@example.com",
            "team-notifications@example.com",
            "newsletter@example.com",
            "MAILER-DAEMON@example.com",
        ] {
            assert!(!reply(sender, inbox(), true, None), "{sender}");
        }
        for label in [
            "CATEGORY_PROMOTIONS",
            "CATEGORY_UPDATES",
            "CATEGORY_FORUMS",
            "category_social",
        ] {
            assert!(
                !reply("ada@example.com", json!(["INBOX", label]), true, None),
                "{label}"
            );
        }
        // Lookalikes are people, and an explicit value always wins.
        assert!(reply("noreplyfan@example.com", inbox(), true, None));
        assert!(reply(
            "ada.notification.fan@example.com",
            inbox(),
            true,
            None
        ));
        assert!(reply("noreply@example.com", inbox(), false, Some(true)));
        assert!(!reply("ada@example.com", inbox(), true, Some(false)));
    }

    #[test]
    fn sample_mail_parses() {
        let b = parse_mail(&sample_mail()).unwrap();
        assert_eq!(b.source.as_deref(), Some("gmail"));
        assert_eq!(b.mode, Mode::Merge);
        assert_eq!(b.items.len(), 1);
        let m = &b.items[0];
        assert_eq!(m.from_name, "Ada Example");
        assert_eq!(m.from_addr, "ada@example.com");
        assert!(m.unread && m.needs_reply && !m.flagged);
        assert_eq!(m.mailbox, "INBOX");
        assert_eq!(m.received.to_rfc3339(), "2026-12-08T09:30:00+00:00");
        assert_eq!(b.bodies.len(), 1);
        assert_eq!(b.meta[0].1.labels, ["INBOX", "IMPORTANT"]);
        assert_eq!(b.meta[0].1.to_count, Some(1));
        assert_eq!(b.deleted, ["msg-17aa0b22"]);
        assert!(b.warnings.is_empty());
    }

    #[test]
    fn sample_calendar_parses() {
        let b = parse_events(&sample_calendar()).unwrap();
        assert_eq!(b.mode, Mode::Replace);
        assert!(b.window.is_some());
        assert_eq!(b.items.len(), 2);
        assert_eq!(
            b.items[0].video_url.as_deref(),
            Some("https://meet.example.com/abc-defg-hij")
        );
        assert_eq!(b.items[0].attendance, Attendance::Accepted);
        assert!(b.items[1].all_day);
        assert!(b.items[1].end > b.items[1].start);
        assert_eq!(b.meta[0].1.color.as_deref(), Some("#8a2bff"));
        assert_eq!(b.meta[0].1.attendees_count, Some(5));
    }

    #[test]
    fn precise_errors() {
        let e = errs(parse_mail(&json!({"items": []})));
        assert_eq!(e, ["schema: missing; set \"schema\": \"v1\""]);
        let e = errs(parse_mail(&json!({"schema": "v2"})));
        assert!(e[0].contains("unsupported version \"v2\""));
        let e = errs(parse_mail(&json!({"schema": "v1", "itemz": []})));
        assert!(e[0].starts_with("$: unknown field `itemz`"), "{e:?}");
        let e = errs(parse_mail(&json!([1])));
        assert_eq!(e, ["$: expected a JSON object"]);

        let mut bad = sample_mail();
        bad["items"][0]["date"] = json!("yesterday");
        bad["items"][0]["from"]["email"] = json!("nobody");
        bad["items"]
            .as_array_mut()
            .unwrap()
            .push(json!({"id": "x", "from": "a@example.com", "date": "2026-12-08T00:00:00Z", "colour": 1}));
        bad["items"].as_array_mut().unwrap().push(
            json!({"id": "msg-18c2f0a1", "from": "a@example.com", "date": "2026-12-08T00:00:00Z"}),
        );
        let e = errs(parse_mail(&bad));
        assert!(
            e.iter()
                .any(|x| x.starts_with("items[0].date: \"yesterday\" is not an RFC 3339")),
            "{e:?}"
        );
        assert!(
            e.iter()
                .any(|x| x.starts_with("items[1]: unknown field `colour`")),
            "{e:?}"
        );
        assert!(
            e.iter()
                .any(|x| x == "items[2].id: duplicate id \"msg-18c2f0a1\" in this batch"),
            "{e:?}"
        );
        // The date error skips the rest of item 0, so from.email is not reported twice.
        let msg = IngestError { errors: e }.to_string();
        assert!(msg.starts_with("invalid v1 payload: "));
    }

    #[test]
    fn tombstone_conflicts_and_limits() {
        let mut v = sample_mail();
        v["deleted"] = json!(["msg-18c2f0a1"]);
        let e = errs(parse_mail(&v));
        assert_eq!(
            e,
            ["deleted[0]: \"msg-18c2f0a1\" is both in items and deleted"]
        );

        let many: Vec<Value> = (0..MAX_ITEMS + 1)
            .map(|i| json!({"id": format!("m{i}"), "from": "a@example.com", "date": "2026-12-08T00:00:00Z"}))
            .collect();
        let e = errs(parse_mail(&json!({"schema": "v1", "items": many})));
        assert!(e[0].starts_with("items: 5001 items; at most 5000"), "{e:?}");

        let mut v = sample_mail();
        v["source"] = json!("My Gmail!");
        assert!(errs(parse_mail(&v))[0].starts_with("source:"));
        let mut v = sample_mail();
        v["window"] = json!({"from": "2026-12-01", "to": "2026-12-02"});
        assert!(errs(parse_mail(&v))[0].starts_with("window:"));
    }

    #[test]
    fn result_text_keeps_its_line_breaks() {
        let mut v = sample_agent();
        let md = "Status:\r\n\r\n- **24 nov:** a\n- **1 dec:** b\n\nDone &amp; dusted.";
        v["items"][0]["summary"] = json!(md);
        v["items"][0]["proposal"]["summary"] = json!("One:\n- x\n- y");
        let b = parse_agent(&v).unwrap();
        let u = &b.items[0];
        assert_eq!(
            u.summary.as_deref(),
            Some("Status:\n\n- **24 nov:** a\n- **1 dec:** b\n\nDone & dusted.")
        );
        assert_eq!(u.proposal_summary.as_deref(), Some("One:\n- x\n- y"));
    }

    #[test]
    fn long_text_is_cut_with_warnings() {
        let mut v = sample_mail();
        v["items"][0]["body_text"] = json!("é".repeat(MAX_BODY_BYTES));
        v["items"][0]["subject"] = json!("s".repeat(MAX_TEXT_CHARS + 5));
        v["items"][0]["snippet"] = Value::Null;
        let b = parse_mail(&v).unwrap();
        assert_eq!(b.warnings.len(), 2);
        assert!(b.bodies[0].1.len() <= MAX_BODY_BYTES);
        assert_eq!(b.items[0].subject.chars().count(), MAX_TEXT_CHARS);
        assert_eq!(b.items[0].snippet.chars().count(), MAX_SNIPPET_CHARS);
    }

    #[test]
    fn calendar_validation() {
        let mut v = sample_calendar();
        v["items"][0]["end"] = json!("2026-12-08T12:00:00Z");
        v["items"][0]["meeting_url"] = json!("http://insecure.example.com");
        v["items"][0]["color"] = json!("purple");
        v["items"][1]["start"] = json!("tomorrow");
        let e = errs(parse_events(&v));
        assert!(
            e.contains(&"items[0].end: is before start".to_owned()),
            "{e:?}"
        );
        assert!(e.contains(&"items[0].meeting_url: must be an https:// URL".to_owned()));
        assert!(e.contains(&"items[0].color: must be a hex colour like #00f0ff".to_owned()));
        assert!(e.iter().any(|x| x.starts_with("items[1].start:")));

        let mut v = sample_calendar();
        v["mode"] = json!("merge");
        assert!(
            errs(parse_events(&v)).contains(&"window: only used with mode \"replace\"".to_owned())
        );
        let mut v = sample_calendar();
        v["window"] = json!({"from": "2026-12-22T00:00:00Z", "to": "2026-12-07T00:00:00Z"});
        assert!(errs(parse_events(&v)).contains(&"window: from must be before to".to_owned()));
    }

    #[test]
    fn plain_string_people_and_defaults() {
        let b = parse_mail(&json!({
            "schema": "v1",
            "items": [{"id": "a", "from": "ada@example.com", "to": ["b@example.com"],
                       "date": "2026-12-08T10:00:00+01:00", "labels": ["Updates"]}]
        }))
        .unwrap();
        let m = &b.items[0];
        assert_eq!(m.from_name, "ada@example.com");
        assert_eq!(m.mailbox, "Updates");
        assert!(!m.needs_reply && !m.unread);
        assert_eq!(m.received.to_rfc3339(), "2026-12-08T09:00:00+00:00");
        assert!(b.bodies.is_empty());
    }

    #[test]
    fn matters_parse_and_validate() {
        let b = parse_matters(&sample_matters()).unwrap();
        assert_eq!(b.mode, Mode::Replace);
        let m = &b.items[0];
        assert_eq!(m.state, MatterState::Waiting);
        assert_eq!(m.progress_permille, Some(400));
        assert_eq!(m.progress(), Some(0.4));
        assert!(m.due_all_day);
        assert_eq!(m.next_steps.len(), 2);
        assert!(m.next_steps[0].do_it && !m.next_steps[1].do_it);
        assert_eq!(m.sources[0].kind, MatterSourceType::Thread);
        assert!(m.do_it.is_some());

        // Agent order: priority, then newest update.
        let mut v = sample_matters();
        let mut second = v["items"][0].clone();
        second["id"] = json!("m-two");
        second["priority"] = json!(1);
        second["updated_at"] = json!("2026-12-08T09:30:00Z");
        let mut third = v["items"][0].clone();
        third["id"] = json!("m-three");
        third["priority"] = json!(3);
        v["items"].as_array_mut().unwrap().push(third);
        v["items"].as_array_mut().unwrap().push(second);
        let ids: Vec<String> = parse_matters(&v)
            .unwrap()
            .items
            .into_iter()
            .map(|m| m.id)
            .collect();
        assert_eq!(ids, ["m-two", "m-example-grid", "m-three"]);

        let errs = |f: &dyn Fn(&mut Value)| {
            let mut v = sample_matters();
            f(&mut v);
            parse_matters(&v).unwrap_err().errors
        };
        let e = errs(&|v| v["items"][0]["secret_field"] = json!(1));
        assert!(e[0].contains("unknown field"), "{e:?}");
        let e = errs(&|v| v["generated"] = json!(1));
        assert!(e[0].contains("unknown field"), "{e:?}");
        let e = errs(&|v| v["items"][0]["progress"] = json!(1.5));
        assert!(e.contains(&"items[0].progress: must be between 0.0 and 1.0".to_owned()));
        let e = errs(&|v| v["items"][0]["sources"][0]["url"] = json!("http://x.example.invalid/"));
        assert!(e.contains(&"items[0].sources[0].url: must be an https:// URL".to_owned()));
        let e = errs(&|v| v["items"][0]["title"] = json!("x".repeat(201)));
        assert!(e.contains(&"items[0].title: longer than 200 characters".to_owned()));
        let e = errs(&|v| v["items"][0]["status"] = json!("   "));
        assert!(e.contains(&"items[0].status: must not be empty".to_owned()));
        let e = errs(&|v| v["items"][0]["next_steps"][1]["id"] = json!("s1"));
        assert!(e[0].contains("duplicate id"), "{e:?}");
        let e = errs(&|v| v["items"][0]["state"] = json!("paused"));
        assert!(e[0].starts_with("items[0]"), "{e:?}");
        let e = errs(&|v| {
            v["items"][0]["next_steps"] = json!(
                (0..21)
                    .map(|i| json!({"id": format!("s{i}"), "text": "t"}))
                    .collect::<Vec<_>>()
            )
        });
        assert!(e.contains(&"items[0].next_steps: at most 20 steps".to_owned()));
        let e = errs(&|v| v["items"][0]["updated_at"] = json!("yesterday"));
        assert!(e[0].contains("RFC 3339"), "{e:?}");
    }

    /// v0.10.2: `suggested_actions` is optional and lenient (present, absent, oversized,
    /// blank, malformed): never an error.
    #[test]
    fn matter_suggested_actions_parse_leniently() {
        // Absent: unchanged.
        let b = parse_matters(&sample_matters()).unwrap();
        assert!(b.items[0].suggested_actions.is_empty());
        assert!(b.warnings.is_empty(), "{:?}", b.warnings);
        // Present: kept in order, trimmed.
        let mut v = sample_matters();
        v["items"][0]["suggested_actions"] = json!([
            {"label": "  Call the vendor ", "prompt": "Call the vendor about the delay."},
            {"label": "Draft &amp; send", "prompt": ""}
        ]);
        let b = parse_matters(&v).unwrap();
        let s = &b.items[0].suggested_actions;
        assert_eq!(s.len(), 2);
        assert_eq!(s[0].label, "Call the vendor");
        assert_eq!(s[0].prompt, "Call the vendor about the delay.");
        assert_eq!(s[1].label, "Draft & send");
        assert_eq!(s[1].prompt, "Draft & send");
        // Oversized and blank: capped at 4, blanks and non-objects skipped, with warnings.
        let mut v = sample_matters();
        let mut many = vec![json!({"label": " "}), json!("nope")];
        many.extend((0..6).map(|i| json!({"label": format!("Action {i}"), "prompt": "p"})));
        many.push(json!({"label": "x".repeat(300), "prompt": "y".repeat(9000)}));
        v["items"][0]["suggested_actions"] = json!(many);
        let b = parse_matters(&v).unwrap();
        let s = &b.items[0].suggested_actions;
        let labels: Vec<&str> = s.iter().map(|a| a.label.as_str()).collect();
        assert_eq!(labels, ["Action 0", "Action 1", "Action 2", "Action 3"]);
        assert_eq!(b.warnings.len(), 3, "{:?}", b.warnings);
        assert!(b.warnings.iter().any(|w| w.contains("kept the first 4")));
        // One oversized entry alone is cut, not refused.
        let mut v = sample_matters();
        v["items"][0]["suggested_actions"] =
            json!([{"label": "x".repeat(300), "prompt": "y".repeat(9000)}]);
        let s = parse_matters(&v).unwrap().items[0]
            .suggested_actions
            .clone();
        assert!(s[0].label.chars().count() <= 40);
        assert_eq!(s[0].prompt.chars().count(), 1000);
    }

    #[test]
    fn agent_results_carry_matter_and_needs_you() {
        let v = json!({"schema": "v1", "items": [{
            "request_id": "r1", "kind": "do_it", "status": "needs_you",
            "matter_id": "m-example-grid", "summary": "Which date?"}]});
        let b = parse_agent(&v).unwrap();
        let r = merge_result(None, b.items[0].clone(), Utc::now()).unwrap();
        assert_eq!(r.status, ResultStatus::NeedsYou);
        assert!(!r.status.is_final());
        assert_eq!(r.matter_id.as_deref(), Some("m-example-grid"));
    }

    #[test]
    fn exec_is_opaque_but_bounded() {
        let with = |exec: Value, code: &str| {
            json!({"schema": "v1", "items": [{
                "request_id": "r1", "kind": "fix", "status": "failed", "error_code": code,
                "proposal": {"actions": [{"action_id": "a1", "type": "other", "title": "t",
                    "preview": "p", "exec": exec, "error_code": code}]}}]})
        };
        let ok = parse_agent(&with(
            json!({"any": {"shape": [1, 2, {"x": null}]}}),
            "proposal_expired",
        ))
        .unwrap();
        let x = &ok.items[0].proposal_actions.as_ref().unwrap()[0];
        assert_eq!(x.exec, Some(json!({"any": {"shape": [1, 2, {"x": null}]}})));
        assert!(x.wire.contains_key("exec") && !x.wire.contains_key("error_code"));
        assert_eq!(ok.items[0].error_code.as_deref(), Some("proposal_expired"));
        let err = |v: Value| problems(&v);
        assert!(err(with(json!([1]), "x")).contains("exec: must be a JSON object"));
        let mut deep = json!(1);
        for _ in 0..9 {
            deep = json!({ "d": deep });
        }
        assert!(err(with(deep, "x")).contains("nested deeper than 8"));
        assert!(err(with(json!({"b": "x".repeat(33 * 1024)}), "x")).contains("larger than 32 KiB"));
        assert!(err(with(json!({}), "Proposal Expired")).contains("snake_case"));
    }

    // --- v0.8.2: tolerant results, format, rarity --------------------------------------

    fn one(item: Value) -> AgentBatch {
        parse_agent(&json!({"schema": "v1", "source": "agent", "items": [item]})).unwrap()
    }

    #[test]
    fn missing_status_is_derived_with_a_note() {
        let b = one(
            json!({"request_id": "r1", "kind": "do_it", "summary": "Two things to approve",
            "proposal": {"summary": "Send it", "actions": []}}),
        );
        let u = &b.items[0];
        assert_eq!((u.status, u.status_derived), (ResultStatus::NeedsYou, true));
        assert!(u.notes[0].contains("status missing"), "{:?}", u.notes);
        assert!(u.item_warnings.is_empty(), "a note, not a row warning");
        let b = one(json!({"request_id": "r2", "kind": "fix", "draft": "Hi Ada,"}));
        assert_eq!(b.items[0].status, ResultStatus::NeedsYou);
        let b = one(json!({"request_id": "r3", "kind": "approve", "summary": "Sent."}));
        assert_eq!(b.items[0].status, ResultStatus::Done);
        // Nothing to show: still rejected, with the valid values named.
        let e = parse_agent(
            &json!({"schema": "v1", "items": [{"request_id": "r4", "kind": "approve"}]}),
        )
        .unwrap_err()
        .to_string();
        assert!(
            e.contains("items[0].status") && e.contains("needs_you"),
            "{e}"
        );
        // An explicit status always wins.
        let b = one(json!({"request_id": "r5", "kind": "fix", "status": "done", "draft": "x"}));
        assert_eq!(
            (b.items[0].status, b.items[0].status_derived),
            (ResultStatus::Done, false)
        );
    }

    #[test]
    fn a_derived_status_never_undoes_a_final_one() {
        let done = merge_result(
            None,
            one(json!({"request_id": "r1", "kind": "approve", "status": "done", "summary": "Sent."})).items.remove(0),
            Utc::now(),
        )
        .unwrap();
        let again = one(
            json!({"request_id": "r1", "kind": "approve", "summary": "Sent, and filed.",
            "actions": []}),
        )
        .items
        .remove(0);
        assert_eq!(again.status, ResultStatus::NeedsYou);
        let r = merge_result(Some(done), again, Utc::now()).unwrap();
        assert_eq!(r.status, ResultStatus::Done);
        assert_eq!(r.summary.as_deref(), Some("Sent, and filed."));
    }

    #[test]
    fn extra_top_level_fields_are_ignored_with_a_note() {
        let b = parse_agent(&json!({"schema": "v1", "source": "agent", "kind": "fix",
            "request_id": "r1", "items": [{"request_id": "r1", "kind": "fix", "status": "done"}]}))
        .unwrap();
        assert_eq!(b.items.len(), 1);
        assert_eq!(b.warnings.len(), 1);
        assert!(b.warnings[0].contains("`kind`") && b.warnings[0].contains("`request_id`"));
        // Still a v1 envelope: schema and source are checked as before.
        assert!(parse_agent(&json!({"schema": "v2", "items": []})).is_err());
    }

    #[test]
    fn format_is_stored_and_html_is_sanitized() {
        use daily_core::format::MessageFormat as F;
        let u = one(json!({"request_id": "r1", "kind": "ask", "status": "done", "format": "html",
            "summary": "<p onclick=\"x()\">Hi <script>alert(1)</script><a href=\"javascript:x\">a</a> <img src=\"https://tracker.example.invalid/p.gif\"><strong>ok</strong></p>"}))
        .items
        .remove(0);
        assert_eq!(u.format, Some(F::Html));
        let r = merge_result(None, u, Utc::now()).unwrap();
        assert_eq!(r.format, F::Html);
        assert_eq!(
            r.summary.as_deref(),
            Some("<p>Hi <a>a</a> <strong>ok</strong></p>")
        );
        // Later pushes without `format` keep html, and are sanitized too.
        let u2 = one(json!({"request_id": "r1", "kind": "ask", "status": "done",
            "summary": "<b>again</b><script>x</script>"}))
        .items
        .remove(0);
        assert_eq!(u2.format, None);
        let r = merge_result(Some(r), u2, Utc::now()).unwrap();
        assert_eq!(r.summary.as_deref(), Some("<b>again</b>"));
        // Absent = markdown (not serialized); text stays literal; unknown = markdown + note.
        let r = merge_result(
            None,
            one(json!({"request_id": "r2", "kind": "ask", "status": "done",
            "summary": "**bold** <b>x</b>"}))
            .items
            .remove(0),
            Utc::now(),
        )
        .unwrap();
        assert_eq!(r.format, F::Markdown);
        assert!(serde_json::to_value(&r).unwrap().get("format").is_none());
        let r = merge_result(
            None,
            one(json!({"request_id": "r3", "kind": "ask", "status": "done",
            "format": "text", "summary": "<b>x</b> • a • b"}))
            .items
            .remove(0),
            Utc::now(),
        )
        .unwrap();
        assert_eq!(
            (r.format, r.summary.as_deref()),
            (F::Text, Some("<b>x</b> • a • b"))
        );
        assert_eq!(serde_json::to_value(&r).unwrap()["format"], "text");
        let u = one(json!({"request_id": "r4", "kind": "ask", "status": "done", "format": "rtf", "summary": "x"}))
            .items
            .remove(0);
        assert_eq!(u.format, Some(F::Markdown));
        assert!(u.notes[0].contains("rtf"));
    }

    #[test]
    fn matter_rarity_parses_with_a_common_default() {
        use daily_core::matters::Rarity as R;
        let mut v = sample_matters();
        let base = v["items"][0].clone();
        let mut items = Vec::new();
        for (i, r) in [
            Some("legendary"),
            Some("Epic"),
            Some("rare"),
            Some("mythic"),
            None,
        ]
        .into_iter()
        .enumerate()
        {
            let mut m = base.clone();
            m["id"] = json!(format!("m{i}"));
            if let Some(r) = r {
                m["rarity"] = json!(r);
            }
            items.push(m);
        }
        v["items"] = json!(items);
        let b = parse_matters(&v).unwrap();
        let got: Vec<R> = b.items.iter().map(|m| m.rarity).collect();
        assert_eq!(got, [R::Legendary, R::Epic, R::Rare, R::Common, R::Common]);
        assert!(b.warnings.iter().any(|w| w.contains("mythic")));
        // Stored matters: an unknown value read back is common; common is not written.
        let mut m: serde_json::Value = serde_json::to_value(&b.items[0]).unwrap();
        assert_eq!(m["rarity"], "legendary");
        m["rarity"] = json!("mythic");
        let back: Matter = serde_json::from_value(m).unwrap();
        assert_eq!(back.rarity, R::Common);
        assert!(serde_json::to_value(&back).unwrap().get("rarity").is_none());
        assert_eq!(
            (R::Rare.hex(), R::Epic.hex(), R::Legendary.hex()),
            ("#0070dd", "#a335ee", "#ff8000")
        );
    }
}
