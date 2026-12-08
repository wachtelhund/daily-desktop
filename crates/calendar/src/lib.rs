//! Calendar source.
//!
//! Layers, from the OS up:
//!
//! - [`EventBackend`]: the raw store. [`EventKitCalendar`] reads EventKit
//!   through `objc2-event-kit` on one dedicated thread (macOS only);
//!   [`MemoryCalendar`] is an in-memory backend for tests and demos.
//! - Pure logic in this file: access checks, mapping [`RawEvent`] to the
//!   domain [`CalendarEvent`], unique ids for recurring occurrences, video link
//!   detection, sorting and window filtering. It is tested against
//!   [`MemoryCalendar`] only; tests never touch the real calendar.
//! - [`CalendarExt`]: the range API (`detailed`, `day`, `week`) for any backend,
//!   and `daily_core::CalendarSource` for the sync worker.
//!
//! Access: the **Calendar** permission (full access) must be held by the binary
//! that runs EventKit: `Daily.app` (see `scripts/bundle.sh`, which embeds
//! `NSCalendarsFullAccessUsageDescription`), or the terminal app when `daily`
//! runs inside one. When access is missing, every call returns
//! [`Error::PermissionDenied`] with `permission: Calendar` and the binary that
//! needs it. If the user has not been asked yet, the first call also starts the
//! system prompt in the background; it never blocks waiting for the answer.
//!
//! Live updates: [`EventBackend::subscribe`] returns a [`Changes`] stream that
//! fires on `EKEventStoreChangedNotification` (also sent when access is granted).
//!
//! Read-only: nothing here writes to the calendar.
//!
//! [`FixtureCalendar`] serves `daily_core::fixtures::events()` for the demo mode.

use std::collections::HashSet;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::NaiveDate;
use daily_core::{
    Attendance, CalendarEvent, CalendarSource, Error, Permission, Result, Timestamp, Window,
    fixtures,
};

#[cfg(target_os = "macos")]
mod eventkit;
mod memory;
pub mod range;

#[cfg(target_os = "macos")]
pub use eventkit::EventKitCalendar;
pub use memory::MemoryCalendar;
pub use range::{day, today_and_tomorrow, week};

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

/// Authorization state for events, as EventKit reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// The user has not been asked yet.
    NotDetermined,
    /// Blocked by a device policy (MDM, parental controls).
    Restricted,
    Denied,
    /// May add events but not read them: not enough for Daily.
    WriteOnly,
    FullAccess,
}

impl Access {
    pub fn can_read(self) -> bool {
        self == Access::FullAccess
    }
}

/// One calendar (EventKit `EKCalendar`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarInfo {
    /// `calendarIdentifier`.
    pub id: String,
    pub title: String,
    /// The account it belongs to (`EKSource.title`), e.g. "iCloud".
    pub source: String,
    /// `#rrggbb`.
    pub color: Option<String>,
    pub subscribed: bool,
}

/// An event as the backend reads it, before mapping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawEvent {
    /// `eventIdentifier`; shared by every occurrence of a recurring event.
    pub identifier: String,
    pub calendar_id: String,
    pub calendar_title: String,
    /// `#rrggbb`.
    pub calendar_color: Option<String>,
    pub title: String,
    pub start: Timestamp,
    pub end: Timestamp,
    pub all_day: bool,
    pub location: Option<String>,
    /// The event's URL field.
    pub url: Option<String>,
    /// Only scanned for a video link; never stored or logged.
    pub notes: Option<String>,
    pub recurring: bool,
    /// Number of invitees (EventKit `attendees`), 0 for a private event.
    pub attendees: u32,
    pub attendance: Attendance,
}

/// A mapped event plus the fields the domain type does not carry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventDetail {
    pub event: CalendarEvent,
    pub calendar_id: String,
    /// `#rrggbb`.
    pub calendar_color: Option<String>,
    pub attendee_count: u32,
}

// ---------------------------------------------------------------------------
// Backend trait
// ---------------------------------------------------------------------------

/// A raw calendar store. All methods are blocking and run on worker threads.
pub trait EventBackend: Send + Sync {
    /// Current authorization, without prompting.
    fn access(&self) -> Access;
    /// Ask the user for full access. Returns at once; the receiver gets the
    /// outcome when the user answers. A no-op when access is already decided.
    fn request_access(&self) -> Receiver<Access>;
    /// The binary that must hold the Calendar permission, for error messages.
    fn binary(&self) -> String {
        responsible_binary()
    }
    /// All event calendars. Requires full access.
    fn calendars(&self) -> Result<Vec<CalendarInfo>>;
    /// Raw events overlapping `window`, in any order. Requires full access.
    fn fetch(&self, window: Window) -> Result<Vec<RawEvent>>;
    /// A stream that fires when the store changes.
    fn subscribe(&self) -> Changes;
}

/// The range API, for every backend.
pub trait CalendarExt: EventBackend {
    /// Mapped events overlapping `window`, sorted by start (all-day first),
    /// then end, then title. Recurring occurrences get unique ids.
    fn detailed(&self, window: Window) -> Result<Vec<EventDetail>> {
        ensure_access(self)?;
        Ok(map_events(self.fetch(window)?, window))
    }

    /// Events of one local day.
    fn day(&self, date: NaiveDate) -> Result<Vec<EventDetail>> {
        self.detailed(range::day(date))
    }

    /// Events of the ISO week (Monday to Sunday, local time) containing `date`.
    fn week(&self, date: NaiveDate) -> Result<Vec<EventDetail>> {
        self.detailed(range::week(date))
    }

    /// Calendars, sorted by account and title.
    fn calendar_list(&self) -> Result<Vec<CalendarInfo>> {
        ensure_access(self)?;
        let mut v = self.calendars()?;
        v.sort_by(|a, b| (&a.source, &a.title).cmp(&(&b.source, &b.title)));
        Ok(v)
    }

    /// `CalendarSource::events` for this backend.
    fn events_in(&self, window: Window) -> Result<Vec<CalendarEvent>> {
        Ok(self
            .detailed(window)?
            .into_iter()
            .map(|d| d.event)
            .collect())
    }
}

impl<B: EventBackend + ?Sized> CalendarExt for B {}

/// `Ok` with full access; otherwise the typed permission error. When the user
/// has not been asked yet, the system prompt is started (not awaited).
pub fn ensure_access<B: EventBackend + ?Sized>(b: &B) -> Result<()> {
    match b.access() {
        Access::FullAccess => Ok(()),
        Access::NotDetermined => {
            drop(b.request_access());
            Err(permission_error(b))
        }
        Access::Denied | Access::Restricted | Access::WriteOnly => Err(permission_error(b)),
    }
}

fn permission_error<B: EventBackend + ?Sized>(b: &B) -> Error {
    Error::PermissionDenied {
        permission: Permission::Calendar,
        binary: b.binary(),
    }
}

impl CalendarSource for MemoryCalendar {
    fn events(&self, window: Window) -> Result<Vec<CalendarEvent>> {
        self.events_in(window)
    }
}

#[cfg(target_os = "macos")]
impl CalendarSource for EventKitCalendar {
    fn events(&self, window: Window) -> Result<Vec<CalendarEvent>> {
        self.events_in(window)
    }
}

/// The `macos-local` calendar provider (opt-in: `daily sources enable calendar --provider macos-local`).
impl daily_core::CalendarProvider for EventKitCalendar {
    fn provider(&self) -> daily_core::ProviderId {
        daily_core::ProviderId::MacosLocal
    }
}

/// Non-macOS builds: EventKit does not exist; the source is never configured.
#[cfg(not(target_os = "macos"))]
#[derive(Debug, Default, Clone, Copy)]
pub struct EventKitCalendar;

#[cfg(not(target_os = "macos"))]
impl CalendarSource for EventKitCalendar {
    fn events(&self, _window: Window) -> Result<Vec<CalendarEvent>> {
        Err(Error::NotConfigured(daily_core::SourceKind::Calendar))
    }
}

// ---------------------------------------------------------------------------
// Change stream
// ---------------------------------------------------------------------------

/// Fires when the calendar store changes. Bursts are coalesced: at most one
/// pending signal is kept, so a slow consumer never builds a backlog.
pub struct Changes {
    rx: Receiver<()>,
}

impl Changes {
    /// Blocks until the next change. `false` when the backend is gone.
    pub fn wait(&self) -> bool {
        self.rx.recv().is_ok()
    }

    /// `Some(true)` on a change, `Some(false)` on timeout, `None` when closed.
    pub fn wait_timeout(&self, timeout: Duration) -> Option<bool> {
        match self.rx.recv_timeout(timeout) {
            Ok(()) => Some(true),
            Err(RecvTimeoutError::Timeout) => Some(false),
            Err(RecvTimeoutError::Disconnected) => None,
        }
    }

    /// Waits for a change, then until the store has been quiet for `quiet`
    /// (EventKit sends several notifications per edit). `false` when closed.
    pub fn wait_settled(&self, quiet: Duration) -> bool {
        if !self.wait() {
            return false;
        }
        loop {
            match self.wait_timeout(quiet) {
                Some(true) => continue,
                Some(false) => return true,
                None => return false,
            }
        }
    }

    /// Non-blocking: was there a change since the last call?
    pub fn take(&self) -> bool {
        self.rx.try_recv().is_ok()
    }
}

/// Fan-out of change signals to every live [`Changes`].
#[derive(Clone, Default)]
pub struct ChangeHub {
    subs: Arc<Mutex<Vec<SyncSender<()>>>>,
}

impl ChangeHub {
    pub fn subscribe(&self) -> Changes {
        let (tx, rx) = mpsc::sync_channel(1);
        self.lock().push(tx);
        Changes { rx }
    }

    /// Signal every subscriber; drops the ones that went away.
    pub fn notify(&self) {
        self.lock()
            .retain(|tx| !matches!(tx.try_send(()), Err(TrySendError::Disconnected(()))));
    }

    pub fn subscribers(&self) -> usize {
        self.lock().len()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<SyncSender<()>>> {
        // A panic while holding this lock cannot leave the Vec inconsistent.
        self.subs.lock().unwrap_or_else(|e| e.into_inner())
    }
}

// ---------------------------------------------------------------------------
// Pure mapping
// ---------------------------------------------------------------------------

/// Map, de-duplicate, filter to `window` and sort.
pub fn map_events(raw: Vec<RawEvent>, window: Window) -> Vec<EventDetail> {
    let mut seen = HashSet::with_capacity(raw.len());
    let mut out: Vec<EventDetail> = raw
        .into_iter()
        .filter(|e| overlaps(e.start, e.end, window))
        .map(map_event)
        .filter(|d| seen.insert(d.event.id.clone()))
        .collect();
    out.sort_by(|a, b| {
        let (a, b) = (&a.event, &b.event);
        a.start
            .cmp(&b.start)
            .then(b.all_day.cmp(&a.all_day))
            .then(a.end.cmp(&b.end))
            .then(a.title.cmp(&b.title))
    });
    out
}

/// Half-open overlap; a zero-length event counts when it starts inside.
fn overlaps(start: Timestamp, end: Timestamp, w: Window) -> bool {
    if end <= start {
        start >= w.from && start < w.to
    } else {
        end > w.from && start < w.to
    }
}

fn map_event(e: RawEvent) -> EventDetail {
    let id = event_id(&e.identifier, e.recurring, e.start);
    let video_url = [e.location.as_deref(), e.url.as_deref(), e.notes.as_deref()]
        .into_iter()
        .flatten()
        .find_map(find_video_url);
    let location = e
        .location
        .map(|l| l.trim().to_owned())
        .filter(|l| !l.is_empty());
    let title = match e.title.trim() {
        "" => "(utan titel)".to_owned(),
        t => t.to_owned(),
    };
    EventDetail {
        event: CalendarEvent {
            id,
            calendar: e.calendar_title,
            title,
            start: e.start,
            end: e.end.max(e.start),
            all_day: e.all_day,
            location,
            video_url,
            attendance: e.attendance,
        },
        calendar_id: e.calendar_id,
        calendar_color: e.calendar_color,
        attendee_count: e.attendees,
    }
}

/// Unique, stable id: `eventIdentifier`, plus `@<unix start>` for an
/// occurrence of a recurring event (they all share one identifier).
pub fn event_id(identifier: &str, recurring: bool, start: Timestamp) -> String {
    if recurring {
        format!("{identifier}@{}", start.timestamp())
    } else {
        identifier.to_owned()
    }
}

/// Hosts recognised as video meetings (exact host or any subdomain).
const VIDEO_HOSTS: &[&str] = &[
    "zoom.us",
    "zoom.com",
    "meet.google.com",
    "teams.microsoft.com",
    "teams.live.com",
    "webex.com",
    "whereby.com",
    "facetime.apple.com",
    "meet.jit.si",
    "around.co",
    "gotomeeting.com",
    "chime.aws",
];

/// The first video meeting link in free text (location, URL field or notes).
pub fn find_video_url(text: &str) -> Option<String> {
    text.split(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '(' | ')'))
        .map(|t| t.trim_end_matches(['.', ',', ';', ':', '!', '?', ']']))
        .find(|t| is_video_url(t))
        .map(str::to_owned)
}

fn is_video_url(token: &str) -> bool {
    let rest = match token.split_once("://") {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("https") => rest,
        _ => return false,
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = authority.rsplit('@').next().unwrap_or_default();
    let host = host
        .split(':')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    VIDEO_HOSTS.iter().any(|h| {
        host == *h
            || host
                .strip_suffix(h)
                .is_some_and(|prefix| prefix.ends_with('.'))
    })
}

/// The user's own participation, from EventKit's participant status code
/// (`EKParticipantStatus`) of the attendee marked as the current user.
pub fn attendance_from_status(status: isize) -> Attendance {
    match status {
        2 => Attendance::Accepted,
        3 => Attendance::Declined,
        4 => Attendance::Tentative,
        // Delegated / Completed / InProcess: treat as handled.
        5..=7 => Attendance::Accepted,
        // Unknown / Pending.
        _ => Attendance::NeedsAction,
    }
}

/// `#rrggbb` from RGB(A) or grey(A) components in 0..=1.
pub fn hex_color(components: &[f64]) -> Option<String> {
    let (r, g, b) = match components {
        [r, g, b, ..] => (*r, *g, *b),
        [w] | [w, _] => (*w, *w, *w),
        [] => return None,
    };
    let byte = |c: f64| (c.clamp(0.0, 1.0) * 255.0).round() as u8;
    Some(format!("#{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b)))
}

/// The binary macOS attributes the Calendar permission to: the enclosing
/// `.app` bundle, or the terminal app when an unbundled binary runs inside one.
pub fn responsible_binary() -> String {
    let exe = std::env::current_exe().ok();
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let tidy = |p: &std::path::Path| match home.as_deref().and_then(|h| p.strip_prefix(h).ok()) {
        Some(rel) => format!("~/{}", rel.display()),
        None => p.display().to_string(),
    };
    if let Some(exe) = exe.as_deref() {
        if let Some(app) = exe
            .ancestors()
            .find(|p| p.extension().is_some_and(|x| x == "app"))
        {
            return tidy(app);
        }
        let name = tidy(exe);
        return match std::env::var("TERM_PROGRAM") {
            Ok(term) if !term.is_empty() => format!("{name} (via the terminal app {term})"),
            _ => name,
        };
    }
    "daily".to_owned()
}

// ---------------------------------------------------------------------------
// Demo source
// ---------------------------------------------------------------------------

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

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone, Utc};

    fn t(h: i64) -> Timestamp {
        Utc.with_ymd_and_hms(2026, 12, 8, 0, 0, 0).unwrap() + Duration::hours(h)
    }

    fn raw(id: &str, start_h: i64, len_h: i64) -> RawEvent {
        RawEvent {
            identifier: id.to_owned(),
            calendar_id: "cal-1".to_owned(),
            calendar_title: "Arbete".to_owned(),
            calendar_color: Some("#ff2bd6".to_owned()),
            title: format!("Event {id}"),
            start: t(start_h),
            end: t(start_h + len_h),
            all_day: false,
            location: None,
            url: None,
            notes: None,
            recurring: false,
            attendees: 0,
            attendance: Attendance::Accepted,
        }
    }

    fn win(from_h: i64, to_h: i64) -> Window {
        Window {
            from: t(from_h),
            to: t(to_h),
        }
    }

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
    fn maps_filters_and_sorts() {
        let mut allday = raw("d", 0, 24);
        allday.all_day = true;
        let out = map_events(
            vec![
                raw("late", 10, 1),
                raw("outside", 30, 1),
                raw("early", 9, 1),
                allday,
                raw("before", -5, 2),
                raw("spans-start", -1, 2),
            ],
            win(0, 24),
        );
        let ids: Vec<_> = out.iter().map(|d| d.event.id.as_str()).collect();
        assert_eq!(ids, ["spans-start", "d", "early", "late"]);
        assert_eq!(out[0].calendar_color.as_deref(), Some("#ff2bd6"));
    }

    #[test]
    fn window_is_half_open() {
        let out = map_events(
            vec![raw("at-end", 24, 1), raw("ends-at-start", -1, 1)],
            win(0, 24),
        );
        assert!(out.is_empty());
        let zero = map_events(vec![raw("point", 3, 0)], win(0, 24));
        assert_eq!(zero.len(), 1);
    }

    #[test]
    fn recurring_occurrences_get_unique_ids() {
        let mut a = raw("weekly", 9, 1);
        a.recurring = true;
        let mut b = a.clone();
        b.start = t(9 + 24);
        b.end = t(10 + 24);
        let out = map_events(vec![a, b], win(0, 48));
        assert_eq!(out.len(), 2);
        assert_ne!(out[0].event.id, out[1].event.id);
        assert!(out[0].event.id.starts_with("weekly@"));
        // Duplicate rows for the same occurrence collapse.
        let dup = map_events(vec![raw("x", 1, 1), raw("x", 1, 1)], win(0, 24));
        assert_eq!(dup.len(), 1);
    }

    #[test]
    fn blank_title_and_location_are_cleaned() {
        let mut e = raw("x", 1, 1);
        e.title = "  ".to_owned();
        e.location = Some("   ".to_owned());
        let d = &map_events(vec![e], win(0, 24))[0];
        assert_eq!(d.event.title, "(utan titel)");
        assert_eq!(d.event.location, None);
    }

    #[test]
    fn video_links_are_found() {
        assert_eq!(
            find_video_url("Join: <https://example.zoom.us/j/123?pwd=x>."),
            Some("https://example.zoom.us/j/123?pwd=x".to_owned())
        );
        assert_eq!(
            find_video_url("Rum 4 / https://meet.google.com/abc-defg-hij"),
            Some("https://meet.google.com/abc-defg-hij".to_owned())
        );
        assert!(find_video_url("https://notzoom.us/j/1").is_none());
        assert!(find_video_url("http://zoom.us/j/1").is_none());
        assert!(find_video_url("https://example.com/zoom.us").is_none());
        assert!(find_video_url("Konferensrum Ada").is_none());

        let mut e = raw("v", 1, 1);
        e.location = Some("Kontoret".to_owned());
        e.notes = Some("Länk: https://teams.microsoft.com/l/meetup-join/abc".to_owned());
        let d = &map_events(vec![e], win(0, 24))[0];
        assert_eq!(
            d.event.video_url.as_deref(),
            Some("https://teams.microsoft.com/l/meetup-join/abc")
        );
        assert_eq!(d.event.location.as_deref(), Some("Kontoret"));
    }

    #[test]
    fn attendance_codes() {
        assert_eq!(attendance_from_status(2), Attendance::Accepted);
        assert_eq!(attendance_from_status(3), Attendance::Declined);
        assert_eq!(attendance_from_status(4), Attendance::Tentative);
        assert_eq!(attendance_from_status(1), Attendance::NeedsAction);
        assert_eq!(attendance_from_status(0), Attendance::NeedsAction);
    }

    #[test]
    fn colors_to_hex() {
        assert_eq!(hex_color(&[1.0, 0.0, 0.5, 1.0]).as_deref(), Some("#ff0080"));
        assert_eq!(hex_color(&[0.5, 1.0]).as_deref(), Some("#808080"));
        assert_eq!(hex_color(&[2.0, -1.0, 0.0]).as_deref(), Some("#ff0000"));
        assert_eq!(hex_color(&[]), None);
    }

    #[test]
    fn change_hub_coalesces_and_prunes() {
        let hub = ChangeHub::default();
        let a = hub.subscribe();
        let b = hub.subscribe();
        hub.notify();
        hub.notify();
        assert!(a.take());
        assert!(!a.take(), "bursts coalesce into one signal");
        drop(b);
        hub.notify();
        assert_eq!(hub.subscribers(), 1);
        assert_eq!(
            a.wait_timeout(std::time::Duration::from_millis(10)),
            Some(true)
        );
        assert_eq!(
            a.wait_timeout(std::time::Duration::from_millis(5)),
            Some(false)
        );
    }

    #[test]
    fn responsible_binary_is_not_empty() {
        assert!(!responsible_binary().is_empty());
    }
}
