//! Proactive ready proposals (v0.10.8): a sync routine pushes a `do_it` proposal for a matter
//! on its own (`request_id` such as `proactive-…`), without the user ever pressing
//! "Do it for me". Nod never sent that request, so on first sight it is recorded as a
//! delivered `do_it` on the matter: from then on the card, the Activity row, Review, Accept
//! (the normal approve round trip) and Dismiss treat it like any other do_it.
//!
//! Never resurrects anything: a proposal for an unknown, done or snoozed matter is ignored with
//! a warning, and once the user dismissed a proactive proposal later pushes of the same
//! `request_id` are ignored (a newer `request_id` for the same matter may show again).

use crate::agent::{self, Request};
use chrono::{DateTime, Utc};
use daily_agentlink::ingest::AgentUpdate;
use daily_core::matters::{Matter, MatterRef, MatterState};
use daily_core::{ActionStatus, AgentKind, AgentResult, Result};
use daily_store::{OutboxEntry, Store};

/// kv: the request ids Nod adopted as proactive proposals (id -> unix seconds).
const KEY: &str = "agent.proactive";

/// Why a result for a request Nod never sent was not adopted (the ingest warning).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Skip {
    /// Not a proactive proposal at all: the classic "unknown request_id".
    Unknown,
    /// A proactive proposal that can not be shown.
    Ignored(String),
}

/// Adopt `u` (a result whose `request_id` is not in the outbox) when it is a proactive
/// `do_it` proposal for an open matter: write the delivered request it answers and return it.
pub fn adopt(
    store: &Store,
    u: &AgentUpdate,
    now: DateTime<Utc>,
) -> Result<std::result::Result<OutboxEntry, Skip>> {
    let id = &u.request_id;
    if u.kind != AgentKind::DoIt {
        return Ok(Err(Skip::Unknown));
    }
    let Some(m) = u.matter_id.as_deref() else {
        return Ok(Err(Skip::Ignored(format!(
            "{id}: a proactive do_it needs matter_id; ignored"
        ))));
    };
    let Some(matter) = store.get_many::<Matter>(&[m])?.pop() else {
        return Ok(Err(Skip::Ignored(format!(
            "{id}: unknown matter_id {m:?}; ignored"
        ))));
    };
    if matter.state == MatterState::Done {
        return Ok(Err(Skip::Ignored(format!(
            "{id}: matter {m:?} is done; ignored"
        ))));
    }
    if crate::snooze::load_in(store)?.contains_key(m) {
        return Ok(Err(Skip::Ignored(format!(
            "{id}: matter {m:?} is snoozed; ignored"
        ))));
    }
    let req = Request::DoIt {
        matter: MatterRef {
            id: m.to_owned(),
            step_id: u.step_id.clone(),
        },
        prompt: None,
        step_ids: Vec::new(),
    };
    let title: String = format!("Ready: {}", matter.title.trim())
        .chars()
        .take(120)
        .collect();
    let mut body = req.into_body(id.clone());
    body.title = Some(title.clone());
    body.matter_id = Some(m.to_owned());
    body.memory = Some(crate::memory::memory_for_request(m)?);
    agent::push_body(store, id, AgentKind::DoIt, body, title, now)?;
    // Already "delivered": the agent made it; nothing is sent.
    store.outbox_delivered(id, now.timestamp())?;
    agent::add_id(store, KEY, id, now)?;
    Ok(store.outbox_get(id)?.ok_or(Skip::Unknown))
}

/// Whether `request_id` is a proactive proposal Nod adopted.
pub fn is_proactive(store: &Store, request_id: &str) -> bool {
    agent::has_id(store, KEY, request_id)
}

/// The user already turned proactive proposal `prev` down (dismissed it, or hid its row): a
/// later push of the same request never brings it back.
pub fn dismissed(store: &Store, prev: Option<&AgentResult>) -> bool {
    let Some(r) = prev else {
        return false;
    };
    if agent::row_dismissed(store, &r.request_id) {
        return true;
    }
    r.proposal.as_ref().is_some_and(|p| {
        p.actions
            .iter()
            .any(|a| a.status == ActionStatus::Dismissed)
            && !p.actions.iter().any(|a| a.status == ActionStatus::Proposed)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::{activity_in, request_in};
    use daily_core::matters::ActivityState;
    use serde_json::{Value, json};

    fn store() -> (Store, std::path::PathBuf) {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let d = std::env::temp_dir().join(format!(
            "nod-proactive-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        crate::memory::set_path_for_tests(Some(d.join("memory.sqlite")));
        let mut s = Store::open(&d.join("cache.db")).unwrap();
        let matters = json!({"schema": "v1", "mode": "merge", "items": [
            {"id": "m-open", "title": "Supplier delivery date", "status": "Waiting on the supplier",
             "state": "waiting", "priority": 1, "updated_at": "2026-12-09T08:00:00Z",
             "next_steps": [{"id": "s1", "text": "Ask for the delivery date"}]},
            {"id": "m-done", "title": "Old invoice", "status": "Paid", "state": "done",
             "priority": 2, "updated_at": "2026-12-09T08:00:00Z"},
            {"id": "m-later", "title": "Office plants", "status": "Someday", "state": "active",
             "priority": 3, "updated_at": "2026-12-09T08:00:00Z"}]});
        let b = daily_agentlink::ingest::parse_matters(&matters).unwrap();
        crate::ingest::apply_matters(&mut s, b, Utc::now()).unwrap();
        (s, d)
    }

    fn push(store: &Store, items: Value) -> Value {
        let b = daily_agentlink::ingest::parse_agent(
            &json!({"schema": "v1", "source": "agent", "items": items}),
        )
        .unwrap();
        crate::ingest::apply_agent(store, b, Utc::now()).unwrap().0
    }

    /// What a sync routine pushes: no prior do_it request, top-level `actions`.
    fn proposal(id: &str, matter: &str) -> Value {
        json!({"request_id": id, "kind": "do_it", "status": "needs_you", "matter_id": matter,
               "summary": "Ask the supplier for the delivery date.",
               "actions": [{"id": "a1", "label": "Send follow-up", "kind": "mail.send",
                            "description": "Mails the supplier asking for the date."}]})
    }

    fn row(store: &Store, id: &str) -> Option<daily_core::matters::ActivityEntry> {
        activity_in(store, Utc::now())
            .unwrap()
            .into_iter()
            .find(|e| e.request_id == id)
    }

    #[test]
    fn cold_proactive_proposal_is_ready_on_its_matter() {
        let (s, d) = store();
        let out = push(&s, json!([proposal("proactive-1", "m-open")]));
        assert_eq!(
            (out["new"].as_u64(), out["ignored"].as_u64()),
            (Some(1), Some(0)),
            "{out}"
        );
        // Recorded as a delivered do_it: never sent to the agent.
        let sent = s.outbox_get("proactive-1").unwrap().unwrap();
        assert_eq!(sent.kind, "do_it");
        assert!(sent.delivered_at.is_some());
        assert!(s.outbox_due(i64::MAX, 10).unwrap().is_empty());
        assert!(is_proactive(&s, "proactive-1"));
        let r = row(&s, "proactive-1").unwrap();
        assert_eq!(r.state, ActivityState::NeedsYou);
        assert_eq!(r.matter_id.as_deref(), Some("m-open"));
        assert_eq!(
            r.summary.as_deref(),
            Some("Ask the supplier for the delivery date.")
        );
        let res = crate::agent::stored_result(&s, "proactive-1").unwrap();
        let p = res.proposal.unwrap();
        assert_eq!(p.actions.len(), 1);
        assert_eq!(p.actions[0].label, "Send follow-up");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn duplicate_push_is_idempotent_and_approve_goes_out_once() {
        let (s, d) = store();
        push(&s, json!([proposal("proactive-2", "m-open")]));
        let out = push(&s, json!([proposal("proactive-2", "m-open")]));
        assert_eq!(
            (out["new"].as_u64(), out["updated"].as_u64()),
            (Some(0), Some(1)),
            "{out}"
        );
        let all = |s: &Store| {
            activity_in(s, Utc::now())
                .unwrap()
                .into_iter()
                .filter(|e| e.matter_id.as_deref() == Some("m-open"))
                .count()
        };
        assert_eq!(all(&s), 1);
        // Accept: the normal approve, naming the proactive request.
        let ap = request_in(
            &s,
            Request::Approve {
                request_id: "proactive-2".into(),
                action_id: "a1".into(),
                edited_text: None,
            },
            Utc::now(),
        )
        .unwrap();
        let body: Value = serde_json::from_str(&s.outbox_get(&ap).unwrap().unwrap().body).unwrap();
        assert_eq!(body["approve"]["request_id"], "proactive-2");
        let a = crate::agent::stored_result(&s, "proactive-2")
            .unwrap()
            .proposal
            .unwrap();
        assert_eq!(a.actions[0].status, ActionStatus::Approved);
        // The routine pushes the same offer again: it stays approved, nothing new to accept.
        push(&s, json!([proposal("proactive-2", "m-open")]));
        let a = crate::agent::stored_result(&s, "proactive-2")
            .unwrap()
            .proposal
            .unwrap();
        assert_eq!(a.actions[0].status, ActionStatus::Approved);
        assert_ne!(
            row(&s, "proactive-2").unwrap().state,
            ActivityState::NeedsYou
        );
        let approves = s
            .outbox_recent(0, 100)
            .unwrap()
            .into_iter()
            .filter(|e| e.kind == "approve")
            .count();
        assert_eq!(approves, 1);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn dismissed_stays_dismissed_but_a_newer_offer_shows() {
        let (s, d) = store();
        push(&s, json!([proposal("proactive-3", "m-open")]));
        request_in(
            &s,
            Request::Dismiss {
                request_id: "proactive-3".into(),
                action_id: None,
                comment: None,
            },
            Utc::now(),
        )
        .unwrap();
        assert_ne!(
            row(&s, "proactive-3").unwrap().state,
            ActivityState::NeedsYou
        );
        // Same request again, even with another action: ignored.
        let mut again = proposal("proactive-3", "m-open");
        again["actions"][0]["id"] = json!("a2");
        let out = push(&s, json!([again]));
        assert_eq!(out["ignored"].as_u64(), Some(1), "{out}");
        assert_ne!(
            row(&s, "proactive-3").unwrap().state,
            ActivityState::NeedsYou
        );
        // A newer offer for the same matter may show.
        push(&s, json!([proposal("proactive-4", "m-open")]));
        assert_eq!(
            row(&s, "proactive-4").unwrap().state,
            ActivityState::NeedsYou
        );
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn unknown_done_and_snoozed_matters_are_never_resurrected() {
        let (s, d) = store();
        let m = s.get_many::<Matter>(&["m-later"]).unwrap().pop().unwrap();
        let mut sn = crate::snooze::Snoozes::new();
        sn.insert(
            m.id.clone(),
            crate::snooze::Snooze::new(&m, crate::snooze::Preset::NextWeek, &Utc::now()),
        );
        crate::snooze::save_in(&s, &sn).unwrap();
        let out = push(
            &s,
            json!([
                proposal("proactive-x", "m-nowhere"),
                proposal("proactive-d", "m-done"),
                proposal("proactive-s", "m-later"),
                {"request_id": "proactive-n", "kind": "do_it", "status": "needs_you",
                 "summary": "No matter named"},
                {"request_id": "stranger", "kind": "fix", "status": "done", "summary": "?"}
            ]),
        );
        assert_eq!(out["ignored"].as_u64(), Some(5), "{out}");
        let w = out["warnings"].to_string();
        assert!(w.contains("unknown matter_id"), "{w}");
        assert!(w.contains("is done"), "{w}");
        assert!(w.contains("is snoozed"), "{w}");
        assert!(w.contains("needs matter_id"), "{w}");
        assert!(w.contains("stranger: unknown request_id"), "{w}");
        for id in ["proactive-x", "proactive-d", "proactive-s", "proactive-n"] {
            assert!(s.outbox_get(id).unwrap().is_none(), "{id}");
        }
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn a_question_without_actions_needs_the_user() {
        let (s, d) = store();
        push(
            &s,
            json!([{"request_id": "proactive-q", "kind": "do_it", "status": "needs_you",
                    "matter_id": "m-open", "summary": "Which supplier contact should I write to?"}]),
        );
        let r = row(&s, "proactive-q").unwrap();
        assert_eq!(r.state, ActivityState::NeedsYou);
        let res = crate::agent::stored_result(&s, "proactive-q").unwrap();
        assert!(res.proposal.is_none());
        let _ = std::fs::remove_dir_all(d);
    }
}
