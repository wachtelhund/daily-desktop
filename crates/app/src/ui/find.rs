//! Find on the home list (v0.10.0; v0.10.3 hidden until ⌘F): a compact
//! search field in the Ongoing / Quest Log header that only appears when ⌘F
//! asks for it and closes on Esc, and keyboard navigation over the cards
//! (j / k / ↑ / ↓ move a focus ring, ↵ opens, Esc goes back keeping it).
//!
//! v0.10.3: no filter chips, no source filter, no persisted filter state. The
//! list draws attention by rarity and its ordering alone. Old state files
//! may still hold a `ui.home.filters` entry: it is never read (ignored).
//!
//! Everything is computed in `update` ([`App::refresh_find`]) into [`Out`];
//! the view only reads it. The query is not persisted.

use super::fuzzy;
use super::widgets::{faint, keys, muted, text};
use super::{App, Message, Page};
use crate::theme::{self, color, layout, size, space};
use daily_core::matters::{Matter, MatterSource, MatterSourceType};
use iced::widget::{Space, button, column, container, rich_text, row, text_input};
use iced::{Alignment, Element, Font, Length, Rectangle, Task};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

/// The search field's widget id (⌘F focuses it).
pub const INPUT_ID: &str = "home-find";
/// Room kept above / below a card scrolled into view.
const REVEAL_MARGIN: f32 = space::XL;

/// A ref's kind, as searchable words ("discord" finds a Discord-backed matter).
/// Search only: never shown as a badge or a filter.
fn kind_label(s: &MatterSource) -> &'static str {
    use MatterSourceType as T;
    match s.kind {
        T::Mail | T::Thread => "Mail",
        T::Discord => "Discord",
        T::Arc => "Arc",
        T::Pr => "GitHub PR",
        T::Issue => "GitHub issue",
        T::Event => "Event",
        T::Doc => "Doc",
        T::Other => match s.source_id.as_deref() {
            Some("mail") => "Mail",
            Some("calendar") => "Event",
            Some("arc") => "Arc",
            Some("discord") => "Discord",
            _ => "Other",
        },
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
        v.push((Field::Source, kind_label(s)));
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

/// The search's result, rebuilt in `update` when data or the query change.
#[derive(Debug, Default)]
pub struct Out {
    /// A query is set: only `keep` is shown.
    pub active: bool,
    keep: HashSet<String>,
    /// Search hits by matter id (only with a query).
    pub hits: HashMap<String, Hit>,
    /// Matters shown, of all on the list.
    pub shown: usize,
    pub total: usize,
    /// Matters kept off the list (snoozed) that match the search: what
    /// their own section shows.
    aside: HashSet<String>,
}

impl Out {
    pub fn keeps(&self, id: &str) -> bool {
        !self.active || self.keep.contains(id)
    }

    /// Kept off the list (snoozed) but matching the search (always true
    /// when there is no query).
    pub fn aside(&self, id: &str) -> bool {
        !self.active || self.aside.contains(id)
    }
}

/// Search `universe` (indices into `matters`, the home list) for `query`.
/// `label`: a ref's declared source label; `hidden`: matters kept off the
/// list (snoozed), which land in [`Out::aside`] when they match.
pub fn compute<'a>(
    matters: &'a [Matter],
    universe: &[u32],
    query: &str,
    label: &dyn Fn(&MatterSource) -> Option<&'a str>,
    hidden: &dyn Fn(&Matter) -> bool,
) -> Out {
    let words = words(query);
    let mut out = Out {
        active: !words.is_empty(),
        ..Out::default()
    };
    for m in universe.iter().filter_map(|&i| matters.get(i as usize)) {
        let off = hidden(m);
        if !off {
            out.total += 1;
        }
        let ok = words.is_empty()
            || match search(&words, m, label) {
                Some(h) => {
                    out.hits.insert(m.id.clone(), h);
                    true
                }
                None => false,
            };
        if !ok {
            continue;
        }
        if off {
            out.aside.insert(m.id.clone());
        } else {
            out.keep.insert(m.id.clone());
        }
    }
    out.shown = out.keep.len();
    out
}

// --- State & messages -----------------------------------------------------------------

#[derive(Debug, Clone)]
pub enum Msg {
    Query(String),
    /// ↵ in the search field: open the focused (else the first) matter.
    Submit,
    /// Close the search: clear the query and hide the field.
    Clear,
}

#[derive(Default)]
pub struct Find {
    pub query: String,
    /// The search field is shown (⌘F opened it; Esc closes it).
    pub open: bool,
    /// The card with the keyboard focus ring (matter id).
    pub focus: Option<String>,
    pub out: Out,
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

    /// Rebuild [`Find::out`] (data or query changed).
    pub(super) fn refresh_find(&mut self) {
        let snap = &self.snap;
        let label = |s: &MatterSource| -> Option<&str> {
            snap.declared_source(s.source_id()?)
                .map(|d| d.label.as_str())
        };
        let hidden = |m: &Matter| self.is_snoozed(&m.id);
        let out = compute(
            &snap.matters,
            &self.derived.ongoing,
            &self.find.query,
            &label,
            &hidden,
        );
        self.find.out = out;
    }

    /// Home items in display order with the search applied: the cards, then
    /// the quiet rows when their footer is open (always while searching).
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

    /// The "Nothing for you right now" rows are listed (opened, or searching).
    pub(super) fn quiet_shown(&self) -> bool {
        self.quiet_open || self.find.out.active
    }

    pub(super) fn find_update(&mut self, msg: Msg) -> Task<Message> {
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
            Msg::Clear => {
                self.find.query.clear();
                self.find.open = false;
            }
        }
        self.refresh_find();
        // A focus the search hid is dropped.
        if let Some(id) = &self.find.focus
            && !self.find.out.keeps(id)
        {
            self.find.focus = None;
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

    /// ⌘F: to the home list (closing a matter), show the search field and
    /// put the key in it.
    pub(super) fn find_focus(&mut self) -> Task<Message> {
        if self.page != Page::Ongoing || self.matter_open.is_some() || self.evidence.is_some() {
            let _ = self.update(Message::Navigate(Page::Ongoing));
        }
        self.find.open = true;
        iced::widget::operation::focus(INPUT_ID)
    }

    /// Esc while the search field has the key: close the search (query
    /// cleared, list unfiltered, field hidden).
    pub(super) fn find_escape(&mut self) -> Task<Message> {
        if !self.find.open && self.find.query.is_empty() {
            return Task::none();
        }
        self.find_update(Msg::Clear)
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

    /// Esc on the home list: drop the focus ring, else close the search.
    pub(super) fn find_back(&mut self) {
        if self.find.focus.take().is_none() && self.find.open {
            let _ = self.find_update(Msg::Clear);
        }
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

/// The search field for the Ongoing header, only once ⌘F opened it (or a
/// query is set): no always-visible search or filter bar.
pub fn search_field(app: &App) -> Option<Element<'_, Message>> {
    if !app.find.open && app.find.query.is_empty() {
        return None;
    }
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
    Some(
        row![input, keys("esc")]
            .spacing(space::SM)
            .align_y(Alignment::Center)
            .into(),
    )
}

/// Nothing matches the search: say so, with the way out.
pub fn empty_filter<'a>() -> Element<'a, Message> {
    let title = if theme::quest() {
        "No quests match"
    } else {
        "Nothing matches"
    };
    container(
        column![
            super::quest_frame::empty_title(title),
            muted("Try another word.").font(theme::SANS),
            button(
                text("Clear search")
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
    use daily_core::matters::{MatterState, NextStep, Rarity};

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
            suggested_actions: Vec::new(),
            id: id.into(),
            title: title.into(),
            status: "In progress".into(),
            state,
            priority: 1,
            phase: None,
            progress_permille: None,
            blocking: None,
            waiting_on: None,
            waiting_since: None,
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

    fn run(ms: &[Matter], q: &str) -> Out {
        let uni: Vec<u32> = (0..ms.len() as u32).collect();
        compute(ms, &uni, q, &|_| None, &|_| false)
    }

    fn kept(o: &Out, ms: &[Matter]) -> Vec<String> {
        ms.iter()
            .filter(|m| o.keeps(&m.id))
            .map(|m| m.id.clone())
            .collect()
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
        let o = run(&ms, "harbor");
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
            let o = run(&ms, q);
            assert_eq!(kept(&o, &ms), [id], "{q}");
            assert_eq!(o.hits[id].other.as_ref().map(|x| x.0), Some(field), "{q}");
        }
        // Every word must match (anywhere); case does not matter.
        assert_eq!(kept(&run(&ms, "HARBOR diagram"), &ms), ["a"]);
        assert!(kept(&run(&ms, "harbor shortlist"), &ms).is_empty());
        // No query: inactive, everything kept.
        let o = run(&ms, "   ");
        assert!(!o.active);
        assert_eq!(o.shown, 4);
    }

    #[test]
    fn declared_source_labels_are_searched() {
        let mut ms = fixture();
        ms[2].sources[0].source_id = Some("notes-app".into());
        let o = compute(
            &ms,
            &[0, 1, 2, 3],
            "scratchpad",
            &|s| (s.source_id() == Some("notes-app")).then_some("Scratchpad"),
            &|_| false,
        );
        assert_eq!(kept(&o, &ms), ["c"]);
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

    fn shows(a: &App, label: &str) -> bool {
        let mut sim = iced_test::Simulator::with_size(
            crate::ui::snap::settings(),
            crate::ui::snap::SIZE,
            crate::ui::view(a),
        );
        sim.find(label).is_ok()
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
        // Closing the search brings everything back.
        let _ = a.update(Message::Find(Msg::Clear));
        assert_eq!(a.find_order().len(), all);
        assert!(!a.find.out.active);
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
    fn source_kinds_are_searchable_words() {
        use MatterSourceType as T;
        let of = |k, id| kind_label(&src(k, "x", id));
        assert_eq!(of(T::Thread, None), "Mail");
        assert_eq!(of(T::Other, Some("calendar")), "Event");
        assert_eq!(of(T::Other, Some("arc")), "Arc");
        assert_eq!(of(T::Other, Some("crm")), "Other");
        assert_eq!(of(T::Issue, None), "GitHub issue");
        // The new-style ref with source id "mail" is found as mail.
        let ms = fixture();
        assert_eq!(kept(&run(&ms, "mail"), &ms), ["a", "c"]);
    }

    #[test]
    fn hidden_matters_match_aside_not_on_the_list() {
        let ms = fixture();
        let o = compute(&ms, &[0, 1, 2, 3], "invoice", &|_| None, &|m| m.id == "c");
        assert!(!o.keeps("c") && o.aside("c"));
        assert_eq!((o.shown, o.total), (0, 3));
        let o = compute(&ms, &[0, 1, 2, 3], "", &|_| None, &|m| m.id == "c");
        assert!(!o.active && o.keeps("a") && o.aside("c"));
    }

    /// v0.10.3: the search is hidden until ⌘F, closes on Esc and leaves the
    /// list unfiltered; there is no chip bar and no source badge on the list.
    #[test]
    fn search_is_hidden_until_command_f_and_esc_closes_it() {
        let mut a = app();
        assert!(!a.find.open && search_field(&a).is_none());
        assert!(!shows(&a, "Search ongoing"));
        let _ = a.update(Message::Key(Press {
            command: true,
            ..Press::plain(K::Char('f'))
        }));
        assert!(a.find.open && search_field(&a).is_some());
        let _ = a.update(Message::Find(Msg::Query("harbor".into())));
        assert!(a.find.out.active);
        let esc = Message::Key(Press {
            captured: true,
            ..Press::plain(K::Escape)
        });
        let _ = a.update(esc.clone());
        assert!(a.find.query.is_empty() && !a.find.open && !a.find.out.active);
        assert!(search_field(&a).is_none());
        // Again: nothing to close; nothing else happens.
        let _ = a.update(esc);
        assert!(a.matter_open.is_none());
        // Opened but empty: Esc on the list closes it too.
        let _ = a.update(Message::Key(Press {
            command: true,
            ..Press::plain(K::Char('f'))
        }));
        key(&mut a, K::Escape);
        assert!(!a.find.open);
    }

    #[test]
    fn the_list_has_no_filter_chips_or_source_badges() {
        let mut a = app();
        for gone in [
            "STATE",
            "RARITY",
            "SOURCE",
            "SHOW",
            "Clear",
            "GitHub PR",
            "Discord",
        ] {
            assert!(!shows(&a, gone), "{gone} on the list");
        }
        let _ = a.update(Message::Find(Msg::Query("diagram".into())));
        key(&mut a, K::Char('j'));
        let _ = crate::ui::view(&a);
    }
}
