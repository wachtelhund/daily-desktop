//! Provider-agnostic AI inputs.
//!
//! The AI never depends on where mail or events come from. Pushed data from the
//! agent bridge (schema `v1`: Gmail / Google Calendar fetched by the user's
//! agent) deserialises straight into these types; locally read data
//! (`daily_core::MailItem` / `CalendarEvent` from any provider) converts with
//! `From`.

use daily_core::{Attendance, CalendarEvent, MailItem, Timestamp};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Person {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub email: String,
}

/// One mail message as the AI sees it (agent-bridge `v1` mail item shape).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MailInput {
    pub id: String,
    #[serde(default)]
    pub thread_id: Option<String>,
    #[serde(default)]
    pub from: Person,
    #[serde(default)]
    pub to: Vec<String>,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub snippet: String,
    /// Full plain-text body when the provider has it (the bridge pushes it).
    #[serde(default)]
    pub body_text: Option<String>,
    pub date: Timestamp,
    #[serde(default)]
    pub unread: bool,
    #[serde(default)]
    pub starred: bool,
    #[serde(default)]
    pub labels: Vec<String>,
    /// The last message in the thread is not from the user (derived locally).
    #[serde(default)]
    pub needs_reply: bool,
    /// Provider tag, e.g. `gmail` or `macos-local`.
    #[serde(default)]
    pub source: Option<String>,
}

impl MailInput {
    /// Attach a body fetched separately (e.g. for the reading pane).
    pub fn with_body(mut self, body: impl Into<String>) -> Self {
        let body = body.into();
        if !body.trim().is_empty() {
            self.body_text = Some(body);
        }
        self
    }

    /// The body if there is one, else the snippet.
    pub fn text(&self) -> &str {
        self.body_text
            .as_deref()
            .filter(|b| !b.trim().is_empty())
            .unwrap_or(&self.snippet)
    }

    /// Sender domain only (useful signal for newsletters; no full address is sent).
    pub fn sender_domain(&self) -> Option<&str> {
        self.from
            .email
            .rsplit_once('@')
            .map(|(_, d)| d)
            .filter(|d| !d.is_empty())
    }
}

impl From<&MailItem> for MailInput {
    fn from(m: &MailItem) -> Self {
        Self {
            id: m.id.clone(),
            thread_id: m.thread_id.clone(),
            from: Person {
                name: m.from_name.clone(),
                email: m.from_addr.clone(),
            },
            to: Vec::new(),
            subject: m.subject.clone(),
            snippet: m.snippet.clone(),
            body_text: None,
            date: m.received,
            unread: m.unread,
            starred: m.flagged,
            labels: if m.mailbox.is_empty() {
                Vec::new()
            } else {
                vec![m.mailbox.clone()]
            },
            needs_reply: m.needs_reply,
            source: None,
        }
    }
}

/// One calendar event as the AI sees it (agent-bridge `v1` event shape).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventInput {
    pub id: String,
    #[serde(default)]
    pub calendar: String,
    #[serde(default)]
    pub title: String,
    pub start: Timestamp,
    pub end: Timestamp,
    #[serde(default)]
    pub all_day: bool,
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub attendees_count: Option<u32>,
    #[serde(default)]
    pub meeting_url: Option<String>,
    /// The user's response: accepted, tentative, declined, needs_action, organizer.
    #[serde(default)]
    pub response: Option<String>,
}

impl From<&CalendarEvent> for EventInput {
    fn from(e: &CalendarEvent) -> Self {
        let response = match e.attendance {
            Attendance::Accepted => "accepted",
            Attendance::Tentative => "tentative",
            Attendance::Declined => "declined",
            Attendance::NeedsAction => "needs_action",
            Attendance::Organizer => "organizer",
        };
        Self {
            id: e.id.clone(),
            calendar: e.calendar.clone(),
            title: e.title.clone(),
            start: e.start,
            end: e.end,
            all_day: e.all_day,
            location: e.location.clone(),
            attendees_count: None,
            meeting_url: e.video_url.clone(),
            response: Some(response.into()),
        }
    }
}

/// Convert a slice of provider items.
pub fn mail_inputs(v: &[MailItem]) -> Vec<MailInput> {
    v.iter().map(MailInput::from).collect()
}

pub fn event_inputs(v: &[CalendarEvent]) -> Vec<EventInput> {
    v.iter().map(EventInput::from).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use daily_core::fixtures;

    #[test]
    fn bridge_v1_json_deserialises() {
        let m: MailInput = serde_json::from_str(
            r#"{"id":"g1","thread_id":"t1","from":{"name":"Maya Chen","email":"maya@example.com"},
                "to":["me@example.com"],"subject":"Contract","snippet":"Can you check…",
                "body_text":"Full text","date":"2026-12-08T08:00:00Z","unread":true,
                "starred":false,"labels":["INBOX","IMPORTANT"],"source":"gmail"}"#,
        )
        .unwrap();
        assert_eq!(m.sender_domain(), Some("example.com"));
        assert_eq!(m.text(), "Full text");
        assert!(!m.needs_reply);

        let e: EventInput = serde_json::from_str(
            r##"{"id":"e1","calendar":"Work","title":"Standup","start":"2026-12-08T09:00:00Z",
                "end":"2026-12-08T09:15:00Z","all_day":false,"location":null,
                "attendees_count":6,"meeting_url":"https://meet.example.com/x","color":"#00f0ff"}"##,
        )
        .unwrap();
        assert_eq!(e.attendees_count, Some(6));
    }

    #[test]
    fn converts_core_items() {
        let m = MailInput::from(&fixtures::mail()[0]);
        assert_eq!(m.text(), m.snippet);
        assert_eq!(m.clone().with_body("  ").text(), m.snippet);
        assert_eq!(m.with_body("body").text(), "body");
        let e = EventInput::from(&fixtures::events()[0]);
        assert!(e.response.is_some());
    }
}
