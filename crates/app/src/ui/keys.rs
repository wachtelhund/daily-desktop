//! Keyboard shortcuts as a small pure state machine (ported from the web
//! spec's `shortcuts.ts`): feed it key presses, get back the action to run.
//!
//! - `⌘K` works everywhere, also while typing and with a sheet open.
//! - Plain keys never fire while a text field has the key (`captured`).
//! - `g` + letter navigates (`g o`, `g y`, `g s`, `g a`) within 1.2 s.
//! - Home list (v0.10.0): `j` / `k` / `↑` / `↓` move the focus, `↵` opens,
//!   `Esc` goes back; `⌘F` searches (also while typing, not in a sheet).
//! - Act (v0.10.4): `⌘1`–`⌘4` press the one-tap actions, also while the
//!   composer has the key (plain `1`–`4` only when it does not).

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
    /// `z`: snooze the open matter (v0.10.0).
    Snooze,
    /// `⇧Z`: show the snoozed matters.
    ShowSnoozed,
    /// A digit on a sheet (the snooze menu's presets).
    Digit(char),
    /// ⌘F: the home list's search field.
    Find,
    /// ⌘1–⌘4: Act's one-tap actions, also while typing (v0.10.4).
    Quick(char),
    /// ⌘Z: the Undo toast's Undo (v0.10.4; not while a field has the key).
    Undo,
    /// Esc with no sheet open (the home list drops its focus ring).
    Back,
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
        if p.command && p.key == K::Enter {
            return Some(Action::CommandEnter);
        }
        if p.command
            && !p.other_modifier
            && !p.repeat
            && let K::Char(c @ '1'..='4') = p.key
        {
            self.prefix_at = None;
            return Some(Action::Quick(c));
        }
        if p.command && !p.other_modifier && !p.captured && p.key == K::Char('z') {
            self.prefix_at = None;
            return Some(Action::Undo);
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
                K::Char(c @ '1'..='9') if !p.captured && !p.command => Some(Action::Digit(c)),
                _ => None,
            };
        }
        if p.command && !p.other_modifier && p.key == K::Char('f') {
            self.prefix_at = None;
            return Some(Action::Find);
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
        // List navigation repeats while held.
        match p.key {
            K::Char('j') | K::Down => return Some(Action::Down),
            K::Char('k') | K::Up => return Some(Action::Up),
            _ => {}
        }
        if p.repeat {
            return None;
        }
        match p.key {
            K::Enter => Some(Action::Activate),
            K::Escape => Some(Action::Back),
            K::Char('g') => {
                self.prefix_at = Some(now);
                None
            }
            K::Char('/') => Some(Action::Palette),
            K::Char('?') => Some(Action::Help),
            K::Char('r') => Some(Action::Refresh),
            K::Char('a') => Some(Action::Ai),
            K::Char('z') => Some(Action::Snooze),
            K::Char('Z') => Some(Action::ShowSnoozed),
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
            ("r", "Refresh sources"),
            ("?", "Show keyboard shortcuts"),
            ("Esc", "Close"),
        ],
    ),
    (
        "Ongoing list",
        &[
            ("j k ↑ ↓", "Move the focus"),
            ("↵", "Open the focused matter"),
            ("Esc", "Back to the list"),
            ("⌘F", "Search and filter"),
            ("z", "Snooze the focused or open matter"),
            ("⇧Z", "Wake it if snoozed, else show snoozed"),
        ],
    ),
    ("Evidence", &[("a", "Let AI fix it")]),
    (
        "In Act",
        &[
            ("1–4", "One-tap action (message box not focused)"),
            ("⌘1–⌘4", "One-tap action, also while typing"),
            ("⌘Z", "Undo the last resolve or snooze (5 s)"),
        ],
    ),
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
        // z / ⇧Z: snooze (v0.10.0, daily-ui).
        assert_eq!(press(&mut s, K::Char('z'), t), Some(Action::Snooze));
        assert_eq!(press(&mut s, K::Char('Z'), t), Some(Action::ShowSnoozed));
        for c in ['u', '[', ']', 'n'] {
            assert_eq!(press(&mut s, K::Char(c), t), None);
        }
        let rep = Press {
            repeat: true,
            ..Press::plain(K::Char('r'))
        };
        assert_eq!(s.handle(rep, t, false), None);
    }

    #[test]
    fn home_list_navigation_keys() {
        let t = Instant::now();
        let mut s = Shortcuts::default();
        assert_eq!(press(&mut s, K::Char('j'), t), Some(Action::Down));
        assert_eq!(press(&mut s, K::Down, t), Some(Action::Down));
        assert_eq!(press(&mut s, K::Char('k'), t), Some(Action::Up));
        assert_eq!(press(&mut s, K::Up, t), Some(Action::Up));
        assert_eq!(press(&mut s, K::Enter, t), Some(Action::Activate));
        assert_eq!(press(&mut s, K::Escape, t), Some(Action::Back));
        // Held j / k keep moving; a held Enter opens once.
        let held = |k| Press {
            repeat: true,
            ..Press::plain(k)
        };
        assert_eq!(s.handle(held(K::Char('j')), t, false), Some(Action::Down));
        assert_eq!(s.handle(held(K::Enter), t, false), None);
    }

    #[test]
    fn list_keys_never_fire_while_typing() {
        let t = Instant::now();
        let mut s = Shortcuts::default();
        for k in [
            K::Char('j'),
            K::Char('k'),
            K::Enter,
            K::Escape,
            K::Up,
            K::Down,
        ] {
            let p = Press {
                captured: true,
                ..Press::plain(k)
            };
            assert_eq!(s.handle(p, t, false), None, "{k:?}");
        }
        // "g j" is no sequence: j is swallowed, not a move.
        press(&mut s, K::Char('g'), t);
        assert_eq!(press(&mut s, K::Char('j'), t), None);
    }

    #[test]
    fn command_f_finds_also_while_typing_but_not_in_a_sheet() {
        let t = Instant::now();
        let mut s = Shortcuts::default();
        let f = Press {
            command: true,
            ..Press::plain(K::Char('f'))
        };
        assert_eq!(s.handle(f, t, false), Some(Action::Find));
        let typing = Press {
            captured: true,
            ..f
        };
        assert_eq!(s.handle(typing, t, false), Some(Action::Find));
        assert_eq!(s.handle(f, t, true), None);
        // Plain f is nothing.
        assert_eq!(press(&mut s, K::Char('f'), t), None);
    }

    /// v0.10.4: ⌘1–⌘4 reach Act's one-tap actions everywhere, also while
    /// typing and with the Act sheet open; ⌘5 and the reserved keys do not.
    #[test]
    fn command_digits_are_quick_actions_also_while_typing() {
        let t = Instant::now();
        let mut s = Shortcuts::default();
        for c in ['1', '2', '3', '4'] {
            let p = Press {
                command: true,
                captured: true,
                ..Press::plain(K::Char(c))
            };
            assert_eq!(s.handle(p, t, true), Some(Action::Quick(c)));
            assert_eq!(s.handle(p, t, false), Some(Action::Quick(c)));
        }
        let five = Press {
            command: true,
            ..Press::plain(K::Char('5'))
        };
        assert_eq!(s.handle(five, t, true), None);
        // Plain digits on a sheet stay digits, and never while typing.
        assert_eq!(
            s.handle(Press::plain(K::Char('2')), t, true),
            Some(Action::Digit('2'))
        );
        let typing = Press {
            captured: true,
            ..Press::plain(K::Char('2'))
        };
        assert_eq!(s.handle(typing, t, true), None);
    }

    /// v0.10.4: ⌘Z is Undo, on a sheet too, but not while a field has the
    /// key; plain z stays Snooze.
    #[test]
    fn command_z_is_undo() {
        let t = Instant::now();
        let mut s = Shortcuts::default();
        let cz = Press {
            command: true,
            ..Press::plain(K::Char('z'))
        };
        assert_eq!(s.handle(cz, t, false), Some(Action::Undo));
        assert_eq!(s.handle(cz, t, true), Some(Action::Undo));
        let typing = Press {
            captured: true,
            ..cz
        };
        assert_eq!(s.handle(typing, t, false), None);
        assert_eq!(press(&mut s, K::Char('z'), t), Some(Action::Snooze));
    }
}
