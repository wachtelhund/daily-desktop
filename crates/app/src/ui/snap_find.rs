//! Snap states for find & filter on the home list (v0.10.0, owner:
//! daily-ui3). Chained into `snap::screens()`; `scripts/snap.sh --quest`
//! draws the same states in the Quest look.

use super::find::{Chip, Msg, StateChip};
use super::keys::{K, Press};
use super::snap::demo_app;
use super::{App, Message, demo};
use daily_core::matters::Rarity;

/// The demo home with a spread of rarities (the chips show their colours).
fn base() -> App {
    let mut s = demo::snapshot();
    let tiers = [
        Rarity::Legendary,
        Rarity::Epic,
        Rarity::Rare,
        Rarity::Epic,
        Rarity::Common,
        Rarity::Rare,
    ];
    for (m, r) in s.matters.iter_mut().zip(tiers) {
        m.rarity = r;
    }
    demo_app(s)
}

fn with(mut a: App, f: impl FnOnce(&mut App)) -> App {
    f(&mut a);
    a
}

fn find(a: &mut App, m: Msg) {
    let _ = a.update(Message::Find(m));
}

pub fn screens() -> Vec<(&'static str, &'static str, App)> {
    vec![
        (
            "home-search",
            "Ongoing: searching \"grid\" (title, status, steps, sources), matched characters lit",
            with(base(), |a| find(a, Msg::Query("grid".into()))),
        ),
        (
            "home-filtered",
            "Ongoing: chips Waiting + Blocked and Epic chosen (OR within, AND across), counts",
            with(base(), |a| {
                find(a, Msg::Toggle(Chip::State(StateChip::Waiting)));
                find(a, Msg::Toggle(Chip::State(StateChip::Blocked)));
                find(a, Msg::Toggle(Chip::Rarity(Rarity::Epic)));
            }),
        ),
        (
            "home-empty-filter",
            "Ongoing: nothing passes the filter, with \"Clear filters\"",
            with(base(), |a| {
                find(a, Msg::Query("pelican".into()));
                find(a, Msg::Toggle(Chip::State(StateChip::Done)));
            }),
        ),
        (
            "home-keyboard-focus",
            "Ongoing: the keyboard focus ring on the second card (j j)",
            with(base(), |a| {
                for _ in 0..2 {
                    let _ = a.update(Message::Key(Press::plain(K::Char('j'))));
                }
            }),
        ),
    ]
}
