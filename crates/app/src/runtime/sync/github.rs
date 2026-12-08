//! GitHub sync task. Owner: dd-gh (`gh` CLI lives in `crates/github`).

use super::{Ctx, SyncTask};
use daily_core::{GithubSource, Result, SourceKind, SyncEvent};
use std::time::Duration;

struct GithubTask {
    source: Box<dyn GithubSource>,
}

pub fn task(fixtures: bool) -> Box<dyn SyncTask> {
    let source: Box<dyn GithubSource> = if fixtures {
        Box::new(daily_github::FixtureGithub)
    } else {
        Box::new(daily_github::GhCli::default())
    };
    Box::new(GithubTask { source })
}

impl SyncTask for GithubTask {
    fn kind(&self) -> SourceKind {
        SourceKind::Github
    }

    fn interval(&self) -> Duration {
        Duration::from_secs(300)
    }

    fn run(&mut self, ctx: &mut Ctx<'_>) -> Result<u32> {
        let prs = self.source.pull_requests()?;
        let issues = self.source.issues()?;
        ctx.store.put_pull_requests(&prs)?;
        ctx.store.put_issues(&issues)?;
        let n = (prs.len() + issues.len()) as u32;
        (ctx.emit)(SyncEvent::PullRequests(prs));
        (ctx.emit)(SyncEvent::Issues(issues));
        Ok(n)
    }
}
