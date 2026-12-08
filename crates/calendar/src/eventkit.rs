//! EventKit backend (macOS). Read-only.
//!
//! EventKit objects are not `Send`, so one dedicated thread (`daily-eventkit`)
//! owns the process-wide `EKEventStore` and answers commands over a channel.
//! Callers wait with a bounded timeout. The thread starts on first use, so
//! startup never pays for it.
//!
//! This is the only module in the workspace that needs `unsafe`: the
//! `objc2-event-kit` bindings mark every Objective-C call as unsafe. Each call
//! below passes valid, retained objects and reads values only.
#![allow(unsafe_code)]

use std::collections::HashMap;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use block2::RcBlock;
use chrono::DateTime;
use daily_core::{Attendance, Error, Result, Timestamp, Window};
use objc2::rc::{Retained, autoreleasepool};
use objc2::runtime::{Bool, NSObjectProtocol};
use objc2::sel;
use objc2_core_graphics::CGColor;
use objc2_event_kit::{
    EKAuthorizationStatus, EKCalendar, EKEntityType, EKEvent, EKEventStore,
    EKEventStoreChangedNotification,
};
use objc2_foundation::{NSDate, NSError, NSNotification, NSNotificationCenter};

use crate::{
    Access, CalendarInfo, ChangeHub, Changes, EventBackend, RawEvent, attendance_from_status,
    hex_color,
};

/// Upper bound for one EventKit query (a year of events takes well under 1 s).
const CALL_TIMEOUT: Duration = Duration::from_secs(30);

/// The system calendar store through EventKit. Cheap to construct and copy:
/// every instance shares one store on one background thread.
#[derive(Debug, Default, Clone, Copy)]
pub struct EventKitCalendar;

impl EventKitCalendar {
    pub fn new() -> Self {
        Self
    }

    /// Ask for full access and wait up to `timeout` for the user's answer.
    /// For CLI use (`daily`, the dump example); the sync worker never waits.
    pub fn request_access_blocking(&self, timeout: Duration) -> Access {
        match self.request_access().recv_timeout(timeout) {
            Ok(a) => a,
            Err(_) => status(),
        }
    }
}

impl EventBackend for EventKitCalendar {
    fn access(&self) -> Access {
        status()
    }

    fn request_access(&self) -> Receiver<Access> {
        let (tx, rx) = mpsc::channel();
        let current = status();
        if current != Access::NotDetermined {
            let _ = tx.send(current);
            return rx;
        }
        if let Ok(w) = worker() {
            let _ = w.tx.send(Cmd::RequestAccess(tx));
        }
        rx
    }

    fn calendars(&self) -> Result<Vec<CalendarInfo>> {
        call(Cmd::Calendars)
    }

    fn fetch(&self, window: Window) -> Result<Vec<RawEvent>> {
        call(|tx| Cmd::Fetch(window, tx))
    }

    fn subscribe(&self) -> Changes {
        match worker() {
            Ok(w) => w.hub.subscribe(),
            // No thread, no notifications: a stream that never fires.
            Err(_) => ChangeHub::default().subscribe(),
        }
    }
}

// ---------------------------------------------------------------------------
// Worker thread
// ---------------------------------------------------------------------------

enum Cmd {
    Calendars(Sender<Vec<CalendarInfo>>),
    Fetch(Window, Sender<Vec<RawEvent>>),
    RequestAccess(Sender<Access>),
}

struct Worker {
    tx: Sender<Cmd>,
    hub: ChangeHub,
}

fn worker() -> Result<&'static Worker> {
    static WORKER: OnceLock<std::result::Result<Worker, String>> = OnceLock::new();
    WORKER
        .get_or_init(|| {
            let (tx, rx) = mpsc::channel();
            let hub = ChangeHub::default();
            let thread_hub = hub.clone();
            std::thread::Builder::new()
                .name("daily-eventkit".to_owned())
                .spawn(move || run(rx, thread_hub))
                .map_err(|e| e.to_string())?;
            Ok(Worker { tx, hub })
        })
        .as_ref()
        .map_err(|e| Error::Command(format!("could not start the EventKit thread: {e}")))
}

fn call<T>(make: impl FnOnce(Sender<T>) -> Cmd) -> Result<T> {
    let w = worker()?;
    let (tx, rx) = mpsc::channel();
    w.tx.send(make(tx))
        .map_err(|_| Error::Command("the EventKit thread has stopped".to_owned()))?;
    rx.recv_timeout(CALL_TIMEOUT).map_err(|e| match e {
        RecvTimeoutError::Timeout => Error::Timeout(CALL_TIMEOUT),
        RecvTimeoutError::Disconnected => Error::Command("EventKit query failed".to_owned()),
    })
}

fn run(rx: Receiver<Cmd>, hub: ChangeHub) {
    // Observe every store's change notification (including the one sent when
    // access is granted). With no queue, the block runs on the posting thread;
    // `notify` only does a non-blocking channel send.
    let center = NSNotificationCenter::defaultCenter();
    let notify_hub = hub.clone();
    let block = RcBlock::new(move |_n: NonNull<NSNotification>| notify_hub.notify());
    // SAFETY: the name is EventKit's constant; the block is 'static and only
    // touches thread-safe state. The token is kept for the thread's lifetime.
    let _observer = unsafe {
        center.addObserverForName_object_queue_usingBlock(
            Some(EKEventStoreChangedNotification),
            None,
            None,
            &block,
        )
    };

    let requesting = Arc::new(AtomicBool::new(false));
    // (store, created with full access)
    let mut store: Option<(Retained<EKEventStore>, bool)> = None;

    for cmd in rx {
        autoreleasepool(|_| {
            let full = status() == Access::FullAccess;
            // A store created before access was granted can stay empty; make a
            // fresh one once access exists.
            if store.as_ref().is_none_or(|(_, had)| full && !had) {
                // SAFETY: plain allocation of a new store.
                store = Some((unsafe { EKEventStore::new() }, full));
            }
            let Some((s, _)) = store.as_ref() else {
                return;
            };
            match cmd {
                Cmd::Calendars(reply) => {
                    let _ = reply.send(if full { calendars(s) } else { Vec::new() });
                }
                Cmd::Fetch(w, reply) => {
                    let _ = reply.send(if full { fetch(s, w) } else { Vec::new() });
                }
                Cmd::RequestAccess(reply) => request(s, reply, &requesting),
            }
        });
    }
}

fn status() -> Access {
    // SAFETY: class method, no arguments besides a valid entity type.
    let s = unsafe { EKEventStore::authorizationStatusForEntityType(EKEntityType::Event) };
    match s {
        EKAuthorizationStatus::FullAccess => Access::FullAccess,
        EKAuthorizationStatus::WriteOnly => Access::WriteOnly,
        EKAuthorizationStatus::Denied => Access::Denied,
        EKAuthorizationStatus::Restricted => Access::Restricted,
        _ => Access::NotDetermined,
    }
}

fn request(s: &EKEventStore, reply: Sender<Access>, requesting: &Arc<AtomicBool>) {
    if status() != Access::NotDetermined || requesting.swap(true, Ordering::AcqRel) {
        // Decided already, or a prompt is on screen: answer with what we know.
        let _ = reply.send(status());
        return;
    }
    let flag = Arc::clone(requesting);
    let done = RcBlock::new(move |_granted: Bool, _err: *mut NSError| {
        flag.store(false, Ordering::Release);
        let _ = reply.send(status());
    });
    let ptr = RcBlock::as_ptr(&done);
    // SAFETY: `ptr` is a valid heap block; EventKit copies (retains) it.
    // macOS 14+ has the full-access API; older systems use the legacy call.
    unsafe {
        if s.respondsToSelector(sel!(requestFullAccessToEventsWithCompletion:)) {
            s.requestFullAccessToEventsWithCompletion(ptr);
        } else {
            // The pre-14 API is deprecated but is the only one older systems have.
            #[allow(deprecated)]
            s.requestAccessToEntityType_completion(EKEntityType::Event, ptr);
        }
    }
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

fn calendars(s: &EKEventStore) -> Vec<CalendarInfo> {
    // SAFETY: read-only getters on objects retained by the returned array.
    unsafe {
        s.calendarsForEntityType(EKEntityType::Event)
            .iter()
            .map(|c| CalendarInfo {
                id: c.calendarIdentifier().to_string(),
                title: c.title().to_string(),
                source: c
                    .source()
                    .map(|x| x.title().to_string())
                    .unwrap_or_default(),
                color: calendar_color(&c),
                subscribed: c.isSubscribed(),
            })
            .collect()
    }
}

fn fetch(s: &EKEventStore, w: Window) -> Vec<RawEvent> {
    let from = NSDate::dateWithTimeIntervalSince1970(seconds(w.from));
    let to = NSDate::dateWithTimeIntervalSince1970(seconds(w.to));
    // SAFETY: the predicate comes from this store's own factory method, as
    // `eventsMatchingPredicate` requires.
    let events = unsafe {
        let pred = s.predicateForEventsWithStartDate_endDate_calendars(&from, &to, None);
        s.eventsMatchingPredicate(&pred)
    };
    let mut cals: HashMap<String, (String, Option<String>)> = HashMap::new();
    events.iter().map(|e| raw_event(&e, &mut cals)).collect()
}

fn raw_event(e: &EKEvent, cals: &mut HashMap<String, (String, Option<String>)>) -> RawEvent {
    // SAFETY: read-only getters on a retained event and its retained children.
    unsafe {
        let identifier = e
            .eventIdentifier()
            .map(|s| s.to_string())
            .unwrap_or_else(|| e.calendarItemIdentifier().to_string());
        let (calendar_id, calendar_title, calendar_color) = match e.calendar() {
            Some(c) => {
                let id = c.calendarIdentifier().to_string();
                let (title, color) = cals
                    .entry(id.clone())
                    .or_insert_with(|| (c.title().to_string(), calendar_color(&c)))
                    .clone();
                (id, title, color)
            }
            None => (String::new(), String::new(), None),
        };
        let attendees = e.attendees();
        let attendee_count = attendees.as_ref().map_or(0, |a| a.count());
        let organizer_is_me = e.organizer().is_some_and(|o| o.isCurrentUser());
        let my_status = attendees.as_ref().and_then(|a| {
            a.iter()
                .find(|p| p.isCurrentUser())
                .map(|p| p.participantStatus().0)
        });
        let attendance = if organizer_is_me {
            Attendance::Organizer
        } else {
            my_status.map_or(Attendance::Accepted, attendance_from_status)
        };
        RawEvent {
            identifier,
            calendar_id,
            calendar_title,
            calendar_color,
            title: e.title().to_string(),
            start: timestamp(&e.startDate()),
            end: timestamp(&e.endDate()),
            all_day: e.isAllDay(),
            location: e.location().map(|s| s.to_string()),
            url: e
                .URL()
                .and_then(|u| u.absoluteString())
                .map(|s| s.to_string()),
            notes: if e.hasNotes() {
                e.notes().map(|s| s.to_string())
            } else {
                None
            },
            recurring: e.hasRecurrenceRules() || e.isDetached(),
            attendees: u32::try_from(attendee_count).unwrap_or(u32::MAX),
            attendance,
        }
    }
}

fn calendar_color(c: &EKCalendar) -> Option<String> {
    // SAFETY: CGColor getter on a retained calendar.
    let cg = unsafe { c.CGColor() }?;
    let n = CGColor::number_of_components(Some(&cg));
    let p = CGColor::components(Some(&cg));
    if p.is_null() || n == 0 || n > 5 {
        return None;
    }
    // SAFETY: CoreGraphics returns `n` contiguous components that live as long
    // as `cg`, which is retained for this scope.
    let comps = unsafe { std::slice::from_raw_parts(p, n) };
    // CGFloat is f64 on every 64-bit Mac.
    hex_color(comps)
}

fn seconds(t: Timestamp) -> f64 {
    t.timestamp() as f64 + f64::from(t.timestamp_subsec_millis()) / 1000.0
}

fn timestamp(d: &NSDate) -> Timestamp {
    let s = d.timeIntervalSince1970();
    DateTime::from_timestamp(s.round() as i64, 0).unwrap_or_default()
}
