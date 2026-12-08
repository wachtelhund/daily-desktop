//! GitHub source via the already-authenticated `gh` CLI (`gh search ... --json`).
//! No tokens are ever read or printed by Daily; `gh` owns authentication.
//!
//! Owner of this crate: add CI/review state per authored PR
//! (`gh pr view --json statusCheckRollup,reviewDecision`), pagination, and
//! a smarter refresh cadence.

use chrono::{DateTime, Utc};
use daily_core::{CiState, GithubSource, Issue, PrRole, PullRequest, Result, process};
use serde::Deserialize;
use std::process::Command;
use std::time::Duration;

pub const PR_FIELDS: &str = "number,title,repository,author,url,isDraft,updatedAt";
pub const ISSUE_FIELDS: &str = "number,title,repository,url,labels,updatedAt";

#[derive(Deserialize)]
struct Repo {
    #[serde(rename = "nameWithOwner")]
    name_with_owner: String,
}

#[derive(Deserialize)]
struct Login {
    login: String,
}

#[derive(Deserialize)]
struct Label {
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GhPr {
    number: u64,
    title: String,
    repository: Repo,
    author: Login,
    url: String,
    #[serde(default)]
    is_draft: bool,
    updated_at: DateTime<Utc>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GhIssue {
    number: u64,
    title: String,
    repository: Repo,
    url: String,
    #[serde(default)]
    labels: Vec<Label>,
    updated_at: DateTime<Utc>,
}

/// Parse `gh search prs --json PR_FIELDS` output.
pub fn parse_prs(json: &[u8], role: PrRole) -> Result<Vec<PullRequest>> {
    let raw: Vec<GhPr> = serde_json::from_slice(json)?;
    Ok(raw
        .into_iter()
        .map(|p| PullRequest {
            id: format!("{}#{}", p.repository.name_with_owner, p.number),
            repo: p.repository.name_with_owner,
            number: p.number,
            title: p.title,
            author: p.author.login,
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
    let raw: Vec<GhIssue> = serde_json::from_slice(json)?;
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

/// Runs `gh` with a bounded timeout.
pub struct GhCli {
    pub bin: String,
    pub timeout: Duration,
}

impl Default for GhCli {
    fn default() -> Self {
        Self {
            bin: "gh".into(),
            timeout: Duration::from_secs(20),
        }
    }
}

impl GhCli {
    fn gh(&self, args: &[&str]) -> Result<Vec<u8>> {
        let mut c = Command::new(&self.bin);
        c.args(args);
        process::run(c, None, self.timeout)
    }
}

impl GithubSource for GhCli {
    fn pull_requests(&self) -> Result<Vec<PullRequest>> {
        let review = self.gh(&[
            "search",
            "prs",
            "--review-requested=@me",
            "--state=open",
            "--limit=50",
            "--json",
            PR_FIELDS,
        ])?;
        let mine = self.gh(&[
            "search",
            "prs",
            "--author=@me",
            "--state=open",
            "--limit=50",
            "--json",
            PR_FIELDS,
        ])?;
        let mut v = parse_prs(&review, PrRole::ReviewRequested)?;
        v.extend(parse_prs(&mine, PrRole::Authored)?);
        v.sort_by_key(|p| std::cmp::Reverse(p.updated));
        Ok(v)
    }

    fn issues(&self) -> Result<Vec<Issue>> {
        let out = self.gh(&[
            "search",
            "issues",
            "--assignee=@me",
            "--state=open",
            "--limit=50",
            "--json",
            ISSUE_FIELDS,
        ])?;
        parse_issues(&out)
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

#[cfg(test)]
mod tests {
    use super::*;

    const PRS: &str = r#"[{"number":42,"title":"Snabbare kallstart","repository":{"name":"daily","nameWithOwner":"example/daily"},
        "author":{"login":"octo","is_bot":false},"url":"https://github.com/example/daily/pull/42","isDraft":true,
        "updatedAt":"2026-12-08T07:00:00Z"}]"#;
    const ISSUES: &str = r#"[{"number":40,"title":"Krasch","repository":{"name":"daily","nameWithOwner":"example/daily"},
        "url":"https://github.com/example/daily/issues/40","labels":[{"name":"bug","color":"f00"}],
        "updatedAt":"2026-12-07T07:00:00Z"}]"#;

    #[test]
    fn parses_prs() {
        let v = parse_prs(PRS.as_bytes(), PrRole::ReviewRequested).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].id, "example/daily#42");
        assert!(v[0].draft);
        assert_eq!(v[0].author, "octo");
    }

    #[test]
    fn parses_issues() {
        let v = parse_issues(ISSUES.as_bytes()).unwrap();
        assert_eq!(v[0].labels, vec!["bug"]);
    }

    #[test]
    fn bad_json_is_parse_error() {
        assert!(matches!(
            parse_issues(b"{"),
            Err(daily_core::Error::Parse(_))
        ));
    }

    #[test]
    fn missing_binary_is_error_not_panic() {
        let gh = GhCli {
            bin: "/nonexistent/gh".into(),
            timeout: Duration::from_secs(1),
        };
        assert!(gh.issues().is_err());
    }
}
