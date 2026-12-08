//! The agent-bridge ingest schema, version `v1`: what the user's agent pushes with
//! `daily ingest mail|calendar --json <file|->` or the `ingest.mail` / `ingest.calendar` methods.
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
use daily_core::text::decode_entities;
use daily_core::{Attendance, CalendarEvent, MailItem, Window};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::HashSet;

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
                    format!("unsupported version {other:?}; this Daily speaks \"{SCHEMA}\""),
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn errs(r: Result<impl std::fmt::Debug, IngestError>) -> Vec<String> {
        r.unwrap_err().errors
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
}
