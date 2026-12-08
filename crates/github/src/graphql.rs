//! One `gh api graphql` call that returns everything the GitHub source shows:
//! the user's open PRs, PRs awaiting the user's review, open issues assigned to
//! the user, and CI/review state for every PR. Parsing is pure and tested with
//! canned JSON.

use crate::{CheckCounts, Overview, PrDetail, ReviewDecision};
use chrono::{DateTime, Utc};
use daily_core::{CiState, Error, Issue, PrRole, PullRequest, Result};
use serde::Deserialize;
use serde_json::Value;

/// Max items per search. GitHub caps `first` at 100.
pub const PAGE: u32 = 50;
const _: () = assert!(PAGE <= 100, "GitHub caps search `first` at 100");

pub const QUERY: &str = r#"query($n: Int!) {
  viewer { login }
  authored: search(type: ISSUE, first: $n, query: "is:pr is:open archived:false author:@me sort:updated-desc") {
    issueCount
    nodes { ...Pr }
  }
  review: search(type: ISSUE, first: $n, query: "is:pr is:open archived:false review-requested:@me sort:updated-desc") {
    issueCount
    nodes { ...Pr }
  }
  issues: search(type: ISSUE, first: $n, query: "is:issue is:open archived:false assignee:@me sort:updated-desc") {
    issueCount
    nodes {
      ... on Issue {
        number title url updatedAt
        repository { nameWithOwner }
        labels(first: 10) { nodes { name } }
      }
    }
  }
}
fragment Pr on PullRequest {
  number title url isDraft updatedAt reviewDecision
  repository { nameWithOwner }
  author { login }
  commits(last: 1) {
    nodes {
      commit {
        statusCheckRollup {
          state
          contexts {
            checkRunCountsByState { state count }
            statusContextCountsByState { state count }
          }
        }
      }
    }
  }
}"#;

/// The `gh` argument list for the overview query.
pub fn args() -> [String; 6] {
    [
        "api".into(),
        "graphql".into(),
        "-f".into(),
        format!("query={QUERY}"),
        "-F".into(),
        format!("n={PAGE}"),
    ]
}

// --- wire types --------------------------------------------------------------

#[derive(Deserialize)]
struct Envelope {
    data: Option<Data>,
    #[serde(default)]
    errors: Vec<GqlError>,
}

#[derive(Deserialize)]
struct GqlError {
    message: String,
}

#[derive(Deserialize)]
struct Data {
    viewer: Viewer,
    authored: Search,
    review: Search,
    issues: Search,
}

#[derive(Deserialize)]
struct Viewer {
    login: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Search {
    #[serde(default)]
    issue_count: u32,
    #[serde(default)]
    nodes: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Repo {
    name_with_owner: String,
}

#[derive(Deserialize)]
struct Login {
    login: String,
}

#[derive(Deserialize)]
struct Nodes<T> {
    #[serde(default = "Vec::new")]
    nodes: Vec<Option<T>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GqlPr {
    number: u64,
    title: String,
    url: String,
    #[serde(default)]
    is_draft: bool,
    updated_at: DateTime<Utc>,
    review_decision: Option<String>,
    repository: Repo,
    author: Option<Login>,
    commits: Option<Nodes<CommitNode>>,
}

#[derive(Deserialize)]
struct CommitNode {
    commit: Commit,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Commit {
    status_check_rollup: Option<Rollup>,
}

#[derive(Deserialize)]
struct Rollup {
    state: String,
    contexts: Option<Contexts>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Contexts {
    #[serde(default)]
    check_run_counts_by_state: Vec<StateCount>,
    #[serde(default)]
    status_context_counts_by_state: Vec<StateCount>,
}

#[derive(Deserialize)]
struct StateCount {
    state: String,
    count: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GqlIssue {
    number: u64,
    title: String,
    url: String,
    updated_at: DateTime<Utc>,
    repository: Repo,
    labels: Option<Nodes<Label>>,
}

#[derive(Deserialize)]
struct Label {
    name: String,
}

// --- mapping -----------------------------------------------------------------

/// Map a `StatusCheckRollup.state` to the domain CI state.
pub fn ci_state(rollup: Option<&str>) -> CiState {
    match rollup {
        Some("SUCCESS") => CiState::Passing,
        Some("FAILURE" | "ERROR") => CiState::Failing,
        Some("PENDING" | "EXPECTED") => CiState::Pending,
        _ => CiState::None,
    }
}

fn add_check_run(c: &mut CheckCounts, state: &str, n: u32) {
    match state {
        "SUCCESS" | "NEUTRAL" | "SKIPPED" | "COMPLETED" => c.passing += n,
        "FAILURE" | "TIMED_OUT" | "CANCELLED" | "ACTION_REQUIRED" | "STARTUP_FAILURE" | "STALE" => {
            c.failing += n
        }
        // QUEUED, IN_PROGRESS, PENDING, WAITING, REQUESTED and anything new.
        _ => c.pending += n,
    }
}

fn add_status_context(c: &mut CheckCounts, state: &str, n: u32) {
    match state {
        "SUCCESS" => c.passing += n,
        "FAILURE" | "ERROR" => c.failing += n,
        _ => c.pending += n,
    }
}

fn review_decision(s: Option<&str>) -> ReviewDecision {
    match s {
        Some("APPROVED") => ReviewDecision::Approved,
        Some("CHANGES_REQUESTED") => ReviewDecision::ChangesRequested,
        Some("REVIEW_REQUIRED") => ReviewDecision::ReviewRequired,
        _ => ReviewDecision::None,
    }
}

fn pr_detail(p: GqlPr, role: PrRole) -> PrDetail {
    let rollup = p
        .commits
        .and_then(|c| c.nodes.into_iter().flatten().next())
        .and_then(|n| n.commit.status_check_rollup);
    let mut checks = CheckCounts::default();
    let ci = match rollup {
        Some(r) => {
            if let Some(ctx) = r.contexts {
                for s in &ctx.check_run_counts_by_state {
                    add_check_run(&mut checks, &s.state, s.count);
                }
                for s in &ctx.status_context_counts_by_state {
                    add_status_context(&mut checks, &s.state, s.count);
                }
            }
            ci_state(Some(&r.state))
        }
        None => CiState::None,
    };
    let repo = p.repository.name_with_owner;
    PrDetail {
        pr: PullRequest {
            id: format!("{repo}#{}", p.number),
            number: p.number,
            title: p.title,
            // Deleted accounts come back as `null`; GitHub shows them as "ghost".
            author: p.author.map_or_else(|| "ghost".into(), |a| a.login),
            url: p.url,
            role,
            draft: p.is_draft,
            ci,
            updated: p.updated_at,
            repo,
        },
        review: review_decision(p.review_decision.as_deref()),
        checks,
    }
}

fn issue(i: GqlIssue) -> Issue {
    let repo = i.repository.name_with_owner;
    Issue {
        id: format!("{repo}#{}", i.number),
        number: i.number,
        title: i.title,
        url: i.url,
        labels: i
            .labels
            .map(|l| l.nodes.into_iter().flatten().map(|l| l.name).collect())
            .unwrap_or_default(),
        updated: i.updated_at,
        repo,
    }
}

/// Search results can contain nodes of other types (rendered as `{}` because
/// the inline fragment did not match) or `null`; skip those, parse the rest
/// strictly so schema drift is reported instead of hidden.
fn typed_nodes<T: for<'de> Deserialize<'de>>(nodes: Vec<Value>) -> Result<Vec<T>> {
    nodes
        .into_iter()
        .filter(|v| match v {
            Value::Null => false,
            Value::Object(m) => !m.is_empty(),
            _ => true,
        })
        .map(|v| serde_json::from_value(v).map_err(Error::from))
        .collect()
}

/// Parse the `gh api graphql` response for [`QUERY`].
pub fn parse(json: &[u8]) -> Result<Overview> {
    let env: Envelope = serde_json::from_slice(json)?;
    let Some(data) = env.data else {
        let msg = env
            .errors
            .first()
            .map_or("no data in response", |e| e.message.as_str());
        return Err(Error::Command(format!("github graphql: {msg}")));
    };
    let truncated = [&data.authored, &data.review, &data.issues]
        .iter()
        .any(|s| s.issue_count as usize > s.nodes.len());

    let mut prs: Vec<PrDetail> = Vec::new();
    for p in typed_nodes::<GqlPr>(data.authored.nodes)? {
        prs.push(pr_detail(p, PrRole::Authored));
    }
    for p in typed_nodes::<GqlPr>(data.review.nodes)? {
        let d = pr_detail(p, PrRole::ReviewRequested);
        // A PR can match both searches (e.g. a co-authored PR); keep the first.
        if !prs.iter().any(|x| x.pr.id == d.pr.id) {
            prs.push(d);
        }
    }
    prs.sort_by_key(|d| std::cmp::Reverse(d.pr.updated));

    let mut issues: Vec<Issue> = typed_nodes::<GqlIssue>(data.issues.nodes)?
        .into_iter()
        .map(issue)
        .collect();
    issues.sort_by_key(|i| std::cmp::Reverse(i.updated));

    Ok(Overview {
        viewer: data.viewer.login,
        prs,
        issues,
        truncated,
        partial_errors: env.errors.into_iter().map(|e| e.message).collect(),
    })
}
