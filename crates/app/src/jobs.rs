//! One-shot background jobs the UI starts: fetch a mail body, run a
//! "Let AI fix it" request (streamed), open a link. Each runs on its own short-lived thread;
//! the UI awaits a oneshot channel, so nothing blocks the event loop.

use crate::runtime::fixtures_mode;
use daily_core::{Insight, ItemRef, MailItem, MailProvider};
use iced::futures::channel::oneshot;

/// Longest mail body handed to the AI (chars).
const MAX_BODY_CHARS: usize = 8_000;

fn mail_source() -> Box<dyn MailProvider> {
    // agent-bridge (pushed bodies) by default; macos-local when chosen.
    crate::providers::mail_source(fixtures_mode())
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
    rx.await.map_err(|_| "cancelled".to_owned())?
}

/// Plain-text body of one mail (reading pane).
pub async fn mail_body(id: String) -> Result<String, String> {
    on_thread("daily-job-body", move || {
        mail_source().body(&id).map_err(|e| e.to_string())
    })
    .await
}

/// What the "Let AI fix it" sheet asks for.
#[derive(Debug, Clone)]
pub enum AiRequest {
    /// A reply draft for one mail, streamed as it is written.
    Draft {
        mail: MailItem,
        instructions: Option<String>,
    },
    /// A free-text task -> summary + proposed actions. Never executes anything.
    Fix {
        task: String,
        focus: Option<ItemRef>,
        ctx: daily_ai::Context,
    },
}

/// Progress of one sheet request, in order: any number of `Partial`, then
/// exactly one of `Draft` / `Plan` / `Failed`.
#[derive(Debug, Clone)]
pub enum AiEvent {
    /// A streamed text delta; append it.
    Partial(String),
    Draft {
        text: String,
        /// The mail insight with the new draft saved (store already updated).
        insight: Option<Insight>,
    },
    Plan(daily_ai::ActionPlan),
    Failed(String),
}

/// Run `req` on its own thread; events stream back. Cancel with the token
/// (closing the sheet kills the `claude` process). Lazy: the thread starts
/// only when the runtime polls the stream (never in unit tests).
pub fn ai_stream(
    req: AiRequest,
) -> (
    daily_ai::CancelToken,
    impl iced::futures::Stream<Item = AiEvent>,
) {
    let cancel = daily_ai::CancelToken::new();
    let token = cancel.clone();
    let stream = iced::stream::channel(
        64,
        async move |mut out: iced::futures::channel::mpsc::Sender<AiEvent>| {
            use iced::futures::{SinkExt, StreamExt};
            let (tx, mut rx) = iced::futures::channel::mpsc::unbounded();
            let spawned = std::thread::Builder::new()
                .name("daily-job-ai".into())
                .spawn(move || {
                    let send = |e: AiEvent| {
                        let _ = tx.unbounded_send(e);
                    };
                    send(run_request(req, cancel, &send));
                });
            if let Err(e) = spawned {
                let _ = out.send(AiEvent::Failed(e.to_string())).await;
                return;
            }
            while let Some(e) = rx.next().await {
                if out.send(e).await.is_err() {
                    return;
                }
            }
        },
    );
    (token, stream)
}

fn run_request(req: AiRequest, cancel: daily_ai::CancelToken, send: &dyn Fn(AiEvent)) -> AiEvent {
    let job = match req {
        AiRequest::Draft { mail, instructions } => {
            let body = mail_source()
                .body(&mail.id)
                .map(|b| truncate(&b, MAX_BODY_CHARS).to_owned())
                .unwrap_or_else(|_| mail.snippet.clone());
            daily_ai::Job::DraftReply {
                mail: daily_ai::MailInput::from(&mail).with_body(body),
                instructions,
            }
        }
        AiRequest::Fix { task, focus, ctx } => daily_ai::Job::Fix { task, focus, ctx },
    };
    let out = if fixtures_mode() {
        fixture_run(&job, &cancel, send)
    } else {
        let cli = crate::runtime::sync::ai::claude_cli();
        let mut on_partial = |d: &str| send(AiEvent::Partial(d.to_owned()));
        let mut ctl = daily_ai::RunCtl {
            cancel,
            fresh: true,
            on_partial: Some(&mut on_partial),
        };
        cli.run(&job, &mut ctl).map_err(|e| e.to_string())
    };
    match out {
        Ok(daily_ai::JobOutput::Draft(text)) => {
            let insight = match &job {
                daily_ai::Job::DraftReply { mail, .. } => {
                    save_draft(&ItemRef::Mail(mail.id.clone()), &text)
                }
                _ => None,
            };
            AiEvent::Draft { text, insight }
        }
        Ok(daily_ai::JobOutput::Plan(p)) => AiEvent::Plan(p),
        Ok(_) => AiEvent::Failed("unexpected answer from the AI".into()),
        Err(e) => AiEvent::Failed(e),
    }
}

/// Demo mode: the fixture answer, streamed in small chunks.
fn fixture_run(
    job: &daily_ai::Job,
    cancel: &daily_ai::CancelToken,
    send: &dyn Fn(AiEvent),
) -> Result<daily_ai::JobOutput, String> {
    let out = daily_ai::FixtureAi.output(job);
    let text = match &out {
        daily_ai::JobOutput::Draft(t) => t.clone(),
        daily_ai::JobOutput::Plan(p) => p.summary.clone(),
        _ => String::new(),
    };
    let words: Vec<&str> = text.split_inclusive(' ').collect();
    for chunk in words.chunks(3) {
        if cancel.is_cancelled() {
            return Err("cancelled".into());
        }
        std::thread::sleep(std::time::Duration::from_millis(40));
        send(AiEvent::Partial(chunk.concat()));
    }
    Ok(out)
}

fn save_draft(item: &ItemRef, draft: &str) -> Option<Insight> {
    let mut store = daily_store::Store::open(&daily_store::default_path()).ok()?;
    let mut ins = store.insight(item).ok()??;
    ins.draft = Some(draft.to_owned());
    store.put_insights(std::slice::from_ref(&ins)).ok()?;
    Some(ins)
}

/// The user's extra words ride along with the body `draft_reply` gets.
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
    fn truncate_is_char_safe() {
        assert_eq!(truncate("éèê", 2), "éè");
        assert_eq!(truncate("ab", 5), "ab");
    }
}
