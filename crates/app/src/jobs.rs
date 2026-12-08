//! One-shot background jobs the UI starts: fetch a mail body, run a
//! "Låt AI fixa" task, open a link. Each runs on its own short-lived thread;
//! the UI awaits a oneshot channel, so nothing blocks the event loop.

use crate::runtime::fixtures_mode;
use daily_core::{AiAction, AiEngine, AiTask, Insight, ItemRef, MailItem, MailSource};
use iced::futures::channel::oneshot;

/// Longest mail body handed to the AI (chars).
const MAX_BODY_CHARS: usize = 8_000;

fn mail_source() -> Box<dyn MailSource> {
    if fixtures_mode() {
        Box::new(daily_mail::FixtureMail)
    } else {
        Box::new(daily_mail::LocalMail::discover())
    }
}

fn ai_engine() -> Box<dyn AiEngine> {
    if fixtures_mode() {
        Box::new(daily_ai::FixtureAi)
    } else {
        Box::new(daily_ai::ClaudeCli::default())
    }
}

async fn on_thread<T: Send + 'static>(
    name: &str,
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = oneshot::channel();
    std::thread::Builder::new()
        .name(name.to_owned())
        .spawn(move || {
            let _ = tx.send(f());
        })
        .map_err(|e| e.to_string())?;
    rx.await.map_err(|_| "avbrutet".to_owned())?
}

/// Plain-text body of one mail (reading pane).
pub async fn mail_body(id: String) -> Result<String, String> {
    on_thread("daily-job-body", move || {
        mail_source().body(&id).map_err(|e| e.to_string())
    })
    .await
}

#[derive(Debug, Clone)]
pub struct AiJob {
    pub task: AiTask,
    /// Set for mail items: lets the job fetch the body and draft a reply.
    pub mail: Option<MailItem>,
}

#[derive(Debug, Clone)]
pub struct AiOutcome {
    pub text: String,
    /// The mail's insight with the new draft, already persisted to the store.
    pub insight: Option<Insight>,
}

/// Run one "Låt AI fixa" task. Mail replies go through `draft_reply` (and the
/// draft is saved on the mail's insight); everything else through `assist`.
pub async fn ai(job: AiJob) -> Result<AiOutcome, String> {
    on_thread("daily-job-ai", move || {
        let (mail_src, ai) = (mail_source(), ai_engine());
        let AiJob { mut task, mail } = job;
        let body = mail.as_ref().map(|m| {
            mail_src
                .body(&m.id)
                .map(|b| truncate(&b, MAX_BODY_CHARS).to_owned())
                .unwrap_or_else(|_| m.snippet.clone())
        });
        let text = match (&mail, &body, task.action) {
            (Some(m), Some(b), AiAction::DraftReply) => {
                ai.draft_reply(m, &with_instructions(b, &task.extra))
            }
            _ => {
                if let Some(b) = &body {
                    task.context.push_str("\n\n");
                    task.context.push_str(b);
                }
                ai.assist(&task)
            }
        }
        .map_err(|e| e.to_string())?;
        let insight = match (&task.item, task.action) {
            (ItemRef::Mail(_), AiAction::DraftReply) => save_draft(&task.item, &text),
            _ => None,
        };
        Ok(AiOutcome { text, insight })
    })
    .await
}

/// Persist a reply draft on the mail's existing insight (if it has one).
fn save_draft(item: &ItemRef, draft: &str) -> Option<Insight> {
    let mut store = daily_store::Store::open(&daily_store::default_path()).ok()?;
    let mut ins = store.insight(item).ok()??;
    ins.draft = Some(draft.to_owned());
    store.put_insights(std::slice::from_ref(&ins)).ok()?;
    Some(ins)
}

/// The user's extra words ride along with the body `draft_reply` gets.
fn with_instructions(body: &str, extra: &str) -> String {
    let extra = extra.trim();
    if extra.is_empty() {
        body.to_owned()
    } else {
        format!("{body}\n\n[Instruktion från användaren till svarsutkastet: {extra}]")
    }
}

fn truncate(s: &str, max: usize) -> &str {
    match s.char_indices().nth(max) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

/// Only `https://` links are opened, in the default browser.
pub fn is_openable(url: &str) -> bool {
    url.starts_with("https://") && !url.chars().any(char::is_whitespace)
}

/// Open a link with macOS `open` (spawned; never waited on by the UI).
pub fn open_url(url: &str) {
    if !is_openable(url) {
        return;
    }
    let url = url.to_owned();
    let _ = std::thread::Builder::new()
        .name("daily-open".into())
        .spawn(move || {
            if let Ok(mut c) = std::process::Command::new("/usr/bin/open")
                .arg(&url)
                .spawn()
            {
                let _ = c.wait();
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_links_open() {
        assert!(is_openable("https://github.com/example/daily/pull/42"));
        assert!(!is_openable("http://example.com"));
        assert!(!is_openable("file:///etc/passwd"));
        assert!(!is_openable("https://x y"));
        assert!(!is_openable("-a Calculator"));
    }

    #[test]
    fn draft_instructions_are_appended() {
        assert_eq!(with_instructions("Hej", "  "), "Hej");
        assert!(with_instructions("Hej", "kort").ends_with("kort]"));
    }

    #[test]
    fn truncate_is_char_safe() {
        assert_eq!(truncate("åäö", 2), "åä");
        assert_eq!(truncate("ab", 5), "ab");
    }
}
