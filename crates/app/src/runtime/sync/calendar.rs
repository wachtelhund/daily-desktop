//! Calendar sync task. Owner: dd-cal (EventKit lives in `crates/calendar`).

use super::{Ctx, SyncTask};
use chrono::Duration as Dur;
use daily_core::{CalendarSource, Result, SourceKind, SyncEvent, Window};
use std::time::Duration;

/// Synced range: from local midnight today, this many days ahead.
pub const DAYS_AHEAD: i64 = 14;

struct CalendarTask {
    source: Box<dyn CalendarSource>,
}

pub fn task(fixtures: bool) -> Box<dyn SyncTask> {
    let source: Box<dyn CalendarSource> = if fixtures {
        Box::new(daily_calendar::FixtureCalendar)
    } else {
        Box::new(daily_calendar::EventKitCalendar)
    };
    Box::new(CalendarTask { source })
}

impl SyncTask for CalendarTask {
    fn kind(&self) -> SourceKind {
        SourceKind::Calendar
    }

    fn interval(&self) -> Duration {
        Duration::from_secs(300)
    }

    fn run(&mut self, ctx: &mut Ctx<'_>) -> Result<u32> {
        let today = daily_calendar::today_and_tomorrow(chrono::Local::now());
        let w = Window {
            from: today.from - Dur::days(1),
            to: today.from + Dur::days(DAYS_AHEAD),
        };
        let v = self.source.events(w)?;
        ctx.store.put_events(&v)?;
        let n = v.len() as u32;
        (ctx.emit)(SyncEvent::Events(v));
        Ok(n)
    }
}
