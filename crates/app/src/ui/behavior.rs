//! Settings > Behavior (v0.8.0): what the agent should keep in mind, reply
//! language and tone, people / domains / projects to always surface or mute,
//! quiet hours, and which actions the agent must ask about first.
//!
//! [`Preferences`] is the exact `"preferences"` object Nod attaches to every
//! request to the agent. The store and the attaching belong to daily-link; until
//! that lands, [`store`] keeps the file (`~/.nod/preferences.json`, 0600, atomic
//! write) so the page works end to end. Saves are debounced and run off the UI
//! thread. Nod itself never auto-approves anything: the confirm policy is a
//! statement to the agent.

use super::widgets::{faint, label, mono, muted};
use super::{App, Message};
use crate::theme::{self, color, layout, size, space};
use crate::ui::widgets::text;
use chrono::{DateTime, NaiveTime, Timelike, Utc};
use iced::widget::{Column, Row, button, column, container, row, text_editor, text_input};
use iced::{Alignment, Element, Length, Task};
use serde::{Deserialize, Serialize};
use std::time::Duration;

pub const MAX_INSTRUCTIONS: usize = 4000;
pub const MAX_LIST: usize = 100;
pub const MAX_ENTRY: usize = 200;
/// Quiet time after the last change before the file is written.
const DEBOUNCE: Duration = Duration::from_millis(600);

// --- The preferences object ----------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tone {
    #[default]
    Direct,
    Formal,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lists {
    pub people: Vec<String>,
    pub domains: Vec<String>,
    pub projects: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct QuietHours {
    pub enabled: bool,
    /// `HH:MM`, local time of this Mac.
    pub start: String,
    pub end: String,
}

impl Default for QuietHours {
    fn default() -> Self {
        Self {
            enabled: false,
            start: "22:00".into(),
            end: "07:00".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Policy {
    /// The agent asks before every externally visible action.
    #[default]
    Always,
    /// The agent may skip asking only for kinds not listed.
    Kinds,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Confirm {
    pub policy: Policy,
    pub kinds: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub version: u32,
    pub instructions: String,
    /// `auto` (the thread's language) or a BCP 47 tag.
    pub language: String,
    pub tone: Tone,
    pub surface: Lists,
    pub mute: Lists,
    pub quiet_hours: QuietHours,
    pub confirm: Confirm,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<DateTime<Utc>>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            version: 1,
            instructions: String::new(),
            language: "auto".into(),
            tone: Tone::Direct,
            surface: Lists::default(),
            mute: Lists::default(),
            quiet_hours: QuietHours::default(),
            confirm: Confirm::default(),
            updated_at: None,
        }
    }
}

/// First `max` chars.
fn cap(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// Trimmed, non-empty, at most [`MAX_ENTRY`] chars, deduplicated (case
/// insensitive, first spelling wins), at most [`MAX_LIST`] entries.
pub fn clean_list(v: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for e in v {
        let e = cap(e.trim(), MAX_ENTRY);
        if e.is_empty() || out.iter().any(|o| o.eq_ignore_ascii_case(&e)) {
            continue;
        }
        if out.len() == MAX_LIST {
            break;
        }
        out.push(e);
    }
    out
}

/// A plausible BCP 47 tag (`sv`, `en-GB`, `zh-Hant-TW`).
pub fn valid_language(tag: &str) -> bool {
    let mut parts = tag.split('-');
    let first = parts.next().unwrap_or_default();
    (2..=3).contains(&first.len())
        && first.chars().all(|c| c.is_ascii_alphabetic())
        && parts.all(|p| (1..=8).contains(&p.len()) && p.chars().all(|c| c.is_ascii_alphanumeric()))
}

fn valid_time(s: &str) -> bool {
    s.len() == 5 && NaiveTime::parse_from_str(s, "%H:%M").is_ok()
}

impl Preferences {
    /// The stored form: every limit applied, bad values back to defaults.
    pub fn normalized(mut self) -> Self {
        let d = Self::default();
        self.version = 1;
        self.instructions = cap(&self.instructions, MAX_INSTRUCTIONS);
        let lang = self.language.trim();
        self.language = if lang.eq_ignore_ascii_case("auto") || !valid_language(lang) {
            d.language
        } else {
            lang.to_owned()
        };
        for l in [&mut self.surface, &mut self.mute] {
            l.people = clean_list(&l.people);
            l.domains = clean_list(&l.domains);
            l.projects = clean_list(&l.projects);
        }
        if !valid_time(&self.quiet_hours.start) {
            self.quiet_hours.start = d.quiet_hours.start;
        }
        if !valid_time(&self.quiet_hours.end) {
            self.quiet_hours.end = d.quiet_hours.end;
        }
        self.confirm.kinds = clean_list(&self.confirm.kinds);
        self
    }
}

/// The local file (stub until daily-link's preferences store lands).
pub mod store {
    use super::Preferences;
    use std::path::{Path, PathBuf};

    pub fn path() -> PathBuf {
        daily_agentlink::setup::setup_dir().join("preferences.json")
    }

    /// Missing or unreadable: the defaults.
    pub fn load_from(p: &Path) -> Preferences {
        std::fs::read(p)
            .ok()
            .and_then(|b| serde_json::from_slice::<Preferences>(&b).ok())
            .unwrap_or_default()
            .normalized()
    }

    /// Atomic, owner-only.
    pub fn save_to(p: &Path, prefs: &Preferences) -> Result<(), String> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let e = |e: std::io::Error| e.to_string();
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir).map_err(e)?;
        }
        let tmp = p.with_extension("json.tmp");
        let _ = std::fs::remove_file(&tmp);
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(e)?;
        let body = serde_json::to_vec_pretty(prefs).map_err(|x| x.to_string())?;
        f.write_all(&body).map_err(e)?;
        f.sync_all().map_err(e)?;
        std::fs::rename(&tmp, p).map_err(e)
    }
}

// --- UI state --------------------------------------------------------------------

/// Which list of a [`Lists`] pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Which {
    Surface,
    Mute,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    People,
    Domains,
    Projects,
}

impl Field {
    const ALL: [Field; 3] = [Field::People, Field::Domains, Field::Projects];

    fn title(self) -> &'static str {
        match self {
            Field::People => "People",
            Field::Domains => "Domains",
            Field::Projects => "Projects",
        }
    }

    fn placeholder(self) -> &'static str {
        match self {
            Field::People => "name@example.com",
            Field::Domains => "example.com",
            Field::Projects => "Project name",
        }
    }

    fn index(self) -> usize {
        self as usize
    }
}

fn list_mut(p: &mut Preferences, w: Which, f: Field) -> &mut Vec<String> {
    let l = match w {
        Which::Surface => &mut p.surface,
        Which::Mute => &mut p.mute,
    };
    match f {
        Field::People => &mut l.people,
        Field::Domains => &mut l.domains,
        Field::Projects => &mut l.projects,
    }
}

fn list(p: &Preferences, w: Which, f: Field) -> &[String] {
    let l = match w {
        Which::Surface => &p.surface,
        Which::Mute => &p.mute,
    };
    match f {
        Field::People => &l.people,
        Field::Domains => &l.domains,
        Field::Projects => &l.projects,
    }
}

/// Common reply languages: (tag, name).
pub const LANGUAGES: [(&str, &str); 10] = [
    ("en", "English"),
    ("sv", "Swedish"),
    ("nb", "Norwegian"),
    ("da", "Danish"),
    ("fi", "Finnish"),
    ("de", "German"),
    ("nl", "Dutch"),
    ("fr", "French"),
    ("es", "Spanish"),
    ("pt", "Portuguese"),
];

#[derive(Debug, Clone, PartialEq)]
pub enum Save {
    Idle,
    Pending,
    Saved,
    Failed(String),
}

pub struct State {
    pub prefs: Preferences,
    instructions: text_editor::Content,
    /// Add-fields: `[surface, mute][people, domains, projects]`.
    drafts: [[String; 3]; 2],
    /// "Other" language chosen: the tag being typed.
    custom_language: Option<String>,
    kind_draft: String,
    /// Bumped on every change; a debounced save only runs for the latest.
    generation: u64,
    pub save: Save,
}

impl Default for State {
    fn default() -> Self {
        Self::new(Preferences::default())
    }
}

impl State {
    pub fn new(prefs: Preferences) -> Self {
        let custom_language = (prefs.language != "auto"
            && !LANGUAGES.iter().any(|(t, _)| *t == prefs.language))
        .then(|| prefs.language.clone());
        Self {
            instructions: text_editor::Content::with_text(&prefs.instructions),
            prefs,
            drafts: Default::default(),
            custom_language,
            kind_draft: String::new(),
            generation: 0,
            save: Save::Idle,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Msg {
    /// The stored preferences, read at startup.
    Loaded(Box<Preferences>),
    Instructions(text_editor::Action),
    Language(String),
    OtherLanguage,
    CustomLanguage(String),
    Tone(Tone),
    Draft(Which, Field, String),
    Add(Which, Field),
    Remove(Which, Field, usize),
    Quiet(bool),
    /// Move start (`true`) or end by this many minutes.
    QuietStep(bool, i32),
    Policy(Policy),
    ToggleKind(String),
    KindDraft(String),
    AddKind,
    SaveDue(u64),
    Saved(u64, Result<(), String>),
}

/// Read the stored preferences off the UI thread (startup).
pub fn load() -> Task<Message> {
    Task::perform(async { store::load_from(&store::path()) }, |p| {
        Message::Behavior(Msg::Loaded(Box::new(p)))
    })
}

/// `HH:MM` moved by `delta` minutes, wrapping at midnight.
pub fn step_time(t: &str, delta: i32) -> String {
    let t = NaiveTime::parse_from_str(t, "%H:%M").unwrap_or_default();
    let m = (t.hour() as i32 * 60 + t.minute() as i32 + delta).rem_euclid(24 * 60);
    format!("{:02}:{:02}", m / 60, m % 60)
}

impl State {
    /// Apply `msg`; a change schedules a debounced save.
    pub fn update(&mut self, msg: Msg) -> Task<Message> {
        match msg {
            Msg::Loaded(p) => {
                // Edits made before the file was read win.
                if self.generation == 0 {
                    *self = State::new(*p);
                }
                return Task::none();
            }
            Msg::SaveDue(g) => {
                if g != self.generation {
                    return Task::none();
                }
                self.prefs = std::mem::take(&mut self.prefs).normalized();
                self.prefs.updated_at = Some(Utc::now());
                let prefs = self.prefs.clone();
                return Task::perform(
                    async move { store::save_to(&store::path(), &prefs) },
                    move |r| Message::Behavior(Msg::Saved(g, r)),
                );
            }
            Msg::Saved(g, r) => {
                if g == self.generation {
                    self.save = match r {
                        Ok(()) => Save::Saved,
                        Err(e) => Save::Failed(e),
                    };
                }
                return Task::none();
            }
            // Typing in an add-field is not a change yet.
            Msg::Draft(w, f, s) => {
                self.drafts[w as usize][f.index()] = s;
                return Task::none();
            }
            Msg::KindDraft(s) => {
                self.kind_draft = s;
                return Task::none();
            }
            Msg::Instructions(a) => {
                let edit = a.is_edit();
                self.instructions.perform(a);
                if !edit {
                    return Task::none();
                }
                let t = self.instructions.text();
                let t = t.strip_suffix('\n').unwrap_or(&t);
                if t.chars().count() > MAX_INSTRUCTIONS {
                    self.instructions = text_editor::Content::with_text(&cap(t, MAX_INSTRUCTIONS));
                }
                self.prefs.instructions = cap(t, MAX_INSTRUCTIONS);
            }
            Msg::Language(tag) => {
                self.custom_language = None;
                self.prefs.language = tag;
            }
            Msg::OtherLanguage => {
                self.custom_language = Some(String::new());
                return Task::none();
            }
            Msg::CustomLanguage(s) => {
                let tag = s.trim().to_owned();
                self.custom_language = Some(s);
                if !valid_language(&tag) {
                    return Task::none();
                }
                self.prefs.language = tag;
            }
            Msg::Tone(t) => self.prefs.tone = t,
            Msg::Add(w, f) => {
                let d = std::mem::take(&mut self.drafts[w as usize][f.index()]);
                let l = list_mut(&mut self.prefs, w, f);
                let before = l.len();
                l.push(d);
                *l = clean_list(l);
                if l.len() == before {
                    return Task::none();
                }
            }
            Msg::Remove(w, f, i) => {
                let l = list_mut(&mut self.prefs, w, f);
                if i >= l.len() {
                    return Task::none();
                }
                l.remove(i);
            }
            Msg::Quiet(on) => self.prefs.quiet_hours.enabled = on,
            Msg::QuietStep(start, delta) => {
                let q = &mut self.prefs.quiet_hours;
                let t = if start { &mut q.start } else { &mut q.end };
                *t = step_time(t, delta);
            }
            Msg::Policy(p) => self.prefs.confirm.policy = p,
            Msg::ToggleKind(k) => {
                let ks = &mut self.prefs.confirm.kinds;
                match ks.iter().position(|x| *x == k) {
                    Some(i) => {
                        ks.remove(i);
                    }
                    None => {
                        ks.push(k);
                        *ks = clean_list(ks);
                    }
                }
            }
            Msg::AddKind => {
                let k = std::mem::take(&mut self.kind_draft);
                let ks = &mut self.prefs.confirm.kinds;
                let before = ks.len();
                ks.push(k);
                *ks = clean_list(ks);
                if ks.len() == before {
                    return Task::none();
                }
            }
        }
        self.changed()
    }

    fn changed(&mut self) -> Task<Message> {
        self.generation += 1;
        self.save = Save::Pending;
        let g = self.generation;
        Task::perform(
            async move {
                std::thread::sleep(DEBOUNCE);
                g
            },
            |g| Message::Behavior(Msg::SaveDue(g)),
        )
    }
}

// --- View ------------------------------------------------------------------------

fn b(m: Msg) -> Message {
    Message::Behavior(m)
}

pub(super) fn section<'a>(
    title: &'a str,
    hint: &'a str,
    body: impl Into<Element<'a, Message>>,
) -> Element<'a, Message> {
    container(
        column![
            column![label(title), faint(hint).size(size::SMALL)].spacing(space::XXS),
            body.into()
        ]
        .spacing(space::MD),
    )
    .padding(space::XL)
    .width(Length::Fill)
    .style(theme::card)
    .into()
}

fn choice<'a>(text_: impl Into<String>, selected: bool, on: Msg) -> Element<'a, Message> {
    button(text(text_.into()).size(size::SMALL))
        .padding([space::XS, space::MD])
        .style(theme::chip(selected))
        .on_press(b(on))
        .into()
}

/// A radio row: ring / filled dot, then the label.
fn radio<'a>(text_: &'a str, selected: bool, on: Msg) -> Element<'a, Message> {
    button(
        row![
            container(iced::widget::space())
                .width(Length::Fixed(layout::DOT + 2.0))
                .height(Length::Fixed(layout::DOT + 2.0))
                .style(theme::status_dot(
                    if selected {
                        color::ACCENT.get()
                    } else {
                        color::BORDER_HOVER.get()
                    },
                    selected
                )),
            text(text_).size(size::BODY).color(if selected {
                color::TEXT
            } else {
                color::TEXT_MUTED
            }),
        ]
        .spacing(space::MD)
        .align_y(Alignment::Center),
    )
    .padding([space::XS, 0.0])
    .style(theme::button_link)
    .on_press(b(on))
    .into()
}

fn field<'a>(
    placeholder: &'a str,
    value: &'a str,
    on_input: impl Fn(String) -> Message + 'a,
    on_submit: Option<Message>,
) -> iced::widget::TextInput<'a, Message> {
    let mut t = text_input(placeholder, value)
        .font(crate::theme::SANS.get())
        .on_input(on_input)
        .size(size::SMALL)
        .padding([space::XS, space::MD])
        .style(theme::field);
    if let Some(m) = on_submit {
        t = t.on_submit(m);
    }
    t
}

/// An entry chip with a remove control.
fn entry<'a>(s: &'a str, on_remove: Msg) -> Element<'a, Message> {
    button(
        row![
            text(s).size(size::SMALL).color(color::TEXT),
            text("×").size(size::SMALL).color(color::TEXT_FAINT),
        ]
        .spacing(space::SM)
        .align_y(Alignment::Center),
    )
    .padding([space::XXS, space::MD])
    .style(theme::chip(false))
    .on_press(b(on_remove))
    .into()
}

fn chip_list<'a>(st: &'a State, w: Which) -> Element<'a, Message> {
    let mut c = Column::new().spacing(space::MD);
    for f in Field::ALL {
        let items = list(&st.prefs, w, f);
        let mut chips = Row::new().spacing(space::SM).align_y(Alignment::Center);
        for (i, s) in items.iter().enumerate() {
            chips = chips.push(entry(s, Msg::Remove(w, f, i)));
        }
        let draft = &st.drafts[w as usize][f.index()];
        chips = chips.push(
            field(
                f.placeholder(),
                draft,
                move |s| b(Msg::Draft(w, f, s)),
                Some(b(Msg::Add(w, f))),
            )
            .width(Length::Fixed(layout::SOURCE_LABEL + space::XL * 2.0)),
        );
        c = c.push(
            row![
                text(f.title())
                    .size(size::SMALL)
                    .color(color::TEXT_MUTED)
                    .width(Length::Fixed(layout::DATE_COL)),
                chips.wrap().vertical_spacing(space::SM),
            ]
            .spacing(space::MD)
            .align_y(Alignment::Center),
        );
    }
    c.into()
}

/// A label column and a control (Settings > Behavior > Replies).
fn form_row<'a>(name: &'a str, control: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    row![
        text(name)
            .size(size::SMALL)
            .color(color::TEXT_MUTED)
            .width(Length::Fixed(layout::DATE_COL)),
        control.into(),
    ]
    .spacing(space::MD)
    .align_y(Alignment::Center)
    .into()
}

fn time_stepper<'a>(t: &'a str, start: bool, enabled: bool) -> Element<'a, Message> {
    let step = |glyph: &'a str, delta: i32| {
        button(text(glyph).size(size::SMALL))
            .padding([space::XXS, space::SM])
            .style(theme::chip(false))
            .on_press_maybe(enabled.then(|| b(Msg::QuietStep(start, delta))))
    };
    row![
        step("−", -30),
        mono(t).size(size::BODY).color(if enabled {
            color::TEXT
        } else {
            color::TEXT_FAINT
        }),
        step("+", 30),
    ]
    .spacing(space::SM)
    .align_y(Alignment::Center)
    .into()
}

/// Action kinds worth offering: those the agent has proposed, plus chosen ones.
pub fn kind_suggestions(app: &App) -> Vec<String> {
    let mut v: Vec<String> = app
        .snap
        .matters
        .iter()
        .flat_map(|m| m.actions.iter().map(|a| a.kind.trim().to_owned()))
        .filter(|k| !k.is_empty())
        .collect();
    v.extend(app.behavior.prefs.confirm.kinds.iter().cloned());
    v.sort();
    v.dedup();
    v
}

/// "Saving…" / "Saved" next to the Settings tabs.
pub fn save_hint(app: &App) -> Element<'_, Message> {
    let st = &app.behavior;
    match &st.save {
        Save::Idle => faint("Saves as you go").size(size::SMALL).into(),
        Save::Pending => faint("Saving…").size(size::SMALL).into(),
        Save::Saved => text("Saved").size(size::SMALL).color(color::OK).into(),
        Save::Failed(e) => text(format!("Not saved: {e}"))
            .size(size::SMALL)
            .color(color::URGENT)
            .into(),
    }
}

pub fn view(app: &App) -> Element<'_, Message> {
    let st = &app.behavior;
    let p = &st.prefs;

    let instructions = section(
        "WHAT SHOULD YOUR AGENT KEEP IN MIND?",
        "Sent with every request. Plain words work best.",
        column![
            text_editor(&st.instructions)
                .font(crate::theme::SANS.get())
                .placeholder(
                    "For example: I lead the depot projects; keep replies to customers short."
                )
                .on_action(|a| b(Msg::Instructions(a)))
                .height(Length::Fixed(96.0))
                .padding(space::MD)
                .size(size::BODY)
                .style(theme::editor),
            row![
                iced::widget::space::horizontal(),
                mono(format!(
                    "{}/{MAX_INSTRUCTIONS}",
                    p.instructions.chars().count()
                ))
                .size(size::SMALL)
                .color(color::TEXT_FAINT),
            ],
        ]
        .spacing(space::XS),
    );

    let mut langs = Row::new().spacing(space::SM);
    let other = st.custom_language.is_some();
    langs = langs.push(choice(
        "Auto",
        !other && p.language == "auto",
        Msg::Language("auto".into()),
    ));
    for (tag, name) in LANGUAGES {
        langs = langs.push(choice(
            name,
            !other && p.language == tag,
            Msg::Language(tag.into()),
        ));
    }
    langs = langs.push(choice("Other…", other, Msg::OtherLanguage));
    let mut lang_col = column![langs.wrap().vertical_spacing(space::SM)].spacing(space::SM);
    if let Some(c) = &st.custom_language {
        let ok = valid_language(c.trim());
        lang_col = lang_col.push(
            row![
                field(
                    "Language tag, e.g. pl or en-GB",
                    c,
                    |s| b(Msg::CustomLanguage(s)),
                    None
                )
                .width(Length::Fixed(layout::SOURCE_LABEL * 2.0)),
                if c.trim().is_empty() || ok {
                    faint("A BCP 47 tag.").size(size::SMALL)
                } else {
                    text("Not a language tag yet.")
                        .size(size::SMALL)
                        .color(color::URGENT)
                },
            ]
            .spacing(space::MD)
            .align_y(Alignment::Center),
        );
    }
    let tone = row![
        choice(
            "Short and direct",
            p.tone == Tone::Direct,
            Msg::Tone(Tone::Direct)
        ),
        choice(
            "More formal",
            p.tone == Tone::Formal,
            Msg::Tone(Tone::Formal)
        ),
    ]
    .spacing(space::SM);
    let replies = section(
        "REPLIES",
        "Drafts and answers. Auto uses the language of the thread.",
        column![form_row("Language", lang_col), form_row("Tone", tone)].spacing(space::MD),
    );

    let surface = section(
        "ALWAYS SURFACE",
        "Matters involving these are shown, even when they look minor.",
        chip_list(st, Which::Surface),
    );
    let mute = section(
        "ALWAYS MUTE",
        "Matters only about these stay out of the way.",
        chip_list(st, Which::Mute),
    );

    let q = &p.quiet_hours;
    let quiet = section(
        "QUIET HOURS",
        "No notifications or sounds in this window (this Mac's time). The badge still updates.",
        row![
            button(
                row![
                    container(if q.enabled {
                        text("✓").size(size::SMALL).color(color::TEXT_ON_ACCENT)
                    } else {
                        text("")
                    })
                    .center(Length::Fixed(16.0))
                    .style(theme::checkbox(q.enabled)),
                    text("Pause notifications").size(size::BODY),
                ]
                .spacing(space::MD)
                .align_y(Alignment::Center),
            )
            .padding(0)
            .style(theme::button_link)
            .on_press(b(Msg::Quiet(!q.enabled))),
            iced::widget::space::horizontal(),
            muted("from").size(size::SMALL),
            time_stepper(&q.start, true, q.enabled),
            muted("to").size(size::SMALL),
            time_stepper(&q.end, false, q.enabled),
        ]
        .spacing(space::MD)
        .align_y(Alignment::Center),
    );

    let kinds_on = p.confirm.policy == Policy::Kinds;
    let mut ask = column![
        radio(
            "Every action that sends or changes something",
            !kinds_on,
            Msg::Policy(Policy::Always)
        ),
        radio("Only these kinds", kinds_on, Msg::Policy(Policy::Kinds)),
    ]
    .spacing(space::XS);
    if kinds_on {
        let mut chips = Row::new().spacing(space::SM).align_y(Alignment::Center);
        for k in kind_suggestions(app) {
            let on = p.confirm.kinds.contains(&k);
            chips = chips.push(
                button(mono(k.clone()).size(size::SMALL))
                    .padding([space::XS, space::MD])
                    .style(theme::chip(on))
                    .on_press(b(Msg::ToggleKind(k))),
            );
        }
        chips = chips.push(
            field(
                "Add a kind, e.g. mail.send",
                &st.kind_draft,
                |s| b(Msg::KindDraft(s)),
                Some(b(Msg::AddKind)),
            )
            .width(Length::Fixed(layout::SOURCE_LABEL + space::XL * 2.0)),
        );
        ask = ask.push(
            column![
                chips.wrap().vertical_spacing(space::SM),
                faint(if p.confirm.kinds.is_empty() {
                    "Nothing selected: your agent may act without asking. Quest! never approves anything itself."
                } else {
                    "Selected kinds always ask first; others may run without asking. Quest! never approves anything itself."
                })
                .size(size::SMALL),
            ]
            .spacing(space::SM)
            .padding(iced::Padding::ZERO.left(space::XL)),
        );
    }
    let confirm = section(
        "ASK BEFORE",
        "When your agent must check with you before acting.",
        ask,
    );

    column![
        instructions,
        confirm,
        replies,
        quiet,
        surface,
        mute,
        // Quest only (v0.10.10): Classic's Behavior tab stays pixel-identical.
        (app.look == crate::theme::Kind::Quest).then(|| super::waiting::setting(app)),
    ]
    .spacing(space::LG)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_wire_object() {
        let mut p = Preferences::default();
        p.surface.people.push("anna@example.invalid".into());
        p.quiet_hours.enabled = true;
        p.updated_at = Some("2026-12-09T10:30:00Z".parse().unwrap());
        let v = serde_json::to_value(&p).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"version":1,"instructions":"","language":"auto","tone":"direct",
              "surface":{"people":["anna@example.invalid"],"domains":[],"projects":[]},
              "mute":{"people":[],"domains":[],"projects":[]},
              "quiet_hours":{"enabled":true,"start":"22:00","end":"07:00"},
              "confirm":{"policy":"always","kinds":[]},
              "updated_at":"2026-12-09T10:30:00Z"})
        );
        let back: Preferences = serde_json::from_value(v).unwrap();
        assert_eq!(back, p);
        // Missing fields take the defaults.
        let d: Preferences = serde_json::from_str(r#"{"version":1,"tone":"formal"}"#).unwrap();
        assert_eq!((d.tone, d.language.as_str()), (Tone::Formal, "auto"));
    }

    #[test]
    fn normalizing_applies_limits() {
        let mut p = Preferences {
            instructions: "x".repeat(MAX_INSTRUCTIONS + 10),
            language: "not a tag".into(),
            ..Default::default()
        };
        p.mute.domains = vec![
            "  a.example ".into(),
            "A.EXAMPLE".into(),
            "".into(),
            "y".repeat(300),
        ];
        p.confirm.kinds = (0..150).map(|i| format!("k{i}")).collect();
        p.quiet_hours.start = "25:00".into();
        let n = p.normalized();
        assert_eq!(n.instructions.chars().count(), MAX_INSTRUCTIONS);
        assert_eq!(n.language, "auto");
        assert_eq!(n.mute.domains.len(), 2);
        assert_eq!(n.mute.domains[0], "a.example");
        assert_eq!(n.mute.domains[1].chars().count(), MAX_ENTRY);
        assert_eq!(n.confirm.kinds.len(), MAX_LIST);
        assert_eq!(n.quiet_hours.start, "22:00");
    }

    #[test]
    fn language_tags_and_time_steps() {
        for ok in ["sv", "en-GB", "zh-Hant-TW", "fil"] {
            assert!(valid_language(ok), "{ok}");
        }
        for bad in ["", "e", "english", "en_GB", "en-", "sv-toolongpart"] {
            assert!(!valid_language(bad), "{bad}");
        }
        assert_eq!(step_time("23:30", 30), "00:00");
        assert_eq!(step_time("00:00", -30), "23:30");
        assert_eq!(step_time("07:00", 30), "07:30");
    }

    #[test]
    fn store_round_trip_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("nod-prefs-{}", std::process::id()));
        let path = dir.join("preferences.json");
        assert_eq!(store::load_from(&path), Preferences::default());
        let p = Preferences {
            tone: Tone::Formal,
            ..Default::default()
        };
        store::save_to(&path, &p).unwrap();
        assert_eq!(store::load_from(&path), p);
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn edits_debounce_into_one_save() {
        let mut st = State::default();
        let _ = st.update(Msg::Tone(Tone::Formal));
        let _ = st.update(Msg::Quiet(true));
        assert_eq!(st.generation, 2);
        assert_eq!(st.save, Save::Pending);
        // A stale timer does nothing; the result of an older save is ignored.
        let _ = st.update(Msg::SaveDue(1));
        assert!(st.prefs.updated_at.is_none());
        let _ = st.update(Msg::Saved(1, Ok(())));
        assert_eq!(st.save, Save::Pending);
        let _ = st.update(Msg::Saved(2, Ok(())));
        assert_eq!(st.save, Save::Saved);
        // A late startup load does not overwrite edits.
        let _ = st.update(Msg::Loaded(Box::default()));
        assert_eq!(st.prefs.tone, Tone::Formal);
    }

    #[test]
    fn lists_add_dedupe_and_remove() {
        let mut st = State::default();
        let _ = st.update(Msg::Draft(
            Which::Surface,
            Field::People,
            " anna@example.invalid ".into(),
        ));
        let _ = st.update(Msg::Add(Which::Surface, Field::People));
        let _ = st.update(Msg::Draft(
            Which::Surface,
            Field::People,
            "ANNA@example.invalid".into(),
        ));
        let _ = st.update(Msg::Add(Which::Surface, Field::People));
        assert_eq!(st.prefs.surface.people, ["anna@example.invalid"]);
        assert_eq!(st.generation, 1, "a duplicate is not a change");
        let _ = st.update(Msg::Remove(Which::Surface, Field::People, 0));
        assert!(st.prefs.surface.people.is_empty());
        let _ = st.update(Msg::ToggleKind("mail.send".into()));
        let _ = st.update(Msg::ToggleKind("mail.send".into()));
        assert!(st.prefs.confirm.kinds.is_empty());
    }
}
