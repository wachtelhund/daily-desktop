//! Calendar source.
//!
//! Real implementation (to do, owner of this crate): [`EventKitCalendar`] uses
//! EventKit through `objc2` / `objc2-event-kit` (`EKEventStore`,
//! `requestFullAccessToEventsWithCompletion`, `predicateForEventsWithStartDate`).
//! Needs the **Calendar** permission, requested by the `daily` binary itself
//! (the app bundle needs `NSCalendarsFullAccessUsageDescription`). Read-only.
//! Denied or restricted access must return `Error::PermissionDenied { permission:
//! Permission::Calendar, binary }` (the runtime shows it as `PermissionNeeded`).
//!
//! [`FixtureCalendar`] serves `daily_core::fixtures::events()`.

use daily_core::{CalendarEvent, CalendarSource, Error, Result, SourceKind, Window, fixtures};

/// EventKit-backed calendar. Stub until the objc2 bindings land.
#[derive(Default)]
pub struct EventKitCalendar;

impl CalendarSource for EventKitCalendar {
    fn events(&self, _window: Window) -> Result<Vec<CalendarEvent>> {
        Err(Error::NotConfigured(SourceKind::Calendar))
    }
}

/// Demo/test source.
#[derive(Default)]
pub struct FixtureCalendar;

impl CalendarSource for FixtureCalendar {
    fn events(&self, w: Window) -> Result<Vec<CalendarEvent>> {
        let mut v: Vec<_> = fixtures::events()
            .into_iter()
            .filter(|e| e.end > w.from && e.start < w.to)
            .collect();
        v.sort_by_key(|e| e.start);
        Ok(v)
    }
}

/// The window the overview shows: today and tomorrow (local midnight to midnight+2d).
pub fn today_and_tomorrow(now: chrono::DateTime<chrono::Local>) -> Window {
    use chrono::{Duration, TimeZone};
    let midnight = now
        .date_naive()
        .and_hms_opt(0, 0, 0)
        .expect("valid midnight");
    let from = chrono::Local
        .from_local_datetime(&midnight)
        .earliest()
        .unwrap_or(now)
        .with_timezone(&chrono::Utc);
    Window {
        from,
        to: from + Duration::days(2),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[test]
    fn fixture_filters_by_window() {
        let now = fixtures::now();
        let all = FixtureCalendar
            .events(Window {
                from: now - Duration::days(1),
                to: now + Duration::days(3),
            })
            .unwrap();
        assert_eq!(all.len(), fixtures::events().len());
        let today = FixtureCalendar
            .events(Window {
                from: now,
                to: now + Duration::hours(12),
            })
            .unwrap();
        assert!(today.len() < all.len());
        assert!(today.windows(2).all(|w| w[0].start <= w[1].start));
    }

    #[test]
    fn window_is_two_days() {
        let w = today_and_tomorrow(chrono::Local::now());
        assert_eq!(w.to - w.from, Duration::days(2));
    }
}
