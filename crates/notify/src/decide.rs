//! When to notify and what the dock badge says. Pure: no IO, no clock, so
//! every rule is unit-tested.
//!
//! Rules:
//! - The first look after startup only records what is there: nothing that
//!   finished before Daily started is announced again.
//! - A request is announced when it *enters* `done`, `failed` or `needs_you`
//!   (a request that goes running → needs_you → done is announced twice; the
//!   same state twice is announced once).
//! - A request that shows up already finished after the first look is
//!   announced (it finished between two looks).
//! - Nothing is shown while notifications are off, Daily is the active
//!   app (the activity tray is on screen then) or it is quiet hours
//!   ([`crate::quiet`]); those transitions are still recorded so they are not
//!   shown later (no burst of banners at 07:00). The badge is not affected.
//! - More than [`MAX_PER_LOOK`] at once become one summary banner.

use std::collections::HashMap;

/// What a request is doing, as the activity model reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum State {
    Queued,
    Sent,
    Running,
    NeedsYou,
    Done,
    Failed,
}

impl State {
    /// Parse the activity model's wire name; unknown names count as running.
    pub fn parse(s: &str) -> Self {
        match s {
            "queued" => Self::Queued,
            "sent" | "delivered" => Self::Sent,
            "needs_you" => Self::NeedsYou,
            "done" | "ok" | "answered" => Self::Done,
            "failed" | "error" => Self::Failed,
            _ => Self::Running,
        }
    }

    /// States worth a banner.
    pub fn announces(self) -> bool {
        matches!(self, Self::NeedsYou | Self::Done | Self::Failed)
    }
}

/// One request as the notifier sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub request_id: String,
    /// Human title ("Adding note to LW Fastigheter").
    pub title: String,
    pub state: State,
    /// Last summary or error line from the agent, if any.
    pub summary: Option<String>,
    /// Recorded but never announced: the user already handled it elsewhere
    /// (a needs-you row answered by a later request, which gets its own banner).
    pub silent: bool,
}

/// A banner to show. `request_id` is `None` for a summary banner (opens the
/// activity tray).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub request_id: Option<String>,
    pub title: String,
    pub body: String,
}

/// Banners in one look before they are folded into one summary.
pub const MAX_PER_LOOK: usize = 3;
/// Longest banner body (chars); the agent's summary is cut with an ellipsis.
pub const BODY_MAX: usize = 160;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Policy {
    /// The user's setting (`daily notifications on|off`).
    pub enabled: bool,
    /// Daily is the frontmost app: the tray already shows it.
    pub app_active: bool,
    /// Inside the user's quiet hours: no banner, no sound (badge still updates).
    pub quiet: bool,
}

#[derive(Debug, Default)]
pub struct Notifier {
    seen: HashMap<String, State>,
    primed: bool,
}

fn cut(s: &str, max: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= max {
        return s.to_owned();
    }
    let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

fn note(e: &Entry, agent: &str) -> Note {
    let title = match e.state {
        State::NeedsYou => format!("{agent} needs you: {}", e.title),
        State::Failed => format!("Failed: {}", e.title),
        _ => format!("Done: {}", e.title),
    };
    let body = match (&e.summary, e.state) {
        (Some(s), _) if !s.trim().is_empty() => cut(s, BODY_MAX),
        (_, State::NeedsYou) => "Open Daily to answer.".to_owned(),
        (_, State::Failed) => "Open Daily to see what went wrong.".to_owned(),
        _ => "Open Daily to see the result.".to_owned(),
    };
    Note {
        request_id: Some(e.request_id.clone()),
        title: cut(&title, 120),
        body,
    }
}

fn summary(notes: &[Note], entries: &[&Entry]) -> Note {
    let count = |s: State| entries.iter().filter(|e| e.state == s).count();
    let mut parts = Vec::new();
    for (s, word) in [
        (State::NeedsYou, "need you"),
        (State::Done, "done"),
        (State::Failed, "failed"),
    ] {
        let n = count(s);
        if n > 0 {
            parts.push(format!("{n} {word}"));
        }
    }
    Note {
        request_id: None,
        title: format!("{} agent requests updated", notes.len()),
        body: parts.join(" · "),
    }
}

impl Notifier {
    pub fn new() -> Self {
        Self::default()
    }

    /// Look at the current list; returns the banners to show now.
    pub fn observe(&mut self, entries: &[Entry], policy: Policy, agent: &str) -> Vec<Note> {
        let primed = self.primed;
        self.primed = true;
        let mut fresh: Vec<&Entry> = Vec::new();
        for e in entries {
            let prev = self.seen.insert(e.request_id.clone(), e.state);
            if primed && e.state.announces() && prev != Some(e.state) && !e.silent {
                fresh.push(e);
            }
        }
        // Forget requests that left the list (pruned after 24 h).
        if self.seen.len() > entries.len() {
            self.seen
                .retain(|id, _| entries.iter().any(|e| &e.request_id == id));
        }
        if !policy.enabled || policy.app_active || policy.quiet || fresh.is_empty() {
            return Vec::new();
        }
        let notes: Vec<Note> = fresh.iter().map(|e| note(e, agent)).collect();
        if notes.len() > MAX_PER_LOOK {
            vec![summary(&notes, &fresh)]
        } else {
            notes
        }
    }
}

/// Dock badge count: finished requests the user has not looked at yet plus
/// everything that needs them.
pub fn badge_count(unseen_finished: u32, needs_you: u32) -> u32 {
    unseen_finished.saturating_add(needs_you)
}

/// The dock badge label: none for 0, "99+" above 99. The notifications
/// setting turns the badge off too (`enabled = false` -> `None`).
pub fn badge_label(count: u32, enabled: bool) -> Option<String> {
    match (enabled, count) {
        (false, _) | (_, 0) => None,
        (_, 1..=99) => Some(count.to_string()),
        _ => Some("99+".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ON: Policy = Policy {
        enabled: true,
        app_active: false,
        quiet: false,
    };

    fn e(id: &str, state: State) -> Entry {
        Entry {
            request_id: id.into(),
            title: format!("Request {id}"),
            state,
            summary: None,
            silent: false,
        }
    }

    #[test]
    fn startup_does_not_replay_finished_requests() {
        let mut n = Notifier::new();
        let v = [e("a", State::Done), e("b", State::NeedsYou)];
        assert!(n.observe(&v, ON, "Agent").is_empty());
        assert!(
            n.observe(&v, ON, "Agent").is_empty(),
            "same state: no repeat"
        );
    }

    #[test]
    fn transitions_into_finished_states_notify_once() {
        let mut n = Notifier::new();
        n.observe(&[e("a", State::Running)], ON, "Agent");
        let got = n.observe(&[e("a", State::Done)], ON, "Agent");
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].title, "Done: Request a");
        assert_eq!(got[0].request_id.as_deref(), Some("a"));
        assert!(n.observe(&[e("a", State::Done)], ON, "Agent").is_empty());
    }

    #[test]
    fn needs_you_then_done_is_two_banners() {
        let mut n = Notifier::new();
        n.observe(&[e("a", State::Sent)], ON, "Master Chief");
        let got = n.observe(&[e("a", State::NeedsYou)], ON, "Master Chief");
        assert_eq!(got[0].title, "Master Chief needs you: Request a");
        assert_eq!(got[0].body, "Open Daily to answer.");
        let got = n.observe(&[e("a", State::Done)], ON, "Master Chief");
        assert_eq!(got[0].title, "Done: Request a");
    }

    #[test]
    fn running_and_queued_are_silent() {
        let mut n = Notifier::new();
        n.observe(&[], ON, "A");
        for s in [State::Queued, State::Sent, State::Running] {
            assert!(n.observe(&[e("a", s)], ON, "A").is_empty(), "{s:?}");
        }
    }

    #[test]
    fn new_request_already_finished_is_announced() {
        let mut n = Notifier::new();
        n.observe(&[], ON, "A");
        let mut f = e("x", State::Failed);
        f.summary = Some("Arc rejected the note: site is archived".into());
        let got = n.observe(&[f], ON, "A");
        assert_eq!(got[0].title, "Failed: Request x");
        assert_eq!(got[0].body, "Arc rejected the note: site is archived");
    }

    #[test]
    fn off_or_active_shows_nothing_and_does_not_queue() {
        let mut n = Notifier::new();
        n.observe(&[e("a", State::Running)], ON, "A");
        let off = Policy {
            enabled: false,
            ..ON
        };
        assert!(n.observe(&[e("a", State::Done)], off, "A").is_empty());
        // Turning it back on does not replay what happened while off.
        assert!(n.observe(&[e("a", State::Done)], ON, "A").is_empty());

        n.observe(&[e("b", State::Running)], ON, "A");
        let active = Policy {
            app_active: true,
            ..ON
        };
        assert!(
            n.observe(&[e("b", State::NeedsYou)], active, "A")
                .is_empty()
        );
    }

    #[test]
    fn silent_transitions_are_recorded_not_announced() {
        // Bug: a needs-you row answered by a later request flipped to done and
        // got a second "Done:" banner beside the later request's own banner.
        let mut n = Notifier::new();
        n.observe(&[e("a", State::NeedsYou)], ON, "A");
        let mut answered = e("a", State::Done);
        answered.silent = true;
        assert!(
            n.observe(&[answered.clone(), e("b", State::Done)], ON, "A")
                .len()
                == 1
        );
        assert!(
            n.observe(&[answered, e("b", State::Done)], ON, "A")
                .is_empty()
        );
    }

    #[test]
    fn quiet_hours_show_nothing_and_do_not_replay_later() {
        let quiet = Policy { quiet: true, ..ON };
        let mut n = Notifier::new();
        n.observe(&[e("a", State::Running), e("b", State::Running)], ON, "A");
        let v = [e("a", State::Done), e("b", State::NeedsYou)];
        assert!(n.observe(&v, quiet, "A").is_empty());
        // The window ends: what finished during it is not announced now.
        assert!(n.observe(&v, ON, "A").is_empty());
        // A new transition after the window is announced as usual.
        let got = n.observe(&[e("a", State::Done), e("b", State::Done)], ON, "A");
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].title, "Done: Request b");
    }

    #[test]
    fn many_at_once_fold_into_one_summary() {
        let mut n = Notifier::new();
        n.observe(&[], ON, "A");
        let v = [
            e("a", State::Done),
            e("b", State::Done),
            e("c", State::Failed),
            e("d", State::NeedsYou),
        ];
        let got = n.observe(&v, ON, "A");
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].request_id, None);
        assert_eq!(got[0].title, "4 agent requests updated");
        assert_eq!(got[0].body, "1 need you · 2 done · 1 failed");
    }

    #[test]
    fn long_summaries_are_cut() {
        let mut n = Notifier::new();
        n.observe(&[], ON, "A");
        let mut x = e("a", State::Done);
        x.summary = Some("word ".repeat(100));
        let got = n.observe(&[x], ON, "A");
        assert_eq!(got[0].body.chars().count(), BODY_MAX);
        assert!(got[0].body.ends_with('…'));
    }

    #[test]
    fn pruned_requests_are_forgotten() {
        let mut n = Notifier::new();
        n.observe(&[e("a", State::Done)], ON, "A");
        n.observe(&[], ON, "A");
        assert!(n.seen.is_empty());
    }

    #[test]
    fn state_names_from_the_activity_model() {
        assert_eq!(State::parse("needs_you"), State::NeedsYou);
        assert_eq!(State::parse("done"), State::Done);
        assert_eq!(State::parse("ok"), State::Done);
        assert_eq!(State::parse("failed"), State::Failed);
        assert_eq!(State::parse("error"), State::Failed);
        assert_eq!(State::parse("queued"), State::Queued);
        assert_eq!(State::parse("sent"), State::Sent);
        assert_eq!(State::parse("running"), State::Running);
        assert_eq!(State::parse("something_new"), State::Running);
    }

    #[test]
    fn badge() {
        assert_eq!(badge_count(2, 1), 3);
        assert_eq!(badge_label(0, true), None);
        assert_eq!(badge_label(3, true).as_deref(), Some("3"));
        assert_eq!(badge_label(99, true).as_deref(), Some("99"));
        assert_eq!(badge_label(100, true).as_deref(), Some("99+"));
        assert_eq!(badge_label(3, false), None, "setting off clears the badge");
    }
}
