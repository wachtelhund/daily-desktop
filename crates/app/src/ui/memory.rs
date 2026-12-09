//! "Decisions & facts": a matter's memory, shown and edited in its Act chat
//! panel (v0.5.2). Rows are the agent's and the user's confirmed decisions
//! and facts; the user edits inline (click the text, Enter saves, Esc
//! cancels), deletes without a dialog (a quiet Undo), and adds new ones.
//! Every edit here is `source: "user"`.

use super::widgets::{faint, muted};
use super::{App, Message};
use crate::theme::{color, size, space};
use iced::widget::{Column, button, column, container, row, scrollable, text, text_input};
use iced::{Alignment, Background, Element, Length, Theme};

pub const TEXT_ID: &str = "memory-text";
/// Longest text and key the store accepts (SETUP.md "Matter memory").
pub const TEXT_MAX: usize = 1000;
pub const KEY_MAX: usize = 80;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Decision,
    Fact,
}

/// One decision or fact, as the panel shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: String,
    pub kind: Kind,
    /// Facts only: a short label ("Zap-ID"); same key replaces.
    pub key: Option<String>,
    pub text: String,
}

/// The row being edited (`id` None = a new one).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Editing {
    pub id: Option<String>,
    pub kind: Kind,
    pub key: String,
    pub text: String,
}

#[derive(Debug, Default)]
pub struct Panel {
    pub entries: Vec<Entry>,
    pub open: bool,
    pub editing: Option<Editing>,
    /// The last delete, for Undo.
    pub undo: Option<Entry>,
    seq: u64,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Toggle,
    Add(Kind),
    Edit(String),
    Key(String),
    Text(String),
    Save,
    Cancel,
    Delete(String),
    Undo,
}

// --- Store ------------------------------------------------------------------------------
// Stub until dd-link's memory store lands (~/.nod/memory.sqlite): edits live
// for the session only.

fn load(_matter_id: &str) -> Vec<Entry> {
    Vec::new()
}

fn save(_matter_id: &str, _e: &Entry) {}

fn delete(_matter_id: &str, _id: &str) {}

fn clip(s: &str, max: usize) -> String {
    let t = s.trim();
    if t.chars().count() <= max {
        t.to_owned()
    } else {
        t.chars().take(max).collect()
    }
}

impl Panel {
    pub fn open(matter_id: &str) -> Self {
        let entries = load(matter_id);
        Self {
            open: !entries.is_empty(),
            entries,
            ..Self::default()
        }
    }

    pub fn is_editing(&self) -> bool {
        self.editing.is_some()
    }

    fn count(&self, k: Kind) -> usize {
        self.entries.iter().filter(|e| e.kind == k).count()
    }

    /// Handle a panel message; persists through the store.
    pub fn update(&mut self, matter_id: &str, m: Msg) {
        match m {
            Msg::Toggle => {
                self.open = !self.open;
                self.editing = None;
            }
            Msg::Add(kind) => {
                self.open = true;
                self.editing = Some(Editing {
                    id: None,
                    kind,
                    key: String::new(),
                    text: String::new(),
                });
            }
            Msg::Edit(id) => {
                if let Some(e) = self.entries.iter().find(|e| e.id == id) {
                    self.editing = Some(Editing {
                        id: Some(e.id.clone()),
                        kind: e.kind,
                        key: e.key.clone().unwrap_or_default(),
                        text: e.text.clone(),
                    });
                }
            }
            Msg::Key(k) => {
                if let Some(e) = &mut self.editing {
                    e.key = k;
                }
            }
            Msg::Text(t) => {
                if let Some(e) = &mut self.editing {
                    e.text = t;
                }
            }
            Msg::Cancel => self.editing = None,
            Msg::Save => {
                let Some(ed) = self.editing.take() else {
                    return;
                };
                let body = clip(&ed.text, TEXT_MAX);
                if body.is_empty() {
                    // Emptying an existing row removes it; an empty new row is just dropped.
                    if let Some(id) = ed.id {
                        self.update(matter_id, Msg::Delete(id));
                    }
                    return;
                }
                let key = (ed.kind == Kind::Fact)
                    .then(|| clip(&ed.key, KEY_MAX))
                    .filter(|k| !k.is_empty());
                let id = ed.id.unwrap_or_else(|| {
                    self.seq += 1;
                    let p = if ed.kind == Kind::Decision { "d" } else { "f" };
                    format!("{p}-local-{}", self.seq)
                });
                let entry = Entry {
                    id,
                    kind: ed.kind,
                    key,
                    text: body,
                };
                // Same fact key replaces; identical decision text is one row.
                self.entries.retain(|e| {
                    e.id == entry.id
                        || !(e.kind == entry.kind
                            && match entry.kind {
                                Kind::Fact => entry.key.is_some() && e.key == entry.key,
                                Kind::Decision => e.text == entry.text,
                            })
                });
                save(matter_id, &entry);
                match self.entries.iter_mut().find(|e| e.id == entry.id) {
                    Some(e) => *e = entry,
                    None => self.entries.push(entry),
                }
            }
            Msg::Delete(id) => {
                if let Some(i) = self.entries.iter().position(|e| e.id == id) {
                    let e = self.entries.remove(i);
                    delete(matter_id, &e.id);
                    self.undo = Some(e);
                }
                if self.editing.as_ref().and_then(|e| e.id.as_deref()) == Some(id.as_str()) {
                    self.editing = None;
                }
            }
            Msg::Undo => {
                if let Some(e) = self.undo.take() {
                    save(matter_id, &e);
                    self.entries.push(e);
                }
            }
        }
    }
}

// --- View -------------------------------------------------------------------------------

fn wrap(m: Msg) -> Message {
    Message::Chat(super::chat::Msg::Memory(m))
}

fn field(_: &Theme, _: text_input::Status) -> text_input::Style {
    text_input::Style {
        background: Background::Color(color::BG),
        border: iced::Border {
            color: color::BORDER_HOVER,
            width: 1.0,
            radius: crate::theme::radius::SM.into(),
        },
        icon: color::TEXT_MUTED,
        placeholder: color::TEXT_FAINT,
        value: color::TEXT,
        selection: iced::Color {
            a: 0.35,
            ..color::VIOLET
        },
    }
}

/// A text button: no fill, text a touch brighter on hover.
fn quiet<'a>(label: &'a str, msg: Message) -> Element<'a, Message> {
    button(text(label).size(size::SMALL))
        .padding([space::XXS, space::XS])
        .style(|_, st| button::Style {
            background: None,
            text_color: if matches!(st, button::Status::Hovered | button::Status::Pressed) {
                color::TEXT
            } else {
                color::TEXT_MUTED
            },
            ..Default::default()
        })
        .on_press(msg)
        .into()
}

fn editor<'a>(ed: &'a Editing) -> Element<'a, Message> {
    let text_in = text_input(
        if ed.kind == Kind::Decision {
            "What was decided"
        } else {
            "The fact"
        },
        &ed.text,
    )
    .id(TEXT_ID)
    .on_input(|t| wrap(Msg::Text(t)))
    .on_submit(wrap(Msg::Save))
    .size(size::SMALL)
    .padding([space::XS, space::SM])
    .style(field);
    let mut r = row![].spacing(space::SM).align_y(Alignment::Center);
    if ed.kind == Kind::Fact {
        r = r.push(
            text_input("Label", &ed.key)
                .on_input(|k| wrap(Msg::Key(k)))
                .on_submit(wrap(Msg::Save))
                .size(size::SMALL)
                .padding([space::XS, space::SM])
                .width(Length::Fixed(110.0))
                .style(field),
        );
    }
    column![
        r.push(text_in),
        row![
            faint("Enter saves · Esc cancels")
                .size(size::SMALL)
                .width(Length::Fill),
            quiet("Cancel", wrap(Msg::Cancel)),
            quiet("Save", wrap(Msg::Save)),
        ]
        .spacing(space::XS)
        .align_y(Alignment::Center),
    ]
    .spacing(space::XS)
    .into()
}

fn entry_row<'a>(e: &'a Entry) -> Element<'a, Message> {
    let mut body = row![].spacing(space::SM).align_y(Alignment::Start);
    if let Some(k) = &e.key {
        body = body.push(
            text(k.as_str())
                .size(size::SMALL)
                .font(crate::theme::SANS_SEMIBOLD)
                .color(color::TEXT_MUTED),
        );
    }
    body = body.push(
        text(e.text.as_str())
            .size(size::SMALL)
            .color(color::TEXT)
            .wrapping(text::Wrapping::WordOrGlyph)
            .width(Length::Fill),
    );
    row![
        button(body)
            .width(Length::Fill)
            .padding([space::XXS, space::XS])
            .style(|_, st| button::Style {
                background: matches!(st, button::Status::Hovered | button::Status::Pressed)
                    .then_some(Background::Color(color::SURFACE_HOVER)),
                border: iced::Border {
                    radius: crate::theme::radius::SM.into(),
                    ..Default::default()
                },
                text_color: color::TEXT,
                ..Default::default()
            })
            .on_press(wrap(Msg::Edit(e.id.clone()))),
        quiet("Delete", wrap(Msg::Delete(e.id.clone()))),
    ]
    .spacing(space::XS)
    .align_y(Alignment::Center)
    .into()
}

fn group<'a>(p: &'a Panel, kind: Kind, title: &'a str) -> Option<Element<'a, Message>> {
    let editing_new = p
        .editing
        .as_ref()
        .filter(|e| e.id.is_none() && e.kind == kind);
    if p.count(kind) == 0 && editing_new.is_none() {
        return None;
    }
    let mut c = Column::new()
        .spacing(space::XXS)
        .push(faint(title).size(size::SMALL));
    for e in p.entries.iter().filter(|e| e.kind == kind) {
        let editing = p
            .editing
            .as_ref()
            .filter(|x| x.id.as_deref() == Some(e.id.as_str()));
        c = c.push(match editing {
            Some(ed) => editor(ed),
            None => entry_row(e),
        });
    }
    if let Some(ed) = editing_new {
        c = c.push(editor(ed));
    }
    Some(c.into())
}

pub fn view<'a>(_app: &'a App, p: &'a Panel) -> Element<'a, Message> {
    let n = p.entries.len();
    let head = row![
        button(
            row![
                text(if p.open { "▾" } else { "▸" })
                    .size(size::SMALL)
                    .color(color::TEXT_FAINT),
                text("Decisions & facts")
                    .size(size::SMALL)
                    .font(crate::theme::SANS_SEMIBOLD)
                    .color(color::TEXT_MUTED),
                faint(if n > 0 { format!("{n}") } else { String::new() }).size(size::SMALL),
            ]
            .spacing(space::SM)
            .align_y(Alignment::Center),
        )
        .padding([space::XXS, 0.0])
        .style(|_, _| button::Style {
            background: None,
            ..Default::default()
        })
        .on_press(wrap(Msg::Toggle)),
        iced::widget::space::horizontal(),
        quiet("Add decision", wrap(Msg::Add(Kind::Decision))),
        quiet("Add fact", wrap(Msg::Add(Kind::Fact))),
    ]
    .spacing(space::XS)
    .align_y(Alignment::Center);
    let mut c = Column::new().spacing(space::SM).push(head);
    if p.open {
        let mut body = Column::new().spacing(space::MD);
        let groups = [
            group(p, Kind::Decision, "Decisions"),
            group(p, Kind::Fact, "Facts"),
        ];
        let mut any = false;
        for g in groups.into_iter().flatten() {
            body = body.push(g);
            any = true;
        }
        if !any {
            body = body.push(
                muted(
                    "Nothing saved yet. Your agent adds what you decide; you can add and edit too.",
                )
                .size(size::SMALL),
            );
        }
        c = c.push(
            container(scrollable(body).height(Length::Shrink))
                .max_height(240.0)
                .width(Length::Fill),
        );
    }
    if let Some(u) = &p.undo {
        let what = if u.kind == Kind::Decision {
            "Decision deleted."
        } else {
            "Fact deleted."
        };
        c = c.push(
            row![
                muted(what).size(size::SMALL),
                quiet("Undo", wrap(Msg::Undo)),
            ]
            .spacing(space::XS)
            .align_y(Alignment::Center),
        );
    }
    container(c)
        .padding([space::SM, space::MD])
        .width(Length::Fill)
        .style(|_: &Theme| container::Style {
            background: Some(Background::Color(color::SURFACE)),
            border: iced::Border {
                color: color::BORDER,
                width: 1.0,
                radius: crate::theme::radius::MD.into(),
            },
            ..Default::default()
        })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(p: &mut Panel, kind: Kind, key: &str, t: &str) {
        p.update("m", Msg::Add(kind));
        p.update("m", Msg::Key(key.into()));
        p.update("m", Msg::Text(t.into()));
        p.update("m", Msg::Save);
    }

    #[test]
    fn add_edit_delete_undo_and_the_replace_rules() {
        let mut p = Panel::default();
        add(&mut p, Kind::Decision, "", "Two chargers per site");
        add(&mut p, Kind::Decision, "", "Two chargers per site");
        add(&mut p, Kind::Fact, "Meter", "735999-01");
        add(&mut p, Kind::Fact, "Meter", "735999-02");
        add(&mut p, Kind::Fact, "", "   ");
        let texts: Vec<_> = p.entries.iter().map(|e| e.text.as_str()).collect();
        assert_eq!(texts, ["Two chargers per site", "735999-02"]);
        // Edit: Esc keeps the old text, Enter saves.
        let id = p.entries[0].id.clone();
        p.update("m", Msg::Edit(id.clone()));
        p.update("m", Msg::Text("Three chargers".into()));
        p.update("m", Msg::Cancel);
        assert_eq!(p.entries[0].text, "Two chargers per site");
        p.update("m", Msg::Edit(id.clone()));
        p.update("m", Msg::Text("Three chargers".into()));
        p.update("m", Msg::Save);
        assert_eq!(p.entries[0].text, "Three chargers");
        // Delete, then Undo brings it back.
        p.update("m", Msg::Delete(id.clone()));
        assert_eq!(p.entries.len(), 1);
        p.update("m", Msg::Undo);
        assert!(p.entries.iter().any(|e| e.id == id));
        assert!(p.undo.is_none());
    }
}
