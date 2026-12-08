//! In-memory [`EventBackend`] for tests and demos. Never touches EventKit.

use std::sync::mpsc::{self, Receiver};
use std::sync::{Mutex, MutexGuard};

use chrono::Duration;
use daily_core::{Attendance, Result, Window, fixtures};

use crate::{Access, CalendarInfo, ChangeHub, Changes, EventBackend, RawEvent};

/// A calendar store held in memory. Mutations notify subscribers, like
/// `EKEventStoreChangedNotification` does for the real store.
pub struct MemoryCalendar {
    state: Mutex<State>,
    hub: ChangeHub,
}

struct State {
    access: Access,
    /// What a pending prompt resolves to.
    grant: Access,
    requests: u32,
    calendars: Vec<CalendarInfo>,
    events: Vec<RawEvent>,
}

impl MemoryCalendar {
    /// An empty store with the given authorization. A prompt (when
    /// `NotDetermined`) is answered with full access; see [`Self::answer_prompt_with`].
    pub fn new(access: Access) -> Self {
        Self {
            state: Mutex::new(State {
                access,
                grant: Access::FullAccess,
                requests: 0,
                calendars: Vec::new(),
                events: Vec::new(),
            }),
            hub: ChangeHub::default(),
        }
    }

    /// Fictional data around `daily_core::fixtures::now()`: two calendars,
    /// the core fixture events, an all-day event and a daily recurring stand-up.
    pub fn with_fixtures() -> Self {
        let m = Self::new(Access::FullAccess);
        {
            let mut s = m.lock();
            s.calendars = vec![
                CalendarInfo {
                    id: "cal-work".to_owned(),
                    title: "Arbete".to_owned(),
                    source: "Lokalt".to_owned(),
                    color: Some("#00f0ff".to_owned()),
                    subscribed: false,
                },
                CalendarInfo {
                    id: "cal-home".to_owned(),
                    title: "Hem".to_owned(),
                    source: "Lokalt".to_owned(),
                    color: Some("#ff2bd6".to_owned()),
                    subscribed: false,
                },
            ];
            let mut events: Vec<RawEvent> = fixtures::events()
                .into_iter()
                .map(|e| RawEvent {
                    identifier: e.id,
                    calendar_id: "cal-work".to_owned(),
                    calendar_title: e.calendar,
                    calendar_color: Some("#00f0ff".to_owned()),
                    title: e.title,
                    start: e.start,
                    end: e.end,
                    all_day: e.all_day,
                    location: e.location,
                    url: e.video_url,
                    notes: None,
                    recurring: false,
                    attendees: 3,
                    attendance: e.attendance,
                })
                .collect();
            let base = fixtures::now();
            events.push(RawEvent {
                identifier: "fixture-allday".to_owned(),
                calendar_id: "cal-home".to_owned(),
                calendar_title: "Hem".to_owned(),
                calendar_color: Some("#ff2bd6".to_owned()),
                title: "Tvättstugan".to_owned(),
                start: base - Duration::hours(2),
                end: base + Duration::hours(22),
                all_day: true,
                location: None,
                url: None,
                notes: None,
                recurring: false,
                attendees: 0,
                attendance: Attendance::Accepted,
            });
            for day in 0..5 {
                let start = base + Duration::days(day) + Duration::minutes(30);
                events.push(RawEvent {
                    identifier: "fixture-standup".to_owned(),
                    calendar_id: "cal-work".to_owned(),
                    calendar_title: "Arbete".to_owned(),
                    calendar_color: Some("#00f0ff".to_owned()),
                    title: "Stand-up".to_owned(),
                    start,
                    end: start + Duration::minutes(15),
                    all_day: false,
                    location: Some("https://meet.example.zoom.us/j/1".to_owned()),
                    url: None,
                    notes: None,
                    recurring: true,
                    attendees: 6,
                    attendance: Attendance::Accepted,
                });
            }
            s.events = events;
        }
        m
    }

    pub fn set_access(&self, access: Access) {
        self.lock().access = access;
        self.hub.notify();
    }

    /// What the simulated prompt resolves to (default: full access).
    pub fn answer_prompt_with(&self, access: Access) {
        self.lock().grant = access;
    }

    /// How many times the prompt was requested.
    pub fn access_requests(&self) -> u32 {
        self.lock().requests
    }

    pub fn add_calendar(&self, cal: CalendarInfo) {
        self.lock().calendars.push(cal);
        self.hub.notify();
    }

    pub fn add_event(&self, e: RawEvent) {
        self.lock().events.push(e);
        self.hub.notify();
    }

    pub fn clear_events(&self) {
        self.lock().events.clear();
        self.hub.notify();
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl EventBackend for MemoryCalendar {
    fn access(&self) -> Access {
        self.lock().access
    }

    fn request_access(&self) -> Receiver<Access> {
        let (tx, rx) = mpsc::channel();
        let answer = {
            let mut s = self.lock();
            if s.access == Access::NotDetermined {
                s.requests += 1;
                s.access = s.grant;
            }
            s.access
        };
        self.hub.notify();
        let _ = tx.send(answer);
        rx
    }

    fn binary(&self) -> String {
        "Daily.app".to_owned()
    }

    fn calendars(&self) -> Result<Vec<CalendarInfo>> {
        Ok(self.lock().calendars.clone())
    }

    fn fetch(&self, w: Window) -> Result<Vec<RawEvent>> {
        Ok(self
            .lock()
            .events
            .iter()
            .filter(|e| e.end >= w.from && e.start < w.to)
            .cloned()
            .collect())
    }

    fn subscribe(&self) -> Changes {
        self.hub.subscribe()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CalendarExt;
    use daily_core::{CalendarSource, Error, Permission};

    fn around_now(days: i64) -> Window {
        let now = fixtures::now();
        Window {
            from: now - Duration::days(1),
            to: now + Duration::days(days),
        }
    }

    #[test]
    fn denied_is_a_typed_permission_error() {
        for access in [Access::Denied, Access::Restricted, Access::WriteOnly] {
            let m = MemoryCalendar::with_fixtures();
            m.set_access(access);
            match m.events(around_now(7)) {
                Err(Error::PermissionDenied { permission, binary }) => {
                    assert_eq!(permission, Permission::Calendar);
                    assert_eq!(binary, "Daily.app");
                }
                other => panic!("{access:?}: {other:?}"),
            }
            assert_eq!(m.access_requests(), 0, "no prompt once decided");
        }
    }

    #[test]
    fn undetermined_prompts_once_and_returns_error_meanwhile() {
        let m = MemoryCalendar::with_fixtures();
        m.set_access(Access::NotDetermined);
        m.answer_prompt_with(Access::FullAccess);
        let changes = m.subscribe();
        assert!(matches!(
            m.events(around_now(7)),
            Err(Error::PermissionDenied { .. })
        ));
        assert_eq!(m.access_requests(), 1);
        assert!(changes.take(), "granting access signals a change");
        // The next sync (triggered by that change) succeeds.
        assert!(!m.events(around_now(7)).unwrap().is_empty());
        assert_eq!(m.access_requests(), 1);
    }

    #[test]
    fn denied_prompt_stays_denied() {
        let m = MemoryCalendar::with_fixtures();
        m.set_access(Access::NotDetermined);
        m.answer_prompt_with(Access::Denied);
        assert_eq!(m.request_access().recv().unwrap(), Access::Denied);
        assert!(m.events(around_now(7)).is_err());
    }

    #[test]
    fn fixtures_cover_details_and_recurrence() {
        let m = MemoryCalendar::with_fixtures();
        let v = m.detailed(around_now(7)).unwrap();
        let standups: Vec<_> = v.iter().filter(|d| d.event.title == "Stand-up").collect();
        assert_eq!(standups.len(), 5);
        let ids: std::collections::HashSet<_> = standups.iter().map(|d| &d.event.id).collect();
        assert_eq!(ids.len(), 5, "occurrence ids are unique");
        assert!(standups.iter().all(|d| d.event.video_url.is_some()));
        assert!(standups.iter().all(|d| d.attendee_count == 6));
        assert!(v.iter().any(|d| d.event.all_day));
        assert!(v.windows(2).all(|w| w[0].event.start <= w[1].event.start));

        let cals = m.calendar_list().unwrap();
        assert_eq!(cals.len(), 2);
        assert_eq!(cals[0].title, "Arbete");
    }

    #[test]
    fn day_and_week_ranges() {
        let m = MemoryCalendar::new(Access::FullAccess);
        let date = fixtures::now().with_timezone(&chrono::Local).date_naive();
        let day = crate::range::day(date);
        let mut e = RawEvent {
            identifier: "a".to_owned(),
            calendar_id: "c".to_owned(),
            calendar_title: "C".to_owned(),
            calendar_color: None,
            title: "Mitt på dagen".to_owned(),
            start: day.from + Duration::hours(12),
            end: day.from + Duration::hours(13),
            all_day: false,
            location: None,
            url: None,
            notes: None,
            recurring: false,
            attendees: 0,
            attendance: Attendance::Accepted,
        };
        m.add_event(e.clone());
        e.identifier = "b".to_owned();
        e.start += Duration::days(8);
        e.end += Duration::days(8);
        m.add_event(e);
        assert_eq!(m.day(date).unwrap().len(), 1);
        assert_eq!(m.week(date).unwrap().len(), 1);
        assert_eq!(m.day(date + Duration::days(8)).unwrap().len(), 1);
    }

    #[test]
    fn mutations_signal_changes() {
        let m = MemoryCalendar::new(Access::FullAccess);
        let changes = m.subscribe();
        assert!(!changes.take());
        m.clear_events();
        assert!(changes.wait_settled(std::time::Duration::from_millis(5)));
    }
}
