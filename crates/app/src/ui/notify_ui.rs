//! Desktop notification hooks in the UI. Owner: dd-gh.
//!
//! The `daily-notify` thread decides and posts banners; the UI only sets the
//! dock badge (AppKit wants the main thread) and opens the request a banner
//! click names. See `crate::notify`.

use super::{App, Message, Modal, ai_sheet};
use crate::notify::UiEvent;
use iced::Task;

impl App {
    pub(super) fn on_notify(&mut self, ev: UiEvent) -> Task<Message> {
        match ev {
            UiEvent::Badge(n) => {
                crate::notify::set_badge(n);
                Task::none()
            }
            UiEvent::Clicked(id) => self.open_request(&id),
        }
    }

    /// A banner was clicked (macOS already brought Daily to the front): open
    /// that request's card. Summary banners (empty id) and requests this
    /// window does not hold just focus Daily.
    fn open_request(&mut self, request_id: &str) -> Task<Message> {
        // "Back from snooze" (v0.10.0): open that matter.
        if let Some(mid) = request_id.strip_prefix(crate::notify::WAKE_PREFIX) {
            return self.open_matter_id(mid);
        }
        let Some(fi) = self
            .fixes
            .list
            .iter()
            .rposition(|f| !request_id.is_empty() && f.request_id == request_id)
        else {
            return Task::none();
        };
        self.close_modal();
        let mut sheet = ai_sheet::Sheet::new(self, None);
        sheet.fix = Some(fi);
        self.modal = Some(Modal::Ai(Box::new(sheet)));
        Task::none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::snap::demo_app;

    #[test]
    fn click_opens_the_request_card() {
        let mut app = demo_app(crate::ui::demo::snapshot());
        let _ = app.update(Message::DoIt(0, None));
        let id = app.fixes.list.last().unwrap().request_id.clone();
        app.close_modal();
        assert!(app.modal.is_none());
        let _ = app.on_notify(UiEvent::Clicked(id));
        assert!(
            matches!(&app.modal, Some(Modal::Ai(s)) if s.fix == Some(app.fixes.list.len() - 1))
        );
    }

    #[test]
    fn unknown_or_summary_click_only_focuses() {
        let mut app = demo_app(daily_core::fixtures::snapshot());
        let _ = app.on_notify(UiEvent::Clicked(String::new()));
        let _ = app.on_notify(UiEvent::Clicked("nope".into()));
        assert!(app.modal.is_none());
    }
}
