//! "New matter" / "New quest" (v0.10.0): the user's own matters.
//!
//! ⌘N anywhere, "+ New" on the home header or the palette opens a compact sheet: title,
//! notes, rarity, due date and checklist steps. ⌘↵ saves, Esc cancels (an unsaved new draft
//! is kept for the next ⌘N). A personal matter then lives on the home like the agent's:
//! steps tick, Complete / Mark resolved, rarity badge and aura, plus Edit, Delete (with Undo)
//! and "Hand to agent", which sends it to the agent as an ordinary `act` request.
//!
//! The pure rules (validation, ids, ordering, the hand-off text) are in
//! `daily_core::personal`; persistence in `crate::personal`.

use super::widgets::{faint, keys, label, muted, text};
use super::{App, FixSubject, Message, Modal};
use crate::motion;
use crate::theme::{self, color, layout, overlay, radius, size, space};
use chrono::Utc;
use daily_core::matters::{Matter, Rarity, sort_matters};
use daily_core::personal::{self as core, Draft, DuePick, Problem};
use iced::widget::{
    Column, Space, button, column, container, operation, row, text_editor, text_input,
};
use iced::{Alignment, Element, Length, Task};
use std::time::Instant;

/// The title field (focused when the sheet opens).
pub const TITLE_ID: &str = "quick-add-title";
/// The date field (for "Date").
pub const DATE_ID: &str = "quick-add-date";
/// Hint on "Hand to agent" when no agent is connected.
pub const NO_AGENT_HINT: &str = "Connect your agent first (Settings > Agent)";

/// The open sheet.
#[derive(Debug)]
pub struct Sheet {
    /// The personal matter being edited; `None`: a new one.
    pub editing: Option<String>,
    pub title: String,
    pub notes: text_editor::Content,
    pub rarity: Rarity,
    pub due: DuePick,
    pub date: String,
    pub steps: text_editor::Content,
    /// Save was pressed: a missing title shows as a problem too.
    pub tried: bool,
}

impl Sheet {
    fn new() -> Self {
        Self::of(None, &Draft::default())
    }

    fn of(editing: Option<String>, d: &Draft) -> Self {
        Self {
            editing,
            title: d.title.clone(),
            notes: text_editor::Content::with_text(&d.notes),
            rarity: d.rarity,
            due: d.due,
            date: d.date.clone(),
            steps: text_editor::Content::with_text(&d.steps),
            tried: false,
        }
    }

    /// What the fields hold now.
    pub fn draft(&self) -> Draft {
        Draft {
            title: self.title.clone(),
            notes: self.notes.text(),
            rarity: self.rarity,
            due: self.due,
            date: self.date.clone(),
            steps: self.steps.text(),
        }
    }

    /// The problems to show now: all of them once Save was pressed, before that the ones
    /// that come from something typed (not the empty title of a fresh sheet).
    pub fn shown(&self, today: chrono::NaiveDate) -> Vec<Problem> {
        let mut v = self.draft().problems(today);
        if !self.tried {
            v.retain(|p| *p != Problem::TitleMissing);
        }
        v
    }

    fn is_blank(&self) -> bool {
        self.draft() == Draft::default()
    }
}

/// The sheet's own messages.
#[derive(Debug, Clone)]
pub enum Msg {
    Title(String),
    Notes(text_editor::Action),
    Rarity(Rarity),
    Due(DuePick),
    Date(String),
    Steps(text_editor::Action),
    Save,
    Cancel,
}

/// App-side state: the last deleted matter (for Undo) and an unsaved new draft.
#[derive(Debug, Default)]
pub struct State {
    pub undo: Option<Matter>,
    stash: Option<Box<Sheet>>,
}

/// "New matter" (Classic) / "New quest" (Quest).
pub fn new_label() -> &'static str {
    if theme::quest() {
        "New quest"
    } else {
        "New matter"
    }
}

fn noun() -> &'static str {
    if theme::quest() { "quest" } else { "matter" }
}

impl App {
    /// Open the sheet: a new matter (`None`; an unsaved draft comes back) or personal
    /// matter `mi` to edit.
    pub(super) fn open_quick_add(&mut self, edit: Option<u32>) -> Task<Message> {
        if self.first_run.is_first_run() {
            return Task::none();
        }
        let sheet = match edit {
            Some(mi) => match self.snap.matters.get(mi as usize) {
                Some(m) if m.is_personal() => {
                    Box::new(Sheet::of(Some(m.id.clone()), &Draft::of(m)))
                }
                _ => return Task::none(),
            },
            None => self
                .quick
                .stash
                .take()
                .unwrap_or_else(|| Box::new(Sheet::new())),
        };
        self.close_modal();
        self.modal = Some(Modal::QuickAdd(sheet));
        operation::focus(TITLE_ID)
    }

    /// The sheet closes without saving: a new, non-empty draft waits for the next ⌘N.
    pub(super) fn stash_quick_add(&mut self, s: Box<Sheet>) {
        if s.editing.is_none() && !s.is_blank() {
            self.quick.stash = Some(s);
        }
    }

    pub(super) fn quick_add_msg(&mut self, m: Msg) -> Task<Message> {
        let Some(Modal::QuickAdd(s)) = self.modal.as_mut() else {
            return Task::none();
        };
        match m {
            Msg::Title(t) => s.title = t,
            Msg::Notes(a) => s.notes.perform(a),
            Msg::Rarity(r) => s.rarity = r,
            Msg::Due(d) => {
                s.due = d;
                if d == DuePick::Date {
                    return operation::focus(DATE_ID);
                }
            }
            Msg::Date(t) => s.date = t,
            Msg::Steps(a) => s.steps.perform(a),
            Msg::Save => return self.quick_add_save(),
            Msg::Cancel => {
                // Cancel means it: no draft kept.
                self.modal = None;
            }
        }
        Task::none()
    }

    /// Save the sheet: problems show inline (the sheet stays), else the matter is on the
    /// home at once and written to the store in the background.
    fn quick_add_save(&mut self) -> Task<Message> {
        let today = self.now.date_naive();
        let now = self.now.with_timezone(&Utc);
        let Some(Modal::QuickAdd(s)) = self.modal.as_mut() else {
            return Task::none();
        };
        s.tried = true;
        let prev = s
            .editing
            .as_deref()
            .and_then(|id| self.snap.matters.iter().find(|m| m.id == id));
        let id = match prev {
            Some(p) => p.id.clone(),
            None => crate::personal::new_id(),
        };
        match s.draft().build(&id, prev, today, now) {
            Ok(m) => {
                let edited = prev.is_some();
                self.modal = None;
                self.quick.stash = None;
                self.notice = Some(if edited {
                    "Changes saved"
                } else if theme::quest() {
                    "Quest added"
                } else {
                    "Matter added"
                });
                self.put_personal(m);
                Task::none()
            }
            Err(p) if p.contains(&Problem::TitleMissing) || p.contains(&Problem::TitleTooLong) => {
                operation::focus(TITLE_ID)
            }
            Err(_) => Task::none(),
        }
    }

    /// Show `m` (new or changed) at once and persist it.
    fn put_personal(&mut self, m: Matter) {
        match self.snap.matters.iter_mut().find(|x| x.id == m.id) {
            Some(slot) => *slot = m.clone(),
            None => self.snap.matters.push(m.clone()),
        }
        sort_matters(&mut self.snap.matters);
        self.rebuild();
        if self.agent_live {
            crate::personal::save(m);
        }
    }

    /// Tick / untick a step of a personal matter: local only (nothing goes to the agent).
    pub(super) fn personal_tick(&mut self, mi: u32, si: u32) {
        let now = self.now.with_timezone(&Utc);
        let Some(mut m) = self.snap.matters.get(mi as usize).cloned() else {
            return;
        };
        let Some(step) = m
            .next_steps
            .get(si as usize)
            .map(|s| (s.id.clone(), s.done))
        else {
            return;
        };
        if core::tick(&mut m, &step.0, !step.1, now) {
            let t = Instant::now();
            self.step_since.insert((m.id.clone(), step.0), t);
            self.clock
                .keep_until(t + motion::dur::STRIKE + motion::dur::CHECK);
            self.put_personal(m);
        }
    }

    /// Complete / Mark resolved on a personal matter.
    pub(super) fn personal_complete(&mut self, mi: u32) {
        let now = self.now.with_timezone(&Utc);
        if let Some(mut m) = self.snap.matters.get(mi as usize).cloned() {
            core::complete(&mut m, now);
            self.put_personal(m);
        }
    }

    /// Delete personal matter `mi` (Undo brings it back).
    pub(super) fn delete_personal(&mut self, mi: u32) {
        if !self
            .snap
            .matters
            .get(mi as usize)
            .is_some_and(Matter::is_personal)
        {
            return;
        }
        let m = self.snap.matters.remove(mi as usize);
        if self.matter_open.as_deref() == Some(m.id.as_str()) {
            self.start_matter_slide(true);
            self.matter_open = None;
            self.evidence = None;
        }
        self.step_select.retain(|(id, _)| *id != m.id);
        if self.agent_live {
            crate::personal::delete(m.id.clone());
        }
        self.quick.undo = Some(m);
        self.rebuild();
    }

    pub(super) fn undo_delete(&mut self) {
        if let Some(m) = self.quick.undo.take() {
            self.put_personal(m);
        }
    }

    /// "Hand to agent": the matter, its notes and steps as the prompt of an `act` on it
    /// (the same request as Act; recorded in the tray like any request).
    pub(super) fn hand_to_agent(&mut self, mi: u32) -> Task<Message> {
        if self.agent_missing {
            self.notice = Some("Connect your agent first");
            return Task::none();
        }
        let Some(m) = self
            .snap
            .matters
            .get(mi as usize)
            .filter(|m| m.is_personal())
        else {
            return Task::none();
        };
        let prompt = core::hand_off_prompt(m);
        let Some((target, title)) = self.fix_target(FixSubject::Matter(mi)) else {
            return Task::none();
        };
        let out = self.fixes.send_act(target, title, prompt, Instant::now());
        let local = out.request_id().to_owned();
        let id = self.send(out);
        self.fixes.rekey(&local, &id);
        self.sync_tray_cards();
        self.notice = Some("Handed to your agent");
        Task::none()
    }
}

// --- View ---------------------------------------------------------------------------

fn wrap(m: Msg) -> Message {
    Message::QuickAdd(m)
}

/// The small "PERSONAL" chip on a personal matter's card and page.
pub fn personal_chip<'a>() -> Element<'a, Message> {
    let c = color::TEXT_MUTED.get();
    container(
        text("PERSONAL")
            .size(size::SMALL)
            .font(theme::MONO_BOLD)
            .color(c)
            .wrapping(iced::widget::text::Wrapping::None),
    )
    .padding([space::XXS, space::SM])
    .style(theme::pill(c))
    .into()
}

/// "+ New" on the home header.
pub fn new_button<'a>() -> Element<'a, Message> {
    if theme::quest() {
        return super::quest_window::action("+ New", Some(Message::NewMatter));
    }
    button(
        row![
            text("+ New")
                .size(size::SMALL)
                .font(theme::SANS_SEMIBOLD)
                .wrapping(iced::widget::text::Wrapping::None),
            keys("⌘ N"),
        ]
        .spacing(space::SM)
        .align_y(Alignment::Center),
    )
    .padding([space::XS, space::MD])
    .style(theme::chip(false))
    .on_press(Message::NewMatter)
    .into()
}

/// "Hand to agent" (Classic, primary): disabled with a hint when no agent is connected.
pub fn hand_button<'a>(mi: u32, agent: bool) -> Element<'a, Message> {
    let b = button(
        text("Hand to agent")
            .size(size::SMALL)
            .font(theme::SANS_SEMIBOLD)
            .wrapping(iced::widget::text::Wrapping::None),
    )
    .padding([space::SM, space::LG])
    .style(theme::button_primary)
    .on_press_maybe(agent.then_some(Message::HandToAgent(mi)));
    if agent {
        b.into()
    } else {
        super::quest_window::tip(b, NO_AGENT_HINT)
    }
}

/// "Hand to agent" in a Quest window footer.
pub fn hand_action<'a>(mi: u32, agent: bool) -> Element<'a, Message> {
    let on = agent.then_some(Message::HandToAgent(mi));
    if agent {
        super::quest_window::action("Hand to agent", on)
    } else {
        super::quest_window::action_tip("Hand to agent", on, NO_AGENT_HINT)
    }
}

/// Edit and Delete on a personal matter's page (Classic).
pub fn manage_row<'a>(mi: u32) -> Element<'a, Message> {
    let b = |l: &'a str, m: Message| {
        button(
            text(l)
                .size(size::SMALL)
                .wrapping(iced::widget::text::Wrapping::None),
        )
        .padding([space::XS, space::MD])
        .style(theme::button_ghost)
        .on_press(m)
    };
    row![
        faint("Your own, kept on this Mac").size(size::SMALL),
        Space::new().width(Length::Fill),
        b("Edit", Message::EditMatter(mi)),
        b("Delete", Message::DeleteMatter(mi)),
    ]
    .spacing(space::SM)
    .align_y(Alignment::Center)
    .into()
}

/// The quiet "Deleted … · Undo" line on the home.
pub fn undo_bar(app: &App) -> Option<Element<'_, Message>> {
    let m = app.quick.undo.as_ref()?;
    let t = super::widgets::ellipsize(&m.title, 60);
    let undo = button(text("Undo").size(size::SMALL).color(color::ACCENT))
        .padding([space::XS, space::MD])
        .style(theme::button_ghost)
        .on_press(Message::UndoDelete);
    Some(
        container(
            row![
                text(format!("Deleted “{t}”"))
                    .size(size::SMALL)
                    .color(color::TEXT_MUTED)
                    .width(Length::Fill),
                undo,
            ]
            .spacing(space::MD)
            .align_y(Alignment::Center),
        )
        .padding([space::XS, space::LG])
        .width(Length::Fill)
        .style(theme::card)
        .into(),
    )
}

fn problem_line<'a>(shown: &[Problem], field: &str) -> Option<Element<'a, Message>> {
    let msgs: Vec<String> = shown
        .iter()
        .filter(|p| p.field() == field)
        .map(|p| p.message())
        .collect();
    (!msgs.is_empty()).then(|| {
        text(msgs.join(" "))
            .size(size::SMALL)
            .color(color::URGENT)
            .into()
    })
}

fn field_block<'a>(
    name: &'a str,
    note: Option<Element<'a, Message>>,
    input: Element<'a, Message>,
    problem: Option<Element<'a, Message>>,
) -> Element<'a, Message> {
    let mut head = row![label(name), Space::new().width(Length::Fill)].align_y(Alignment::Center);
    if let Some(n) = note {
        head = head.push(n);
    }
    let mut c = column![head, input].spacing(space::XS);
    if let Some(p) = problem {
        c = c.push(p);
    }
    c.into()
}

fn rarity_picker<'a>(sel: Rarity) -> Element<'a, Message> {
    let mut r = row![].spacing(space::SM);
    for rr in [
        Rarity::Common,
        Rarity::Rare,
        Rarity::Epic,
        Rarity::Legendary,
    ] {
        let on = rr == sel;
        let c = theme::rarity_color(rr);
        let inner = text(theme::rarity_label(rr).to_uppercase())
            .size(size::SMALL)
            .font(theme::MONO_BOLD)
            .color(c)
            .wrapping(iced::widget::text::Wrapping::None);
        // Quest: every rarity on its dark plate (the light ones vanish on parchment).
        let body: Element<'a, Message> = if on || theme::quest() {
            container(inner)
                .padding([space::XXS, space::SM])
                .style(theme::rarity_badge(rr))
                .into()
        } else {
            container(inner).padding([space::XXS, space::SM]).into()
        };
        r = r.push(
            button(body)
                .padding(space::XXS)
                .style(theme::chip(on))
                .on_press(wrap(Msg::Rarity(rr))),
        );
    }
    r.into()
}

fn due_picker<'a>(s: &'a Sheet, today: chrono::NaiveDate) -> Element<'a, Message> {
    let mut r = row![].spacing(space::SM).align_y(Alignment::Center);
    for d in DuePick::ALL {
        r = r.push(
            button(
                text(d.label())
                    .size(size::SMALL)
                    .wrapping(iced::widget::text::Wrapping::None),
            )
            .padding([space::XS, space::MD])
            .style(theme::chip(s.due == d))
            .on_press(wrap(Msg::Due(d))),
        );
    }
    if s.due == DuePick::Date {
        r = r.push(
            text_input("YYYY-MM-DD", &s.date)
                .id(DATE_ID)
                .on_input(|t| wrap(Msg::Date(t)))
                .on_submit(wrap(Msg::Save))
                .font(theme::MONO.get())
                .size(size::SMALL)
                .padding([space::XS, space::MD])
                .width(Length::Fixed(132.0))
                .style(theme::field),
        );
    }
    // What the pick means, as a date (mono).
    if let Ok(Some(day)) = s.draft().due_day(today) {
        r = r.push(
            super::widgets::mono(super::ongoing::due_label(
                core::all_day(day),
                today_at(today),
            ))
            .size(size::SMALL)
            .color(color::TEXT_MUTED),
        );
    }
    r.wrap().into()
}

/// Noon local time on `day` (for the due label's day maths).
fn today_at(day: chrono::NaiveDate) -> chrono::DateTime<chrono::Local> {
    use chrono::TimeZone;
    chrono::Local
        .from_local_datetime(&day.and_hms_opt(12, 0, 0).unwrap_or_default())
        .earliest()
        .unwrap_or_else(chrono::Local::now)
}

fn body<'a>(app: &'a App, s: &'a Sheet) -> Element<'a, Message> {
    let today = app.now.date_naive();
    let shown = s.shown(today);
    let title = text_input(
        if theme::quest() {
            "What is the quest?"
        } else {
            "What needs doing?"
        },
        &s.title,
    )
    .id(TITLE_ID)
    .on_input(|t| wrap(Msg::Title(t)))
    .on_submit(wrap(Msg::Save))
    .font(theme::SANS.get())
    .size(size::BODY)
    .padding([space::SM, space::MD])
    .style(theme::field);
    let notes = text_editor(&s.notes)
        .placeholder("Anything worth remembering (optional)")
        .on_action(|a| wrap(Msg::Notes(a)))
        .font(theme::SANS.get())
        .size(size::BODY)
        .padding(space::MD)
        .height(Length::Fixed(72.0))
        .style(theme::editor);
    let steps = text_editor(&s.steps)
        .placeholder("One step per line (optional)")
        .on_action(|a| wrap(Msg::Steps(a)))
        .font(theme::SANS.get())
        .size(size::BODY)
        .padding(space::MD)
        .height(Length::Fixed(96.0))
        .style(theme::editor);
    let n_steps = s.draft().step_lines().len();
    let steps_note = super::widgets::mono(format!("{n_steps}/{}", core::STEPS_MAX))
        .size(size::SMALL)
        .color(color::TEXT_FAINT);
    Column::new()
        .push(field_block(
            "TITLE",
            None,
            title.into(),
            problem_line(&shown, "title"),
        ))
        .push(field_block(
            "NOTES",
            None,
            notes.into(),
            problem_line(&shown, "notes"),
        ))
        .push(field_block("RARITY", None, rarity_picker(s.rarity), None))
        .push(field_block(
            "DUE",
            None,
            due_picker(s, today),
            problem_line(&shown, "due"),
        ))
        .push(field_block(
            if theme::quest() {
                "OBJECTIVES"
            } else {
                "STEPS"
            },
            Some(steps_note.into()),
            steps.into(),
            problem_line(&shown, "steps"),
        ))
        .spacing(space::LG)
        .into()
}

fn save_label(s: &Sheet) -> String {
    match (&s.editing, theme::quest()) {
        (Some(_), _) => "Save changes".to_owned(),
        (None, true) => "Add quest".to_owned(),
        (None, false) => "Add matter".to_owned(),
    }
}

fn heading(s: &Sheet) -> &'static str {
    match (&s.editing, theme::quest()) {
        (Some(_), true) => "Edit quest",
        (Some(_), false) => "Edit matter",
        (None, _) => new_label(),
    }
}

/// The sheet, centred over the app.
pub fn view<'a>(app: &'a App, s: &'a Sheet) -> Element<'a, Message> {
    let hint = || faint("⌘↵ save · Esc cancel").size(size::SMALL);
    if theme::quest() {
        // The texture-free hero window (like first run): it sizes to its
        // content wherever it is placed. Buttons sit at the end of the page.
        use super::quest_window::action;
        let foot = row![
            hint(),
            Space::new().width(Length::Fill),
            action("Cancel", Some(wrap(Msg::Cancel))),
            action(save_label(s), Some(wrap(Msg::Save))),
        ]
        .spacing(space::SM)
        .align_y(Alignment::Center);
        let win = super::quest_frame::window(
            heading(s),
            column![body(app, s), foot].spacing(space::XL),
            layout::HELP_W + space::XXL * 3.0,
        );
        return iced::widget::scrollable(win)
            .style(theme::scrollbar)
            .height(Length::Shrink)
            .into();
    }
    let head = column![
        row![
            text(heading(s))
                .size(size::PAGE)
                .font(theme::SANS_BOLD)
                .width(Length::Fill),
            keys("esc"),
        ]
        .align_y(Alignment::Center),
        muted(format!(
            "Your own {}, kept on this Mac. Your agent sees it only when you hand it over.",
            noun()
        ))
        .size(size::SMALL),
    ]
    .spacing(space::XS);
    let foot = row![
        hint(),
        Space::new().width(Length::Fill),
        super::widgets::ghost("Cancel", Some(wrap(Msg::Cancel))),
        button(
            text(save_label(s))
                .size(size::SMALL)
                .font(theme::SANS_SEMIBOLD)
        )
        .padding([space::SM, space::LG])
        .style(theme::button_primary)
        .on_press(wrap(Msg::Save)),
    ]
    .spacing(space::SM)
    .align_y(Alignment::Center);
    container(
        container(column![head, body(app, s), foot].spacing(space::XL))
            .padding(space::XL)
            .width(Length::Fill)
            .style(theme::glass(radius::LG)),
    )
    .padding(overlay::EDGE_W)
    .width(Length::Fixed(layout::HELP_W + space::XXL * 2.0))
    .style(theme::gradient_edge(radius::LG, true))
    .into()
}

#[cfg(test)]
mod tests {
    use super::super::{Page, demo, derived::Target, keys, snap::demo_app};
    use super::*;
    use daily_core::matters::MatterState;
    use iced::widget::text_editor::{Action, Edit};

    fn app() -> App {
        let mut a = demo_app(demo::snapshot());
        a.page = Page::Ongoing;
        a
    }

    fn chord(c: char) -> Message {
        Message::Key(keys::Press {
            command: true,
            ..keys::Press::plain(if c == '\n' {
                keys::K::Enter
            } else {
                keys::K::Char(c)
            })
        })
    }

    fn sheet(a: &App) -> &Sheet {
        match &a.modal {
            Some(Modal::QuickAdd(s)) => s,
            _ => panic!("the new matter sheet is not open"),
        }
    }

    fn type_steps(a: &mut App, t: &str) {
        for ch in t.chars() {
            let _ = a.update(Message::QuickAdd(Msg::Steps(Action::Edit(Edit::Insert(
                ch,
            )))));
        }
    }

    fn type_notes(a: &mut App, t: &str) {
        for ch in t.chars() {
            let _ = a.update(Message::QuickAdd(Msg::Notes(Action::Edit(Edit::Insert(
                ch,
            )))));
        }
    }

    /// Create one through the sheet; returns its index.
    fn create(a: &mut App, title: &str, steps: &str) -> u32 {
        let _ = a.update(Message::NewMatter);
        let _ = a.update(Message::QuickAdd(Msg::Title(title.into())));
        type_steps(a, steps);
        let _ = a.update(Message::QuickAdd(Msg::Save));
        assert!(a.modal.is_none(), "saved and closed");
        a.snap
            .matters
            .iter()
            .position(|m| m.title == title)
            .expect("on the home") as u32
    }

    fn personal(a: &App) -> Vec<&Matter> {
        a.snap.matters.iter().filter(|m| m.is_personal()).collect()
    }

    #[test]
    fn command_n_opens_the_sheet_everywhere() {
        let mut a = app();
        let _ = a.update(chord('n'));
        assert!(sheet(&a).editing.is_none());
        // Over the palette too; a second ⌘N keeps the open sheet.
        let mut a = app();
        let _ = a.update(Message::PaletteOpen);
        let _ = a.update(chord('n'));
        let _ = a.update(Message::QuickAdd(Msg::Title("Keep me".into())));
        let _ = a.update(chord('n'));
        assert_eq!(sheet(&a).title, "Keep me");
        // The palette action and the header button open it as well.
        let mut a = app();
        let _ = a.update(Message::PaletteOpen);
        let i = a
            .derived
            .palette
            .iter()
            .position(|e| e.target == Target::NewMatter)
            .unwrap();
        assert_eq!(a.derived.palette[i].title, "New matter");
        let _ = a.run_target(Target::NewMatter);
        assert!(matches!(a.modal, Some(Modal::QuickAdd(_))));
        // Not on the first-run screen.
        let mut s = demo::snapshot();
        s.setup_complete = false;
        let mut a = demo_app(s);
        let _ = a.update(chord('n'));
        assert!(a.modal.is_none());
    }

    #[test]
    fn validation_is_inline_and_never_blocks() {
        let mut a = app();
        let n = a.snap.matters.len();
        let _ = a.update(Message::NewMatter);
        let today = a.now.date_naive();
        assert!(
            sheet(&a).shown(today).is_empty(),
            "a fresh sheet shows no error"
        );
        let _ = a.update(chord('\n'));
        assert_eq!(sheet(&a).shown(today), [Problem::TitleMissing]);
        assert_eq!(a.snap.matters.len(), n, "nothing saved");
        let _ = a.update(Message::QuickAdd(Msg::Title("Pay rent".into())));
        let _ = a.update(Message::QuickAdd(Msg::Due(DuePick::Date)));
        let _ = a.update(Message::QuickAdd(Msg::Date("next friday".into())));
        assert_eq!(sheet(&a).shown(today), [Problem::DateInvalid]);
        let _ = a.update(Message::QuickAdd(Msg::Save));
        assert!(a.modal.is_some(), "still open to fix the date");
        let _ = a.update(Message::QuickAdd(Msg::Date("2026-12-24".into())));
        let _ = a.update(chord('\n'));
        assert!(a.modal.is_none());
        assert_eq!(a.snap.matters.len(), n + 1);
    }

    #[test]
    fn create_shows_it_on_home_in_priority_order() {
        let mut a = app();
        let _ = a.update(Message::NewMatter);
        let _ = a.update(Message::QuickAdd(Msg::Title("Plan the offsite".into())));
        type_notes(&mut a, "Venue for 12");
        let _ = a.update(Message::QuickAdd(Msg::Rarity(Rarity::Epic)));
        let _ = a.update(Message::QuickAdd(Msg::Due(DuePick::Tomorrow)));
        type_steps(&mut a, "Shortlist venues\nAsk for quotes");
        let _ = a.update(chord('\n'));
        let mine = personal(&a);
        assert_eq!(mine.len(), 1);
        let m = mine[0];
        assert_eq!(
            (m.title.as_str(), m.status.as_str(), m.rarity),
            ("Plan the offsite", "Venue for 12", Rarity::Epic)
        );
        assert_eq!(m.next_steps.len(), 2);
        assert_eq!(m.priority, 1, "epic due tomorrow");
        assert_eq!(a.notice, Some("Matter added"));
        // On home, among the cards (actionable), before the agent's lower priorities.
        let (cards, _) = super::super::ongoing::split_fresh(&a);
        let id = m.id.clone();
        let pos = |id: &str| {
            cards
                .iter()
                .position(|&i| a.snap.matters[i as usize].id == id)
        };
        let p = pos(&id).expect("a card");
        for &i in &cards {
            let other = &a.snap.matters[i as usize];
            if !other.is_personal() && other.priority > 1 {
                assert!(p < pos(&other.id).unwrap(), "{} sorts after", other.id);
            }
        }
        // A personal matter without steps is still a card.
        let mi = create(&mut a, "Call the landlord", "");
        assert!(super::super::ongoing::actionable(
            &a,
            &a.snap.matters[mi as usize]
        ));
    }

    #[test]
    fn edit_keeps_the_matter_and_its_ticks() {
        let mut a = app();
        let mi = create(&mut a, "Taxes", "Receipts\nForm");
        let id = a.snap.matters[mi as usize].id.clone();
        let _ = a.update(Message::StepToggle(mi, 0));
        let mi = a.snap.matters.iter().position(|m| m.id == id).unwrap() as u32;
        let _ = a.update(Message::EditMatter(mi));
        assert_eq!(sheet(&a).editing.as_deref(), Some(id.as_str()));
        assert_eq!(sheet(&a).title, "Taxes");
        let _ = a.update(Message::QuickAdd(Msg::Title("Taxes 2026".into())));
        let _ = a.update(Message::QuickAdd(Msg::Save));
        let mine = personal(&a);
        assert_eq!(mine.len(), 1);
        assert_eq!(
            (mine[0].id.as_str(), mine[0].title.as_str()),
            (id.as_str(), "Taxes 2026")
        );
        assert!(mine[0].next_steps[0].done, "the tick survives the edit");
        assert_eq!(a.notice, Some("Changes saved"));
        // Agent matters are not editable here.
        let agent = a
            .snap
            .matters
            .iter()
            .position(|m| !m.is_personal())
            .unwrap() as u32;
        let _ = a.update(Message::EditMatter(agent));
        assert!(a.modal.is_none());
    }

    #[test]
    fn delete_and_undo() {
        let mut a = app();
        let mi = create(&mut a, "Return the parcel", "");
        let _ = a.update(Message::OpenMatter(mi));
        let n = a.snap.matters.len();
        let _ = a.update(Message::DeleteMatter(mi));
        assert_eq!(a.snap.matters.len(), n - 1);
        assert!(a.matter_open.is_none(), "back to the list");
        assert!(personal(&a).is_empty());
        let _ = a.update(Message::UndoDelete);
        assert_eq!(personal(&a)[0].title, "Return the parcel");
        assert!(a.quick.undo.is_none());
        // Agent matters are never deleted here.
        let agent = a
            .snap
            .matters
            .iter()
            .position(|m| !m.is_personal())
            .unwrap() as u32;
        let _ = a.update(Message::DeleteMatter(agent));
        assert_eq!(a.snap.matters.len(), n);
    }

    #[test]
    fn steps_and_complete_stay_local() {
        let mut a = app();
        let mi = create(&mut a, "Errands", "Post office\nPharmacy");
        let id = a.snap.matters[mi as usize].id.clone();
        let idx = |a: &App| a.snap.matters.iter().position(|m| m.id == id).unwrap() as u32;
        let _ = a.update(Message::StepToggle(idx(&a), 0));
        let _ = a.update(Message::StepToggle(idx(&a), 1));
        let m = &a.snap.matters[idx(&a) as usize];
        assert!(m.next_steps.iter().all(|s| s.done));
        assert_eq!(m.state, MatterState::Done, "the last step completes it");
        assert!(a.agent_out.is_empty(), "no step_done goes to the agent");
        let mi = create(&mut a, "Water the plants", "");
        let _ = a.update(Message::Resolve(mi));
        assert_eq!(a.snap.matters[mi as usize].state, MatterState::Done);
        assert!(a.agent_out.is_empty());
    }

    #[test]
    fn hand_to_agent_sends_an_act_with_everything() {
        let mut a = app();
        let _ = a.update(Message::NewMatter);
        let _ = a.update(Message::QuickAdd(Msg::Title("Renew passport".into())));
        type_notes(&mut a, "Expires in March");
        type_steps(&mut a, "Book a photo");
        let _ = a.update(Message::QuickAdd(Msg::Save));
        let mi = a.snap.matters.iter().position(|m| m.is_personal()).unwrap() as u32;
        let id = a.snap.matters[mi as usize].id.clone();
        let _ = a.update(Message::HandToAgent(mi));
        let Some(super::super::fix::Outgoing::Act { target, prompt, .. }) = a.agent_out.last()
        else {
            panic!("an act request: {:?}", a.agent_out);
        };
        assert_eq!(target.id, id);
        assert_eq!(target.kind, super::super::fix::Kind::Matter);
        for want in [
            "Title: Renew passport",
            "Notes:\nExpires in March",
            "- [ ] Book a photo",
        ] {
            assert!(prompt.contains(want), "{want:?} in {prompt}");
        }
        // The same request path as Act: a Request::Act about the matter.
        assert!(matches!(
            a.agent_out.last().unwrap().to_request(),
            crate::agent::Request::Act { .. }
        ));
        assert!(a.matter_run(&id).is_some(), "the card shows it working");
        assert_eq!(a.notice, Some("Handed to your agent"));
        // No agent: nothing is sent.
        let mut a = app();
        let mi = create(&mut a, "Solo", "");
        a.agent_missing = true;
        let _ = a.update(Message::HandToAgent(mi));
        assert!(a.agent_out.is_empty());
    }

    #[test]
    fn esc_keeps_a_draft_cancel_drops_it() {
        let mut a = app();
        let _ = a.update(Message::NewMatter);
        let _ = a.update(Message::QuickAdd(Msg::Title("Half typed".into())));
        let _ = a.update(Message::Key(keys::Press::plain(keys::K::Escape)));
        assert!(a.modal.is_none());
        let _ = a.update(chord('n'));
        assert_eq!(sheet(&a).title, "Half typed");
        let _ = a.update(Message::QuickAdd(Msg::Cancel));
        assert!(a.modal.is_none());
        let _ = a.update(chord('n'));
        assert_eq!(sheet(&a).title, "");
    }

    #[test]
    fn agent_pushes_leave_personal_matters_on_home() {
        let mut a = app();
        create(&mut a, "Mine", "");
        let agent_ids: Vec<String> = a
            .snap
            .matters
            .iter()
            .filter(|m| !m.is_personal())
            .map(|m| m.id.clone())
            .collect();
        let _ = a.update(Message::Bus(crate::runtime::Bus::Sync(
            daily_core::SyncEvent::Removed {
                feed: daily_core::Feed::Matters,
                ids: agent_ids,
            },
        )));
        assert_eq!(a.snap.matters.len(), 1);
        assert!(a.snap.matters[0].is_personal());
    }

    // --- Find & filter, snooze, keyboard (merged v0.10.0 features) ---------------

    use super::super::find::{Chip, Msg as FindMsg};

    fn count(a: &App, c: Chip) -> Option<u32> {
        a.find
            .out
            .chips
            .iter()
            .find(|(x, _)| *x == c)
            .map(|&(_, n)| n)
    }

    fn shown(a: &App) -> Vec<String> {
        a.find_order()
            .iter()
            .map(|&i| a.snap.matters[i as usize].id.clone())
            .collect()
    }

    const PERSONAL: Chip = Chip::Extra("personal");

    #[test]
    fn personal_chip_filters_with_counts() {
        let mut a = app();
        assert_eq!(count(&a, PERSONAL), Some(0), "the chip is there, empty");
        create(&mut a, "Book the dentist", "");
        create(&mut a, "Renew passport", "Photo");
        assert_eq!(count(&a, PERSONAL), Some(2));
        assert_eq!(PERSONAL.label(), "Personal");
        assert_eq!(PERSONAL.group(), super::super::find::Group::Source);
        let _ = a.update(Message::Find(FindMsg::Toggle(PERSONAL)));
        let ids = shown(&a);
        assert_eq!(ids.len(), 2, "{ids:?}");
        assert!(ids.iter().all(|id| core::is_personal_id(id)));
        // Counts are faceted: a state chip counts only personal ones now.
        let active = Chip::State(super::super::find::StateChip::NeedsYou);
        assert_eq!(count(&a, active), Some(2));
        // A snoozed one leaves the count (it waits in Snoozed).
        let mi = a
            .snap
            .matters
            .iter()
            .position(|m| m.title == "Renew passport")
            .unwrap() as u32;
        let _ = a.update(Message::Snooze(super::super::snooze::Msg::Menu(mi)));
        let _ = a.update(Message::Snooze(super::super::snooze::Msg::Pick(
            crate::snooze::Preset::Tomorrow,
        )));
        assert_eq!(count(&a, PERSONAL), Some(1));
        // Persisted by key like every chip.
        assert_eq!(Chip::from_key("extra:personal"), Some(PERSONAL));
    }

    #[test]
    fn search_finds_personal_by_title_notes_and_steps() {
        let mut a = app();
        let _ = a.update(Message::NewMatter);
        let _ = a.update(Message::QuickAdd(Msg::Title("Plan the offsite".into())));
        type_notes(&mut a, "Venue near the lighthouse");
        type_steps(&mut a, "Call the caterer");
        let _ = a.update(Message::QuickAdd(Msg::Save));
        let id = personal(&a)[0].id.clone();
        for q in ["offsite", "lighthouse", "caterer"] {
            let _ = a.update(Message::Find(FindMsg::Query(q.into())));
            assert_eq!(shown(&a), std::slice::from_ref(&id), "{q}");
            assert!(a.find.out.hits.contains_key(&id), "{q}");
        }
        let _ = a.update(Message::Find(FindMsg::Query("zzqx".into())));
        assert!(shown(&a).is_empty());
    }

    #[test]
    fn snooze_works_on_personal_matters() {
        let mut a = app();
        let mi = create(&mut a, "Water the plants", "Kitchen");
        let id = a.snap.matters[mi as usize].id.clone();
        let _ = a.update(Message::Snooze(super::super::snooze::Msg::Menu(mi)));
        assert!(matches!(a.modal, Some(Modal::Snooze(_))));
        let _ = a.update(Message::Snooze(super::super::snooze::Msg::Pick(
            crate::snooze::Preset::UntilChange,
        )));
        assert!(a.is_snoozed(&id));
        assert!(!shown(&a).contains(&id), "off the list while snoozed");
        // "Until it changes": the user's own edit is the change.
        let idx = |a: &App| a.snap.matters.iter().position(|m| m.id == id).unwrap() as u32;
        a.now += chrono::Duration::minutes(5);
        let _ = a.update(Message::EditMatter(idx(&a)));
        let _ = a.update(Message::QuickAdd(Msg::Title(
            "Water the plants (all)".into(),
        )));
        let _ = a.update(Message::QuickAdd(Msg::Save));
        assert!(!a.is_snoozed(&id), "woke on the edit");
        assert!(shown(&a).contains(&id));
        // Deleting a snoozed one forgets the snooze.
        let _ = a.update(Message::Snooze(super::super::snooze::Msg::Menu(idx(&a))));
        let _ = a.update(Message::Snooze(super::super::snooze::Msg::Pick(
            crate::snooze::Preset::NextWeek,
        )));
        assert!(a.is_snoozed(&id));
        let _ = a.update(Message::DeleteMatter(idx(&a)));
        assert!(!a.is_snoozed(&id));
        // Completing one forgets it too.
        let mi = create(&mut a, "Return the parcel", "");
        let pid = a.snap.matters[mi as usize].id.clone();
        let _ = a.update(Message::Snooze(super::super::snooze::Msg::Menu(mi)));
        let _ = a.update(Message::Snooze(super::super::snooze::Msg::Pick(
            crate::snooze::Preset::Tomorrow,
        )));
        let mi = a.snap.matters.iter().position(|m| m.id == pid).unwrap() as u32;
        let _ = a.update(Message::Resolve(mi));
        assert!(!a.is_snoozed(&pid));
    }

    #[test]
    fn j_k_and_enter_open_personal_matters() {
        let mut a = app();
        create(&mut a, "My own errand", "");
        let _ = a.update(Message::Find(FindMsg::Toggle(PERSONAL)));
        let _ = a.update(Message::Key(keys::Press::plain(keys::K::Char('j'))));
        let id = a.find.focus.clone().expect("focused");
        assert!(core::is_personal_id(&id));
        let _ = a.update(Message::Key(keys::Press::plain(keys::K::Enter)));
        assert_eq!(a.matter_open.as_deref(), Some(id.as_str()));
        // Without the chip: j walks onto it among the agent's cards.
        let _ = a.update(Message::Key(keys::Press::plain(keys::K::Escape)));
        let _ = a.update(Message::Find(FindMsg::Clear));
        let order = shown(&a);
        let at = order.iter().position(|x| *x == id).unwrap();
        a.find.focus = None;
        for _ in 0..=at {
            let _ = a.update(Message::Key(keys::Press::plain(keys::K::Char('j'))));
        }
        assert_eq!(a.find.focus.as_deref(), Some(id.as_str()));
        let _ = a.update(Message::Key(keys::Press::plain(keys::K::Enter)));
        assert_eq!(a.matter_open.as_deref(), Some(id.as_str()));
    }
}
