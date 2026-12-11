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
//! applies to a running app at once. So are quiet hours (Settings > Behavior,
//! `quiet_hours` in `~/.nod/preferences.json`): inside the window no banner and
//! no sound is posted, the badge still updates, and what finished meanwhile is
//! not replayed when the window ends. Owner of quiet hours: dd-cal. Tests, snapshots, benchmarks and fixture
//! mode use the quiet backend and never start the thread.

use daily_core::Result;
use daily_core::matters::{ActivityEntry, ActivityState};
use daily_core::preferences::Preferences;
use daily_notify::{Backend, Clock, Entry, Notifier, Policy, QuietHours, SETTING_KEY, State};
use daily_store::Store;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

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

/// The activity model (dd-link) as the notifier sees it.
fn activity_from_store(store: &Store) -> Result<Feed> {
    Ok(feed_except(
        &crate::agent::activity_in(store, chrono::Utc::now())?,
        &crate::snooze::snoozed(),
    ))
}

/// [`feed_of`], but "needs you" rows about a snoozed matter (v0.10.0) do not
/// count on the badge. Pure.
pub fn feed_except(list: &[ActivityEntry], snoozed: &std::collections::HashSet<String>) -> Feed {
    let mut f = feed_of(list);
    if !snoozed.is_empty() {
        let asleep = list
            .iter()
            .filter(|a| {
                a.retried_as.is_none()
                    && a.state == ActivityState::NeedsYou
                    && a.matter_id.as_ref().is_some_and(|m| snoozed.contains(m))
            })
            .count() as u32;
        f.needs_you = f.needs_you.saturating_sub(asleep);
    }
    f
}

/// Entries + badge inputs from the activity list. Pure.
///
/// A row that was run again (`retried_as`) is superseded by its retry: it
/// does not count on the badge (the retry does), so one task never counts twice.
/// A needs-you row answered later is recorded silently: the later request
/// announces itself.
pub fn feed_of(list: &[ActivityEntry]) -> Feed {
    let mut f = Feed::default();
    for a in list {
        let counts = a.retried_as.is_none();
        if counts && a.state.is_finished() && !a.seen {
            f.unseen_finished += 1;
        }
        if counts && a.state == ActivityState::NeedsYou {
            f.needs_you += 1;
        }
        f.entries.push(Entry {
            request_id: a.request_id.clone(),
            title: a.title.clone(),
            state: state_of(a.state),
            summary: a.summary.clone().or_else(|| a.delivery_error.clone()),
            silent: a.answered_later,
        });
    }
    f
}

fn state_of(s: ActivityState) -> State {
    match s {
        ActivityState::Queued => State::Queued,
        ActivityState::Sent => State::Sent,
        ActivityState::Running => State::Running,
        ActivityState::NeedsYou => State::NeedsYou,
        ActivityState::Done => State::Done,
        ActivityState::Failed => State::Failed,
    }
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
                                // Opening it from the banner counts as seen.
                                if !id.is_empty() {
                                    let _ =
                                        crate::agent::mark_seen(Some(std::slice::from_ref(&id)));
                                }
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

// ---------------------------------------------------------------------------
// Quiet hours
// ---------------------------------------------------------------------------

/// Quiet hours from the saved preferences, normalized exactly as
/// `crate::preferences::load` does, so the enforced window is the one
/// Settings > Behavior shows and the agent receives.
pub fn quiet_hours_of(p: &Preferences) -> QuietHours {
    let q = &p.quiet_hours;
    QuietHours::from_parts(q.enabled, Some(&q.start), Some(&q.end))
}

/// [`quiet_hours_of`] from preferences.json bytes (unreadable -> defaults, as
/// `crate::preferences::load`).
pub fn quiet_hours_from_json(bytes: &[u8]) -> QuietHours {
    let mut p: Preferences = serde_json::from_slice(bytes).unwrap_or_default();
    p.normalize();
    quiet_hours_of(&p)
}

/// The local time of day on this Mac.
pub fn local_clock() -> Clock {
    use chrono::Timelike;
    let t = chrono::Local::now().time();
    Clock::from_minutes(t.hour() * 60 + t.minute())
}

/// Quiet hours, re-read only when preferences.json changes (one `stat` per look).
pub struct QuietSource {
    path: PathBuf,
    stamp: Option<(SystemTime, u64)>,
    hours: QuietHours,
}

impl Default for QuietSource {
    fn default() -> Self {
        // The file daily-link's preferences store owns (tests: a temp file).
        Self::at(crate::preferences::path())
    }
}

impl QuietSource {
    pub fn at(path: PathBuf) -> Self {
        Self {
            path,
            stamp: None,
            hours: QuietHours::default(),
        }
    }

    pub fn current(&mut self) -> QuietHours {
        let path = &self.path;
        let stamp = std::fs::metadata(path)
            .ok()
            .and_then(|m| Some((m.modified().ok()?, m.len())));
        if stamp != self.stamp {
            self.stamp = stamp;
            self.hours = if stamp.is_some() {
                Self::load(path)
            } else {
                QuietHours::default()
            };
        }
        self.hours
    }

    fn load(path: &std::path::Path) -> QuietHours {
        quiet_hours_from_json(&std::fs::read(path).unwrap_or_default())
    }
}

/// One look: decide and post. Returns the banners posted and the badge count.
/// `quiet`: inside quiet hours (no banners; the badge is unaffected).
pub fn look(
    store: &Store,
    feed: &dyn ActivityFeed,
    notifier: &mut Notifier,
    backend: &dyn Backend,
    app_active: bool,
    quiet: bool,
    agent: &str,
) -> Result<(Vec<daily_notify::Note>, u32)> {
    let enabled = daily_notify::enabled_from(store.get_kv(SETTING_KEY)?.as_deref());
    let f = feed.read(store)?;
    let notes = notifier.observe(
        &f.entries,
        Policy {
            enabled,
            app_active,
            quiet,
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

// ---------------------------------------------------------------------------
// Back from snooze (v0.10.0)
// ---------------------------------------------------------------------------

/// A banner click with this prefix opens the matter after it (not a request).
pub const WAKE_PREFIX: &str = "snooze:";

/// The banner for a matter back from snooze, or `None` when the user's
/// setting, quiet hours or Daily being frontmost (the card pulses there)
/// say no. Pure.
pub fn wake_note(
    policy: Policy,
    matter_id: &str,
    title: &str,
    body: &str,
) -> Option<daily_notify::Note> {
    if !policy.enabled || policy.app_active || policy.quiet {
        return None;
    }
    let title: String = format!("Back from snooze: {}", title.trim())
        .chars()
        .take(120)
        .collect();
    Some(daily_notify::Note {
        request_id: Some(format!("{WAKE_PREFIX}{matter_id}")),
        title,
        body: body.to_owned(),
    })
}

/// Post "Back from snooze" banners (matter id, title, body) off the UI
/// thread, under the same setting and quiet hours as request banners.
pub fn post_wakes(items: Vec<(String, String, String)>) {
    if items.is_empty() {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("daily-notify-wake".into())
        .spawn(move || {
            let enabled = Store::open(&daily_store::default_path())
                .and_then(|s| s.get_kv(SETTING_KEY))
                .map(|v| daily_notify::enabled_from(v.as_deref()))
                .unwrap_or(true);
            let policy = Policy {
                enabled,
                app_active: APP_ACTIVE.load(Ordering::Relaxed),
                quiet: QuietSource::default().current().is_quiet(local_clock()),
            };
            let b = backend();
            for (id, title, body) in items {
                if let Some(n) = wake_note(policy, &id, &title, &body) {
                    b.post(&n);
                }
            }
        });
}

/// The `daily-notify` thread body (never returns).
pub fn run(store: Store) {
    let mut notifier = Notifier::new();
    let backend = backend();
    let mut quiet = QuietSource::default();
    loop {
        let agent = crate::agent::agent_name();
        if let Ok((_, count)) = look(
            &store,
            &StoreFeed,
            &mut notifier,
            backend.as_ref(),
            APP_ACTIVE.load(Ordering::Relaxed),
            quiet.current().is_quiet(local_clock()),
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
    let q = QuietSource::default().current();
    Ok(json!({
        "notifications": if enabled { "on" } else { "off" },
        "quiet_hours": {
            "enabled": q.enabled,
            "start": q.start.to_string(),
            "end": q.end.to_string(),
            "active_now": q.is_quiet(local_clock()),
        },
        "badge": if enabled { daily_notify::badge_count(f.unseen_finished, f.needs_you) } else { 0 },
        "banners": "inside Nod.app only (macOS asks for permission on the first one); the dock badge works in any build",
        "change": "nod notifications on|off",
    }))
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
            entries: vec![Entry {
                request_id: "r1".into(),
                title: "Adding note to Example Site".into(),
                state: State::parse(state),
                summary: None,
                silent: false,
            }],
            unseen_finished: unseen,
            needs_you: needs,
        }
    }

    fn act(id: &str, state: ActivityState, seen: bool) -> ActivityEntry {
        ActivityEntry {
            request_id: id.into(),
            title: format!("Request {id}"),
            kind: daily_core::AgentKind::Act,
            created_at: chrono::Utc::now(),
            state,
            finished_at: None,
            delivery_error: None,
            link: None,
            summary: None,
            proposal_summary: None,
            item: None,
            matter_id: None,
            has_proposal: false,
            seen,
            expired: false,
            retried_as: None,
            retry_of: None,
            warning: None,
            answered_later: false,
            target: daily_core::matters::RowTarget::Request {
                request_id: id.into(),
            },
        }
    }

    #[test]
    fn wake_banner_follows_setting_quiet_hours_and_focus() {
        let on = Policy {
            enabled: true,
            app_active: false,
            quiet: false,
        };
        let n = wake_note(on, "m-1", "Renew the lease", "Snoozed until now.").unwrap();
        assert_eq!(n.title, "Back from snooze: Renew the lease");
        assert_eq!(n.request_id.as_deref(), Some("snooze:m-1"));
        for off in [
            Policy {
                enabled: false,
                ..on
            },
            Policy { quiet: true, ..on },
            Policy {
                app_active: true,
                ..on
            },
        ] {
            assert_eq!(wake_note(off, "m-1", "x", "y"), None);
        }
    }

    #[test]
    fn snoozed_matters_do_not_count_as_needs_you() {
        let mut a = act("a", ActivityState::NeedsYou, false);
        a.matter_id = Some("m-sleep".into());
        let mut b = act("b", ActivityState::NeedsYou, false);
        b.matter_id = Some("m-awake".into());
        let list = [a, b];
        assert_eq!(feed_of(&list).needs_you, 2);
        let snoozed: std::collections::HashSet<String> = ["m-sleep".to_owned()].into();
        let f = feed_except(&list, &snoozed);
        assert_eq!(f.needs_you, 1);
        // The rows are still there (the banner logic sees them).
        assert_eq!(f.entries.len(), 2);
        assert_eq!(daily_notify::badge_count(f.unseen_finished, f.needs_you), 1);
    }

    #[test]
    fn badge_is_unseen_finished_plus_needs_you() {
        let f = feed_of(&[
            act("a", ActivityState::Done, false),
            act("b", ActivityState::Done, true),
            act("c", ActivityState::Failed, false),
            act("d", ActivityState::NeedsYou, true),
            act("e", ActivityState::Running, false),
        ]);
        assert_eq!((f.unseen_finished, f.needs_you), (2, 1));
        assert_eq!(daily_notify::badge_count(f.unseen_finished, f.needs_you), 3);
        assert_eq!(f.entries.len(), 5);
        assert_eq!(f.entries[3].state, State::NeedsYou);
    }

    #[test]
    fn store_feed_reads_the_activity_model() {
        // An empty store has no activity (and does not fail).
        let store = Store::open_in_memory().unwrap();
        assert_eq!(StoreFeed.read(&store).unwrap(), Feed::default());
    }

    #[test]
    fn finished_request_posts_one_banner_and_sets_badge() {
        let store = Store::open_in_memory().unwrap();
        let f = Fake(Mutex::new(feed("running", 0, 0)));
        let rec = Recorder::default();
        let mut n = Notifier::new();
        look(&store, &f, &mut n, &rec, false, false, "Agent").unwrap();
        *f.0.lock().unwrap() = feed("done", 1, 0);
        look(&store, &f, &mut n, &rec, false, false, "Agent").unwrap();
        let (_, badge) = look(&store, &f, &mut n, &rec, false, false, "Agent").unwrap();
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
        look(&store, &f, &mut n, &rec, false, false, "Agent").unwrap();
        *f.0.lock().unwrap() = feed("needs_you", 0, 1);
        let (_, badge) = look(&store, &f, &mut n, &rec, false, false, "Agent").unwrap();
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
        look(&store, &f, &mut n, &rec, true, false, "Agent").unwrap();
        *f.0.lock().unwrap() = feed("failed", 1, 0);
        look(&store, &f, &mut n, &rec, true, false, "Agent").unwrap();
        assert!(rec.0.lock().unwrap().is_empty());
    }

    #[test]
    fn quiet_hours_post_no_banner_but_keep_the_badge() {
        let store = Store::open_in_memory().unwrap();
        let f = Fake(Mutex::new(feed("running", 0, 0)));
        let rec = Recorder::default();
        let mut n = Notifier::new();
        look(&store, &f, &mut n, &rec, false, true, "Agent").unwrap();
        *f.0.lock().unwrap() = feed("needs_you", 0, 1);
        let (notes, badge) = look(&store, &f, &mut n, &rec, false, true, "Agent").unwrap();
        assert!(notes.is_empty() && rec.0.lock().unwrap().is_empty());
        assert_eq!(badge, 1, "the badge still updates");
        // After the window: not replayed.
        look(&store, &f, &mut n, &rec, false, false, "Agent").unwrap();
        assert!(rec.0.lock().unwrap().is_empty());
    }

    #[test]
    fn quiet_hours_match_the_saved_preferences() {
        let c = |t: &str| Clock::parse(t).unwrap();
        let q = quiet_hours_from_json(
            br#"{"version":1,"quiet_hours":{"enabled":true,"start":"22:00","end":"07:00"}}"#,
        );
        assert!(q.is_quiet(c("23:30")) && q.is_quiet(c("06:00")));
        assert!(!q.is_quiet(c("07:00")) && !q.is_quiet(c("12:00")));
        // Bug: an invalid time turned quiet hours off for the notifier while
        // the preferences store normalized it to the default (on, 22:00-07:00).
        let raw = br#"{"quiet_hours":{"enabled":true,"start":"25:99","end":"07:00"}}"#;
        let q = quiet_hours_from_json(raw);
        let mut p: Preferences = serde_json::from_slice(raw).unwrap();
        p.normalize();
        assert!(q.enabled && p.quiet_hours.enabled);
        assert_eq!(q.start.to_string(), p.quiet_hours.start);
        assert_eq!(q.end.to_string(), p.quiet_hours.end);
        assert!(q.is_quiet(c("23:30")));
        // Missing, off or unreadable: never quiet.
        for raw in [
            &b"{}"[..],
            br#"{"quiet_hours":{"enabled":false,"start":"22:00","end":"07:00"}}"#,
            b"not json",
            b"",
        ] {
            assert!(!quiet_hours_from_json(raw).is_quiet(c("23:30")));
        }
    }

    #[test]
    fn quiet_source_follows_the_file() {
        let dir = std::env::temp_dir().join(format!("nod-quiet-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("preferences.json");
        let mut src = QuietSource::at(path.clone());
        assert!(!src.current().enabled, "no file: off");
        std::fs::write(
            &path,
            r#"{"version":1,"quiet_hours":{"enabled":true,"start":"21:00","end":"06:30"}}"#,
        )
        .unwrap();
        let q = src.current();
        assert!(q.enabled && q.start.to_string() == "21:00" && q.end.to_string() == "06:30");
        std::fs::write(&path, r#"{"quiet_hours":{"enabled":false}}"#).unwrap();
        assert!(!src.current().enabled);
        std::fs::write(&path, "not json").unwrap();
        assert!(!src.current().enabled, "unreadable: off");
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(!src.current().enabled);
    }

    #[test]
    fn retried_rows_do_not_count_twice_and_answered_later_is_silent() {
        // Bug: a failed (or expired needs-you) row that was run again kept
        // counting on the badge beside its retry.
        let mut old = act("a", ActivityState::Failed, false);
        old.retried_as = Some("b".into());
        let retry = act("b", ActivityState::Done, false);
        let mut stale = act("c", ActivityState::NeedsYou, false);
        stale.retried_as = Some("d".into());
        let f = feed_of(&[old, retry, stale]);
        assert_eq!((f.unseen_finished, f.needs_you), (1, 0));
        // Bug: a needs-you row answered by a later request flipped to done and
        // got its own "Done:" banner beside the later request's banner.
        let mut answered = act("e", ActivityState::Done, true);
        answered.answered_later = true;
        let f = feed_of(&[answered]);
        assert!(f.entries[0].silent);
        assert!(!feed_of(&[act("f", ActivityState::Done, false)]).entries[0].silent);
    }

    #[test]
    fn status_defaults_to_on() {
        let store = Store::open_in_memory().unwrap();
        assert_eq!(status_json(&store).unwrap()["notifications"], "on");
    }
}
