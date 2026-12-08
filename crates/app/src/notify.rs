//! Desktop notifications and the dock badge for agent requests. Owner: dd-gh.
//!
//! A `daily-notify` thread looks at the activity list once per [`POLL`]
//! (its own store connection; no IO on the UI thread), lets
//! [`daily_notify::Notifier`] decide which banners to show, posts them, and
//! publishes the dock badge count. [`ui_stream`] hands badge changes and banner
//! clicks to the UI, which sets the badge on the main thread and opens the
//! clicked request; the UI reports window focus ([`set_app_active`]).
//!
//! The setting (`daily notifications on|off`) is re-read on every look, so it
//! applies to a running app at once. Tests, snapshots, benchmarks and fixture
//! mode use the quiet backend and never start the thread.

use daily_core::Result;
use daily_notify::{Backend, Entry, Notifier, Policy, SETTING_KEY, State};
use daily_store::Store;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// How often the thread looks at the activity list.
pub const POLL: Duration = Duration::from_secs(1);

/// What the activity model says right now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Feed {
    pub entries: Vec<Entry>,
    /// Finished (done/failed) requests the user has not opened yet.
    pub unseen_finished: u32,
    pub needs_you: u32,
}

/// Source of the activity list (the store in the app, a fake in tests).
pub trait ActivityFeed: Send {
    fn read(&self, store: &Store) -> Result<Feed>;
}

/// The persisted activity list (outbox + results).
pub struct StoreFeed;

impl ActivityFeed for StoreFeed {
    fn read(&self, store: &Store) -> Result<Feed> {
        activity_from_store(store)
    }
}

/// Reads the activity model from the store.
// The activity list API lands with dd-link's v0.4.0 model; until then
// there is nothing to read.
fn activity_from_store(_store: &Store) -> Result<Feed> {
    Ok(Feed::default())
}

// ---------------------------------------------------------------------------
// Shared state between the thread and the UI
// ---------------------------------------------------------------------------

static APP_ACTIVE: AtomicBool = AtomicBool::new(true);
/// Badge count to show; `u32::MAX` = nothing published yet.
static BADGE: AtomicU32 = AtomicU32::new(u32::MAX);

fn backend_cell() -> &'static OnceLock<Arc<dyn Backend>> {
    static B: OnceLock<Arc<dyn Backend>> = OnceLock::new();
    &B
}

/// The process backend (quiet until [`init`] ran).
fn backend() -> Arc<dyn Backend> {
    backend_cell()
        .get()
        .cloned()
        .unwrap_or_else(|| Arc::new(daily_notify::Quiet))
}

/// Create the backend once at startup (`quiet` for tests, snapshots, bench
/// and fixture mode). Installs the banner click delegate.
pub fn init(quiet: bool) {
    let _ = backend_cell().set(Arc::from(daily_notify::backend(quiet)));
}

/// The UI reports window focus: no banners while Daily is frontmost.
pub fn set_app_active(active: bool) {
    APP_ACTIVE.store(active, Ordering::Relaxed);
}

/// What the notify stream tells the UI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiEvent {
    /// New dock badge count (apply on the main thread).
    Badge(u32),
    /// A banner was clicked: open this request (empty = summary banner).
    Clicked(String),
}

/// Main thread only: set the dock badge to `n` (0 clears it).
pub fn set_badge(n: u32) {
    backend().set_badge(daily_notify::badge_label(n, true).as_deref());
}

/// The UI subscription: badge changes and banner clicks, checked every
/// 250 ms on a small thread (no work on the UI thread until something changed).
pub fn ui_stream() -> impl iced::futures::Stream<Item = UiEvent> {
    iced::stream::channel(
        4,
        async |mut out: iced::futures::channel::mpsc::Sender<UiEvent>| {
            use iced::futures::{SinkExt, StreamExt};
            let (tx, mut rx) = iced::futures::channel::mpsc::unbounded::<UiEvent>();
            let clicks = daily_notify::clicks();
            let _ = std::thread::Builder::new()
                .name("daily-notify-ui".into())
                .spawn(move || {
                    let mut last = None;
                    loop {
                        let n = BADGE.load(Ordering::Relaxed);
                        if n != u32::MAX && last != Some(n) {
                            last = Some(n);
                            if tx.unbounded_send(UiEvent::Badge(n)).is_err() {
                                return;
                            }
                        }
                        if let Some(c) = &clicks {
                            while let Ok(id) = c.try_recv() {
                                if tx.unbounded_send(UiEvent::Clicked(id)).is_err() {
                                    return;
                                }
                            }
                        }
                        std::thread::sleep(Duration::from_millis(250));
                    }
                });
            while let Some(ev) = rx.next().await {
                if out.send(ev).await.is_err() {
                    return;
                }
            }
        },
    )
}

// ---------------------------------------------------------------------------
// The thread
// ---------------------------------------------------------------------------

/// One look: decide and post. Returns the banners posted and the badge count.
pub fn look(
    store: &Store,
    feed: &dyn ActivityFeed,
    notifier: &mut Notifier,
    backend: &dyn Backend,
    app_active: bool,
    agent: &str,
) -> Result<(Vec<daily_notify::Note>, u32)> {
    let enabled = daily_notify::enabled_from(store.get_kv(SETTING_KEY)?.as_deref());
    let f = feed.read(store)?;
    let notes = notifier.observe(
        &f.entries,
        Policy {
            enabled,
            app_active,
        },
        agent,
    );
    for n in &notes {
        backend.post(n);
    }
    let count = if enabled {
        daily_notify::badge_count(f.unseen_finished, f.needs_you)
    } else {
        0
    };
    Ok((notes, count))
}

/// The `daily-notify` thread body (never returns).
pub fn run(store: Store) {
    let mut notifier = Notifier::new();
    let backend = backend();
    loop {
        let agent = crate::agent::agent_name();
        if let Ok((_, count)) = look(
            &store,
            &StoreFeed,
            &mut notifier,
            backend.as_ref(),
            APP_ACTIVE.load(Ordering::Relaxed),
            &agent,
        ) {
            BADGE.store(count, Ordering::Relaxed);
        }
        std::thread::sleep(POLL);
    }
}

/// `daily notifications status` (also part of `daily status`).
pub fn status_json(store: &Store) -> Result<Value> {
    let enabled = daily_notify::enabled_from(store.get_kv(SETTING_KEY)?.as_deref());
    let f = StoreFeed.read(store)?;
    Ok(json!({
        "notifications": if enabled { "on" } else { "off" },
        "badge": if enabled { daily_notify::badge_count(f.unseen_finished, f.needs_you) } else { 0 },
        "banners": "inside Daily.app only (macOS asks for permission on the first one); the dock badge works in any build",
        "change": "daily notifications on|off",
    }))
}

/// The entry for one request (used by the store feed).
pub fn entry(request_id: &str, title: &str, state: &str, summary: Option<&str>) -> Entry {
    Entry {
        request_id: request_id.to_owned(),
        title: title.to_owned(),
        state: State::parse(state),
        summary: summary.map(str::to_owned),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct Fake(Mutex<Feed>);
    impl ActivityFeed for Fake {
        fn read(&self, _: &Store) -> Result<Feed> {
            Ok(self.0.lock().unwrap().clone())
        }
    }

    #[derive(Default)]
    struct Recorder(Mutex<Vec<String>>);
    impl Backend for Recorder {
        fn post(&self, n: &daily_notify::Note) {
            self.0.lock().unwrap().push(n.title.clone());
        }
        fn set_badge(&self, _: Option<&str>) {}
        fn banners_available(&self) -> bool {
            true
        }
    }

    fn feed(state: &str, unseen: u32, needs: u32) -> Feed {
        Feed {
            entries: vec![entry("r1", "Adding note to Example Site", state, None)],
            unseen_finished: unseen,
            needs_you: needs,
        }
    }

    #[test]
    fn finished_request_posts_one_banner_and_sets_badge() {
        let store = Store::open_in_memory().unwrap();
        let f = Fake(Mutex::new(feed("running", 0, 0)));
        let rec = Recorder::default();
        let mut n = Notifier::new();
        look(&store, &f, &mut n, &rec, false, "Agent").unwrap();
        *f.0.lock().unwrap() = feed("done", 1, 0);
        look(&store, &f, &mut n, &rec, false, "Agent").unwrap();
        let (_, badge) = look(&store, &f, &mut n, &rec, false, "Agent").unwrap();
        assert_eq!(
            *rec.0.lock().unwrap(),
            ["Done: Adding note to Example Site"]
        );
        assert_eq!(badge, 1);
    }

    #[test]
    fn setting_off_silences_banners_and_badge() {
        let store = Store::open_in_memory().unwrap();
        store.set_kv(SETTING_KEY, "off").unwrap();
        let f = Fake(Mutex::new(feed("running", 0, 0)));
        let rec = Recorder::default();
        let mut n = Notifier::new();
        look(&store, &f, &mut n, &rec, false, "Agent").unwrap();
        *f.0.lock().unwrap() = feed("needs_you", 0, 1);
        let (_, badge) = look(&store, &f, &mut n, &rec, false, "Agent").unwrap();
        assert!(rec.0.lock().unwrap().is_empty());
        assert_eq!(badge, 0);
        let v = status_json(&store).unwrap();
        assert_eq!(v["notifications"], "off");
        assert_eq!(v["badge"], 0);
    }

    #[test]
    fn frontmost_app_gets_no_banner() {
        let store = Store::open_in_memory().unwrap();
        let f = Fake(Mutex::new(feed("running", 0, 0)));
        let rec = Recorder::default();
        let mut n = Notifier::new();
        look(&store, &f, &mut n, &rec, true, "Agent").unwrap();
        *f.0.lock().unwrap() = feed("failed", 1, 0);
        look(&store, &f, &mut n, &rec, true, "Agent").unwrap();
        assert!(rec.0.lock().unwrap().is_empty());
    }

    #[test]
    fn status_defaults_to_on() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(status_json(&store).unwrap()["notifications"], "on");
    }
}
