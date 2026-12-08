//! Mail sync task. Owner: dd-mail (swap `LocalMail` internals in `crates/mail`).

use super::{Ctx, SyncTask};
use daily_core::{MailSource, Result, SourceKind, SyncEvent};
use std::time::Duration;

/// Newest inbox messages kept in sync.
pub const LIMIT: usize = 500;

struct MailTask {
    source: Box<dyn MailSource>,
}

pub fn task(fixtures: bool) -> Box<dyn SyncTask> {
    let source: Box<dyn MailSource> = if fixtures {
        Box::new(daily_mail::FixtureMail)
    } else {
        Box::new(daily_mail::LocalMail::discover())
    };
    Box::new(MailTask { source })
}

impl SyncTask for MailTask {
    fn kind(&self) -> SourceKind {
        SourceKind::Mail
    }

    fn interval(&self) -> Duration {
        Duration::from_secs(120)
    }

    fn run(&mut self, ctx: &mut Ctx<'_>) -> Result<u32> {
        // `recent` is the current inbox view: a full result, so replace.
        let v = self.source.recent(LIMIT)?;
        ctx.store.put_mail(&v)?;
        let n = v.len() as u32;
        (ctx.emit)(SyncEvent::Mail(v));
        Ok(n)
    }
}
