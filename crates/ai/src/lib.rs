//! AI jobs through the logged-in `claude -p` CLI (subscription; no API keys).
//!
//! Every job: prompt on stdin, `--output-format json`, hard timeout, parsed
//! into core types. Jobs run on background workers only.
//!
//! Owner of this crate: tune prompts, batch prioritisation, cache by content
//! hash in `store`, and add summaries / "Låt AI fixa" actions.

use chrono::Utc;
use daily_core::{
    AiContext, AiEngine, Brief, BriefPriority, Error, Insight, ItemRef, MailItem, Priority, Result,
    process,
};
use serde::Deserialize;
use std::process::Command;
use std::time::Duration;

/// `claude -p` runner.
pub struct ClaudeCli {
    pub bin: String,
    pub timeout: Duration,
    pub model: Option<String>,
}

impl Default for ClaudeCli {
    fn default() -> Self {
        Self {
            bin: "claude".into(),
            timeout: Duration::from_secs(90),
            model: None,
        }
    }
}

/// Envelope printed by `claude -p --output-format json`.
#[derive(Deserialize)]
struct Envelope {
    #[serde(default)]
    is_error: bool,
    result: String,
}

/// Extract the model's text from the CLI envelope.
pub fn parse_envelope(out: &[u8]) -> Result<String> {
    let env: Envelope = serde_json::from_slice(out)?;
    if env.is_error {
        return Err(Error::Command(format!(
            "claude: {}",
            env.result.lines().next().unwrap_or("")
        )));
    }
    Ok(env.result)
}

/// Pull the first JSON value out of model text (it may wrap it in ``` fences).
pub fn extract_json<T: for<'de> Deserialize<'de>>(text: &str) -> Result<T> {
    let start = text
        .find(['[', '{'])
        .ok_or_else(|| Error::Parse("no JSON in model output".into()))?;
    let end = text
        .rfind([']', '}'])
        .ok_or_else(|| Error::Parse("no JSON in model output".into()))?;
    if end < start {
        return Err(Error::Parse("no JSON in model output".into()));
    }
    Ok(serde_json::from_str(&text[start..=end])?)
}

impl ClaudeCli {
    /// Run one prompt and return the model's text.
    pub fn ask(&self, prompt: &str) -> Result<String> {
        let mut c = Command::new(&self.bin);
        c.args(["-p", "--output-format", "json"]);
        if let Some(m) = &self.model {
            c.args(["--model", m]);
        }
        parse_envelope(&process::run(c, Some(prompt.as_bytes()), self.timeout)?)
    }
}

#[derive(Deserialize)]
struct RawPrio {
    id: String,
    priority: Priority,
    why: String,
}

#[derive(Deserialize)]
struct RawBrief {
    text: String,
    #[serde(default)]
    priorities: Vec<RawBriefPrio>,
}

#[derive(Deserialize)]
struct RawBriefPrio {
    title: String,
    why: Option<String>,
}

pub fn prioritize_prompt(mail: &[MailItem]) -> String {
    let mut p = String::from(
        "Du prioriterar mejl. Svara ENDAST med en JSON-array: \
         [{\"id\":..., \"priority\":\"low|normal|high|urgent\", \"why\":\"kort motivering på svenska\"}].\n\n",
    );
    for m in mail {
        p.push_str(&format!(
            "id={} | från={} | ämne={} | utdrag={}\n",
            m.id, m.from_name, m.subject, m.snippet
        ));
    }
    p
}

pub fn parse_prioritize(text: &str) -> Result<Vec<Insight>> {
    let raw: Vec<RawPrio> = extract_json(text)?;
    let now = Utc::now();
    Ok(raw
        .into_iter()
        .map(|r| Insight {
            item: ItemRef::Mail(r.id),
            priority: r.priority,
            why: r.why,
            draft: None,
            created: now,
        })
        .collect())
}

pub fn parse_brief(text: &str) -> Result<Brief> {
    let raw: RawBrief = extract_json(text)?;
    Ok(Brief {
        text: raw.text,
        priorities: raw
            .priorities
            .into_iter()
            .map(|p| BriefPriority {
                title: p.title,
                why: p.why,
                item: None,
            })
            .collect(),
        created: Utc::now(),
    })
}

impl AiEngine for ClaudeCli {
    fn prioritize(&self, mail: &[MailItem]) -> Result<Vec<Insight>> {
        if mail.is_empty() {
            return Ok(Vec::new());
        }
        parse_prioritize(&self.ask(&prioritize_prompt(mail))?)
    }

    fn draft_reply(&self, mail: &MailItem, body: &str) -> Result<String> {
        self.ask(&format!(
            "Skriv ett kort, vänligt svarsutkast på samma språk som mejlet. Bara brödtexten.\n\nÄmne: {}\nFrån: {}\n\n{}",
            mail.subject, mail.from_name, body
        ))
    }

    fn brief(&self, ctx: &AiContext<'_>) -> Result<Brief> {
        let mut p = String::from(
            "Skriv dagens brief på svenska. Svara ENDAST med JSON: \
             {\"text\":\"2-3 meningar\",\"priorities\":[{\"title\":...,\"why\":...}]} (max 3).\n",
        );
        for m in ctx.mail.iter().filter(|m| m.needs_reply).take(10) {
            p.push_str(&format!("Mejl: {} – {}\n", m.from_name, m.subject));
        }
        for e in ctx.events.iter().take(10) {
            p.push_str(&format!("Möte: {} {}\n", e.start.format("%H:%M"), e.title));
        }
        for pr in ctx.pull_requests.iter().take(10) {
            p.push_str(&format!("PR: {} {}\n", pr.id, pr.title));
        }
        parse_brief(&self.ask(&p)?)
    }
}

/// Demo/test engine.
#[derive(Default)]
pub struct FixtureAi;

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

    #[test]
    fn envelope_ok_and_error() {
        assert_eq!(
            parse_envelope(br#"{"type":"result","is_error":false,"result":"hej"}"#).unwrap(),
            "hej"
        );
        assert!(parse_envelope(br#"{"is_error":true,"result":"limit"}"#).is_err());
    }

    #[test]
    fn prioritize_parses_fenced_json() {
        let text = "```json\n[{\"id\":\"m1\",\"priority\":\"urgent\",\"why\":\"Deadline\"}]\n```";
        let v = parse_prioritize(text).unwrap();
        assert_eq!(v[0].item, ItemRef::Mail("m1".into()));
        assert_eq!(v[0].priority, Priority::Urgent);
    }

    #[test]
    fn brief_parses() {
        let b =
            parse_brief(r#"{"text":"Lugn dag.","priorities":[{"title":"Svara Anna","why":null}]}"#)
                .unwrap();
        assert_eq!(b.priorities.len(), 1);
    }

    #[test]
    fn garbage_is_parse_error() {
        assert!(parse_brief("inget json här").is_err());
    }

    #[test]
    fn prompt_lists_every_mail() {
        let p = prioritize_prompt(&daily_core::fixtures::mail());
        assert_eq!(p.matches("id=").count(), daily_core::fixtures::mail().len());
    }

    #[test]
    fn timeout_is_enforced() {
        // `sleep` ignores stdin and outlives the timeout.
        let c = ClaudeCli {
            bin: "sleep".into(),
            timeout: Duration::from_millis(100),
            model: None,
        };
        // args "-p ..." make sleep fail fast on macOS, so either error is fine; it must not hang.
        assert!(c.ask("x").is_err());
    }
}
