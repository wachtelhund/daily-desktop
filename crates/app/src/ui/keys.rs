//! Keyboard shortcuts as a small pure state machine (ported from the web
//! spec's `shortcuts.ts`): feed it key presses, get back the action to run.
//!
//! - `⌘K` works everywhere, also while typing and with a sheet open.
//! - Plain keys never fire while a text field has the key (`captured`).
//! - `g` + letter navigates (`g o`, `g y`, `g s`, `g a`) within 1.2 s.

use std::time::{Duration, Instant};

/// How long `g` waits for its second key.
pub const SEQUENCE_TIMEOUT: Duration = Duration::from_millis(1200);

/// A key press reduced to what the shortcuts care about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum K {
    Char(char),
    Escape,
    Up,
    Down,
    Enter,
    /// Delete or Backspace.
    Delete,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Press {
    pub key: K,
    /// ⌘ on macOS (Ctrl elsewhere).
    pub command: bool,
    /// Alt or Ctrl held (plain-key shortcuts ignore these).
    pub other_modifier: bool,
    /// A widget (text field, editor) already handled the key.
    pub captured: bool,
    pub repeat: bool,
}

impl Press {
    #[cfg(test)]
    pub fn plain(key: K) -> Self {
        Self {
            key,
            command: false,
            other_modifier: false,
            captured: false,
            repeat: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Go {
    Ongoing,
    Activity,
    Ai,
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Go(Go),
    Palette,
    Help,
    Refresh,
    /// Close the open sheet.
    Close,
    Up,
    Down,
    /// ⌘↵: submit the AI sheet, or copy a link in the palette.
    CommandEnter,
    /// `a`: "Let AI fix it" for the open evidence item.
    Ai,
    /// Enter on a sheet's focused row (Activity: open it).
    Activate,
    /// Delete / Backspace on a sheet's focused row (Activity: dismiss it).
    Delete,
    /// ⌘N: a new personal matter (v0.10.0).
    NewMatter,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Shortcuts {
    prefix_at: Option<Instant>,
}

impl Shortcuts {
    /// `modal`: a sheet (palette, AI sheet, help) is open.
    pub fn handle(&mut self, p: Press, now: Instant, modal: bool) -> Option<Action> {
        // The one chord, valid everywhere.
        if p.command && !p.other_modifier && p.key == K::Char('k') {
            self.prefix_at = None;
            return Some(Action::Palette);
        }
        // ⌘N: also while typing and over a sheet.
        if p.command && !p.other_modifier && p.key == K::Char('n') {
            self.prefix_at = None;
            return Some(Action::NewMatter);
        }
        if p.command && p.key == K::Enter {
            return Some(Action::CommandEnter);
        }
        if modal {
            self.prefix_at = None;
            // Sheets get navigation keys even when their text field has focus.
            return match p.key {
                K::Escape => Some(Action::Close),
                K::Up => Some(Action::Up),
                K::Down => Some(Action::Down),
                K::Enter if !p.captured && !p.command => Some(Action::Activate),
                K::Delete if !p.captured => Some(Action::Delete),
                K::Char('?') if !p.captured => Some(Action::Close),
                _ => None,
            };
        }
        if p.command || p.other_modifier || p.captured {
            self.prefix_at = None;
            return None;
        }
        let waiting = self
            .prefix_at
            .take()
            .is_some_and(|t| now.saturating_duration_since(t) <= SEQUENCE_TIMEOUT);
        if waiting {
            return match p.key {
                K::Char('o') => Some(Action::Go(Go::Ongoing)),
                K::Char('y') => Some(Action::Go(Go::Activity)),
                K::Char('a') => Some(Action::Go(Go::Ai)),
                K::Char('s') => Some(Action::Go(Go::Settings)),
                // "g g" starts over.
                K::Char('g') if !p.repeat => {
                    self.prefix_at = Some(now);
                    None
                }
                _ => None,
            };
        }
        if p.repeat {
            return None;
        }
        match p.key {
            K::Char('g') => {
                self.prefix_at = Some(now);
                None
            }
            K::Char('/') => Some(Action::Palette),
            K::Char('?') => Some(Action::Help),
            K::Char('r') => Some(Action::Refresh),
            K::Char('a') => Some(Action::Ai),
            _ => None,
        }
    }
}

/// What the "?" overlay lists: (group, [(keys, label)]).
pub const HELP: &[(&str, &[(&str, &str)])] = &[
    (
        "Go to",
        &[
            ("g o", "Ongoing"),
            ("g y", "Activity"),
            ("g a", "AI"),
            ("g s", "Settings"),
        ],
    ),
    (
        "General",
        &[
            ("⌘K /", "Open the command palette"),
            ("⌘N", "New matter of your own"),
            ("r", "Refresh sources"),
            ("?", "Show keyboard shortcuts"),
            ("Esc", "Close"),
        ],
    ),
    ("Evidence", &[("a", "Let AI fix it")]),
    (
        "In the palette and AI sheet",
        &[
            ("↑ ↓", "Move the selection"),
            ("↵", "Open"),
            ("⌘↵", "Copy link / send to AI"),
        ],
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn press(s: &mut Shortcuts, k: K, t: Instant) -> Option<Action> {
        s.handle(Press::plain(k), t, false)
    }

    #[test]
    fn g_sequences_navigate() {
        let t = Instant::now();
        let mut s = Shortcuts::default();
        assert_eq!(press(&mut s, K::Char('g'), t), None);
        assert_eq!(
            press(&mut s, K::Char('s'), t + Duration::from_millis(300)),
            Some(Action::Go(Go::Settings))
        );
        // The old list pages have no shortcut.
        press(&mut s, K::Char('g'), t);
        assert_eq!(press(&mut s, K::Char('m'), t), None);
        // Sequence consumed: a lone "r" is "refresh" again.
        assert_eq!(press(&mut s, K::Char('r'), t), Some(Action::Refresh));
    }

    #[test]
    fn g_sequence_times_out() {
        let t = Instant::now();
        let mut s = Shortcuts::default();
        press(&mut s, K::Char('g'), t);
        let late = t + SEQUENCE_TIMEOUT + Duration::from_millis(1);
        assert_eq!(press(&mut s, K::Char('o'), late), None);
    }

    #[test]
    fn command_k_works_everywhere() {
        let t = Instant::now();
        let mut s = Shortcuts::default();
        let p = Press {
            command: true,
            captured: true,
            ..Press::plain(K::Char('k'))
        };
        assert_eq!(s.handle(p, t, false), Some(Action::Palette));
        assert_eq!(s.handle(p, t, true), Some(Action::Palette));
    }

    #[test]
    fn command_n_works_everywhere() {
        let t = Instant::now();
        let mut s = Shortcuts::default();
        let p = Press {
            command: true,
            captured: true,
            ..Press::plain(K::Char('n'))
        };
        assert_eq!(s.handle(p, t, false), Some(Action::NewMatter));
        assert_eq!(s.handle(p, t, true), Some(Action::NewMatter));
        // A plain "n" is nothing.
        assert_eq!(s.handle(Press::plain(K::Char('n')), t, false), None);
    }

    #[test]
    fn plain_keys_ignored_while_typing() {
        let t = Instant::now();
        let mut s = Shortcuts::default();
        let p = Press {
            captured: true,
            ..Press::plain(K::Char('r'))
        };
        assert_eq!(s.handle(p, t, false), None);
    }

    #[test]
    fn modal_only_gets_navigation() {
        let t = Instant::now();
        let mut s = Shortcuts::default();
        let esc = Press {
            captured: true,
            ..Press::plain(K::Escape)
        };
        assert_eq!(s.handle(esc, t, true), Some(Action::Close));
        assert_eq!(s.handle(Press::plain(K::Down), t, true), Some(Action::Down));
        assert_eq!(s.handle(Press::plain(K::Char('r')), t, true), None);
    }

    #[test]
    fn single_keys() {
        let t = Instant::now();
        let mut s = Shortcuts::default();
        assert_eq!(press(&mut s, K::Char('/'), t), Some(Action::Palette));
        assert_eq!(press(&mut s, K::Char('?'), t), Some(Action::Help));
        assert_eq!(press(&mut s, K::Char('r'), t), Some(Action::Refresh));
        assert_eq!(press(&mut s, K::Char('a'), t), Some(Action::Ai));
        for c in ['j', 'k', 'u', '[', ']'] {
            assert_eq!(press(&mut s, K::Char(c), t), None);
        }
        let rep = Press {
            repeat: true,
            ..Press::plain(K::Char('r'))
        };
        assert_eq!(s.handle(rep, t, false), None);
    }
}
