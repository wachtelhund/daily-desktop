//! GitHub sync task. Owner: dd-gh (`gh` CLI lives in `crates/github`).
//!
//! One `gh api graphql` call per run (PRs, review requests, assigned issues,
//! CI state). Unchanged results are not re-written or re-emitted. A missing or
//! signed-out `gh` fails with `Error::SetupNeeded { tool: "gh", hint }`, which the
//! scheduler stores as the source's status, so `daily status` shows it to the
//! agent; the cached PRs and issues stay on screen.

use super::{Ctx, SyncTask};
use daily_core::{GithubSource, Result, SourceKind, SyncEvent};
use daily_github::GhCli;
use std::time::Duration;

enum Source {
    Gh(GhCli),
    Fixture(daily_github::FixtureGithub),
}

struct GithubTask {
    source: Source,
}

pub fn task(fixtures: bool) -> Box<dyn SyncTask> {
    Box::new(GithubTask {
        source: if fixtures {
            Source::Fixture(daily_github::FixtureGithub)
        } else {
            Source::Gh(GhCli::default())
        },
    })
}

impl SyncTask for GithubTask {
    fn kind(&self) -> SourceKind {
        SourceKind::Github
    }

    fn interval(&self) -> Duration {
        Duration::from_secs(300)
    }

    fn run(&mut self, ctx: &mut Ctx<'_>) -> Result<u32> {
        let (prs, issues) = match &self.source {
            Source::Gh(gh) => {
                let (o, changed) = gh.refresh_if_changed()?;
                let n = (o.prs.len() + o.issues.len()) as u32;
                if !changed {
                    // Same as the last run: store and UI already have it.
                    return Ok(n);
                }
                (o.pull_requests(), o.issues.clone())
            }
            Source::Fixture(f) => (f.pull_requests()?, f.issues()?),
        };
        // Full results: replace, so closed/merged items disappear.
        ctx.store.put_pull_requests(&prs)?;
        ctx.store.put_issues(&issues)?;
        let n = (prs.len() + issues.len()) as u32;
        (ctx.emit)(SyncEvent::PullRequests(prs));
        (ctx.emit)(SyncEvent::Issues(issues));
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runtime::set_source;
    use crate::runtime::sync::{SyncRequest, run_pass};
    use daily_core::{CiState, Error, SourceState, SourceStatus};
    use daily_github::runner::GhRunner;
    use daily_store::Store;
    use std::cell::RefCell;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Fake `gh`: canned GraphQL JSON, or a failure, never a real process.
    struct FakeGh {
        reply: fn() -> Result<Vec<u8>>,
        calls: Arc<AtomicUsize>,
    }

    impl GhRunner for FakeGh {
        fn run(&self, args: &[&str]) -> Result<Vec<u8>> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            assert_eq!(&args[..2], ["api", "graphql"], "one graphql call");
            (self.reply)()
        }
    }

    fn ok() -> Result<Vec<u8>> {
        Ok(daily_github::testdata::OVERVIEW.as_bytes().to_vec())
    }

    fn signed_out() -> Result<Vec<u8>> {
        Err(Error::SetupNeeded {
            tool: "gh".into(),
            hint: "gh is not signed in: the user runs `gh auth login`".into(),
        })
    }

    fn fake(reply: fn() -> Result<Vec<u8>>) -> (Vec<Box<dyn SyncTask>>, Arc<AtomicUsize>) {
        let calls = Arc::new(AtomicUsize::new(0));
        let gh = GhCli::with_runner(FakeGh {
            reply,
            calls: Arc::clone(&calls),
        });
        let task: Box<dyn SyncTask> = Box::new(GithubTask {
            source: Source::Gh(gh),
        });
        (vec![task], calls)
    }

    fn enabled_store() -> Store {
        let store = Store::open_in_memory().unwrap();
        set_source(&store, SourceKind::Github, true).unwrap();
        store
    }

    fn status(store: &Store) -> SourceStatus {
        store
            .source_statuses()
            .unwrap()
            .into_iter()
            .find(|s| s.kind == SourceKind::Github)
            .unwrap()
    }

    #[test]
    fn real_task_persists_then_emits_and_skips_unchanged() {
        let mut store = enabled_store();
        let (mut tasks, calls) = fake(ok);
        let events = RefCell::new(Vec::new());
        let emit = |e| events.borrow_mut().push(e);

        run_pass(&mut store, &mut tasks, SyncRequest::All, &emit).unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 1, "one gh call per sync");
        assert_eq!(
            store.count(daily_store::Collection::PullRequests).unwrap(),
            4
        );
        assert_eq!(store.count(daily_store::Collection::Issues).unwrap(), 2);
        let st = status(&store);
        assert_eq!(st.state, SourceState::Ok);
        assert_eq!(st.item_count, 6);
        let data_events = |ev: &[SyncEvent]| {
            ev.iter()
                .filter(|e| matches!(e, SyncEvent::PullRequests(_) | SyncEvent::Issues(_)))
                .count()
        };
        assert_eq!(data_events(&events.borrow()), 2);
        let ci_failing = events.borrow().iter().any(|e| match e {
            SyncEvent::PullRequests(v) => v.iter().any(|p| p.ci == CiState::Failing),
            _ => false,
        });
        assert!(ci_failing, "CI state reaches the UI");

        // Second run: same data -> no re-write, no re-emit, status still Ok.
        events.borrow_mut().clear();
        run_pass(&mut store, &mut tasks, SyncRequest::All, &emit).unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        assert_eq!(data_events(&events.borrow()), 0);
        assert_eq!(status(&store).state, SourceState::Ok);
        assert_eq!(status(&store).item_count, 6);
    }

    #[test]
    fn signed_out_gh_becomes_status_and_keeps_cache() {
        let mut store = enabled_store();
        store
            .put_pull_requests(&daily_core::fixtures::pull_requests())
            .unwrap();
        let (mut tasks, _) = fake(signed_out);
        run_pass(&mut store, &mut tasks, SyncRequest::All, &|_| {}).unwrap();
        match status(&store).state {
            SourceState::SetupNeeded { tool, hint } => {
                assert_eq!(tool, "gh");
                assert!(hint.contains("gh auth login"), "{hint}")
            }
            other => panic!("unexpected state {other:?}"),
        }
        assert_eq!(
            store.count(daily_store::Collection::PullRequests).unwrap(),
            daily_core::fixtures::pull_requests().len(),
            "cached PRs survive the failure"
        );
    }

    #[test]
    fn disabled_source_never_calls_gh() {
        let mut store = Store::open_in_memory().unwrap();
        let (mut tasks, calls) = fake(ok);
        run_pass(&mut store, &mut tasks, SyncRequest::All, &|_| {}).unwrap();
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }
}
