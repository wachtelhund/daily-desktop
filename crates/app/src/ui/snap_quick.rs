//! Snap states for personal matters (v0.10.0, owner: daily-ui2): the new matter sheet,
//! a personal card on the home and its page. Chained into `snap::screens()`; the Quest
//! look renders them with `scripts/snap.sh --quest`.

use super::quick_add::Msg;
use super::snap::demo_app;
use super::*;
use daily_core::matters::{MatterState, Rarity};
use daily_core::personal::{Draft, DuePick};

fn base() -> App {
    let mut a = demo_app(demo::snapshot());
    a.page = Page::Ongoing;
    a
}

fn steps(a: &mut App, t: &str) {
    use iced::widget::text_editor::{Action, Edit};
    for ch in t.chars() {
        let _ = a.update(Message::QuickAdd(Msg::Steps(Action::Edit(Edit::Insert(
            ch,
        )))));
    }
}

fn notes(a: &mut App, t: &str) {
    use iced::widget::text_editor::{Action, Edit};
    for ch in t.chars() {
        let _ = a.update(Message::QuickAdd(Msg::Notes(Action::Edit(Edit::Insert(
            ch,
        )))));
    }
}

/// The sheet filled in, ready to save.
fn sheet_filled() -> App {
    let mut a = base();
    let _ = a.update(Message::NewMatter);
    let _ = a.update(Message::QuickAdd(Msg::Title(
        "Plan the team offsite in March".into(),
    )));
    notes(
        &mut a,
        "Twelve people, two days. Budget is approved; keep it within an hour by train.",
    );
    let _ = a.update(Message::QuickAdd(Msg::Rarity(Rarity::Epic)));
    let _ = a.update(Message::QuickAdd(Msg::Due(DuePick::NextWeek)));
    steps(
        &mut a,
        "Shortlist three venues\nAsk each for a quote\nPick dates with the team",
    );
    a
}

/// Save pressed with no title and a date that does not parse.
fn sheet_invalid() -> App {
    let mut a = base();
    let _ = a.update(Message::NewMatter);
    let _ = a.update(Message::QuickAdd(Msg::Due(DuePick::Date)));
    let _ = a.update(Message::QuickAdd(Msg::Date("next friday".into())));
    let _ = a.update(Message::QuickAdd(Msg::Save));
    a
}

/// The home with two personal matters among the agent's.
fn home_personal() -> App {
    let mut a = base();
    let today = a.now.date_naive();
    let now = a.now.with_timezone(&chrono::Utc);
    let mk = |id: &str, title: &str, notes: &str, r: Rarity, due: DuePick, steps: &str| {
        Draft {
            title: title.into(),
            notes: notes.into(),
            rarity: r,
            due,
            date: String::new(),
            steps: steps.into(),
        }
        .build(id, None, today, now)
        .expect("valid demo draft")
    };
    let mut offsite = mk(
        "user-demo-offsite",
        "Plan the team offsite in March",
        "Twelve people, two days. Budget is approved.",
        Rarity::Epic,
        DuePick::Tomorrow,
        "Shortlist three venues\nAsk each for a quote\nPick dates with the team",
    );
    offsite.next_steps[0].done = true;
    let passport = mk(
        "user-demo-passport",
        "Renew my passport",
        "",
        Rarity::Common,
        DuePick::NextWeek,
        "",
    );
    a.snap.matters.push(offsite);
    a.snap.matters.push(passport);
    daily_core::matters::sort_matters(&mut a.snap.matters);
    a.rebuild();
    a.note_cards(a.clock.boot);
    a
}

/// A personal matter's page.
fn personal_detail() -> App {
    let mut a = home_personal();
    let mi = a
        .snap
        .matters
        .iter()
        .position(|m| m.id == "user-demo-offsite")
        .expect("demo matter") as u32;
    let _ = a.update(Message::OpenMatter(mi));
    a.matter_since = a.clock.boot;
    a
}

/// After a delete: the Undo line on the home.
fn home_undo() -> App {
    let mut a = home_personal();
    let mi = a
        .snap
        .matters
        .iter()
        .position(|m| m.id == "user-demo-passport")
        .expect("demo matter") as u32;
    let _ = a.update(Message::DeleteMatter(mi));
    a.note_cards(a.clock.boot);
    a
}

pub fn screens() -> Vec<(&'static str, &'static str, App)> {
    let done = {
        let mut a = home_personal();
        if let Some(m) = a
            .snap
            .matters
            .iter_mut()
            .find(|m| m.id == "user-demo-passport")
        {
            m.state = MatterState::Done;
        }
        a.rebuild();
        a
    };
    vec![
        (
            "new-matter",
            "⌘N: the new matter sheet, filled in (rarity, due, steps)",
            sheet_filled(),
        ),
        (
            "new-matter-invalid",
            "the new matter sheet after Save with no title and a bad date",
            sheet_invalid(),
        ),
        (
            "home-personal",
            "home with two personal matters (PERSONAL chip) among the agent's",
            home_personal(),
        ),
        (
            "personal-detail",
            "a personal matter's page: Hand to agent, Edit, Delete",
            personal_detail(),
        ),
        (
            "home-personal-undo",
            "home after deleting a personal matter: the Undo line",
            home_undo(),
        ),
        (
            "home-personal-filter",
            "the Personal source chip selected: only the user's own matters",
            {
                let mut a = home_personal();
                let _ = a.update(Message::Find(super::find::Msg::Toggle(
                    super::find::Chip::Extra("personal"),
                )));
                a
            },
        ),
        (
            "home-personal-done",
            "a completed personal matter leaves the cards",
            done,
        ),
    ]
}
