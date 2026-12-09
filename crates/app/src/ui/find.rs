//! Find & filter on the home list (v0.10.0): a search field in the Ongoing
//! header (⌘F), filter chips (state, rarity, source; OR within a group, AND
//! across groups, with counts) and keyboard navigation over the cards
//! (j / k / ↑ / ↓ move a focus ring, ↵ opens, Esc goes back keeping it).
//!
//! Everything is computed in `update` ([`App::refresh_find`]) into [`Out`];
//! the view only reads it. The chip selection persists in the store's kv
//! table (`ui.home.filters`), written off the UI thread. The query does not.
//!
//! Extension point: [`EXTRAS`] adds chips with a predicate on the app and
//! the matter (e.g. a "Personal" source chip or a "Snoozed" toggle) without
//! touching the matching, the counts or the view.

use super::fuzzy;
use super::widgets::{faint, keys, label, mono, muted, text};
use super::{App, Message, Page};
use crate::theme::{self, color, layout, size, space};
use daily_core::matters::{Matter, MatterSource, MatterSourceType, MatterState, Rarity};
use iced::widget::{Space, button, column, container, rich_text, row, text_input};
use iced::{Alignment, Element, Font, Length, Rectangle, Task};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap, HashSet};

/// The search field's widget id (⌘F focuses it).
pub const INPUT_ID: &str = "home-find";
/// Store kv key of the persisted chip selection.
pub const KV_KEY: &str = "ui.home.filters";
/// Room kept above / below a card scrolled into view.
const REVEAL_MARGIN: f32 = space::XL;

// --- Chips --------------------------------------------------------------------------

/// A row of chips; chips in one group are OR'ed, groups are AND'ed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Group {
    State,
    Rarity,
    Source,
    /// Toggles registered in [`EXTRAS`] (e.g. "Snoozed").
    Show,
}

impl Group {
    pub fn label(self) -> &'static str {
        match self {
            Self::State => "STATE",
            Self::Rarity => "RARITY",
            Self::Source => "SOURCE",
            Self::Show => "SHOW",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum StateChip {
    /// The matter is active: something is up to the user.
    NeedsYou,
    Waiting,
    Blocked,
    Done,
}

const STATES: [StateChip; 4] = [
    StateChip::NeedsYou,
    StateChip::Waiting,
    StateChip::Blocked,
    StateChip::Done,
];
const RARITIES: [Rarity; 4] = [
    Rarity::Common,
    Rarity::Rare,
    Rarity::Epic,
    Rarity::Legendary,
];

/// Where a matter's evidence comes from, as a chip.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Src {
    Mail,
    Discord,
    Arc,
    Pr,
    Issue,
    Event,
    Doc,
    Other,
}

const SOURCES: [Src; 8] = [
    Src::Mail,
    Src::Discord,
    Src::Arc,
    Src::Pr,
    Src::Issue,
    Src::Event,
    Src::Doc,
    Src::Other,
];

impl Src {
    pub fn of(s: &MatterSource) -> Self {
        use MatterSourceType as T;
        match s.kind {
            T::Mail | T::Thread => Self::Mail,
            T::Discord => Self::Discord,
            T::Arc => Self::Arc,
            T::Pr => Self::Pr,
            T::Issue => Self::Issue,
            T::Event => Self::Event,
            T::Doc => Self::Doc,
            // A new-style ref to a declared source: go by its id.
            T::Other => match s.source_id.as_deref() {
                Some("mail") => Self::Mail,
                Some("calendar") => Self::Event,
                Some("arc") => Self::Arc,
                Some("discord") => Self::Discord,
                _ => Self::Other,
            },
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Mail => "mail",
            Self::Discord => "discord",
            Self::Arc => "arc",
            Self::Pr => "pr",
            Self::Issue => "issue",
            Self::Event => "event",
            Self::Doc => "doc",
            Self::Other => "other",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Mail => "Mail",
            Self::Discord => "Discord",
            Self::Arc => "Arc",
            Self::Pr => "GitHub PR",
            Self::Issue => "GitHub issue",
            Self::Event => "Event",
            Self::Doc => "Doc",
            Self::Other => "Other",
        }
    }
}

/// A registered extra chip: its group, a stable key (persisted), its label
/// and whether a matter has it.
pub struct Extra {
    pub group: Group,
    pub key: &'static str,
    pub label: &'static str,
    pub test: fn(&App, &Matter) -> bool,
    /// Matters with it are kept off the list, and out of the other chips'
    /// counts, unless this chip is selected (they are shown elsewhere, e.g.
    /// the Snoozed section: see [`Out::aside`]).
    pub hides: bool,
}

/// Extra chips, added by other features at merge (a few lines each), e.g.
/// `Extra { group: Group::Source, key: "personal", label: "Personal",
/// test: |_, m| m.id.starts_with("personal-") }` or a `Group::Show`
/// "Snoozed" toggle. Source extras sit after the source chips; `Show`
/// extras form their own group. Matching, counts, persistence and the view
/// pick them up as they are.
pub const EXTRAS: &[Extra] = &[
    // v0.10.0 (daily-ui): snoozed matters wait in the Snoozed section.
    Extra {
        group: Group::Show,
        key: "snoozed",
        label: "Snoozed",
        test: |a, m| a.is_snoozed(&m.id),
        hides: true,
    },
    // v0.10.0 (daily-ui2): the user's own matters (⌘N), a source of their own.
    Extra {
        group: Group::Source,
        key: "personal",
        label: "Personal",
        test: |_, m| m.is_personal(),
        hides: false,
    },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Chip {
    State(StateChip),
    Rarity(Rarity),
    Source(Src),
    /// An [`EXTRAS`] entry, by key.
    Extra(&'static str),
}

impl Chip {
    pub fn group(self) -> Group {
        match self {
            Self::State(_) => Group::State,
            Self::Rarity(_) => Group::Rarity,
            Self::Source(_) => Group::Source,
            Self::Extra(k) => extra(k).map_or(Group::Show, |e| e.group),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::State(s) => match s {
                StateChip::NeedsYou => "Needs you",
                StateChip::Waiting => "Waiting",
                StateChip::Blocked => "Blocked",
                StateChip::Done => "Done",
            },
            Self::Rarity(r) => theme::rarity_label(r),
            Self::Source(s) => s.label(),
            Self::Extra(k) => extra(k).map_or(k, |e| e.label),
        }
    }

    /// Stable key for the store: `state:waiting`, `rarity:epic`, `source:pr`, `extra:<key>`.
    pub fn key(self) -> String {
        match self {
            Self::State(s) => format!(
                "state:{}",
                match s {
                    StateChip::NeedsYou => "needs_you",
                    StateChip::Waiting => "waiting",
                    StateChip::Blocked => "blocked",
                    StateChip::Done => "done",
                }
            ),
            Self::Rarity(r) => format!("rarity:{}", theme::rarity_label(r).to_lowercase()),
            Self::Source(s) => format!("source:{}", s.key()),
            Self::Extra(k) => format!("extra:{k}"),
        }
    }

    /// The chip for `key`; `None` for unknown keys (dropped on load).
    pub fn from_key(key: &str) -> Option<Self> {
        let (g, v) = key.split_once(':')?;
        match g {
            "state" => STATES.into_iter().map(Self::State).find(|c| c.key() == key),
            "rarity" => Rarity::parse(v).map(Self::Rarity),
            "source" => SOURCES.into_iter().find(|s| s.key() == v).map(Self::Source),
            "extra" => extra(v).map(|e| Self::Extra(e.key)),
            _ => None,
        }
    }
}

fn extra(key: &str) -> Option<&'static Extra> {
    EXTRAS.iter().find(|e| e.key == key)
}

/// Whether matter `m` carries chip `c` (`ext`: the [`EXTRAS`] predicate).
fn has(c: Chip, m: &Matter, ext: &dyn Fn(&'static str, &Matter) -> bool) -> bool {
    match c {
        Chip::State(s) => {
            m.state
                == match s {
                    StateChip::NeedsYou => MatterState::Active,
                    StateChip::Waiting => MatterState::Waiting,
                    StateChip::Blocked => MatterState::Blocked,
                    StateChip::Done => MatterState::Done,
                }
        }
        Chip::Rarity(r) => m.rarity == r,
        Chip::Source(s) => m.sources.iter().any(|x| Src::of(x) == s),
        Chip::Extra(k) => ext(k, m),
    }
}

// --- Text search --------------------------------------------------------------------

/// Which field of a matter a word matched (shown when not the title).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    Title,
    Status,
    Phase,
    WaitingOn,
    Blocking,
    Step,
    Source,
    Tag,
}

impl Field {
    pub fn label(self) -> &'static str {
        match self {
            Self::Title => "Title",
            Self::Status => "Status",
            Self::Phase => "Phase",
            Self::WaitingOn => "Waiting on",
            Self::Blocking => "Blocked",
            Self::Step => "Step",
            Self::Source => "Source",
            Self::Tag => "Tag",
        }
    }
}

/// The searchable texts of `m` (`label`: a ref's declared source label).
fn fields<'a>(
    m: &'a Matter,
    label: &dyn Fn(&MatterSource) -> Option<&'a str>,
) -> Vec<(Field, &'a str)> {
    let mut v = vec![
        (Field::Title, m.title.as_str()),
        (Field::Status, m.status.as_str()),
    ];
    for (f, s) in [
        (Field::Phase, &m.phase),
        (Field::WaitingOn, &m.waiting_on),
        (Field::Blocking, &m.blocking),
    ] {
        if let Some(s) = s {
            v.push((f, s.as_str()));
        }
    }
    v.extend(m.next_steps.iter().map(|s| (Field::Step, s.text.as_str())));
    for s in &m.sources {
        v.push((Field::Source, s.label.as_str()));
        if let Some(l) = label(s) {
            v.push((Field::Source, l));
        }
        v.push((Field::Source, Src::of(s).label()));
    }
    v.extend(m.tags.iter().map(|t| (Field::Tag, t.as_str())));
    v
}

/// The query as lower-case words (all must match).
pub fn words(q: &str) -> Vec<String> {
    q.split_whitespace().map(str::to_lowercase).collect()
}

/// A word's fuzzy score in `hay`, if the match is tight enough for a filter:
/// mostly consecutive or on word starts (scattered subsequences, which the
/// palette accepts, would let almost anything through a long step list).
pub fn word_score(word: &str, hay: &str) -> Option<i32> {
    let s = fuzzy::score(word, hay)?;
    let n = word.chars().count() as i32;
    (s >= 25 * (n - 1) + 10).then_some(s)
}

/// What the search matched on a matter: lit title chars, and the best other
/// field when a word did not match the title.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Hit {
    pub title: Vec<usize>,
    pub other: Option<(Field, String, Vec<usize>)>,
}

/// `m` against the query words: `None` when some word matches nowhere.
fn search<'a>(
    words: &[String],
    m: &'a Matter,
    label: &dyn Fn(&MatterSource) -> Option<&'a str>,
) -> Option<Hit> {
    let fs = fields(m, label);
    let mut hit = Hit::default();
    for w in words {
        let best = fs
            .iter()
            .filter_map(|&(f, s)| word_score(w, s).map(|sc| (sc, f, s)))
            // The title wins ties (it is lit on the card).
            .max_by_key(|&(sc, f, _)| (sc, f == Field::Title))?;
        if word_score(w, &m.title).is_some() {
            for p in fuzzy::positions(w, &m.title) {
                if !hit.title.contains(&p) {
                    hit.title.push(p);
                }
            }
        } else if hit.other.is_none() {
            hit.other = Some((best.1, best.2.to_owned(), fuzzy::positions(w, best.2)));
        }
    }
    Some(hit)
}

// --- The computation ----------------------------------------------------------------

/// The filter's result, rebuilt in `update` when data, query or chips change.
#[derive(Debug, Default)]
pub struct Out {
    /// A query or a chip is set: only `keep` is shown.
    pub active: bool,
    keep: HashSet<String>,
    /// Search hits by matter id (only with a query).
    pub hits: HashMap<String, Hit>,
    /// The chips to show, in order, with their counts: matters that pass the
    /// search and every *other* group and carry the chip.
    pub chips: Vec<(Chip, u32)>,
    /// Matters shown, of all on the list.
    pub shown: usize,
    pub total: usize,
    /// Matters a hiding extra keeps off the list (snoozed) that pass the
    /// search and every chip group: what their own section shows.
    aside: HashSet<String>,
}

impl Out {
    pub fn keeps(&self, id: &str) -> bool {
        !self.active || self.keep.contains(id)
    }

    /// Kept off the list by a hiding extra, but matching the search and the
    /// chips (always true when nothing is set).
    pub fn aside(&self, id: &str) -> bool {
        !self.active || self.aside.contains(id)
    }
}

/// Filter `universe` (indices into `matters`, the home list) by `query` and
/// `selected` chips. `label`: a ref's declared source label; `ext`: the
/// [`EXTRAS`] predicate; `extras`: the registered extras (group, key).
#[cfg(test)]
pub fn compute<'a>(
    matters: &'a [Matter],
    universe: &[u32],
    query: &str,
    selected: &BTreeSet<Chip>,
    label: &dyn Fn(&MatterSource) -> Option<&'a str>,
    ext: &dyn Fn(&'static str, &Matter) -> bool,
    extras: &[(Group, &'static str)],
) -> Out {
    compute_with(matters, universe, query, selected, label, ext, extras, &[])
}

/// [`compute`] with `hiding`: the keys of extras with [`Extra::hides`]. A
/// matter carrying one is left out (list and counts) unless its chip is
/// selected; it lands in [`Out::aside`] when it matches everything else.
#[allow(clippy::too_many_arguments)]
pub fn compute_with<'a>(
    matters: &'a [Matter],
    universe: &[u32],
    query: &str,
    selected: &BTreeSet<Chip>,
    label: &dyn Fn(&MatterSource) -> Option<&'a str>,
    ext: &dyn Fn(&'static str, &Matter) -> bool,
    extras: &[(Group, &'static str)],
    hiding: &[&'static str],
) -> Out {
    // Visible on the list, not counting the hiding rule of `except`.
    let visible = |m: &Matter, except: Option<&'static str>| {
        hiding
            .iter()
            .all(|&k| Some(k) == except || selected.contains(&Chip::Extra(k)) || !ext(k, m))
    };
    let words = words(query);
    let ms: Vec<&Matter> = universe
        .iter()
        .filter_map(|&i| matters.get(i as usize))
        .collect();
    let mut hits = HashMap::new();
    let text_ok: Vec<bool> = ms
        .iter()
        .map(|m| {
            if words.is_empty() {
                return true;
            }
            match search(&words, m, label) {
                Some(h) => {
                    hits.insert(m.id.clone(), h);
                    true
                }
                None => false,
            }
        })
        .collect();
    let passes = |g: Group, m: &Matter| {
        let mut sel = selected.iter().filter(|c| c.group() == g).peekable();
        sel.peek().is_none() || sel.any(|&c| has(c, m, ext))
    };
    const GROUPS: [Group; 4] = [Group::State, Group::Rarity, Group::Source, Group::Show];
    let pass_all_but = |skip: Option<Group>, m: &Matter| {
        GROUPS
            .iter()
            .filter(|&&g| Some(g) != skip)
            .all(|&g| passes(g, m))
    };
    // Candidates: every state and rarity; the sources present (or chosen);
    // the registered extras.
    let mut cand: Vec<Chip> = STATES.into_iter().map(Chip::State).collect();
    cand.extend(RARITIES.into_iter().map(Chip::Rarity));
    cand.extend(
        SOURCES
            .into_iter()
            .map(Chip::Source)
            .filter(|&c| selected.contains(&c) || ms.iter().any(|m| has(c, m, ext))),
    );
    for g in [Group::Source, Group::Show] {
        cand.extend(
            extras
                .iter()
                .filter(|(eg, _)| *eg == g)
                .map(|&(_, k)| Chip::Extra(k)),
        );
    }
    cand.sort_by_key(|c| c.group());
    let chips = cand
        .into_iter()
        .map(|c| {
            let own = match c {
                Chip::Extra(k) => Some(k),
                _ => None,
            };
            let n = ms
                .iter()
                .zip(&text_ok)
                .filter(|&(m, &ok)| {
                    ok && has(c, m, ext) && pass_all_but(Some(c.group()), m) && visible(m, own)
                })
                .count() as u32;
            (c, n)
        })
        .collect();
    let keep: HashSet<String> = ms
        .iter()
        .zip(&text_ok)
        .filter(|&(m, &ok)| ok && pass_all_but(None, m) && visible(m, None))
        .map(|(m, _)| m.id.clone())
        .collect();
    let aside: HashSet<String> = ms
        .iter()
        .zip(&text_ok)
        .filter(|&(m, &ok)| ok && pass_all_but(None, m) && !visible(m, None))
        .map(|(m, _)| m.id.clone())
        .collect();
    Out {
        active: !words.is_empty() || !selected.is_empty(),
        shown: keep.len(),
        total: ms.iter().filter(|m| visible(m, None)).count(),
        keep,
        hits,
        chips,
        aside,
    }
}

// --- Persistence --------------------------------------------------------------------

#[derive(serde::Serialize, serde::Deserialize)]
struct Saved {
    v: u32,
    chips: Vec<String>,
}

pub fn encode(sel: &BTreeSet<Chip>) -> String {
    serde_json::to_string(&Saved {
        v: 1,
        chips: sel.iter().map(|c| c.key()).collect(),
    })
    .unwrap_or_default()
}

/// The saved chips; unknown or unreadable entries are dropped.
pub fn decode(s: &str) -> BTreeSet<Chip> {
    serde_json::from_str::<Saved>(s)
        .map(|s| s.chips.iter().filter_map(|k| Chip::from_key(k)).collect())
        .unwrap_or_default()
}

pub fn save_to(store: &daily_store::Store, sel: &BTreeSet<Chip>) -> Result<(), String> {
    store
        .set_kv(KV_KEY, &encode(sel))
        .map_err(|e| e.to_string())
}

pub fn load_from(store: &daily_store::Store) -> BTreeSet<Chip> {
    store
        .get_kv(KV_KEY)
        .ok()
        .flatten()
        .map(|s| decode(&s))
        .unwrap_or_default()
}

/// Read the saved chips off the UI thread (boot).
pub fn load() -> Task<Message> {
    Task::perform(
        async {
            daily_store::Store::open(&daily_store::default_path())
                .map(|s| load_from(&s))
                .unwrap_or_default()
                .into_iter()
                .map(Chip::key)
                .collect::<Vec<_>>()
        },
        |keys| Message::Find(Msg::Loaded(keys)),
    )
}

fn save(sel: &BTreeSet<Chip>) -> Task<Message> {
    let sel = sel.clone();
    Task::perform(
        async move {
            daily_store::Store::open(&daily_store::default_path())
                .map_err(|e| e.to_string())
                .and_then(|s| save_to(&s, &sel))
        },
        |r| {
            if let Err(e) = r {
                log::warn!("save home filters: {e}");
            }
        },
    )
    .discard()
}

// --- State & messages -----------------------------------------------------------------

#[derive(Debug, Clone)]
pub enum Msg {
    Query(String),
    /// ↵ in the search field: open the focused (else the first) matter.
    Submit,
    Toggle(Chip),
    /// "Clear": the query and every chip.
    Clear,
    /// The saved chips (keys), read at boot.
    Loaded(Vec<String>),
}

#[derive(Default)]
pub struct Find {
    pub query: String,
    pub selected: BTreeSet<Chip>,
    /// The card with the keyboard focus ring (matter id).
    pub focus: Option<String>,
    pub out: Out,
    /// Save chip changes to the store (the app; off in tests and snaps).
    pub persist: bool,
    /// The user changed the chips before the saved ones arrived.
    touched: bool,
    /// The visible part of the page (content coordinates), as last drawn.
    viewport: Cell<Option<Rectangle>>,
    /// Where each card / quiet row is laid out (by matter id).
    rects: RefCell<HashMap<String, Rectangle>>,
}

impl App {
    /// The home list is showing (not a matter, evidence, a sheet or first run).
    pub(super) fn home_list(&self) -> bool {
        self.page == Page::Ongoing
            && self.matter_open.is_none()
            && self.evidence.is_none()
            && self.modal.is_none()
            && !self.first_run.is_first_run()
    }

    /// Rebuild [`Find::out`] (data, query or chips changed).
    pub(super) fn refresh_find(&mut self) {
        let snap = &self.snap;
        let label = |s: &MatterSource| -> Option<&str> {
            snap.declared_source(s.source_id()?)
                .map(|d| d.label.as_str())
        };
        let ext = |k: &'static str, m: &Matter| extra(k).is_some_and(|e| (e.test)(self, m));
        let extras: Vec<(Group, &'static str)> = EXTRAS.iter().map(|e| (e.group, e.key)).collect();
        let hiding: Vec<&'static str> = EXTRAS.iter().filter(|e| e.hides).map(|e| e.key).collect();
        let out = compute_with(
            &snap.matters,
            &self.derived.ongoing,
            &self.find.query,
            &self.find.selected,
            &label,
            &ext,
            &extras,
            &hiding,
        );
        self.find.out = out;
    }

    /// Home items in display order with the filter applied: the cards, then
    /// the quiet rows when their footer is open (always while filtering).
    pub(super) fn find_order(&self) -> Vec<u32> {
        let (list, quiet) = super::ongoing::split(self);
        let keep = |&i: &u32| self.find.out.keeps(&self.snap.matters[i as usize].id);
        let mut v: Vec<u32> = list.into_iter().filter(keep).collect();
        if self.quiet_shown() {
            v.extend(quiet.into_iter().filter(keep));
        }
        // Then the Snoozed rows, when their section is open (v0.10.0).
        v.extend(self.snoozed_rows());
        v
    }

    /// The "Nothing for you right now" rows are listed (opened, or filtering).
    pub(super) fn quiet_shown(&self) -> bool {
        self.quiet_open || self.find.out.active
    }

    pub(super) fn find_update(&mut self, msg: Msg) -> Task<Message> {
        let mut save_chips = false;
        match msg {
            Msg::Query(q) => self.find.query = q,
            Msg::Submit => {
                let order = self.find_order();
                let target = self
                    .focused_index(&order)
                    .or_else(|| order.first().copied());
                if let Some(mi) = target {
                    self.find.focus = Some(self.snap.matters[mi as usize].id.clone());
                    return self.update(Message::OpenMatter(mi));
                }
                return Task::none();
            }
            Msg::Toggle(c) => {
                if !self.find.selected.remove(&c) {
                    self.find.selected.insert(c);
                }
                self.find.touched = true;
                save_chips = true;
            }
            Msg::Clear => {
                self.find.query.clear();
                save_chips = !self.find.selected.is_empty();
                self.find.selected.clear();
                self.find.touched = true;
            }
            Msg::Loaded(keys) => {
                if !self.find.touched {
                    self.find.selected = keys.iter().filter_map(|k| Chip::from_key(k)).collect();
                }
            }
        }
        self.refresh_find();
        // A focus the filter hid is dropped.
        if let Some(id) = &self.find.focus
            && !self.find.out.keeps(id)
        {
            self.find.focus = None;
        }
        if save_chips && self.find.persist {
            return save(&self.find.selected);
        }
        Task::none()
    }

    fn focused_index(&self, order: &[u32]) -> Option<u32> {
        let id = self.find.focus.as_deref()?;
        order
            .iter()
            .copied()
            .find(|&i| self.snap.matters[i as usize].id == id)
    }

    /// ⌘F: to the home list (closing a matter) and into the search field.
    pub(super) fn find_focus(&mut self) -> Task<Message> {
        if self.page != Page::Ongoing || self.matter_open.is_some() || self.evidence.is_some() {
            let _ = self.update(Message::Navigate(Page::Ongoing));
        }
        iced::widget::operation::focus(INPUT_ID)
    }

    /// Esc while the search field has the key (the field already let go of
    /// it): the first clears the query and keeps the field, the next leaves it.
    pub(super) fn find_escape(&mut self) -> Task<Message> {
        if self.find.query.is_empty() {
            return Task::none();
        }
        let t = self.find_update(Msg::Query(String::new()));
        Task::batch([t, iced::widget::operation::focus(INPUT_ID)])
    }

    /// j / k / ↑ / ↓ on the home list: move the focus ring (no wrap) and
    /// scroll it into view. The first press lands on the first card.
    pub(super) fn find_step(&mut self, down: bool) -> Task<Message> {
        let order = self.find_order();
        if order.is_empty() {
            return Task::none();
        }
        let at = self.find.focus.as_deref().and_then(|id| {
            order
                .iter()
                .position(|&i| self.snap.matters[i as usize].id == id)
        });
        let next = match at {
            None => 0,
            Some(p) if down => (p + 1).min(order.len() - 1),
            Some(p) => p.saturating_sub(1),
        };
        let id = self.snap.matters[order[next] as usize].id.clone();
        let t = self.reveal(&id);
        self.find.focus = Some(id);
        t
    }

    /// ↵ on the home list: open the focused matter.
    pub(super) fn find_open(&mut self) -> Task<Message> {
        match self.focused_index(&self.find_order()) {
            Some(mi) => self.update(Message::OpenMatter(mi)),
            None => Task::none(),
        }
    }

    /// Esc on the home list: drop the focus ring.
    pub(super) fn find_back(&mut self) {
        self.find.focus = None;
    }

    /// Scroll the page so item `id` is in view (by its last layout).
    fn reveal(&self, id: &str) -> Task<Message> {
        let r = self
            .card_rects
            .borrow()
            .get(id)
            .copied()
            .or_else(|| self.find.rects.borrow().get(id).copied());
        let (Some(r), Some(v)) = (r, self.find.viewport.get()) else {
            return Task::none();
        };
        let d = reveal_delta(r, v, REVEAL_MARGIN);
        if d.abs() < 1.0 {
            return Task::none();
        }
        // Until the next draw reports it, assume the scroll happened.
        self.find.viewport.set(Some(Rectangle { y: v.y + d, ..v }));
        iced::widget::operation::scroll_by(
            super::shell::SCROLL_ID,
            iced::widget::scrollable::AbsoluteOffset { x: 0.0, y: d },
        )
    }
}

/// How far to scroll so `r` sits inside the visible `v` with `margin` (0 when it does).
pub fn reveal_delta(r: Rectangle, v: Rectangle, margin: f32) -> f32 {
    let (top, bottom) = (r.y - margin, r.y + r.height + margin);
    if top < v.y {
        top - v.y
    } else if bottom > v.y + v.height {
        // Never past the item's top.
        (bottom - (v.y + v.height)).min(top - v.y)
    } else {
        0.0
    }
}

// --- View -----------------------------------------------------------------------------

/// The search field for the Ongoing header (with its ⌘F hint).
pub fn search_field(app: &App) -> Element<'_, Message> {
    let placeholder = if theme::quest() {
        "Search the Quest Log"
    } else {
        "Search ongoing"
    };
    let input = text_input(placeholder, &app.find.query)
        .id(INPUT_ID)
        .on_input(|s| Message::Find(Msg::Query(s)))
        .on_submit(Message::Find(Msg::Submit))
        .font(theme::SANS.get())
        .size(size::BODY)
        .padding([space::SM, space::MD])
        .style(theme::field)
        .width(Length::Fixed(layout::FIND_W));
    row![input, keys("⌘F")]
        .spacing(space::SM)
        .align_y(Alignment::Center)
        .into()
}

fn chip_button(app: &App, c: Chip, n: u32) -> Element<'_, Message> {
    let on = app.find.selected.contains(&c);
    let tint = match c {
        Chip::Rarity(r) => Some(theme::rarity_color(r)),
        _ => None,
    };
    // A chip nothing would match reads faint (still clickable when chosen).
    let dim = n == 0 && !on;
    let name = text(c.label())
        .size(size::SMALL)
        .wrapping(text::Wrapping::None);
    // Tinted chips sit on their own plate (stone in Quest): dim = faded tint.
    let tint = tint.map(|t| if dim { theme::alpha(t, 0.55) } else { t });
    let name = match (tint, dim) {
        (Some(t), _) => name.color(t),
        (None, true) => name.color(color::TEXT_FAINT),
        (None, false) => name,
    };
    // Chosen or tinted: the chip's own text colour (gold on the Quest
    // plate, the rarity colour); else faint.
    let count = mono(n.to_string()).size(size::SMALL);
    let count = if let Some(t) = tint {
        count.color(t)
    } else if on {
        count
    } else {
        count.color(color::TEXT_FAINT)
    };
    let b = button(
        row![name, count]
            .spacing(space::SM)
            .align_y(Alignment::Center),
    )
    .padding([space::XS, space::MD])
    .on_press(Message::Find(Msg::Toggle(c)));
    match c {
        Chip::Rarity(r) => b.style(theme::tint_chip(theme::rarity_color(r), on)),
        _ => b.style(theme::chip(on)),
    }
    .into()
}

/// The filter chips row (groups wrap as units), "Clear" and "N of M".
pub fn chips_row(app: &App) -> Element<'_, Message> {
    let out = &app.find.out;
    let mut groups = row![].spacing(space::XL);
    let mut i = 0;
    while i < out.chips.len() {
        let g = out.chips[i].0.group();
        let mut r = row![label(g.label())]
            .spacing(space::SM)
            .align_y(Alignment::Center);
        while i < out.chips.len() && out.chips[i].0.group() == g {
            let (c, n) = out.chips[i];
            r = r.push(chip_button(app, c, n));
            i += 1;
        }
        groups = groups.push(r);
    }
    let mut tail = row![].spacing(space::MD).align_y(Alignment::Center);
    if out.active {
        tail = tail
            .push(
                mono(format!("{} of {}", out.shown, out.total))
                    .size(size::SMALL)
                    .color(color::TEXT_MUTED),
            )
            .push(
                button(text("Clear").size(size::SMALL).color(color::ACCENT))
                    .padding([space::XS, space::SM])
                    .style(theme::button_link)
                    .on_press(Message::Find(Msg::Clear)),
            );
    }
    groups.push(tail).wrap().vertical_spacing(space::SM).into()
}

/// Nothing passes the filter: say so, with the way out.
pub fn empty_filter<'a>() -> Element<'a, Message> {
    let title = if theme::quest() {
        "No quests match"
    } else {
        "Nothing matches"
    };
    container(
        column![
            super::quest_frame::empty_title(title),
            muted("Try another word, or fewer filters.").font(theme::SANS),
            button(
                text("Clear filters")
                    .size(size::SMALL)
                    .font(theme::SANS_SEMIBOLD)
                    .wrapping(text::Wrapping::None),
            )
            .padding([space::SM, space::LG])
            .style(theme::button_ghost)
            .on_press(Message::Find(Msg::Clear)),
        ]
        .spacing(space::MD)
        .align_x(Alignment::Center),
    )
    .padding([space::XXL, space::XL])
    .width(Length::Fill)
    .center_x(Length::Fill)
    .style(theme::card)
    .into()
}

/// `s` with the chars at `hits` (char indices) lit in the accent, bold;
/// wraps like plain text.
pub fn lit<'a>(
    s: &str,
    hits: &[usize],
    px: f32,
    font: Font,
    bold: Font,
    base: iced::Color,
) -> Element<'a, Message> {
    let mut spans: Vec<iced::widget::text::Span<'a, (), Font>> = Vec::new();
    let mut run = String::new();
    let mut run_lit = false;
    let flush = |run: &mut String, lit: bool, spans: &mut Vec<_>| {
        if run.is_empty() {
            return;
        }
        let sp = iced::widget::text::Span::new(std::mem::take(run));
        spans.push(if lit {
            sp.color(color::ACCENT.get()).font(bold)
        } else {
            sp.color(base).font(font)
        });
    };
    for (ci, ch) in s.chars().enumerate() {
        let l = hits.contains(&ci);
        if l != run_lit {
            flush(&mut run, run_lit, &mut spans);
            run_lit = l;
        }
        run.push(ch);
    }
    flush(&mut run, run_lit, &mut spans);
    rich_text(spans).size(px).into()
}

/// "Step: …" under a card's title when the search matched there, not the title.
pub fn hit_line<'a>(h: &Hit) -> Option<Element<'a, Message>> {
    let (f, s, p) = h.other.as_ref()?;
    Some(
        row![
            faint(f.label())
                .size(size::SMALL)
                .wrapping(text::Wrapping::None),
            lit(
                s,
                p,
                size::SMALL.get(),
                theme::SANS.get(),
                theme::SANS_BOLD.get(),
                color::TEXT_MUTED.get(),
            ),
        ]
        .spacing(space::SM)
        .into(),
    )
}

/// The focus ring drawn over a focused card (no layout change).
pub fn ring<'a>(el: Element<'a, Message>, on: bool) -> Element<'a, Message> {
    if !on {
        return el;
    }
    iced::widget::stack![
        el,
        container(Space::new())
            .width(Length::Fill)
            .height(Length::Fill)
            .style(theme::focus_card),
    ]
    .into()
}

/// Record where `el` is laid out (item `id`) for scrolling it into view.
pub fn mark<'a>(app: &'a App, id: &'a str, el: Element<'a, Message>) -> Element<'a, Message> {
    Element::new(probe::Probe {
        content: el,
        sink: probe::Sink::Rect(&app.find.rects, id),
    })
}

/// Record the page's visible part (content coordinates) around `el`.
pub fn viewport<'a>(app: &'a App, el: Element<'a, Message>) -> Element<'a, Message> {
    Element::new(probe::Probe {
        content: el,
        sink: probe::Sink::View(&app.find.viewport),
    })
}

mod probe {
    //! A pass-through widget that notes its layout bounds or the visible
    //! viewport on every event and draw (also for content scrolled out of
    //! view: events reach every child, draws only visible ones).
    use super::Message;
    use iced::{Element, Event, Length, Rectangle, Size, Vector};
    use iced_graphics::core::layout::{self, Layout};
    use iced_graphics::core::widget::{self, Tree, Widget, tree};
    use iced_graphics::core::{Clipboard, Shell, mouse, overlay, renderer};
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;

    pub enum Sink<'a> {
        Rect(&'a RefCell<HashMap<String, Rectangle>>, &'a str),
        View(&'a Cell<Option<Rectangle>>),
    }

    impl Sink<'_> {
        fn note(&self, bounds: Rectangle, viewport: &Rectangle) {
            match self {
                Self::Rect(map, id) => {
                    let mut m = map.borrow_mut();
                    if m.get(*id) != Some(&bounds) {
                        m.insert((*id).to_owned(), bounds);
                    }
                }
                Self::View(c) => c.set(Some(*viewport)),
            }
        }
    }

    pub struct Probe<'a> {
        pub content: Element<'a, Message>,
        pub sink: Sink<'a>,
    }

    impl Widget<Message, iced::Theme, iced::Renderer> for Probe<'_> {
        fn tag(&self) -> tree::Tag {
            self.content.as_widget().tag()
        }

        fn state(&self) -> tree::State {
            self.content.as_widget().state()
        }

        fn children(&self) -> Vec<Tree> {
            self.content.as_widget().children()
        }

        fn diff(&self, tree: &mut Tree) {
            self.content.as_widget().diff(tree);
        }

        fn size(&self) -> Size<Length> {
            self.content.as_widget().size()
        }

        fn size_hint(&self) -> Size<Length> {
            self.content.as_widget().size_hint()
        }

        fn layout(
            &mut self,
            tree: &mut Tree,
            renderer: &iced::Renderer,
            limits: &layout::Limits,
        ) -> layout::Node {
            self.content.as_widget_mut().layout(tree, renderer, limits)
        }

        fn update(
            &mut self,
            tree: &mut Tree,
            event: &Event,
            layout: Layout<'_>,
            cursor: mouse::Cursor,
            renderer: &iced::Renderer,
            clipboard: &mut dyn Clipboard,
            shell: &mut Shell<'_, Message>,
            viewport: &Rectangle,
        ) {
            self.sink.note(layout.bounds(), viewport);
            self.content.as_widget_mut().update(
                tree, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
        }

        fn draw(
            &self,
            tree: &Tree,
            renderer: &mut iced::Renderer,
            theme: &iced::Theme,
            style: &renderer::Style,
            layout: Layout<'_>,
            cursor: mouse::Cursor,
            viewport: &Rectangle,
        ) {
            self.sink.note(layout.bounds(), viewport);
            self.content
                .as_widget()
                .draw(tree, renderer, theme, style, layout, cursor, viewport);
        }

        fn mouse_interaction(
            &self,
            tree: &Tree,
            layout: Layout<'_>,
            cursor: mouse::Cursor,
            viewport: &Rectangle,
            renderer: &iced::Renderer,
        ) -> mouse::Interaction {
            self.content
                .as_widget()
                .mouse_interaction(tree, layout, cursor, viewport, renderer)
        }

        fn operate(
            &mut self,
            tree: &mut Tree,
            layout: Layout<'_>,
            renderer: &iced::Renderer,
            operation: &mut dyn widget::Operation,
        ) {
            self.content
                .as_widget_mut()
                .operate(tree, layout, renderer, operation);
        }

        fn overlay<'b>(
            &'b mut self,
            tree: &'b mut Tree,
            layout: Layout<'b>,
            renderer: &iced::Renderer,
            viewport: &Rectangle,
            translation: Vector,
        ) -> Option<overlay::Element<'b, Message, iced::Theme, iced::Renderer>> {
            self.content
                .as_widget_mut()
                .overlay(tree, layout, renderer, viewport, translation)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::keys::{K, Press};
    use daily_core::matters::NextStep;

    fn src(kind: MatterSourceType, label: &str, source_id: Option<&str>) -> MatterSource {
        MatterSource {
            kind,
            reference: format!("ref-{label}"),
            label: label.into(),
            url: None,
            source_id: source_id.map(str::to_owned),
        }
    }

    fn matter(id: &str, title: &str, state: MatterState, rarity: Rarity) -> Matter {
        Matter {
            id: id.into(),
            title: title.into(),
            status: "In progress".into(),
            state,
            priority: 1,
            phase: None,
            progress_permille: None,
            blocking: None,
            waiting_on: None,
            next_steps: Vec::new(),
            do_it: None,
            actions: Vec::new(),
            due: None,
            due_all_day: false,
            updated_at: chrono::Utc::now(),
            sources: Vec::new(),
            tags: Vec::new(),
            rarity,
        }
    }

    /// Four matters: a (active, epic, mail+pr), b (waiting, rare, discord),
    /// c (blocked, epic, mail), d (done, common, no source).
    fn fixture() -> Vec<Matter> {
        let mut a = matter("a", "Harbor depot grid", MatterState::Active, Rarity::Epic);
        a.sources = vec![
            src(MatterSourceType::Mail, "Grid offer", None),
            src(MatterSourceType::Pr, "infra#12", None),
        ];
        a.next_steps = vec![NextStep {
            id: "s1".into(),
            text: "Send the single line diagram".into(),
            done: false,
            do_it: false,
        }];
        let mut b = matter(
            "b",
            "Hiring a Rust engineer",
            MatterState::Waiting,
            Rarity::Rare,
        );
        b.sources = vec![src(MatterSourceType::Discord, "#hiring", None)];
        b.waiting_on = Some("Recruiter shortlist".into());
        b.tags = vec!["people".into()];
        let mut c = matter("c", "Invoice dispute", MatterState::Blocked, Rarity::Epic);
        c.sources = vec![src(MatterSourceType::Other, "Notes", Some("mail"))];
        let d = matter("d", "Roadmap review", MatterState::Done, Rarity::Common);
        vec![a, b, c, d]
    }

    fn run(ms: &[Matter], q: &str, sel: &[Chip]) -> Out {
        let sel: BTreeSet<Chip> = sel.iter().copied().collect();
        let uni: Vec<u32> = (0..ms.len() as u32).collect();
        compute(ms, &uni, q, &sel, &|_| None, &|_, _| false, &[])
    }

    fn kept(o: &Out, ms: &[Matter]) -> Vec<String> {
        ms.iter()
            .filter(|m| o.keeps(&m.id))
            .map(|m| m.id.clone())
            .collect()
    }

    fn count(o: &Out, c: Chip) -> Option<u32> {
        o.chips.iter().find(|(x, _)| *x == c).map(|&(_, n)| n)
    }

    #[test]
    fn tight_matches_only() {
        assert!(word_score("road", "Q1 roadmap review").is_some());
        assert!(word_score("harb", "Harbor Street").is_some());
        assert!(word_score("nwind", "Northwind pilot").is_some());
        // A scattered subsequence is not a filter match.
        assert!(word_score("road", "Release of a dashboard").is_none());
        assert!(word_score("zzz", "Harbor").is_none());
    }

    #[test]
    fn search_spans_fields_and_lights_the_title() {
        let ms = fixture();
        let o = run(&ms, "harbor", &[]);
        assert_eq!(kept(&o, &ms), ["a"]);
        assert_eq!(o.hits["a"].title, vec![0, 1, 2, 3, 4, 5]);
        assert!(o.hits["a"].other.is_none());
        // A step's text, waiting-on, tags and source labels count too.
        for (q, id, field) in [
            ("diagram", "a", Field::Step),
            ("shortlist", "b", Field::WaitingOn),
            ("people", "b", Field::Tag),
            ("infra", "a", Field::Source),
            ("discord", "b", Field::Source),
        ] {
            let o = run(&ms, q, &[]);
            assert_eq!(kept(&o, &ms), [id], "{q}");
            assert_eq!(o.hits[id].other.as_ref().map(|x| x.0), Some(field), "{q}");
        }
        // Every word must match (anywhere); case does not matter.
        assert_eq!(kept(&run(&ms, "HARBOR diagram", &[]), &ms), ["a"]);
        assert!(kept(&run(&ms, "harbor shortlist", &[]), &ms).is_empty());
        // No query, no chip: inactive, everything kept.
        let o = run(&ms, "   ", &[]);
        assert!(!o.active);
        assert_eq!(o.shown, 4);
    }

    #[test]
    fn declared_source_labels_are_searched() {
        let mut ms = fixture();
        ms[2].sources[0].source_id = Some("notes-app".into());
        let sel = BTreeSet::new();
        let o = compute(
            &ms,
            &[0, 1, 2, 3],
            "scratchpad",
            &sel,
            &|s| (s.source_id() == Some("notes-app")).then_some("Scratchpad"),
            &|_, _| false,
            &[],
        );
        assert_eq!(kept(&o, &ms), ["c"]);
    }

    #[test]
    fn chips_or_within_and_across_groups() {
        let ms = fixture();
        let waiting = Chip::State(StateChip::Waiting);
        let blocked = Chip::State(StateChip::Blocked);
        let epic = Chip::Rarity(Rarity::Epic);
        let mail = Chip::Source(Src::Mail);
        assert_eq!(kept(&run(&ms, "", &[waiting, blocked]), &ms), ["b", "c"]);
        assert_eq!(kept(&run(&ms, "", &[waiting, blocked, epic]), &ms), ["c"]);
        assert_eq!(kept(&run(&ms, "", &[epic, mail]), &ms), ["a", "c"]);
        // With a query on top.
        assert_eq!(kept(&run(&ms, "invoice", &[epic, mail]), &ms), ["c"]);
        let o = run(&ms, "", &[Chip::State(StateChip::Done), epic]);
        assert!(o.active);
        assert_eq!(o.shown, 0);
    }

    #[test]
    fn counts_are_faceted() {
        let ms = fixture();
        let o = run(&ms, "", &[]);
        assert_eq!(count(&o, Chip::Rarity(Rarity::Epic)), Some(2));
        assert_eq!(count(&o, Chip::State(StateChip::Done)), Some(1));
        // The new-style ref with source id "mail" counts as Mail.
        assert_eq!(count(&o, Chip::Source(Src::Mail)), Some(2));
        // Only sources present are offered (no Arc, no Event here).
        assert_eq!(count(&o, Chip::Source(Src::Arc)), None);
        assert_eq!(count(&o, Chip::Source(Src::Pr)), Some(1));
        // Epic chosen: state counts follow it, rarity counts ignore it.
        let o = run(&ms, "", &[Chip::Rarity(Rarity::Epic)]);
        assert_eq!(count(&o, Chip::State(StateChip::Waiting)), Some(0));
        assert_eq!(count(&o, Chip::State(StateChip::Blocked)), Some(1));
        assert_eq!(count(&o, Chip::Rarity(Rarity::Rare)), Some(1));
        // A chosen source stays offered even with nothing behind it.
        let o = run(&ms, "", &[Chip::Source(Src::Arc)]);
        assert_eq!(count(&o, Chip::Source(Src::Arc)), Some(0));
        // The search narrows every count.
        let o = run(&ms, "hiring", &[]);
        assert_eq!(count(&o, Chip::Rarity(Rarity::Epic)), Some(0));
        assert_eq!(count(&o, Chip::Rarity(Rarity::Rare)), Some(1));
        // Groups come in order: state, rarity, source.
        let groups: Vec<Group> = o.chips.iter().map(|(c, _)| c.group()).collect();
        assert!(groups.is_sorted());
    }

    #[test]
    fn extras_hook_matches_and_counts() {
        let ms = fixture();
        let sel: BTreeSet<Chip> = [Chip::Extra("x")].into();
        // A registered extra (here inline): a "Personal" source chip.
        let o = compute(
            &ms,
            &[0, 1, 2, 3],
            "",
            &sel,
            &|_| None,
            &|k, m| k == "x" && m.id == "d",
            &[(Group::Source, "x")],
        );
        assert_eq!(kept(&o, &ms), ["d"]);
        assert_eq!(count(&o, Chip::Extra("x")), Some(1));
    }

    #[test]
    fn source_kinds_map_to_chips() {
        use MatterSourceType as T;
        let of = |k, id| Src::of(&src(k, "x", id));
        assert_eq!(of(T::Thread, None), Src::Mail);
        assert_eq!(of(T::Other, Some("calendar")), Src::Event);
        assert_eq!(of(T::Other, Some("arc")), Src::Arc);
        assert_eq!(of(T::Other, Some("crm")), Src::Other);
        assert_eq!(of(T::Issue, None), Src::Issue);
    }

    #[test]
    fn selection_round_trips_through_the_store() {
        let sel: BTreeSet<Chip> = [
            Chip::State(StateChip::NeedsYou),
            Chip::Rarity(Rarity::Legendary),
            Chip::Source(Src::Pr),
        ]
        .into();
        for c in &sel {
            assert_eq!(Chip::from_key(&c.key()), Some(*c));
        }
        let store = daily_store::Store::open_in_memory().unwrap();
        assert!(load_from(&store).is_empty());
        save_to(&store, &sel).unwrap();
        assert_eq!(load_from(&store), sel);
        // Unknown keys (an extra that is gone) and junk are dropped.
        store
            .set_kv(
                KV_KEY,
                r#"{"v":1,"chips":["state:waiting","extra:gone","nope"]}"#,
            )
            .unwrap();
        assert_eq!(load_from(&store), [Chip::State(StateChip::Waiting)].into());
        store.set_kv(KV_KEY, "not json").unwrap();
        assert!(load_from(&store).is_empty());
    }

    #[test]
    fn reveal_scrolls_only_as_needed() {
        let v = Rectangle::new(iced::Point::new(0.0, 100.0), iced::Size::new(800.0, 600.0));
        let at = |y, h| Rectangle::new(iced::Point::new(0.0, y), iced::Size::new(800.0, h));
        assert_eq!(reveal_delta(at(300.0, 100.0), v, 10.0), 0.0);
        assert_eq!(reveal_delta(at(650.0, 100.0), v, 10.0), 60.0);
        assert_eq!(reveal_delta(at(50.0, 100.0), v, 10.0), -60.0);
        // Taller than the view: its top goes to the top.
        assert_eq!(reveal_delta(at(400.0, 900.0), v, 10.0), 290.0);
    }

    // --- App level ---------------------------------------------------------------

    fn app() -> App {
        let mut a = crate::ui::snap::demo_app(crate::ui::demo::snapshot());
        a.snap.matters[0].rarity = Rarity::Legendary;
        a.rebuild();
        a
    }

    fn key(a: &mut App, k: K) {
        let _ = a.update(Message::Key(Press::plain(k)));
    }

    fn focused(a: &App) -> Option<&str> {
        a.find.focus.as_deref()
    }

    fn id_at(a: &App, n: usize) -> String {
        a.snap.matters[a.find_order()[n] as usize].id.clone()
    }

    #[test]
    fn query_filters_the_home_order() {
        let mut a = app();
        let all = a.find_order().len();
        assert!(all >= 4);
        let _ = a.update(Message::Find(Msg::Query("harbor".into())));
        let order = a.find_order();
        assert_eq!(order.len(), 1);
        assert!(
            a.snap.matters[order[0] as usize]
                .title
                .starts_with("Harbor")
        );
        assert!(a.find.out.active);
        // Clear brings everything back.
        let _ = a.update(Message::Find(Msg::Clear));
        assert_eq!(a.find_order().len(), all);
        assert!(!a.find.out.active);
    }

    #[test]
    fn chips_filter_and_reach_the_quiet_matters() {
        let mut a = app();
        let done = Chip::State(StateChip::Done);
        let _ = a.update(Message::Find(Msg::Toggle(done)));
        assert!(a.find.selected.contains(&done));
        // Done matters sit in the quiet footer: it is listed while filtering.
        assert!(!a.quiet_open && a.quiet_shown());
        let order = a.find_order();
        assert!(!order.is_empty());
        assert!(
            order
                .iter()
                .all(|&i| a.snap.matters[i as usize].state == MatterState::Done)
        );
        // Toggle again: off.
        let _ = a.update(Message::Find(Msg::Toggle(done)));
        assert!(a.find.selected.is_empty() && !a.quiet_shown());
        // Rarity (the fixture made one legendary).
        let _ = a.update(Message::Find(Msg::Toggle(Chip::Rarity(Rarity::Legendary))));
        assert_eq!(a.find_order().len(), 1);
    }

    #[test]
    fn saved_chips_apply_unless_the_user_was_first() {
        let mut a = app();
        let _ = a.update(Message::Find(Msg::Loaded(vec!["state:blocked".into()])));
        assert_eq!(a.find.selected, [Chip::State(StateChip::Blocked)].into());
        assert!(
            a.find_order()
                .iter()
                .all(|&i| a.snap.matters[i as usize].state == MatterState::Blocked)
        );
        let mut b = app();
        let _ = b.update(Message::Find(Msg::Toggle(Chip::Rarity(Rarity::Epic))));
        let _ = b.update(Message::Find(Msg::Loaded(vec!["state:blocked".into()])));
        assert_eq!(b.find.selected, [Chip::Rarity(Rarity::Epic)].into());
    }

    #[test]
    fn j_k_move_the_focus_in_display_order() {
        let mut a = app();
        let n = a.find_order().len();
        assert_eq!(focused(&a), None);
        key(&mut a, K::Char('j'));
        assert_eq!(focused(&a), Some(id_at(&a, 0).as_str()));
        key(&mut a, K::Down);
        assert_eq!(focused(&a), Some(id_at(&a, 1).as_str()));
        key(&mut a, K::Char('k'));
        key(&mut a, K::Up);
        // No wrap at the top.
        assert_eq!(focused(&a), Some(id_at(&a, 0).as_str()));
        for _ in 0..n + 3 {
            key(&mut a, K::Char('j'));
        }
        assert_eq!(focused(&a), Some(id_at(&a, n - 1).as_str()));
        // While typing (captured), j does nothing.
        key(&mut a, K::Char('k'));
        let before = a.find.focus.clone();
        let _ = a.update(Message::Key(Press {
            captured: true,
            ..Press::plain(K::Char('k'))
        }));
        assert_eq!(a.find.focus, before);
    }

    #[test]
    fn enter_opens_and_esc_returns_keeping_the_focus() {
        let mut a = app();
        key(&mut a, K::Char('j'));
        key(&mut a, K::Char('j'));
        let id = id_at(&a, 1);
        key(&mut a, K::Enter);
        assert_eq!(a.matter_open.as_deref(), Some(id.as_str()));
        // On the matter, j / k do not move the list focus.
        key(&mut a, K::Char('j'));
        assert_eq!(focused(&a), Some(id.as_str()));
        key(&mut a, K::Escape);
        assert!(a.matter_open.is_none());
        assert_eq!(focused(&a), Some(id.as_str()));
        // Esc on the list drops the ring; Enter without focus opens nothing.
        key(&mut a, K::Escape);
        assert_eq!(focused(&a), None);
        key(&mut a, K::Enter);
        assert!(a.matter_open.is_none());
    }

    #[test]
    fn list_keys_stay_out_of_sheets() {
        let mut a = app();
        let _ = a.update(Message::HelpOpen);
        key(&mut a, K::Char('j'));
        key(&mut a, K::Down);
        assert_eq!(focused(&a), None);
    }

    #[test]
    fn focus_follows_the_filter() {
        let mut a = app();
        key(&mut a, K::Char('j'));
        let first = focused(&a).unwrap().to_owned();
        // A query that hides the focused card drops the focus.
        let other = a
            .snap
            .matters
            .iter()
            .find(|m| m.id != first && m.title.starts_with("Harbor"))
            .map(|m| m.title.clone())
            .unwrap();
        let _ = a.update(Message::Find(Msg::Query(other)));
        assert_eq!(focused(&a), None);
        // j lands on the first match; ↵ in the field (Submit) opens it.
        key(&mut a, K::Char('j'));
        let id = id_at(&a, 0);
        assert_eq!(focused(&a), Some(id.as_str()));
        let _ = a.update(Message::Find(Msg::Submit));
        assert_eq!(a.matter_open.as_deref(), Some(id.as_str()));
    }

    #[test]
    fn submit_without_focus_opens_the_first_match() {
        let mut a = app();
        let _ = a.update(Message::Find(Msg::Query("invoice".into())));
        let id = id_at(&a, 0);
        let _ = a.update(Message::Find(Msg::Submit));
        assert_eq!(a.matter_open.as_deref(), Some(id.as_str()));
        assert_eq!(focused(&a), Some(id.as_str()));
    }

    #[test]
    fn escape_in_the_field_clears_then_leaves() {
        let mut a = app();
        let _ = a.update(Message::Find(Msg::Query("harbor".into())));
        let esc = Message::Key(Press {
            captured: true,
            ..Press::plain(K::Escape)
        });
        let _ = a.update(esc.clone());
        assert!(a.find.query.is_empty());
        assert!(!a.find.out.active);
        // Again: nothing to clear (the field has let go); nothing else happens.
        let _ = a.update(esc);
        assert!(a.find.query.is_empty() && a.matter_open.is_none());
    }

    #[test]
    fn command_f_goes_back_to_the_list() {
        let mut a = app();
        let _ = a.update(Message::OpenMatter(0));
        assert!(a.matter_open.is_some());
        let _ = a.update(Message::Key(Press {
            command: true,
            ..Press::plain(K::Char('f'))
        }));
        assert!(a.matter_open.is_none());
        assert_eq!(a.page, Page::Ongoing);
        let _ = a.update(Message::Navigate(Page::Settings));
        let _ = a.update(Message::Key(Press {
            command: true,
            ..Press::plain(K::Char('f'))
        }));
        assert_eq!(a.page, Page::Ongoing);
    }

    #[test]
    fn every_find_state_builds() {
        let mut a = app();
        for m in [
            Msg::Query("diagram".into()),
            Msg::Toggle(Chip::State(StateChip::Done)),
            Msg::Toggle(Chip::Rarity(Rarity::Legendary)),
        ] {
            let _ = a.update(Message::Find(m));
            key(&mut a, K::Char('j'));
            let _ = crate::ui::view(&a);
        }
    }
}
