//! Snap states for the GitHub page, command palette, AI sheet and update
//! pill (owner: daily-ui3). Chained into `snap::screens()`.

use super::snap::demo_app;
use super::*;
use crate::jobs::AiEvent;
use daily_ai::{ActionKind, ActionPlan, ProposedAction};
use daily_core::{SourceKind, SourceState};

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
fn type_into(a: &mut App, t: &str) {
    use iced::widget::text_editor::{Action, Edit};
    for ch in t.chars() {
        let _ = a.update(Message::Fix(super::fix::Msg::ComposeAction(Action::Edit(
            Edit::Insert(ch),
        ))));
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
pub fn arc_items(long: bool) -> Vec<super::arc::ArcItem> {
    use super::arc::{ArcItem, ArcKind, parse_due};
    let it = |id: &str,
              kind: ArcKind,
              name: &str,
              status: &str,
              phase: Option<&str>,
              next: Option<&str>,
              due: Option<&str>,
              owner: Option<&str>,
              site: Option<&str>| ArcItem {
        id: id.into(),
        kind,
        name: name.into(),
        status: Some(status.into()),
        phase: phase.map(Into::into),
        next_step: next.map(Into::into),
        due: due.and_then(parse_due).map(|d| d.0),
        due_all_day: true,
        owner: owner.map(Into::into),
        site: site.map(Into::into),
        updated_at: None,
        url: format!("https://arc.example.invalid/items/{id}"),
    };
    let mut v = vec![
        it(
            "p-101",
            ArcKind::Project,
            "Northwind battery pilot",
            "Active",
            Some("Installation"),
            Some("Confirm inverter delivery window"),
            Some("2026-12-10"),
            Some("Maya Chen"),
            Some("Northwind HQ, Gothenburg"),
        ),
        it(
            "p-102",
            ArcKind::Project,
            "Harbor Street solar retrofit",
            "Blocked",
            Some("Permits"),
            Some("Answer the grid operator&#39;s questions"),
            Some("2026-12-04"),
            Some("Jonas Berg"),
            Some("Harbor Street 12"),
        ),
        it(
            "p-103",
            ArcKind::Project,
            "Fleet charging rollout",
            "Active",
            Some("Design"),
            Some("Pick charger vendor"),
            Some("2026-12-18"),
            Some("Sofia Lind"),
            None,
        ),
        it(
            "p-104",
            ArcKind::Project,
            "Q1 demand-response program",
            "Planned",
            Some("Proposal"),
            Some("Draft budget &amp; timeline"),
            Some("2027-01-15"),
            Some("Alex Park"),
            None,
        ),
        it(
            "p-099",
            ArcKind::Project,
            "Pilot data export",
            "Done",
            Some("Closed"),
            None,
            Some("2026-11-20"),
            Some("Tom Lindqvist"),
            None,
        ),
        it(
            "s-201",
            ArcKind::Site,
            "Northwind HQ",
            "Online",
            Some("Monitoring"),
            Some("Firmware update scheduled"),
            Some("2026-12-14"),
            Some("Ops"),
            Some("Gothenburg"),
        ),
        it(
            "s-202",
            ArcKind::Site,
            "Harbor Street 12",
            "Fault",
            Some("Inverter offline"),
            Some("Send technician"),
            Some("2026-12-08"),
            Some("Ops"),
            Some("Malmo"),
        ),
        it(
            "s-203",
            ArcKind::Site,
            "Lakeside depot",
            "Online",
            Some("Monitoring"),
            None,
            None,
            Some("Ops"),
            Some("Lakeside"),
        ),
    ];
    if long {
        for a in &mut v {
            a.name = format!(
                "{} &ndash; extended scope with the second building and the parking garage",
                a.name
            );
            if let Some(n) = &mut a.next_step {
                n.push_str(
                    " and loop in the electrical contractor before the site visit on Thursday",
                );
            }
            a.owner = a
                .owner
                .take()
                .map(|o| format!("{o} (programme lead, energy services)"));
            a.phase = a
                .phase
                .take()
                .map(|p| format!("{p} / waiting on third-party approval"));
        }
    }
    v
}

/// Fabricated fix proposal. `stage` 0 = all proposed, 1 = done / sent /
/// failed, 2 = running / sending / proposed.
fn fix_update(rid: &str, long: bool, stage: u8) -> super::fix::Update {
    use super::fix::{Action, ActionStatus as S, ActionType as T, Update};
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
            kind: T::StartAgents,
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
        },
        Action {
            action_id: "a2".into(),
            kind: T::ReplyMail,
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
        },
        Action {
            action_id: "a3".into(),
            kind: T::ArcNote,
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
        },
    ];
    if stage == 0 && !long {
        a.truncate(3);
    }
    Update {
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
/// an Act on an Arc site still running, an answered question, and
/// (with `needs_you`) a Fix whose proposal waits for approval.
fn tray_app(needs_you: bool, open: bool) -> App {
    use daily_core::{AgentKind as K, ResultStatus as R};
    let mut a = base();
    a.agent_name = Some("Master Chief".into());
    a.snap.arc = arc_items(false);
    a.page = Page::Arc;
    // 1. Ask a question, close the panel, the answer lands later.
    let _ = a.open_ai(None);
    let _ = a.update(Message::AiSuggest(1));
    let _ = a.update(Message::AiSubmit);
    a.close_modal();
    // 2. Act on an Arc site, close the panel at once.
    let _ = a.update(Message::ActFor(super::FixSubject::Arc(5)));
    type_into(
        &mut a,
        "Add a note that the inverter firmware update is moved to Monday",
    );
    let _ = a.update(Message::Fix(super::fix::Msg::ComposeSend));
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
        Some("Opening the site in Arc…"),
        None,
    );
    if needs_you {
        let _ = a.update(Message::FixFor(super::FixSubject::Item(Sel::Pr(0))));
        a.close_modal();
        let rid = a
            .fixes
            .list
            .last()
            .map(|f| f.request_id.clone())
            .unwrap_or_default();
        a.fixes.apply(fix_update(&rid, false, 0));
        let mut r = daily_core::AgentResult {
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
        let _ = a.update(Message::FixFor(super::FixSubject::Arc(1)));
        a.close_modal();
        let fid = a
            .tray
            .list
            .last()
            .map(|e| e.request_id.clone())
            .unwrap_or_default();
        let mut f = daily_core::AgentResult {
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
        id: "m-harbor-grid".into(),
        title: "Harbor Street battery: grid connection".into(),
        status: "Waiting on the grid operator to confirm the meter swap date".into(),
        state: MatterState::Waiting,
        priority: 1,
        phase: Some("Grid connection".into()),
        progress_permille: Some(600),
        blocking: None,
        waiting_on: Some("Grid operator".into()),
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
    }
}

/// The app with a fix for PR 0 at `stage` (None = still pending).
/// A fix whose proposed reply dd-link's dedupe guard blocked (you sent the
/// latest mail in the thread): "Already replied", dimmed, no Approve & send.
pub fn replied_app() -> App {
    let mut a = base();
    a.page = Page::Mail;
    a.agent_name = Some("Master Chief".into());
    let _ = a.update(Message::FixFor(super::FixSubject::Item(Sel::Mail(0))));
    let rid = a.fixes.list[0].request_id.clone();
    let mut u = fix_update(&rid, false, 0);
    for x in &mut u.actions {
        if x.kind.replies() {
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
    a.page = Page::Github;
    a.agent_name = Some("Master Chief".into());
    let _ = a.update(Message::FixFor(super::FixSubject::Item(Sel::Pr(0))));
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
            "topbar-sync-now",
            "Top bar: Sync now next to the sync indicator",
            with(base(), |a| a.page = Page::Overview),
        ),
        (
            "topbar-sync-running",
            "Sync now pressed: Syncing\u{2026} in the top bar, the tray pill counts it",
            with(base(), |a| {
                a.page = Page::Overview;
                let _ = a.update(Message::SyncNow);
                for e in &mut a.tray.list {
                    e.since -= std::time::Duration::from_secs(12);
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
                a.page = Page::Github;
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
                a.page = Page::Github;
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
                let _ = a.update(Message::Fix(super::fix::Msg::Edit(0, 1)));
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
            "arc",
            "Arc: projects and sites grouped by kind and status",
            with(base(), |a| {
                a.page = Page::Arc;
                a.snap.arc = arc_items(false);
            }),
        ),
        (
            "arc-long",
            "Arc with very long names, steps and owners",
            with(base(), |a| {
                a.page = Page::Arc;
                a.snap.arc = arc_items(true);
            }),
        ),
        (
            "arc-empty",
            "Arc before the agent pushed anything",
            with(base(), |a| a.page = Page::Arc),
        ),
        (
            "github-mine",
            "GitHub, My PRs tab, failing PR selected",
            with(base(), |a| {
                a.page = Page::Github;
                let _ = a.select(Sel::Pr(4));
            }),
        ),
        (
            "github-issues",
            "GitHub, Issues tab, issue selected",
            with(base(), |a| {
                a.page = Page::Github;
                let _ = a.select(Sel::Issue(0));
            }),
        ),
        (
            "github-empty",
            "GitHub, no reviews waiting (designed empty state)",
            with(base(), |a| {
                a.page = Page::Github;
                a.snap
                    .pull_requests
                    .retain(|p| p.role == daily_core::PrRole::Authored);
                a.rebuild();
            }),
        ),
        (
            "github-setup",
            "GitHub, gh not signed in (error state)",
            with(base(), |a| {
                a.page = Page::Github;
                a.snap.pull_requests.clear();
                a.snap.issues.clear();
                for s in &mut a.snap.sources {
                    if s.kind == SourceKind::Github {
                        s.state = SourceState::SetupNeeded {
                            tool: "gh".into(),
                            hint: "Run gh auth login".into(),
                        };
                    }
                }
                a.rebuild();
            }),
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
                a.page = Page::Mail;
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
                a.page = Page::Github;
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
            "arc-long",
            with(base(), |a| {
                a.page = Page::Arc;
                a.snap.arc = arc_items(true);
            }),
        ),
        (
            "github-review",
            with(base(), |a| {
                a.page = Page::Github;
                let _ = a.select(Sel::Pr(0));
            }),
        ),
        (
            "github-mine",
            with(base(), |a| {
                a.page = Page::Github;
                let _ = a.select(Sel::Pr(5));
            }),
        ),
        (
            "github-issues",
            with(base(), |a| {
                a.page = Page::Github;
                let _ = a.select(Sel::Issue(0));
            }),
        ),
        (
            "ai-sheet-plan",
            with(base(), |a| {
                a.page = Page::Calendar;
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
