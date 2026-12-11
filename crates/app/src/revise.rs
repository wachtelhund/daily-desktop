//! "Ask for changes" on a proposal (v0.10.10). The user wants the proposal mostly as is,
//! but changed ("make it shorter", "ask for the price too"): one `act` request on the same
//! item, whose prompt carries the user's instruction and the original proposal, asking for a
//! revised proposal and nothing else. The protocol is unchanged, so connected agents need no
//! update (docs/agent-protocol.md, section 4).
//!
//! The original actions become `superseded` (local to Nod), never `dismissed`: they are not
//! sent as `previous_dismissed`, so nothing stops the agent from proposing the revision.

use crate::agent::{self, ActionOwner, Request};
use chrono::{DateTime, Utc};
use daily_core::{ActionStatus, ProposalAction, Result};
use daily_store::Store;

/// The matter chat's user turn, and the label of a superseded action.
pub const ASKED: &str = "Changes asked";
/// Longest instruction kept (characters).
pub const INSTRUCTION_MAX: usize = 2000;
/// Longest text of one action field quoted in the prompt (characters).
const QUOTE_MAX: usize = 4000;

/// The instruction to send: trimmed and capped, `None` when empty (nothing is sent).
pub fn instruction(t: &str) -> Option<String> {
    let t = t.trim();
    (!t.is_empty()).then(|| t.chars().take(INSTRUCTION_MAX).collect())
}

/// An "Ask for changes" request, as `agent::request_in` handles it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    pub owner: ActionOwner,
    pub action_id: String,
    pub instruction: String,
}

impl Ask {
    pub fn of(req: &Request) -> Option<Self> {
        match req {
            Request::AskChanges {
                owner,
                action_id,
                instruction,
                ..
            } => Some(Self {
                owner: owner.clone(),
                action_id: action_id.clone(),
                instruction: instruction.clone(),
            }),
            _ => None,
        }
    }

    /// The matter chat's user turn: "Changes asked: <instruction>".
    pub fn turn(&self) -> String {
        format!("{ASKED}: {}", self.instruction)
    }

    /// The `act` prompt: the instruction first, then the proposal it is about.
    pub fn prompt(&self, store: &Store) -> String {
        let mut p = format!(
            "Revise your proposal. The user asks for changes: {}\n\n\
             Do not execute anything. Answer with a revised proposal for the user to approve \
             (the same kind of actions, changed as asked). The proposal below is replaced and \
             will not be approved.\n",
            self.instruction
        );
        let (summary, actions) = self.original(store);
        match &self.owner {
            ActionOwner::Request(r) => p.push_str(&format!("\nProposal (request_id {r}):\n")),
            ActionOwner::Matter(m) => {
                p.push_str(&format!("\nAction of matter {m} (matter actions[]):\n"))
            }
        }
        if let Some(s) = summary.filter(|s| !s.trim().is_empty()) {
            p.push_str(&format!("Summary: {}\n", clip(&s)));
        }
        for a in &actions {
            let about = if a.action_id == self.action_id {
                " (the user asked about this one)"
            } else {
                ""
            };
            p.push_str(&format!(
                "- Action {} \"{}\" [{}]{about}\n",
                a.action_id, a.label, a.kind
            ));
            if let Some(d) = a.description.as_deref().filter(|d| !d.trim().is_empty()) {
                p.push_str(&format!("  {}\n", clip(d)));
            }
            for f in &a.fields {
                p.push_str(&format!("  {}: {}\n", f.label, clip(&f.value)));
            }
        }
        fit(p)
    }

    /// The proposal's summary and the actions this replaces: every action of a proposal still
    /// waiting on the user (the revision replaces the whole proposal), or the one matter action.
    fn original(&self, store: &Store) -> (Option<String>, Vec<ProposalAction>) {
        match &self.owner {
            ActionOwner::Request(r) => {
                let Some(p) = agent::stored_result(store, r).and_then(|r| r.proposal) else {
                    return (None, Vec::new());
                };
                let open = p
                    .actions
                    .into_iter()
                    .filter(|a| a.action_id == self.action_id || a.status == ActionStatus::Proposed)
                    .collect();
                (Some(p.summary), open)
            }
            ActionOwner::Matter(_) => (
                None,
                agent::find_action(store, &self.owner, &self.action_id)
                    .into_iter()
                    .collect(),
            ),
        }
    }

    /// Mark what this replaces superseded (persisted; a later agent status still wins, but
    /// nothing goes back to proposed).
    pub fn supersede(&self, store: &Store, now: DateTime<Utc>) -> Result<()> {
        let only = match &self.owner {
            ActionOwner::Request(_) => None,
            ActionOwner::Matter(_) => Some(self.action_id.as_str()),
        };
        let moved = agent::update_actions(store, &self.owner, only, now, |x| {
            (x.status == ActionStatus::Proposed).then(|| {
                let mut x = x.clone();
                x.status = ActionStatus::Superseded;
                x.changes_asked = Some(self.instruction.clone());
                x
            })
        })?;
        if let Some(agent::Moved::Result(r)) = moved {
            agent::note_thread(&r);
            agent::announce(store, vec![r.request_id], now)?;
        }
        Ok(())
    }
}

/// The same action content (what the agent sent, without status, link,
/// error or Nod's local notes): a re-push of a superseded action with the
/// same id and content stays superseded; changed content is a new proposal.
pub fn same_content(a: &ProposalAction, b: &ProposalAction) -> bool {
    let norm = |x: &ProposalAction| {
        let mut x = x.clone();
        x.normalize();
        agent::action_object(&x)
    };
    norm(a) == norm(b)
}

/// A matter push over stored actions (`old`): a superseded action the agent re-pushes
/// unchanged stays superseded (with what was asked); a changed one is proposed again.
pub fn keep_superseded(old: &[ProposalAction], new: &mut [ProposalAction]) {
    for n in new.iter_mut() {
        let Some(o) = old
            .iter()
            .find(|o| o.action_id == n.action_id && o.status == ActionStatus::Superseded)
        else {
            continue;
        };
        if n.status != ActionStatus::Superseded {
            continue; // the agent moved it on (dismissed, done, ...)
        }
        if same_content(o, n) {
            n.changes_asked = o.changes_asked.clone();
        } else {
            n.status = ActionStatus::Proposed;
            n.changes_asked = None;
        }
    }
}

/// The prompt within the protocol's text limit (bytes), cut on a character boundary.
fn fit(mut p: String) -> String {
    let max = daily_agentlink::webhook::MAX_TEXT;
    if p.len() > max {
        let mut end = max - '…'.len_utf8();
        while !p.is_char_boundary(end) {
            end -= 1;
        }
        p.truncate(end);
        p.push('…');
    }
    p
}

fn clip(s: &str) -> String {
    let t: String = s.chars().take(QUOTE_MAX).collect();
    if s.chars().count() > QUOTE_MAX {
        format!("{t}…")
    } else {
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::{previous_dismissed, request_in, stored_result};
    use daily_core::matters::{ActivityState, MatterRef};
    use daily_core::{AgentItem, AgentItemType};
    use serde_json::{Value, json};

    fn temp_dir() -> std::path::PathBuf {
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let d = std::env::temp_dir().join(format!(
            "nod-revise-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn agent_push(store: &Store, items: Value, at: DateTime<Utc>) {
        let b =
            daily_agentlink::ingest::parse_agent(&json!({"schema": "v1", "items": items})).unwrap();
        crate::ingest::apply_agent(store, b, at).unwrap();
    }

    #[test]
    fn instruction_is_trimmed_capped_and_never_empty() {
        assert_eq!(
            instruction("  Make it shorter \n"),
            Some("Make it shorter".into())
        );
        assert_eq!(instruction(" \n\t "), None);
        assert_eq!(
            instruction(&"x".repeat(INSTRUCTION_MAX + 5)).map(|s| s.chars().count()),
            Some(INSTRUCTION_MAX)
        );
        assert!(
            fit("é".repeat(daily_agentlink::webhook::MAX_TEXT)).len()
                <= daily_agentlink::webhook::MAX_TEXT
        );
    }

    /// Fabricated ids: a proposal on a matter, Ask for changes on one action. Exactly one
    /// request goes out: a matter `act` whose prompt carries the instruction and the
    /// proposal; the proposal is superseded (not dismissed, so it never shows up in
    /// `previous_dismissed`), and the instruction is in the matter's history.
    #[test]
    fn ask_for_changes_is_one_act_and_supersedes_without_dismissing() {
        let d = temp_dir();
        crate::memory::set_path_for_tests(Some(d.join("memory.sqlite")));
        let mut store = Store::open(&d.join("cache.db")).unwrap();
        let b = daily_agentlink::ingest::parse_matters(&daily_agentlink::ingest::sample_matters())
            .unwrap();
        crate::ingest::apply_matters(&mut store, b, Utc::now()).unwrap();
        let mid = "m-example-grid";
        let t0 = Utc::now() - chrono::Duration::minutes(30);
        let at = |m: i64| t0 + chrono::Duration::minutes(m);
        let d1 = request_in(
            &store,
            Request::DoIt {
                matter: MatterRef {
                    id: mid.into(),
                    step_id: None,
                },
                prompt: None,
                step_ids: Vec::new(),
            },
            at(0),
        )
        .unwrap();
        agent_push(
            &store,
            json!([{"request_id": d1, "kind": "do_it", "status": "needs_you", "matter_id": mid,
                "proposal": {"summary": "Reply to the installer", "actions": [
                    {"id": "a1", "label": "Reply to the installer", "kind": "mail.reply",
                     "description": "Sends a reply in the thread",
                     "fields": [{"name": "body", "label": "Message", "type": "textarea",
                                 "value": "Hello, Thursday works for us. Best regards"}]},
                    {"id": "a2", "label": "Note it in the project", "kind": "arc.note"}]}}]),
            at(1),
        );
        let before = store.outbox_recent(0, 100).unwrap().len();
        let rid = request_in(
            &store,
            Request::AskChanges {
                item: AgentItem {
                    kind: AgentItemType::Matter,
                    id: mid.into(),
                },
                owner: ActionOwner::Request(d1.clone()),
                action_id: "a1".into(),
                instruction: "Make it shorter and ask for the price".into(),
            },
            at(2),
        )
        .unwrap();
        assert_eq!(
            store.outbox_recent(0, 100).unwrap().len(),
            before + 1,
            "one request"
        );
        let e = store.outbox_get(&rid).unwrap().unwrap();
        assert_eq!(
            e.kind, "act",
            "an existing kind: connected agents need no change"
        );
        let body: Value = serde_json::from_str(&e.body).unwrap();
        assert_eq!(body["item"], json!({"type": "matter", "id": mid}));
        assert_eq!(body["matter_id"], json!(mid));
        assert!(body.get("thread").is_some() && body.get("memory").is_some());
        assert!(
            body.get("previous_dismissed").is_none(),
            "nothing was dismissed"
        );
        let p = body["prompt"].as_str().unwrap();
        for want in [
            "Make it shorter and ask for the price",
            "Do not execute anything",
            "revised proposal",
            &format!("request_id {d1}"),
            "Reply to the installer",
            "Action a1",
            "(the user asked about this one)",
            "Action a2",
            "Hello, Thursday works for us",
        ] {
            assert!(p.contains(want), "{want:?} not in {p:?}");
        }
        // Superseded, not dismissed; the old proposal no longer waits on the user.
        let r = stored_result(&store, &d1).unwrap();
        let acts = &r.proposal.as_ref().unwrap().actions;
        assert!(acts.iter().all(|a| a.status == ActionStatus::Superseded));
        assert_eq!(
            acts[0].changes_asked.as_deref(),
            Some("Make it shorter and ask for the price")
        );
        assert_eq!(crate::agent::result_state(&r), ActivityState::Done);
        assert!(previous_dismissed(&store, mid, at(3)).is_empty());
        // Never sent back to the agent as part of the action.
        let obj = crate::agent::action_object(&acts[0]).unwrap();
        assert!(obj.get("changes_asked").is_none() && obj.get("status").is_none());
        // The instruction is in the matter's history.
        let turns: Vec<String> = crate::memory::thread(mid)
            .into_iter()
            .map(|t| t.text)
            .collect();
        assert!(
            turns.contains(&"Changes asked: Make it shorter and ask for the price".to_owned()),
            "{turns:?}"
        );
        // The revised proposal arrives as the act's answer and waits on the user.
        agent_push(
            &store,
            json!([{"request_id": rid, "kind": "act", "status": "needs_you", "matter_id": mid,
                "proposal": {"summary": "Shorter reply", "actions": [
                    {"id": "b1", "label": "Reply to the installer", "kind": "mail.reply"}]}}]),
            at(4),
        );
        let r2 = stored_result(&store, &rid).unwrap();
        assert_eq!(crate::agent::result_state(&r2), ActivityState::NeedsYou);
        // A late re-push of the old proposal does not bring it back.
        agent_push(
            &store,
            json!([{"request_id": d1, "kind": "do_it", "status": "needs_you", "matter_id": mid,
                "proposal": {"summary": "Reply to the installer", "actions": [
                    {"id": "a1", "label": "Reply to the installer", "kind": "mail.reply"}]}}]),
            at(5),
        );
        let r = stored_result(&store, &d1).unwrap();
        assert_eq!(
            r.proposal.unwrap().actions[0].status,
            ActionStatus::Superseded
        );
        crate::memory::set_path_for_tests(None);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A matter push carrying one action (fabricated).
    fn push_matter(store: &mut Store, actions: Value) {
        let v = json!({"schema": "v1", "source": "agent", "mode": "merge", "items": [
            {"id": "m-depot", "title": "Example depot: grid connection",
             "status": "Offer overdue", "state": "waiting", "priority": 1,
             "updated_at": "2026-12-09T08:00:00Z", "actions": actions}]});
        let b = daily_agentlink::ingest::parse_matters(&v).unwrap();
        crate::ingest::apply_matters(store, b, Utc::now()).unwrap();
    }

    fn matter_actions(store: &Store) -> Vec<ProposalAction> {
        store
            .get_many::<daily_core::matters::Matter>(&["m-depot"])
            .unwrap()
            .pop()
            .unwrap()
            .actions
    }

    /// v0.10.10 fix: a superseded matter action the agent pushes again unchanged (same id,
    /// same content, even marked proposed) stays superseded; a changed one or a new id is a
    /// new proposal (Review).
    #[test]
    fn a_superseded_matter_action_repushed_unchanged_stays_superseded() {
        let d = temp_dir();
        crate::memory::set_path_for_tests(Some(d.join("memory.sqlite")));
        let mut store = Store::open(&d.join("cache.db")).unwrap();
        let follow = json!({"id": "follow-up", "label": "Send the grid operator a follow-up",
            "kind": "mail.send", "description": "Sends a short follow-up.",
            "fields": [{"name": "body", "label": "Message", "type": "textarea",
                        "value": "Hello, when can we expect the offer?"}]});
        push_matter(&mut store, json!([follow.clone()]));
        request_in(
            &store,
            Request::AskChanges {
                item: AgentItem {
                    kind: AgentItemType::Matter,
                    id: "m-depot".into(),
                },
                owner: ActionOwner::Matter("m-depot".into()),
                action_id: "follow-up".into(),
                instruction: "Make it friendlier".into(),
            },
            Utc::now(),
        )
        .unwrap();
        let st = |s: &Store| {
            matter_actions(s)
                .into_iter()
                .map(|a| (a.action_id, a.status))
                .collect::<Vec<_>>()
        };
        assert_eq!(st(&store), [("follow-up".into(), ActionStatus::Superseded)]);
        // The same action again (as is, and explicitly proposed): still superseded.
        push_matter(&mut store, json!([follow.clone()]));
        let mut proposed = follow.clone();
        proposed["status"] = json!("proposed");
        push_matter(&mut store, json!([proposed]));
        assert_eq!(st(&store), [("follow-up".into(), ActionStatus::Superseded)]);
        assert_eq!(
            matter_actions(&store)[0].changes_asked.as_deref(),
            Some("Make it friendlier")
        );
        // A new id next to it: a new proposal; the old one stays superseded.
        let mut fresh = follow.clone();
        fresh["id"] = json!("follow-up-2");
        push_matter(&mut store, json!([follow.clone(), fresh]));
        assert_eq!(
            st(&store),
            [
                ("follow-up".into(), ActionStatus::Superseded),
                ("follow-up-2".into(), ActionStatus::Proposed)
            ]
        );
        // The same id with changed content: the revision, shown for review.
        let mut changed = follow;
        changed["fields"][0]["value"] = json!("Hi! Could you share the offer date? Thanks");
        push_matter(&mut store, json!([changed]));
        let acts = matter_actions(&store);
        assert_eq!(acts[0].status, ActionStatus::Proposed);
        assert_eq!(acts[0].changes_asked, None);
        crate::memory::set_path_for_tests(None);
        let _ = std::fs::remove_dir_all(&d);
    }
}
