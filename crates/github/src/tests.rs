//! Fixture tests. No test talks to the real GitHub: `gh` is replaced by
//! [`Mock`], which answers with canned JSON and records every call.

use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

const OVERVIEW: &str = include_str!("../fixtures/overview.json");
const PARTIAL: &str = include_str!("../fixtures/overview_partial.json");
const SEARCH_PRS: &str = include_str!("../fixtures/search_prs.json");
const SEARCH_ISSUES: &str = include_str!("../fixtures/search_issues.json");

type Reply = fn(&[&str]) -> Result<Vec<u8>>;

struct Mock {
    reply: Reply,
    calls: Arc<AtomicUsize>,
    graphql_calls: Arc<AtomicUsize>,
}

impl Mock {
    fn new(reply: Reply) -> (Self, Arc<AtomicUsize>, Arc<AtomicUsize>) {
        let calls = Arc::new(AtomicUsize::new(0));
        let gql = Arc::new(AtomicUsize::new(0));
        (
            Self {
                reply,
                calls: Arc::clone(&calls),
                graphql_calls: Arc::clone(&gql),
            },
            calls,
            gql,
        )
    }
}

impl GhRunner for Mock {
    fn run(&self, args: &[&str]) -> Result<Vec<u8>> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        if args.first() == Some(&"api") {
            self.graphql_calls.fetch_add(1, Ordering::SeqCst);
        }
        // Read-only guarantee: only `api graphql` (a query) and `search`.
        assert!(
            args.starts_with(&["api", "graphql"]) || args.first() == Some(&"search"),
            "unexpected gh call: {args:?}"
        );
        if args.starts_with(&["api", "graphql"]) {
            assert!(args.iter().any(|a| a.starts_with("query=query(")));
            assert!(!args.iter().any(|a| a.contains("mutation")));
        }
        (self.reply)(args)
    }
}

fn graphql_ok(_: &[&str]) -> Result<Vec<u8>> {
    Ok(OVERVIEW.as_bytes().to_vec())
}

// --- graphql parsing ---------------------------------------------------------

#[test]
fn parses_overview() {
    let o = graphql::parse(OVERVIEW.as_bytes()).unwrap();
    assert_eq!(o.viewer, "octo-me");
    // 2 authored + 3 review-requested, one duplicate removed.
    let ids: Vec<&str> = o.prs.iter().map(|d| d.pr.id.as_str()).collect();
    assert_eq!(
        ids,
        [
            "example/daily#42",
            "example/daily#43",
            "example/infra#7",
            "example/tools#12"
        ]
    );
    assert!(o.truncated, "issueCount 61 > 2 nodes");
    assert!(o.partial_errors.is_empty());
}

#[test]
fn roles_ci_and_reviews() {
    let o = graphql::parse(OVERVIEW.as_bytes()).unwrap();
    let get = |id: &str| o.prs.iter().find(|d| d.pr.id == id).unwrap();

    let mine = get("example/daily#43");
    assert_eq!(mine.pr.role, PrRole::Authored, "authored wins over review");
    assert_eq!(mine.pr.ci, CiState::Failing);
    assert_eq!(mine.review, ReviewDecision::ChangesRequested);
    assert_eq!(
        mine.checks,
        CheckCounts {
            passing: 4,
            failing: 1,
            pending: 1
        }
    );
    assert_eq!(mine.checks.total(), 6);

    let review = get("example/daily#42");
    assert_eq!(review.pr.role, PrRole::ReviewRequested);
    assert_eq!(review.pr.ci, CiState::Passing);
    assert_eq!(review.review, ReviewDecision::ReviewRequired);
    assert_eq!(review.checks.passing, 5);

    let ghost = get("example/infra#7");
    assert_eq!(ghost.pr.author, "ghost");
    assert_eq!(ghost.pr.ci, CiState::Pending);
    assert_eq!(ghost.checks.pending, 3);
    assert_eq!(ghost.review, ReviewDecision::Approved);

    let draft = get("example/tools#12");
    assert!(draft.pr.draft);
    assert_eq!(draft.pr.ci, CiState::None);
    assert_eq!(draft.checks, CheckCounts::default());
    assert_eq!(draft.review, ReviewDecision::None);
}

#[test]
fn issues_skip_foreign_nodes_and_sort() {
    let o = graphql::parse(OVERVIEW.as_bytes()).unwrap();
    assert_eq!(o.issues.len(), 2, "the empty {{}} node is skipped");
    assert_eq!(o.issues[0].id, "example/tools#3", "newest first");
    assert_eq!(o.issues[1].labels, ["bug", "calendar"]);
    assert!(o.issues[0].labels.is_empty());
}

#[test]
fn ci_state_mapping() {
    use graphql::ci_state;
    assert_eq!(ci_state(Some("SUCCESS")), CiState::Passing);
    assert_eq!(ci_state(Some("ERROR")), CiState::Failing);
    assert_eq!(ci_state(Some("FAILURE")), CiState::Failing);
    assert_eq!(ci_state(Some("EXPECTED")), CiState::Pending);
    assert_eq!(ci_state(Some("PENDING")), CiState::Pending);
    assert_eq!(ci_state(Some("SOMETHING_NEW")), CiState::None);
    assert_eq!(ci_state(None), CiState::None);
}

#[test]
fn partial_errors_keep_data() {
    let o = graphql::parse(PARTIAL.as_bytes()).unwrap();
    assert_eq!(o.partial_errors.len(), 1);
    assert!(o.prs.is_empty());
}

#[test]
fn errors_without_data_fail() {
    let e = graphql::parse(br#"{"data":null,"errors":[{"message":"Bad query"}]}"#).unwrap_err();
    assert!(e.to_string().contains("Bad query"));
}

#[test]
fn schema_drift_is_a_parse_error() {
    let bad = OVERVIEW.replace(r#""number": 42"#, r#""number": "x""#);
    assert!(matches!(
        graphql::parse(bad.as_bytes()),
        Err(Error::Parse(_))
    ));
    assert!(matches!(graphql::parse(b"{"), Err(Error::Parse(_))));
}

#[test]
fn query_is_read_only_and_bounded() {
    assert!(graphql::QUERY.trim_start().starts_with("query"));
    assert!(!graphql::QUERY.contains("mutation"));
    let args = graphql::args();
    assert_eq!(&args[..2], ["api", "graphql"]);
    assert_eq!(args[5], format!("n={}", graphql::PAGE));
}

// --- REST search parsing ------------------------------------------------------

#[test]
fn parses_search_prs() {
    let v = parse_prs(SEARCH_PRS.as_bytes(), PrRole::ReviewRequested).unwrap();
    assert_eq!(v.len(), 1);
    assert_eq!(v[0].id, "example/daily#42");
    assert!(v[0].draft);
    assert_eq!(v[0].author, "octo");
    assert_eq!(v[0].ci, CiState::None);
}

#[test]
fn parses_search_issues() {
    let v = parse_issues(SEARCH_ISSUES.as_bytes()).unwrap();
    assert_eq!(v[0].labels, vec!["bug"]);
}

#[test]
fn bad_search_json_is_parse_error() {
    assert!(matches!(parse_issues(b"{"), Err(Error::Parse(_))));
}

// --- GhCli behaviour ----------------------------------------------------------

#[test]
fn one_graphql_call_per_sync() {
    let (mock, calls, gql) = Mock::new(graphql_ok);
    let gh = GhCli::with_runner(mock);
    let prs = gh.pull_requests().unwrap();
    let issues = gh.issues().unwrap();
    assert_eq!(prs.len(), 4);
    assert_eq!(issues.len(), 2);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(gql.load(Ordering::SeqCst), 1);

    // The next sync fetches again (pull_requests always refreshes).
    gh.pull_requests().unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[test]
fn stale_cache_is_refetched() {
    let (mock, calls, _) = Mock::new(graphql_ok);
    let mut gh = GhCli::with_runner(mock);
    gh.max_age = Duration::ZERO;
    gh.issues().unwrap();
    gh.issues().unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[test]
fn refresh_reports_changes() {
    let (mock, _, _) = Mock::new(graphql_ok);
    let gh = GhCli::with_runner(mock);
    let (a, changed) = gh.refresh_if_changed().unwrap();
    assert!(changed);
    let (b, changed) = gh.refresh_if_changed().unwrap();
    assert!(!changed);
    assert!(Arc::ptr_eq(&a, &b), "unchanged data is not reallocated");
}

#[test]
fn missing_gh_is_setup_needed() {
    let gh = GhCli::with_bin("/nonexistent/gh", Duration::from_secs(1));
    let e = gh.pull_requests().unwrap_err();
    assert!(matches!(e, Error::SetupNeeded { ref tool, .. } if tool == "gh"));
    let msg = e.to_string();
    assert!(msg.starts_with("setup needed: gh: gh not found"), "{msg}");
    assert!(msg.contains("/opt/homebrew/bin") && msg.contains("brew install gh"));
}

#[test]
fn signed_out_gh_is_setup_needed_without_fallback() {
    let (mock, calls, _) = Mock::new(|_| {
        Err(runner::classify(Error::Command(
            "exit status: 4: To get started with GitHub CLI, please run:  gh auth login".into(),
        )))
    });
    let gh = GhCli::with_runner(mock);
    assert!(matches!(
        gh.issues().unwrap_err(),
        Error::SetupNeeded { .. }
    ));
    assert_eq!(calls.load(Ordering::SeqCst), 1, "no REST fallback");
}

#[test]
fn timeout_is_not_retried() {
    let (mock, calls, _) = Mock::new(|_| Err(Error::Timeout(Duration::from_secs(20))));
    let gh = GhCli::with_runner(mock);
    assert!(matches!(gh.pull_requests(), Err(Error::Timeout(_))));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn graphql_failure_falls_back_to_search() {
    let (mock, calls, gql) = Mock::new(|args| match args.first() {
        Some(&"api") => Err(Error::Command(
            "exit status: 1: gh: SAML enforcement".into(),
        )),
        _ if args.contains(&"issues") => Ok(SEARCH_ISSUES.as_bytes().to_vec()),
        _ => Ok(SEARCH_PRS.as_bytes().to_vec()),
    });
    let gh = GhCli::with_runner(mock);
    let o = gh.refresh().unwrap();
    assert_eq!(gql.load(Ordering::SeqCst), 1);
    assert_eq!(calls.load(Ordering::SeqCst), 4, "1 graphql + 3 searches");
    // The same PR came back from both searches: kept once, as authored.
    assert_eq!(o.prs.len(), 1);
    assert_eq!(o.prs[0].pr.role, PrRole::Authored);
    assert_eq!(o.issues.len(), 1);
    assert!(o.viewer.is_empty());
}

#[test]
fn failed_fallback_reports_the_graphql_error() {
    let (mock, _, _) = Mock::new(|args| match args.first() {
        Some(&"api") => Err(Error::Command("graphql boom".into())),
        _ => Err(Error::Command("search boom".into())),
    });
    let gh = GhCli::with_runner(mock);
    let e = gh.pull_requests().unwrap_err();
    assert!(e.to_string().contains("graphql boom"));
}

// --- grouping -----------------------------------------------------------------

#[test]
fn groups_by_repo_newest_first() {
    let o = graphql::parse(OVERVIEW.as_bytes()).unwrap();
    let g = o.by_repo();
    let repos: Vec<&str> = g.iter().map(|g| g.repo).collect();
    assert_eq!(repos, ["example/daily", "example/tools", "example/infra"]);
    assert_eq!(g[0].prs.len(), 2);
    assert_eq!(g[0].issues.len(), 1);
    assert_eq!(g[1].prs.len(), 1);
    assert_eq!(g[1].issues.len(), 1);
    assert_eq!(
        g[1].updated,
        "2026-12-08T05:00:00Z".parse::<DateTime<Utc>>().unwrap()
    );
    assert!(g[2].issues.is_empty());
}

#[test]
fn groups_core_fixtures() {
    let prs = daily_core::fixtures::pull_requests();
    let issues = daily_core::fixtures::issues();
    let g = group_by_repo(&prs, &issues);
    assert_eq!(g.len(), 2);
    assert_eq!(g[0].repo, "example/daily");
    assert_eq!(g[0].prs.len() + g[0].issues.len(), 3);
}

#[test]
fn fixture_source_works() {
    assert_eq!(FixtureGithub.pull_requests().unwrap().len(), 3);
    assert_eq!(FixtureGithub.issues().unwrap().len(), 1);
}

// --- ranking input ("Do next") -------------------------------------------------

#[test]
fn synced_review_requests_and_assigned_issues_reach_do_next() {
    let o = graphql::parse(OVERVIEW.as_bytes()).unwrap();
    let snap = daily_core::Snapshot {
        pull_requests: o.pull_requests(),
        issues: o.issues.clone(),
        ..Default::default()
    };
    let now = "2026-12-08T09:00:00Z".parse::<DateTime<Utc>>().unwrap();
    let d = daily_core::rank::do_next(&snap, &now);
    let has =
        |kind: daily_core::rank::DoKind, id: &str| d.iter().any(|x| x.kind == kind && x.id == id);
    use daily_core::rank::DoKind;
    // Review requested (not draft) and assigned issues are candidates,
    // with ids in the agent wire format.
    assert!(has(DoKind::Pr, "example/daily#42"));
    assert!(has(DoKind::Pr, "example/infra#7"));
    assert!(has(DoKind::Issue, "example/daily#40"));
    assert!(has(DoKind::Issue, "example/tools#3"));
    // Own PR with failing CI too; own draft without CI is not.
    assert!(has(DoKind::Pr, "example/daily#43"));
    assert!(!has(DoKind::Pr, "example/tools#12"));
    // The bug label ranks above the plain issue.
    let pos = |id: &str| d.iter().position(|x| x.id == id).unwrap();
    assert!(pos("example/daily#40") < pos("example/tools#3"));
}
