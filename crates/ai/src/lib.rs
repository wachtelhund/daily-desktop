//! AI layer: jobs run through the logged-in `claude -p` CLI (the user's
//! subscription; Daily never handles API keys).
//!
//! - [`ClaudeCli`]: one call = prompt on stdin, `--output-format json` (or
//!   `stream-json` for drafts), no tools, `--json-schema` validation, hard
//!   timeout, cancel, cache by input hash, one repair round-trip.
//! - [`AiRunner`]: background job queue with a concurrency limit; per-job
//!   [`JobEvent`]s including streamed partial text.
//! - [`Job`]s: mail prioritisation (score + reason), per-mail insight, Swedish
//!   reply draft, day overview, and "Låt AI fixa" (a proposed action list that
//!   is never executed automatically).
//! - [`prompts`]: every template and JSON schema. [`parse`]: envelope, stream
//!   and JSON repair.
//! - A missing or logged-out CLI is [`AiError::SetupNeeded`] `{ tool: "claude" }`,
//!   reported to the shared trait as `Error::SetupNeeded { tool: "claude", .. }`.
//!
//! Everything here blocks; call it from worker threads only.

pub mod cache;
mod cli;
mod error;
mod exec;
pub mod jobs;
pub mod parse;
pub mod prompts;
mod runner;

pub use cache::{AiCache, FnCache, MemoryCache};
pub use cli::{ClaudeCli, DEFAULT_TIMEOUT, RunCtl, valid_model};
pub use error::{AiError, AiResult};
pub use exec::CancelToken;
pub use jobs::{
    ActionKind, ActionPlan, Context, Job, JobKind, JobOutput, MailInsight, MailPriority,
    ProposedAction,
};
pub use parse::{extract_json, extract_json_value, parse_envelope};
pub use runner::{AiRunner, DEFAULT_CONCURRENCY, EventSink, JobEvent, JobHandle, JobId};

use chrono::Utc;
use daily_core::{AiContext, AiEngine, Brief, Insight, MailItem, Priority, Result};

fn unexpected(kind: &str) -> daily_core::Error {
    daily_core::Error::Parse(format!("unexpected AI output for {kind}"))
}

impl AiEngine for ClaudeCli {
    fn prioritize(&self, mail: &[MailItem]) -> Result<Vec<Insight>> {
        if mail.is_empty() {
            return Ok(Vec::new());
        }
        let job = Job::Prioritize {
            mail: mail.to_vec(),
        };
        match self.run(&job, &mut RunCtl::default())? {
            JobOutput::Priorities(v) => {
                let now = Utc::now();
                Ok(v.into_iter().map(|p| p.into_insight(now)).collect())
            }
            _ => Err(unexpected("prioritize")),
        }
    }

    fn draft_reply(&self, mail: &MailItem, body: &str) -> Result<String> {
        let job = Job::DraftReply {
            mail: mail.clone(),
            body: body.to_owned(),
            instructions: None,
        };
        match self.run(&job, &mut RunCtl::default())? {
            JobOutput::Draft(d) => Ok(d),
            _ => Err(unexpected("draft_reply")),
        }
    }

    fn brief(&self, ctx: &AiContext<'_>) -> Result<Brief> {
        let job = Job::DayOverview {
            ctx: Context::from_ai_context(ctx),
        };
        match self.run(&job, &mut RunCtl::default())? {
            JobOutput::Overview(b) => Ok(b),
            _ => Err(unexpected("brief")),
        }
    }
}

/// Demo/test engine: fictional, deterministic answers, no subprocess.
#[derive(Default)]
pub struct FixtureAi;

impl FixtureAi {
    /// A canned answer for any job (demo mode for the runner's consumers).
    pub fn output(&self, job: &Job) -> JobOutput {
        match job {
            Job::Prioritize { mail } => JobOutput::Priorities(
                mail.iter()
                    .map(|m| {
                        let score = if m.needs_reply { 70 } else { 20 };
                        MailPriority {
                            id: m.id.clone(),
                            score,
                            priority: jobs::priority_for_score(score),
                            why: if m.needs_reply {
                                "Väntar på ditt svar.".into()
                            } else {
                                "Inget som brådskar.".into()
                            },
                        }
                    })
                    .collect(),
            ),
            Job::MailInsight { mail, .. } => JobOutput::MailInsight(MailInsight {
                summary: format!("{} skriver om \"{}\".", mail.from_name, mail.subject),
                key_points: Vec::new(),
                needs_reply: mail.needs_reply,
                suggested_action: mail.needs_reply.then(|| "Svara i dag.".into()),
                priority: Priority::Normal,
            }),
            Job::DraftReply { mail, .. } => {
                JobOutput::Draft(format!("Hej {}! Tack, jag återkommer.", mail.from_name))
            }
            Job::DayOverview { .. } => JobOutput::Overview(daily_core::fixtures::brief()),
            Job::Fix { task, focus, .. } => JobOutput::Plan(ActionPlan {
                summary: format!("Förslag för: {task}"),
                actions: vec![ProposedAction {
                    kind: ActionKind::Other,
                    title: "Gå igenom förslaget".into(),
                    detail: None,
                    item: focus.clone(),
                    draft: None,
                }],
            }),
        }
    }
}

impl AiEngine for FixtureAi {
    fn prioritize(&self, _mail: &[MailItem]) -> Result<Vec<Insight>> {
        Ok(daily_core::fixtures::insights())
    }
    fn draft_reply(&self, mail: &MailItem, _body: &str) -> Result<String> {
        Ok(format!("Hej {}! Tack, jag återkommer.", mail.from_name))
    }
    fn brief(&self, _ctx: &AiContext<'_>) -> Result<Brief> {
        Ok(daily_core::fixtures::brief())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use daily_core::fixtures;

    #[test]
    fn fixture_outputs_cover_every_job() {
        let f = FixtureAi;
        let mail = fixtures::mail();
        let ctx = Context {
            mail: mail.clone(),
            events: vec![],
            pull_requests: vec![],
            issues: vec![],
            now: fixtures::now(),
        };
        let jobs = [
            Job::Prioritize { mail: mail.clone() },
            Job::MailInsight {
                mail: mail[0].clone(),
                body: String::new(),
            },
            Job::DraftReply {
                mail: mail[0].clone(),
                body: String::new(),
                instructions: None,
            },
            Job::DayOverview { ctx: ctx.clone() },
            Job::Fix {
                task: "Rensa inkorgen".into(),
                focus: None,
                ctx,
            },
        ];
        for j in &jobs {
            let out = f.output(j);
            // Every output serialises (the app may persist or forward it).
            assert!(serde_json::to_string(&out).is_ok());
        }
        match f.output(&jobs[0]) {
            JobOutput::Priorities(p) => assert_eq!(p.len(), mail.len()),
            o => panic!("{o:?}"),
        }
    }
}
