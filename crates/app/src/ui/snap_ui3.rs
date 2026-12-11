//! Snap states for the GitHub page, command palette, AI sheet and update
//! pill (owner: daily-ui3). Chained into `snap::screens()`.

use super::snap::demo_app;
use super::*;
use crate::jobs::AiEvent;
use daily_ai::{ActionKind, ActionPlan, ProposedAction};

fn with(mut a: App, f: impl FnOnce(&mut App)) -> App {
    f(&mut a);
    a
}

fn base() -> App {
    demo_app(demo::snapshot())
}

const DRAFT: &str = "Hi Lena,\n\nThanks for the redlines. I'm fine with the changes to sections 4 and 7. \
On the liability cap, can we keep it at 12 months of fees as in the original draft? \
If that works for you, I'll sign on Thursday so you have it well before Friday.\n\nBest,\nAlex";

fn plan() -> ActionPlan {
    ActionPlan {
        summary: "Two things are blocking others today: the pilot contract (due Friday) and \
                  the Postgres bump, whose checks fail in staging. Everything else can wait \
                  until after your 14:00 roadmap review."
            .into(),
        actions: vec![
            ProposedAction {
                kind: ActionKind::Reply,
                title: "Answer the pilot contract redlines".into(),
                detail: Some("Accept sections 4 and 7, push back on the liability cap.".into()),
                item: Some(ItemRef::Mail("demo-mail-0".into())),
                draft: Some(DRAFT.into()),
            },
            ProposedAction {
                kind: ActionKind::Review,
                title: "Review acme/infra#87 before it blocks the deploy".into(),
                detail: Some("Checks fail on the migration step; look at the staging logs.".into()),
                item: Some(ItemRef::PullRequest("acme/infra#87".into())),
                draft: None,
            },
            ProposedAction {
                kind: ActionKind::FollowUp,
                title: "Chase the overdue invoice next week".into(),
                detail: None,
                item: None,
                draft: None,
            },
        ],
    }
}

/// Type `t` into the open Act prompt box.
pub(crate) fn type_into(a: &mut App, t: &str) {
    use iced::widget::text_editor::{Action, Edit};
    // The matter chat (v0.5.2) or the item Act prompt box.
    let chat = a.chat.is_some();
    for ch in t.chars() {
        let e = Action::Edit(Edit::Insert(ch));
        let _ = a.update(if chat {
            Message::Chat(super::chat::Msg::Edit(e))
        } else {
            Message::Fix(super::fix::Msg::ComposeAction(e))
        });
    }
}

/// The agent's answer to the panel's last `ask`, as `ingest agent` delivers it.
pub fn answer_ask(a: &mut App, p: &ActionPlan) {
    let Some(rid) = a.agent_out.iter().rev().find_map(|o| match o {
        super::fix::Outgoing::Ask { request_id, .. } => Some(request_id.clone()),
        _ => None,
    }) else {
        return;
    };
    let tag = |k: ActionKind| match k {
        ActionKind::Reply => "reply",
        ActionKind::Review => "review",
        ActionKind::Schedule => "schedule",
        ActionKind::FollowUp => "follow up",
        ActionKind::Read => "read",
        ActionKind::Other => "other",
    };
    let r = daily_core::AgentResult {
        format: Default::default(),
        request_id: rid,
        kind: daily_core::AgentKind::Ask,
        status: daily_core::ResultStatus::Ok,
        summary: Some(p.summary.clone()),
        draft: None,
        error: None,
        link: None,
        actions: p
            .actions
            .iter()
            .map(|x| daily_core::AgentAction {
                title: x.title.clone(),
                detail: x.detail.clone().unwrap_or_default(),
                tag: tag(x.kind).into(),
            })
            .collect(),
        proposal: None,
        item: None,
        matter_id: None,
        received_at: chrono::Utc::now(),
        error_code: None,
    };
    let _ = a.update(Message::Bus(Bus::Sync(daily_core::SyncEvent::AgentResult(
        r,
    ))));
}

/// Fabricated Arc projects and sites (demo "now" is Tue 8 Dec 2026).
/// Fabricated fix proposal. `stage` 0 = all proposed, 1 = done / sent /
/// failed, 2 = running / sending / proposed.
pub fn fix_update(rid: &str, long: bool, stage: u8) -> super::fix::Update {
    use super::fix::{Action, ActionStatus as S, Update};
    use daily_core::ProposalActionType as T;
    use daily_core::Recipient;
    let ext = |s: &str| {
        if long {
            format!(
                "{s}, and also keep the release manager, the security reviewer and the on-call engineer in the loop until the rollout is fully verified"
            )
        } else {
            s.to_owned()
        }
    };
    let st = |done: S| match stage {
        0 => S::Proposed,
        1 => done,
        _ => match done {
            S::Done => S::Running,
            S::Sent => S::Sending,
            _ => S::Proposed,
        },
    };
    let mut a = vec![
        Action {
            action_id: "a1".into(),
            legacy_type: Some(T::StartAgents),
            title: ext("Start an agent to fix the failing staging check"),
            preview: ext(
                "Starts one coding agent on the PR branch. It reruns the migration test, fixes the timeout and pushes a commit",
            ),
            editable_text: None,
            to: vec![],
            cc: vec![],
            subject: None,
            target: None,
            status: st(S::Done),
            link: (stage == 1).then(|| "https://example.invalid/pr/42/commits".into()),
            error: None,
            error_code: None,
            exec: None,
            wire: None,
            reply_guard: None,
            ..Default::default()
        },
        Action {
            action_id: "a2".into(),
            legacy_type: Some(T::ReplyMail),
            title: ext("Tell Maya the review lands after the fix"),
            preview: "Replies in the thread \"Postgres bump\" with the text below.".into(),
            editable_text: Some(ext(
                "Hi Maya, the checks fail on a migration timeout. An agent is on it; I will review as soon as it is green",
            )),
            to: vec![Recipient {
                name: Some("Maya Chen".into()),
                email: "maya@example.invalid".into(),
            }],
            cc: vec![Recipient {
                name: Some("Jonas Berg".into()),
                email: "jonas@example.invalid".into(),
            }],
            subject: Some("Re: Postgres bump".into()),
            target: None,
            status: st(S::Sent),
            link: (stage == 1).then(|| "https://example.invalid/mail/thread/7".into()),
            error: None,
            error_code: None,
            exec: None,
            wire: None,
            reply_guard: None,
            ..Default::default()
        },
        Action {
            action_id: "a3".into(),
            legacy_type: Some(T::ArcNote),
            title: ext("Note the delay on the Northwind pilot"),
            preview: ext("Adds a note to the Arc project: database upgrade slips one day"),
            editable_text: None,
            to: vec![],
            cc: vec![],
            subject: None,
            target: None,
            status: st(S::Failed),
            link: None,
            error: (stage == 1)
                .then(|| "Arc returned 403: the agent has no write access to this project.".into()),
            error_code: None,
            exec: None,
            wire: None,
            reply_guard: None,
            ..Default::default()
        },
    ];
    if stage == 0 && !long {
        a.truncate(3);
    }
    Update {
        format: Default::default(),
        request_id: rid.into(),
        working: false,
        failed: None,
        summary: Some(ext(
            "The checks fail on a migration timeout in staging, not on the change itself. Fix the test first, then tell the author and note the slip",
        )),
        actions: a,
    }
}

/// An agent result pushed over the bus (as `ingest agent` delivers it).
fn push_result(
    a: &mut App,
    request_id: &str,
    kind: daily_core::AgentKind,
    status: daily_core::ResultStatus,
    summary: Option<&str>,
    link: Option<&str>,
) {
    let r = daily_core::AgentResult {
        format: Default::default(),
        request_id: request_id.into(),
        matter_id: None,
        error_code: None,
        kind,
        status,
        summary: summary.map(Into::into),
        draft: None,
        error: None,
        link: link.map(Into::into),
        actions: vec![],
        proposal: None,
        item: None,
        received_at: chrono::Utc::now(),
    };
    let _ = a.update(Message::Bus(Bus::Sync(daily_core::SyncEvent::AgentResult(
        r,
    ))));
}

/// The tray after work was set in motion and the panels were closed:
/// an Act on a matter still running, an answered question, and
/// (with `needs_you`) a Fix whose proposal waits for approval.
fn tray_app(needs_you: bool, open: bool) -> App {
    use daily_core::{AgentKind as K, ResultStatus as R};
    let mut a = base();
    a.agent_name = Some("Master Chief".into());
    a.page = Page::Ongoing;
    // 1. Ask a question, close the panel, the answer lands later.
    let _ = a.open_ai(None);
    let _ = a.update(Message::AiSuggest(1));
    let _ = a.update(Message::AiSubmit);
    a.close_modal();
    // 2. Act on a matter, close the panel at once.
    let _ = a.update(Message::ActFor(super::FixSubject::Matter(1)));
    type_into(
        &mut a,
        "Send Westbrook Grid the updated single-line diagram today",
    );
    let _ = a.update(Message::Chat(super::chat::Msg::Send));
    a.close_modal();
    let ids: Vec<String> = a.tray.list.iter().map(|e| e.request_id.clone()).collect();
    push_result(
        &mut a,
        &ids[0],
        K::Ask,
        R::Ok,
        Some(
            "Two mails can wait until tomorrow: the newsletter digest and the invoice reminder from the print shop. Everything else needs an answer today.",
        ),
        None,
    );
    push_result(
        &mut a,
        &ids[1],
        K::Act,
        R::Running,
        Some("Drafting the mail to Westbrook Grid…"),
        None,
    );
    if needs_you {
        let _ = a.fix_for(super::FixSubject::Item(Sel::Pr(0)));
        a.close_modal();
        let rid = a
            .fixes
            .list
            .last()
            .map(|f| f.request_id.clone())
            .unwrap_or_default();
        a.fixes.apply(fix_update(&rid, false, 0));
        let mut r = daily_core::AgentResult {
            format: Default::default(),
            request_id: rid,
            matter_id: None,
            error_code: None,
            kind: K::Fix,
            status: R::Done,
            summary: None,
            draft: None,
            error: None,
            link: None,
            actions: vec![],
            proposal: None,
            item: None,
            received_at: chrono::Utc::now(),
        };
        let u = fix_update(&r.request_id, false, 0);
        r.proposal = Some(daily_core::Proposal {
            proposed_at: None,
            summary: u.summary.unwrap_or_default(),
            actions: u.actions,
        });
        let _ = a.update(Message::Bus(Bus::Sync(daily_core::SyncEvent::AgentResult(
            r,
        ))));
        // A failed one, too.
        let _ = a.fix_for(super::FixSubject::Item(Sel::Pr(1)));
        a.close_modal();
        let fid = a
            .tray
            .list
            .last()
            .map(|e| e.request_id.clone())
            .unwrap_or_default();
        let mut f = daily_core::AgentResult {
            format: Default::default(),
            request_id: fid,
            matter_id: None,
            error_code: None,
            kind: K::Fix,
            status: R::Failed,
            summary: None,
            draft: None,
            error: Some("Arc returned 403: no write access to this project.".into()),
            link: None,
            actions: vec![],
            proposal: None,
            item: None,
            received_at: chrono::Utc::now(),
        };
        f.status = R::Failed;
        let _ = a.update(Message::Bus(Bus::Sync(daily_core::SyncEvent::AgentResult(
            f,
        ))));
    }
    // Realistic ages.
    let n = a.tray.list.len();
    for (i, e) in a.tray.list.iter_mut().enumerate() {
        let back = std::time::Duration::from_secs(60 * (n - i) as u64 + 17);
        e.since -= back;
        if let Some(t) = &mut e.finished {
            *t -= std::time::Duration::from_secs(20 * (n - i) as u64);
        }
    }
    if open {
        let _ = a.update(Message::Tray(super::tray::Msg::Open));
    }
    a
}

/// A fabricated agent matter for the Do it screens.
pub fn matter() -> daily_core::matters::Matter {
    use daily_core::matters::{DoIt, Matter, MatterState, NextStep};
    let step = |id: &str, text: &str, do_it: bool| NextStep {
        id: id.into(),
        text: text.into(),
        done: false,
        do_it,
    };
    Matter {
        suggested_actions: Vec::new(),
        rarity: Default::default(),
        id: "m-harbor-grid".into(),
        title: "Harbor Street battery: grid connection".into(),
        status: "Waiting on the grid operator to confirm the meter swap date".into(),
        state: MatterState::Waiting,
        priority: 1,
        phase: Some("Grid connection".into()),
        progress_permille: Some(600),
        blocking: None,
        waiting_on: Some("Grid operator".into()),
        waiting_since: None,
        next_steps: vec![
            step("s1", "Confirm the installer can be on site Thursday", false),
            step(
                "s2",
                "Send the signed connection form to the grid operator",
                true,
            ),
        ],
        do_it: Some(DoIt {
            label: "Do it for me".into(),
            preview: "Sends the signed form and asks for the meter swap date".into(),
        }),
        due: None,
        due_all_day: false,
        updated_at: chrono::Utc::now(),
        sources: vec![],
        tags: vec![],
        actions: vec![],
    }
}

/// The first four Ongoing cards (in shown order) get one rarity each:
/// common, rare, epic, legendary.
pub(super) fn rarity_four(a: &mut App) {
    use daily_core::matters::Rarity as R;
    a.rebuild();
    let shown = super::ongoing::split(a).0;
    for (n, r) in [R::Common, R::Rare, R::Epic, R::Legendary]
        .into_iter()
        .enumerate()
    {
        if let Some(&mi) = shown.get(n) {
            a.snap.matters[mi as usize].rarity = r;
        }
    }
    a.rebuild();
    // The aura draws where the cards were drawn: lay them out once.
    super::snap::draw_once(a);
}

/// The app with a fix for PR 0 at `stage` (None = still pending).
/// A fix whose proposed reply dd-link's dedupe guard blocked (you sent the
/// latest mail in the thread): "Already replied", dimmed, no Approve & send.
pub fn replied_app() -> App {
    let mut a = base();
    a.page = Page::Ongoing;
    a.agent_name = Some("Master Chief".into());
    let _ = a.fix_for(super::FixSubject::Item(Sel::Mail(0)));
    let rid = a.fixes.list[0].request_id.clone();
    let mut u = fix_update(&rid, false, 0);
    for x in &mut u.actions {
        if x.legacy_type
            .is_some_and(daily_core::ProposalActionType::replies)
        {
            x.reply_guard = Some(daily_core::ReplyGuard::RepliedByYou);
        }
    }
    a.fixes.apply(u);
    a.fixes.list[0].since -= std::time::Duration::from_secs(40);
    a.sync_tray_cards();
    a
}

/// A fix proposal whose approve came back "proposal expired" (the agent's
/// run that made it has ended); `tray` opens the activity tray instead.
pub fn expired_app(tray: bool) -> App {
    let mut a = fix_app(false, Some(0));
    let _ = a.update(Message::Fix(super::fix::Msg::Approve(0, 0)));
    let approve_id = a
        .tray
        .list
        .last()
        .map(|e| e.request_id.clone())
        .unwrap_or_default();
    let r = daily_core::AgentResult {
        format: Default::default(),
        request_id: approve_id,
        matter_id: None,
        error_code: None,
        kind: daily_core::AgentKind::Approve,
        status: daily_core::ResultStatus::Failed,
        summary: None,
        draft: None,
        error: Some("Proposal expired: the run that made it has ended.".into()),
        link: None,
        actions: vec![],
        proposal: None,
        item: None,
        received_at: chrono::Utc::now(),
    };
    let _ = a.update(Message::Bus(Bus::Sync(daily_core::SyncEvent::AgentResult(
        r,
    ))));
    for e in &mut a.tray.list {
        e.since -= std::time::Duration::from_secs(95);
    }
    if tray {
        let _ = a.update(Message::Tray(super::tray::Msg::Open));
    } else {
        let mut sheet = super::ai_sheet::Sheet::new(&a, None);
        sheet.fix = Some(0);
        a.modal = Some(super::Modal::Ai(Box::new(sheet)));
    }
    a
}

fn fix_app(long: bool, stage: Option<u8>) -> App {
    let mut a = if long {
        demo_app(long_snapshot())
    } else {
        base()
    };
    a.page = Page::Ongoing;
    a.agent_name = Some("Master Chief".into());
    let _ = a.fix_for(super::FixSubject::Item(Sel::Pr(0)));
    if let Some(st) = stage {
        let rid = a.fixes.list[0].request_id.clone();
        a.fixes.apply(fix_update(&rid, long, st));
        if st > 0 {
            a.fixes.list[0].since -= std::time::Duration::from_millis(500);
        }
    } else {
        a.fixes.list[0].since -= std::time::Duration::from_secs(14);
    }
    a
}

pub fn screens() -> Vec<(&'static str, &'static str, App)> {
    let ready = |v: &str| daily_updater::UpdateState::Ready {
        version: v.parse().expect("version"),
    };
    vec![
        (
            "fix-pending",
            "Fix: the agent is looking into it",
            fix_app(false, None),
        ),
        (
            "tray-pill",
            "Top bar activity pill: one running, one finished (unseen)",
            tray_app(false, false),
        ),
        (
            "topbar-pill-needs-you",
            "v0.10.4: top bar, panel closed: the pill reads '1 needs you' in its fixed slot",
            tray_app(true, false),
        ),
        (
            "tray-running-and-done",
            "Activity tray after closing the panels: running + finished",
            tray_app(false, true),
        ),
        (
            "tray-needs-you",
            "Activity tray: a proposal needs you, one failed",
            tray_app(true, true),
        ),
        (
            "tray-rows-actions",
            "Activity: hovered row shows Dismiss, an older needs-you reads 'Answered later', Clear finished on top",
            with(base(), |a| {
                use daily_core::AgentKind as K;
                use daily_core::matters::ActivityState as A;
                let act = super::tray::tests::activity;
                let m = Some("m-example-contract");
                let mut rows = vec![
                    act("act-1", K::Act, A::NeedsYou, m, 71),
                    act("act-2", K::Act, A::Done, m, 50),
                    act("ask-3", K::Ask, A::Done, m, 40),
                    act("act-9", K::Act, A::NeedsYou, Some("m-other"), 12),
                    act("approve-old", K::Approve, A::Failed, None, 17 * 60),
                ];
                let titles = [
                    "Northwind pilot contract: ask legal for the redline",
                    "Northwind pilot contract: send the signed annex",
                    "Asked: what is still open on the Northwind contract?",
                    "Harbor Street: confirm the meter swap date",
                    "Approved: reply to Maya",
                ];
                for (r, t) in rows.iter_mut().zip(titles) {
                    r.title = t.into();
                }
                rows[4].summary = Some("The webhook answered HTTP 502".into());
                // dd-link: answered by the later requests on the same matter.
                rows[0].state = A::Done;
                rows[0].answered_later = true;
                a.agent_name = Some("Master Chief".into());
                a.tray.load(rows, std::time::Instant::now());
                a.tray.hover = a.tray.list.iter().position(|e| e.request_id == "act-9");
                a.modal = Some(Modal::Tray);
            }),
        ),
        (
            "ongoing-step-struck-long",
            "A ticked step too long for the card: the strike-through ends with the shortened text",
            with(demo_app(demo::snapshot()), |a| {
                for st in a.snap.matters.iter_mut().flat_map(|m| &mut m.next_steps) {
                    if st.done {
                        st.text = "Book the site visit for the transformer survey with the depot \
                                   owner, the installer and the grid operator before Thursday noon"
                            .into();
                    }
                }
                a.rebuild();
            }),
        ),
        (
            "ongoing-rarity",
            "v0.8.3 (v0.10.3 steady halo): one card per rarity: common, rare, epic, legendary (aura + badge)",
            with(demo_app(demo::snapshot()), rarity_four),
        ),
        (
            "ongoing-rarity-working",
            "v0.8.3 (v0.10.3): the legendary card works (Do it for me): a brighter, slowly breathing halo and the chunky working line",
            with(demo_app(demo::snapshot()), |a| {
                rarity_four(a);
                let mi = a
                    .snap
                    .matters
                    .iter()
                    .position(|m| m.rarity == daily_core::matters::Rarity::Legendary)
                    .unwrap_or(0);
                let _ = a.update(Message::DoIt(mi as u32, None));
                a.close_modal();
                // Halfway through the breath: the brightest it gets.
                let at = a.clock.now - std::time::Duration::from_millis(1200);
                for e in &mut a.tray.list {
                    e.since = at;
                }
            }),
        ),
        (
            "quest-markers",
            "v0.9.0: every quest marker (Quest look): yellow ! needs you, yellow ? to approve, grey ? working, grey ! waiting on others",
            with(demo_app(demo::snapshot()), |a| {
                use daily_core::matters::MatterState as S;
                a.rebuild();
                let shown = super::ongoing::split(a).0;
                let [w, p, g, b] = [shown[0], shown[1], shown[2], shown[3]].map(|i| i as usize);
                // Grey "!": waiting on others.
                a.snap.matters[g].state = S::Waiting;
                // Yellow "!": blocked on the user.
                a.snap.matters[b].state = S::Blocked;
                // Waiting cards keep their places for the sheet.
                for (n, i) in [w, p, g, b].into_iter().enumerate() {
                    a.snap.matters[i].priority = n as u32;
                }
                // Grey "?": the agent is working.
                let _ = a.update(Message::DoIt(w as u32, None));
                a.close_modal();
                // Yellow "?": proposed actions to approve.
                let _ = a.update(Message::DoIt(p as u32, None));
                a.close_modal();
                let rid = a
                    .fixes
                    .list
                    .last()
                    .map(|f| f.request_id.clone())
                    .unwrap_or_default();
                let u = fix_update(&rid, false, 0);
                let r = daily_core::AgentResult {
                    request_id: rid,
                    matter_id: None,
                    error_code: None,
                    kind: daily_core::AgentKind::DoIt,
                    status: daily_core::ResultStatus::NeedsYou,
                    summary: None,
                    draft: None,
                    error: None,
                    link: None,
                    actions: vec![],
                    proposal: Some(daily_core::Proposal {
                        proposed_at: None,
                        summary: u.summary.unwrap_or_default(),
                        actions: u.actions,
                    }),
                    item: None,
                    received_at: chrono::Utc::now(),
                    format: Default::default(),
                };
                let _ = a.update(Message::Bus(Bus::Sync(daily_core::SyncEvent::AgentResult(
                    r,
                ))));
                a.rebuild();
                super::snap::draw_once(a);
            }),
        ),
        (
            "matter-detail-rarity",
            "v0.8.3: the full-page matter view with its rarity badge next to the state",
            with(demo_app(demo::snapshot()), |a| {
                rarity_four(a);
                let mi = a
                    .snap
                    .matters
                    .iter()
                    .position(|m| m.rarity == daily_core::matters::Rarity::Legendary)
                    .unwrap_or(0);
                let _ = a.update(Message::OpenMatter(mi as u32));
                a.matter_since = a.clock.now - std::time::Duration::from_secs(5);
            }),
        ),
        (
            "ongoing-card-working",
            "v0.8.0: Do it for me with the panel closed: the first card works (Open), the next is done, the third failed",
            with(demo_app(demo::snapshot()), |a| {
                use daily_core::{AgentKind as K, ResultStatus as R};
                let mut ids = vec![];
                let picks: Vec<usize> = (0..a.snap.matters.len())
                    .filter(|&i| a.snap.matters[i].do_it.is_some())
                    .take(3)
                    .collect();
                for mi in picks {
                    let _ = a.update(Message::DoIt(mi as u32, None));
                    a.close_modal();
                    ids.push(
                        a.fixes
                            .list
                            .last()
                            .map(|f| f.request_id.clone())
                            .unwrap_or_default(),
                    );
                }
                push_result(
                    a,
                    &ids[1],
                    K::DoIt,
                    R::Done,
                    Some("Sent the quote with a short cover note"),
                    None,
                );
                let mut f = daily_core::AgentResult {
                    format: Default::default(),
                    request_id: ids[2].clone(),
                    matter_id: None,
                    error_code: None,
                    kind: K::DoIt,
                    status: R::Failed,
                    summary: None,
                    draft: None,
                    error: Some("The webhook answered HTTP 502".into()),
                    link: None,
                    actions: vec![],
                    proposal: None,
                    item: None,
                    received_at: chrono::Utc::now(),
                };
                f.status = R::Failed;
                let _ = a.update(Message::Bus(Bus::Sync(daily_core::SyncEvent::AgentResult(
                    f,
                ))));
            }),
        ),
        (
            "ongoing-card-done-markdown",
            "v0.10.4: a card's Done line renders the agent's inline Markdown on one line",
            with(demo_app(demo::snapshot()), |a| {
                use daily_core::{AgentKind as K, ResultStatus as R};
                let mi = (0..a.snap.matters.len())
                    .find(|&i| a.snap.matters[i].do_it.is_some())
                    .unwrap_or(0);
                let _ = a.update(Message::DoIt(mi as u32, None));
                a.close_modal();
                let id = a
                    .fixes
                    .list
                    .last()
                    .map(|f| f.request_id.clone())
                    .unwrap_or_default();
                push_result(
                    a,
                    &id,
                    K::DoIt,
                    R::Done,
                    Some(
                        "**Sent** to lena@example.invalid: *revision C* of the \
                         `single-line diagram`, see [the thread](https://example.invalid/t/7) \
                         and the survey notes from Thursday",
                    ),
                    None,
                );
            }),
        ),
        (
            "fix-actions-settled",
            "Do it for me after approve x2 + dismiss: dismissed, sent (link), done (link); Run again",
            with(base(), |a| {
                use super::fix::ActionStatus as S;
                a.agent_name = Some("Master Chief".into());
                a.snap.matters = vec![matter()];
                let _ = a.update(Message::DoIt(0, None));
                let rid = a.fixes.list[0].request_id.clone();
                let mut u = fix_update(&rid, false, 0);
                u.actions[0].status = S::Dismissed;
                u.actions[1].status = S::Sent;
                u.actions[1].link = Some("https://example.invalid/mail/thread/7".into());
                u.actions[2].status = S::Done;
                u.actions[2].link = Some("https://example.invalid/arc/note/3".into());
                a.fixes.apply(u);
                a.fixes.list[0].since -= std::time::Duration::from_secs(300);
                a.sync_tray_cards();
            }),
        ),
        (
            "topbar-sync-now",
            "Top bar: Sync now next to the sync indicator",
            with(base(), |a| a.page = Page::Ongoing),
        ),
        (
            "topbar-sync-running",
            "Sync now pressed: Syncing\u{2026} in the top bar, the tray pill counts it",
            with(base(), |a| {
                a.page = Page::Ongoing;
                let _ = a.update(Message::SyncNow);
                for e in &mut a.tray.list {
                    e.since -= std::time::Duration::from_secs(72);
                }
                if let Some(t) = &mut a.sync_now.started {
                    *t -= std::time::Duration::from_secs(72);
                }
            }),
        ),
        (
            "fix-already-replied",
            "A proposed reply to a thread you already answered: Already replied",
            replied_app(),
        ),
        (
            "fix-proposal-expired",
            "An approve came back 'proposal expired': Run Fix again",
            expired_app(false),
        ),
        (
            "tray-proposal-expired",
            "The tray offers Run Fix again for an expired proposal",
            expired_app(true),
        ),
        (
            "fix-do-it",
            "Do it for me on a matter step: the agent is on it",
            with(base(), |a| {
                a.agent_name = Some("Master Chief".into());
                a.snap.matters = vec![matter()];
                a.rebuild();
                let _ = a.update(Message::DoIt(0, Some(1)));
                a.fixes.list[0].since -= std::time::Duration::from_secs(9);
            }),
        ),
        (
            "act-compose",
            "Act: the prompt box for a PR, instruction typed",
            with(base(), |a| {
                a.agent_name = Some("Master Chief".into());
                a.page = Page::Ongoing;
                let _ = a.update(Message::ActFor(super::FixSubject::Item(Sel::Pr(0))));
                type_into(
                    a,
                    "Rebase on main, rerun the staging check and ping me if it is still red",
                );
            }),
        ),
        (
            "act-pending",
            "Act: the instruction went to the agent",
            with(base(), |a| {
                a.agent_name = Some("Master Chief".into());
                a.page = Page::Ongoing;
                let _ = a.update(Message::ActFor(super::FixSubject::Item(Sel::Pr(0))));
                type_into(a, "Rebase on main and rerun the staging check");
                let _ = a.update(Message::Fix(super::fix::Msg::ComposeSend));
                a.fixes.list[0].since -= std::time::Duration::from_secs(6);
            }),
        ),
        (
            "ai-panel-no-agent",
            "AI panel before agent.json exists: Connect your agent",
            with(base(), |a| {
                a.agent_missing = true;
                let _ = a.open_ai(None);
            }),
        ),
        (
            "fix-proposal",
            "Fix: summary and three proposed actions",
            fix_app(false, Some(0)),
        ),
        (
            "fix-proposal-edit",
            "Fix: editing the reply text before approving",
            with(fix_app(false, Some(0)), |a| {
                // The editor opens with the draft the card shows.
                let body = match a.fixes.list.first().map(|f| &f.state) {
                    Some(super::fix::State::Proposal { actions, .. }) => actions
                        .get(1)
                        .and_then(|x| x.fields.iter().find(|f| f.name == "body"))
                        .map(|f| f.value.clone())
                        .unwrap_or_default(),
                    _ => String::new(),
                };
                let (rid, aid) = match a.fixes.list.first().map(|f| (&f.request_id, &f.state)) {
                    Some((r, super::fix::State::Proposal { actions, .. })) => (
                        r.clone(),
                        actions
                            .get(1)
                            .map(|x| x.action_id.clone())
                            .unwrap_or_default(),
                    ),
                    _ => Default::default(),
                };
                let _ = a.update(Message::Fix(super::fix::Msg::Edit(
                    super::fix::Slot::Fix(0, 1),
                    super::fix::DraftKey::new(&rid, &aid, "body"),
                    body,
                    true,
                )));
            }),
        ),
        (
            "fix-running-done",
            "Fix: done with link, mail sent with thread link, failed",
            fix_app(false, Some(1)),
        ),
        (
            "fix-sending",
            "Fix: agent running, mail sending",
            fix_app(false, Some(2)),
        ),
        (
            "palette-open",
            "Command palette, empty query (all groups)",
            with(base(), |a| {
                let _ = a.open_palette();
            }),
        ),
        (
            "palette-fuzzy",
            "Command palette, fuzzy query with highlights",
            with(base(), |a| {
                let _ = a.open_palette();
                let _ = a.update(Message::PaletteQuery("cal".into()));
                a.palette_sel = 1;
            }),
        ),
        (
            "palette-none",
            "Command palette, no matches",
            with(base(), |a| {
                let _ = a.open_palette();
                let _ = a.update(Message::PaletteQuery("qqzx".into()));
            }),
        ),
        (
            "ai-sheet-streaming",
            "Let AI fix it, draft reply streaming in",
            with(base(), |a| {
                a.page = Page::Ongoing;
                let _ = a.select(Sel::Mail(0));
                let _ = a.open_ai(Some(Sel::Mail(0)));
                let _ = a.update(Message::AiSubmit);
                let seq = a.ai_seq;
                let cut = DRAFT
                    .char_indices()
                    .nth(190)
                    .map_or(DRAFT.len(), |(i, _)| i);
                let _ = a.update(Message::AiEvent(seq, AiEvent::Partial(DRAFT[..cut].into())));
            }),
        ),
        (
            "ai-panel-pending",
            "AI panel: the ask went to the agent, waiting for the answer",
            with(base(), |a| {
                a.agent_name = Some("Master Chief".into());
                a.page = Page::Ongoing;
                let _ = a.open_ai(Some(Sel::Pr(0)));
                let _ = a.update(Message::AiSuggest(0));
                let _ = a.update(Message::AiSubmit);
            }),
        ),
        (
            "ai-sheet-plan",
            "Let AI fix it, summary and proposed actions",
            with(base(), |a| {
                let _ = a.open_ai(None);
                let _ = a.update(Message::AiSuggest(0));
                let _ = a.update(Message::AiSubmit);
                answer_ask(a, &plan());
            }),
        ),
        (
            "update-downloading",
            "Update pill: downloading",
            with(base(), |a| {
                a.update = daily_updater::UpdateState::Downloading {
                    version: "0.2.1".parse().expect("version"),
                };
            }),
        ),
        (
            "update-rolled-back",
            "Update pill: rolled back",
            with(base(), |a| {
                a.update = daily_updater::UpdateState::RolledBack {
                    from: "0.2.1".parse().expect("version"),
                    to: "0.2.0".parse().expect("version"),
                };
            }),
        ),
        (
            "update-ready",
            "Update pill: ready, restart",
            with(base(), |a| a.update = ready("0.2.1")),
        ),
    ]
}

// --- Layout sweep: long text at several window sizes --------------------------------

/// Demo data with the longest realistic strings: repo names, titles, authors,
/// labels. Fabricated.
pub fn long_snapshot() -> Snapshot {
    let mut s = demo::snapshot();
    let repos = [
        "northwind-platform-engineering/customer-data-ingestion-pipeline",
        "acme-internal-tooling/infrastructure-as-code-terraform-modules",
    ];
    for (n, p) in s.pull_requests.iter_mut().enumerate() {
        p.repo = repos[n % 2].to_owned();
        p.id = format!("{}#{}", p.repo, p.number);
        p.title = format!(
            "{} &amp; make the retry/backoff policy configurable per &lt;tenant&gt; with sane defaults",
            p.title
        );
        p.author = format!("{}-with-a-very-long-handle", p.author);
    }
    for (n, x) in s.issues.iter_mut().enumerate() {
        x.repo = repos[n % 2].to_owned();
        x.id = format!("{}#{}", x.repo, x.number);
        x.title = format!(
            "{}: it&#39;s reproducible on large mailboxes after the overnight sync window",
            x.title
        );
        x.labels = vec![
            "bug".into(),
            "needs-investigation-from-platform-team".into(),
            "p1".into(),
        ];
    }
    s
}

fn long_screens() -> Vec<(&'static str, App)> {
    let base = || demo_app(long_snapshot());
    vec![
        ("fix-pending", fix_app(true, None)),
        ("fix-proposal", fix_app(true, Some(0))),
        ("fix-running-done", fix_app(true, Some(1))),
        (
            "ai-sheet-plan",
            with(base(), |a| {
                a.page = Page::Ongoing;
                let _ = a.open_ai(Some(Sel::Pr(0)));
                let _ = a.update(Message::AiSubmit);
                answer_ask(a, &plan());
            }),
        ),
        (
            "update-rolled-back",
            with(base(), |a| {
                a.update = daily_updater::UpdateState::Failed {
                    message: "signature check failed for Daily-0.2.1-macos-arm64.zip: \
                              the detached signature does not match the release key"
                        .into(),
                };
            }),
        ),
    ]
}

pub const SIZES: [(f32, f32); 4] = [
    (900.0, 600.0),
    (1100.0, 700.0),
    (1440.0, 900.0),
    (1920.0, 1080.0),
];

/// `SNAP_DIR/sizes/<W>x<H>/<screen>.png` for every long-text screen and size.
#[test]
#[ignore = "renders PNGs; run through scripts/snap.sh"]
fn snap_ui3_sizes() {
    use std::path::PathBuf;
    // Relative to the workspace root (cargo runs tests in the crate dir).
    let root = std::env::var("SNAP_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../snap"))
        .join("sizes");
    let only = std::env::var("SNAP_ONLY").ok();
    for (w, h) in SIZES {
        let dir = root.join(format!("{w}x{h}"));
        std::fs::create_dir_all(&dir).expect("dir");
        for (name, app) in long_screens() {
            if only
                .as_deref()
                .is_some_and(|o| !o.split(',').any(|x| x == name))
            {
                continue;
            }
            let mut sim =
                iced_test::Simulator::with_size(super::snap::settings(), (w, h), view(&app));
            let shot = sim.snapshot(&theme::theme()).expect("snapshot");
            // iced_test writes `<stem>-<renderer>.png` only when absent: use a fresh temp dir.
            let tmp = dir.join(format!(".tmp-{name}"));
            let _ = std::fs::remove_dir_all(&tmp);
            std::fs::create_dir_all(&tmp).expect("tmp");
            shot.matches_image(tmp.join("shot.png")).expect("png");
            let written = std::fs::read_dir(&tmp)
                .expect("tmp")
                .flatten()
                .map(|e| e.path())
                .next()
                .expect("png written");
            let out = dir.join(format!("{name}.png"));
            std::fs::rename(&written, &out).expect("rename");
            let _ = std::fs::remove_dir_all(&tmp);
            println!("snap: {}", out.display());
        }
    }
}

/// Motion polish (v0.5.1) frame sequences (`scripts/snap.sh --frames`).
pub fn animations() -> Vec<super::snap::Anim> {
    use super::snap::at;
    vec![
        (
            "aura",
            "v0.10.3: rarity aura over time (legendary working + epic + rare): a steady halo, only the working one breathes; render with SNAP_FRAMES_MS=$(seq -s, 0 400 3200)",
            |t| {
                at(demo_app(demo::snapshot()), t, |a, _| {
                    rarity_four(a);
                    let mi = a
                        .snap
                        .matters
                        .iter()
                        .position(|m| m.rarity == daily_core::matters::Rarity::Legendary)
                        .unwrap_or(0);
                    let _ = a.update(Message::DoIt(mi as u32, None));
                    a.close_modal();
                    super::snap::draw_once(a);
                })
            },
        ),
        (
            "aura-quest",
            "v0.10.6 (v0.10.7 deeper, wider, quicker): the living Quest glow (rare, epic, legendary, idle; common cards that need you a faint ember): the bloom breathes and swells and soft lobes swell and drift along each frame, every card on its own phase; time runs 10x here (900 ms = 9 s)",
            |t| {
                at(demo_app(demo::snapshot()), t, |a, t0| {
                    a.look = crate::theme::Kind::Quest;
                    rarity_four(a);
                    // 10x: the glow is slow; frames 0..900 ms show 9 s of it.
                    a.clock.boot = t0 - std::time::Duration::from_secs(30) - t * 9;
                })
            },
        ),
        (
            "aura-detail",
            "v0.8.4 (v0.10.3): the full-page matter view of a working legendary matter: its panel wears the steady halo and breathes",
            |t| {
                at(demo_app(demo::snapshot()), t, |a, t0| {
                    rarity_four(a);
                    let mi = a
                        .snap
                        .matters
                        .iter()
                        .position(|m| m.rarity == daily_core::matters::Rarity::Legendary)
                        .unwrap_or(0);
                    let _ = a.update(Message::DoIt(mi as u32, None));
                    a.close_modal();
                    let _ = a.update(Message::OpenMatter(mi as u32));
                    // Already slid in: the aura is what moves.
                    a.matter_since = t0 - std::time::Duration::from_secs(5);
                    super::snap::draw_once(a);
                })
            },
        ),
        (
            "matter-detail-open",
            "Matter detail opens: slides in from the right (spring, ~260 ms)",
            |t| {
                at(demo_app(demo::snapshot()), t, |a, t0| {
                    let _ = a.update(Message::OpenMatter(0));
                    a.matter_since = t0;
                })
            },
        ),
        (
            "card-reorder",
            "A push: one card leaves (fades out in place, 0-200 ms), then the rest glide from where they were drawn and a new one fades in",
            |t| {
                at(demo_app(demo::snapshot()), t, |a, t0| {
                    a.note_cards(t0 - std::time::Duration::from_secs(10));
                    // Drawn once in the old order: the cards' places are measured.
                    a.drawn = true;
                    super::snap::draw_once(a);
                    // The agent pushes: the second card jumps to the top and a
                    // new matter arrives.
                    let order = super::ongoing::split(a).0;
                    if order.len() >= 2 {
                        let (x, y) = (order[0] as usize, order[1] as usize);
                        let px = a.snap.matters[x].priority;
                        a.snap.matters[x].priority = a.snap.matters[y].priority + 1;
                        a.snap.matters[y].priority = px;
                    }
                    // The third card is resolved by the agent and leaves.
                    if let Some(&z) = order.get(2) {
                        a.snap.matters.remove(z as usize);
                    }
                    let mut m = matter();
                    m.id = "m-new-push".into();
                    m.title = "Lakeside depot: approve the meter swap date".into();
                    m.priority = 2;
                    m.updated_at = chrono::Utc::now() + chrono::Duration::hours(1);
                    a.snap.matters.push(m);
                    a.rebuild();
                    a.note_cards(t0);
                })
            },
        ),
        (
            "action-status",
            "An approved reply: approved (0 ms) -> sending (300 ms) -> sent (600 ms), progress fills, check pops",
            |t| {
                at(fix_app(false, Some(0)), t, |a, t0| {
                    use super::fix::ActionStatus as S;
                    a.fixes.list[0].since = t0 - std::time::Duration::from_secs(20);
                    let rid = a.fixes.list[0].request_id.clone();
                    let ms = |n: u64| t0 + std::time::Duration::from_millis(n);
                    let (st, prev, at_) = if t.as_millis() >= 600 {
                        (S::Sent, S::Sending, ms(600))
                    } else if t.as_millis() >= 300 {
                        (S::Sending, S::Approved, ms(300))
                    } else {
                        (S::Approved, S::Proposed, t0)
                    };
                    if let super::fix::State::Proposal { actions, .. } = &mut a.fixes.list[0].state
                    {
                        actions[1].status = st;
                        if st == S::Sent {
                            actions[1].link = Some("https://example.invalid/mail/thread/7".into());
                        }
                    }
                    a.fixes.status_since.insert((rid, "a2".into()), (prev, at_));
                })
            },
        ),
        (
            "sync-now",
            "Sync now finishes: Syncing… spinner -> the check pops -> 'Synced just now'",
            |t| {
                at(demo_app(demo::snapshot()), t, |a, t0| {
                    let _ = a.update(Message::SyncNow);
                    a.sync_now.started = Some(t0 - std::time::Duration::from_secs(150));
                    let id = a.sync_now.request_id.clone().unwrap_or_default();
                    for e in &mut a.tray.list {
                        e.since = t0 - std::time::Duration::from_secs(150);
                    }
                    // The done result lands at 160 ms.
                    if t >= std::time::Duration::from_millis(160) {
                        a.tray.set_state(&id, super::tray::State::Done);
                        a.sync_now.finished = Some(t0 + std::time::Duration::from_millis(160));
                    }
                })
            },
        ),
        (
            "tray-slide-in",
            "A new request slides into the open Activity tray",
            |t| {
                at(tray_app(false, true), t, |a, t0| {
                    let _ = a.update(Message::SyncNow);
                    if let Some(e) = a.tray.list.last_mut() {
                        e.since = t0;
                    }
                })
            },
        ),
        (
            "act-close",
            "v0.10.4: the Act drawer closes: it slides out with its conversation and dock",
            |t| {
                at(demo_app(demo::snapshot()), t, |a, t0| {
                    a.agent_missing = false;
                    a.drawn = true;
                    let _ = a.update(Message::ActFor(super::FixSubject::Matter(1)));
                    a.close_modal();
                    if let Some(c) = a.closing.as_mut() {
                        c.since = t0;
                    }
                })
            },
        ),
        (
            "panel-over-motion",
            "v0.8.0: the open Activity tray stays on top while a step ticks on home and a row slides in",
            |t| {
                at(tray_app(false, true), t, |a, t0| {
                    let si = a.snap.matters[0]
                        .next_steps
                        .iter()
                        .position(|s| !s.done)
                        .unwrap_or(0);
                    let _ = a.update(Message::StepToggle(0, si as u32));
                    for v in a.step_since.values_mut() {
                        *v = t0;
                    }
                    let _ = a.update(Message::SyncNow);
                    if let Some(e) = a.tray.list.last_mut() {
                        e.since = t0;
                    }
                })
            },
        ),
        (
            "step-tick",
            "Next step ticked: the check pops, the strike-through draws across",
            |t| {
                at(demo_app(demo::snapshot()), t, |a, t0| {
                    let _ = a.update(Message::OpenMatter(0));
                    a.matter_since = t0 - std::time::Duration::from_secs(5);
                    let si = a.snap.matters[0]
                        .next_steps
                        .iter()
                        .position(|s| !s.done)
                        .unwrap_or(0);
                    let _ = a.update(Message::StepToggle(0, si as u32));
                    for v in a.step_since.values_mut() {
                        *v = t0;
                    }
                })
            },
        ),
    ]
}

/// Hover / press fixtures (v0.5.2 calm): a real cursor in the simulator,
/// held long enough for any hover easing to settle, then drawn.
/// `SNAP_DIR/hover-card.png`, `hover-button.png`, `hover-row.png`,
/// `press-button.png`.
#[test]
#[ignore = "renders PNGs; run through scripts/snap.sh --hover"]
fn snap_hover() {
    use iced::mouse;
    use std::path::PathBuf;
    let dir = std::env::var("SNAP_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../snap"));
    std::fs::create_dir_all(&dir).expect("dir");
    // (file, app, texts to aim at (the first found wins), press too)
    let shots: Vec<(&str, App, &[&str], bool)> = vec![
        (
            "hover-card",
            demo_app(demo::snapshot()),
            &["Northwind pilot contract: final redlines"],
            false,
        ),
        (
            "hover-button",
            demo_app(demo::snapshot()),
            &["Do it for me"],
            false,
        ),
        (
            "hover-row",
            tray_app(false, true),
            &["Drafting the mail to Westbrook Grid...", "Running"],
            false,
        ),
        (
            "press-button",
            demo_app(demo::snapshot()),
            &["Do it for me"],
            true,
        ),
    ];
    for (name, app, aims, press) in shots {
        let mut sim =
            iced_test::Simulator::with_size(super::snap::settings(), super::snap::SIZE, view(&app));
        let Some(at) = aims
            .iter()
            .find_map(|t| sim.find(*t).ok())
            .map(|t| t.bounds().center())
        else {
            println!("snap: {name}: nothing to aim at, skipped");
            continue;
        };
        sim.point_at(at);
        let _ = sim.simulate([iced::Event::Mouse(mouse::Event::CursorMoved {
            position: at,
        })]);
        if press {
            let _ = sim.simulate([iced::Event::Mouse(mouse::Event::ButtonPressed(
                mouse::Button::Left,
            ))]);
        }
        // Let any hover easing finish, then let widgets take their status.
        std::thread::sleep(std::time::Duration::from_millis(250));
        let _ = sim.simulate([iced::Event::Window(iced::window::Event::RedrawRequested(
            std::time::Instant::now(),
        ))]);
        let shot = sim.snapshot(&theme::theme()).expect("snapshot");
        let tmp = dir.join(format!(".tmp-{name}"));
        let _ = std::fs::remove_dir_all(&tmp);
        std::fs::create_dir_all(&tmp).expect("tmp");
        shot.matches_image(tmp.join("shot.png")).expect("png");
        let written = std::fs::read_dir(&tmp)
            .expect("tmp")
            .flatten()
            .map(|e| e.path())
            .find(|p| p.extension().is_some_and(|x| x == "png"))
            .expect("png written");
        let out = dir.join(format!("{name}.png"));
        std::fs::rename(&written, &out).expect("rename");
        let _ = std::fs::remove_dir_all(&tmp);
        println!(
            "snap: {} (cursor at {:.0},{:.0})",
            out.display(),
            at.x,
            at.y
        );
    }
}
