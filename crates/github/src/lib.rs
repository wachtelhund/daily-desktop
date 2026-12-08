//! GitHub source via the already-authenticated `gh` CLI.
//!
//! Daily never reads or prints a token: `gh` owns authentication. Everything
//! here is read-only (no comments, merges or pushes).
//!
//! One sync is **one** `gh api graphql` call ([`graphql::QUERY`]) returning the
//! user's open PRs, PRs awaiting the user's review, open issues assigned to the
//! user, and CI/review state per PR. If GraphQL fails for a reason other than
//! setup or a timeout, [`GhCli`] falls back to `gh search prs|issues --json`
//! (three calls, no CI state). A missing or signed-out `gh` is reported as
//! [`daily_core::Error::SetupNeeded`] with `tool: "gh"`.
//!
//! [`GithubSource::pull_requests`] fetches; [`GithubSource::issues`] reuses
//! that response while it is fresh, so a sync pass costs one call.

pub mod graphql;
pub mod runner;

use chrono::{DateTime, Utc};
use daily_core::{CiState, Error, GithubSource, Issue, PrRole, PullRequest, Result};
use runner::{GhRunner, ProcessRunner};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------
// Rich types (beyond the core `PullRequest`) for the GitHub page
// ---------------------------------------------------------------------------

/// `PullRequest.reviewDecision`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewDecision {
    Approved,
    ChangesRequested,
    ReviewRequired,
    /// No review policy, or not reported.
    None,
}

/// Check runs and commit statuses on a PR's head commit, by outcome.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckCounts {
    pub passing: u32,
    pub failing: u32,
    pub pending: u32,
}

impl CheckCounts {
    pub fn total(&self) -> u32 {
        self.passing + self.failing + self.pending
    }
}

/// A PR with the CI and review details the core type does not carry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrDetail {
    pub pr: PullRequest,
    pub review: ReviewDecision,
    pub checks: CheckCounts,
}

/// Everything one sync returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Overview {
    /// The signed-in login (empty when it came from the REST fallback).
    pub viewer: String,
    /// Authored and review-requested PRs, newest update first.
    pub prs: Vec<PrDetail>,
    /// Open issues assigned to the user, newest update first.
    pub issues: Vec<Issue>,
    /// A search had more results than one page ([`graphql::PAGE`]).
    pub truncated: bool,
    /// GraphQL errors that came with usable data (e.g. an org blocking access).
    pub partial_errors: Vec<String>,
}

impl Overview {
    pub fn pull_requests(&self) -> Vec<PullRequest> {
        self.prs.iter().map(|d| d.pr.clone()).collect()
    }

    pub fn by_repo(&self) -> Vec<RepoGroup<'_>> {
        group_by_repo(self.prs.iter().map(|d| &d.pr), &self.issues)
    }
}

/// PRs and issues of one repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoGroup<'a> {
    pub repo: &'a str,
    pub prs: Vec<&'a PullRequest>,
    pub issues: Vec<&'a Issue>,
    /// Most recent update of any item in the group.
    pub updated: DateTime<Utc>,
}

/// Group items per repository, most recently active repository first. Items
/// keep their input order inside a group.
pub fn group_by_repo<'a>(
    prs: impl IntoIterator<Item = &'a PullRequest>,
    issues: &'a [Issue],
) -> Vec<RepoGroup<'a>> {
    fn slot<'a, 'g>(
        groups: &'g mut Vec<RepoGroup<'a>>,
        repo: &'a str,
        at: DateTime<Utc>,
    ) -> &'g mut RepoGroup<'a> {
        let i = match groups.iter().position(|g| g.repo == repo) {
            Some(i) => i,
            None => {
                groups.push(RepoGroup {
                    repo,
                    prs: Vec::new(),
                    issues: Vec::new(),
                    updated: at,
                });
                groups.len() - 1
            }
        };
        let g = &mut groups[i];
        g.updated = g.updated.max(at);
        g
    }
    let mut groups: Vec<RepoGroup<'a>> = Vec::new();
    for p in prs {
        slot(&mut groups, &p.repo, p.updated).prs.push(p);
    }
    for i in issues {
        slot(&mut groups, &i.repo, i.updated).issues.push(i);
    }
    groups.sort_by(|a, b| b.updated.cmp(&a.updated).then(a.repo.cmp(b.repo)));
    groups
}

// ---------------------------------------------------------------------------
// REST fallback: `gh search prs|issues --json`
// ---------------------------------------------------------------------------

pub const PR_FIELDS: &str = "number,title,repository,author,url,isDraft,updatedAt";
pub const ISSUE_FIELDS: &str = "number,title,repository,url,labels,updatedAt";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchRepo {
    name_with_owner: String,
}

#[derive(Deserialize)]
struct SearchLogin {
    login: String,
}

#[derive(Deserialize)]
struct SearchLabel {
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchPr {
    number: u64,
    title: String,
    repository: SearchRepo,
    author: Option<SearchLogin>,
    url: String,
    #[serde(default)]
    is_draft: bool,
    updated_at: DateTime<Utc>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SearchIssue {
    number: u64,
    title: String,
    repository: SearchRepo,
    url: String,
    #[serde(default)]
    labels: Vec<SearchLabel>,
    updated_at: DateTime<Utc>,
}

/// Parse `gh search prs --json PR_FIELDS` output (no CI state).
pub fn parse_prs(json: &[u8], role: PrRole) -> Result<Vec<PullRequest>> {
    let raw: Vec<SearchPr> = serde_json::from_slice(json)?;
    Ok(raw
        .into_iter()
        .map(|p| PullRequest {
            id: format!("{}#{}", p.repository.name_with_owner, p.number),
            repo: p.repository.name_with_owner,
            number: p.number,
            title: p.title,
            author: p.author.map_or_else(|| "ghost".into(), |a| a.login),
            url: p.url,
            role: role.clone(),
            draft: p.is_draft,
            ci: CiState::None,
            updated: p.updated_at,
        })
        .collect())
}

/// Parse `gh search issues --json ISSUE_FIELDS` output.
pub fn parse_issues(json: &[u8]) -> Result<Vec<Issue>> {
    let raw: Vec<SearchIssue> = serde_json::from_slice(json)?;
    Ok(raw
        .into_iter()
        .map(|i| Issue {
            id: format!("{}#{}", i.repository.name_with_owner, i.number),
            repo: i.repository.name_with_owner,
            number: i.number,
            title: i.title,
            url: i.url,
            labels: i.labels.into_iter().map(|l| l.name).collect(),
            updated: i.updated_at,
        })
        .collect())
}

// ---------------------------------------------------------------------------
// GhCli
// ---------------------------------------------------------------------------

struct Cached {
    at: Instant,
    overview: Arc<Overview>,
}

/// The real GitHub source. Cheap to call repeatedly: results are reused for
/// [`GhCli::max_age`].
pub struct GhCli {
    runner: Box<dyn GhRunner>,
    /// How long a fetched [`Overview`] is reused by [`GhCli::overview`].
    pub max_age: Duration,
    cache: Mutex<Option<Cached>>,
}

impl Default for GhCli {
    fn default() -> Self {
        Self::with_runner(ProcessRunner::default())
    }
}

impl GhCli {
    pub fn with_runner(runner: impl GhRunner + 'static) -> Self {
        Self {
            runner: Box::new(runner),
            max_age: Duration::from_secs(60),
            cache: Mutex::new(None),
        }
    }

    /// A specific `gh` binary with a specific timeout per call.
    pub fn with_bin(bin: impl Into<String>, timeout: Duration) -> Self {
        Self::with_runner(ProcessRunner {
            bin: bin.into(),
            timeout,
        })
    }

    /// The cached overview if it is younger than `max_age`, else a fresh one.
    pub fn overview(&self) -> Result<Arc<Overview>> {
        if let Some(c) = self.lock().as_ref()
            && c.at.elapsed() < self.max_age
        {
            return Ok(Arc::clone(&c.overview));
        }
        self.refresh()
    }

    /// Always fetch, and replace the cache.
    pub fn refresh(&self) -> Result<Arc<Overview>> {
        self.refresh_if_changed().map(|(o, _)| o)
    }

    /// Fetch, and also report whether anything differs from the previous
    /// fetch, so callers can skip persisting and re-rendering unchanged data.
    pub fn refresh_if_changed(&self) -> Result<(Arc<Overview>, bool)> {
        let fresh = self.fetch()?;
        let mut cache = self.lock();
        let changed = cache.as_ref().is_none_or(|c| *c.overview != fresh);
        let overview = match cache.as_ref() {
            Some(c) if !changed => Arc::clone(&c.overview),
            _ => Arc::new(fresh),
        };
        *cache = Some(Cached {
            at: Instant::now(),
            overview: Arc::clone(&overview),
        });
        Ok((overview, changed))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<Cached>> {
        // A panic while holding the lock leaves only a stale cache behind.
        self.cache.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn fetch(&self) -> Result<Overview> {
        let args = graphql::args();
        let argv: Vec<&str> = args.iter().map(String::as_str).collect();
        let primary = self.runner.run(&argv).and_then(|out| graphql::parse(&out));
        match primary {
            Ok(o) => Ok(o),
            Err(e @ (Error::SetupNeeded { .. } | Error::Timeout(_))) => Err(e),
            // GraphQL refused (partial org errors make `gh` exit non-zero,
            // schema change, ...): the search commands still work.
            Err(e) => self.fetch_rest().map_err(|_| e),
        }
    }

    fn fetch_rest(&self) -> Result<Overview> {
        let limit = format!("--limit={}", graphql::PAGE);
        let search = |kind: &str, filter: &str, fields: &str| {
            self.runner.run(&[
                "search",
                kind,
                filter,
                "--state=open",
                &limit,
                "--json",
                fields,
            ])
        };
        let mine = parse_prs(&search("prs", "--author=@me", PR_FIELDS)?, PrRole::Authored)?;
        let review = parse_prs(
            &search("prs", "--review-requested=@me", PR_FIELDS)?,
            PrRole::ReviewRequested,
        )?;
        let mut issues = parse_issues(&search("issues", "--assignee=@me", ISSUE_FIELDS)?)?;

        let mut prs: Vec<PrDetail> = Vec::with_capacity(mine.len() + review.len());
        for pr in mine.into_iter().chain(review) {
            if !prs.iter().any(|d| d.pr.id == pr.id) {
                prs.push(PrDetail {
                    pr,
                    review: ReviewDecision::None,
                    checks: CheckCounts::default(),
                });
            }
        }
        prs.sort_by_key(|d| std::cmp::Reverse(d.pr.updated));
        issues.sort_by_key(|i| std::cmp::Reverse(i.updated));
        Ok(Overview {
            viewer: String::new(),
            prs,
            issues,
            truncated: false,
            partial_errors: Vec::new(),
        })
    }
}

impl GithubSource for GhCli {
    /// Fetches fresh data (the sync worker calls this first).
    fn pull_requests(&self) -> Result<Vec<PullRequest>> {
        Ok(self.refresh()?.pull_requests())
    }

    /// Reuses the response of the preceding [`Self::pull_requests`] call.
    fn issues(&self) -> Result<Vec<Issue>> {
        Ok(self.overview()?.issues.clone())
    }
}

/// Demo/test source.
#[derive(Default)]
pub struct FixtureGithub;

impl GithubSource for FixtureGithub {
    fn pull_requests(&self) -> Result<Vec<PullRequest>> {
        Ok(daily_core::fixtures::pull_requests())
    }
    fn issues(&self) -> Result<Vec<Issue>> {
        Ok(daily_core::fixtures::issues())
    }
}

/// Canned, fabricated `gh` responses for tests in this and other crates
/// (feed them through a fake [`GhRunner`]).
#[doc(hidden)]
pub mod testdata {
    /// A `gh api graphql` response for [`crate::graphql::QUERY`]:
    /// 4 PRs (after de-duplication) and 2 issues in 3 repositories.
    pub const OVERVIEW: &str = include_str!("../fixtures/overview.json");
}

#[cfg(test)]
mod tests;
