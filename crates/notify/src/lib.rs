//! Desktop notifications and the dock badge for the user's agent requests.
//!
//! - [`decide`]: when to show a banner and what the badge says (pure, tested).
//! - [`quiet`]: quiet hours from Settings > Behavior (pure, tested).
//! - [`Backend`]: where they go. [`System`] uses macOS `UNUserNotificationCenter`
//!   (banners, only inside a bundled `Daily.app`) and the dock tile (badge, any
//!   build); [`Quiet`] does nothing and is used in tests, snapshots, fixture
//!   mode and with `DAILY_NO_NOTIFY=1`.
//! - Clicking a banner brings Daily to the front (macOS does that) and queues
//!   the request id on [`clicks`] for the UI to open.
//!
//! Permission is asked the first time a banner is due, never at startup.

pub mod decide;
#[cfg(target_os = "macos")]
mod macos;
pub mod quiet;

pub use decide::{Entry, Note, Notifier, Policy, State, badge_count, badge_label};
pub use quiet::{Clock, QuietHours};

use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Mutex, OnceLock};

/// Store kv key for the setting: `"off"` turns banners and the badge off;
/// anything else (or no row) means on.
pub const SETTING_KEY: &str = "notifications";
/// Environment switch that forces [`Quiet`] (CI, scripts).
pub const DISABLE_ENV: &str = "DAILY_NO_NOTIFY";

/// The setting from its stored value.
pub fn enabled_from(value: Option<&str>) -> bool {
    !matches!(value.map(str::trim), Some("off" | "0" | "false"))
}

/// Where banners and the badge go.
pub trait Backend: Send + Sync {
    /// Show one banner (asks for permission the first time).
    fn post(&self, note: &Note);
    /// Set (or clear) the dock badge. Main thread only; a call from another
    /// thread is ignored.
    fn set_badge(&self, label: Option<&str>);
    /// Whether banners can be shown at all (a bundled app, not denied).
    fn banners_available(&self) -> bool;
}

/// Shows nothing (tests, snapshots, fixture mode, `DAILY_NO_NOTIFY=1`).
#[derive(Debug, Default, Clone, Copy)]
pub struct Quiet;

impl Backend for Quiet {
    fn post(&self, _: &Note) {}
    fn set_badge(&self, _: Option<&str>) {}
    fn banners_available(&self) -> bool {
        false
    }
}

#[cfg(target_os = "macos")]
pub use macos::System;

/// Whether the app's window is on screen at all (hidden, minimized or fully
/// covered = `false`; unfocused but visible = `true`). `None` when unknown
/// (off the main thread, other platforms). Used to pause ambient motion.
pub fn app_visible() -> Option<bool> {
    #[cfg(target_os = "macos")]
    {
        macos::app_visible()
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

/// The backend for this process: [`Quiet`] when `quiet` (tests, snapshot or
/// fixture mode) or `DAILY_NO_NOTIFY=1`, else the system one.
pub fn backend(quiet: bool) -> Box<dyn Backend> {
    let off = quiet || cfg!(test) || std::env::var(DISABLE_ENV).is_ok_and(|v| v == "1");
    #[cfg(target_os = "macos")]
    if !off {
        return Box::new(System::new());
    }
    let _ = off;
    Box::new(Quiet)
}

// ---------------------------------------------------------------------------
// Banner clicks -> UI
// ---------------------------------------------------------------------------

type Clicks = (Sender<String>, Mutex<Option<Receiver<String>>>);

fn click_channel() -> &'static Clicks {
    static C: OnceLock<Clicks> = OnceLock::new();
    C.get_or_init(|| {
        let (tx, rx) = channel();
        (tx, Mutex::new(Some(rx)))
    })
}

/// Called by the backend when the user clicks a banner. An empty id means
/// a summary banner (open the activity tray).
pub(crate) fn clicked(request_id: String) {
    let _ = click_channel().0.send(request_id);
}

/// The UI's end of the click queue (take it once).
pub fn clicks() -> Option<Receiver<String>> {
    click_channel().1.lock().ok()?.take()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setting_values() {
        assert!(enabled_from(None));
        assert!(enabled_from(Some("on")));
        assert!(!enabled_from(Some("off")));
        assert!(!enabled_from(Some(" off\n")));
        assert!(!enabled_from(Some("0")));
    }

    #[test]
    fn tests_never_get_the_system_backend() {
        assert!(!backend(false).banners_available());
        assert!(!backend(true).banners_available());
    }

    #[test]
    fn clicks_reach_the_ui_once() {
        let rx = clicks().expect("first take");
        assert!(clicks().is_none(), "taken once");
        clicked("req-1".into());
        assert_eq!(rx.try_recv().unwrap(), "req-1");
    }
}
