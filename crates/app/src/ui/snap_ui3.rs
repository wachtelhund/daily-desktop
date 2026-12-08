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

pub fn screens() -> Vec<(&'static str, &'static str, App)> {
    let ready = |v: &str| daily_updater::UpdateState::Ready {
        version: v.parse().expect("version"),
    };
    vec![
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
            "ai-sheet-working",
            "Let AI fix it, waiting for the first words (skeleton)",
            with(base(), |a| {
                let _ = a.open_ai(None);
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
                let seq = a.ai_seq;
                let _ = a.update(Message::AiEvent(seq, AiEvent::Plan(plan())));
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
