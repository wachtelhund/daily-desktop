//! macOS backend: `UNUserNotificationCenter` banners and the dock tile badge.
//!
//! Banners need a bundled app (`Daily.app` with a bundle identifier):
//! `UNUserNotificationCenter` raises an exception in a bare binary
//! (`cargo run`), so those builds get the dock badge only.
//!
//! The objc2 bindings mark some calls unsafe; each is a plain message send
//! with arguments of the declared types.
#![allow(unsafe_code)]

use crate::{Backend, Note};
use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{AnyThread, MainThreadMarker, define_class, msg_send};
use objc2_app_kit::NSApplication;
use objc2_foundation::{NSBundle, NSError, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNMutableNotificationContent, UNNotification,
    UNNotificationPresentationOptions, UNNotificationRequest, UNNotificationResponse,
    UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// Identifier prefix of summary banners (a click opens the tray, not one item).
const SUMMARY_PREFIX: &str = "daily-summary-";

define_class!(
    #[unsafe(super(NSObject))]
    #[name = "DailyNotificationDelegate"]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        /// A click on a banner: macOS has brought Daily to the front; tell the UI
        /// which request to open.
        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _center: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            done: &block2::DynBlock<dyn Fn()>,
        ) {
            let id = response.notification().request().identifier().to_string();
            crate::clicked(if id.starts_with(SUMMARY_PREFIX) {
                String::new()
            } else {
                id
            });
            done.call(());
        }

        /// While Daily is frontmost the decision logic shows nothing; anything
        /// that still arrives is listed, not bannered.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _center: &UNUserNotificationCenter,
            _notification: &UNNotification,
            done: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            done.call((UNNotificationPresentationOptions::List,));
        }
    }
);

impl Delegate {
    fn new() -> Retained<Self> {
        let this = Self::alloc().set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}

/// Running inside `Daily.app` (bundle identifier + `.app` path).
fn bundled() -> bool {
    let b = NSBundle::mainBundle();
    b.bundleIdentifier().is_some() && b.bundlePath().to_string().ends_with(".app")
}

/// The system backend. Cheap to create; create it once at startup (it
/// installs the click delegate).
pub struct System {
    banners: bool,
    asked: AtomicBool,
    /// Set by the authorization callback when the user says no.
    denied: Arc<AtomicBool>,
    seq: AtomicU64,
}

impl System {
    pub fn new() -> Self {
        let banners = bundled();
        if banners {
            let center = UNUserNotificationCenter::currentNotificationCenter();
            let d = Delegate::new();
            center.setDelegate(Some(ProtocolObject::from_ref(&*d)));
            // The center holds its delegate weakly; this one lives for the process.
            std::mem::forget(d);
        }
        Self {
            banners,
            asked: AtomicBool::new(false),
            denied: Arc::new(AtomicBool::new(false)),
            seq: AtomicU64::new(0),
        }
    }

    fn request(&self, note: &Note) -> Retained<UNNotificationRequest> {
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(&note.title));
        content.setBody(&NSString::from_str(&note.body));
        let id = match &note.request_id {
            Some(id) => id.clone(),
            None => format!(
                "{SUMMARY_PREFIX}{}",
                self.seq.fetch_add(1, Ordering::Relaxed)
            ),
        };
        UNNotificationRequest::requestWithIdentifier_content_trigger(
            &NSString::from_str(&id),
            &content,
            None,
        )
    }
}

impl Default for System {
    fn default() -> Self {
        Self::new()
    }
}

impl Backend for System {
    fn post(&self, note: &Note) {
        if !self.banners || self.denied.load(Ordering::Relaxed) {
            return;
        }
        let center = UNUserNotificationCenter::currentNotificationCenter();
        let req = self.request(note);
        if self.asked.swap(true, Ordering::Relaxed) {
            center.addNotificationRequest_withCompletionHandler(&req, None);
            return;
        }
        // First banner: ask once, then post it if allowed. A denial makes
        // later posts no-ops (the badge keeps working).
        let c2 = center.clone();
        let denied = Arc::clone(&self.denied);
        let handler = RcBlock::new(move |granted: Bool, _err: *mut NSError| {
            if granted.as_bool() {
                c2.addNotificationRequest_withCompletionHandler(&req, None);
            } else {
                denied.store(true, Ordering::Relaxed);
            }
        });
        center.requestAuthorizationWithOptions_completionHandler(
            UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
            &handler,
        );
    }

    fn set_badge(&self, label: Option<&str>) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        let tile = NSApplication::sharedApplication(mtm).dockTile();
        let s = label.map(NSString::from_str);
        tile.setBadgeLabel(s.as_deref());
    }

    fn banners_available(&self) -> bool {
        self.banners && !self.denied.load(Ordering::Relaxed)
    }
}

/// Whether any of the app's windows is on screen (not hidden with ⌘H,
/// minimized, or fully covered by other windows). `None` off the main
/// thread. Focus does not matter: a visible window behind another app counts.
pub fn app_visible() -> Option<bool> {
    let mtm = MainThreadMarker::new()?;
    let app = NSApplication::sharedApplication(mtm);
    if app.isHidden() {
        return Some(false);
    }
    Some(
        app.occlusionState()
            .contains(objc2_app_kit::NSApplicationOcclusionState::Visible),
    )
}
