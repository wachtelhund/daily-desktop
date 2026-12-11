//! "Fix": the reusable proposal component. Any item (mail, event, PR,
//! issue, Arc) gets a Fix button; pressing it sends a `fix` request to the
//! user's agent (signed webhook, dd-link's outbox) and shows a card here:
//!
//! pending ("<agent> is looking into it…", synthwave sweep) -> proposal
//! (summary + 1-3 action cards: preview, Approve / Edit text / Dismiss) ->
//! per action approved -> running -> done (link) / failed (retry).
//!
//! Nothing runs without an explicit Approve; the agent executes, Daily only
//! shows. State is upserted from `ingest agent` results by request id
//! (+ action id), so later pushes move actions along live.

use super::widgets::{mono, muted};
use super::{App, Message};
use crate::motion;
use crate::theme::{self, color, size, space};
use crate::ui::widgets::text;
use iced::widget::{Column, Space, column, container, row, text_editor};
use iced::{Alignment, Color, Element, Length};
use std::time::Instant;

/// What a fix is about: `item` on the wire (`type` + id).
pub use daily_core::{AgentItem as Target, AgentItemType as Kind};

/// Small monochrome text label for an item kind (no glyphs).
fn kind_label(k: Kind) -> &'static str {
    match k {
        Kind::Mail => "Mail",
        Kind::Event => "Event",
        Kind::Pr => "PR",
        Kind::Issue => "Issue",
        Kind::Arc => "Project",
        Kind::Matter => "Matter",
    }
}

pub use daily_core::format::MessageFormat;
pub use daily_core::{ActionStatus, ProposalAction as Action};

fn status_label(s: ActionStatus) -> &'static str {
    match s {
        ActionStatus::Proposed => "Proposed",
        ActionStatus::Approved => "Approved",
        ActionStatus::Running => "Running",
        ActionStatus::Sending => "Sending",
        ActionStatus::Sent => "Sent",
        ActionStatus::Done => "Done",
        ActionStatus::Failed => "Failed",
        ActionStatus::Dismissed => "Dismissed",
        ActionStatus::Superseded => crate::revise::ASKED,
    }
}

fn status_color(s: ActionStatus) -> Color {
    match s {
        ActionStatus::Proposed => color::ACCENT.get(),
        ActionStatus::Approved | ActionStatus::Running | ActionStatus::Sending => {
            color::ACCENT.get()
        }
        ActionStatus::Sent => color::OK.get(),
        ActionStatus::Done => color::OK.get(),
        ActionStatus::Failed => color::URGENT.get(),
        ActionStatus::Dismissed | ActionStatus::Superseded => color::TEXT_FAINT.get(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// Sent (or queued); the agent has not answered yet.
    Pending,
    Proposal {
        summary: String,
        actions: Vec<Action>,
    },
    Failed {
        error: String,
        /// The proposal's summary, if the failed run had one: still shown
        /// (read-only) under the error (v0.10.10).
        proposal: Option<String>,
    },
    /// The whole proposal was dismissed.
    Dismissed,
}

/// One fix request and what the agent made of it.
#[derive(Debug, Clone)]
pub struct Fix {
    pub request_id: String,
    pub target: Target,
    /// The item's title, for the card header.
    pub title: String,
    /// For "Act": what the user asked the agent to do; for "Do it for me"
    /// on a step, the step.
    pub prompt: Option<String>,
    /// Card label: FIX, ACT or DO IT FOR ME.
    pub label: &'static str,
    /// For "Do it for me" on one step: its id (to re-send it).
    pub step_id: Option<String>,
    /// For "Do it for me": the steps asked for (`params.step_ids`).
    pub step_ids: Vec<String>,
    pub since: Instant,
    pub state: State,
}

/// The open "Act" prompt box: an item and what to tell the agent.
#[derive(Debug)]
pub struct Compose {
    pub target: Target,
    pub title: String,
    pub content: text_editor::Content,
}

pub const ACT_INPUT_ID: &str = "act-prompt";

/// A request the UI asks dd-link to send (the outbox owns retries).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outgoing {
    Fix {
        request_id: String,
        target: Target,
        prompt: Option<String>,
    },
    /// Approve action `action_id` of the proposal on `request_id`.
    Approve {
        request_id: String,
        action_id: String,
        /// Final field values by name (`{}` when the action has none).
        inputs: std::collections::BTreeMap<String, String>,
    },
    /// Approve an action of a matter (`request_id` is local, for the tray).
    ApproveMatter {
        request_id: String,
        matter_id: String,
        action_id: String,
        inputs: std::collections::BTreeMap<String, String>,
    },
    /// Dismiss an action of a matter.
    DismissMatter {
        request_id: String,
        matter_id: String,
        action_id: String,
        comment: Option<String>,
    },
    Dismiss {
        request_id: String,
        action_id: Option<String>,
        /// The user's "why not" (dismiss of one action only).
        comment: Option<String>,
    },
    /// "Act": the user's own instruction about an item; answered like a fix.
    Act {
        request_id: String,
        target: Target,
        prompt: String,
    },
    /// "Do it for me" on a matter or one of its steps.
    DoIt {
        request_id: String,
        matter: daily_core::matters::MatterRef,
        /// The steps to do (selected, or every step not done yet).
        step_ids: Vec<String>,
    },
    /// A free question from the AI panel, optionally about an item.
    Ask {
        request_id: String,
        prompt: String,
        item: Option<Target>,
    },
    /// "Ask for changes" on a proposal (v0.10.10): an `act` on `target`
    /// asking for a revised proposal; a new card waits for it.
    AskChanges {
        request_id: String,
        target: Target,
        owner: crate::agent::ActionOwner,
        action_id: String,
        instruction: String,
    },
}

impl Outgoing {
    pub fn request_id(&self) -> &str {
        match self {
            Outgoing::Fix { request_id, .. }
            | Outgoing::Approve { request_id, .. }
            | Outgoing::ApproveMatter { request_id, .. }
            | Outgoing::DismissMatter { request_id, .. }
            | Outgoing::Dismiss { request_id, .. }
            | Outgoing::Ask { request_id, .. }
            | Outgoing::Act { request_id, .. }
            | Outgoing::AskChanges { request_id, .. }
            | Outgoing::DoIt { request_id, .. } => request_id,
        }
    }

    /// The request for dd-link's outbox (`agent::request` signs and
    /// delivers it; approve/dismiss get their own id there).
    pub fn to_request(&self) -> crate::agent::Request {
        use crate::agent::Request;
        match self.clone() {
            Outgoing::Fix { target, prompt, .. } => Request::Fix {
                item: target,
                prompt,
            },
            Outgoing::Ask { prompt, item, .. } => Request::Ask { prompt, item },
            Outgoing::DoIt {
                matter, step_ids, ..
            } => Request::DoIt {
                matter,
                prompt: None,
                step_ids,
            },
            Outgoing::Act { target, prompt, .. } => Request::Act {
                item: target,
                prompt,
            },
            Outgoing::AskChanges {
                target,
                owner,
                action_id,
                instruction,
                ..
            } => Request::AskChanges {
                item: target,
                owner,
                action_id,
                instruction,
            },
            Outgoing::Approve {
                request_id,
                action_id,
                inputs,
            } => Request::ApproveAction {
                owner: crate::agent::ActionOwner::Request(request_id),
                action_id,
                inputs,
            },
            Outgoing::ApproveMatter {
                matter_id,
                action_id,
                inputs,
                ..
            } => Request::ApproveAction {
                owner: crate::agent::ActionOwner::Matter(matter_id),
                action_id,
                inputs,
            },
            Outgoing::DismissMatter {
                matter_id,
                action_id,
                comment,
                ..
            } => Request::DismissMatterAction {
                matter_id,
                action_id,
                comment,
            },
            Outgoing::Dismiss {
                request_id,
                action_id,
                comment,
            } => Request::Dismiss {
                request_id,
                action_id,
                comment,
            },
        }
    }
}

/// An agent result for a fix (mirrors one `ingest agent` item).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    pub request_id: String,
    /// The agent is still on it (pending/running).
    pub working: bool,
    pub failed: Option<String>,
    pub summary: Option<String>,
    pub actions: Vec<Action>,
    /// How the agent's text reads (markdown when absent).
    pub format: MessageFormat,
}

impl From<&daily_core::AgentResult> for Update {
    fn from(r: &daily_core::AgentResult) -> Self {
        let failed = r.status.is_failure().then(|| {
            let e = r
                .error
                .clone()
                .unwrap_or_else(|| "The agent reported a failure.".into());
            // Keep "expired" visible on the card when only the code says it.
            if daily_core::is_expired_error(r.error_code.as_deref(), None)
                && !is_expired(None, Some(&e))
            {
                format!("Proposal expired. {e}")
            } else {
                e
            }
        });
        let (summary, actions) = match &r.proposal {
            Some(p) => (Some(p.summary.clone()), p.actions.clone()),
            // A failed run's summary is only ever its proposal's (kept under the error).
            None if r.status.is_failure() => (None, Vec::new()),
            None => (r.summary.clone(), Vec::new()),
        };
        Update {
            request_id: r.request_id.clone(),
            // needs_you is the agent's turn ending (a question or an
            // approval): the card stops working, like done (v0.10.5).
            working: matches!(
                r.status,
                daily_core::ResultStatus::Pending | daily_core::ResultStatus::Running
            ),
            failed,
            summary,
            actions,
            format: r.format,
        }
    }
}

/// Where an action card's action lives: action `ai` of fix card `fi`, or
/// action `ai` of matter `mi` (`Snapshot::matters`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Slot {
    Fix(usize, usize),
    Matter(u32, usize),
}

impl Slot {
    fn of_fix(self, fi: usize) -> bool {
        matches!(self, Slot::Fix(f, _) if f == fi)
    }
}

/// The one field being edited inline (v0.10.4: any text field; Esc or
/// "Done" leaves edit mode and keeps the text).
#[derive(Debug)]
pub struct Editing {
    pub slot: Slot,
    pub key: DraftKey,
    /// The agent's draft the edit starts from.
    pub base: String,
    /// A multi-line field (the editor's `content`); a single-line field
    /// edits [`Fixes::drafts`] directly.
    pub multiline: bool,
    pub content: text_editor::Content,
}

pub use super::draft_edit::Key as DraftKey;

/// The inline editor's widget id (focused when editing starts).
pub const DRAFT_INPUT_ID: &str = "draft-edit";

#[derive(Debug, Clone)]
pub enum Msg {
    /// The confirm button (a danger action arms on the first click).
    Approve(usize, usize),
    /// Edit a field in place (the field, the agent's draft, multi-line).
    Edit(Slot, DraftKey, String, bool),
    /// A single-line field's new value (the field, the agent's draft, value).
    Field(DraftKey, String, String),
    /// Back to the agent's draft for this field.
    Reset(DraftKey),
    /// Dismiss pressed: ask for an optional comment first.
    DismissAsk(Slot),
    /// "Ask for changes" pressed: open "What should change?" (v0.10.10).
    ReviseAsk(Slot),
    ReviseEdit(text_editor::Action),
    /// Send it (Enter / "Send"); nothing goes out while it is empty.
    /// Handled by the app for a matter action (it needs the matter).
    ReviseSend,
    /// Esc: close it, nothing sent.
    ReviseCancel,
    DismissComment(String),
    /// Send the dismiss with the comment typed so far (Enter / "Dismiss");
    /// `false` = without a comment (Esc). Handled by the app (a matter
    /// action needs the matter).
    DismissConfirm(bool),
    /// Approve action `ai` of matter `mi` (handled by the app: it needs the
    /// matter).
    ApproveMatter(u32, usize),
    EditAction(text_editor::Action),
    /// Leave edit mode keeping the text ("Done", Esc).
    EditDone,
    Dismiss(usize, Option<usize>),
    Retry(usize),
    /// A new Act instruction for card N's item (the card stays).
    NewAct(usize),
    Open(usize, usize),
    Close(usize),
    ComposeAction(text_editor::Action),
    ComposeSend,
    ComposeCancel,
}

/// All fixes, newest last, plus the open editor.
#[derive(Debug, Default)]
pub struct Fixes {
    pub list: Vec<Fix>,
    pub editing: Option<Editing>,
    /// The user's inline edits per (owner, action, field), sent as Approve
    /// `inputs` (fields not edited send the agent's value).
    pub drafts: super::draft_edit::Drafts,
    /// A danger action whose confirm button was pressed once: the next
    /// press approves.
    pub armed: Option<Slot>,
    /// Matter actions the user approved/dismissed here, until the matter's
    /// next push moves them on: (matter id, action id) -> status.
    pub matter_status: std::collections::HashMap<(String, String), ActionStatus>,
    seq: u64,
    /// The open Act prompt box.
    pub compose: Option<Compose>,
    /// Last status change per (request id, action id): the status it came
    /// from and when (status transition animation).
    pub status_since: std::collections::HashMap<(String, String), (ActionStatus, Instant)>,
    /// approve/dismiss request id -> (card request id, action id, dismiss).
    ops: std::collections::HashMap<String, (String, String, bool)>,
    /// Dismiss was pressed on this action: its optional comment ("why not").
    pub dismissing: Option<(Slot, String)>,
    /// "Ask for changes" is open on this action: what should change.
    pub revising: Option<(Slot, text_editor::Content)>,
    /// Matter actions superseded here: (matter id, action id) -> what the
    /// user asked to change and the action as it was then (a re-push with
    /// other content is a new proposal again).
    pub asked: std::collections::HashMap<(String, String), (String, Action)>,
    /// Cards waiting for a revision: card request id -> what it revises
    /// (so "Run again" re-sends the same full request).
    revisions: std::collections::HashMap<String, (crate::agent::ActionOwner, String)>,
    /// The format of each request's latest result text (absent: markdown).
    formats: std::collections::HashMap<String, MessageFormat>,
}

/// Longest dismiss comment.
pub const COMMENT_MAX: usize = 500;
pub const COMMENT_ID: &str = "dismiss-comment";
/// The "What should change?" field (focused when it opens).
pub const REVISE_ID: &str = "revise-instruction";

/// The agent no longer has the proposal an approve refers to (its runs are
/// isolated): `error_code` "proposal_expired", or the error text says so.
pub fn is_expired(error_code: Option<&str>, error: Option<&str>) -> bool {
    daily_core::is_expired_error(error_code, error)
}

/// The dismiss comment to send: trimmed, `None` when empty or skipped.
pub fn comment(with: bool, c: &str) -> Option<String> {
    let t = c.trim();
    (with && !t.is_empty()).then(|| t.to_owned())
}

impl Fix {
    /// Settled: dismissed, failed, or a proposal with nothing left to
    /// approve or running. Never reused when the same thing is asked again.
    pub fn resolved(&self) -> bool {
        match &self.state {
            State::Pending => false,
            State::Failed { .. } | State::Dismissed => true,
            State::Proposal { actions, .. } => actions.iter().all(|a| {
                matches!(
                    a.status,
                    ActionStatus::Dismissed
                        | ActionStatus::Superseded
                        | ActionStatus::Done
                        | ActionStatus::Sent
                        | ActionStatus::Failed
                )
            }),
        }
    }

    /// An approve failed because the proposal expired: only running the
    /// original request again helps.
    pub fn expired(&self) -> bool {
        match &self.state {
            State::Failed { error, .. } => is_expired(None, Some(error)),
            State::Proposal { actions, .. } => actions.iter().any(|a| {
                a.status == ActionStatus::Failed
                    && is_expired(a.error_code.as_deref(), a.error.as_deref())
            }),
            _ => false,
        }
    }

    /// "Run Fix again" / "Run Act again" / "Run it again".
    pub fn rerun_label(&self) -> &'static str {
        match self.label {
            "FIX" => "Run Fix again",
            "ACT" => "Run Act again",
            _ => "Run it again",
        }
    }
}

/// The label of a card for a proposal the agent made on its own (v0.10.8): a do_it the user
/// never asked for, so its chat turn has no user side.
pub const READY: &str = "READY";

/// A request for the same thing is shown again (not re-sent) for this long.
pub const REUSE: std::time::Duration = std::time::Duration::from_secs(24 * 3600);

impl Fixes {
    /// The card already asking for this (same kind, target and step), still
    /// open or settled within [`REUSE`]: reopening shows it instead of
    /// sending a new request ("Run again" on the card does that).
    pub fn existing(
        &self,
        target: &Target,
        label: &str,
        step: Option<&str>,
        now: Instant,
    ) -> Option<usize> {
        self.list.iter().rposition(|f| {
            &f.target == target
                && f.label == label
                && (label != "DO IT FOR ME" || f.prompt.as_deref() == step)
                && now.saturating_duration_since(f.since) < REUSE
                // A settled request (e.g. its proposal dismissed) is never
                // reused: asking again sends a new one.
                && !f.resolved()
        })
    }

    /// The open "Do it for me" card asking for exactly these steps (another
    /// selection is another request).
    pub fn existing_do_it(
        &self,
        target: &Target,
        step: Option<&str>,
        step_ids: &[String],
        now: Instant,
    ) -> Option<usize> {
        self.list.iter().rposition(|f| {
            &f.target == target
                && f.label == "DO IT FOR ME"
                && f.prompt.as_deref() == step
                && f.step_ids == step_ids
                && now.saturating_duration_since(f.since) < REUSE
                && !f.resolved()
        })
    }

    /// A card for a request made before this session (found by dd-link's
    /// `existing_request` after a restart): pending until its stored
    /// result is applied.
    pub fn adopt(
        &mut self,
        request_id: String,
        target: Target,
        title: String,
        label: &'static str,
        step: Option<(String, String)>,
        now: Instant,
    ) -> usize {
        if let Some(i) = self.list.iter().position(|f| f.request_id == request_id) {
            return i;
        }
        self.list.push(Fix {
            request_id,
            target,
            title,
            prompt: step.as_ref().map(|s| s.1.clone()),
            label,
            step_id: step.map(|s| s.0),
            step_ids: Vec::new(),
            since: now,
            state: State::Pending,
        });
        self.list.len() - 1
    }

    /// An approve/dismiss request was sent for action `action_id` of card
    /// `card`: its own result also updates that action.
    /// Card `fi` still has actions waiting for Approve / Dismiss.
    pub fn has_proposed(&self, fi: usize) -> bool {
        matches!(
            self.list.get(fi).map(|f| &f.state),
            Some(State::Proposal { actions, .. })
                if actions.iter().any(|a| a.status == ActionStatus::Proposed)
        )
    }

    /// The request an approve/dismiss request `op_id` answered (this session).
    pub fn origin_of(&self, op_id: &str) -> Option<&str> {
        self.ops.get(op_id).map(|o| o.0.as_str())
    }

    pub fn note_op(&mut self, op_id: &str, card: &str, action_id: &str, dismiss: bool) {
        self.ops.insert(
            op_id.to_owned(),
            (card.to_owned(), action_id.to_owned(), dismiss),
        );
    }

    /// The result of an approve/dismiss request (the second source of
    /// action status next to per-action upserts on the original request).
    /// It only moves an action forward: a terminal per-action state stays.
    pub fn op_result(&mut self, r: &daily_core::AgentResult) -> bool {
        let Some((card, action_id, dismiss)) = self.ops.get(&r.request_id).cloned() else {
            return false;
        };
        let Some(f) = self.list.iter_mut().find(|f| f.request_id == card) else {
            return false;
        };
        let State::Proposal { actions, .. } = &mut f.state else {
            return false;
        };
        let Some(a) = actions.iter_mut().find(|a| a.action_id == action_id) else {
            return false;
        };
        let prev = a.status;
        let terminal = matches!(
            prev,
            ActionStatus::Sent | ActionStatus::Done | ActionStatus::Dismissed
        );
        if r.status.is_failure() {
            if !terminal {
                a.status = ActionStatus::Failed;
                a.error = r.error.clone();
                a.error_code = r.error_code.clone();
            }
        } else if r.status.is_final() {
            if dismiss {
                a.status = ActionStatus::Dismissed;
            } else if !terminal {
                a.status = if a.legacy_sends_mail() {
                    ActionStatus::Sent
                } else {
                    ActionStatus::Done
                };
                if a.link.is_none() {
                    a.link = r.link.clone();
                }
            }
        } else if prev == ActionStatus::Approved {
            a.status = if a.legacy_sends_mail() {
                ActionStatus::Sending
            } else {
                ActionStatus::Running
            };
        }
        if a.status != prev {
            self.status_since
                .insert((card, action_id), (prev, Instant::now()));
        }
        true
    }

    /// Start a fix card for `target` (tests: the item Fix button is gone;
    /// cards come from Act and Do it).
    #[cfg(test)]
    pub fn start(&mut self, target: Target, title: String, now: Instant) -> Option<Outgoing> {
        if self.existing(&target, "FIX", None, now).is_some() {
            return None;
        }
        let request_id = self.next_id();
        self.list.push(Fix {
            request_id: request_id.clone(),
            target: target.clone(),
            title,
            prompt: None,
            label: "FIX",
            step_id: None,
            step_ids: Vec::new(),
            since: now,
            state: State::Pending,
        });
        Some(Outgoing::Fix {
            request_id,
            target,
            prompt: None,
        })
    }

    /// dd-link's dedupe guard blocks proposed action `ai` of card `fi`
    /// (you already replied, or the thread moved on): "Already replied".
    pub fn already_replied(&self, fi: usize, ai: usize) -> bool {
        self.guard(fi, ai).is_some()
    }

    fn guard(&self, fi: usize, ai: usize) -> Option<daily_core::ReplyGuard> {
        let State::Proposal { actions, .. } = &self.list.get(fi)?.state else {
            return None;
        };
        let a = actions.get(ai)?;
        a.reply_guard.filter(|_| a.status == ActionStatus::Proposed)
    }

    /// Re-send card `fi`'s ORIGINAL request (same item, matter, step or
    /// prompt) under a new id; the card waits for the new proposal.
    pub fn rerun(&mut self, fi: usize, now: Instant) -> Option<Outgoing> {
        let request_id = self.next_id();
        let f = self.list.get_mut(fi)?;
        self.drafts.forget(&f.request_id);
        let revision = self.revisions.remove(&f.request_id);
        f.request_id = request_id.clone();
        f.since = now;
        f.state = State::Pending;
        if self.editing.as_ref().is_some_and(|e| e.slot.of_fix(fi)) {
            self.editing = None;
        }
        // Ask for changes again: the same full request (proposal + instruction).
        if let (Some((owner, action_id)), Some(instruction)) = (revision, f.prompt.clone()) {
            self.revisions
                .insert(request_id.clone(), (owner.clone(), action_id.clone()));
            return Some(Outgoing::AskChanges {
                request_id,
                target: f.target.clone(),
                owner,
                action_id,
                instruction,
            });
        }
        Some(match (f.label, &f.prompt) {
            ("DO IT FOR ME" | READY, _) => Outgoing::DoIt {
                request_id,
                matter: daily_core::matters::MatterRef {
                    id: f.target.id.clone(),
                    step_id: f.step_id.clone(),
                },
                step_ids: f.step_ids.clone(),
            },
            ("ACT", Some(p)) => Outgoing::Act {
                request_id,
                target: f.target.clone(),
                prompt: p.clone(),
            },
            _ => Outgoing::Fix {
                request_id,
                target: f.target.clone(),
                prompt: None,
            },
        })
    }

    /// An approve for card `fi` failed with `error`: mark the card's
    /// approved actions failed so the card offers a retry.
    pub fn approve_failed(&mut self, fi: usize, error: &str, code: Option<&str>) {
        if let Some(Fix {
            state: State::Proposal { actions, .. },
            ..
        }) = self.list.get_mut(fi)
        {
            for a in actions.iter_mut().filter(|a| {
                matches!(
                    a.status,
                    ActionStatus::Approved | ActionStatus::Running | ActionStatus::Sending
                )
            }) {
                a.status = ActionStatus::Failed;
                a.error = Some(error.to_owned());
                a.error_code = code.map(str::to_owned);
            }
        }
    }

    /// "Do it for me" on a matter (or one step): a card, pending until the
    /// agent answers (with a proposal, or straight to done).
    pub fn do_it(
        &mut self,
        target: Target,
        title: String,
        step: Option<(String, String)>,
        step_ids: Vec<String>,
        now: Instant,
    ) -> Option<Outgoing> {
        let step_id = step.as_ref().map(|s| s.0.clone());
        let step_text = step.map(|s| s.1);
        if self
            .existing_do_it(&target, step_text.as_deref(), &step_ids, now)
            .is_some()
        {
            return None;
        }
        let request_id = self.next_id();
        self.list.push(Fix {
            request_id: request_id.clone(),
            target: target.clone(),
            title,
            prompt: step_text,
            label: "DO IT FOR ME",
            step_id: step_id.clone(),
            step_ids: step_ids.clone(),
            since: now,
            state: State::Pending,
        });
        Some(Outgoing::DoIt {
            request_id,
            matter: daily_core::matters::MatterRef {
                id: target.id,
                step_id,
            },
            step_ids,
        })
    }

    /// Open the Act prompt box for `target`.
    pub fn compose(&mut self, target: Target, title: String) {
        self.compose = Some(Compose {
            target,
            title,
            content: text_editor::Content::new(),
        });
    }

    /// Send the Act prompt: a new card (always new: each instruction is its
    /// own request), pending until the agent answers.
    fn act(&mut self, now: Instant) -> Option<Outgoing> {
        let c = self.compose.as_ref()?;
        let prompt = c.content.text().trim().to_owned();
        if prompt.is_empty() {
            return None;
        }
        let c = self.compose.take()?;
        Some(self.send_act(c.target, c.title, prompt, now))
    }

    /// One Act message (the matter chat sends each one this way): a new
    /// card, pending until the agent answers.
    pub fn send_act(
        &mut self,
        target: Target,
        title: String,
        prompt: String,
        now: Instant,
    ) -> Outgoing {
        let request_id = self.next_id();
        self.list.push(Fix {
            request_id: request_id.clone(),
            target: target.clone(),
            title,
            prompt: Some(prompt.clone()),
            label: "ACT",
            step_id: None,
            step_ids: Vec::new(),
            since: now,
            state: State::Pending,
        });
        Outgoing::Act {
            request_id,
            target,
            prompt,
        }
    }

    /// A local id until the outbox assigns the real one ([`Fixes::rekey`]).
    pub fn next_id(&mut self) -> String {
        self.seq += 1;
        format!("local-{}", self.seq)
    }

    /// The outbox accepted fix `old` as `new` (results come back as `new`).
    pub fn rekey(&mut self, old: &str, new: &str) {
        if let Some(f) = self.list.iter_mut().find(|f| f.request_id == old) {
            f.request_id = new.to_owned();
        }
        if let Some(r) = self.revisions.remove(old) {
            self.revisions.insert(new.to_owned(), r);
        }
    }

    /// Upsert an agent result (by request id, then action id).
    /// How request `rid`'s summary text reads.
    pub fn format_of(&self, rid: &str) -> MessageFormat {
        self.formats.get(rid).copied().unwrap_or_default()
    }

    pub fn apply(&mut self, mut u: Update) -> bool {
        self.formats.insert(u.request_id.clone(), u.format);
        for a in &mut u.actions {
            a.normalize();
        }
        let Some(f) = self.list.iter_mut().find(|f| f.request_id == u.request_id) else {
            return false;
        };
        if let Some(e) = u.failed {
            f.state = State::Failed {
                error: e,
                proposal: u.summary.filter(|s| !s.trim().is_empty()),
            };
            return true;
        }
        match &mut f.state {
            State::Proposal { summary, actions } => {
                if let Some(s) = u.summary {
                    *summary = s;
                }
                for a in u.actions {
                    match actions.iter_mut().find(|x| x.action_id == a.action_id) {
                        // A later agent status wins, but nothing goes back to
                        // "proposed" (a local Approve/Dismiss stands).
                        Some(x)
                            if x.status != ActionStatus::Proposed
                                && a.status == ActionStatus::Proposed => {}
                        Some(x) => {
                            if x.status != a.status {
                                self.status_since.insert(
                                    (u.request_id.clone(), a.action_id.clone()),
                                    (x.status, Instant::now()),
                                );
                            }
                            *x = a
                        }
                        None => actions.push(a),
                    }
                }
            }
            State::Dismissed => {}
            // Still working (pending/running without a proposal yet; a
            // progress line alone does not make a proposal). A terminal
            // result always ends the wait, even without a summary.
            _ if u.actions.is_empty() && u.working => {}
            _ => {
                f.state = State::Proposal {
                    summary: u.summary.unwrap_or_default(),
                    actions: u.actions,
                }
            }
        }
        true
    }

    fn action(&mut self, fi: usize, ai: usize) -> Option<(&str, &mut Action)> {
        let f = self.list.get_mut(fi)?;
        match &mut f.state {
            State::Proposal { actions, .. } => Some((&f.request_id, actions.get_mut(ai)?)),
            _ => None,
        }
    }

    /// Handle a card message; returns what to send to the agent.
    pub fn update(&mut self, m: Msg, now: Instant) -> Option<Outgoing> {
        match m {
            Msg::Approve(fi, ai) => {
                if self.already_replied(fi, ai) {
                    return None;
                }
                let (_, a) = self.action(fi, ai)?;
                if !matches!(a.status, ActionStatus::Proposed | ActionStatus::Failed) {
                    return None;
                }
                let view = super::action::view_of(a);
                let aid = a.action_id.clone();
                let owner = self.list[fi].request_id.clone();
                let inputs = self.confirm(Slot::Fix(fi, ai), &owner, &aid, &view, now)?;
                let (rid, a) = self.action(fi, ai)?;
                let key = (rid.to_owned(), a.action_id.clone());
                let prev = a.status;
                a.status = ActionStatus::Approved;
                a.error = None;
                let out = Outgoing::Approve {
                    request_id: key.0.clone(),
                    action_id: a.action_id.clone(),
                    inputs,
                };
                self.status_since.insert(key, (prev, now));
                Some(out)
            }
            Msg::Edit(slot, key, base, multiline) => {
                // Opening another field keeps what was typed in the last one.
                self.update(Msg::EditDone, now);
                let current = self.drafts.shown(&key, &base).to_owned();
                self.editing = Some(Editing {
                    slot,
                    key,
                    base,
                    multiline,
                    content: text_editor::Content::with_text(&current),
                });
                None
            }
            Msg::Field(key, base, value) => {
                self.drafts.set(key, &base, value);
                None
            }
            Msg::Reset(key) => {
                self.drafts.reset(&key);
                if self.editing.as_ref().is_some_and(|e| e.key == key) {
                    self.editing = None;
                }
                None
            }
            Msg::ApproveMatter(..) => None,
            Msg::EditAction(act) => {
                if let Some(e) = &mut self.editing {
                    e.content.perform(act);
                }
                None
            }
            Msg::EditDone => {
                if let Some(e) = self.editing.take()
                    && e.multiline
                {
                    let t = e.content.text().trim_end().to_owned();
                    self.drafts.set(e.key, &e.base, t);
                }
                None
            }
            Msg::Dismiss(fi, Some(ai)) => self.dismiss_action(fi, ai, None),
            Msg::DismissAsk(slot) => {
                self.armed = None;
                self.revising = None;
                self.dismissing = Some((slot, String::new()));
                None
            }
            Msg::ReviseAsk(slot) => {
                self.armed = None;
                self.dismissing = None;
                self.revising = Some((slot, text_editor::Content::new()));
                None
            }
            Msg::ReviseEdit(act) => {
                if let Some((_, c)) = &mut self.revising {
                    c.perform(act);
                }
                None
            }
            Msg::ReviseCancel => {
                self.revising = None;
                None
            }
            Msg::ReviseSend => {
                let (slot, c) = self.revising.as_ref()?;
                let Slot::Fix(fi, ai) = *slot else {
                    // The app routes matter actions (it has the matter).
                    return None;
                };
                let instruction = crate::revise::instruction(&c.text())?;
                self.revising = None;
                self.ask_changes(fi, ai, instruction, now)
            }
            Msg::DismissComment(t) => {
                if let Some((_, c)) = &mut self.dismissing {
                    *c = t.chars().take(COMMENT_MAX).collect();
                }
                None
            }
            Msg::DismissConfirm(with) => {
                let (slot, c) = self.dismissing.take()?;
                match slot {
                    Slot::Fix(fi, ai) => self.dismiss_action(fi, ai, comment(with, &c)),
                    // The app routes matter dismisses (it has the matter).
                    Slot::Matter(..) => None,
                }
            }
            Msg::Dismiss(fi, None) => {
                let f = self.list.get_mut(fi)?;
                f.state = State::Dismissed;
                self.editing = None;
                self.dismissing = None;
                Some(Outgoing::Dismiss {
                    request_id: f.request_id.clone(),
                    action_id: None,
                    comment: None,
                })
            }
            Msg::Retry(fi) => self.rerun(fi, now),
            Msg::NewAct(fi) => {
                let f = self.list.get(fi)?;
                let (t, title) = (f.target.clone(), f.title.clone());
                self.compose(t, title);
                None
            }
            Msg::ComposeAction(a) => {
                if let Some(c) = &mut self.compose {
                    c.content.perform(a);
                }
                None
            }
            Msg::ComposeSend => self.act(now),
            Msg::ComposeCancel => {
                self.compose = None;
                None
            }
            Msg::Open(fi, ai) => {
                let (_, a) = self.action(fi, ai)?;
                if let Some(l) = &a.link {
                    crate::jobs::open_url(l);
                }
                None
            }
            Msg::Close(fi) => {
                if fi < self.list.len() {
                    let f = self.list.remove(fi);
                    self.editing = None;
                    self.drafts.forget(&f.request_id);
                }
                None
            }
        }
    }

    /// Whether any card animates (pending sweep, running action, or a
    /// status change still settling).
    pub fn animating(&self) -> bool {
        let now = Instant::now();
        let settling = self.status_since.values().any(|(_, t)| {
            now.saturating_duration_since(*t) < motion::dur::STATUS + motion::dur::DONE_HOLD
        });
        settling
            || self.list.iter().any(|f| match &f.state {
                // Waiting; after an hour with no answer the card goes still.
                State::Pending => !unanswered(f.since, now),
                State::Proposal { actions, .. } => actions.iter().any(|a| {
                    matches!(
                        a.status,
                        ActionStatus::Approved | ActionStatus::Running | ActionStatus::Sending
                    )
                }),
                _ => false,
            })
    }

    /// Final field values by name: the user's edit, else the agent's value.
    pub fn inputs(
        &self,
        owner: &str,
        action: &str,
        view: &super::action::View,
    ) -> std::collections::BTreeMap<String, String> {
        self.drafts.inputs(owner, action, view)
    }

    /// Every required field has a value.
    pub fn ready(&self, slot: Slot, owner: &str, action: &str, view: &super::action::View) -> bool {
        let open = self
            .editing
            .as_ref()
            .filter(|e| e.slot == slot && e.multiline);
        view.fields.iter().filter(|f| f.required).all(|f| {
            let v = match open.filter(|e| e.key.field == f.name) {
                Some(e) => e.content.text(),
                None => self
                    .drafts
                    .shown(&DraftKey::new(owner, action, &f.name), &f.value)
                    .to_owned(),
            };
            !v.trim().is_empty()
        })
    }

    /// The confirm button was pressed: `None` while a required field is
    /// empty, or when a danger action only got armed (the next press
    /// confirms); else the final inputs.
    fn confirm(
        &mut self,
        slot: Slot,
        owner: &str,
        action: &str,
        view: &super::action::View,
        now: Instant,
    ) -> Option<std::collections::BTreeMap<String, String>> {
        if !self.ready(slot, owner, action, view) {
            return None;
        }
        if view.danger && self.armed != Some(slot) {
            self.armed = Some(slot);
            return None;
        }
        self.armed = None;
        // An open editor's text counts as typed.
        if self.editing.as_ref().is_some_and(|e| e.slot == slot) {
            self.update(Msg::EditDone, now);
        }
        Some(self.inputs(owner, action, view))
    }

    /// A matter action's status: a local approve/dismiss shows until the
    /// matter's next push moves it on.
    pub fn matter_status_of(&self, matter_id: &str, a: &Action) -> ActionStatus {
        match self
            .matter_status
            .get(&(matter_id.to_owned(), a.action_id.clone()))
        {
            // Superseded here, then re-pushed with other content: a new
            // proposal (v0.10.10).
            Some(ActionStatus::Superseded)
                if self
                    .asked
                    .get(&(matter_id.to_owned(), a.action_id.clone()))
                    .is_some_and(|(_, was)| !crate::revise::same_content(was, a)) =>
            {
                a.status
            }
            Some(&s) if matches!(a.status, ActionStatus::Proposed | ActionStatus::Failed) => s,
            _ => a.status,
        }
    }

    /// Approve action `ai` (`a`) of matter `mi` (`matter_id`).
    pub fn approve_matter(
        &mut self,
        mi: u32,
        ai: usize,
        matter_id: &str,
        a: &Action,
        now: Instant,
    ) -> Option<Outgoing> {
        let st = self.matter_status_of(matter_id, a);
        if !matches!(st, ActionStatus::Proposed | ActionStatus::Failed) {
            return None;
        }
        let view = super::action::view_of(a);
        let inputs = self.confirm(Slot::Matter(mi, ai), matter_id, &a.action_id, &view, now)?;
        let key = (matter_id.to_owned(), a.action_id.clone());
        self.status_since.insert(key.clone(), (st, now));
        self.matter_status.insert(key, ActionStatus::Approved);
        Some(Outgoing::ApproveMatter {
            request_id: self.next_id(),
            matter_id: matter_id.to_owned(),
            action_id: a.action_id.clone(),
            inputs,
        })
    }

    /// Dismiss action `ai` of fix card `fi`, with the user's comment.
    pub fn dismiss_action(
        &mut self,
        fi: usize,
        ai: usize,
        comment: Option<String>,
    ) -> Option<Outgoing> {
        self.dismissing = None;
        if self.armed == Some(Slot::Fix(fi, ai)) {
            self.armed = None;
        }
        let (rid, a) = self.action(fi, ai)?;
        if a.status != ActionStatus::Proposed {
            return None;
        }
        a.status = ActionStatus::Dismissed;
        Some(Outgoing::Dismiss {
            request_id: rid.to_owned(),
            action_id: Some(a.action_id.clone()),
            comment,
        })
    }

    /// "Ask for changes" on action `ai` of fix card `fi`: the proposal's
    /// waiting actions are superseded (not dismissed) and a new card waits
    /// for the revised proposal. One request per send.
    pub fn ask_changes(
        &mut self,
        fi: usize,
        ai: usize,
        instruction: String,
        now: Instant,
    ) -> Option<Outgoing> {
        if self.already_replied(fi, ai) {
            return None;
        }
        let f = self.list.get_mut(fi)?;
        let State::Proposal { actions, .. } = &mut f.state else {
            return None;
        };
        let action_id = actions
            .get(ai)
            .filter(|a| a.status == ActionStatus::Proposed)?
            .action_id
            .clone();
        for a in actions
            .iter_mut()
            .filter(|a| a.status == ActionStatus::Proposed)
        {
            a.status = ActionStatus::Superseded;
            a.changes_asked = Some(instruction.clone());
            self.status_since.insert(
                (f.request_id.clone(), a.action_id.clone()),
                (ActionStatus::Proposed, now),
            );
        }
        let owner = crate::agent::ActionOwner::Request(f.request_id.clone());
        let (target, title) = (f.target.clone(), f.title.clone());
        if self.editing.as_ref().is_some_and(|e| e.slot.of_fix(fi)) {
            self.editing = None;
        }
        if self.armed.is_some_and(|s| s.of_fix(fi)) {
            self.armed = None;
        }
        Some(self.revise_card(target, title, owner, action_id, instruction, now))
    }

    /// "Ask for changes" on matter action `a` (of `target`, the matter).
    pub fn ask_changes_matter(
        &mut self,
        target: Target,
        title: String,
        a: &Action,
        instruction: String,
        now: Instant,
    ) -> Option<Outgoing> {
        self.revising = None;
        if self.matter_status_of(&target.id, a) != ActionStatus::Proposed {
            return None;
        }
        let key = (target.id.clone(), a.action_id.clone());
        self.status_since
            .insert(key.clone(), (ActionStatus::Proposed, now));
        self.matter_status
            .insert(key.clone(), ActionStatus::Superseded);
        self.asked.insert(key, (instruction.clone(), a.clone()));
        if self.armed.is_some_and(|s| matches!(s, Slot::Matter(..))) {
            self.armed = None;
        }
        let owner = crate::agent::ActionOwner::Matter(target.id.clone());
        Some(self.revise_card(target, title, owner, a.action_id.clone(), instruction, now))
    }

    /// The card that waits for the revised proposal (an Act card: the
    /// instruction shows as its prompt).
    fn revise_card(
        &mut self,
        target: Target,
        title: String,
        owner: crate::agent::ActionOwner,
        action_id: String,
        instruction: String,
        now: Instant,
    ) -> Outgoing {
        let request_id = self.next_id();
        self.revisions
            .insert(request_id.clone(), (owner.clone(), action_id.clone()));
        self.list.push(Fix {
            request_id: request_id.clone(),
            target: target.clone(),
            title,
            prompt: Some(instruction.clone()),
            label: "ACT",
            step_id: None,
            step_ids: Vec::new(),
            since: now,
            state: State::Pending,
        });
        Outgoing::AskChanges {
            request_id,
            target,
            owner,
            action_id,
            instruction,
        }
    }

    /// Dismiss action `a` of matter `matter_id`.
    pub fn dismiss_matter(
        &mut self,
        matter_id: &str,
        a: &Action,
        comment: Option<String>,
    ) -> Option<Outgoing> {
        self.dismissing = None;
        if self.matter_status_of(matter_id, a) != ActionStatus::Proposed {
            return None;
        }
        self.matter_status.insert(
            (matter_id.to_owned(), a.action_id.clone()),
            ActionStatus::Dismissed,
        );
        Some(Outgoing::DismissMatter {
            request_id: self.next_id(),
            matter_id: matter_id.to_owned(),
            action_id: a.action_id.clone(),
            comment,
        })
    }
}

// --- View -------------------------------------------------------------------------------

/// Sent at `since` and still no answer after [`super::tray::NO_ANSWER`].
pub fn unanswered(since: Instant, now: Instant) -> bool {
    now.saturating_duration_since(since) >= super::tray::NO_ANSWER
}

/// The "working" sweep: a bright, rounded segment travelling calmly along a
/// visible track, [`theme::stroke::WORK_LINE`] tall (v0.10.3: chunkier).
/// Static (centered) when motion is reduced. Always exactly one segment
/// (v0.10.4): never stacked on another fill, clipped to the track as it
/// enters and leaves ([`sweep_segment`]).
/// A failed run's proposal, under its error: labelled, read-only, whole
/// (nothing to accept on a failed run; empty when there is none).
pub fn failed_proposal<'a>(proposal: Option<&str>, format: MessageFormat) -> Element<'a, Message> {
    let Some(p) = proposal else {
        return column![].into();
    };
    column![
        text(super::ongoing::PROPOSAL_LABEL)
            .size(size::SMALL)
            .font(theme::SANS_SEMIBOLD)
            .color(color::TEXT_MUTED)
            .wrapping(text::Wrapping::None),
        super::rich::render(p, format, size::BODY.get(), color::TEXT.get()),
    ]
    .spacing(space::SM)
    .into()
}

pub fn sweep<'a>(since: Instant, now: Instant) -> Element<'a, Message> {
    let p = if motion::reduced() {
        0.5
    } else {
        motion::cycle(since, motion::dur::BREATHE, now)
    };
    let (left, width) = sweep_segment(p);
    let mut r = iced::widget::Row::new();
    if left > 0 {
        r = r.push(Space::new().width(Length::FillPortion(left)));
    }
    r = r.push(
        container(Space::new())
            .width(Length::FillPortion(width))
            .height(Length::Fill)
            .style(theme::agent_segment),
    );
    let right = SWEEP_SCALE - left - width;
    if right > 0 {
        r = r.push(Space::new().width(Length::FillPortion(right)));
    }
    container(r.height(Length::Fill))
        .width(Length::Fill)
        .height(Length::Fixed(theme::stroke::WORK_LINE))
        .clip(true)
        .style(theme::agent_track)
        .into()
}

/// The track's length in [`sweep_segment`] units.
pub const SWEEP_SCALE: u16 = 1000;
/// The segment's length, a share of the track.
const SWEEP_SEG: f32 = 0.28;
/// The least visible length while it enters / leaves (a share of the track).
const SWEEP_MIN: f32 = 0.02;

/// The working segment at phase `p` (0..1, wraps): `(left, width)` in
/// [`SWEEP_SCALE`] units. The segment slides in from the left edge and out at
/// the right, the part outside the track cut off; `left + width` never passes
/// the track's end and `width` is never 0, so exactly one segment shows.
pub fn sweep_segment(p: f32) -> (u16, u16) {
    let p = if p.is_finite() {
        p.rem_euclid(1.0)
    } else {
        0.0
    };
    // The segment's head travels from 0 to 1 + SEG, so it enters and leaves
    // fully; its tail is the head less SEG. Visible part: clamped to [0, 1].
    let head = p * (1.0 + SWEEP_SEG);
    let a = (head - SWEEP_SEG).clamp(0.0, 1.0);
    let b = head.clamp(0.0, 1.0);
    let scale = f32::from(SWEEP_SCALE);
    let min = (SWEEP_MIN * scale) as u16;
    let mut left = (a * scale).round() as u16;
    let mut width = ((b - a) * scale).round() as u16;
    if width < min {
        width = min;
        left = left.min(SWEEP_SCALE - min);
    }
    (left, width.min(SWEEP_SCALE - left))
}

/// How far an action is along proposed -> approved -> sending -> sent.
fn stage(s: ActionStatus) -> f32 {
    match s {
        ActionStatus::Proposed
        | ActionStatus::Dismissed
        | ActionStatus::Superseded
        | ActionStatus::Failed => 0.0,
        ActionStatus::Approved => 0.34,
        ActionStatus::Running | ActionStatus::Sending => 0.68,
        ActionStatus::Sent | ActionStatus::Done => 1.0,
    }
}

/// A determinate track (as tall as the working line, so the two stack): filled to `frac` in `c`, the whole thing at
/// opacity `a`.
fn progress<'a>(frac: f32, c: Color, a: f32) -> Element<'a, Message> {
    let on = ((frac.clamp(0.0, 1.0) * 1000.0) as u16).max(1);
    let off = 1000u16.saturating_sub(on).max(1);
    let mut r = iced::widget::Row::new().push(
        container(Space::new())
            .width(Length::FillPortion(on))
            .height(Length::Fill)
            .style(theme::progress_fill(c, a)),
    );
    if frac < 0.999 {
        r = r.push(Space::new().width(Length::FillPortion(off)));
    }
    container(r.height(Length::Fill))
        .width(Length::Fill)
        .height(Length::Fixed(theme::stroke::WORK_LINE))
        .style(theme::progress_track(a))
        .into()
}

pub(super) fn elapsed(since: Instant, now: Instant) -> String {
    let s = now.saturating_duration_since(since).as_secs();
    if s < 60 {
        format!("{s}s")
    } else {
        format!("{}m {:02}s", s / 60, s % 60)
    }
}

fn chip<'a>(s: &'a str, c: Color) -> Element<'a, Message> {
    container(
        text(s)
            .size(size::SMALL)
            .font(theme::SANS_SEMIBOLD)
            .wrapping(text::Wrapping::None),
    )
    .padding([space::XXS, space::SM])
    .style(theme::pill(c))
    .into()
}

fn head<'a>(f: &'a Fix, right: Element<'a, Message>) -> Element<'a, Message> {
    row![
        text(kind_label(f.target.kind))
            .size(size::SMALL)
            .font(theme::SANS_SEMIBOLD)
            .color(color::TEXT_MUTED),
        {
            let mut c = column![
                text(f.label)
                    .size(size::SMALL)
                    .font(theme::SANS_SEMIBOLD)
                    .color(color::TEXT_MUTED),
                text(f.title.as_str())
                    .size(size::BODY)
                    .font(theme::SANS_SEMIBOLD)
                    .wrapping(text::Wrapping::WordOrGlyph),
            ]
            .spacing(space::XXS)
            .width(Length::Fill);
            if let Some(p) = &f.prompt {
                c = c.push(
                    text(format!("“{p}”"))
                        .size(size::SMALL)
                        .color(color::ACCENT)
                        .wrapping(text::Wrapping::WordOrGlyph),
                );
            }
            c
        },
        right,
    ]
    .spacing(space::MD)
    .align_y(Alignment::Center)
    .into()
}

fn close<'a>(fi: usize) -> Element<'a, Message> {
    iced::widget::button(mono("×").size(size::BODY).color(color::TEXT_MUTED))
        .padding([0.0, space::SM])
        .style(theme::button_ghost)
        .on_press(Message::Fix(Msg::Close(fi)))
        .into()
}

/// The generic card for one action. `owner` is the proposal's request id
/// (`Slot::Fix`) or the matter id (`Slot::Matter`).
pub(super) fn action_card<'a>(
    fixes: &'a Fixes,
    slot: Slot,
    owner: &str,
    a: &'a Action,
    since: Instant,
    now: Instant,
) -> Element<'a, Message> {
    let view = super::action::view_of(a);
    let st = match slot {
        Slot::Fix(..) => a.status,
        Slot::Matter(..) => fixes.matter_status_of(owner, a),
    };
    // What the buttons send for this slot.
    let approve = match slot {
        Slot::Fix(fi, ai) => Msg::Approve(fi, ai),
        Slot::Matter(mi, ai) => Msg::ApproveMatter(mi, ai),
    };
    // Dismiss first asks "why not?" (optional).
    let dismiss = Msg::DismissAsk(slot);
    let asking = fixes
        .dismissing
        .as_ref()
        .filter(|(s, _)| *s == slot)
        .map(|(_, c)| c.as_str());
    let open_link = match slot {
        Slot::Fix(fi, ai) => Message::Fix(Msg::Open(fi, ai)),
        Slot::Matter(..) => Message::OpenLink(a.link.clone().unwrap_or_default()),
    };
    // Status transition: where it came from and how far the change is.
    let (prev, p, done_q) = match fixes
        .status_since
        .get(&(owner.to_owned(), a.action_id.clone()))
    {
        Some(&(prev, t)) => (
            prev,
            motion::Tween::new(t, motion::dur::STATUS, motion::ease::out_cubic).at(now),
            motion::Tween::new(t, motion::dur::DONE_HOLD, motion::ease::in_out_cubic)
                .delay(motion::dur::STATUS)
                .fade()
                .at(now),
        ),
        None => (st, 1.0, 1.0),
    };
    let tone = motion::Lerp::lerp(status_color(prev), status_color(st), p.clamp(0.0, 1.0));
    let frac = stage(prev) + (stage(st) - stage(prev)) * p.clamp(0.0, 1.0);
    let guard = match slot {
        Slot::Fix(fi, ai) => fixes.guard(fi, ai),
        Slot::Matter(..) => None,
    };
    let replied = guard.is_some();
    let dim = replied || matches!(st, ActionStatus::Dismissed | ActionStatus::Superseded);
    let revising = fixes
        .revising
        .as_ref()
        .filter(|(s, _)| *s == slot)
        .map(|(_, c)| c);

    // Label, the agent's kind as a muted tag, the status.
    let mut top = row![
        text(view.label.clone())
            .size(size::BODY)
            .font(theme::SANS_SEMIBOLD)
            .width(Length::Fill)
            .wrapping(text::Wrapping::WordOrGlyph),
        mono(view.kind.clone())
            .size(size::SMALL)
            .color(color::TEXT_FAINT)
            .wrapping(text::Wrapping::None),
    ]
    .spacing(space::SM)
    .align_y(Alignment::Center);
    if replied {
        top = top.push(chip(
            guard.map_or("Already replied", |g| g.label()),
            color::TEXT_MUTED.get(),
        ));
    } else if st != ActionStatus::Proposed {
        top = top.push(chip(status_label(st), tone));
    }
    let mut col = Column::new().spacing(space::SM).push(top);

    // Exactly what will happen, in full, before Approve.
    if !dim && !view.description.is_empty() {
        col = col.push(
            container(
                text(view.description.clone())
                    .size(size::SMALL)
                    .color(color::TEXT_MUTED)
                    .wrapping(text::Wrapping::WordOrGlyph),
            )
            .padding([space::SM, space::MD])
            .width(Length::Fill)
            .style(theme::preview),
        );
    }

    // Editable fields while it is still a proposal: a quiet preview with
    // "Edit" (v0.10.4), the field itself only while editing.
    let open = st == ActionStatus::Proposed && !replied;
    if open {
        for f in super::draft_edit::editable(&view) {
            col = col.push(draft_field(fixes, slot, owner, &a.action_id, f));
        }
    }

    // Status line / buttons.
    let foot: Element<'a, Message> = match st {
        // Ask for changes pressed: what should change, then send.
        ActionStatus::Proposed if revising.is_some() => revise_field(revising.expect("checked")),
        // Dismiss pressed: an optional comment, then confirm.
        ActionStatus::Proposed if asking.is_some() => column![
            row![
                iced::widget::text_input("Why not? (optional)", asking.unwrap_or_default())
                    .font(crate::theme::SANS.get())
                    .id(COMMENT_ID)
                    .on_input(|t| Message::Fix(Msg::DismissComment(t)))
                    .on_submit(Message::Fix(Msg::DismissConfirm(true)))
                    .size(size::SMALL)
                    .padding([space::XS, space::SM])
                    .style(super::memory::field),
                super::widgets::ghost("Dismiss", Some(Message::Fix(Msg::DismissConfirm(true)))),
            ]
            .spacing(space::SM)
            .align_y(Alignment::Center),
            muted("Enter dismisses · Esc dismisses without a comment").size(size::SMALL),
        ]
        .spacing(space::XS)
        .into(),
        ActionStatus::Proposed if replied => row![
            muted(guard.map_or("", |g| g.reason()))
                .size(size::SMALL)
                .width(Length::Fill)
                .wrapping(text::Wrapping::WordOrGlyph),
            super::widgets::ghost("Dismiss", Some(Message::Fix(dismiss.clone()))),
        ]
        .spacing(space::MD)
        .align_y(Alignment::Center)
        .into(),
        ActionStatus::Proposed => {
            let armed = fixes.armed == Some(slot);
            let ready = fixes.ready(slot, owner, &a.action_id, &view);
            let confirm = iced::widget::button(
                text(if armed {
                    "Confirm".to_owned()
                } else {
                    view.confirm_text.clone()
                })
                .size(size::SMALL)
                .font(theme::SANS_SEMIBOLD),
            )
            .padding([space::XS + space::XXS, space::LG])
            .style(if view.danger {
                danger_button
            } else {
                theme::button_primary
            })
            .on_press_maybe(ready.then_some(Message::Fix(approve.clone())));
            // Quest: the window's red buttons (a dangerous action keeps
            // its own warning plate).
            let quest = theme::quest();
            let confirm: Element<'a, Message> = if quest && !view.danger {
                super::quest_window::action(
                    if armed {
                        "Confirm".to_owned()
                    } else {
                        view.confirm_text.clone()
                    },
                    ready.then_some(Message::Fix(approve.clone())),
                )
            } else {
                confirm.into()
            };
            let mut r = row![confirm].spacing(space::SM).align_y(Alignment::Center);
            r = r.push(if quest {
                super::quest_window::action("Dismiss", Some(Message::Fix(dismiss.clone())))
            } else {
                super::widgets::ghost("Dismiss", Some(Message::Fix(dismiss.clone())))
            });
            // Ask for changes (v0.10.10): the Quest look only, so Classic
            // stays pixel-identical.
            if quest {
                r = r.push(super::quest_window::action(
                    ASK_CHANGES,
                    Some(Message::Fix(Msg::ReviseAsk(slot))),
                ));
            }
            if armed {
                r = r.push(
                    text("Press Confirm to go ahead.")
                        .size(size::SMALL)
                        .color(color::URGENT),
                );
            } else if !ready {
                r = r.push(muted("Fill in the required fields.").size(size::SMALL));
            }
            r.into()
        }
        ActionStatus::Approved | ActionStatus::Running | ActionStatus::Sending => column![
            // One working line (v0.10.4): the sweep alone, never stacked on
            // the stage fill (that drew a second segment in the track).
            sweep(since, now),
            muted(match st {
                ActionStatus::Approved => "Approved. Waiting for your agent to start…",
                ActionStatus::Sending => "Sending…",
                _ => "Your agent is doing this now…",
            })
            .size(size::SMALL),
        ]
        .spacing(space::SM)
        .into(),
        ActionStatus::Done | ActionStatus::Sent => {
            let sent = st == ActionStatus::Sent;
            let mark = row![
                text("✓").size(size::SMALL).color(color::OK),
                text(if sent { "Sent." } else { "Done." })
                    .size(size::SMALL)
                    .color(color::OK)
            ]
            .spacing(space::SM)
            .align_y(Alignment::Center);
            let mut r = row![mark].spacing(space::MD).align_y(Alignment::Center);
            if a.link.is_some() {
                r = r.push(super::widgets::link("Open result ↗", open_link));
            }
            // Just finished here: the track completes, then fades away.
            if prev != st && done_q < 0.999 {
                column![progress(frac, color::OK.get(), 1.0 - done_q), r]
                    .spacing(space::SM)
                    .into()
            } else {
                r.into()
            }
        }
        ActionStatus::Failed => row![
            text(a.error.as_deref().unwrap_or("The agent could not do this."))
                .size(size::SMALL)
                .color(color::URGENT)
                .width(Length::Fill)
                .wrapping(text::Wrapping::WordOrGlyph),
            if is_expired(a.error_code.as_deref(), a.error.as_deref()) {
                Space::new().into()
            } else {
                super::widgets::ghost("Retry", Some(Message::Fix(approve.clone())))
            },
        ]
        .spacing(space::MD)
        .align_y(Alignment::Center)
        .into(),
        ActionStatus::Dismissed => muted("Dismissed. Nothing was done.")
            .size(size::SMALL)
            .into(),
        ActionStatus::Superseded => {
            let asked = a.changes_asked.as_deref().or_else(|| match slot {
                Slot::Matter(..) => fixes
                    .asked
                    .get(&(owner.to_owned(), a.action_id.clone()))
                    .map(|x| x.0.as_str()),
                Slot::Fix(..) => None,
            });
            muted(match asked {
                Some(i) => format!("{}: {i}", crate::revise::ASKED),
                None => format!(
                    "{}. A revised proposal replaces this one.",
                    crate::revise::ASKED
                ),
            })
            .size(size::SMALL)
            .wrapping(text::Wrapping::WordOrGlyph)
            .into()
        }
    };
    col = col.push(foot);
    container(col)
        .padding(space::MD)
        .width(Length::Fill)
        .style(if dim {
            theme::action_card_dim
        } else {
            theme::action_card
        })
        .into()
}

/// The proposal review's third button (v0.10.10; never on a Quest Log card).
pub const ASK_CHANGES: &str = "Ask for changes";

/// "What should change?": a multi-line field like the dismiss comment's.
/// Enter (or "Send") sends, Shift+Enter is a new line, Esc cancels.
fn revise_field<'a>(c: &'a text_editor::Content) -> Element<'a, Message> {
    use iced::keyboard;
    let ready = crate::revise::instruction(&c.text()).is_some();
    let editor = text_editor(c)
        .id(REVISE_ID)
        .placeholder("What should change?")
        .font(crate::theme::SANS.get())
        .wrapping(text::Wrapping::WordOrGlyph)
        .on_action(|a| Message::Fix(Msg::ReviseEdit(a)))
        .key_binding(|kp| {
            let enter = matches!(kp.key, keyboard::Key::Named(keyboard::key::Named::Enter));
            if enter && !kp.modifiers.shift() {
                Some(text_editor::Binding::Custom(Message::Fix(Msg::ReviseSend)))
            } else {
                text_editor::Binding::from_key_press(kp)
            }
        })
        .size(size::SMALL)
        .padding([space::XS, space::SM])
        .min_height(REVISE_MIN_H)
        .max_height(REVISE_MAX_H)
        .style(revise_style);
    let send = ready.then_some(Message::Fix(Msg::ReviseSend));
    let send: Element<'a, Message> = if theme::quest() {
        super::quest_window::action("Send", send)
    } else {
        super::widgets::ghost("Send", send)
    };
    column![
        row![editor, send]
            .spacing(space::SM)
            .align_y(Alignment::End),
        muted("Enter sends · Shift+Enter new line · Esc cancels").size(size::SMALL),
    ]
    .spacing(space::XS)
    .into()
}

/// Two lines at least, then it grows up to six and scrolls.
const REVISE_MIN_H: f32 = 52.0;
const REVISE_MAX_H: f32 = 132.0;

/// The dismiss comment's field look, for the multi-line editor.
fn revise_style(t: &iced::Theme, _: text_editor::Status) -> text_editor::Style {
    let f = super::memory::field(t, iced::widget::text_input::Status::Active);
    text_editor::Style {
        background: f.background,
        border: f.border,
        placeholder: f.placeholder,
        value: f.value,
        selection: f.selection,
    }
}

/// One editable field of a proposed action (v0.10.4): the draft as a quiet
/// preview with "Edit" (or a click on the text); while editing, the field in
/// place with "Done"; "Reset" and a small "edited" hint only once changed.
fn draft_field<'a>(
    fixes: &'a Fixes,
    slot: Slot,
    owner: &str,
    action: &str,
    f: &super::action::Field,
) -> Element<'a, Message> {
    let key = DraftKey::new(owner, action, &f.name);
    let value = fixes.drafts.shown(&key, &f.value).to_owned();
    let modified = fixes.drafts.modified(&key, &f.value);
    let editing = fixes
        .editing
        .as_ref()
        .filter(|e| e.slot == slot && e.key == key);
    let edit = Message::Fix(Msg::Edit(slot, key.clone(), f.value.clone(), f.multiline));
    let mut head = row![
        text(if f.required {
            format!("{} *", f.label)
        } else {
            f.label.clone()
        })
        .size(size::SMALL)
        .font(theme::SANS_SEMIBOLD)
        .color(color::TEXT_FAINT),
    ]
    .spacing(space::SM)
    .align_y(Alignment::Center);
    if modified {
        head = head.push(text("edited").size(size::SMALL).color(color::TEXT_FAINT));
    }
    head = head.push(Space::new().width(Length::Fill));
    if modified {
        head = head.push(super::widgets::link(
            "Reset",
            Message::Fix(Msg::Reset(key.clone())),
        ));
    }
    // An empty field has no preview: it is the input straight away.
    let inline = !f.multiline && value.is_empty();
    let body: Element<'a, Message> = if let Some(e) = editing.filter(|e| e.multiline) {
        head = head.push(super::widgets::link("Done", Message::Fix(Msg::EditDone)));
        text_editor(&e.content)
            .id(DRAFT_INPUT_ID)
            .font(crate::theme::SANS.get())
            .on_action(|x| Message::Fix(Msg::EditAction(x)))
            .size(size::SMALL)
            .height(Length::Fixed(140.0))
            .padding(space::MD)
            .style(theme::editor)
            .into()
    } else if editing.is_some() || inline {
        if editing.is_some() {
            head = head.push(super::widgets::link("Done", Message::Fix(Msg::EditDone)));
        }
        let base = f.value.clone();
        iced::widget::text_input("", &value)
            .id(DRAFT_INPUT_ID)
            .font(crate::theme::SANS.get())
            .on_input(move |v| Message::Fix(Msg::Field(key.clone(), base.clone(), v)))
            .on_submit(Message::Fix(Msg::EditDone))
            .size(size::SMALL)
            .padding([space::XS, space::SM])
            .style(super::memory::field)
            .into()
    } else {
        head = head.push(super::widgets::link("Edit", edit.clone()));
        iced::widget::mouse_area(
            text(value)
                .size(size::SMALL)
                .width(Length::Fill)
                .wrapping(text::Wrapping::WordOrGlyph),
        )
        .on_press(edit)
        .interaction(iced::mouse::Interaction::Text)
        .into()
    };
    column![head, body].spacing(space::XS).into()
}

/// The confirm button of a `danger` action: solid warning tone, no glow;
/// hover only lightens the fill a touch.
fn danger_button(
    _: &iced::Theme,
    status: iced::widget::button::Status,
) -> iced::widget::button::Style {
    use iced::widget::button::Status as S;
    let bg = match status {
        S::Hovered => Color {
            a: 0.9,
            ..color::URGENT.get()
        },
        S::Disabled => Color {
            a: 0.4,
            ..color::URGENT.get()
        },
        _ => color::URGENT.get(),
    };
    iced::widget::button::Style {
        background: Some(iced::Background::Color(bg)),
        text_color: color::TEXT_ON_ACCENT.get(),
        border: iced::Border {
            radius: theme::radius::SM.into(),
            ..Default::default()
        },
        ..Default::default()
    }
}

/// Whether approving this action sends mail (reply, forward, new mail).
pub fn sends_mail(a: &Action) -> bool {
    a.legacy_sends_mail()
}

/// The "Act" prompt box: tell the agent what to do with an item (the open
/// panel's `Fixes::compose`, or a closing panel's snapshot of it).
pub fn compose_box(c: &Compose) -> Element<'_, Message> {
    let ready = !c.content.text().trim().is_empty();
    let send = iced::widget::button(
        row![
            text("Send to agent")
                .size(size::SMALL)
                .font(theme::SANS_SEMIBOLD)
        ]
        .spacing(space::XS)
        .align_y(Alignment::Center),
    )
    .padding([space::XS + space::XXS, space::LG])
    .style(theme::button_primary)
    .on_press_maybe(ready.then_some(Message::Fix(Msg::ComposeSend)));
    container(
        column![
            row![
                text(kind_label(c.target.kind))
                    .size(size::SMALL)
                    .font(theme::SANS_SEMIBOLD)
                    .color(color::TEXT_MUTED),
                column![
                    text("ACT")
                        .size(size::SMALL)
                        .font(theme::SANS_SEMIBOLD)
                        .color(color::TEXT_MUTED),
                    text(c.title.as_str())
                        .size(size::BODY)
                        .font(theme::SANS_SEMIBOLD)
                        .wrapping(text::Wrapping::WordOrGlyph),
                ]
                .spacing(space::XXS)
                .width(Length::Fill),
            ]
            .spacing(space::MD)
            .align_y(Alignment::Center),
            text_editor(&c.content)
                .font(crate::theme::SANS.get())
                .id(ACT_INPUT_ID)
                .placeholder(super::summary::placeholder(&c.title))
                .on_action(|a| Message::Fix(Msg::ComposeAction(a)))
                .size(size::BODY)
                .height(Length::Fixed(theme::overlay::PROMPT_H))
                .padding(space::MD)
                .style(theme::editor),
            row![
                muted("The item is attached. You approve every action.")
                    .size(size::SMALL)
                    .width(Length::Fill),
                super::widgets::ghost("Cancel", Some(Message::Fix(Msg::ComposeCancel))),
                send,
            ]
            .spacing(space::SM)
            .align_y(Alignment::Center),
        ]
        .spacing(space::MD),
    )
    .padding(space::LG)
    .width(Length::Fill)
    .style(theme::fix_card(color::ACCENT.get(), true))
    .into()
}

/// "Run again" (a new request for the same thing; reopening never sends
/// one), plus "New instruction" on an Act card.
fn run_again(f: &Fix, fi: usize) -> Element<'static, Message> {
    let mut r = row![super::widgets::ghost(
        "Run again",
        Some(Message::Fix(Msg::Retry(fi)))
    )]
    .spacing(space::SM);
    if f.label == "ACT" {
        r = r.push(super::widgets::ghost(
            "New instruction",
            Some(Message::Fix(Msg::NewAct(fi))),
        ));
    }
    r.into()
}

/// The primary "Do it for me" button (matters, steps).
#[allow(dead_code, reason = "used by the Ongoing matter cards (dd-ui)")]
pub fn do_it_button<'a>(label: &'a str, on_press: Message) -> Element<'a, Message> {
    iced::widget::button(
        row![
            text("▶").size(size::SMALL),
            text(label).size(size::SMALL).font(theme::SANS_SEMIBOLD)
        ]
        .spacing(space::XS)
        .align_y(Alignment::Center),
    )
    .padding([space::XS + space::XXS, space::LG])
    .style(theme::button_primary)
    .on_press(on_press)
    .into()
}

/// The card for fix `fi`. `agent` is the agent's display name.
pub fn card<'a>(fixes: &'a Fixes, fi: usize, agent: &'a str, now: Instant) -> Element<'a, Message> {
    let Some(f) = fixes.list.get(fi) else {
        return Space::new().into();
    };
    let (body, accent, live): (Element<'a, Message>, Color, bool) = match &f.state {
        State::Pending if unanswered(f.since, now) => (
            column![
                head(f, close(fi)),
                text(format!("No answer from {agent} yet."))
                    .size(size::BODY)
                    .color(color::TEXT_MUTED),
                muted("It may still answer here. You can also send it again.").size(size::SMALL),
                row![super::widgets::ghost(
                    "Try again",
                    Some(Message::Fix(Msg::Retry(fi)))
                )],
            ]
            .spacing(space::MD)
            .into(),
            color::TEXT_MUTED.get(),
            false,
        ),
        State::Pending => (
            column![
                head(
                    f,
                    mono(elapsed(f.since, now))
                        .size(size::SMALL)
                        .color(color::TEXT_MUTED)
                        .into()
                ),
                sweep(f.since, now),
                text(if f.label == "DO IT FOR ME" {
                    format!("{agent} is on it…")
                } else {
                    format!("{agent} is looking into it…")
                })
                .size(size::BODY)
                .color(color::ACCENT),
                muted("You will get a proposal here. Nothing happens until you approve it.")
                    .size(size::SMALL),
            ]
            .spacing(space::MD)
            .into(),
            color::ACCENT.get(),
            true,
        ),
        State::Failed { error, proposal } => (
            column![
                head(f, close(fi)),
                text(format!("{agent} could not finish this."))
                    .size(size::BODY)
                    .color(color::URGENT),
                muted(error.as_str()).size(size::SMALL),
                failed_proposal(proposal.as_deref(), fixes.format_of(&f.request_id)),
                row![if f.expired() {
                    super::widgets::primary(f.rerun_label(), Some(Message::Fix(Msg::Retry(fi))))
                } else {
                    super::widgets::ghost("Try again", Some(Message::Fix(Msg::Retry(fi))))
                }],
            ]
            .spacing(space::MD)
            .into(),
            color::URGENT.get(),
            false,
        ),
        State::Dismissed => (
            column![
                head(f, close(fi)),
                row![
                    muted("Proposal dismissed.")
                        .size(size::SMALL)
                        .width(Length::Fill),
                    run_again(f, fi)
                ]
                .spacing(space::SM)
                .align_y(Alignment::Center)
            ]
            .spacing(space::SM)
            .into(),
            color::TEXT_FAINT.get(),
            false,
        ),
        State::Proposal { summary, actions } => {
            let open = actions
                .iter()
                .enumerate()
                .filter(|(ai, a)| {
                    a.status == ActionStatus::Proposed && !fixes.already_replied(fi, *ai)
                })
                .count();
            let live = actions.iter().any(|a| {
                matches!(
                    a.status,
                    ActionStatus::Approved | ActionStatus::Running | ActionStatus::Sending
                )
            });
            let mut col = Column::new().spacing(space::MD).push(head(
                f,
                row![
                    mono(format!("{} actions", actions.len()))
                        .size(size::SMALL)
                        .color(color::TEXT_MUTED),
                    close(fi)
                ]
                .spacing(space::SM)
                .align_y(Alignment::Center)
                .into(),
            ));
            if !summary.is_empty() {
                col = col.push(
                    text(summary.as_str())
                        .size(size::BODY)
                        .wrapping(text::Wrapping::WordOrGlyph),
                );
            }
            if f.expired() {
                col = col.push(
                    container(
                        column![
                            text("This proposal expired")
                                .size(size::BODY)
                                .font(theme::SANS_SEMIBOLD)
                                .color(color::URGENT),
                            muted(
                                "Your agent no longer has it, so approving cannot work. \
                                 Run the request again for a fresh proposal.",
                            )
                            .size(size::SMALL)
                            .wrapping(text::Wrapping::WordOrGlyph),
                            row![super::widgets::primary(
                                f.rerun_label(),
                                Some(Message::Fix(Msg::Retry(fi)))
                            )],
                        ]
                        .spacing(space::SM),
                    )
                    .padding(space::MD)
                    .width(Length::Fill)
                    .style(theme::action_card),
                );
            }
            for (ai, a) in actions.iter().enumerate() {
                col = col.push(action_card(
                    fixes,
                    Slot::Fix(fi, ai),
                    &f.request_id,
                    a,
                    f.since,
                    now,
                ));
            }

            let note = if open > 0 && actions.iter().any(sends_mail) {
                "Proposals only. Sends only when you approve."
            } else if open > 0 {
                "Proposals only. Your agent acts after you approve."
            } else if live {
                "Approved actions are running."
            } else {
                "All actions handled."
            };
            let mut foot =
                row![muted(note).size(size::SMALL).width(Length::Fill)].align_y(Alignment::Center);
            if open > 1 {
                foot = foot.push(super::widgets::ghost(
                    "Dismiss all",
                    Some(Message::Fix(Msg::Dismiss(fi, None))),
                ));
            }
            if !live {
                foot = foot.push(run_again(f, fi));
            }
            col = col.push(foot);
            (
                col.into(),
                if live {
                    color::ACCENT.get()
                } else {
                    color::TEXT_FAINT.get()
                },
                live,
            )
        }
    };
    container(body)
        .padding(space::LG)
        .width(Length::Fill)
        .style(theme::fix_card(accent, live))
        .into()
}

/// The agent's display name (agent.json `agent_name`, default "your agent").
pub fn agent_name(app: &App) -> &str {
    match app.agent_name.as_deref() {
        None | Some("your agent") => "Your agent",
        Some(n) => n,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use daily_core::ProposalActionType as ActionType;

    /// v0.10.4: over the whole animation phase the working line is exactly
    /// one segment, inside the track, that enters at the left edge, travels
    /// right without jumping back, and leaves at the right edge.
    #[test]
    fn sweep_is_one_segment_inside_the_track_over_the_whole_phase() {
        let n = 10_000;
        let mut prev_left = 0u16;
        let mut prev_right = 0u16;
        for i in 0..n {
            let p = i as f32 / n as f32;
            let (left, width) = sweep_segment(p);
            assert!(width > 0, "p={p}: no segment");
            assert!(
                left + width <= SWEEP_SCALE,
                "p={p}: overflows ({left}+{width})"
            );
            // Never wider than the segment itself (no second piece glued on).
            assert!(
                f32::from(width) <= SWEEP_SEG * f32::from(SWEEP_SCALE) + 1.0,
                "p={p}"
            );
            // Moves only forward within one cycle.
            assert!(
                left >= prev_left && left + width >= prev_right,
                "p={p}: jumped back"
            );
            prev_left = left;
            prev_right = left + width;
        }
        // Enters at the left edge, leaves at the right edge.
        assert_eq!(sweep_segment(0.0).0, 0);
        assert_eq!(
            sweep_segment(0.999_9).0 + sweep_segment(0.999_9).1,
            SWEEP_SCALE
        );
        // Wraps: 1.0 is the start again; out-of-range and NaN phases stay sane.
        assert_eq!(sweep_segment(1.0), sweep_segment(0.0));
        assert_eq!(sweep_segment(1.25), sweep_segment(0.25));
        assert_eq!(sweep_segment(-0.75), sweep_segment(0.25));
        let (l, w) = sweep_segment(f32::NAN);
        assert!(w > 0 && l + w <= SWEEP_SCALE);
        // Reduced motion (p = 0.5): one whole segment, fully inside.
        let (l, w) = sweep_segment(0.5);
        assert!(l > 0 && l + w < SWEEP_SCALE);
        assert_eq!(w, (SWEEP_SEG * f32::from(SWEEP_SCALE)).round() as u16);
    }

    fn target() -> Target {
        Target {
            kind: Kind::Pr,
            id: "acme/app#12".into(),
        }
    }

    fn act(id: &str, st: ActionStatus) -> Action {
        Action {
            action_id: id.into(),
            legacy_type: Some(ActionType::ReplyMail),
            title: "Reply".into(),
            preview: "Sends a reply".into(),
            editable_text: Some("Hi".into()),
            to: vec![],
            cc: vec![],
            subject: None,
            target: None,
            status: st,
            link: None,
            error: None,
            error_code: None,
            exec: None,
            wire: None,
            reply_guard: None,
            ..Default::default()
        }
    }

    fn proposal(fx: &mut Fixes) -> String {
        let now = Instant::now();
        let Some(Outgoing::Fix { request_id, .. }) = fx.start(target(), "PR".into(), now) else {
            panic!("no request")
        };
        assert!(fx.apply(Update {
            format: Default::default(),
            request_id: request_id.clone(),
            working: false,
            failed: None,
            summary: Some("Two things".into()),
            actions: vec![
                act("a1", ActionStatus::Proposed),
                act("a2", ActionStatus::Proposed)
            ],
        }));
        request_id
    }

    #[test]
    fn requests_validate_against_the_v1_contract() {
        let all = [
            Outgoing::Fix {
                request_id: "r1".into(),
                target: target(),
                prompt: None,
            },
            Outgoing::Ask {
                request_id: "r2".into(),
                prompt: "What can wait?".into(),
                item: None,
            },
            Outgoing::Approve {
                request_id: "r1".into(),
                action_id: "a1".into(),
                inputs: [("body".to_owned(), "Hi".to_owned())].into(),
            },
            Outgoing::Dismiss {
                request_id: "r1".into(),
                action_id: None,
                comment: None,
            },
        ];
        for o in all {
            // The outbox validates the v1 body before it accepts it.
            let store = daily_store::Store::open_in_memory().unwrap();
            crate::agent::request_in(&store, o.to_request(), chrono::Utc::now())
                .expect("valid body");
        }
    }

    #[test]
    fn approve_sends_edited_text_and_never_twice() {
        let mut fx = Fixes::default();
        let rid = proposal(&mut fx);
        let now = Instant::now();
        assert!(
            fx.update(
                Msg::Edit(
                    Slot::Fix(0, 0),
                    DraftKey::new(&rid, "a1", "body"),
                    "Hi".into(),
                    true
                ),
                now
            )
            .is_none()
        );
        fx.update(
            Msg::EditAction(text_editor::Action::Edit(text_editor::Edit::Insert('!'))),
            now,
        );
        fx.update(Msg::EditDone, now);
        assert_eq!(
            fx.update(Msg::Approve(0, 0), now),
            Some(Outgoing::Approve {
                request_id: rid,
                action_id: "a1".into(),
                inputs: [("body".to_owned(), "!Hi".to_owned())].into(),
            })
        );
        assert!(fx.update(Msg::Approve(0, 0), now).is_none());
    }

    /// Bug: a card whose agent never answered kept the app redrawing every
    /// frame (the pending sweep) until the user closed it.
    #[test]
    fn unanswered_card_goes_still_and_can_be_sent_again() {
        let mut fx = Fixes::default();
        let now = Instant::now();
        assert!(fx.start(target(), "PR".into(), now).is_some());
        assert!(fx.animating());
        let Some(long_ago) = now.checked_sub(super::super::tray::NO_ANSWER) else {
            return; // a monotonic clock younger than an hour: nothing to test
        };
        fx.list[0].since = long_ago;
        assert!(unanswered(fx.list[0].since, now));
        assert!(!fx.animating());
        // "Try again" re-sends it under a new id and the card waits again.
        let old = fx.list[0].request_id.clone();
        assert!(fx.update(Msg::Retry(0), now).is_some());
        assert_ne!(fx.list[0].request_id, old);
        assert!(matches!(fx.list[0].state, State::Pending));
        assert!(fx.animating());
    }

    #[test]
    fn updates_upsert_status_and_keep_local_dismiss() {
        let mut fx = Fixes::default();
        let rid = proposal(&mut fx);
        let now = Instant::now();
        assert!(matches!(
            fx.update(Msg::Dismiss(0, Some(1)), now),
            Some(Outgoing::Dismiss {
                action_id: Some(_),
                ..
            })
        ));
        let mut done = act("a1", ActionStatus::Done);
        done.link = Some("https://example.invalid/pr/1".into());
        fx.apply(Update {
            format: Default::default(),
            request_id: rid,
            working: false,
            failed: None,
            summary: None,
            actions: vec![done, act("a2", ActionStatus::Proposed)],
        });
        let State::Proposal { summary, actions } = &fx.list[0].state else {
            panic!()
        };
        assert_eq!(summary, "Two things");
        assert_eq!(actions[0].status, ActionStatus::Done);
        assert_eq!(actions[1].status, ActionStatus::Dismissed);
        // The status change animates briefly, then nothing runs.
        assert!(fx.animating());
        for v in fx.status_since.values_mut() {
            v.1 -= motion::dur::STATUS + motion::dur::DONE_HOLD;
        }
        assert!(!fx.animating());
    }

    #[test]
    fn unknown_request_is_ignored_and_failure_allows_retry() {
        let mut fx = Fixes::default();
        assert!(!fx.apply(Update {
            format: Default::default(),
            request_id: "nope".into(),
            working: false,
            failed: None,
            summary: None,
            actions: vec![],
        }));
        let now = Instant::now();
        let Some(Outgoing::Fix { request_id, .. }) = fx.start(target(), "PR".into(), now) else {
            panic!()
        };
        fx.apply(Update {
            format: Default::default(),
            request_id,
            working: false,
            failed: Some("timeout".into()),
            summary: None,
            actions: vec![],
        });
        assert!(matches!(
            fx.update(Msg::Retry(0), now),
            Some(Outgoing::Fix { .. })
        ));
    }

    #[test]
    fn a_needs_you_or_done_result_ends_the_wait() {
        use daily_core::ResultStatus as R;
        let r = |status, summary: Option<&str>| {
            daily_core::AgentResult {
            format: Default::default(),
            request_id: "r1".into(),
            matter_id: None,
            error_code: None,
            kind: daily_core::AgentKind::DoIt,
            status,
            summary: summary.map(str::to_owned),
            proposal: None,
            error: None,
            ..serde_json::from_str(
                r#"{"request_id":"x","kind":"do_it","status":"done","received_at":"2026-01-01T00:00:00Z"}"#,
            )
                .unwrap()
        }
        };
        assert!(Update::from(&r(R::Running, Some("Looking"))).working);
        assert!(!Update::from(&r(R::NeedsYou, Some("Which one?"))).working);
        for (status, summary) in [(R::NeedsYou, Some("Which one?")), (R::Done, None)] {
            let mut fx = Fixes::default();
            let out = fx.do_it(
                Target {
                    kind: Kind::Matter,
                    id: "m1".into(),
                },
                "M".into(),
                None,
                Vec::new(),
                Instant::now(),
            );
            let id = out.map(|o| o.request_id().to_owned()).unwrap();
            let mut res = r(status, summary);
            res.request_id = id;
            assert!(fx.apply(Update::from(&res)));
            assert!(!matches!(fx.list[0].state, State::Pending), "{status:?}");
        }
    }

    #[test]
    fn expired_proposal_reruns_the_original_kind_with_the_same_subject() {
        assert!(is_expired(Some("proposal_expired"), None));
        assert!(is_expired(None, Some("Proposal expired: run fix again")));
        assert!(!is_expired(None, Some("timeout")));
        let now = Instant::now();
        let mut fx = Fixes::default();
        // An Act, approved, then the approve fails as expired.
        fx.compose(target(), "PR".into());
        if let Some(c) = &mut fx.compose {
            c.content = text_editor::Content::with_text("Close it with a note");
        }
        let Some(Outgoing::Act { request_id, .. }) = fx.update(Msg::ComposeSend, now) else {
            panic!()
        };
        fx.apply(Update {
            format: Default::default(),
            request_id: request_id.clone(),
            working: false,
            failed: None,
            summary: Some("One step".into()),
            actions: vec![act("a1", ActionStatus::Proposed)],
        });
        assert!(fx.update(Msg::Approve(0, 0), now).is_some());
        fx.approve_failed(0, "The run ended", Some("proposal_expired"));
        assert!(fx.list[0].expired());
        assert_eq!(fx.list[0].rerun_label(), "Run Act again");
        let Some(Outgoing::Act {
            request_id: again,
            target: t,
            prompt,
        }) = fx.update(Msg::Retry(0), now)
        else {
            panic!()
        };
        assert_ne!(again, request_id);
        assert_eq!(t, target());
        assert_eq!(prompt, "Close it with a note");
        assert!(matches!(fx.list[0].state, State::Pending));
        // A Do it for me on a step re-sends the same matter and step.
        let m = Target {
            kind: Kind::Matter,
            id: "m1".into(),
        };
        fx.do_it(
            m,
            "Matter".into(),
            Some(("s2".into(), "Send it".into())),
            vec!["s2".into()],
            now,
        );
        fx.list[1].state = State::Failed {
            error: "Proposal expired".into(),
            proposal: None,
        };
        let Some(Outgoing::DoIt { matter, .. }) = fx.update(Msg::Retry(1), now) else {
            panic!()
        };
        assert_eq!(
            (matter.id.as_str(), matter.step_id.as_deref()),
            ("m1", Some("s2"))
        );
    }

    fn agent_action(id: &str) -> Action {
        Action {
            action_id: id.into(),
            kind: "herdr.start".into(),
            label: "Start a coding agent".into(),
            description: Some("Starts one agent on the branch.".into()),
            fields: vec![daily_core::ActionField {
                name: "brief".into(),
                label: "Brief".into(),
                kind: daily_core::FieldType::Textarea,
                value: String::new(),
                required: true,
            }],
            danger: true,
            status: ActionStatus::Proposed,
            ..Default::default()
        }
    }

    #[test]
    fn a_required_field_blocks_and_danger_needs_a_second_press() {
        let mut fx = Fixes::default();
        let now = Instant::now();
        let Some(Outgoing::Fix { request_id, .. }) = fx.start(target(), "PR".into(), now) else {
            panic!("no request")
        };
        fx.apply(Update {
            format: Default::default(),
            request_id: request_id.clone(),
            working: false,
            failed: None,
            summary: Some("One action".into()),
            actions: vec![agent_action("a1")],
        });
        // Required "brief" is empty: nothing happens.
        assert!(fx.update(Msg::Approve(0, 0), now).is_none());
        assert_eq!(fx.armed, None);
        let slot = Slot::Fix(0, 0);
        fx.update(
            Msg::Field(
                DraftKey::new(&request_id, "a1", "brief"),
                String::new(),
                "Fix the flaky test".into(),
            ),
            now,
        );
        // Danger: the first press arms, the second approves with the inputs.
        assert!(fx.update(Msg::Approve(0, 0), now).is_none());
        assert_eq!(fx.armed, Some(slot));
        assert_eq!(
            fx.update(Msg::Approve(0, 0), now),
            Some(Outgoing::Approve {
                request_id,
                action_id: "a1".into(),
                inputs: [("brief".to_owned(), "Fix the flaky test".to_owned())].into(),
            })
        );
        assert_eq!(fx.armed, None);
    }

    #[test]
    fn matter_actions_approve_once_and_dismiss_locally() {
        let mut fx = Fixes::default();
        let now = Instant::now();
        let mut a = agent_action("m1");
        a.danger = false;
        a.fields[0].value = "Go".into();
        let out = fx.approve_matter(0, 0, "m-harbor", &a, now);
        assert!(matches!(
            out,
            Some(Outgoing::ApproveMatter { ref matter_id, ref action_id, ref inputs, .. })
                if matter_id == "m-harbor" && action_id == "m1" && inputs["brief"] == "Go"
        ));
        assert!(matches!(
            out.unwrap().to_request(),
            crate::agent::Request::ApproveAction {
                owner: crate::agent::ActionOwner::Matter(_),
                ..
            }
        ));
        assert_eq!(fx.matter_status_of("m-harbor", &a), ActionStatus::Approved);
        // Approved here: a second press does nothing; a push moves it on.
        assert!(fx.approve_matter(0, 0, "m-harbor", &a, now).is_none());
        a.status = ActionStatus::Running;
        assert_eq!(fx.matter_status_of("m-harbor", &a), ActionStatus::Running);
        let b = agent_action("m2");
        assert!(matches!(
            fx.dismiss_matter("m-harbor", &b, None),
            Some(Outgoing::DismissMatter { .. })
        ));
        assert_eq!(fx.matter_status_of("m-harbor", &b), ActionStatus::Dismissed);
    }

    #[test]
    fn dismiss_comment_is_trimmed_capped_and_optional() {
        assert_eq!(comment(true, "  why  "), Some("why".into()));
        assert_eq!(comment(true, "   "), None);
        assert_eq!(comment(false, "why"), None);
        let mut fx = Fixes::default();
        let now = Instant::now();
        fx.update(Msg::DismissAsk(Slot::Matter(0, 0)), now);
        fx.update(Msg::DismissComment("x".repeat(COMMENT_MAX + 50)), now);
        assert_eq!(
            fx.dismissing.as_ref().map(|(_, c)| c.chars().count()),
            Some(COMMENT_MAX)
        );
        let a = agent_action("m1");
        let out = fx.dismiss_matter("m-harbor", &a, Some("Done by phone".into()));
        assert!(matches!(
            out,
            Some(Outgoing::DismissMatter { comment: Some(ref c), .. }) if c == "Done by phone"
        ));
        assert!(fx.dismissing.is_none());
        assert!(matches!(
            out.unwrap().to_request(),
            crate::agent::Request::DismissMatterAction { comment: Some(ref c), .. }
                if c == "Done by phone"
        ));
    }
}
