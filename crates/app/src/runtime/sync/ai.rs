//! AI task: prioritises mail and writes the brief. Owner: dd-ai (`claude -p`
//! lives in `crates/ai`).
//!
//! Runs only when its inputs changed (mail, events, PRs, issues), so an idle
//! day costs no `claude` calls. It learns about changes from the store's
//! [`Changes`] hub; its own writes (insights, brief) do not re-trigger it.

use super::{Ctx, SyncTask};
use chrono::Utc;
use daily_core::{AiContext, AiEngine, Result, SourceKind, SyncEvent};
use daily_store::{Change, Changes, Collection};
use std::sync::mpsc::Receiver;
use std::time::Duration;

/// Mail sent to prioritisation per run.
pub const PRIORITIZE_MAX: usize = 20;

struct AiTask {
    engine: Box<dyn AiEngine>,
    changes: Option<Receiver<Change>>,
    dirty: bool,
}

pub fn task(fixtures: bool, changes: Option<&Changes>) -> Box<dyn SyncTask> {
    let engine: Box<dyn AiEngine> = if fixtures {
        Box::new(daily_ai::FixtureAi)
    } else {
        Box::new(daily_ai::ClaudeCli::default())
    };
    Box::new(AiTask {
        engine,
        changes: changes.map(Changes::subscribe),
        dirty: true,
    })
}

impl SyncTask for AiTask {
    fn kind(&self) -> SourceKind {
        SourceKind::Ai
    }

    /// Checked often; `wants_run` makes most checks free.
    fn interval(&self) -> Duration {
        Duration::from_secs(60)
    }

    fn wants_run(&mut self) -> bool {
        if let Some(rx) = &self.changes {
            for c in rx.try_iter() {
                if let Change::Items { collection, .. } = c
                    && matches!(
                        collection,
                        Collection::Mail
                            | Collection::Events
                            | Collection::PullRequests
                            | Collection::Issues
                    )
                {
                    self.dirty = true;
                }
            }
        }
        self.dirty
    }

    fn run(&mut self, ctx: &mut Ctx<'_>) -> Result<u32> {
        self.dirty = false;
        let snap = ctx.store.load_snapshot()?;
        let todo: Vec<_> = snap
            .mail
            .iter()
            .filter(|m| m.needs_reply)
            .take(PRIORITIZE_MAX)
            .cloned()
            .collect();
        let insights = self.engine.prioritize(&todo)?;
        ctx.store.put_insights(&insights)?;
        let n = insights.len() as u32;
        (ctx.emit)(SyncEvent::Insights(insights));
        let brief = self.engine.brief(&AiContext {
            mail: &snap.mail,
            events: &snap.events,
            pull_requests: &snap.pull_requests,
            issues: &snap.issues,
            now: Some(Utc::now()),
        })?;
        ctx.store.put_brief(&brief)?;
        (ctx.emit)(SyncEvent::Brief(brief));
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reruns_only_after_input_changes() {
        let hub = Changes::new();
        let mut t = task(true, Some(&hub));
        assert!(t.wants_run(), "dirty at start");
        let mut store = daily_store::Store::open_in_memory()
            .unwrap()
            .with_changes(hub.clone());
        t.run(&mut Ctx {
            store: &mut store,
            emit: &|_| {},
        })
        .unwrap();
        assert!(
            !t.wants_run(),
            "own writes (insights/brief) do not re-trigger"
        );
        store.put_mail(&daily_core::fixtures::mail()).unwrap();
        assert!(t.wants_run(), "new mail triggers a run");
    }
}
