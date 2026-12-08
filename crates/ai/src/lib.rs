//! AI layer: local jobs through the logged-in `claude -p` CLI (the user's
//! subscription; Daily never handles API keys).
//!
//! Since v0.3.0, Daily's AI *actions* (reply drafts, "Let AI fix it", free
//! questions) go through the user's own agent over a signed webhook
//! (`daily-link`), not a local model. What stays local, for speed:
//! - priority badges (score + one-line why) and per-mail insights, in English
//!   whatever language the mail is in;
//! - the overview brief, in English;
//! - the "Offline draft": a reply draft written in the thread's language
//!   (a Swedish thread gets a Swedish draft).
//!
//! [`Job::Fix`] and [`Job::Assist`] never call a model: they fail with
//! [`AiError::AgentOnly`] (the types stay until the UI has moved to the agent).
//!
//! - [`ClaudeCli`]: one call = prompt on stdin, `--output-format json` (or
//!   `stream-json` for the offline draft), no tools, `--json-schema`
//!   validation, hard timeout, cancel, cache by input hash, one repair or
//!   rewrite round-trip when an answer is malformed or in the wrong language.
//! - [`AiRunner`]: background job queue with a concurrency limit; per-job
//!   [`JobEvent`]s including streamed partial text.
//! - [`input`]: provider-agnostic mail/event inputs (agent-bridge `v1` shape;
//!   core items convert with `From`). [`prompts`]: every template and schema.
//!   [`parse`]: envelope, stream and JSON repair. [`language`]: language check.
//! - A missing or logged-out CLI is [`AiError::SetupNeeded`] `{ tool: "claude" }`,
//!   reported to the shared trait as `Error::SetupNeeded { tool: "claude", .. }`.
//!
//! Everything here blocks; call it from worker threads only.

pub mod cache;
mod cli;
mod error;
mod exec;
pub mod input;
pub mod jobs;
pub mod language;
pub mod parse;
pub mod prompts;
mod runner;

pub use cache::{AiCache, FnCache, MemoryCache};
pub use cli::{ClaudeCli, DEFAULT_TIMEOUT, RunCtl, valid_model};
pub use error::{AiError, AiResult};
pub use exec::CancelToken;
pub use input::{EventInput, MailInput, Person, event_inputs, mail_inputs};
pub use jobs::{
    ActionKind, ActionPlan, Context, Job, JobKind, JobOutput, MailInsight, MailPriority,
    ProposedAction,
};
pub use parse::{extract_json, extract_json_value, parse_envelope};
pub use runner::{AiRunner, DEFAULT_CONCURRENCY, EventSink, JobEvent, JobHandle, JobId};

use chrono::Utc;
use daily_core::{
    AiAction, AiContext, AiEngine, AiTask, Brief, BriefPriority, Insight, ItemRef, MailItem,
    Priority, Result,
};

fn unexpected(kind: &str) -> daily_core::Error {
    daily_core::Error::Parse(format!("unexpected AI output for {kind}"))
}

impl AiEngine for ClaudeCli {
    fn prioritize(&self, mail: &[MailItem]) -> Result<Vec<Insight>> {
        if mail.is_empty() {
            return Ok(Vec::new());
        }
        let job = Job::Prioritize {
            mail: mail_inputs(mail),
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
            mail: MailInput::from(mail).with_body(body),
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

    /// Runs through the user's agent now: always [`AiError::AgentOnly`].
    fn assist(&self, task: &AiTask) -> Result<String> {
        let job = Job::Assist { task: task.clone() };
        match self.run(&job, &mut RunCtl::default())? {
            JobOutput::Text(t) => Ok(t),
            _ => Err(unexpected("assist")),
        }
    }
}

/// Demo/test engine: fictional, deterministic English answers, no subprocess
/// (fix/assist answers exist only for demo screens; real ones come from the agent).
#[derive(Default)]
pub struct FixtureAi;

fn fixture_priority(m: &MailInput) -> MailPriority {
    let score = if m.needs_reply { 70 } else { 20 };
    MailPriority {
        id: m.id.clone(),
        score,
        priority: jobs::priority_for_score(score),
        why: if m.needs_reply {
            "Waiting for your reply.".into()
        } else {
            "Nothing urgent.".into()
        },
    }
}

fn fixture_draft(m: &MailInput) -> String {
    let first = m.from.name.split_whitespace().next().unwrap_or("there");
    format!("Hi {first},\n\nThanks for your email. I'll get back to you shortly.\n\nBest regards")
}

fn fixture_brief(ctx: &Context) -> Brief {
    let replies = ctx.mail.iter().filter(|m| m.needs_reply).count();
    let first_reply = ctx.mail.iter().find(|m| m.needs_reply);
    Brief {
        text: format!(
            "{} meetings today, {replies} emails waiting for a reply and {} pull requests open.",
            ctx.events.len(),
            ctx.pull_requests.len()
        ),
        priorities: first_reply
            .map(|m| BriefPriority {
                title: format!("Reply to {}", m.from.name),
                why: Some("They are waiting for your answer.".into()),
                item: Some(ItemRef::Mail(m.id.clone())),
            })
            .into_iter()
            .collect(),
        created: ctx.now,
    }
}

impl FixtureAi {
    /// A canned answer for any job (demo mode for the runner's consumers).
    pub fn output(&self, job: &Job) -> JobOutput {
        match job {
            Job::Prioritize { mail } => {
                JobOutput::Priorities(mail.iter().map(fixture_priority).collect())
            }
            Job::MailInsight { mail } => JobOutput::MailInsight(MailInsight {
                summary: format!("{} writes about \"{}\".", mail.from.name, mail.subject),
                key_points: Vec::new(),
                needs_reply: mail.needs_reply,
                suggested_action: mail.needs_reply.then(|| "Reply today.".into()),
                priority: Priority::Normal,
            }),
            Job::DraftReply { mail, .. } => JobOutput::Draft(fixture_draft(mail)),
            Job::DayOverview { ctx } => JobOutput::Overview(fixture_brief(ctx)),
            Job::Fix { task, focus, .. } => JobOutput::Plan(ActionPlan {
                summary: format!("Suggested plan for: {task}"),
                actions: vec![ProposedAction {
                    kind: ActionKind::Other,
                    title: "Review the suggestion".into(),
                    detail: None,
                    item: focus.clone(),
                    draft: None,
                }],
            }),
            Job::Assist { task } => JobOutput::Text(match task.action {
                AiAction::Summarize => format!("Summary of \"{}\": nothing urgent.", task.title),
                AiAction::DraftReply => "Hi,\n\nThanks, I'll get back to you shortly.".into(),
                AiAction::Review => format!("Review notes for \"{}\": looks fine.", task.title),
                AiAction::Fix => format!("Next step for \"{}\": reply today.", task.title),
            }),
        }
    }
}

impl AiEngine for FixtureAi {
    fn prioritize(&self, mail: &[MailItem]) -> Result<Vec<Insight>> {
        let now = Utc::now();
        Ok(mail
            .iter()
            .map(|m| fixture_priority(&MailInput::from(m)).into_insight(now))
            .collect())
    }
    fn draft_reply(&self, mail: &MailItem, _body: &str) -> Result<String> {
        Ok(fixture_draft(&MailInput::from(mail)))
    }
    fn brief(&self, ctx: &AiContext<'_>) -> Result<Brief> {
        Ok(fixture_brief(&Context::from_ai_context(ctx)))
    }
    fn assist(&self, task: &AiTask) -> Result<String> {
        match self.output(&Job::Assist { task: task.clone() }) {
            JobOutput::Text(t) => Ok(t),
            _ => Err(unexpected("assist")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use daily_core::fixtures;

    #[test]
    fn fixture_outputs_cover_every_job_in_english() {
        let f = FixtureAi;
        let mail = mail_inputs(&fixtures::mail());
        let ctx = Context {
            mail: mail.clone(),
            events: event_inputs(&fixtures::events()),
            pull_requests: fixtures::pull_requests(),
            issues: vec![],
            now: fixtures::now(),
        };
        let mut jobs = vec![
            Job::Prioritize { mail: mail.clone() },
            Job::MailInsight {
                mail: mail[0].clone(),
            },
            Job::DraftReply {
                mail: mail[0].clone(),
                instructions: None,
            },
            Job::DayOverview { ctx: ctx.clone() },
            Job::Fix {
                task: "Clear my inbox".into(),
                focus: None,
                ctx,
            },
        ];
        for action in AiAction::ALL {
            jobs.push(Job::Assist {
                task: AiTask {
                    item: ItemRef::Mail(mail[0].id.clone()),
                    action,
                    title: "Contract".into(),
                    context: String::new(),
                    extra: String::new(),
                },
            });
        }
        for j in &jobs {
            let out = f.output(j);
            // Every output serialises (the app may persist or forward it).
            let json = serde_json::to_string(&out).unwrap();
            assert!(!language::looks_non_english(&json), "{json}");
        }
        match f.output(&jobs[0]) {
            JobOutput::Priorities(p) => assert_eq!(p.len(), mail.len()),
            o => panic!("{o:?}"),
        }
    }

    #[test]
    fn fixture_engine_trait() {
        let mail = fixtures::mail();
        assert_eq!(FixtureAi.prioritize(&mail).unwrap().len(), mail.len());
        assert!(
            FixtureAi
                .draft_reply(&mail[0], "")
                .unwrap()
                .starts_with("Hi ")
        );
        let b = FixtureAi.brief(&AiContext::default()).unwrap();
        assert!(b.text.contains("meetings today"));
    }
}
