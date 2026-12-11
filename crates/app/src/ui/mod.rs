//! The window. State is a [`Snapshot`] loaded synchronously from the store in
//! `boot` (so the first frame already shows cached data), then patched by
//! [`Bus`] messages streamed from background threads. No spinners; no IO here:
//! mail bodies, AI tasks and links run as one-shot jobs (`crate::jobs`).
//!
//! Per-frame work is kept small: everything a list shows is pre-formatted in
//! [`derived::Derived`] when data changes, list messages carry `u32` indices
//! (no string clones per row), and the mail list is virtualised.

mod action;
mod ai_page;
mod ai_sheet;
mod anim;
#[cfg(test)]
mod app_name;
mod appearance;
mod aura;
mod aura_life;
#[cfg(test)]
mod aura_proof;
mod behavior;
mod bench;
mod chat;
#[cfg(test)]
mod classic_baseline;
mod connect;
#[cfg(test)]
mod demo;
mod derived;
mod draft_edit;
mod find;
mod first_run;
mod fix;
mod font_runs;
mod fuzzy;
mod guide;
mod icons;
mod keys;
mod marker;
mod memory;
mod names;
mod notify_ui;
mod ongoing;
mod options;
mod page;
mod pages;
mod pair;
mod palette;
mod press;
mod quest_draw;
mod quest_frame;
mod quest_tex;
mod quest_window;
mod quick;
#[cfg(test)]
mod restart_text;
mod rich;
mod settings;
mod shell;
mod shift;
#[cfg(test)]
mod snap;
#[cfg(test)]
mod snap_find;
#[cfg(test)]
mod snap_theme;
#[cfg(test)]
mod snap_ui3;
mod snooze;
mod sources;
mod summary;
mod sync_now;
mod textfit;
mod tray;
mod undo;
mod update_pill;
mod waiting;
mod widgets;

use crate::jobs;
use crate::motion;
use crate::runtime::{self, Bus, Handles, SyncRequest};
use crate::startup;
use crate::theme::{self, space};
use chrono::{DateTime, Local};
use daily_agentlink::UpdateAction;
use daily_core::{ItemRef, Snapshot, SyncEvent};
use daily_updater::UpdateState;
use derived::{Derived, Target};
use iced::widget::{container, mouse_area, opaque, stack};
use iced::widget::{operation, text_editor};
use iced::{Element, Length, Subscription, Task, keyboard};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Decode HTML entities that leak from providers (`&amp;`, `&#39;`,
/// `&amp;lt;` …) in every text the UI shows, once per data change. Borrowing
/// fast path: strings without '&' are not touched.
fn decode_snapshot(s: &mut Snapshot) {
    fn fix(t: &mut String) {
        if t.contains('&')
            && let std::borrow::Cow::Owned(d) = daily_core::text::decode_entities(t)
        {
            *t = d;
        }
    }
    fn fix_opt(t: &mut Option<String>) {
        if let Some(t) = t {
            fix(t);
        }
    }
    for m in &mut s.mail {
        fix(&mut m.from_name);
        fix(&mut m.subject);
        fix(&mut m.snippet);
    }
    for e in &mut s.events {
        fix(&mut e.title);
        fix(&mut e.calendar);
        fix_opt(&mut e.location);
    }
    for p in &mut s.pull_requests {
        fix(&mut p.title);
        fix(&mut p.repo);
    }
    for i in &mut s.issues {
        fix(&mut i.title);
    }
    for m in &mut s.matters {
        fix(&mut m.title);
        fix(&mut m.status);
        fix_opt(&mut m.phase);
        fix_opt(&mut m.blocking);
        fix_opt(&mut m.waiting_on);
        for st in &mut m.next_steps {
            fix(&mut st.text);
        }
        if let Some(d) = &mut m.do_it {
            fix(&mut d.label);
            fix(&mut d.preview);
        }
        for so in &mut m.sources {
            fix(&mut so.label);
        }
    }
    for a in &mut s.arc {
        fix(&mut a.name);
        fix_opt(&mut a.status);
        fix_opt(&mut a.phase);
        fix_opt(&mut a.next_step);
        fix_opt(&mut a.owner);
        fix_opt(&mut a.site);
    }
    for i in &mut s.insights {
        fix(&mut i.why);
        fix_opt(&mut i.draft);
    }
    if let Some(b) = &mut s.brief {
        fix(&mut b.text);
        for p in &mut b.priorities {
            fix(&mut p.title);
            fix_opt(&mut p.why);
        }
    }
}

/// Cards in the longest entrance cascade (keeps frames alive long enough).
const CASCADE_MAX: usize = 8;

/// How often the clock ticks (now line, relative times, day change).
const CLOCK_TICK: Duration = Duration::from_secs(60);
/// How often running frames re-check that the window is still on screen.
const VISIBILITY_PROBE: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Page {
    /// Home: what the agent is working on, as matters (dd-ui).
    Ongoing,
    /// Every request to the agent and where it stands: opens dd-ui3's tray
    /// panel over the current page (never the current page itself).
    Activity,
    /// The AI insights page (dd-ai).
    Ai,
    /// Source health and the agent connection.
    Settings,
}

impl Page {
    /// The sidebar (and the palette's GO TO). Raw items (mail, events, PRs,
    /// Arc) have no page: they are evidence, opened from a matter's sources.
    pub const NAV: [Page; 3] = [Page::Ongoing, Page::Activity, Page::Settings];

    fn label(self) -> &'static str {
        match self {
            Page::Ongoing => names::ongoing(),
            Page::Activity => "Activity",
            Page::Ai => "AI",
            Page::Settings => "Settings",
        }
    }

    fn shortcut(self) -> &'static str {
        match self {
            Page::Ongoing => "g o",
            Page::Activity => "g y",
            Page::Ai => "g a",
            Page::Settings => "g s",
        }
    }
}

/// A lightweight, `Copy` reference to an item by its index in the snapshot.
/// Messages carry these (never cloned ids), so rows allocate nothing per frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sel {
    Mail(u32),
    Event(u32),
    Pr(u32),
    Issue(u32),
}

/// What an Act / Fix card is for: a snapshot item or a matter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixSubject {
    Item(Sel),
    /// An agent matter (index into `Snapshot::matters`).
    Matter(u32),
}

/// Whether closing `m` plays the slide-out: side panels (Act / AI,
/// Activity) once the window has drawn, unless Reduce motion is on (then
/// they just close). The palette, help and menus always just go.
fn slides_out(m: &Modal, drawn: bool, reduced: bool) -> bool {
    matches!(m, Modal::Ai(_) | Modal::Tray) && drawn && !reduced
}

/// A side panel that just closed (v0.10.4): what it showed, kept until its
/// slide-out ends so it never slides away empty. Cleared once the slide is
/// done, or at once when another modal opens (reopening mid-close).
#[derive(Debug)]
struct Closing {
    modal: Modal,
    since: Instant,
    /// The Act chat it showed (the panel's conversation, composer, dock).
    chat: Option<chat::Chat>,
    /// The Act box it showed.
    compose: Option<fix::Compose>,
}

#[derive(Debug)]
enum Modal {
    Palette,
    Help,
    Ai(Box<ai_sheet::Sheet>),
    /// The global activity tray.
    Tray,
    /// "Connect your agent" (onboarding without an agent).
    Connect,
    /// The snooze menu for a matter (by id).
    Snooze(String),
    /// The Options menu for a matter (by id); `card`: opened from its card.
    Options {
        id: String,
        card: bool,
    },
}

/// A request on a matter with no terminal result after this long no
/// longer shows the card as working (v0.8.1).
pub(crate) const RUN_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// Where the requests on a matter are (see [`App::matter_run`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunPhase {
    /// Enqueued (or running) with no terminal result yet.
    Working,
    /// The last one stopped and waits on the user (`needs_you`).
    NeedsYou,
    Done,
    Failed,
}

/// What the matter's offer ("Do it for me", Accept, a custom label) does on
/// click (v0.10.5): send a new run only when nothing is in flight or waiting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Offer {
    /// Idle: a click starts a run.
    Send,
    /// A request is in flight: a click opens the drawer at it.
    Working(String),
    /// A reply (needs_you) or proposal waits on the user: a click opens it.
    Review(String),
}

/// A matter's latest run, for its Ongoing card.
#[derive(Debug, Clone)]
pub(crate) struct MatterRun {
    /// The request (its Activity row is what "Open" opens).
    pub request_id: String,
    pub phase: RunPhase,
    pub since: Instant,
    /// The agent's latest result text (its summary, or the error).
    pub detail: Option<String>,
    /// The proposal's own summary, when it differs from `detail` (v0.10.10).
    pub proposal: Option<String>,
}

/// Where an Ongoing card comes from while the cards rearrange.
#[derive(Debug, Clone, Copy)]
enum CardFrom {
    /// Drawn there last time (layout bounds).
    Rect(iced::Rectangle),
    /// Never drawn: its old index (row height estimated).
    Index(usize),
    /// Arrived with this change.
    New,
}

pub struct App {
    snap: Snapshot,
    derived: Derived,
    now: DateTime<Local>,
    page: Page,
    /// First-run state (link agent's extension point).
    first_run: first_run::State,
    update: UpdateState,
    load_error: Option<String>,
    /// Set once the first frame has been drawn (stops the frame probe).
    drawn: bool,
    /// Frame clock for motion (advances only while something animates).
    clock: motion::Clock,
    /// When the window's visibility was last asked (at most every
    /// [`VISIBILITY_PROBE`] while frames run).
    visibility_probed: Instant,
    /// When the current page was entered by navigation (view transition).
    page_since: Instant,
    /// Origin of the card entrance cascade (boot and page changes).
    cards_since: Instant,
    /// When the current modal opened.
    modal_since: Instant,
    handles: Handles,
    shortcuts: keys::Shortcuts,
    modal: Option<Modal>,
    /// A side panel (AI, Activity) that just closed, drawn sliding out with
    /// the content it had (v0.10.4).
    closing: Option<Closing>,
    /// One-line feedback in the rail ("Kopierat", "Synkar …").
    notice: Option<&'static str>,
    /// The 5 s Undo toast after Resolve / Snooze (v0.10.4, `ui/undo.rs`).
    undo: Option<undo::Toast>,

    // Mail
    sel_mail: Option<String>,
    /// `--bench-anim` state.
    anim_bench: Option<bench::AnimBench>,
    /// Ongoing: the matter open in the detail view (by id: survives pushes).
    matter_open: Option<String>,
    /// When the matter detail last opened or closed (its slide), and which way.
    matter_since: Instant,
    matter_back: bool,
    /// Ongoing cards as last laid out (matter ids in order), and where
    /// each came from when a push changed the set (`None` = new).
    card_layout: Vec<String>,
    /// The Ongoing order shown (matter ids, v0.8.1): it changes only when a
    /// priority changes or cards come and go, and not while the pointer is
    /// over the cards or a panel is open (applied once it is not).
    card_order: Vec<String>,
    /// The pointer is over the Ongoing cards.
    cards_hover: bool,
    card_from: std::collections::HashMap<String, Option<usize>>,
    cards_moved: Instant,
    /// Where each Ongoing card was last drawn (layout bounds, by matter
    /// id), and those bounds as they were when the cards last changed: a
    /// moved card glides from where it really was (FLIP).
    card_rects: std::cell::RefCell<std::collections::HashMap<String, iced::Rectangle>>,
    card_from_rect: std::collections::HashMap<String, iced::Rectangle>,
    /// The order before the last change, and the cards that left it: they
    /// fade out in place first, then the rest glide.
    card_prev: Vec<String>,
    card_leaving: Vec<daily_core::matters::Matter>,
    /// The matters as last laid out (to draw one that left the snapshot).
    card_matters: std::collections::HashMap<String, daily_core::matters::Matter>,
    /// Ongoing detail: the Sources expander is open.
    sources_open: bool,
    /// Ongoing: the "Nothing for you right now" footer is open.
    quiet_open: bool,
    /// The Act chat open in the AI panel (Act on a matter).
    chat: Option<chat::Chat>,
    /// The request whose turn an Activity row opened the chat at (outlined),
    /// and whether the chat has been scrolled to it yet.
    chat_focus: Option<String>,
    chat_scrolled: bool,
    /// Where chat turns are drawn (by request id; "__content" / "__view":
    /// the thread and its viewport), to scroll to one.
    chat_rects: std::cell::RefCell<std::collections::HashMap<String, iced::Rectangle>>,
    /// Next-step checkboxes the user toggled: (matter id, step id) -> done.
    /// Local state that outlives agent pushes; each toggle is also sent.
    step_overrides: std::collections::HashMap<(String, String), bool>,
    /// Matter steps selected for "Do selected" (matter id, step id).
    step_select: std::collections::HashSet<(String, String)>,
    /// Approves sent, by (card or matter, action): one in flight each, never
    /// a second send for a double click (v0.10.5).
    sent_ops: std::collections::HashMap<(String, String), String>,
    /// When each (matter, step) was last ticked/unticked here (its tick
    /// and strike-through animation).
    step_since: std::collections::HashMap<(String, String), Instant>,
    /// The global activity tray (every request, survives panel close).
    tray: tray::Tray,
    sync_now: sync_now::SyncNow,
    mail_body: Option<(String, Result<String, String>)>,
    /// The loaded body, rendered once (links, quotes, signature) for the reader.
    mail_render: Option<(String, pages::mail_body::Rendered)>,
    /// Quoted history expanded in the reader.
    show_quoted: bool,
    /// Local read state set by the user (optimistic), kept over stale
    /// refreshes until it expires (the agent applies it in the meantime).
    read_local: HashMap<String, (bool, Instant)>,
    /// Evidence open on Ongoing: (matter id, source index).
    evidence: Option<(String, usize)>,
    /// Settings > General, Behavior or Appearance.
    settings_tab: settings::Tab,
    /// Settings > Appearance: the look (Classic by default), applied live.
    look: theme::Kind,
    /// Settings > Behavior: the preferences sent with every request.
    behavior: behavior::State,
    /// Settings > Behavior: waiting this many days marks a matter stalled (`None` = Off).
    stalled_after: Option<u32>,

    /// Fix requests to the user's agent and their proposals.
    fixes: fix::Fixes,
    /// `agent_name` from the local agent config ("Your agent" when unset).
    agent_name: Option<String>,
    /// No usable agent config: AI features show "Connect your agent".
    agent_missing: bool,
    /// Settings > Agent status card (`None`: not read yet or no agent).
    agent_status: Option<connect::Status>,
    /// "Copy connection link": the active link's state (never the code).
    pair: pair::Pair,
    /// The first-time bot setup guide (v0.10.8, Quest).
    guide: guide::Guide,
    /// Settings > Agent "Test connection" with the form closed: running / last answer.
    agent_ping: Option<Option<Result<connect::Ping, String>>>,
    /// Requests go to the real outbox (off in tests and snaps).
    agent_live: bool,
    /// Requests for the agent outbox (dd-link drains this; tests read it).
    agent_out: Vec<fix::Outgoing>,

    /// Snoozed matters and the Snoozed section (v0.10.0).
    snooze: snooze::State,
    /// Home list find & filter and its keyboard focus (v0.10.0).
    find: find::Find,

    // Palette
    query: String,
    results: Vec<u32>,
    palette_sel: usize,

    ai_seq: u64,
}

/// Optimistic read state wins over refreshes for this long.
const READ_LOCAL_TTL: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone)]
pub enum Message {
    // First run (owned by agentlink; see first_run.rs).
    ConnectAgent,
    Handshake(first_run::HandshakeResult),
    OpenAgent(daily_agentlink::AgentTarget),
    AgentOpened(
        daily_agentlink::AgentTarget,
        Result<daily_agentlink::AgentOpened, String>,
    ),

    Navigate(Page),
    Bus(Bus),
    Tick,
    /// Settings > Behavior.
    Behavior(behavior::Msg),
    /// Show / hide the summary box of the open Act / chat view.
    ToggleSummary,
    /// Show the whole "Latest from your agent" text / back to the excerpt.
    ToggleLatest,
    SettingsTab(settings::Tab),
    /// Settings > Appearance: switch the look (applies at once, persisted).
    SetLook(theme::Kind),
    /// Settings > Behavior: when a waiting matter counts as stalled (v0.10.10).
    StalledAfter(Option<u32>),
    /// Nudge on a stalled waiting matter's page (v0.10.10).
    Nudge(u32),
    /// "Sync now" (top bar, palette, `r`).
    SyncNow,
    /// One second passed while "Sync now" counts down (redraw only).
    Second,
    Key(keys::Press),
    Restart,
    /// Settings: "Check for updates" (v0.10.6).
    CheckUpdates,
    /// First redraw after boot (frame probe).
    Drawn,
    /// A frame while something animates (motion clock).
    Frame(Instant),
    /// Window focus changed (ambient motion pauses when unfocused).
    Focus(bool),
    /// Desktop notifications: dock badge change or a banner click (dd-gh).
    Notify(crate::notify::UiEvent),

    /// Go to the item's page and select it.
    Show(Sel),
    /// Ongoing: open a matter's detail (index into `snap.matters`).
    OpenMatter(u32),
    /// "Mark resolved": the user closes the matter (it stays closed).
    Resolve(u32),
    /// The Undo toast's Undo (or ⌘Z): put the last resolve / snooze back.
    Undo,
    CloseMatter,
    /// Ongoing detail: show/hide the Sources chips.
    ToggleSources,
    /// Ongoing: show/hide the non-actionable matters.
    ToggleQuiet,
    /// Toggle next step `.1` of matter `.0` (local + step_done/step_undone).
    StepToggle(u32, u32),
    /// Select / unselect a step for "Do selected".
    StepSelect(u32, u32),

    MailBody(String, Result<String, String>),
    /// Show / hide quoted history in the reader.
    ToggleQuoted,
    /// Open source `.1` of matter `.0` as read-only evidence.
    OpenEvidence(u32, u32),
    /// Back from evidence to the matter.
    CloseEvidence,
    /// Open a link (mail body, agent results and actions); only https opens.
    OpenLink(String),

    /// A proposal card interaction.
    Fix(fix::Msg),
    /// The Act chat on a matter (typing, send).
    Chat(chat::Msg),
    Connect(connect::Msg),
    Pair(pair::Msg),
    /// The first-time bot setup guide (v0.10.8, Quest).
    Guide(guide::Msg),
    /// "Act": open the prompt box for an item (tell the agent what to do).
    ActFor(FixSubject),
    /// A one-tap action (index) in the open matter chat (v0.10.2).
    Quick(u8),
    /// "Do it for me" on a matter (index) or one of its steps (step index).
    DoIt(u32, Option<u32>),
    /// "Open" on an Ongoing card whose request is in flight: what its
    /// Activity row opens (the matter's chat at that request, or its card).
    OpenRun(String),
    /// The pointer entered / left the Ongoing cards.
    CardsHover(bool),
    /// The activity tray (pill, rows).
    Tray(tray::Msg),
    /// Snooze: the menu, waking, the Snoozed section (v0.10.0).
    Snooze(snooze::Msg),
    /// The Options menu on cards and the matter page (v0.10.6).
    Options(options::Msg),

    /// Home list search, filter chips (v0.10.0).
    Find(find::Msg),

    PaletteOpen,
    PaletteQuery(String),
    PaletteRun(usize),
    PaletteSubmit,
    HelpOpen,
    CloseModal,

    AiMode(ai_sheet::Mode),
    AiPrompt(text_editor::Action),
    AiSuggest(usize),
    AiSubmit,
    AiStop,
    AiEvent(u64, jobs::AiEvent),
    AiCopy,
    AiCopyAction(usize),
    AiShow(usize),
}

pub fn run() -> iced::Result {
    startup::mark("ui::run");
    // Fonts + snapshot load in parallel with window and GPU setup.
    startup::prewarm();
    // Saved snoozes, read beside the snapshot (the first frame hides them).
    crate::snooze::prewarm();
    // Reduce motion: DAILY_REDUCE_MOTION=1|0 wins, else macOS setting (read off-thread).
    match std::env::var("DAILY_REDUCE_MOTION").as_deref() {
        Ok("1") => motion::set_reduced(true),
        Ok("0") => {}
        _ => {
            std::thread::spawn(|| motion::set_reduced(motion::system_reduce_motion()));
        }
    }
    let mut app = iced::application(boot, update, view)
        .title(daily_core::APP_NAME)
        .theme(|a: &App| {
            theme::set_kind(a.look);
            theme::theme()
        })
        .subscription(subscription)
        .default_font(theme::DEFAULT_FONT)
        .window_size((1280.0, 820.0))
        // MSAA only affects canvas/mesh widgets (none used); skipping it saves a pipeline at startup.
        .antialiasing(false);
    for f in theme::FONT_FILES {
        app = app.font(f);
    }
    startup::mark("iced run");
    app.run()
}

fn boot() -> (App, Task<Message>) {
    startup::mark("boot");
    // The snapshot was read on a helper thread since `main`; join it so the
    // first frame already shows cached data.
    let (snap, load_error) = match startup::take_snapshot() {
        Ok(s) => (s, None),
        Err(e) => (Snapshot::default(), Some(e)),
    };
    // Spawns threads only; they idle until the first frame.
    let handles = runtime::start();
    let mut app = App::new(snap, load_error, handles);
    // Only the display name reaches the UI; the webhook URL never does.
    app.agent_live = true;
    app.snooze.all = crate::snooze::take();
    app.tray.snoozed = app.snooze.all.keys().cloned().collect();
    crate::snooze::publish(&app.snooze.all);
    // What was set in motion before a restart is still in the tray.
    app.tray.load(crate::agent::activity(), Instant::now());
    app.adopt_sync();
    app.agent_missing = !crate::agent::configured();
    app.agent_name = Some(crate::agent::agent_name());
    app.load_guide();
    // No agent yet (a fresh install has none): ask for it, skippable.
    app.offer_onboarding();
    startup::mark("boot done");
    (app, behavior::load())
}

impl App {
    fn new(snap: Snapshot, load_error: Option<String>, handles: Handles) -> Self {
        let mut snap = snap;
        decode_snapshot(&mut snap);
        let now = Local::now();
        let derived = Derived::build(&snap, now);
        let first_run = first_run::State::new(snap.setup_complete);
        let boot_t = Instant::now();
        let mut app = Self {
            snap,
            derived,
            now,
            page: Page::Ongoing,
            first_run,
            update: UpdateState::Idle,
            load_error,
            drawn: false,
            visibility_probed: Instant::now(),
            clock: motion::Clock::new(boot_t),
            page_since: boot_t - Duration::from_secs(60),
            cards_since: boot_t,
            modal_since: boot_t,
            handles,
            shortcuts: keys::Shortcuts::default(),
            modal: None,
            closing: None,
            notice: None,
            undo: None,
            sel_mail: None,
            anim_bench: None,
            matter_open: None,
            matter_since: boot_t - Duration::from_secs(60),
            matter_back: false,
            card_layout: Vec::new(),
            card_order: Vec::new(),
            cards_hover: false,
            card_from: std::collections::HashMap::new(),
            cards_moved: boot_t - Duration::from_secs(60),
            card_rects: std::cell::RefCell::default(),
            card_from_rect: std::collections::HashMap::new(),
            card_prev: Vec::new(),
            card_leaving: Vec::new(),
            card_matters: std::collections::HashMap::new(),
            sources_open: false,
            quiet_open: false,
            chat: None,
            chat_focus: None,
            chat_scrolled: false,
            chat_rects: std::cell::RefCell::default(),
            step_overrides: std::collections::HashMap::new(),
            step_select: std::collections::HashSet::new(),
            sent_ops: std::collections::HashMap::new(),
            step_since: std::collections::HashMap::new(),
            tray: tray::Tray::default(),
            sync_now: sync_now::SyncNow::default(),
            mail_body: None,
            mail_render: None,
            show_quoted: false,
            read_local: HashMap::new(),
            evidence: None,
            settings_tab: settings::Tab::General,
            look: crate::appearance::load(),
            behavior: behavior::State::default(),
            stalled_after: waiting::load(),
            fixes: fix::Fixes::default(),
            agent_name: None,
            agent_missing: false,
            agent_status: None,
            agent_ping: None,
            pair: pair::Pair::default(),
            guide: guide::Guide::default(),
            agent_live: false,
            agent_out: Vec::new(),
            snooze: snooze::State::default(),
            find: find::Find::default(),
            query: String::new(),
            results: Vec::new(),
            palette_sel: 0,
            ai_seq: 0,
        };
        app.refresh_find();
        app
    }

    /// Start motion for what changed in this update.
    fn after_update(&mut self, page_before: Page, modal_before: bool) {
        self.note_cards(Instant::now());
        self.note_sync();
        if self.modal.is_some()
            || self
                .closing
                .as_ref()
                .is_some_and(|c| self.panel_progress(c.since) >= 0.999)
        {
            self.closing = None;
        }
        // "Activity" is the tray panel over the current page, not a page of
        // its own: one place for every request (sidebar, g y, palette).
        if self.page == Page::Activity {
            self.page = if page_before == Page::Activity {
                Page::Ongoing
            } else {
                page_before
            };
            self.close_modal();
            self.tray.prune(Instant::now());
            self.tray.seen();
            self.modal = Some(Modal::Tray);
        }
        if self.page != page_before && self.drawn {
            let t = Instant::now();
            self.page_since = t;
            self.cards_since = t;
            self.clock
                .keep_until((t + motion::dur::VIEW).max(motion::stagger_end(t, CASCADE_MAX)));
        }
        if self.modal.is_some() && !modal_before {
            let t = Instant::now();
            self.modal_since = t;
            self.clock.keep_until(t + motion::dur::PANEL);
        }
        // Ambient motion: first-run grid drift and breathing dots, the agent
        // "working" sweep while a fix is pending or running or a reply is being
        // drafted, and the pulse of agent requests still running on Home.
        self.clock.continuous = self.first_run.is_first_run()
            || self.fixes.animating()
            || self.tray.animating(Instant::now())
            || matches!(self.modal, Some(Modal::Tray));
    }

    /// Ask AppKit whether the window is on screen; unknown keeps the last
    /// answer.
    fn probe_visibility(&mut self, t: Instant) {
        self.visibility_probed = t;
        if let Some(v) = visibility() {
            self.clock.visible = v;
        }
    }

    /// Tick/untick a next step: local at once (kept across pushes), and the
    /// agent is told (step_done / step_undone, batched by the outbox).
    fn step_toggle(&mut self, mi: u32, si: u32) -> Task<Message> {
        let Some(m) = self.snap.matters.get(mi as usize) else {
            return Task::none();
        };
        if (si as usize) >= m.next_steps.len() {
            return Task::none();
        }
        let done = !ongoing::step_done(self, m, si as usize);
        let key = (m.id.clone(), m.next_steps[si as usize].id.clone());
        self.step_overrides.insert(key.clone(), done);
        let t = Instant::now();
        self.step_since.insert(key.clone(), t);
        self.clock
            .keep_until(t + motion::dur::STRIKE + motion::dur::CHECK);
        if self.agent_live {
            match crate::agent::tick_step(&key.0, &key.1, done) {
                // Ticking the last open step may have closed the matter:
                // show it as the store has it now, not at the next push.
                Ok(()) => {
                    if let Some(m) = crate::agent::matter(&key.0) {
                        self.show_matter(m);
                    }
                }
                Err(e) => {
                    log::warn!("agent outbox: {e}");
                    self.notice = Some("Could not queue the request for your agent");
                }
            }
        }
        Task::none()
    }

    /// A matter re-read from the store (after a tick or a close): replace
    /// it in place so the window shows its state at once.
    fn show_matter(&mut self, m: daily_core::matters::Matter) {
        if let Some(slot) = self.snap.matters.iter_mut().find(|x| x.id == m.id) {
            *slot = m;
            self.rebuild();
        }
    }

    /// "Mark resolved" on matter `mi`: closed by the user, and it stays
    /// closed across agent pushes until the agent reopens it.
    fn mark_resolved(&mut self, mi: u32) {
        let Some(m) = self.snap.matters.get(mi as usize) else {
            return;
        };
        if m.state == daily_core::matters::MatterState::Done {
            return;
        }
        let before = undo::Undone::Resolve {
            state: m.state,
            updated_at: m.updated_at,
        };
        let id = m.id.clone();
        let shown = if self.agent_live {
            match crate::agent::close_matter(&m.id) {
                Ok(m) => m,
                Err(e) => {
                    log::warn!("close matter: {e}");
                    self.notice = Some("Could not mark it resolved");
                    return;
                }
            }
        } else {
            // Demo / tests: no store; show it closed the same way.
            let mut m = m.clone();
            m.state = daily_core::matters::MatterState::Done;
            Some(m)
        };
        if let Some(m) = shown {
            self.show_matter(m);
        }
        let open = self.matter_open.clone();
        self.offer_undo(&id, before, open);
    }

    /// A push changed the Ongoing cards: remember where each one was so the
    /// cards glide to their new places and new ones fade in.
    fn note_cards(&mut self, t: Instant) {
        self.settle_order();
        let now: Vec<String> = ongoing::split(self)
            .0
            .iter()
            .map(|&i| self.snap.matters[i as usize].id.clone())
            .collect();
        if now == self.card_layout {
            return;
        }
        if !self.card_layout.is_empty() && self.drawn {
            self.card_from = now
                .iter()
                .map(|id| (id.clone(), self.card_layout.iter().position(|x| x == id)))
                .collect();
            self.card_from_rect = self.card_rects.borrow().clone();
            self.card_leaving = self
                .card_layout
                .iter()
                .filter(|id| !now.contains(id))
                .filter_map(|id| {
                    let live = self.snap.matters.iter().find(|m| &m.id == id);
                    live.or_else(|| self.card_matters.get(id)).cloned()
                })
                .collect();
            self.card_prev = std::mem::take(&mut self.card_layout);
            self.cards_moved = t;
            self.clock
                .keep_until(t + self.exit_delay() + motion::dur::REORDER + motion::dur::ENTER);
        }
        self.card_matters = self
            .snap
            .matters
            .iter()
            .filter(|m| now.contains(&m.id))
            .map(|m| (m.id.clone(), m.clone()))
            .collect();
        self.card_layout = now;
    }

    /// The Ongoing order (v0.8.1): the agent's priority, ties by id. Held
    /// while the pointer is over the cards or a panel is open: cards that
    /// left drop out, new ones go last, and the full order applies once
    /// the pointer has left and the panel is closed.
    fn settle_order(&mut self) {
        let want: Vec<String> = ongoing::split_fresh(self)
            .0
            .iter()
            .map(|&i| self.snap.matters[i as usize].id.clone())
            .collect();
        if (self.cards_hover || self.modal.is_some()) && !self.card_order.is_empty() {
            let mut held: Vec<String> = self
                .card_order
                .iter()
                .filter(|id| want.contains(id))
                .cloned()
                .collect();
            for id in want {
                if !held.contains(&id) {
                    held.push(id);
                }
            }
            self.card_order = held;
        } else {
            self.card_order = want;
        }
    }

    /// Cards that left fade out for this long before the rest move (none
    /// under Reduce motion).
    fn exit_delay(&self) -> Duration {
        if self.card_leaving.is_empty() || motion::reduced() {
            Duration::ZERO
        } else {
            motion::dur::EXIT
        }
    }

    /// While cards are leaving: their fade-out progress (the list is still
    /// drawn in the old order). `None` once they are gone.
    fn card_exit(&self) -> Option<f32> {
        let d = self.exit_delay();
        if d.is_zero() || self.clock.now >= self.cards_moved + d {
            return None;
        }
        Some(
            motion::Tween::new(self.cards_moved, d, motion::ease::out_cubic)
                .fade()
                .at(self.clock.now),
        )
    }

    /// Record where card `id` is drawn now.
    fn note_rect(&self, id: &str, r: iced::Rectangle) {
        let mut rects = self.card_rects.borrow_mut();
        if rects.get(id) != Some(&r) {
            rects.insert(id.to_owned(), r);
        }
    }

    /// How card `id` is drawn while the cards rearrange: progress and where
    /// it was (measured, else its old index). `None` = at rest.
    fn card_move(&self, id: &str) -> Option<(f32, CardFrom)> {
        let t = motion::Tween::new(
            self.cards_moved,
            motion::dur::REORDER,
            motion::ease::out_cubic,
        )
        .delay(self.exit_delay());
        let p = t.at(self.clock.now);
        let enter_end =
            self.cards_moved + self.exit_delay() + motion::dur::REORDER / 2 + motion::dur::ENTER;
        if t.done(self.clock.now) && (self.clock.now >= enter_end || motion::reduced()) {
            return None;
        }
        let from = match (self.card_from_rect.get(id), self.card_from.get(id)) {
            (_, None) => return None,
            // New cards wait until the others have mostly arrived (their
            // fade would cover a card gliding under them).
            (_, Some(None)) => {
                let e = motion::Tween::new(
                    self.cards_moved,
                    motion::dur::ENTER,
                    motion::ease::out_cubic,
                )
                .delay(self.exit_delay() + motion::dur::REORDER / 2);
                return Some((e.at(self.clock.now), CardFrom::New));
            }
            (Some(r), Some(Some(_))) => CardFrom::Rect(*r),
            (None, Some(Some(i))) => CardFrom::Index(*i),
        };
        Some((p, from))
    }

    /// Matter detail opens (slides in from the right) or closes (the list
    /// slides back from the left).
    fn start_matter_slide(&mut self, back: bool) {
        let t = Instant::now();
        self.matter_since = t;
        self.matter_back = back;
        self.clock.keep_until(t + motion::dur::VIEW);
    }

    /// Progress of the matter detail slide.
    fn matter_progress(&self) -> f32 {
        motion::Tween::new(
            self.matter_since,
            motion::dur::VIEW,
            motion::ease::out_cubic,
        )
        .at(self.clock.now)
    }

    /// Progress of a step's tick (the strike drawing, the colour change):
    /// 1 when it was not toggled here recently.
    fn step_progress(&self, matter: &str, step: &str) -> f32 {
        let Some(&t) = self.step_since.get(&(matter.to_owned(), step.to_owned())) else {
            return 1.0;
        };
        motion::Tween::new(t, motion::dur::STRIKE, motion::ease::out_cubic).at(self.clock.now)
    }

    /// Index of the matter open in the Ongoing detail, if it still exists.
    fn open_matter(&self) -> Option<u32> {
        let id = self.matter_open.as_deref()?;
        self.snap
            .matters
            .iter()
            .position(|m| m.id == id)
            .map(|i| i as u32)
    }

    /// Progress of the page's view transition.
    fn view_progress(&self) -> f32 {
        motion::Tween::new(self.page_since, motion::dur::VIEW, motion::ease::out_cubic)
            .at(self.clock.now)
    }

    /// Progress of card `i`'s entrance on the current page.
    #[allow(dead_code)] // used by pages as they adopt the cascade
    fn card_progress(&self, i: usize) -> f32 {
        motion::stagger(self.cards_since, i, self.clock.now)
    }

    fn rebuild(&mut self) {
        decode_snapshot(&mut self.snap);
        self.apply_read_local();
        // New data or a clock tick: wake due snoozes (they come back as new
        // cards), forget those of gone or done matters.
        self.sweep_snoozes();
        self.derived = Derived::build(&self.snap, self.now);
        self.refresh_find();
    }

    /// Re-apply the user's own read/unread choices over (possibly stale)
    /// refreshed mail, dropping expired ones.
    fn apply_read_local(&mut self) {
        if self.read_local.is_empty() {
            return;
        }
        let now = Instant::now();
        self.read_local
            .retain(|_, (_, at)| now.saturating_duration_since(*at) < READ_LOCAL_TTL);
        for m in &mut self.snap.mail {
            if let Some(&(read, _)) = self.read_local.get(&m.id) {
                m.unread = !read;
            }
        }
    }

    /// Set a mail's read state now and queue the matching request for the agent.
    fn set_read(&mut self, id: &str, read: bool) {
        let Some(m) = self.snap.mail.iter_mut().find(|m| m.id == id) else {
            return;
        };
        if m.unread != read {
            return;
        }
        m.unread = !read;
        self.read_local
            .insert(id.to_owned(), (read, Instant::now()));
        let ids = vec![id.to_owned()];
        // A failed queue (store unavailable) keeps the local state; the
        // next open/mark tries again.
        let _ = crate::agent_req::request(if read {
            crate::agent_req::Req::MarkRead(ids)
        } else {
            crate::agent_req::Req::MarkUnread(ids)
        });
        self.rebuild();
    }

    /// Show a matter's source as evidence; a mail loads its body (read-only
    /// view; opening it counts as reading it).
    fn open_evidence(&mut self, mi: u32, si: u32) -> Task<Message> {
        let Some(m) = self.snap.matters.get(mi as usize) else {
            return Task::none();
        };
        let Some(r) = sources::refs_of(&m.sources).into_iter().nth(si as usize) else {
            return Task::none();
        };
        self.matter_open = Some(m.id.clone());
        self.evidence = Some((m.id.clone(), si as usize));
        self.page = Page::Ongoing;
        match pages::evidence::resolve(self, &r) {
            Some(pages::evidence::Item::Mail(i)) => {
                // Load the body even when this mail was open before.
                self.sel_mail = None;
                self.select(Sel::Mail(i as u32))
            }
            _ => Task::none(),
        }
    }

    /// The activity tray panel is open.
    pub fn tray_open(&self) -> bool {
        matches!(self.modal, Some(Modal::Tray))
    }

    fn item_ref(&self, s: Sel) -> Option<ItemRef> {
        Some(match s {
            Sel::Mail(i) => ItemRef::Mail(self.snap.mail.get(i as usize)?.id.clone()),
            Sel::Event(i) => ItemRef::Event(self.snap.events.get(i as usize)?.id.clone()),
            Sel::Pr(i) => ItemRef::PullRequest(self.snap.pull_requests.get(i as usize)?.id.clone()),
            Sel::Issue(i) => ItemRef::Issue(self.snap.issues.get(i as usize)?.id.clone()),
        })
    }

    fn resolve(&self, r: &ItemRef) -> Option<Sel> {
        fn pos<T>(v: &[T], id: &str, key: impl Fn(&T) -> &str) -> Option<u32> {
            v.iter().position(|x| key(x) == id).map(|i| i as u32)
        }
        let s = &self.snap;
        Some(match r {
            ItemRef::Mail(id) => Sel::Mail(pos(&s.mail, id, |x| &x.id)?),
            ItemRef::Event(id) => Sel::Event(pos(&s.events, id, |x| &x.id)?),
            ItemRef::PullRequest(id) => Sel::Pr(pos(&s.pull_requests, id, |x| &x.id)?),
            ItemRef::Issue(id) => Sel::Issue(pos(&s.issues, id, |x| &x.id)?),
        })
    }

    fn url(&self, s: Sel) -> Option<&str> {
        match s {
            Sel::Pr(i) => self
                .snap
                .pull_requests
                .get(i as usize)
                .map(|p| p.url.as_str()),
            Sel::Issue(i) => self.snap.issues.get(i as usize).map(|p| p.url.as_str()),
            _ => None,
        }
    }

    /// The open evidence item, if it is one the agent can act on.
    fn current_sel(&self) -> Option<Sel> {
        let (_, r) = pages::evidence::open(self)?;
        use pages::evidence::Item;
        match pages::evidence::resolve(self, &r)? {
            Item::Mail(i) => Some(Sel::Mail(i as u32)),
            Item::Event(i) => Some(Sel::Event(i as u32)),
            // Generic items are read-only evidence, not AI subjects.
            Item::Generic(_) => None,
        }
    }

    fn select(&mut self, s: Sel) -> Task<Message> {
        match s {
            Sel::Mail(i) => {
                let Some(m) = self.snap.mail.get(i as usize) else {
                    return Task::none();
                };
                if self.sel_mail.as_deref() == Some(m.id.as_str()) {
                    return Task::none();
                }
                let id = m.id.clone();
                self.sel_mail = Some(id.clone());
                // Opening a mail reads it: instantly here, queued for the agent.
                self.set_read(&id, true);
                self.mail_body = None;
                self.mail_render = None;
                self.show_quoted = false;
                Task::perform(jobs::mail_body(id.clone()), move |r| {
                    Message::MailBody(id.clone(), r)
                })
            }
            Sel::Event(_) | Sel::Pr(_) | Sel::Issue(_) => Task::none(),
        }
    }

    fn open_palette(&mut self) -> Task<Message> {
        self.modal = Some(Modal::Palette);
        self.query.clear();
        self.results = self.derived.search("");
        self.palette_sel = 0;
        operation::focus(palette::INPUT_ID)
    }

    fn open_ai(&mut self, s: Option<Sel>) -> Task<Message> {
        self.close_modal();
        self.refresh_agent();
        let sheet = ai_sheet::Sheet::new(self, s);
        self.modal = Some(Modal::Ai(Box::new(sheet)));
        operation::focus(ai_sheet::PROMPT_ID)
    }

    /// Re-read the agent config (agent.json may appear while Daily runs).
    fn refresh_agent(&mut self) {
        if self.agent_live {
            self.agent_missing = !crate::agent::configured();
            self.agent_name = Some(crate::agent::agent_name());
        }
    }

    /// Hand a request to the agent outbox. Returns the outbox's request id
    /// (the local one when the outbox is unavailable, e.g. in tests, where
    /// requests stay in `agent_out`).
    fn send(&mut self, out: fix::Outgoing) -> String {
        // The same approve still in flight: never a second request.
        let op = Self::op_key(&out);
        if let Some(id) = op.as_ref().and_then(|k| self.sent_ops.get(k))
            && self
                .tray
                .list
                .iter()
                .any(|e| &e.request_id == id && e.shown().live())
        {
            return id.clone();
        }
        let id = self.dispatch(out);
        if let Some(k) = op {
            self.sent_ops.insert(k, id.clone());
        }
        id
    }

    /// The dedupe key of an approve: (the card's request or the matter, action).
    fn op_key(out: &fix::Outgoing) -> Option<(String, String)> {
        match out {
            fix::Outgoing::Approve {
                request_id,
                action_id,
                ..
            } => Some((request_id.clone(), action_id.clone())),
            fix::Outgoing::ApproveMatter {
                matter_id,
                action_id,
                ..
            } => Some((matter_id.clone(), action_id.clone())),
            _ => None,
        }
    }

    fn dispatch(&mut self, out: fix::Outgoing) -> String {
        let local = out.request_id().to_owned();
        let (kind, title, opens) = self.tray_entry(&out);
        let matter = self.matter_of(&out);
        if self.agent_live {
            match crate::agent::request(out.to_request()) {
                Ok(id) => {
                    self.tray.record(id.clone(), kind, title, opens);
                    self.tray.set_matter(&id, matter);
                    return id;
                }
                Err(e) => {
                    log::warn!("agent outbox: {e}");
                    self.notice = Some("Could not queue the request for your agent");
                }
            }
        }
        // Approve/dismiss carry the card's id; their own row needs its own.
        let row_id = if matches!(
            out,
            fix::Outgoing::Approve { .. } | fix::Outgoing::Dismiss { .. }
        ) {
            self.fixes.next_id()
        } else {
            local.clone()
        };
        self.agent_out.push(out);
        self.tray.record(row_id.clone(), kind, title, opens);
        self.tray.set_matter(&row_id, matter);
        row_id
    }

    /// "Run Fix again" / "Try again" on card `fi`: re-send its ORIGINAL
    /// request (dd-link's `retry` re-sends the stored body and links old ->
    /// new); the card waits for the new proposal.
    fn rerun_card(&mut self, fi: usize) {
        let Some(old) = self.fixes.list.get(fi).map(|f| f.request_id.clone()) else {
            return;
        };
        let Some(out) = self.fixes.rerun(fi, Instant::now()) else {
            return;
        };
        let local = out.request_id().to_owned();
        let stored = self.agent_live && !old.starts_with("local-");
        let id = match stored.then(|| crate::agent::retry(&old)) {
            Some(Ok(id)) => {
                let (kind, title, opens) = self.tray_entry(&out);
                let matter = self.matter_of(&out);
                self.tray.record(id.clone(), kind, title, opens);
                self.tray.set_matter(&id, matter);
                id
            }
            Some(Err(e)) => {
                log::warn!("agent retry: {e}");
                self.send(out)
            }
            None => self.send(out),
        };
        self.fixes.rekey(&local, &id);
        if let Some(Modal::Ai(sheet)) = &mut self.modal {
            sheet.fix = Some(fi);
        }
    }

    /// The tray's human title and what its row reopens, for a request.
    fn tray_entry(&self, out: &fix::Outgoing) -> (daily_core::AgentKind, String, tray::Opens) {
        use daily_core::AgentKind as K;
        let card = |id: &str| self.fixes.list.iter().position(|f| f.request_id == id);
        let card_title = |id: &str| card(id).map(|i| self.fixes.list[i].title.clone());
        let opens = |id: &str| card(id).map_or(tray::Opens::Inline, tray::Opens::Card);
        match out {
            fix::Outgoing::Fix { request_id, .. } => (
                K::Fix,
                tray::title(K::Fix, card_title(request_id).as_deref(), None),
                opens(request_id),
            ),
            fix::Outgoing::Act {
                request_id, prompt, ..
            } => (
                K::Act,
                tray::title(K::Act, card_title(request_id).as_deref(), Some(prompt)),
                opens(request_id),
            ),
            fix::Outgoing::DoIt { request_id, .. } => {
                let t = match card(request_id).map(|i| &self.fixes.list[i]) {
                    Some(f) => match &f.prompt {
                        Some(step) => format!("Do it for me: {step}"),
                        None => format!("Do it for me: {}", f.title),
                    },
                    None => "Do it for me".to_owned(),
                };
                (K::DoIt, t, opens(request_id))
            }
            fix::Outgoing::Ask { prompt, .. } => {
                let about = match &self.modal {
                    Some(Modal::Ai(sheet)) => sheet.focus_title(),
                    _ => None,
                };
                let t = match about {
                    Some(a) => format!("{}: {a}", tray::title(K::Ask, None, Some(prompt))),
                    None => tray::title(K::Ask, None, Some(prompt)),
                };
                (K::Ask, t, tray::Opens::Inline)
            }
            fix::Outgoing::Approve {
                request_id,
                action_id,
                ..
            } => {
                let action = card(request_id).and_then(|i| match &self.fixes.list[i].state {
                    fix::State::Proposal { actions, .. } => actions
                        .iter()
                        .find(|a| &a.action_id == action_id)
                        .map(|a| a.title.clone()),
                    _ => None,
                });
                (
                    K::Approve,
                    tray::title(K::Approve, action.as_deref(), None),
                    opens(request_id),
                )
            }
            fix::Outgoing::Dismiss { request_id, .. } => (
                K::Dismiss,
                tray::title(K::Dismiss, card_title(request_id).as_deref(), None),
                opens(request_id),
            ),
            fix::Outgoing::AskChanges {
                request_id,
                instruction,
                ..
            } => (
                K::Act,
                tray::title(
                    K::Act,
                    card_title(request_id).as_deref(),
                    Some(&format!("{}: {instruction}", crate::revise::ASKED)),
                ),
                opens(request_id),
            ),
            fix::Outgoing::ApproveMatter {
                matter_id,
                action_id,
                ..
            }
            | fix::Outgoing::DismissMatter {
                matter_id,
                action_id,
                ..
            } => {
                let k = if matches!(out, fix::Outgoing::ApproveMatter { .. }) {
                    K::Approve
                } else {
                    K::Dismiss
                };
                let label = self
                    .snap
                    .matters
                    .iter()
                    .find(|m| &m.id == matter_id)
                    .and_then(|m| m.actions.iter().find(|a| &a.action_id == action_id))
                    .map(|a| a.label.clone());
                (
                    k,
                    tray::title(k, label.as_deref(), None),
                    tray::Opens::Inline,
                )
            }
        }
    }

    /// Approve / dismiss action `ai` of matter `mi` (its card in the matter
    /// detail or the chat panel).
    fn matter_action(&mut self, mi: u32, ai: usize, approve: bool, comment: Option<String>) {
        let Some(m) = self.snap.matters.get(mi as usize) else {
            return;
        };
        let Some(a) = m.actions.get(ai) else {
            return;
        };
        let (id, a) = (m.id.clone(), a.clone());
        let out = if approve {
            self.fixes.approve_matter(mi, ai, &id, &a, Instant::now())
        } else {
            self.fixes.dismiss_matter(&id, &a, comment)
        };
        if let Some(out) = out {
            self.send(out);
            self.sync_tray_cards();
        }
    }

    /// "Ask for changes" sent on a matter action: supersede it and ask the
    /// agent for a revision (nothing while the instruction is empty).
    fn ask_changes_matter(&mut self) {
        let Some((fix::Slot::Matter(mi, ai), c)) = &self.fixes.revising else {
            return;
        };
        let Some(instruction) = crate::revise::instruction(&c.text()) else {
            return;
        };
        let (mi, ai) = (*mi, *ai);
        let Some((target, title)) = self.fix_target(FixSubject::Matter(mi)) else {
            return;
        };
        let Some(a) = self
            .snap
            .matters
            .get(mi as usize)
            .and_then(|m| m.actions.get(ai))
            .cloned()
        else {
            return;
        };
        let out = self
            .fixes
            .ask_changes_matter(target, title, &a, instruction, Instant::now());
        if let Some(out) = out {
            let local = out.request_id().to_owned();
            let id = self.send(out);
            self.fixes.rekey(&local, &id);
            self.sync_tray_cards();
        }
    }

    /// Send a fix request and show its card in the AI panel (snaps and
    /// tests: the item Fix button went with the raw item pages).
    #[cfg(test)]
    pub(crate) fn fix_for(&mut self, subj: FixSubject) -> Task<Message> {
        let Some((target, title)) = self.fix_target(subj) else {
            return Task::none();
        };
        if let Some(out) = self.fixes.start(target.clone(), title, Instant::now()) {
            let local = out.request_id().to_owned();
            let id = self.send(out);
            self.fixes.rekey(&local, &id);
        }
        let sel = match subj {
            FixSubject::Item(s) => Some(s),
            FixSubject::Matter(_) => None,
        };
        self.close_modal();
        self.refresh_agent();
        let mut sheet = ai_sheet::Sheet::new(self, sel);
        sheet.fix = self.fixes.list.iter().rposition(|f| f.target == target);
        self.modal = Some(Modal::Ai(Box::new(sheet)));
        Task::none()
    }

    /// The wire target and a title for a Fix subject.
    fn fix_target(&self, subj: FixSubject) -> Option<(fix::Target, String)> {
        use fix::{Kind, Target};
        let dec = |s: &str| daily_core::text::decode_entities(s).into_owned();
        Some(match subj {
            FixSubject::Item(Sel::Mail(i)) => {
                let m = self.snap.mail.get(i as usize)?;
                (
                    Target {
                        kind: Kind::Mail,
                        id: m.id.to_string(),
                    },
                    dec(&m.subject),
                )
            }
            FixSubject::Item(Sel::Event(i)) => {
                let e = self.snap.events.get(i as usize)?;
                (
                    Target {
                        kind: Kind::Event,
                        id: e.id.to_string(),
                    },
                    dec(&e.title),
                )
            }
            FixSubject::Item(Sel::Pr(i)) => {
                let p = self.snap.pull_requests.get(i as usize)?;
                (
                    Target {
                        kind: Kind::Pr,
                        id: format!("{}#{}", p.repo, p.number),
                    },
                    dec(&p.title),
                )
            }
            FixSubject::Item(Sel::Issue(i)) => {
                let x = self.snap.issues.get(i as usize)?;
                (
                    Target {
                        kind: Kind::Issue,
                        id: format!("{}#{}", x.repo, x.number),
                    },
                    dec(&x.title),
                )
            }
            FixSubject::Matter(i) => {
                let m = self.snap.matters.get(i as usize)?;
                (
                    Target {
                        kind: Kind::Matter,
                        id: m.id.clone(),
                    },
                    dec(&m.title),
                )
            }
        })
    }

    /// Refresh the tray from the persisted activity list (live app only).
    fn reload_tray(&mut self) {
        if self.agent_live {
            self.tray.load(crate::agent::activity(), Instant::now());
            self.adopt_sync();
            self.catch_up_cards();
        }
    }

    /// A card still waiting whose request the activity list shows finished
    /// (its result reached the store without an event here): apply the
    /// stored result, so the open drawer never stays on "working" (v0.10.5).
    fn catch_up_cards(&mut self) {
        let finished: Vec<String> = self
            .fixes
            .list
            .iter()
            .filter(|f| matches!(f.state, fix::State::Pending))
            .filter(|f| {
                self.tray
                    .list
                    .iter()
                    .any(|e| e.request_id == f.request_id && !e.shown().live())
            })
            .map(|f| f.request_id.clone())
            .collect();
        for id in finished {
            self.apply_stored(&id);
        }
        if let Some(c) = &mut self.chat {
            c.history = chat::history(&c.matter_id);
        }
    }

    /// Sync now: running -> finished (not failed) shows a check on the button.
    fn note_sync(&mut self) {
        let now = Instant::now();
        let gate = self.sync_gate(now);
        let running = gate == sync_now::Gate::Running;
        if self.sync_now.was_running
            && !running
            && !matches!(gate, sync_now::Gate::Failed | sync_now::Gate::TimedOut)
        {
            self.sync_now.finished = Some(now);
            self.clock.keep_until(now + motion::dur::DONE_HOLD);
        }
        self.sync_now.was_running = running;
    }

    /// The error of the last Sync now, if it failed.
    fn sync_error(&self) -> Option<&str> {
        let id = self.sync_now.request_id.as_deref()?;
        let e = self.tray.list.iter().find(|e| e.request_id == id)?;
        (e.state == tray::State::Failed)
            .then_some(e.summary.as_deref())
            .flatten()
    }

    /// After a restart (or a sync from another window): follow the newest
    /// "Sync now" request in the activity list.
    fn adopt_sync(&mut self) {
        let Some(e) = self
            .tray
            .list
            .iter()
            .filter(|e| e.kind == daily_core::AgentKind::Sync)
            .max_by_key(|e| e.created_at)
        else {
            return;
        };
        let newer = self
            .sync_now
            .started
            .is_none_or(|t| e.since > t + Duration::from_secs(1));
        if self.sync_now.request_id.as_deref() != Some(e.request_id.as_str()) && newer {
            self.sync_now.request_id = Some(e.request_id.clone());
            self.sync_now.started = Some(e.since);
        }
    }

    fn tray_msg(&mut self, m: tray::Msg) -> Task<Message> {
        match m {
            tray::Msg::Open => {
                self.close_modal();
                self.reload_tray();
                self.tray.prune(Instant::now());
                self.tray.seen();
                if self.agent_live
                    && let Err(e) = crate::agent::mark_seen(None)
                {
                    log::warn!("activity: {e}");
                }
                self.modal = Some(Modal::Tray);
            }
            tray::Msg::Row(i) => return self.open_row(i),
            tray::Msg::Hover(h) => self.tray.hover = h,
            tray::Msg::Menu(i) => {
                self.tray.menu = (self.tray.menu != Some(i)).then_some(i);
                self.tray.focus = Some(i);
            }
            tray::Msg::Dismiss(i) => self.dismiss_row(i),
            tray::Msg::ClearFinished => {
                self.tray.clear_finished();
                // Persisted (and the badge recounted) by dd-link's store.
                if self.agent_live
                    && let Err(e) = crate::agent::clear_finished()
                {
                    log::warn!("activity: {e}");
                    self.notice = Some("Could not clear finished requests");
                }
            }
            // "Run Fix again" from the tray: re-send, then show the card.
            tray::Msg::Rerun(fi) => {
                self.rerun_card(fi);
                self.sync_tray_cards();
                let task = Task::none();
                let mut sheet = ai_sheet::Sheet::new(self, None);
                sheet.fix = Some(fi);
                self.modal = Some(Modal::Ai(Box::new(sheet)));
                return task;
            }
            tray::Msg::RetryRow(i) => {
                let Some(id) = self.tray.list.get(i).map(|e| e.request_id.clone()) else {
                    return Task::none();
                };
                if self.agent_live {
                    match crate::agent::retry(&id) {
                        Ok(new) => {
                            if let Some(e) = self.tray.list.get_mut(i) {
                                e.retried_as = Some(new);
                            }
                            self.reload_tray();
                        }
                        Err(e) => {
                            log::warn!("agent retry: {e}");
                            self.notice = Some("Could not run the request again");
                        }
                    }
                }
            }
            tray::Msg::Link(i) => {
                if let Some(l) = self.tray.list.get(i).and_then(|e| e.link.as_deref()) {
                    jobs::open_url(l);
                }
            }
        }
        Task::none()
    }

    /// Fix/Act cards whose proposal waits for the user show as "Needs you";
    /// once every action is handled they move on.
    /// Open what Activity row `i` is about:
    /// - a request on a matter (Act, Do it for me, Ask, Fix, or an
    ///   approve/dismiss of one): the matter's Act chat at that request;
    /// - a request on an item: its card (rebuilt from the stored result
    ///   after a restart);
    /// - Sync now: Settings (sources and their sync state);
    /// - anything else (a question with its answer inline): the row expands.
    fn open_row(&mut self, i: usize) -> Task<Message> {
        use daily_core::AgentKind as K;
        let Some(e) = self.tray.list.get(i).cloned() else {
            return Task::none();
        };
        self.tray.menu = None;
        self.tray.focus = Some(i);
        // dd-link's activity list says what the row opens.
        use daily_core::matters::RowTarget as T;
        match e.target.clone() {
            Some(T::SyncHealth) => {
                self.close_modal();
                self.page = Page::Settings;
                return Task::none();
            }
            Some(T::MatterChat {
                matter_id,
                request_id,
            }) => {
                let at = request_id.unwrap_or_else(|| e.request_id.clone());
                self.open_chat_at(matter_id, at, &e.title);
                return Task::none();
            }
            Some(T::Item { item, request_id }) => {
                let fi = match self
                    .fixes
                    .list
                    .iter()
                    .position(|f| f.request_id == request_id)
                {
                    Some(fi) => fi,
                    None => {
                        let label = match e.kind {
                            K::Act => "ACT",
                            K::DoIt => "DO IT FOR ME",
                            _ => "FIX",
                        };
                        let fi = self.fixes.adopt(
                            request_id.clone(),
                            item,
                            e.title.clone(),
                            label,
                            None,
                            Instant::now(),
                        );
                        self.apply_stored(&request_id);
                        fi
                    }
                };
                self.open_card(fi);
                return Task::none();
            }
            Some(T::Request { request_id }) => {
                if let Some(fi) = self
                    .fixes
                    .list
                    .iter()
                    .position(|f| f.request_id == request_id)
                {
                    self.open_card(fi);
                } else {
                    self.tray.expanded = (self.tray.expanded != Some(i)).then_some(i);
                }
                return Task::none();
            }
            None => {}
        }
        // A row this session recorded before the list knew it.
        if e.kind == K::Sync {
            self.close_modal();
            self.page = Page::Settings;
            return Task::none();
        }
        // An approve/dismiss row stands for the request it answered.
        let origin = matches!(e.kind, K::Approve | K::Dismiss)
            .then(|| self.fixes.origin_of(&e.request_id).map(str::to_owned))
            .flatten()
            .unwrap_or_else(|| e.request_id.clone());
        let card = match e.opens {
            tray::Opens::Card(fi) if fi < self.fixes.list.len() => Some(fi),
            _ => self.fixes.list.iter().position(|f| f.request_id == origin),
        };
        let matter = e.matter_id.clone().or_else(|| {
            let f = &self.fixes.list[card?];
            (f.target.kind == fix::Kind::Matter).then(|| f.target.id.clone())
        });
        if let Some(m) = matter {
            self.open_chat_at(m, origin, &e.title);
            return Task::none();
        }
        let card = card.or_else(|| {
            let item = e.item.clone()?;
            let label = match e.kind {
                K::Act => "ACT",
                K::DoIt => "DO IT FOR ME",
                _ => "FIX",
            };
            let fi = self.fixes.adopt(
                origin.clone(),
                item,
                e.title.clone(),
                label,
                None,
                Instant::now(),
            );
            self.apply_stored(&origin);
            Some(fi)
        });
        if let Some(fi) = card {
            self.open_card(fi);
            return Task::none();
        }
        self.tray.expanded = (self.tray.expanded != Some(i)).then_some(i);
        Task::none()
    }

    /// The Act chat of matter `m`, scrolled to (and outlining) request `at`.
    fn open_chat_at(&mut self, m: String, at: String, fallback_title: &str) {
        let title = self
            .snap
            .matters
            .iter()
            .find(|x| x.id == m)
            .map_or_else(|| fallback_title.to_owned(), |x| x.title.clone());
        self.close_modal();
        self.refresh_agent();
        self.chat = Some(chat::Chat::open(m, title));
        let sheet = ai_sheet::Sheet::new(self, None);
        self.modal = Some(Modal::Ai(Box::new(sheet)));
        self.chat_rects.borrow_mut().clear();
        self.chat_focus = Some(at);
        self.chat_scrolled = false;
        self.clock
            .keep_until(Instant::now() + Duration::from_millis(600));
    }

    /// What matter `matter_id`'s Ongoing card shows about the requests on
    /// it (v0.8.1), from Nod's OWN Activity rows (recorded when the request
    /// is enqueued, with the matter it touches), for every kind that works
    /// on a matter: act, ask, fix, do_it, approve.
    ///
    /// Working from enqueue until a terminal result for that request (done,
    /// ok, failed, error, needs_you) or [`RUN_TIMEOUT`]; an agent `running`
    /// is never needed. Otherwise the latest finished one, while its row is
    /// listed.
    pub(crate) fn matter_run(&self, matter_id: &str) -> Option<MatterRun> {
        use daily_core::AgentKind as K;
        let now = chrono::Utc::now();
        let timeout = chrono::Duration::from_std(RUN_TIMEOUT).unwrap_or_default();
        let rows = self.tray.list.iter().filter(|e| {
            e.matter_id.as_deref() == Some(matter_id)
                && matches!(e.kind, K::Act | K::Ask | K::DoIt | K::Fix | K::Approve)
        });
        let mut working: Option<&tray::Entry> = None;
        let mut finished: Option<&tray::Entry> = None;
        for e in rows {
            let slot = if e.shown().live() {
                if now - e.created_at > timeout {
                    continue;
                }
                &mut working
            } else {
                &mut finished
            };
            if slot.is_none_or(|x| e.created_at > x.created_at) {
                *slot = Some(e);
            }
        }
        let (e, phase) = match (working, finished) {
            (Some(e), _) => (e, RunPhase::Working),
            (None, Some(e)) => (
                e,
                match e.shown() {
                    tray::State::NeedsYou => RunPhase::NeedsYou,
                    tray::State::Failed => RunPhase::Failed,
                    _ => RunPhase::Done,
                },
            ),
            (None, None) => return None,
        };
        Some(MatterRun {
            request_id: e.request_id.clone(),
            phase,
            since: e.since,
            detail: e.summary.clone().filter(|_| phase != RunPhase::Working),
            proposal: daily_core::extra_proposal(e.summary.as_deref(), e.proposal.as_deref())
                .filter(|_| phase != RunPhase::Working)
                .map(str::to_owned),
        })
    }

    /// The matter a request works on (v0.8.1): its item when that is a
    /// matter, the matter of a do_it / matter action, the card an approve or
    /// dismiss answers, the chat an ask is sent from.
    fn matter_of(&self, out: &fix::Outgoing) -> Option<String> {
        use fix::Outgoing as O;
        let of_card = |rid: &str| {
            let f = self.fixes.list.iter().find(|f| f.request_id == rid)?;
            if f.target.kind == fix::Kind::Matter {
                return Some(f.target.id.clone());
            }
            self.tray
                .list
                .iter()
                .find(|e| e.request_id == rid)
                .and_then(|e| e.matter_id.clone())
        };
        match out {
            O::Fix { target, .. } | O::Act { target, .. } | O::AskChanges { target, .. } => {
                (target.kind == fix::Kind::Matter).then(|| target.id.clone())
            }
            O::DoIt { matter, .. } => Some(matter.id.clone()),
            O::ApproveMatter { matter_id, .. } | O::DismissMatter { matter_id, .. } => {
                Some(matter_id.clone())
            }
            O::Approve { request_id, .. } | O::Dismiss { request_id, .. } => of_card(request_id),
            O::Ask { item, .. } => match item {
                Some(t) if t.kind == fix::Kind::Matter => Some(t.id.clone()),
                Some(_) => None,
                None => self.chat.as_ref().map(|c| c.matter_id.clone()),
            },
        }
    }

    /// Card `fi` in the AI panel.
    fn open_card(&mut self, fi: usize) {
        self.close_modal();
        let mut sheet = ai_sheet::Sheet::new(self, None);
        sheet.fix = Some(fi);
        self.modal = Some(Modal::Ai(Box::new(sheet)));
    }

    /// The stored result of `request_id` (dd-link's store) onto its card.
    fn apply_stored(&mut self, request_id: &str) {
        if !self.agent_live {
            return;
        }
        let stored = daily_store::Store::open(&daily_store::default_path())
            .ok()
            .and_then(|s| s.agent_result(request_id).ok().flatten())
            .and_then(|j| serde_json::from_str::<daily_core::AgentResult>(&j).ok());
        if let Some(r) = stored {
            self.fixes.apply(fix::Update::from(&r));
        }
    }

    /// No agent and no matters: someone who never connected a bot.
    fn guide_fresh(&self) -> bool {
        self.agent_missing && self.snap.matters.is_empty()
    }

    /// The first-time guide is the screen (v0.10.8, Quest only).
    pub(crate) fn guide_shown(&self) -> bool {
        self.guide
            .visible(self.look == theme::Kind::Quest, self.guide_fresh())
    }

    /// The bot made contact: the guide flips to Connected! (persisted once).
    fn guide_contact(&mut self) {
        let shown = self.guide_shown();
        if self.guide.contact(shown) {
            crate::onboarding::save_async(crate::onboarding::Done::Connected);
        }
    }

    fn guide_msg(&mut self, m: guide::Msg) -> Task<Message> {
        let leaves = matches!(m, guide::Msg::Skip | guide::Msg::Land);
        let (task, save) = self.guide.update(m);
        if let Some(d) = save {
            crate::onboarding::save_async(d);
        }
        // Skipped or connected: straight to the Quest Log, never the first-run screen.
        if leaves && self.first_run.is_first_run() {
            self.first_run.on_setup_changed(true);
        }
        if leaves {
            self.page = Page::Ongoing;
        }
        task
    }

    /// Boot (v0.10.8): read how the guide ended; existing users (data, an agent, a finished
    /// setup) are marked done so they never see it.
    fn load_guide(&mut self) {
        let saved = crate::onboarding::load();
        let s = &self.snap;
        let existing = !self.agent_missing
            || s.setup_complete
            || !s.matters.is_empty()
            || !s.mail.is_empty()
            || !s.events.is_empty()
            || !s.declared.is_empty();
        self.guide.done = crate::onboarding::migrate(saved, existing);
        if saved.is_none() && self.guide.done.is_some() {
            crate::onboarding::save_async(crate::onboarding::Done::Migrated);
        }
        // Quest, guide skipped or connected: the Quest Log, not the first-run screen.
        if self.look == theme::Kind::Quest
            && matches!(
                self.guide.done,
                Some(crate::onboarding::Done::Skipped | crate::onboarding::Done::Connected)
            )
            && self.first_run.is_first_run()
        {
            self.first_run.on_setup_changed(true);
        }
    }

    /// A do_it result for a request with no card here (v0.10.8: a proactive
    /// proposal the agent pushed on its own, or a run from before a restart)
    /// gets one at once, so the matter's card flips to Review live and
    /// Review opens Accept / Dismiss. Only for an open matter on the list.
    fn adopt_ready(&mut self, r: &daily_core::AgentResult) {
        if r.kind != daily_core::AgentKind::DoIt
            || self.fixes.list.iter().any(|f| f.request_id == r.request_id)
        {
            return;
        }
        let Some(m) = r.matter_id.as_deref().and_then(|id| {
            self.snap
                .matters
                .iter()
                .find(|m| m.id == id && m.state != daily_core::matters::MatterState::Done)
                .filter(|m| !self.is_snoozed(&m.id))
        }) else {
            return;
        };
        let target = fix::Target {
            kind: fix::Kind::Matter,
            id: m.id.clone(),
        };
        let title = m.title.clone();
        self.fixes.adopt(
            r.request_id.clone(),
            target,
            title,
            fix::READY,
            None,
            Instant::now(),
        );
    }

    /// Hide Activity row `i` (local bookkeeping, no request), except that
    /// actions it still proposes are dismissed at the agent too.
    fn dismiss_row(&mut self, i: usize) {
        let Some(e) = self.tray.list.get(i).cloned() else {
            return;
        };
        if !e.dismissable(Instant::now()) {
            return;
        }
        let card = match e.opens {
            tray::Opens::Card(fi)
                if self
                    .fixes
                    .list
                    .get(fi)
                    .is_some_and(|f| f.request_id == e.request_id) =>
            {
                Some(fi)
            }
            _ => None,
        };
        let proposed = match card {
            Some(fi) => self.fixes.has_proposed(fi),
            None => e.state == tray::State::NeedsYou && e.has_proposal,
        };
        if self.agent_live {
            // dd-link hides it for good (the badge follows) and dismisses
            // any still-proposed actions itself; the card shows it at once.
            if let Err(err) = crate::agent::dismiss_row(&e.request_id) {
                log::warn!("activity: {err}");
                self.notice = Some("Could not dismiss the request");
                return;
            }
            if let Some(fi) = card.filter(|_| proposed) {
                let _ = self
                    .fixes
                    .update(fix::Msg::Dismiss(fi, None), Instant::now());
            }
        } else if proposed {
            match card {
                Some(fi) => {
                    let _ = self.update(Message::Fix(fix::Msg::Dismiss(fi, None)));
                }
                None => {
                    let id = e.request_id.clone();
                    let _ = self.send(fix::Outgoing::Dismiss {
                        request_id: id,
                        action_id: None,
                        comment: None,
                    });
                }
            }
        }
        if let Some(j) = self
            .tray
            .list
            .iter()
            .position(|x| x.request_id == e.request_id)
        {
            self.tray.dismiss(j);
        }
        self.reload_tray();
    }

    /// Record where chat turn / part `key` is drawn.
    pub(crate) fn note_turn(&self, key: &str, r: iced::Rectangle) {
        let mut rects = self.chat_rects.borrow_mut();
        let keep = key.starts_with("__") || rects.get(key).is_none_or(|o| r.y < o.y);
        if keep && rects.get(key) != Some(&r) {
            rects.insert(key.to_owned(), r);
        }
    }

    /// Once the chat an Activity row opened is laid out: scroll its
    /// request's turn into view (the thread is anchored at the bottom).
    fn scroll_chat(&mut self) -> Option<Task<Message>> {
        if self.chat_scrolled || self.chat.is_none() {
            return None;
        }
        let id = self.chat_focus.as_deref()?;
        let rects = self.chat_rects.borrow();
        let (r, c, v) = (
            rects.get(id)?,
            rects.get("__content")?,
            rects.get("__view")?,
        );
        let from_top = (r.y - c.y - space::LG).max(0.0);
        let offset = ((c.height - v.height).max(0.0) - from_top).max(0.0);
        drop(rects);
        self.chat_scrolled = true;
        Some(operation::scroll_to(
            chat::SCROLL_ID,
            iced::widget::scrollable::AbsoluteOffset { x: 0.0, y: offset },
        ))
    }

    fn sync_tray_cards(&mut self) {
        let updates: Vec<(String, tray::State)> = self
            .tray
            .list
            .iter()
            .filter_map(|e| {
                let tray::Opens::Card(fi) = e.opens else {
                    return None;
                };
                if !matches!(
                    e.kind,
                    daily_core::AgentKind::Fix
                        | daily_core::AgentKind::Act
                        | daily_core::AgentKind::DoIt
                ) {
                    return None;
                }
                let f = self.fixes.list.get(fi)?;
                // After "Run again" the card belongs to the new request.
                if f.request_id != e.request_id {
                    return None;
                }
                if f.expired() {
                    return Some((e.request_id.clone(), tray::State::Failed));
                }
                let fix::State::Proposal { actions, .. } = &f.state else {
                    return None;
                };
                if actions.is_empty() {
                    return None;
                }
                // Approved actions still with the agent keep it running.
                if actions.iter().any(|a| {
                    matches!(
                        a.status,
                        daily_core::ActionStatus::Approved
                            | daily_core::ActionStatus::Running
                            | daily_core::ActionStatus::Sending
                    )
                }) && !actions
                    .iter()
                    .any(|a| a.status == daily_core::ActionStatus::Proposed)
                {
                    return Some((e.request_id.clone(), tray::State::Running));
                }
                let open = actions.iter().enumerate().any(|(ai, a)| {
                    a.status == daily_core::ActionStatus::Proposed
                        && !self.fixes.already_replied(fi, ai)
                });
                Some((
                    e.request_id.clone(),
                    if open {
                        tray::State::NeedsYou
                    } else {
                        tray::State::Done
                    },
                ))
            })
            .collect();
        for (id, st) in updates {
            self.tray.set_state(&id, st);
        }
    }

    /// Select or unselect step `si` of matter `mi` for "Do selected" (steps
    /// marked done can't be selected).
    fn step_select(&mut self, mi: u32, si: u32) {
        let Some(m) = self.snap.matters.get(mi as usize) else {
            return;
        };
        let Some(s) = m.next_steps.get(si as usize) else {
            return;
        };
        if theme::quest() || ongoing::step_done(self, m, si as usize) {
            return;
        }
        let key = (m.id.clone(), s.id.clone());
        if !self.step_select.remove(&key) {
            self.step_select.insert(key);
        }
    }

    /// The selected steps of matter `mi` that are not done, in list order.
    fn selected_steps(&self, mi: u32) -> Vec<String> {
        let Some(m) = self.snap.matters.get(mi as usize) else {
            return Vec::new();
        };
        (0..m.next_steps.len())
            .filter(|&i| !ongoing::step_done(self, m, i))
            .map(|i| &m.next_steps[i].id)
            .filter(|id| self.step_select.contains(&(m.id.clone(), (*id).clone())))
            .cloned()
            .collect()
    }

    /// What "Do it for me" asks for (`params.step_ids`): one step, else the
    /// selected ones, else every step not done yet. Done steps never.
    /// `true` with it when the user picked the steps.
    fn do_it_steps(&self, mi: u32, step: Option<u32>) -> (Vec<String>, bool) {
        let Some(m) = self.snap.matters.get(mi as usize) else {
            return (Vec::new(), false);
        };
        if let Some(si) = step {
            return (
                m.next_steps
                    .get(si as usize)
                    .map(|s| vec![s.id.clone()])
                    .unwrap_or_default(),
                false,
            );
        }
        // Quest has no picking (v0.10.9): a stale Classic pick never narrows it.
        let sel = if theme::quest() {
            Vec::new()
        } else {
            self.selected_steps(mi)
        };
        if !sel.is_empty() {
            return (sel, true);
        }
        let open = (0..m.next_steps.len())
            .filter(|&i| !ongoing::step_done(self, m, i))
            .map(|i| m.next_steps[i].id.clone())
            .collect();
        (open, false)
    }

    /// What a click on matter `matter_id`'s offer does (v0.10.5). A step's
    /// own "Do it" (`step`) waits only for a run in flight.
    pub(crate) fn offer(&self, matter_id: &str, step: bool) -> Offer {
        let run = self.matter_run(matter_id);
        match &run {
            Some(r) if r.phase == RunPhase::Working => {
                return Offer::Working(r.request_id.clone());
            }
            _ if step => return Offer::Send,
            Some(r) if r.phase == RunPhase::NeedsYou => {
                return Offer::Review(r.request_id.clone());
            }
            _ => {}
        }
        // A proposal of this session still waiting on Approve / Dismiss.
        (0..self.fixes.list.len())
            .rev()
            .find(|&i| {
                let f = &self.fixes.list[i];
                f.target.kind == fix::Kind::Matter
                    && f.target.id == matter_id
                    && self.fixes.has_proposed(i)
            })
            .map_or(Offer::Send, |i| {
                Offer::Review(self.fixes.list[i].request_id.clone())
            })
    }

    /// Settings → "Check for updates": a check now; the state (and the
    /// pill) follow what the update thread reports.
    fn check_updates(&mut self) {
        if settings::update_busy(&self.update) {
            return;
        }
        self.update = if self.handles.update.send(UpdateAction::Check).is_ok() {
            UpdateState::Checking
        } else {
            UpdateState::Failed {
                message: "update checks are off in this build".into(),
            }
        };
    }

    /// "Do it for me": send it and show its card in the AI panel. Single
    /// flight (v0.10.5): while a run is in flight, or a reply or proposal
    /// waits on the user, it only opens the matter's drawer there.
    fn do_it(&mut self, mi: u32, step: Option<u32>) -> Task<Message> {
        let Some((target, title)) = self.fix_target(FixSubject::Matter(mi)) else {
            return Task::none();
        };
        if let Offer::Working(rid) | Offer::Review(rid) = self.offer(&target.id, step.is_some()) {
            // A reply or proposal from before this session (or made by the agent on its
            // own, v0.10.8) gets its live card, so Accept / Dismiss are there.
            if !self.fixes.list.iter().any(|f| f.request_id == rid) {
                self.fixes.adopt(
                    rid.clone(),
                    target.clone(),
                    title.clone(),
                    fix::READY,
                    None,
                    Instant::now(),
                );
                self.apply_stored(&rid);
            }
            self.open_chat_at(target.id, rid, &title);
            return Task::none();
        }
        let (step_ids, picked) = self.do_it_steps(mi, step);
        let step = step.and_then(|si| {
            let s = self
                .snap
                .matters
                .get(mi as usize)?
                .next_steps
                .get(si as usize)?;
            Some((s.id.clone(), s.text.clone()))
        });
        let now = Instant::now();
        let thread = chat::Chat::open(target.id.clone(), title.clone());
        let step_text = step.as_ref().map(|s| s.1.clone());
        // Reopening shows the request already made (live action states);
        // only "Run again" on its card sends a new one.
        let existing = self
            .fixes
            .existing_do_it(&target, step_text.as_deref(), &step_ids, now)
            // A request from before a restart is reopened only for "do all".
            .or_else(|| {
                if picked {
                    return None;
                }
                let m = daily_core::matters::MatterRef {
                    id: target.id.clone(),
                    step_id: step.as_ref().map(|s| s.0.clone()),
                };
                self.restore_card(
                    daily_core::AgentKind::DoIt,
                    crate::agent::Target::Matter(m),
                    (target.clone(), title.clone(), "DO IT FOR ME", step.clone()),
                )
            });
        let card = match existing {
            Some(i) => Some(i),
            None => {
                let matter_id = target.id.clone();
                if let Some(out) = self.fixes.do_it(target, title, step, step_ids, now) {
                    let local = out.request_id().to_owned();
                    let id = self.send(out);
                    self.fixes.rekey(&local, &id);
                    // Sent: the selection has done its job.
                    self.step_select.retain(|(m, _)| *m != matter_id);
                }
                self.fixes.list.len().checked_sub(1)
            }
        };
        self.close_modal();
        self.refresh_agent();
        let mut sheet = ai_sheet::Sheet::new(self, None);
        sheet.fix = card;
        self.modal = Some(Modal::Ai(Box::new(sheet)));
        // Its run is a turn in the matter's chat.
        self.chat = Some(thread);
        Task::none()
    }

    /// Send the chat's message as the matter's next Act turn.
    fn chat_send(&mut self) {
        let Some(c) = &mut self.chat else {
            return;
        };
        let prompt = c.content.text().trim().to_owned();
        if prompt.is_empty() {
            return;
        }
        c.content = iced::widget::text_editor::Content::new();
        self.chat_act(prompt);
    }

    /// `prompt` as the open chat's next Act turn: the one path for typed
    /// messages and one-tap actions.
    fn chat_act(&mut self, prompt: String) {
        let Some(c) = &self.chat else {
            return;
        };
        let (target, title) = (c.target(), c.title.clone());
        let out = self.fixes.send_act(target, title, prompt, Instant::now());
        let local = out.request_id().to_owned();
        let id = self.send(out);
        self.fixes.rekey(&local, &id);
        self.sync_tray_cards();
        if let Some(c) = &mut self.chat {
            c.history = chat::history(&c.matter_id);
        }
    }

    /// Whether a request on matter `id` is in flight (its one-tap actions
    /// wait meanwhile: no double dispatch).
    pub(crate) fn matter_busy(&self, id: &str) -> bool {
        self.matter_run(id)
            .is_some_and(|r| r.phase == RunPhase::Working)
    }

    /// One-tap action `i` in the open matter chat (v0.10.2): sent exactly
    /// like a typed message, never while one is in flight.
    fn quick_send(&mut self, i: u8) {
        let Some(c) = &self.chat else {
            return;
        };
        let Some(m) = self.snap.matters.iter().find(|m| m.id == c.matter_id) else {
            return;
        };
        if self.matter_busy(&m.id) {
            return;
        }
        let Some(a) = quick::for_matter(m).into_iter().nth(usize::from(i)) else {
            return;
        };
        let prompt = quick::prompt(&a, &c.title);
        self.chat_act(prompt);
    }

    /// After a restart: dd-link's store still has the request for this
    /// (unresolved, or resolved within 24 h). Rebuild its card from the
    /// stored result so reopening shows it instead of starting over.
    fn restore_card(
        &mut self,
        kind: daily_core::AgentKind,
        target: crate::agent::Target,
        card: (fix::Target, String, &'static str, Option<(String, String)>),
    ) -> Option<usize> {
        if !self.agent_live {
            return None;
        }
        let id = crate::agent::existing_request(kind, &target)?;
        let (t, title, label, step) = card;
        let i = self
            .fixes
            .adopt(id.clone(), t, title, label, step, Instant::now());
        let stored = daily_store::Store::open(&daily_store::default_path())
            .ok()
            .and_then(|s| s.agent_result(&id).ok().flatten())
            .and_then(|j| serde_json::from_str::<daily_core::AgentResult>(&j).ok());
        if let Some(r) = stored {
            self.fixes.apply(fix::Update::from(&r));
        }
        // Settled (dismissed, done, failed): not something to reopen.
        if self.fixes.list.get(i).is_some_and(fix::Fix::resolved) {
            return None;
        }
        Some(i)
    }

    /// Flip the open chat's (or item sheet's) summary box from what it shows now.
    fn toggle_summary(&mut self) {
        if let Some(c) = &self.chat {
            let shown = summary::expanded(c.summary_open, chat::thread_empty(self, c));
            if let Some(c) = self.chat.as_mut() {
                c.summary_open = Some(!shown);
            }
        } else if let Some(Modal::Ai(s)) = self.modal.as_mut() {
            let shown = summary::expanded(s.summary_open, s.fix.is_none());
            s.summary_open = Some(!shown);
        }
    }

    /// Act button: open the AI panel with the prompt box for the item.
    fn act_for(&mut self, subj: FixSubject) -> Task<Message> {
        let Some((target, title)) = self.fix_target(subj) else {
            return Task::none();
        };
        let sel = match subj {
            FixSubject::Item(s) => Some(s),
            FixSubject::Matter(_) => None,
        };
        self.close_modal();
        self.refresh_agent();
        // A matter: its chat thread (history, then the next message).
        if let FixSubject::Matter(_) = subj {
            self.chat = Some(chat::Chat::open(target.id, title));
            self.chat_focus = None;
            let sheet = ai_sheet::Sheet::new(self, None);
            self.modal = Some(Modal::Ai(Box::new(sheet)));
            return operation::focus(chat::INPUT_ID);
        }
        // An Act on this already exists: show it ("Run again" / "New
        // instruction" on the card), do not start over.
        if let Some(i) = self
            .fixes
            .existing(&target, "ACT", None, Instant::now())
            .or_else(|| {
                self.restore_card(
                    daily_core::AgentKind::Act,
                    crate::agent::Target::Item(target.clone()),
                    (target.clone(), title.clone(), "ACT", None),
                )
            })
        {
            let mut sheet = ai_sheet::Sheet::new(self, sel);
            sheet.fix = Some(i);
            self.modal = Some(Modal::Ai(Box::new(sheet)));
            return Task::none();
        }
        self.fixes.compose(target, title);
        let sheet = ai_sheet::Sheet::new(self, sel);
        self.modal = Some(Modal::Ai(Box::new(sheet)));
        operation::focus(fix::ACT_INPUT_ID)
    }

    /// Close any modal. Nothing is cancelled: requests keep going and show
    /// in the activity tray (a local offline draft still saves itself).
    /// Open the onboarding sheet when no agent is connected and nothing else
    /// is in the way (first-run screen, another sheet).
    fn offer_onboarding(&mut self) {
        // Quest: the first-time guide is (or was) the onboarding (v0.10.8).
        let guided = self.look == theme::Kind::Quest
            && (self.guide_shown()
                || matches!(
                    self.guide.done,
                    Some(crate::onboarding::Done::Skipped | crate::onboarding::Done::Connected)
                ));
        if self.agent_missing && !self.first_run.is_first_run() && self.modal.is_none() && !guided {
            self.modal = Some(Modal::Connect);
        }
    }

    /// "Copy connection link": get a link, put it on the clipboard (never on
    /// screen), then wait for the agent to pair.
    fn pair_msg(&mut self, m: pair::Msg) -> Task<Message> {
        match m {
            pair::Msg::Copy => {
                if self.pair.start() {
                    return Task::perform(async { pair::backend::start() }, |r| {
                        Message::Pair(pair::Msg::Started(r))
                    });
                }
            }
            pair::Msg::Started(r) => {
                let now = chrono::Utc::now();
                match r {
                    Ok((link, until)) => {
                        self.pair.started(Ok(until), now);
                        return iced::clipboard::write(link.expose().to_owned());
                    }
                    Err(e) => self.pair.started(Err(e), now),
                }
            }
            pair::Msg::Status(r) => {
                if let Some(name) = self.pair.status(r) {
                    self.agent_missing = false;
                    self.agent_name = Some(name);
                    self.agent_ping = None;
                    return self.refresh_status();
                }
            }
        }
        Task::none()
    }

    /// Re-read the Settings > Agent status card (off the UI thread).
    fn refresh_status(&self) -> Task<Message> {
        Task::perform(async { connect::backend::status() }, |s| {
            Message::Connect(connect::Msg::Loaded(s))
        })
    }

    /// The onboarding sheet and the Settings > Agent status card. Only "Test
    /// connection" pings, never on its own.
    fn connect_msg(&mut self, m: connect::Msg) -> Task<Message> {
        use connect::Msg;
        match m {
            Msg::Close => {
                if matches!(self.modal, Some(Modal::Connect)) {
                    self.modal = None;
                }
                self.agent_missing = !crate::agent::configured();
                Task::none()
            }
            Msg::Loaded(st) => {
                if let Some(st) = &st {
                    self.agent_missing = false;
                    self.agent_name = Some(st.name.clone());
                }
                self.agent_status = st;
                Task::none()
            }
            Msg::Test => {
                if matches!(self.agent_ping, Some(None)) {
                    return Task::none();
                }
                self.agent_ping = Some(None);
                Task::perform(async { connect::backend::ping() }, |r| {
                    Message::Connect(Msg::Tested(r))
                })
            }
            Msg::Tested(r) => {
                self.agent_ping = Some(Some(r));
                // The ping is a delivery and (once answered) an answer.
                self.refresh_status()
            }
        }
    }

    fn close_modal(&mut self) {
        // The open chat and Act box leave the app now (nothing acts on them
        // any more) but go with the panel, so it slides out showing them.
        let compose = self.fixes.compose.take();
        let chat = self.chat.take();
        // Side panels slide out; the palette and help just go, and so does
        // everything with Reduce motion on.
        if let Some(modal) = self.modal.take()
            && slides_out(&modal, self.drawn, motion::reduced())
        {
            let since = Instant::now();
            self.clock.keep_until(since + motion::dur::PANEL);
            self.closing = Some(Closing {
                modal,
                since,
                chat,
                compose,
            });
        }
    }

    /// Progress of a side panel sliding in (open) or out (`closing`).
    fn panel_progress(&self, since: Instant) -> f32 {
        motion::Tween::new(since, motion::dur::PANEL, motion::ease::out_cubic).at(self.clock.now)
    }

    fn run_target(&mut self, t: Target) -> Task<Message> {
        self.close_modal();
        match t {
            Target::Ai => self.open_ai(None),
            Target::Page(p) => {
                self.page = p;
                Task::none()
            }
            Target::Refresh => self.sync_now(),
            Target::ReduceMotion => {
                motion::set_reduced(!motion::reduced());
                self.notice = Some(if motion::reduced() {
                    "Reduce motion on"
                } else {
                    "Reduce motion off"
                });
                Task::none()
            }
            Target::Help => {
                self.modal = Some(Modal::Help);
                Task::none()
            }
            Target::Matter(i) => {
                if let Some(m) = self.snap.matters.get(i as usize) {
                    self.matter_open = Some(m.id.clone());
                    self.page = Page::Ongoing;
                }
                Task::none()
            }
            Target::Snooze(i) => self.on_snooze(snooze::Msg::Menu(i)),
            Target::ShowSnoozed => self.show_snoozed(),
        }
    }

    /// "Sync now" gate: running from the press until the agent's result for
    /// that request id (or [`sync_now::TIMEOUT`]); then a cooldown. Only the
    /// in-flight request decides: source status (background syncs) does not.
    fn sync_gate(&self, now: Instant) -> sync_now::Gate {
        let row = self
            .sync_now
            .request_id
            .as_deref()
            .and_then(|id| self.tray.list.iter().find(|e| e.request_id == id));
        self.sync_now.gate(now, row.map(|e| e.state))
    }

    /// Sync every source now (and, through dd-link, ask the agent for
    /// fresh matters). Refused while running or cooling down.
    fn sync_now(&mut self) -> Task<Message> {
        let now = Instant::now();
        match self.sync_gate(now) {
            sync_now::Gate::Running => {
                self.notice = Some("A sync is already running");
                return Task::none();
            }
            sync_now::Gate::Cooling(_) => {
                self.notice = Some("Synced moments ago; try again shortly");
                return Task::none();
            }
            // A failed or unanswered sync can be retried at once.
            sync_now::Gate::Ready | sync_now::Gate::Failed | sync_now::Gate::TimedOut => {}
        }
        if !self.agent_live {
            // Demo/tests: a local row stands in for dd-link's request.
            let id = self.fixes.next_id();
            self.tray.record(
                id.clone(),
                daily_core::AgentKind::Sync,
                sync_now::TITLE.to_owned(),
                tray::Opens::Inline,
            );
            self.sync_now.request_id = Some(id);
        } else {
            use crate::agent::SyncRefused as R;
            match crate::agent::sync_now() {
                Ok(id) => {
                    self.tray.record(
                        id.clone(),
                        daily_core::AgentKind::Sync,
                        sync_now::TITLE.to_owned(),
                        tray::Opens::Inline,
                    );
                    self.sync_now.request_id = Some(id);
                    self.reload_tray();
                }
                // dd-link knows better (e.g. another window synced): adopt it.
                Err(
                    R::InFlight { request_id, since }
                    | R::TooSoon {
                        request_id, since, ..
                    },
                ) => {
                    let ago = (chrono::Utc::now() - since).to_std().unwrap_or_default();
                    self.sync_now.started = Some(now.checked_sub(ago).unwrap_or(now));
                    self.sync_now.request_id = Some(request_id);
                    self.reload_tray();
                    self.notice = Some("Synced moments ago; try again shortly");
                    return Task::none();
                }
                Err(R::Error(e)) => {
                    log::warn!("sync now: {e}");
                    self.notice = Some("Could not ask your agent to sync");
                }
            }
        }
        let _ = self.handles.sync.send(SyncRequest::All);
        // The top-bar button itself now reads "Syncing…".
        self.sync_now.started = Some(now);
        self.sync_now.finished = None;
        self.note_sync();
        Task::none()
    }

    fn copy(&mut self, s: String) -> Task<Message> {
        self.notice = Some("Copied");
        iced::clipboard::write(s)
    }

    fn on_key(&mut self, p: keys::Press) -> Task<Message> {
        use keys::{Action as A, Go};
        if self.first_run.is_first_run() {
            return Task::none();
        }
        // Esc on an open dismiss comment (even with the field focused):
        // dismiss without a comment.
        if p.key == keys::K::Escape && self.fixes.dismissing.is_some() {
            return self.update(Message::Fix(fix::Msg::DismissConfirm(false)));
        }
        // Esc on an open "What should change?": close it, nothing sent.
        if p.key == keys::K::Escape && self.fixes.revising.is_some() {
            return self.update(Message::Fix(fix::Msg::ReviseCancel));
        }
        // Esc while editing a draft inline (even with the field focused):
        // leave edit mode, keeping the text (v0.10.4).
        if p.key == keys::K::Escape && self.fixes.editing.is_some() {
            return self.update(Message::Fix(fix::Msg::EditDone));
        }
        // Esc in the home search field (it already let go of the key):
        // close the search (v0.10.3).
        if p.key == keys::K::Escape && p.captured && self.home_list() {
            return self.find_escape();
        }
        // Esc on the full-page matter view: close its evidence, else back
        // to Ongoing (the same slide as "← Ongoing"). Not while a field
        // has the key, and sheets keep their own Esc.
        if p.key == keys::K::Escape
            && !p.captured
            && self.modal.is_none()
            && self.page == Page::Ongoing
            && self.matter_open.is_some()
        {
            return if self.evidence.is_some() {
                self.update(Message::CloseEvidence)
            } else {
                self.update(Message::CloseMatter)
            };
        }
        let Some(action) = self
            .shortcuts
            .handle(p, Instant::now(), self.modal.is_some())
        else {
            return Task::none();
        };
        let palette = matches!(self.modal, Some(Modal::Palette));
        if matches!(self.modal, Some(Modal::Snooze(_)))
            && matches!(action, A::Up | A::Down | A::Activate | A::Digit(_))
        {
            return self.snooze_menu_key(action);
        }
        match action {
            A::Go(g) => {
                self.page = match g {
                    Go::Ongoing => Page::Ongoing,
                    Go::Activity => Page::Activity,
                    Go::Ai => Page::Ai,
                    Go::Settings => Page::Settings,
                };
                Task::none()
            }
            A::Palette if palette => {
                self.modal = None;
                Task::none()
            }
            A::Palette => self.open_palette(),
            A::Help => {
                self.modal = Some(Modal::Help);
                Task::none()
            }
            A::Refresh => self.sync_now(),
            // Esc first cancels a memory edit in the chat panel.
            A::Close if self.chat.as_ref().is_some_and(|c| c.memory.is_editing()) => {
                self.update(Message::Chat(chat::Msg::Memory(memory::Msg::Cancel)))
            }
            A::Close => {
                self.close_modal();
                Task::none()
            }
            A::Up | A::Down if palette => {
                let n = self.results.len().min(theme::layout::PALETTE_ROWS);
                if n > 0 {
                    self.palette_sel = if action == A::Down {
                        (self.palette_sel + 1) % n
                    } else {
                        (self.palette_sel + n - 1) % n
                    };
                }
                Task::none()
            }
            A::Up | A::Down if matches!(self.modal, Some(Modal::Tray)) => {
                self.tray.step_focus(action == A::Down);
                Task::none()
            }
            A::Up | A::Down if self.home_list() => self.find_step(action == A::Down),
            A::Up | A::Down => Task::none(),
            A::Activate if self.home_list() => self.find_open(),
            A::Find => self.find_focus(),
            A::Back => {
                if self.home_list() {
                    self.find_back();
                }
                Task::none()
            }
            A::Activate if matches!(self.modal, Some(Modal::Tray)) => match self.tray.focus {
                Some(i) => self.open_row(i),
                None => Task::none(),
            },
            A::Delete if matches!(self.modal, Some(Modal::Tray)) => {
                if let Some(i) = self.tray.focus {
                    self.dismiss_row(i);
                }
                Task::none()
            }
            // 1-4: the open matter chat's one-tap actions (composer not focused).
            A::Digit(c @ '1'..='4')
                if self.chat.is_some() && matches!(self.modal, Some(Modal::Ai(_))) =>
            {
                self.quick_send(c as u8 - b'1');
                Task::none()
            }
            A::Activate | A::Delete | A::Digit(_) => Task::none(),
            // ⌘1–⌘4: the same one-tap actions, also while typing (v0.10.4).
            A::Quick(c) if self.chat.is_some() && matches!(self.modal, Some(Modal::Ai(_))) => {
                self.quick_send(c as u8 - b'1');
                Task::none()
            }
            A::Quick(_) => Task::none(),
            A::Undo => {
                self.undo_last();
                Task::none()
            }
            A::Snooze => self.snooze_key(),
            A::ShowSnoozed => self.shift_z(),
            A::CommandEnter => match &self.modal {
                Some(Modal::Ai(_)) if self.chat.is_some() => {
                    self.update(Message::Chat(chat::Msg::Send))
                }
                Some(Modal::Ai(_)) => self.update(Message::AiSubmit),
                _ => Task::none(),
            },
            A::Ai => {
                let s = self.current_sel();
                self.open_ai(s)
            }
        }
    }

    fn palette_target(&self, pos: usize) -> Option<Target> {
        let &i = self.results.get(pos)?;
        Some(self.derived.palette.get(i as usize)?.target)
    }

    fn update(&mut self, msg: Message) -> Task<Message> {
        match msg {
            m @ (Message::ConnectAgent
            | Message::Handshake(_)
            | Message::OpenAgent(_)
            | Message::AgentOpened(..)) => return self.first_run.update(m),
            Message::Navigate(p) => {
                // The sidebar's Ongoing always lands on the list.
                if p == Page::Ongoing {
                    self.matter_open = None;
                }
                self.page = p;
            }
            Message::OpenMatter(i) => {
                if let Some(id) = self.snap.matters.get(i as usize).map(|m| m.id.clone()) {
                    self.start_matter_slide(false);
                    self.matter_open = Some(id);
                    self.sources_open = false;
                    self.evidence = None;
                    self.page = Page::Ongoing;
                }
            }
            Message::CloseMatter => {
                if self.matter_open.is_some() {
                    self.start_matter_slide(true);
                }
                self.matter_open = None;
                self.evidence = None;
            }
            Message::ToggleSources => self.sources_open = !self.sources_open,
            Message::ToggleQuiet => self.quiet_open = !self.quiet_open,
            Message::Find(m) => return self.find_update(m),
            Message::StepToggle(mi, si) => return self.step_toggle(mi, si),
            Message::StepSelect(mi, si) => self.step_select(mi, si),
            Message::Resolve(mi) => self.mark_resolved(mi),
            Message::Undo => self.undo_last(),
            Message::Snooze(m) => return self.on_snooze(m),
            Message::Options(m) => return self.on_options(m),
            Message::Bus(Bus::Sync(e)) => {
                trace_bus(&e);
                // Data from the bot: the first-time guide is connected (before it lands).
                if matches!(
                    e,
                    SyncEvent::MattersUpserted { .. }
                        | SyncEvent::MailUpserted { .. }
                        | SyncEvent::EventsUpserted { .. }
                        | SyncEvent::ArcUpserted { .. }
                        | SyncEvent::AgentResult(_)
                        | SyncEvent::SourcesDeclared(_)
                        | SyncEvent::EvidenceUpserted { .. }
                        | SyncEvent::SetupChanged { complete: true }
                ) {
                    self.guide_contact();
                }
                if let SyncEvent::SetupChanged { complete } = e {
                    self.first_run.on_setup_changed(complete);
                    self.offer_onboarding();
                }
                if matches!(e, SyncEvent::SourceStatus(_)) {
                    self.notice = None;
                }
                // The open chat re-reads its thread (dd-link upserts the
                // agent turn from results).
                if matches!(
                    e,
                    SyncEvent::AgentResult(_) | SyncEvent::AgentRequest { .. }
                ) && let Some(c) = &mut self.chat
                {
                    c.history = chat::history(&c.matter_id);
                    c.memory.reload(&c.matter_id);
                }
                if let SyncEvent::AgentResult(r) = &e {
                    match r.kind {
                        daily_core::AgentKind::Ask => {
                            if let Some(Modal::Ai(sheet)) = &mut self.modal {
                                sheet.on_agent(r);
                            }
                        }
                        // Fix, Act, Do it …: the answer lands on its card by id.
                        _ => {
                            self.adopt_ready(r);
                            self.fixes.apply(fix::Update::from(r));
                        }
                    }
                }
                match e {
                    SyncEvent::AgentRequest {
                        request_id, state, ..
                    } => {
                        self.tray.on_delivery(&request_id, &state);
                        self.reload_tray();
                        return Task::none();
                    }
                    SyncEvent::AgentResult(r) => {
                        // An approve's own failure (e.g. the proposal expired)
                        // lands on the card it approved from.
                        let applied = matches!(
                            r.kind,
                            daily_core::AgentKind::Approve | daily_core::AgentKind::Dismiss
                        ) && self.fixes.op_result(&r);
                        if !applied
                            && r.kind == daily_core::AgentKind::Approve
                            && r.status.is_failure()
                            && let Some(tray::Opens::Card(fi)) = self
                                .tray
                                .list
                                .iter()
                                .find(|e| e.request_id == r.request_id)
                                .map(|e| e.opens)
                        {
                            let err = r.error.as_deref().unwrap_or("The approve failed.");
                            self.fixes.approve_failed(fi, err, r.error_code.as_deref());
                        }
                        self.tray.on_result(&r);
                        self.reload_tray();
                        self.sync_tray_cards();
                        self.note_sync();
                        return Task::none();
                    }
                    _ => {}
                }
                self.snap.apply(e);
                self.rebuild();
            }
            Message::Bus(Bus::Update(s)) => self.update = s,
            Message::Bus(Bus::AgentContact) => {
                self.guide_contact();
                self.first_run.on_agent_contact();
            }
            Message::Drawn => {
                self.drawn = true;
                startup::first_frame();
                // Data is already on screen; the boot sweep and the first
                // cascade play over it.
                let t = Instant::now();
                self.clock.start_boot(t);
                self.cards_since = t;
                self.clock.keep_until(motion::stagger_end(t, CASCADE_MAX));
                if startup::bench() {
                    println!("{}", startup::bench_line());
                    return iced::exit();
                }
                if startup::bench_anim() {
                    self.anim_bench = Some(bench::AnimBench::default());
                    // Measure the shell, not the first-run screen.
                    self.first_run.on_setup_changed(true);
                    self.clock.keep_until(t + Duration::from_secs(1));
                }
            }
            Message::Frame(t) => {
                self.clock.tick(t);
                // Frames run: check now and then that the window is still on
                // screen (minimized / hidden / covered stops ambient motion).
                if t.saturating_duration_since(self.visibility_probed) >= VISIBILITY_PROBE {
                    self.probe_visibility(t);
                }
                if self.anim_bench.is_some() {
                    return bench::anim_frame(self, t);
                }
                if let Some(task) = self.scroll_chat() {
                    return task;
                }
            }
            // Focus only decides banners. Motion and live updates keep
            // running while the window is visible but unfocused (v0.10.4).
            Message::Focus(f) => {
                crate::notify::set_app_active(f);
                if f {
                    self.clock.visible = true;
                } else {
                    self.probe_visibility(Instant::now());
                }
            }
            Message::Notify(ev) => return self.on_notify(ev),
            Message::SyncNow => return self.sync_now(),
            Message::Second => {
                self.expire_undo(Instant::now());
                // Paused off screen: resume once the window shows again
                // (uncovered without being focused).
                if !self.clock.visible {
                    self.probe_visibility(Instant::now());
                }
                if let Some(c) = &mut self.chat
                    && c.memory.refresh(&c.matter_id)
                {
                    c.history = chat::history(&c.matter_id);
                }
                // A copied connection link: count down, ask if the agent paired.
                if self.pair.second(chrono::Utc::now(), Instant::now()) {
                    return Task::perform(async { pair::backend::status() }, |r| {
                        Message::Pair(pair::Msg::Status(r))
                    });
                }
            }
            Message::Tick => {
                self.expire_undo(Instant::now());
                self.tray.prune(Instant::now());
                self.now = Local::now();
                self.notice = None;
                self.rebuild();
            }
            Message::Key(p) => return self.on_key(p),
            Message::CheckUpdates => self.check_updates(),
            Message::Restart => {
                // Install + relaunch is the updater's job (owner: daily-update).
                let _ = self.handles.update.send(UpdateAction::Install);
            }

            // Items have no page of their own: show the original.
            Message::Show(s) => {
                if let Some(u) = self.url(s) {
                    jobs::open_url(u);
                }
            }

            Message::MailBody(id, r) => {
                if self.sel_mail.as_deref() == Some(id.as_str()) {
                    self.mail_render = match &r {
                        Ok(b) if !b.trim().is_empty() => {
                            Some((id.clone(), pages::mail_body::render(b)))
                        }
                        _ => None,
                    };
                    self.mail_body = Some((id, r));
                }
            }
            Message::ToggleQuoted => self.show_quoted = !self.show_quoted,
            Message::OpenEvidence(mi, si) => return self.open_evidence(mi, si),
            Message::CloseEvidence => self.evidence = None,
            Message::OpenLink(u) => jobs::open_url(&u),
            Message::ActFor(subj) => return self.act_for(subj),
            Message::DoIt(m, step) => return self.do_it(m, step),
            Message::Nudge(mi) => self.nudge(mi),
            Message::StalledAfter(d) => self.set_stalled_after(d),
            Message::CardsHover(over) => self.cards_hover = over,
            Message::OpenRun(rid) => {
                if let Some(i) = self.tray.list.iter().position(|e| e.request_id == rid) {
                    return self.open_row(i);
                }
            }
            Message::Tray(m) => return self.tray_msg(m),
            Message::Fix(fix::Msg::Retry(fi)) => {
                self.rerun_card(fi);
                self.sync_tray_cards();
            }
            Message::Chat(chat::Msg::Edit(a)) => {
                if let Some(c) = &mut self.chat {
                    c.content.perform(a);
                }
            }
            Message::Chat(chat::Msg::Send) => self.chat_send(),
            Message::Quick(i) => self.quick_send(i),
            Message::Connect(m) => return self.connect_msg(m),
            Message::Behavior(m) => return self.behavior.update(m),
            Message::SettingsTab(t) => self.settings_tab = t,
            Message::SetLook(k) => {
                self.look = k;
                theme::set_kind(k);
                if crate::appearance::save(k).is_err() {
                    self.notice = Some("Couldn't save the appearance; it applies until you quit.");
                }
            }
            Message::ToggleSummary => self.toggle_summary(),
            Message::ToggleLatest => {
                if let Some(c) = self.chat.as_mut() {
                    c.latest_open = !c.latest_open;
                } else if let Some(Modal::Ai(s)) = self.modal.as_mut() {
                    s.latest_open = !s.latest_open;
                }
            }
            Message::Pair(m) => return self.pair_msg(m),
            Message::Guide(m) => return self.guide_msg(m),
            Message::Chat(chat::Msg::Memory(m)) => {
                let focus = matches!(m, memory::Msg::Add(_) | memory::Msg::Edit(_));
                if let Some(c) = &mut self.chat {
                    c.memory.update(&c.matter_id, m);
                }
                if focus {
                    return operation::focus(memory::TEXT_ID);
                }
            }
            Message::Fix(fix::Msg::ApproveMatter(mi, ai)) => self.matter_action(mi, ai, true, None),
            // Inline draft editing starts with the field focused (v0.10.4).
            Message::Fix(m @ fix::Msg::Edit(..)) => {
                let _ = self.fixes.update(m, Instant::now());
                return operation::focus(fix::DRAFT_INPUT_ID);
            }
            // Dismiss asks for an optional comment first (focus its field).
            Message::Fix(fix::Msg::DismissAsk(slot)) => {
                let _ = self
                    .fixes
                    .update(fix::Msg::DismissAsk(slot), Instant::now());
                return operation::focus(fix::COMMENT_ID);
            }
            // Ask for changes opens "What should change?" focused (v0.10.10).
            Message::Fix(m @ fix::Msg::ReviseAsk(_)) => {
                let _ = self.fixes.update(m, Instant::now());
                return operation::focus(fix::REVISE_ID);
            }
            Message::Fix(fix::Msg::ReviseSend)
                if matches!(self.fixes.revising, Some((fix::Slot::Matter(..), _))) =>
            {
                self.ask_changes_matter();
            }
            Message::Fix(fix::Msg::DismissConfirm(with))
                if matches!(self.fixes.dismissing, Some((fix::Slot::Matter(..), _))) =>
            {
                if let Some((fix::Slot::Matter(mi, ai), c)) = self.fixes.dismissing.take() {
                    self.matter_action(mi, ai, false, fix::comment(with, &c));
                }
            }
            Message::Fix(m) => {
                if let Some(out) = self.fixes.update(m, Instant::now()) {
                    let local = out.request_id().to_owned();
                    let op = match &out {
                        fix::Outgoing::Approve { action_id, .. } => {
                            Some((action_id.clone(), false))
                        }
                        fix::Outgoing::Dismiss {
                            action_id: Some(a), ..
                        } => Some((a.clone(), true)),
                        _ => None,
                    };
                    let new_card = matches!(
                        out,
                        fix::Outgoing::Fix { .. }
                            | fix::Outgoing::Act { .. }
                            | fix::Outgoing::AskChanges { .. }
                            | fix::Outgoing::DoIt { .. }
                    );
                    let id = self.send(out);
                    if let Some((action_id, dismiss)) = op {
                        // Its own result also moves the action along.
                        self.fixes.note_op(&id, &local, &action_id, dismiss);
                    }
                    if new_card {
                        self.fixes.rekey(&local, &id);
                        // The panel follows the card it just started (or ran again).
                        if let Some(Modal::Ai(sheet)) = &mut self.modal {
                            sheet.fix = self.fixes.list.iter().position(|f| f.request_id == id);
                        }
                    }
                }
                self.sync_tray_cards();
            }
            Message::PaletteOpen => return self.open_palette(),
            Message::PaletteQuery(q) => {
                self.results = self.derived.search(&q);
                self.query = q;
                self.palette_sel = 0;
            }
            Message::PaletteRun(pos) => {
                if let Some(t) = self.palette_target(pos) {
                    return self.run_target(t);
                }
            }
            Message::PaletteSubmit => return self.update(Message::PaletteRun(self.palette_sel)),
            Message::HelpOpen => self.modal = Some(Modal::Help),
            Message::CloseModal => self.close_modal(),

            Message::AiMode(m) => {
                if let Some(Modal::Ai(sheet)) = &mut self.modal {
                    sheet.set_mode(m);
                }
            }
            Message::AiPrompt(a) => {
                if let Some(Modal::Ai(sheet)) = &mut self.modal {
                    sheet.prompt.perform(a);
                }
            }
            Message::AiSuggest(i) => {
                if let Some(Modal::Ai(sheet)) = &mut self.modal {
                    sheet.suggest(i);
                }
                return operation::focus(ai_sheet::PROMPT_ID);
            }
            Message::AiSubmit => {
                self.ai_seq += 1;
                let seq = self.ai_seq;
                let Some(Modal::Ai(sheet)) = &mut self.modal else {
                    return Task::none();
                };
                match sheet.submit(seq) {
                    Some(ai_sheet::Submit::Local(req)) => {
                        let (cancel, stream) = jobs::ai_stream(req);
                        sheet.started(cancel);
                        return Task::run(stream, move |e| Message::AiEvent(seq, e));
                    }
                    Some(ai_sheet::Submit::Ask { prompt }) => {
                        let sel = sheet.sel;
                        let item = sel.and_then(|s| self.fix_target(FixSubject::Item(s)));
                        let local = self.fixes.next_id();
                        let id = self.send(fix::Outgoing::Ask {
                            request_id: local,
                            prompt,
                            item: item.map(|t| t.0),
                        });
                        if let Some(Modal::Ai(sheet)) = &mut self.modal {
                            sheet.asked(id, Instant::now());
                        }
                    }
                    None => {}
                }
            }
            Message::AiStop => {
                if let Some(Modal::Ai(sheet)) = &mut self.modal {
                    sheet.cancel();
                }
            }
            Message::AiEvent(seq, e) => {
                if let jobs::AiEvent::Draft {
                    insight: Some(ins), ..
                } = &e
                {
                    self.snap.apply(SyncEvent::Insights(vec![ins.clone()]));
                    self.rebuild();
                }
                if let Some(Modal::Ai(sheet)) = &mut self.modal {
                    sheet.on_event(seq, e);
                }
            }
            Message::AiCopyAction(i) => {
                if let Some(Modal::Ai(sheet)) = &self.modal
                    && let Some(t) = sheet.action_draft(i)
                {
                    let t = t.to_owned();
                    return self.copy(t);
                }
            }
            Message::AiShow(i) => {
                let target = match &self.modal {
                    Some(Modal::Ai(sheet)) => sheet.action_item(i).cloned(),
                    _ => None,
                };
                if let Some(s) = target.and_then(|r| self.resolve(&r)) {
                    return self.update(Message::Show(s));
                }
            }
            Message::AiCopy => {
                if let Some(Modal::Ai(sheet)) = &self.modal
                    && let Some(t) = sheet.result_text()
                {
                    let t = t.to_owned();
                    return self.copy(t);
                }
            }
        }
        Task::none()
    }
}

/// `DAILY_TRACE_BUS=1`: print which data events the open UI applies, with counts only
/// (never content), to check live refresh end to end without looking at the window.
fn trace_bus(e: &SyncEvent) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var_os("DAILY_TRACE_BUS").is_some()) {
        return;
    }
    let (kind, n, new) = match e {
        SyncEvent::MailUpserted { items, new } => ("mail_upserted", items.len(), new.len()),
        SyncEvent::EventsUpserted { items, new } => ("events_upserted", items.len(), new.len()),
        SyncEvent::Removed { ids, .. } => ("removed", ids.len(), 0),
        SyncEvent::Mail(v) => ("mail", v.len(), 0),
        SyncEvent::Events(v) => ("events", v.len(), 0),
        SyncEvent::SourceStatus(_) => ("source_status", 1, 0),
        SyncEvent::ArcUpserted { items, new } => ("arc_upserted", items.len(), new.len()),
        SyncEvent::AgentResult(_) => ("agent_result", 1, 0),
        SyncEvent::AgentRequest { .. } => ("agent_request", 1, 0),
        _ => ("other", 0, 0),
    };
    eprintln!(
        "bus: {kind} items={n} new={new} t={}",
        chrono::Utc::now().format("%H:%M:%S%.3f")
    );
}

fn update(app: &mut App, msg: Message) -> Task<Message> {
    // Idle tracking for the opt-in auto-restart into a staged update.
    if !matches!(
        msg,
        Message::Bus(_)
            | Message::Tick
            | Message::Second
            | Message::Drawn
            | Message::Frame(_)
            | Message::Focus(_)
            | Message::Notify(crate::notify::UiEvent::Badge(_))
            | Message::Handshake(_)
            | Message::AgentOpened(..)
            | Message::MailBody(..)
    ) {
        runtime::update::note_user_input();
    }
    let before = app.page;
    let modal_before = app.modal.is_some();
    // Settings > Agent re-reads its status card when opened, every minute
    // and when the agent answers.
    let refresh = matches!(
        msg,
        Message::Tick | Message::Bus(Bus::Sync(SyncEvent::AgentResult(_)))
    );
    let task = app.update(msg);
    app.after_update(before, modal_before);
    if app.page == Page::Settings && (before != Page::Settings || refresh) {
        return Task::batch([task, app.refresh_status()]);
    }
    task
}

// ---------------------------------------------------------------------------
// Subscriptions: bus (live data), clock, keyboard
// ---------------------------------------------------------------------------

fn subscription(app: &App) -> Subscription<Message> {
    let mut base = vec![
        Subscription::run(bus_stream),
        Subscription::run(clock_stream),
        Subscription::run(notify_stream),
        iced::event::listen_with(on_event),
    ];
    // The "Sync now" countdown redraws once a second, only while it counts.
    // Also while a matter chat is open: it re-reads memory when the store
    // revision moves (agent results, `nod ingest memory`).
    if wants_second(app) {
        base.push(Subscription::run(second_stream));
    }
    if wants_frames(app) {
        Subscription::batch(
            base.into_iter()
                .chain([iced::window::frames().map(Message::Frame)]),
        )
    } else if app.drawn {
        Subscription::batch(base)
    } else {
        // Probe for the first redraw; dropped right after so it costs nothing later.
        Subscription::batch(
            base.into_iter()
                .chain([iced::window::frames().map(|_| Message::Drawn)]),
        )
    }
}

/// The once-a-second stream: the "Sync now" countdown, an open matter chat,
/// pairing, and (v0.10.4) a window paused off screen waiting to show again.
fn wants_second(app: &App) -> bool {
    !matches!(app.sync_gate(Instant::now()), sync_now::Gate::Ready)
        || app.chat.is_some()
        || app.pair.waiting()
        || app.undo.is_some()
        || (!app.clock.visible && app.clock.continuous)
}

/// Window frames: only while something animates and the window is on
/// screen. Focus plays no part (v0.10.4).
fn wants_frames(app: &App) -> bool {
    app.drawn && app.clock.animating()
}

fn on_event(e: iced::Event, status: iced::event::Status, _: iced::window::Id) -> Option<Message> {
    use keyboard::key::Named;
    match e {
        iced::Event::Window(iced::window::Event::Focused) => return Some(Message::Focus(true)),
        iced::Event::Window(iced::window::Event::Unfocused) => return Some(Message::Focus(false)),
        _ => {}
    }
    let iced::Event::Keyboard(keyboard::Event::KeyPressed {
        modified_key,
        modifiers,
        repeat,
        ..
    }) = e
    else {
        return None;
    };
    let key = match modified_key.as_ref() {
        keyboard::Key::Named(Named::Escape) => keys::K::Escape,
        keyboard::Key::Named(Named::ArrowUp) => keys::K::Up,
        keyboard::Key::Named(Named::ArrowDown) => keys::K::Down,
        keyboard::Key::Named(Named::Enter) => keys::K::Enter,
        keyboard::Key::Named(Named::Delete | Named::Backspace) => keys::K::Delete,
        keyboard::Key::Character(c) => {
            let mut it = c.chars();
            match (it.next(), it.next()) {
                // ⇧Z keeps its case: "Show snoozed" (v0.10.0).
                (Some('Z'), None) => keys::K::Char('Z'),
                (Some(ch), None) => keys::K::Char(ch.to_lowercase().next().unwrap_or(ch)),
                _ => keys::K::Other,
            }
        }
        _ => keys::K::Other,
    };
    if key == keys::K::Other {
        return None;
    }
    Some(Message::Key(keys::Press {
        key,
        command: modifiers.command(),
        other_modifier: modifiers.alt() || (modifiers.control() && !modifiers.command()),
        captured: status == iced::event::Status::Captured,
        repeat,
    }))
}

fn bus_stream() -> impl iced::futures::Stream<Item = Message> {
    iced::stream::channel(
        256,
        async |mut out: iced::futures::channel::mpsc::Sender<Message>| {
            if let Some(rx) = runtime::take_bus() {
                let (tx, mut arx) = iced::futures::channel::mpsc::unbounded::<Bus>();
                // Bridge the std channel to async on a dedicated thread.
                let _ = std::thread::Builder::new()
                    .name("daily-bus".into())
                    .spawn(move || {
                        while let Ok(m) = rx.recv() {
                            if tx.unbounded_send(m).is_err() {
                                return;
                            }
                        }
                    });
                use iced::futures::{SinkExt, StreamExt};
                while let Some(m) = arx.next().await {
                    if out.send(Message::Bus(m)).await.is_err() {
                        return;
                    }
                }
            }
            std::future::pending::<()>().await;
        },
    )
}

fn notify_stream() -> impl iced::futures::Stream<Item = Message> {
    use iced::futures::StreamExt;
    crate::notify::ui_stream().map(Message::Notify)
}

fn second_stream() -> impl iced::futures::Stream<Item = Message> {
    iced::stream::channel(
        2,
        async |mut out: iced::futures::channel::mpsc::Sender<Message>| {
            let (tx, mut rx) = iced::futures::channel::mpsc::unbounded::<()>();
            let _ = std::thread::Builder::new()
                .name("daily-second".into())
                .spawn(move || {
                    loop {
                        std::thread::sleep(Duration::from_secs(1));
                        if tx.unbounded_send(()).is_err() {
                            return;
                        }
                    }
                });
            use iced::futures::{SinkExt, StreamExt};
            while rx.next().await.is_some() {
                if out.send(Message::Second).await.is_err() {
                    return;
                }
            }
            std::future::pending::<()>().await;
        },
    )
}

fn clock_stream() -> impl iced::futures::Stream<Item = Message> {
    iced::stream::channel(
        4,
        async |mut out: iced::futures::channel::mpsc::Sender<Message>| {
            let (tx, mut rx) = iced::futures::channel::mpsc::unbounded::<()>();
            let _ = std::thread::Builder::new()
                .name("daily-clock".into())
                .spawn(move || {
                    loop {
                        std::thread::sleep(CLOCK_TICK);
                        if tx.unbounded_send(()).is_err() {
                            return;
                        }
                    }
                });
            use iced::futures::{SinkExt, StreamExt};
            while rx.next().await.is_some() {
                if out.send(Message::Tick).await.is_err() {
                    return;
                }
            }
            std::future::pending::<()>().await;
        },
    )
}

// ---------------------------------------------------------------------------
// View
// ---------------------------------------------------------------------------

fn view(app: &App) -> Element<'_, Message> {
    // The look every token reads while this frame is built and drawn.
    theme::set_kind(app.look);
    if !app.drawn {
        startup::mark("view");
    }
    if app.anim_bench.is_some() {
        let t = Instant::now();
        let v = view_inner(app);
        if let Ok(mut m) = bench::ANIM_VIEW_MS.lock() {
            m.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        return v;
    }
    view_inner(app)
}

fn view_inner(app: &App) -> Element<'_, Message> {
    let v = view_layers(app);
    // The Undo toast floats over everything (v0.10.4); it takes no clicks
    // outside its own pill.
    match undo::view(app).filter(|_| !app.first_run.is_first_run() && !app.guide_shown()) {
        Some(t) => stack![v, t].into(),
        None => v,
    }
}

fn view_layers(app: &App) -> Element<'_, Message> {
    let guided = app.guide_shown();
    let first = app.first_run.is_first_run() || guided;
    let body = if guided {
        // Quest, never connected: the first-time guide (guide.rs) instead of an empty log.
        let connected = app.guide.landing || !app.guide_fresh();
        guide::view(&app.guide, connected)
    } else if first {
        // Before setup the first-run screen is the ONLY thing shown (first_run.rs).
        first_run::view(&app.first_run, sources::declared(app), &app.clock)
    } else {
        shell::view(app)
    };
    let base = container(body)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(theme::app_bg);
    let base: Element<'_, Message> = base.into();
    let Some(modal) = app.modal.as_ref().filter(|_| !first) else {
        // A side panel that just closed slides out over the page.
        if let Some(c) = &app.closing {
            let p = app.panel_progress(c.since);
            if p < 0.999 && !first {
                let sheet = match &c.modal {
                    Modal::Ai(s) => {
                        ai_sheet::view_with(app, s, c.chat.as_ref(), c.compose.as_ref())
                    }
                    _ => tray::panel(app),
                };
                let out = anim::slide_from(
                    sheet,
                    (1.0 - p).clamp(0.0, 1.0),
                    theme::color::BG.get(),
                    motion::dist::PANEL,
                );
                return stack![
                    base,
                    container(out)
                        .align_right(Length::Fill)
                        .height(Length::Fill)
                        .padding(space::MD)
                ]
                .into();
            }
        }
        return base;
    };
    let (sheet, top) = match modal {
        Modal::Palette => (
            anim::scale_in(
                palette::view(app),
                motion::Tween::new(app.modal_since, motion::dur::PANEL, motion::ease::out_cubic)
                    .at(app.clock.now),
                theme::color::BG_RAISED.get(),
            ),
            true,
        ),
        Modal::Help => (palette::help(), false),
        Modal::Connect => (connect::sheet(&app.pair), false),
        Modal::Snooze(id) => (snooze::menu(app, id), false),
        Modal::Options { id, card } => (options::menu(app, id, *card), false),
        Modal::Ai(s) => (
            anim::slide_from(
                ai_sheet::view(app, s),
                app.panel_progress(app.modal_since),
                theme::color::BG.get(),
                motion::dist::PANEL,
            ),
            false,
        ),
        Modal::Tray => (
            anim::slide_from(
                tray::panel(app),
                app.panel_progress(app.modal_since),
                theme::color::BG.get(),
                motion::dist::PANEL,
            ),
            false,
        ),
    };
    let _ = top;
    let placed = match modal {
        Modal::Palette => container(opaque(sheet))
            .center_x(Length::Fill)
            .padding(iced::Padding::ZERO.top(theme::overlay::PALETTE_TOP)),
        // The AI sheet docks to the right edge, full height.
        Modal::Ai(_) | Modal::Tray => container(opaque(sheet))
            .align_right(Length::Fill)
            .padding(space::MD),
        Modal::Help | Modal::Connect | Modal::Snooze(_) | Modal::Options { .. } => {
            container(opaque(sheet)).center(Length::Fill)
        }
    };
    stack![
        base,
        opaque(
            mouse_area(
                placed
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .style(theme::backdrop)
            )
            .on_press(Message::CloseModal)
        )
    ]
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use daily_core::fixtures;
    use std::sync::mpsc::channel;

    fn app() -> App {
        let (sync, _) = channel();
        let (update, _) = channel();
        App::new(fixtures::snapshot(), None, Handles { sync, update })
    }

    /// Bug: with no source ever synced, Ongoing showed loading skeletons
    /// forever, also on a fresh install or with no agent connected (nothing
    /// would ever arrive).
    #[test]
    fn ongoing_empty_view_never_loads_forever() {
        use ongoing::{Empty, when_empty};
        let mut a = app();
        for s in &mut a.snap.sources {
            s.enabled = false;
            s.last_sync = None;
        }
        a.snap.declared.clear();
        a.agent_missing = true;
        assert_eq!(when_empty(&a), Empty::Nothing { connect: true });
        // Connected, but the agent declared nothing yet.
        a.agent_missing = false;
        assert_eq!(when_empty(&a), Empty::Nothing { connect: false });
        // Declared sources waiting for their first sync: loading.
        let mail = daily_core::sources::DeclaredSource::for_kind(
            daily_core::SourceKind::Mail,
            Default::default(),
        )
        .unwrap();
        a.snap.declared.push(mail);
        assert_eq!(when_empty(&a), Empty::Loading);
        // The agent was disconnected: nothing will come.
        a.agent_missing = true;
        assert_eq!(when_empty(&a), Empty::Nothing { connect: true });
        // Synced, and still nothing ongoing: the plain empty state.
        a.agent_missing = false;
        a.snap.declared[0].synced_at = Some(chrono::Utc::now());
        assert_eq!(when_empty(&a), Empty::Nothing { connect: false });
    }

    #[test]
    fn sync_event_reaches_snapshot_and_derived() {
        let mut a = app();
        let n = a.derived.mail.len();
        let mut more = fixtures::mail();
        more.push(daily_core::MailItem {
            id: "fixture-mail-9".into(),
            ..more[0].clone()
        });
        let _ = a.update(Message::Bus(Bus::Sync(SyncEvent::Mail(more))));
        assert_eq!(a.derived.mail.len(), n + 1);
    }

    /// Regression (layout-02x F): a push over the socket (JSON-RPC, as the CLI and MCP send it)
    /// reaches the open app's lists through the real handler and bus, without a restart.
    #[test]
    fn ingest_over_the_socket_shows_in_the_open_app() {
        use daily_agentlink::ControlHandler;
        let mut a = app();
        let before = a.derived.mail.len();
        let (bus, rx) = channel();
        let h =
            crate::runtime::control::handler(daily_store::Store::open_in_memory().unwrap(), bus);
        let started = std::time::Instant::now();
        let req = daily_agentlink::Request::from_rpc(
            "ingest.mail",
            Some(&daily_agentlink::ingest::sample_mail()),
        )
        .unwrap();
        let resp = h.handle(req);
        assert!(resp.ok, "{:?}", resp.error);
        let mut new_ids = Vec::new();
        while let Ok(m) = rx.try_recv() {
            if let Bus::Sync(SyncEvent::MailUpserted { new, .. }) = &m {
                new_ids.extend(new.iter().cloned());
            }
            let _ = a.update(Message::Bus(m));
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        assert_eq!(new_ids, ["msg-18c2f0a1"]);
        assert!(a.snap.mail.iter().any(|m| m.id == "msg-18c2f0a1"));
        assert_eq!(a.derived.mail.len(), before + 1);
    }

    #[test]
    fn opening_mail_evidence_reads_it_optimistically() {
        let mut a = app();
        let id = a.snap.mail[0].id.clone();
        a.snap.mail[0].unread = true;
        a.rebuild();
        let _ = a.select(Sel::Mail(0));
        assert!(!a.snap.mail[0].unread);
        assert!(
            crate::agent_req::sent()
                .iter()
                .any(|(_, r)| *r == crate::agent_req::Req::MarkRead(vec![id.clone()]))
        );
        // A stale refresh (still unread at the source) does not flip it back.
        let mut stale = a.snap.mail.clone();
        stale[0].unread = true;
        a.snap.mail = stale;
        a.rebuild();
        assert!(!a.snap.mail[0].unread);
    }

    #[test]
    fn palette_lists_matters_first_and_opens_them_on_ongoing() {
        let mut a = super::snap::demo_app(super::demo::snapshot());
        let all = a.derived.search("");
        let first = &a.derived.palette[all[0] as usize];
        assert_eq!(first.group, derived::Group::Matters);
        assert!(first.title.starts_with("Northwind pilot contract"));
        // "grid" matches a matter and raw items; the matter leads.
        let hits = a.derived.search("grid");
        assert_eq!(
            a.derived.palette[hits[0] as usize].group,
            derived::Group::Matters
        );
        let Target::Matter(i) = a.derived.palette[hits[0] as usize].target else {
            panic!("not a matter")
        };
        let _ = a.run_target(Target::Matter(i));
        assert_eq!(a.page, Page::Ongoing);
        assert_eq!(a.matter_open.as_deref(), Some("m-harbor-depot-grid"));
    }

    #[test]
    fn activity_opens_the_tray_over_the_current_page() {
        let mut a = app();
        a.page = Page::Settings;
        // Through the app's update (with its after-update hook), as iced runs it.
        let _ = super::update(&mut a, Message::Navigate(Page::Activity));
        assert_eq!(a.page, Page::Settings);
        assert!(a.tray_open());
    }

    #[test]
    fn palette_runs_targets() {
        let mut a = app();
        let _ = a.update(Message::PaletteOpen);
        assert!(matches!(a.modal, Some(Modal::Palette)));
        let _ = a.update(Message::PaletteQuery("settings".into()));
        let _ = a.update(Message::PaletteSubmit);
        assert!(a.modal.is_none());
        assert_eq!(a.page, Page::Settings);
    }

    #[test]
    fn keyboard_goes_to_nav_pages_only() {
        let mut a = app();
        let g = |a: &mut App, c: char| {
            let _ = a.update(Message::Key(keys::Press::plain(keys::K::Char('g'))));
            let _ = a.update(Message::Key(keys::Press::plain(keys::K::Char(c))));
        };
        g(&mut a, 's');
        assert_eq!(a.page, Page::Settings);
        g(&mut a, 'o');
        assert_eq!(a.page, Page::Ongoing);
        // The old list shortcuts (g m, g k, g p, g r, g d) go nowhere.
        for c in ['m', 'k', 'p', 'r', 'd'] {
            g(&mut a, c);
            assert_eq!(a.page, Page::Ongoing);
        }
    }
    #[test]
    fn ai_draft_result_saves_on_the_insight() {
        let mut a = app();
        let _ = a.open_ai(Some(Sel::Mail(0)));
        let _ = a.update(Message::AiSubmit);
        let seq = a.ai_seq;
        let _ = a.update(Message::AiEvent(seq, jobs::AiEvent::Partial("New ".into())));
        let Some(Modal::Ai(sheet)) = &a.modal else {
            panic!()
        };
        assert!(sheet.is_working());
        assert_eq!(sheet.result_text(), None, "not done while streaming");
        let mut ins = fixtures::insights()[0].clone();
        ins.draft = Some("New draft".into());
        let _ = a.update(Message::AiEvent(
            seq,
            jobs::AiEvent::Draft {
                text: "New draft".into(),
                insight: Some(ins),
            },
        ));
        assert_eq!(a.snap.insights[0].draft.as_deref(), Some("New draft"));
        let Some(Modal::Ai(sheet)) = &a.modal else {
            panic!()
        };
        assert_eq!(sheet.result_text(), Some("New draft"));
    }

    #[test]
    fn ai_plan_proposes_and_never_acts() {
        let mut a = app();
        let _ = a.open_ai(Some(Sel::Pr(0)));
        let _ = a.update(Message::AiSubmit);
        // The question went to the agent as `ask`, about this PR.
        let Some(fix::Outgoing::Ask {
            item: Some(item), ..
        }) = a.agent_out.last()
        else {
            panic!("no ask queued: {:?}", a.agent_out)
        };
        assert_eq!(item.kind, daily_core::AgentItemType::Pr);
        let page = a.page;
        let plan = daily_ai::ActionPlan {
            summary: "Review first.".into(),
            actions: vec![daily_ai::ProposedAction {
                kind: daily_ai::ActionKind::Review,
                title: "Review the PR".into(),
                detail: None,
                item: None,
                draft: None,
            }],
        };
        snap_ui3::answer_ask(&mut a, &plan);
        // Nothing happened on its own: same page, sheet still open.
        assert_eq!(a.page, page);
        assert!(matches!(a.modal, Some(Modal::Ai(_))));
        let Some(Modal::Ai(sheet)) = &a.modal else {
            panic!()
        };
        assert_eq!(sheet.result_text(), Some("Review first."));
        assert!(!sheet.is_working());
    }

    #[test]
    fn ask_answer_for_another_request_is_ignored() {
        let mut a = app();
        let _ = a.open_ai(Some(Sel::Pr(0)));
        let _ = a.update(Message::AiSubmit);
        a.agent_out.clear();
        a.agent_out.push(fix::Outgoing::Ask {
            request_id: "someone-else".into(),
            prompt: "x".into(),
            item: None,
        });
        snap_ui3::answer_ask(
            &mut a,
            &daily_ai::ActionPlan {
                summary: "no".into(),
                actions: vec![],
            },
        );
        let Some(Modal::Ai(sheet)) = &a.modal else {
            panic!()
        };
        assert!(sheet.is_working());
    }

    fn result(
        id: &str,
        kind: daily_core::AgentKind,
        status: daily_core::ResultStatus,
        proposal: Option<daily_core::Proposal>,
    ) -> daily_core::AgentResult {
        daily_core::AgentResult {
            format: Default::default(),
            request_id: id.into(),
            matter_id: None,
            error_code: None,
            kind,
            status,
            summary: None,
            draft: None,
            error: None,
            link: None,
            actions: vec![],
            proposal,
            item: None,
            received_at: chrono::Utc::now(),
        }
    }

    fn push(a: &mut App, r: daily_core::AgentResult) {
        let _ = a.update(Message::Bus(Bus::Sync(SyncEvent::AgentResult(r))));
    }

    /// What the Ongoing page shows: true when `label` is on screen.
    fn on_home(a: &App, label: &str) -> bool {
        let mut sim = iced_test::Simulator::with_size(snap::settings(), snap::SIZE, view(a));
        sim.find(label).is_ok()
    }

    /// An Ongoing page with `n` settled fixture matters (`m-0`, `m-1`, ...).
    fn home(n: usize) -> App {
        let mut a = app();
        a.snap.matters = (0..n)
            .map(|i| {
                let mut m = snap_ui3::matter();
                m.id = format!("m-{i}");
                m.title = format!("Matter {i}");
                m.priority = i as u32 + 1;
                m
            })
            .collect();
        a.rebuild();
        // Settled: the cards are in place, no entrance running.
        a.note_cards(Instant::now() - Duration::from_secs(10));
        a.page = Page::Ongoing;
        a
    }

    /// v0.10.4: an app with the agent "working" sweep running (continuous
    /// motion), drawn, and the visibility probe answering `vis`.
    fn working_app(vis: Option<bool>) -> App {
        VISIBLE.with(|c| c.set(vis));
        let mut a = home(1);
        a.drawn = true;
        let _ = super::update(&mut a, Message::DoIt(0, None));
        a.close_modal();
        a.after_update(a.page, false);
        assert!(a.clock.continuous, "a pending Do it sweeps");
        a
    }

    /// Frames run (Reduce motion, a process-wide flag other tests flip, stops
    /// ambient motion on purpose).
    fn frames(a: &App) -> bool {
        wants_frames(a) || motion::reduced()
    }

    #[test]
    fn unfocused_but_visible_keeps_animating() {
        let mut a = working_app(Some(true));
        let _ = super::update(&mut a, Message::Focus(false));
        assert!(a.clock.visible);
        assert!(frames(&a), "unfocused + visible: frames keep coming");
        // Frames keep advancing the clock (and re-probe: still visible).
        let t = a.clock.now + Duration::from_secs(1);
        let _ = super::update(&mut a, Message::Frame(t));
        assert_eq!(a.clock.now, t);
        assert!(a.clock.visible && frames(&a));
        // Live data still lands while unfocused: the minute tick rebuilds.
        let _ = super::update(&mut a, Message::Tick);
        assert!(frames(&a));
        VISIBLE.with(|c| c.set(None));
    }

    #[test]
    fn minimized_or_covered_pauses_and_resumes_when_shown() {
        // Minimized (or ⌘H, or fully covered) when focus goes.
        let mut a = working_app(Some(false));
        let _ = super::update(&mut a, Message::Focus(false));
        assert!(!a.clock.visible);
        assert!(!wants_frames(&a), "off screen: no frames");
        assert!(wants_second(&a), "a slow check waits for it to show");
        // Uncovered without being focused: the next second resumes motion.
        VISIBLE.with(|c| c.set(Some(true)));
        let _ = super::update(&mut a, Message::Second);
        assert!(a.clock.visible && frames(&a));
        // Covered while frames run: the frame probe pauses it.
        VISIBLE.with(|c| c.set(Some(false)));
        let t = Instant::now() + VISIBILITY_PROBE;
        let _ = super::update(&mut a, Message::Frame(t));
        assert!(!wants_frames(&a));
        // Focus brings it back at once.
        let _ = super::update(&mut a, Message::Focus(true));
        assert!(a.clock.visible && frames(&a));
        VISIBLE.with(|c| c.set(None));
    }

    #[test]
    fn idle_and_unfocused_is_no_redraw_loop() {
        VISIBLE.with(|c| c.set(Some(false)));
        let mut a = home(1);
        a.drawn = true;
        a.clock.tick(Instant::now() + Duration::from_secs(5));
        let _ = super::update(&mut a, Message::Focus(false));
        assert!(!a.clock.continuous);
        assert!(!wants_frames(&a), "nothing animates: no frames");
        assert!(!wants_second(&a), "and no visibility polling");
        // Unknown visibility keeps the last answer.
        VISIBLE.with(|c| c.set(None));
        let _ = super::update(&mut a, Message::Focus(false));
        assert!(!a.clock.visible);
    }

    /// v0.10.4: a matter with one proposed action carrying a draft (subject + body).
    fn home_with_draft() -> App {
        let mut a = home(1);
        a.snap.matters[0].actions = vec![daily_core::ProposalAction {
            action_id: "a1".into(),
            kind: "mail.reply".into(),
            label: "Reply to Robin".into(),
            fields: vec![
                daily_core::ActionField {
                    name: "subject".into(),
                    label: "Subject".into(),
                    kind: daily_core::FieldType::Text,
                    value: "Re: Offer".into(),
                    required: false,
                },
                daily_core::ActionField {
                    name: "body".into(),
                    label: "Message".into(),
                    kind: daily_core::FieldType::Textarea,
                    value: "Hi Robin, Thursday works.".into(),
                    required: true,
                },
            ],
            ..Default::default()
        }];
        a
    }

    fn draft_key(field: &str) -> fix::DraftKey {
        fix::DraftKey::new("m-0", "a1", field)
    }

    fn last_inputs(a: &App) -> std::collections::BTreeMap<String, String> {
        match a.agent_out.last() {
            Some(fix::Outgoing::ApproveMatter { inputs, .. }) => inputs.clone(),
            o => panic!("no matter approve: {o:?}"),
        }
    }

    fn edit_body(a: &mut App, typed: &str) {
        let _ = a.update(Message::Fix(fix::Msg::Edit(
            fix::Slot::Matter(0, 0),
            draft_key("body"),
            "Hi Robin, Thursday works.".into(),
            true,
        )));
        assert!(a.fixes.editing.is_some(), "edit mode");
        for c in typed.chars() {
            let _ = a.update(Message::Fix(fix::Msg::EditAction(
                iced::widget::text_editor::Action::Edit(iced::widget::text_editor::Edit::Insert(c)),
            )));
        }
    }

    #[test]
    fn unedited_draft_approves_unchanged() {
        let mut a = home_with_draft();
        let _ = a.update(Message::Fix(fix::Msg::ApproveMatter(0, 0)));
        assert_eq!(
            last_inputs(&a),
            [
                ("body".to_owned(), "Hi Robin, Thursday works.".to_owned()),
                ("subject".to_owned(), "Re: Offer".to_owned()),
            ]
            .into()
        );
    }

    #[test]
    fn edited_draft_is_what_gets_approved() {
        let mut a = home_with_draft();
        edit_body(&mut a, "Hey! ");
        // Esc leaves edit mode and keeps the text.
        let _ = a.update(Message::Key(keys::Press::plain(keys::K::Escape)));
        assert!(a.fixes.editing.is_none());
        let body = "Hi Robin, Thursday works.";
        assert!(a.fixes.drafts.modified(&draft_key("body"), body));
        assert_eq!(a.matter_open, None, "Esc did not also close anything");
        // A single-line field edits in place too.
        let _ = a.update(Message::Fix(fix::Msg::Field(
            draft_key("subject"),
            "Re: Offer".into(),
            "Re: Offer on Thursday".into(),
        )));
        let _ = a.update(Message::Fix(fix::Msg::ApproveMatter(0, 0)));
        let i = last_inputs(&a);
        assert_eq!(i["body"], "Hey! Hi Robin, Thursday works.");
        assert_eq!(i["subject"], "Re: Offer on Thursday");
    }

    #[test]
    fn approve_while_editing_takes_the_typed_text() {
        let mut a = home_with_draft();
        edit_body(&mut a, "Yes. ");
        let _ = a.update(Message::Fix(fix::Msg::ApproveMatter(0, 0)));
        assert_eq!(last_inputs(&a)["body"], "Yes. Hi Robin, Thursday works.");
        assert!(a.fixes.editing.is_none());
    }

    #[test]
    fn reset_restores_the_agents_draft() {
        let mut a = home_with_draft();
        edit_body(&mut a, "Nope. ");
        let _ = a.update(Message::Fix(fix::Msg::EditDone));
        let _ = a.update(Message::Fix(fix::Msg::Reset(draft_key("body"))));
        assert!(
            !a.fixes
                .drafts
                .modified(&draft_key("body"), "Hi Robin, Thursday works.")
        );
        let _ = a.update(Message::Fix(fix::Msg::ApproveMatter(0, 0)));
        assert_eq!(last_inputs(&a)["body"], "Hi Robin, Thursday works.");
    }

    #[test]
    fn a_new_draft_from_the_agent_replaces_the_edit() {
        let mut a = home_with_draft();
        edit_body(&mut a, "Old. ");
        let _ = a.update(Message::Fix(fix::Msg::EditDone));
        // The agent pushes a new revision of the draft.
        a.snap.matters[0].actions[0].fields[1].value = "Hi Robin, Friday works better.".into();
        let _ = a.update(Message::Fix(fix::Msg::ApproveMatter(0, 0)));
        assert_eq!(last_inputs(&a)["body"], "Hi Robin, Friday works better.");
    }

    fn matter_target(id: &str) -> fix::Target {
        fix::Target {
            kind: fix::Kind::Matter,
            id: id.into(),
        }
    }

    /// v0.8.0 B / v0.8.1 A: after "Do it for me" with the panel closed, the
    /// Ongoing card says "Open" and works right away, from Nod's own queued
    /// request (no agent `running` ever comes), until a terminal result;
    /// then "Do it for me" is back with the outcome.
    #[test]
    fn ongoing_card_shows_its_run_until_done_or_failed() {
        use daily_core::{AgentKind as K, ResultStatus as R};
        let fresh = || {
            let mut a = home(1);
            let _ = a.update(Message::DoIt(0, None));
            a.close_modal();
            a
        };
        let mut a = fresh();
        let rid = a.fixes.list[0].request_id.clone();
        let run = a.matter_run("m-0").expect("a run");
        assert_eq!(run.phase, RunPhase::Working);
        assert_eq!(run.request_id, rid);
        assert!(on_home(&a, names::WORKING));
        assert!(on_home(&a, "Working on it"));
        assert!(!on_home(&a, "Do it for me"));
        // "Open" opens what that request's Activity row opens.
        let _ = a.update(Message::OpenRun(run.request_id));
        assert!(matches!(a.modal, Some(Modal::Ai(_))));
        a.close_modal();
        // Done: the buttons are back, the card says how it went.
        let mut r = result(&rid, K::DoIt, R::Done, None);
        r.summary = Some("Sent the diagram to the grid operator".into());
        push(&mut a, r);
        assert_eq!(a.matter_run("m-0").map(|r| r.phase), Some(RunPhase::Done));
        assert!(on_home(&a, "Do it for me"));
        assert!(!on_home(&a, names::WORKING));
        assert!(!on_home(&a, "Working on it"));
        // Failed: the same, with the error.
        let mut a = fresh();
        let rid = a.fixes.list[0].request_id.clone();
        let mut r = result(&rid, K::DoIt, R::Failed, None);
        r.error = Some("The webhook answered HTTP 502".into());
        push(&mut a, r);
        let run = a.matter_run("m-0").expect("a run");
        assert_eq!(run.phase, RunPhase::Failed);
        assert_eq!(run.detail.as_deref(), Some("The webhook answered HTTP 502"));
        assert!(on_home(&a, "Failed"));
        assert!(on_home(&a, "Do it for me"));
        assert!(!on_home(&a, names::WORKING));
    }

    /// v0.10.4: the one-tap set follows the matter's source fields, never its
    /// tags: a tagged email matter (with a loose "issue" ref) sends "Draft a
    /// reply", a real PR sends "Summarize & review".
    #[test]
    fn one_tap_category_comes_from_the_sources() {
        use daily_core::matters::{MatterSource, MatterSourceType as S};
        let src = |kind, r: &str, url: Option<&str>| MatterSource {
            kind,
            reference: r.into(),
            label: "l".into(),
            url: url.map(Into::into),
            source_id: None,
        };
        let sent = |a: &App| match a.agent_out.last() {
            Some(fix::Outgoing::Act { prompt, .. }) => prompt.clone(),
            other => panic!("not an act: {other:?}"),
        };
        let mut a = home(2);
        a.snap.matters[0].tags = vec!["#bess".into(), "#resilion".into()];
        a.snap.matters[0].sources = vec![src(S::Issue, "#bess", None), src(S::Mail, "msg-1", None)];
        a.snap.matters[1].sources = vec![src(
            S::Pr,
            "Release",
            Some("https://code.example.com/example/app/pull/412"),
        )];
        let _ = a.update(Message::ActFor(FixSubject::Matter(0)));
        let _ = a.update(Message::Quick(0));
        assert!(sent(&a).starts_with("Draft a reply for this matter: Matter 0."));
        a.close_modal();
        let _ = a.update(Message::ActFor(FixSubject::Matter(1)));
        let _ = a.update(Message::Quick(0));
        assert!(sent(&a).starts_with("Summarize & review for this matter: Matter 1."));
    }

    /// v0.10.4: a closing Act drawer keeps its content (the chat) through the
    /// whole slide-out, then lets it go; the live app has no chat meanwhile.
    #[test]
    fn closing_drawer_keeps_its_content_until_the_slide_ends() {
        let mut a = home(2);
        a.drawn = true;
        let _ = update(&mut a, Message::ActFor(FixSubject::Matter(0)));
        assert!(a.chat.is_some() && a.modal.is_some());
        let _ = update(&mut a, Message::CloseModal);
        assert!(a.modal.is_none());
        assert!(a.chat.is_none(), "nothing acts on a closed chat");
        let c = a.closing.as_ref().expect("the drawer slides out");
        assert!(matches!(c.modal, Modal::Ai(_)));
        assert_eq!(c.chat.as_ref().map(|c| c.matter_id.as_str()), Some("m-0"));
        let since = c.since;
        // Halfway through the slide: still there, with its content.
        let _ = update(&mut a, Message::Frame(since + motion::dur::PANEL / 2));
        assert!(a.closing.as_ref().is_some_and(|c| c.chat.is_some()));
        // The slide ends: unmounted.
        let _ = update(
            &mut a,
            Message::Frame(since + motion::dur::PANEL + Duration::from_millis(1)),
        );
        assert!(a.closing.is_none());
        assert!(a.chat.is_none() && a.modal.is_none());
    }

    /// v0.10.4: reopening mid-close drops the closing snapshot and opens a
    /// live drawer (no ghost panel, the new chat is the live one).
    #[test]
    fn reopening_mid_close_opens_a_live_drawer() {
        let mut a = home(2);
        a.drawn = true;
        let _ = update(&mut a, Message::ActFor(FixSubject::Matter(0)));
        let _ = update(&mut a, Message::CloseModal);
        let since = a.closing.as_ref().map(|c| c.since).expect("closing");
        let _ = update(&mut a, Message::Frame(since + motion::dur::PANEL / 3));
        // The same matter again, and then another one.
        let _ = update(&mut a, Message::ActFor(FixSubject::Matter(0)));
        assert!(a.closing.is_none());
        assert!(matches!(a.modal, Some(Modal::Ai(_))));
        assert_eq!(a.chat.as_ref().map(|c| c.matter_id.as_str()), Some("m-0"));
        let _ = update(&mut a, Message::CloseModal);
        let _ = update(&mut a, Message::ActFor(FixSubject::Matter(1)));
        assert!(a.closing.is_none());
        assert_eq!(a.chat.as_ref().map(|c| c.matter_id.as_str()), Some("m-1"));
        // Closing the reopened drawer slides out with its own chat.
        let _ = update(&mut a, Message::CloseModal);
        assert!(a.closing.as_ref().is_some_and(|c| c.chat.is_some()));
    }

    /// v0.10.4: side panels slide out once drawn, never with Reduce motion
    /// on (they just close) and never before the first frame; the palette,
    /// help and menus always just go.
    #[test]
    fn which_panels_slide_out() {
        let ai = Modal::Ai(Box::new(ai_sheet::Sheet::new(&home(1), None)));
        assert!(slides_out(&ai, true, false));
        assert!(slides_out(&Modal::Tray, true, false));
        assert!(!slides_out(&ai, true, true));
        assert!(!slides_out(&Modal::Tray, true, true));
        assert!(!slides_out(&ai, false, false));
        assert!(!slides_out(&Modal::Palette, true, false));
        assert!(!slides_out(&Modal::Help, true, false));
    }

    /// v0.10.2: a one-tap action in Act sends exactly what typing its text
    /// and pressing Send would (same Act request, same target), the matter
    /// shows it working at once, and nothing else goes out while it is in
    /// flight (button or key 1-4).
    #[test]
    fn one_tap_action_is_a_composed_act_and_never_doubles() {
        let act = |a: &App| match a.agent_out.last() {
            Some(fix::Outgoing::Act { target, prompt, .. }) => (target.clone(), prompt.clone()),
            other => panic!("not an act: {other:?}"),
        };
        let mut a = home(2);
        let _ = a.update(Message::ActFor(FixSubject::Matter(0)));
        let want = quick::prompt(&quick::for_matter(&a.snap.matters[0])[1], "Matter 0");
        // Typed and sent.
        let mut typed = home(2);
        let _ = typed.update(Message::ActFor(FixSubject::Matter(0)));
        snap_ui3::type_into(&mut typed, &want);
        let _ = typed.update(Message::Chat(chat::Msg::Send));
        // One tap.
        let sent = a.agent_out.len();
        assert!(!a.matter_busy("m-0"));
        let _ = a.update(Message::Quick(1));
        assert_eq!(a.agent_out.len(), sent + 1);
        assert_eq!(act(&a), act(&typed));
        assert_eq!(act(&a).1, want);
        // In flight: the matter works and its turn is in the chat...
        assert!(a.matter_busy("m-0"));
        assert!(
            a.fixes
                .list
                .iter()
                .any(|f| f.prompt.as_deref() == Some(want.as_str()))
        );
        // ...and neither a second tap nor key 1 sends again.
        let _ = a.update(Message::Quick(0));
        let _ = a.update(Message::Key(keys::Press::plain(keys::K::Char('1'))));
        assert_eq!(a.agent_out.len(), sent + 1);
        a.close_modal();
        assert!(on_home(&a, names::WORKING));

        // Key 2 (composer not focused) is the second action; 5 is nothing.
        let mut b = home(2);
        let _ = b.update(Message::ActFor(FixSubject::Matter(1)));
        let n = b.agent_out.len();
        let _ = b.update(Message::Key(keys::Press::plain(keys::K::Char('5'))));
        assert_eq!(b.agent_out.len(), n);
        let _ = b.update(Message::Key(keys::Press::plain(keys::K::Char('2'))));
        assert_eq!(b.agent_out.len(), n + 1);
        let want = quick::prompt(&quick::for_matter(&b.snap.matters[1])[1], "Matter 1");
        assert_eq!(act(&b).1, want);
        // No chat open: digits do nothing.
        let mut c = home(1);
        let n = c.agent_out.len();
        let _ = c.update(Message::Key(keys::Press::plain(keys::K::Char('1'))));
        assert_eq!(c.agent_out.len(), n);
    }

    /// v0.10.4: ⌘1–⌘4 press Act's one-tap actions also while the composer
    /// has the key (a plain digit there is just typed).
    #[test]
    fn command_digits_send_one_tap_actions_while_typing() {
        let mut a = home(2);
        let _ = a.update(Message::ActFor(FixSubject::Matter(0)));
        let n = a.agent_out.len();
        let typing = |k: char, command: bool| {
            Message::Key(keys::Press {
                command,
                captured: true,
                ..keys::Press::plain(keys::K::Char(k))
            })
        };
        let _ = a.update(typing('3', false));
        assert_eq!(a.agent_out.len(), n, "a typed digit is text");
        let _ = a.update(typing('3', true));
        assert_eq!(a.agent_out.len(), n + 1);
        let want = quick::prompt(&quick::for_matter(&a.snap.matters[0])[2], "Matter 0");
        match a.agent_out.last() {
            Some(fix::Outgoing::Act { prompt, .. }) => assert_eq!(prompt, &want),
            other => panic!("not an act: {other:?}"),
        }
        // In flight: ⌘2 does not send twice.
        let _ = a.update(typing('2', true));
        assert_eq!(a.agent_out.len(), n + 1);
        // No Act open: ⌘1 is nothing.
        let mut b = home(1);
        let n = b.agent_out.len();
        let _ = b.update(typing('1', true));
        assert_eq!(b.agent_out.len(), n);
    }

    /// v0.10.4: Resolve shows `Resolved · Undo`; Undo (button or ⌘Z) puts
    /// the state, the list position and the open matter page back.
    #[test]
    fn undo_after_resolve_restores_the_exact_state() {
        use daily_core::matters::MatterState as S;
        let mut a = home(3);
        a.snap.matters[1].state = S::Waiting;
        a.rebuild();
        let before = a.snap.matters[1].clone();
        let order = shown(&a);
        let _ = a.update(Message::OpenMatter(1));
        let _ = a.update(Message::Resolve(1));
        assert_eq!(a.snap.matters[1].state, S::Done);
        let t = a.undo.as_ref().expect("toast");
        assert_eq!(t.label(), "Resolved");
        // Off the matter page meanwhile (Back), then Undo.
        let _ = a.update(Message::CloseMatter);
        let _ = a.update(Message::Undo);
        assert!(a.undo.is_none());
        assert_eq!(a.snap.matters[1].state, S::Waiting);
        assert_eq!(a.snap.matters[1].updated_at, before.updated_at);
        let _ = a.update(Message::CloseMatter);
        a.after_update(Page::Ongoing, false);
        assert_eq!(shown(&a), order, "back in its place");
        // ⌘Z does the same; a second ⌘Z has nothing left to undo.
        let s0 = a.snap.matters[0].state;
        let _ = a.update(Message::Resolve(0));
        let cz = Message::Key(keys::Press {
            command: true,
            ..keys::Press::plain(keys::K::Char('z'))
        });
        let _ = a.update(cz.clone());
        assert_eq!(a.snap.matters[0].state, s0);
        let _ = a.update(cz);
        assert_eq!(a.snap.matters[0].state, s0);
        // Quest wording.
        let _ = a.update(Message::Resolve(2));
        crate::theme::set_kind(crate::theme::Kind::Quest);
        assert_eq!(a.undo.as_ref().map(|t| t.label()), Some("Completed"));
        crate::theme::set_kind(crate::theme::Kind::Classic);
    }

    /// v0.10.4: the store side of Undo: the close record goes and the
    /// matter reads as before, with content the agent pushed meanwhile.
    #[test]
    fn undo_resolve_in_the_store_forgets_the_close() {
        use daily_core::matters::MatterState as S;
        let (d, store) = temp_store("undo-resolve");
        let mut m = snap_ui3::matter();
        m.state = S::Blocked;
        store.upsert_shared(std::slice::from_ref(&m)).unwrap();
        let t = chrono::Utc::now();
        crate::agent::close_matter_in(&store, &m.id, crate::agent::ClosedBy::User, t).unwrap();
        let mut newer = m.clone();
        newer.state = S::Done;
        newer.status = "Pushed meanwhile".into();
        store.upsert_shared(std::slice::from_ref(&newer)).unwrap();
        let shown = crate::agent::reopen_matter_in(&store, &m.id, S::Blocked, m.updated_at)
            .unwrap()
            .unwrap();
        assert_eq!(shown.state, S::Blocked);
        assert_eq!(shown.updated_at, m.updated_at);
        assert_eq!(shown.status, "Pushed meanwhile");
        assert!(crate::agent::closed_matters(&store).unwrap().is_empty());
        let _ = std::fs::remove_dir_all(d);
    }

    /// v0.10.4: Snooze shows `Snoozed · Undo`; Undo wakes it into its old
    /// place with the focus ring and the matter page back. A new action
    /// replaces the toast; after 5 s it is gone and ⌘Z does nothing.
    #[test]
    fn undo_after_snooze_and_the_toast_rules() {
        let mut a = home(3);
        let order = shown(&a);
        a.find.focus = Some("m-1".into());
        let _ = a.update(Message::OpenMatter(1));
        let _ = a.update(Message::Snooze(snooze::Msg::Menu(1)));
        let _ = a.update(Message::Snooze(snooze::Msg::Pick(
            crate::snooze::Preset::Tomorrow,
        )));
        assert!(a.is_snoozed("m-1"));
        assert!(a.matter_open.is_none(), "snoozing leaves the page");
        assert_eq!(a.undo.as_ref().map(|t| t.label()), Some("Snoozed"));
        let _ = a.update(Message::Undo);
        assert!(!a.is_snoozed("m-1"));
        assert_eq!(a.matter_open.as_deref(), Some("m-1"));
        assert_eq!(a.find.focus.as_deref(), Some("m-1"));
        let _ = a.update(Message::CloseMatter);
        a.after_update(Page::Ongoing, false);
        assert_eq!(shown(&a), order);
        // One toast at a time: a resolve replaces the snooze toast.
        let _ = a.update(Message::Snooze(snooze::Msg::Menu(0)));
        let _ = a.update(Message::Snooze(snooze::Msg::Pick(
            crate::snooze::Preset::Hour,
        )));
        let _ = a.update(Message::Resolve(2));
        assert_eq!(a.undo.as_ref().map(|t| t.label()), Some("Resolved"));
        let _ = a.update(Message::Undo);
        assert!(a.is_snoozed("m-0"), "only the last action is undone");
        // Expired: the tick drops it, Undo is a no-op.
        let _ = a.update(Message::Resolve(2));
        if let Some(t) = &mut a.undo {
            t.since -= undo::WINDOW;
        }
        a.clock.now = Instant::now();
        assert!(undo::view(&a).is_none());
        let _ = a.update(Message::Tick);
        assert!(a.undo.is_none());
        let _ = a.update(Message::Undo);
        assert_eq!(
            a.snap.matters[2].state,
            daily_core::matters::MatterState::Done
        );
    }

    /// v0.10.4: the ready pill is one click: Message::Restart asks the
    /// updater to install (it re-checks, swaps and relaunches).
    #[test]
    fn update_pill_restart_installs_in_one_click() {
        let (sync, _s) = channel();
        let (update, rx) = channel();
        let mut a = App::new(fixtures::snapshot(), None, Handles { sync, update });
        a.update = daily_updater::UpdateState::Ready {
            version: "0.10.4".parse().unwrap(),
        };
        assert!(shell::update_pill(&a).is_some());
        let _ = a.update(Message::Restart);
        assert!(matches!(rx.try_recv(), Ok(UpdateAction::Install)));
        a.update = daily_updater::UpdateState::Downloading {
            version: "0.10.4".parse().unwrap(),
        };
        assert!(
            shell::update_pill(&a).is_none(),
            "no space while downloading"
        );
    }

    /// v0.8.1 A: every kind of request on a matter works the card from the
    /// moment Nod queues it, with no agent result at all: act (the matter
    /// chat), ask about the matter, ask from its chat, approve of a matter
    /// action. A request on another matter leaves the card alone.
    #[test]
    fn every_request_on_a_matter_works_its_card_from_enqueue() {
        let working =
            |a: &App, m: &str| a.matter_run(m).map(|r| r.phase) == Some(RunPhase::Working);
        // Act through the matter chat.
        let mut a = home(2);
        let _ = a.update(Message::ActFor(FixSubject::Matter(0)));
        snap_ui3::type_into(&mut a, "Ask legal for the redline today");
        let _ = a.update(Message::Chat(chat::Msg::Send));
        a.close_modal();
        assert!(working(&a, "m-0"));
        assert!(a.matter_run("m-1").is_none(), "another matter is untouched");
        assert!(on_home(&a, names::WORKING));
        // Ask about the matter (item), and an ask from its chat (no item).
        let mut a = home(2);
        let id = a.fixes.next_id();
        a.send(fix::Outgoing::Ask {
            request_id: id,
            prompt: "What is left here?".into(),
            item: Some(matter_target("m-1")),
        });
        assert!(working(&a, "m-1"));
        assert!(a.matter_run("m-0").is_none());
        let mut a = home(2);
        a.chat = Some(chat::Chat::open("m-0".into(), "Matter 0".into()));
        let id = a.fixes.next_id();
        a.send(fix::Outgoing::Ask {
            request_id: id,
            prompt: "Who owns this?".into(),
            item: None,
        });
        assert!(working(&a, "m-0"));
        // Approve of a matter action.
        let mut a = home(2);
        let id = a.fixes.next_id();
        a.send(fix::Outgoing::ApproveMatter {
            request_id: id,
            matter_id: "m-1".into(),
            action_id: "a1".into(),
            inputs: Default::default(),
        });
        assert!(working(&a, "m-1"));
        assert!(a.matter_run("m-0").is_none());
        // Approve of a proposed action on a do_it card.
        let mut a = home(1);
        let _ = a.update(Message::DoIt(0, None));
        let rid = a.fixes.list[0].request_id.clone();
        let u = snap_ui3::fix_update(&rid, false, 0);
        let p = daily_core::Proposal {
            summary: u.summary.clone().unwrap_or_default(),
            actions: u.actions.clone(),
            proposed_at: None,
        };
        use daily_core::{AgentKind as K, ResultStatus as R};
        push(&mut a, result(&rid, K::DoIt, R::NeedsYou, Some(p)));
        assert_eq!(
            a.matter_run("m-0").map(|r| r.phase),
            Some(RunPhase::NeedsYou)
        );
        let _ = a.update(Message::Fix(fix::Msg::Approve(0, 1)));
        a.close_modal();
        assert!(working(&a, "m-0"), "the approve works the card");
    }

    /// v0.8.1 A: a needs_you result ends the working state (the run stopped
    /// and waits on the user); so does the timeout with no result at all.
    #[test]
    fn needs_you_and_the_timeout_end_the_working_state() {
        use daily_core::{AgentKind as K, ResultStatus as R};
        let mut a = home(1);
        let id = a.fixes.next_id();
        let rid = a.send(fix::Outgoing::Act {
            request_id: id,
            target: matter_target("m-0"),
            prompt: "Draft the reply".into(),
        });
        assert_eq!(
            a.matter_run("m-0").map(|r| r.phase),
            Some(RunPhase::Working)
        );
        let mut r = result(&rid, K::Act, R::NeedsYou, None);
        r.summary = Some("Which address should the reply go to?".into());
        push(&mut a, r);
        let run = a.matter_run("m-0").expect("a run");
        assert_eq!(run.phase, RunPhase::NeedsYou);
        assert_eq!(
            run.detail.as_deref(),
            Some("Which address should the reply go to?")
        );
        assert!(on_home(&a, "Needs you"));
        assert!(!on_home(&a, names::WORKING));
        // No answer at all: working until the timeout, then normal.
        let mut a = home(1);
        let id = a.fixes.next_id();
        let rid = a.send(fix::Outgoing::Act {
            request_id: id,
            target: matter_target("m-0"),
            prompt: "Draft the reply".into(),
        });
        let e = a
            .tray
            .list
            .iter_mut()
            .find(|e| e.request_id == rid)
            .unwrap();
        e.created_at -= chrono::Duration::from_std(RUN_TIMEOUT - Duration::from_secs(60)).unwrap();
        assert_eq!(
            a.matter_run("m-0").map(|r| r.phase),
            Some(RunPhase::Working)
        );
        let e = a
            .tray
            .list
            .iter_mut()
            .find(|e| e.request_id == rid)
            .unwrap();
        e.created_at -= chrono::Duration::minutes(2);
        assert!(a.matter_run("m-0").is_none());
        assert!(!on_home(&a, "Working on it"));
        assert!(on_home(&a, "Do it for me"));
    }

    /// v0.8.3: the rarity aura animates from inside its widget on each
    /// redraw: 60 frames produce no app message and no new layout.
    #[test]
    fn aura_animates_without_messages_or_relayout() {
        let mut a = home(4);
        for (m, r) in a.snap.matters.iter_mut().zip([
            daily_core::matters::Rarity::Common,
            daily_core::matters::Rarity::Rare,
            daily_core::matters::Rarity::Epic,
            daily_core::matters::Rarity::Legendary,
        ]) {
            m.rarity = r;
        }
        a.rebuild();
        snap::draw_once(&a);
        assert!(
            a.card_rects.borrow().len() >= 4,
            "cards recorded where drawn"
        );
        let mut sim = iced_test::Simulator::with_size(snap::settings(), snap::SIZE, view(&a));
        let laid = aura::LAYOUTS.with(std::cell::Cell::get);
        assert!(laid > 0);
        let t0 = Instant::now();
        for f in 0..60u64 {
            let now = t0 + Duration::from_millis(f * 16);
            let _ = sim.simulate([iced::Event::Window(iced::window::Event::RedrawRequested(
                now,
            ))]);
            let _ = sim.snapshot(&crate::theme::theme());
        }
        assert_eq!(
            aura::LAYOUTS.with(std::cell::Cell::get),
            laid,
            "no relayout per frame"
        );
        assert!(
            sim.into_messages().next().is_none(),
            "no app message per frame"
        );
    }

    /// v0.9.0 Quest markers: yellow "?" = proposed actions to approve,
    /// grey "?" = the agent is working, yellow "!" = the user is needed,
    /// grey "!" = waiting on others, none for a done matter.
    #[test]
    fn quest_marker_follows_what_the_card_needs() {
        use daily_core::matters::MatterState as S;
        use marker::{Glyph as G, Marker, Tone as T};
        let mk = |glyph, tone| Some(Marker { glyph, tone });
        let at = |a: &App| marker::of(a, &a.snap.matters[0]);
        // Active with open steps / an offer: the user is needed.
        let mut a = home(1);
        a.snap.matters[0].state = S::Active;
        assert_eq!(at(&a), mk(G::Exclaim, T::Ready));
        // Blocked on the user.
        a.snap.matters[0].state = S::Blocked;
        assert_eq!(at(&a), mk(G::Exclaim, T::Ready));
        // Waiting on others (even with steps listed).
        a.snap.matters[0].state = S::Waiting;
        assert_eq!(at(&a), mk(G::Exclaim, T::Waiting));
        a.snap.matters[0].do_it = None;
        for st in &mut a.snap.matters[0].next_steps {
            st.done = true;
        }
        assert_eq!(at(&a), mk(G::Exclaim, T::Waiting));
        // Done: no marker.
        a.snap.matters[0].state = S::Done;
        assert_eq!(at(&a), None);
        // The agent is working: grey "?".
        let mut a = home(1);
        let _ = a.update(Message::DoIt(0, None));
        a.close_modal();
        assert_eq!(at(&a), mk(G::Question, T::Waiting));
        // Proposed actions back: yellow "?" (turn in).
        use daily_core::{AgentKind as K, ResultStatus as R};
        let rid = a.fixes.list[0].request_id.clone();
        let u = snap_ui3::fix_update(&rid, false, 0);
        let p = daily_core::Proposal {
            summary: u.summary.clone().unwrap_or_default(),
            actions: u.actions.clone(),
            proposed_at: None,
        };
        push(&mut a, result(&rid, K::DoIt, R::NeedsYou, Some(p)));
        assert_eq!(at(&a), mk(G::Question, T::Ready));
        // Colours (v0.10.4): gold #ffe100 -> orange #ff8e00, a grey ramp, dark outline.
        let rgb = |c: iced::Color| {
            (
                (c.r * 255.0).round() as u8,
                (c.g * 255.0).round() as u8,
                (c.b * 255.0).round() as u8,
            )
        };
        let (top, bottom) = marker::ramp(T::Ready);
        assert_eq!(
            (rgb(top), rgb(bottom)),
            ((0xff, 0xe1, 0x00), (0xff, 0x8e, 0x00))
        );
        let (top, bottom) = marker::ramp(T::Waiting);
        assert_eq!(
            (rgb(top), rgb(bottom)),
            ((0xbc, 0xbc, 0xbc), (0x89, 0x89, 0x89))
        );
        assert_eq!(rgb(marker::OUTLINE), (0x1a, 0x10, 0x00));
    }

    fn shown(a: &App) -> Vec<String> {
        ongoing::split(a)
            .0
            .iter()
            .map(|&i| a.snap.matters[i as usize].id.clone())
            .collect()
    }

    fn push_matters(a: &mut App, ms: Vec<daily_core::matters::Matter>) {
        a.snap.matters = ms;
        a.rebuild();
        a.after_update(Page::Ongoing, a.modal.is_some());
    }

    /// v0.8.1 B: the Ongoing order follows the agent's priority (ties by
    /// id) and nothing else: identical pushes and polls, updated_at and
    /// status changes, and a working card leave it alone.
    #[test]
    fn ongoing_order_changes_only_with_priority_or_membership() {
        use daily_core::matters::MatterState as S;
        let mut a = home(4);
        // Ties on equal priority: by id, whatever the push order.
        let mut ms = a.snap.matters.clone();
        for m in &mut ms {
            m.priority = 5;
        }
        ms.reverse();
        push_matters(&mut a, ms.clone());
        let first = shown(&a);
        assert_eq!(first, ["m-0", "m-1", "m-2", "m-3"]);
        // 50 identical pushes and polls.
        for _ in 0..50 {
            push_matters(&mut a, ms.clone());
            let _ = update(&mut a, Message::Tick);
            assert_eq!(shown(&a), first);
        }
        // updated_at and status changes (and a working card) do not reorder.
        let mut ms2 = ms.clone();
        for (i, m) in ms2.iter_mut().enumerate() {
            m.updated_at = chrono::Utc::now() - chrono::Duration::minutes(i as i64 * 7);
            m.status = format!("Status {i}");
        }
        ms2[1].state = S::Blocked;
        push_matters(&mut a, ms2.clone());
        let _ = update(&mut a, Message::DoIt(2, None));
        a.close_modal();
        assert_eq!(shown(&a), first);
        // A priority change does.
        let m3 = ms2.iter_mut().find(|m| m.id == "m-3").unwrap();
        m3.priority = 1;
        push_matters(&mut a, ms2.clone());
        assert_eq!(shown(&a), ["m-3", "m-0", "m-1", "m-2"]);
        // So do cards coming and going.
        ms2.retain(|m| m.id != "m-1");
        push_matters(&mut a, ms2.clone());
        assert_eq!(shown(&a), ["m-3", "m-0", "m-2"]);
    }

    /// v0.8.1 B: no reorder while the pointer is over the cards or a panel
    /// is open; the new order applies once the pointer left and the panel
    /// closed. Cards that leave go at once, new ones wait at the end.
    #[test]
    fn ongoing_order_waits_for_the_pointer_and_panels() {
        let mut a = home(3);
        assert_eq!(shown(&a), ["m-0", "m-1", "m-2"]);
        let mut ms = a.snap.matters.clone();
        ms[2].priority = 0;
        // Pointer over the cards: held.
        let _ = update(&mut a, Message::CardsHover(true));
        push_matters(&mut a, ms.clone());
        assert_eq!(shown(&a), ["m-0", "m-1", "m-2"]);
        // ...also while a panel opens over it after the pointer left.
        let _ = update(&mut a, Message::ActFor(FixSubject::Matter(0)));
        let _ = update(&mut a, Message::CardsHover(false));
        assert_eq!(shown(&a), ["m-0", "m-1", "m-2"]);
        // A card leaves at once; a new one waits at the end.
        let mut new = snap_ui3::matter();
        new.id = "m-new".into();
        new.priority = 0;
        ms.retain(|m| m.id != "m-1");
        ms.push(new);
        push_matters(&mut a, ms.clone());
        assert_eq!(shown(&a), ["m-0", "m-2", "m-new"]);
        // Panel closed, pointer gone: the agent's order.
        a.close_modal();
        let _ = update(&mut a, Message::Tick);
        assert_eq!(shown(&a), ["m-2", "m-new", "m-0"]);
    }

    /// The real case (v0.5.0 bugs): Do it for me -> 3 actions; approve two,
    /// dismiss one; results arrive per action AND per approve/dismiss; the
    /// agent re-pushes a1 as "proposed". Once all settled, asking again is new.
    #[test]
    fn do_it_approve_dismiss_replay_ends_done_and_reopen_shows_it() {
        use daily_core::{ActionStatus as S, AgentKind as K, ResultStatus as R};
        let mut a = app();
        a.snap.matters = vec![snap_ui3::matter()];
        let _ = a.update(Message::DoIt(0, None));
        let rid = a.fixes.list[0].request_id.clone();
        let u = snap_ui3::fix_update(&rid, false, 0);
        let proposal = daily_core::Proposal {
            summary: u.summary.clone().unwrap_or_default(),
            actions: u.actions.clone(),
            proposed_at: None,
        };
        push(
            &mut a,
            result(&rid, K::DoIt, R::NeedsYou, Some(proposal.clone())),
        );
        assert_eq!(a.tray.list[0].state, tray::State::NeedsYou);
        // a2 (reply) and a3 (Arc note) approved, a1 dismissed: shown at once.
        let _ = a.update(Message::Fix(fix::Msg::Approve(0, 1)));
        let _ = a.update(Message::Fix(fix::Msg::Approve(0, 2)));
        let _ = a.update(Message::Fix(fix::Msg::Dismiss(0, Some(0))));
        let st = |a: &App, i: usize| match &a.fixes.list[0].state {
            fix::State::Proposal { actions, .. } => actions[i].status,
            _ => panic!("no proposal"),
        };
        assert_eq!(
            (st(&a, 0), st(&a, 1), st(&a, 2)),
            (S::Dismissed, S::Approved, S::Approved)
        );
        let ops: Vec<String> = a.tray.list[1..]
            .iter()
            .map(|e| e.request_id.clone())
            .collect();
        assert_eq!(ops.len(), 3);
        // The approve for a3 completes on its own result.
        push(&mut a, result(&ops[1], K::Approve, R::Done, None));
        assert_eq!(st(&a, 2), S::Done);
        // Per-action upsert on the original request: a1 still "proposed"
        // (stale), a2 sent with a link.
        let mut p2 = proposal.clone();
        p2.actions[0].status = S::Proposed;
        p2.actions[1].status = S::Sent;
        p2.actions[1].link = Some("https://example.invalid/mail/thread/7".into());
        p2.actions[2].status = S::Proposed;
        push(&mut a, result(&rid, K::DoIt, R::Done, Some(p2)));
        push(&mut a, result(&ops[0], K::Approve, R::Done, None));
        push(&mut a, result(&ops[2], K::Dismiss, R::Ok, None));
        assert_eq!(
            (st(&a, 0), st(&a, 1), st(&a, 2)),
            (S::Dismissed, S::Sent, S::Done)
        );
        assert_eq!(a.tray.list[0].state, tray::State::Done);
        // Every action settled: the request is resolved, so Do it for me
        // again asks anew instead of reopening it (v0.5.3 dismiss bug).
        assert!(a.fixes.list[0].resolved());
        let sent = a.agent_out.len();
        a.close_modal();
        let _ = a.update(Message::DoIt(0, None));
        assert_eq!(a.agent_out.len(), sent + 1);
        assert!(matches!(
            a.agent_out.last(),
            Some(fix::Outgoing::DoIt { request_id, .. }) if *request_id != rid
        ));
    }

    /// The sent do_it requests so far.
    fn do_its(a: &App) -> usize {
        a.agent_out
            .iter()
            .filter(|o| matches!(o, fix::Outgoing::DoIt { .. }))
            .count()
    }

    /// v0.10.5 bug 1 (a) + addendum 2: the first click on an idle matter
    /// starts one run, shows it working at once (card locked, "Open") and
    /// opens the drawer; clicking the offer again (card, footer, drawer
    /// header, a step) only opens the drawer at the run, never a new do_it.
    #[test]
    fn offer_click_while_running_opens_the_drawer_and_sends_nothing() {
        let mut a = home(1);
        let id = a.snap.matters[0].id.clone();
        assert_eq!(a.offer(&id, false), Offer::Send);
        let _ = a.update(Message::DoIt(0, None));
        assert_eq!(do_its(&a), 1);
        let rid = a.fixes.list[0].request_id.clone();
        // Optimistic: working from the click, the offer locked, drawer open.
        assert!(a.matter_busy(&id));
        assert_eq!(a.offer(&id, false), Offer::Working(rid.clone()));
        assert_eq!(a.offer(&id, true), Offer::Working(rid.clone()));
        assert!(a.chat.as_ref().is_some_and(|c| c.matter_id == id));
        assert!(matches!(a.modal, Some(Modal::Ai(_))));
        a.close_modal();
        a.chat = None;
        assert!(on_home(&a, names::WORKING));
        assert!(!on_home(&a, names::REVIEW));
        for _ in 0..3 {
            let _ = a.update(Message::DoIt(0, None));
            assert!(a.chat.as_ref().is_some_and(|c| c.matter_id == id));
            assert_eq!(a.chat_focus.as_deref(), Some(rid.as_str()));
            a.close_modal();
            a.chat = None;
        }
        let _ = a.update(Message::DoIt(0, Some(0)));
        assert_eq!(do_its(&a), 1, "no second do_it while one is in flight");
        assert_eq!(a.agent_out.len(), 1);
        assert!(a.chat.is_some());
    }

    /// v0.10.5 bug 1 (b) + addendum 1: a needs_you reply (here a question,
    /// no actions) or a pending proposal on the matter: the offer reads
    /// "Review" and opens the drawer at it, never a new do_it.
    #[test]
    fn offer_click_on_needs_you_or_proposal_opens_the_drawer() {
        use daily_core::{AgentKind as K, ResultStatus as R};
        let mut a = home(1);
        let id = a.snap.matters[0].id.clone();
        let _ = a.update(Message::DoIt(0, None));
        let rid = a.fixes.list[0].request_id.clone();
        let mut r = result(&rid, K::DoIt, R::NeedsYou, None);
        r.summary = Some("Which battery should I order?".into());
        push(&mut a, r);
        assert_eq!(a.offer(&id, false), Offer::Review(rid.clone()));
        a.close_modal();
        a.chat = None;
        assert!(on_home(&a, names::REVIEW));
        let _ = a.update(Message::DoIt(0, None));
        assert_eq!(do_its(&a), 1);
        assert!(a.chat.as_ref().is_some_and(|c| c.matter_id == id));
        assert_eq!(a.chat_focus.as_deref(), Some(rid.as_str()));

        // A proposal still waiting on Approve / Dismiss: the same.
        let mut b = app();
        b.snap.matters = vec![snap_ui3::matter()];
        let _ = b.update(Message::DoIt(0, None));
        let rid = b.fixes.list[0].request_id.clone();
        let u = snap_ui3::fix_update(&rid, false, 0);
        let p = daily_core::Proposal {
            summary: u.summary.clone().unwrap_or_default(),
            actions: u.actions.clone(),
            proposed_at: None,
        };
        push(&mut b, result(&rid, K::DoIt, R::NeedsYou, Some(p)));
        assert!(b.fixes.has_proposed(0));
        b.close_modal();
        b.chat = None;
        let _ = b.update(Message::DoIt(0, None));
        assert_eq!(do_its(&b), 1);
        assert!(b.chat.is_some());
    }

    /// v0.10.5 bug 2: a result for the matter open in the drawer lands at
    /// once: the card stops "working" and shows the reply, no reopen.
    #[test]
    fn a_result_for_the_open_drawer_ends_working_at_once() {
        use daily_core::{AgentKind as K, ResultStatus as R};
        let mut a = app();
        a.snap.matters = vec![snap_ui3::matter()];
        let id = a.snap.matters[0].id.clone();
        let _ = a.update(Message::DoIt(0, None));
        assert!(a.chat.is_some());
        let rid = a.fixes.list[0].request_id.clone();
        assert!(matches!(a.fixes.list[0].state, fix::State::Pending));
        let mut r = result(&rid, K::DoIt, R::NeedsYou, None);
        r.summary = Some("Which battery should I order?".into());
        push(&mut a, r);
        // Still open, now showing the question: nothing works any more.
        assert!(a.chat.as_ref().is_some_and(|c| c.matter_id == id));
        assert!(matches!(
            &a.fixes.list[0].state,
            fix::State::Proposal { summary, .. } if summary == "Which battery should I order?"
        ));
        assert!(!a.matter_busy(&id));
        // Done without a summary also ends the wait.
        let mut b = app();
        b.snap.matters = vec![snap_ui3::matter()];
        let _ = b.update(Message::DoIt(0, None));
        let rid = b.fixes.list[0].request_id.clone();
        push(&mut b, result(&rid, K::DoIt, R::Done, None));
        assert!(!matches!(b.fixes.list[0].state, fix::State::Pending));
        assert!(!b.matter_busy(&b.snap.matters[0].id.clone()));
    }

    /// v0.10.8: a proactive proposal (no Do it for me pressed, no request
    /// sent) flips the idle card to Review live; still two buttons; Review
    /// opens Accept/Dismiss without sending a do_it; Accept goes out once;
    /// a dismissed one never flashes back; unknown matters are ignored.
    #[test]
    fn a_cold_proactive_proposal_is_ready_on_the_card() {
        use daily_core::{AgentKind as K, ResultStatus as R};
        let mut a = home(2);
        let id = a.snap.matters[0].id.clone();
        assert_eq!(a.offer(&id, false), Offer::Send);
        let idle = options::face(&a, 0).unwrap();
        assert_eq!(idle.buttons.len(), 2);
        assert_ne!(idle.buttons[0], names::REVIEW);
        let u = snap_ui3::fix_update("proactive-7", false, 0);
        let p = daily_core::Proposal {
            summary: "Ask the supplier for the delivery date.".into(),
            actions: u.actions.clone(),
            proposed_at: None,
        };
        let mut r = result("proactive-7", K::DoIt, R::NeedsYou, Some(p));
        r.matter_id = Some(id.clone());
        r.summary = Some("Ask the supplier for the delivery date.".into());
        push(&mut a, r.clone());
        assert_eq!(a.offer(&id, false), Offer::Review("proactive-7".into()));
        let face = options::face(&a, 0).unwrap();
        assert_eq!(
            face.buttons,
            vec![names::REVIEW.to_owned(), options::OPTIONS.to_owned()]
        );
        assert_eq!(face.status, Some(options::Status::Proposal));
        assert!(on_home(&a, names::REVIEW));
        // The other card is untouched.
        assert_eq!(a.offer(&a.snap.matters[1].id.clone(), false), Offer::Send);
        // Review: the drawer at the proposal, no do_it sent.
        let _ = a.update(Message::DoIt(0, None));
        assert_eq!(do_its(&a), 0);
        assert_eq!(a.chat_focus.as_deref(), Some("proactive-7"));
        let fi = a
            .fixes
            .list
            .iter()
            .position(|f| f.request_id == "proactive-7")
            .unwrap();
        assert_eq!(a.fixes.list[fi].label, fix::READY);
        assert!(a.fixes.has_proposed(fi));
        // Accept twice: one approve, for the proactive request.
        let _ = a.update(Message::Fix(fix::Msg::Approve(fi, 0)));
        let _ = a.update(Message::Fix(fix::Msg::Approve(fi, 0)));
        let approves: Vec<_> = a
            .agent_out
            .iter()
            .filter_map(|o| match o {
                fix::Outgoing::Approve { request_id, .. } => Some(request_id.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(approves, vec!["proactive-7".to_owned()]);

        // Dismiss on another card's proactive offer: it stays dismissed when
        // the same push arrives again.
        let mut b = home(1);
        let id = b.snap.matters[0].id.clone();
        let mut r2 = r.clone();
        r2.matter_id = Some(id.clone());
        r2.request_id = "proactive-8".into();
        push(&mut b, r2.clone());
        assert_eq!(b.offer(&id, false), Offer::Review("proactive-8".into()));
        let _ = b.update(Message::Fix(fix::Msg::Dismiss(0, None)));
        assert_eq!(b.offer(&id, false), Offer::Send);
        push(&mut b, r2);
        assert_eq!(b.offer(&id, false), Offer::Send, "never flashes back");
        assert_eq!(options::face(&b, 0).unwrap().buttons.len(), 2);

        // A proposal for a matter not on the list: nothing, no crash.
        let mut c = home(1);
        let mut r3 = r;
        r3.request_id = "proactive-9".into();
        r3.matter_id = Some("m-nowhere".into());
        push(&mut c, r3);
        assert!(c.fixes.list.is_empty());
        assert_eq!(c.offer(&c.snap.matters[0].id.clone(), false), Offer::Send);
    }

    /// v0.10.10: "Ask for changes" in the proposal review (the drawer, not
    /// the Quest Log card, which keeps two buttons). Empty never sends, Esc
    /// cancels; Send makes exactly one request with the proposal reference
    /// and the instruction; the old proposal is superseded (not dismissed),
    /// the card works, and the revised proposal is Review, accepted once.
    #[test]
    fn ask_for_changes_supersedes_and_the_revision_is_reviewed() {
        use daily_core::{AgentKind as K, ResultStatus as R};
        use iced::widget::text_editor::{Action, Edit};
        theme::set_kind(theme::Kind::Quest);
        let mut a = home(1);
        a.look = theme::Kind::Quest;
        let id = a.snap.matters[0].id.clone();
        let u = snap_ui3::fix_update("proactive-5", false, 0);
        let p = daily_core::Proposal {
            summary: "Ask the supplier for the delivery date.".into(),
            actions: u.actions.clone(),
            proposed_at: None,
        };
        let mut r = result("proactive-5", K::DoIt, R::NeedsYou, Some(p));
        r.matter_id = Some(id.clone());
        push(&mut a, r);
        assert_eq!(a.offer(&id, false), Offer::Review("proactive-5".into()));
        let face = options::face(&a, 0).unwrap();
        assert_eq!(face.buttons.len(), 2);
        assert!(!face.buttons.iter().any(|b| b == fix::ASK_CHANGES));
        // Review opens the drawer with Accept / Dismiss / Ask for changes.
        let _ = a.update(Message::DoIt(0, None));
        let fi = a
            .fixes
            .list
            .iter()
            .position(|f| f.request_id == "proactive-5")
            .unwrap();
        assert!(on_home(&a, fix::ASK_CHANGES));
        let asks = |a: &App| {
            a.agent_out
                .iter()
                .filter(|o| matches!(o, fix::Outgoing::AskChanges { .. }))
                .count()
        };
        let n = a.agent_out.len();
        let slot = fix::Slot::Fix(fi, 0);
        let type_in = |a: &mut App, t: &str| {
            let _ = a.update(Message::Fix(fix::Msg::ReviseEdit(Action::Edit(
                Edit::Paste(std::sync::Arc::new(t.to_owned())),
            ))));
        };
        // Empty (or blank) cannot be sent.
        let _ = a.update(Message::Fix(fix::Msg::ReviseAsk(slot)));
        assert!(on_home(
            &a,
            "Enter sends · Shift+Enter new line · Esc cancels"
        ));
        let _ = a.update(Message::Fix(fix::Msg::ReviseSend));
        type_in(&mut a, "   ");
        let _ = a.update(Message::Fix(fix::Msg::ReviseSend));
        assert_eq!(a.agent_out.len(), n);
        assert!(a.fixes.revising.is_some(), "still open");
        // Esc cancels without sending.
        type_in(&mut a, "Make it shorter");
        let _ = a.update(Message::Key(keys::Press {
            captured: true,
            ..keys::Press::plain(keys::K::Escape)
        }));
        assert!(a.fixes.revising.is_none());
        assert_eq!(a.agent_out.len(), n);
        assert!(a.fixes.has_proposed(fi), "nothing changed");
        // Send: exactly one request, with the proposal and the instruction.
        let _ = a.update(Message::Fix(fix::Msg::ReviseAsk(slot)));
        type_in(&mut a, "  Make it shorter  ");
        let _ = a.update(Message::Fix(fix::Msg::ReviseSend));
        let _ = a.update(Message::Fix(fix::Msg::ReviseSend));
        assert_eq!(a.agent_out.len(), n + 1);
        assert_eq!(asks(&a), 1);
        let Some(fix::Outgoing::AskChanges {
            request_id: rid,
            target,
            owner,
            action_id,
            instruction,
        }) = a.agent_out.last().cloned()
        else {
            panic!("not an ask for changes: {:?}", a.agent_out.last());
        };
        assert_eq!(
            owner,
            crate::agent::ActionOwner::Request("proactive-5".into())
        );
        assert_eq!(action_id, u.actions[0].action_id);
        assert_eq!(instruction, "Make it shorter");
        assert_eq!(target.id, id);
        match &a.agent_out.last().unwrap().to_request() {
            crate::agent::Request::AskChanges { .. } => {}
            other => panic!("{other:?}"),
        }
        assert_eq!(
            a.agent_out.last().unwrap().to_request().kind(),
            K::Act,
            "an existing request kind"
        );
        // The old proposal: superseded (greyed, with the instruction), never dismissed.
        let fix::State::Proposal { actions, .. } = &a.fixes.list[fi].state else {
            panic!("no proposal");
        };
        assert!(
            actions
                .iter()
                .all(|x| x.status == fix::ActionStatus::Superseded)
        );
        assert!(!a.fixes.has_proposed(fi));
        assert!(on_home(&a, "Changes asked: Make it shorter"));
        // The card works on the revision (one run), then shows Review.
        assert_eq!(a.offer(&id, false), Offer::Working(rid.clone()));
        assert_eq!(options::face(&a, 0).unwrap().buttons.len(), 2);
        let mut r2 = result(
            &rid,
            K::Act,
            R::NeedsYou,
            Some(daily_core::Proposal {
                summary: "A shorter mail".into(),
                actions: u.actions.clone(),
                proposed_at: None,
            }),
        );
        r2.matter_id = Some(id.clone());
        push(&mut a, r2);
        assert_eq!(a.offer(&id, false), Offer::Review(rid.clone()));
        let face = options::face(&a, 0).unwrap();
        assert_eq!(
            face.buttons,
            vec![names::REVIEW.to_owned(), options::OPTIONS.to_owned()]
        );
        let ri = a
            .fixes
            .list
            .iter()
            .position(|f| f.request_id == rid)
            .unwrap();
        assert!(a.fixes.has_proposed(ri));
        let _ = a.update(Message::Fix(fix::Msg::Approve(ri, 0)));
        let _ = a.update(Message::Fix(fix::Msg::Approve(ri, 0)));
        let approves: Vec<_> = a
            .agent_out
            .iter()
            .filter_map(|o| match o {
                fix::Outgoing::Approve { request_id, .. } => Some(request_id.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(approves, vec![rid]);
        assert_eq!(asks(&a), 1);
        theme::set_kind(theme::Kind::Classic);
    }

    /// v0.10.10: Ask for changes on a matter's own action: one request
    /// about that action, which is superseded (not dismissed).
    #[test]
    fn ask_for_changes_on_a_matter_action() {
        use iced::widget::text_editor::{Action, Edit};
        let mut a = home(1);
        a.snap.matters[0].actions = vec![daily_core::ProposalAction {
            action_id: "x1".into(),
            label: "Reply to the installer".into(),
            kind: "mail.reply".into(),
            ..Default::default()
        }];
        a.rebuild();
        let id = a.snap.matters[0].id.clone();
        let n = a.agent_out.len();
        let _ = a.update(Message::Fix(fix::Msg::ReviseAsk(fix::Slot::Matter(0, 0))));
        let _ = a.update(Message::Fix(fix::Msg::ReviseSend));
        assert_eq!(a.agent_out.len(), n, "empty is never sent");
        let _ = a.update(Message::Fix(fix::Msg::ReviseEdit(Action::Edit(
            Edit::Paste(std::sync::Arc::new(
                "Send it to the site owner instead".into(),
            )),
        ))));
        let _ = a.update(Message::Fix(fix::Msg::ReviseSend));
        let _ = a.update(Message::Fix(fix::Msg::ReviseSend));
        assert_eq!(a.agent_out.len(), n + 1);
        assert!(matches!(
            a.agent_out.last(),
            Some(fix::Outgoing::AskChanges { owner: crate::agent::ActionOwner::Matter(m), action_id, .. })
                if *m == id && action_id == "x1"
        ));
        let st = a.fixes.matter_status_of(&id, &a.snap.matters[0].actions[0]);
        assert_eq!(st, fix::ActionStatus::Superseded);
        assert!(a.matter_busy(&id));
        // "Run again" (here: offline, nothing stored) re-sends the same full
        // request, never the instruction alone.
        let Some(fix::Outgoing::AskChanges {
            request_id: first,
            owner,
            action_id,
            instruction,
            ..
        }) = a.agent_out.last().cloned()
        else {
            panic!("no ask for changes");
        };
        let fi = a
            .fixes
            .list
            .iter()
            .position(|f| f.request_id == first)
            .unwrap();
        let _ = a.update(Message::Fix(fix::Msg::Retry(fi)));
        assert_eq!(a.agent_out.len(), n + 2);
        match a.agent_out.last() {
            Some(fix::Outgoing::AskChanges {
                request_id,
                owner: o,
                action_id: x,
                instruction: i,
                ..
            }) => {
                assert_ne!(request_id, &first);
                assert_eq!((o, x, i), (&owner, &action_id, &instruction));
            }
            other => panic!("not the full request again: {other:?}"),
        }
        assert!(matches!(
            a.agent_out.last().unwrap().to_request(),
            crate::agent::Request::AskChanges { .. }
        ));
        // And again (the card was re-keyed): still the full request.
        let _ = a.update(Message::Fix(fix::Msg::Retry(fi)));
        assert!(matches!(
            a.agent_out.last(),
            Some(fix::Outgoing::AskChanges { .. })
        ));
        // Re-pushed unchanged: still superseded here; changed: Review again.
        let same = a.snap.matters[0].actions[0].clone();
        assert_eq!(
            a.fixes.matter_status_of(&id, &same),
            fix::ActionStatus::Superseded
        );
        let mut changed = same.clone();
        changed.label = "Reply to the installer, shorter".into();
        assert_eq!(
            a.fixes.matter_status_of(&id, &changed),
            fix::ActionStatus::Proposed
        );
    }

    /// v0.10.8: a brand-new Quest user with nothing connected.
    fn fresh_quest() -> App {
        let mut a = app();
        a.snap = Snapshot::default();
        a.first_run = first_run::State::new(false);
        a.look = theme::Kind::Quest;
        a.agent_missing = true;
        a.rebuild();
        a
    }

    fn shows(a: &App, label: &str) -> bool {
        let mut sim = iced_test::Simulator::with_size(snap::settings(), snap::SIZE, view(a));
        let found = sim.find(label).is_ok();
        theme::set_kind(theme::Kind::Classic);
        found
    }

    /// (a) A brand-new empty Quest: the guide, not an empty Quest Log nor
    /// the first-run screen; Classic keeps its first-run screen.
    #[test]
    fn onboarding_shows_for_a_brand_new_quest_user() {
        let a = fresh_quest();
        assert!(a.guide_shown());
        for l in [guide::TITLE, guide::COPY, guide::WAITING, guide::SKIP] {
            assert!(shows(&a, l), "{l}");
        }
        assert!(!shows(&a, "Connect your local agent"));
        assert!(!a.guide.visible(false, true));
        let mut c = fresh_quest();
        c.look = theme::Kind::Classic;
        assert!(!c.guide_shown());
        assert!(shows(&c, "Connect your local agent"));
        // Step 1: the prompt lands on the clipboard; the guide stays.
        let mut a = fresh_quest();
        let _ = a.update(Message::Guide(guide::Msg::Prompt(Ok("prompt".into()))));
        assert!(a.guide.copied && a.guide_shown());
    }

    /// (b) Existing users never see it: matters, a configured agent, or a
    /// finished setup / data on upgrade (migrated and persisted).
    #[test]
    fn onboarding_never_shows_for_existing_users() {
        let mut a = fresh_quest();
        a.snap.matters = vec![snap_ui3::matter()];
        assert!(!a.guide_shown());
        let mut b = fresh_quest();
        b.agent_missing = false;
        assert!(!b.guide_shown());
        let d = std::env::temp_dir().join(format!("nod-ui-onb-b-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        crate::onboarding::set_path_for_tests(Some(d.join("onboarding.json")));
        for f in [
            |a: &mut App| a.snap.setup_complete = true,
            |a: &mut App| a.snap.matters = vec![snap_ui3::matter()],
            |a: &mut App| a.snap.mail = fixtures::snapshot().mail,
            |a: &mut App| a.agent_missing = false,
        ] {
            let mut c = fresh_quest();
            f(&mut c);
            c.load_guide();
            assert_eq!(c.guide.done, Some(crate::onboarding::Done::Migrated));
            // Even if everything were later emptied, it stays gone.
            c.snap = Snapshot::default();
            c.agent_missing = true;
            assert!(!c.guide_shown());
        }
        // Nothing at all: a new user, not migrated.
        let mut n = fresh_quest();
        n.load_guide();
        assert_eq!(n.guide.done, None);
        assert!(n.guide_shown());
        crate::onboarding::set_path_for_tests(None);
        let _ = std::fs::remove_dir_all(d);
    }

    /// (c) The first contact (a CLI call, or pushed matters) flips it to
    /// Connected!, then "Open Quest Log" lands in the Quest Log for good.
    #[test]
    fn first_contact_connects_then_lands_in_the_quest_log() {
        for contact in [
            Message::Bus(Bus::AgentContact),
            Message::Bus(Bus::Sync(SyncEvent::MattersUpserted {
                items: vec![snap_ui3::matter()],
                new: Vec::new(),
            })),
        ] {
            let mut a = fresh_quest();
            let _ = a.update(contact);
            assert_eq!(a.guide.done, Some(crate::onboarding::Done::Connected));
            assert!(a.guide_shown(), "Connected! stays up until the user lands");
            assert!(shows(&a, guide::CONNECTED));
            assert!(shows(&a, guide::LAND));
            assert!(!shows(&a, guide::WAITING));
            let _ = a.update(Message::Guide(guide::Msg::Land));
            assert!(!a.guide_shown());
            assert!(!a.first_run.is_first_run());
            assert_eq!(a.page, Page::Ongoing);
            // No onboarding sheet pops up instead.
            a.offer_onboarding();
            assert!(a.modal.is_none());
        }
    }

    /// (d) Skip for now: straight to the Quest Log, and it never comes back
    /// (also not after a restart).
    #[test]
    fn skip_persists() {
        let mut a = fresh_quest();
        let _ = a.update(Message::Guide(guide::Msg::Skip));
        assert_eq!(a.guide.done, Some(crate::onboarding::Done::Skipped));
        assert!(!a.guide_shown());
        assert!(!a.first_run.is_first_run());
        a.offer_onboarding();
        assert!(a.modal.is_none());
        // Restart: the saved flag keeps it away.
        let d = std::env::temp_dir().join(format!("nod-ui-onb-d-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        crate::onboarding::set_path_for_tests(Some(d.join("onboarding.json")));
        crate::onboarding::save(crate::onboarding::Done::Skipped).unwrap();
        let mut b = fresh_quest();
        b.load_guide();
        assert!(!b.guide_shown());
        assert!(!b.first_run.is_first_run(), "no first-run screen either");
        crate::onboarding::set_path_for_tests(None);
        let _ = std::fs::remove_dir_all(d);
    }

    /// (e) Settings > Bot setup guide re-opens it with the current status.
    #[test]
    fn settings_reopens_the_guide() {
        let mut a = fresh_quest();
        let _ = a.update(Message::Guide(guide::Msg::Skip));
        a.page = Page::Settings;
        assert!(shows(&a, guide::SETTINGS_ENTRY));
        let _ = a.update(Message::Guide(guide::Msg::Reopen));
        assert!(a.guide_shown());
        assert!(shows(&a, guide::WAITING));
        assert!(shows(&a, guide::CLOSE));
        let _ = a.update(Message::Guide(guide::Msg::Close));
        assert!(!a.guide_shown());
        assert_eq!(a.page, Page::Settings);
        // Connected meanwhile: the same steps, status Connected!
        a.agent_missing = false;
        let _ = a.update(Message::Guide(guide::Msg::Reopen));
        assert!(shows(&a, guide::CONNECTED));
        // Classic Settings has no such entry (pixel-identical).
        let mut c = app();
        c.page = Page::Settings;
        assert!(!shows(&c, guide::SETTINGS_ENTRY));
    }

    /// v0.10.5 bug 1 (c): Accept on a proposed action clicked twice sends
    /// one approve; the dispatch itself also drops a repeat in flight (card
    /// action and matter action alike).
    #[test]
    fn accept_twice_sends_one_approve() {
        use daily_core::{AgentKind as K, ResultStatus as R};
        let approves = |a: &App| {
            a.agent_out
                .iter()
                .filter(|o| {
                    matches!(
                        o,
                        fix::Outgoing::Approve { .. } | fix::Outgoing::ApproveMatter { .. }
                    )
                })
                .count()
        };
        let mut a = app();
        a.snap.matters = vec![snap_ui3::matter()];
        let _ = a.update(Message::DoIt(0, None));
        let rid = a.fixes.list[0].request_id.clone();
        let u = snap_ui3::fix_update(&rid, false, 0);
        let p = daily_core::Proposal {
            summary: u.summary.clone().unwrap_or_default(),
            actions: u.actions.clone(),
            proposed_at: None,
        };
        push(&mut a, result(&rid, K::DoIt, R::NeedsYou, Some(p)));
        let _ = a.update(Message::Fix(fix::Msg::Approve(0, 1)));
        let _ = a.update(Message::Fix(fix::Msg::Approve(0, 1)));
        assert_eq!(approves(&a), 1);
        // Accept all (the steps offer) twice: one do_it.
        let before = do_its(&a);
        let _ = a.update(Message::DoIt(0, None));
        let _ = a.update(Message::DoIt(0, None));
        assert_eq!(do_its(&a), before);

        // Dispatch level: the same approve handed over twice goes once.
        let Some(out) = a
            .agent_out
            .iter()
            .find(|o| matches!(o, fix::Outgoing::Approve { .. }))
            .cloned()
        else {
            panic!("no approve")
        };
        let first = a.send(out.clone());
        let again = a.send(out);
        assert_eq!(first, again);
        assert_eq!(approves(&a), 1);
        let m = fix::Outgoing::ApproveMatter {
            request_id: "local-m1".into(),
            matter_id: "m-x".into(),
            action_id: "a1".into(),
            inputs: Default::default(),
        };
        let m2 = fix::Outgoing::ApproveMatter {
            request_id: "local-m2".into(),
            matter_id: "m-x".into(),
            action_id: "a1".into(),
            inputs: Default::default(),
        };
        let one = a.send(m);
        let two = a.send(m2);
        assert_eq!(one, two);
        assert_eq!(approves(&a), 2);
        // Its run failed: approving again is allowed.
        push(&mut a, result(&one, K::Approve, R::Failed, None));
        let m3 = fix::Outgoing::ApproveMatter {
            request_id: "local-m3".into(),
            matter_id: "m-x".into(),
            action_id: "a1".into(),
            inputs: Default::default(),
        };
        let _ = a.send(m3);
        assert_eq!(approves(&a), 3);
    }

    fn temp_store(tag: &str) -> (std::path::PathBuf, daily_store::Store) {
        let d = std::env::temp_dir().join(format!("nod-ui-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let s = daily_store::Store::open(&d.join("cache.db")).unwrap();
        (d, s)
    }

    /// v0.8.0: ticking the last open step closes the matter in the store;
    /// the window shows it done right away (re-read like `agent::matter`).
    #[test]
    fn ticking_the_last_step_shows_the_matter_done_at_once() {
        use daily_core::matters::{Matter, MatterState};
        let (d, store) = temp_store("tick");
        let mut a = app();
        let m = snap_ui3::matter();
        store.upsert_shared(std::slice::from_ref(&m)).unwrap();
        a.snap.matters = vec![m.clone()];
        for (si, sid) in m.next_steps.iter().map(|s| s.id.clone()).enumerate() {
            let _ = a.update(Message::StepToggle(0, si as u32));
            crate::agent::tick_step_in(&store, &m.id, &sid, true, chrono::Utc::now()).unwrap();
        }
        // Before the re-read the window still had it open.
        assert_ne!(a.snap.matters[0].state, MatterState::Done);
        let mut v = store.get_many::<Matter>(&[m.id.as_str()]).unwrap();
        store.apply_step_ticks(&mut v).unwrap();
        a.show_matter(v.pop().unwrap());
        assert_eq!(a.snap.matters[0].state, MatterState::Done);
        assert!(!ongoing::actionable(&a, &a.snap.matters[0]));
        let _ = std::fs::remove_dir_all(d);
    }

    /// "Mark resolved": the matter shows done at once and is no longer for
    /// the user; in the store the close is the user's and sticks.
    #[test]
    fn mark_resolved_closes_the_matter() {
        use daily_core::matters::MatterState;
        let mut a = app();
        a.snap.matters = vec![snap_ui3::matter()];
        assert!(ongoing::actionable(&a, &a.snap.matters[0]));
        let _ = a.update(Message::Resolve(0));
        assert_eq!(a.snap.matters[0].state, MatterState::Done);
        assert!(!ongoing::actionable(&a, &a.snap.matters[0]));
        // Already resolved: nothing more happens.
        let _ = a.update(Message::Resolve(0));
        assert_eq!(a.snap.matters[0].state, MatterState::Done);
        // The store side (what the button calls when live).
        let (d, store) = temp_store("resolve");
        let m = snap_ui3::matter();
        store.upsert_shared(std::slice::from_ref(&m)).unwrap();
        let shown = crate::agent::close_matter_in(
            &store,
            &m.id,
            crate::agent::ClosedBy::User,
            chrono::Utc::now(),
        )
        .unwrap()
        .unwrap();
        assert_eq!(shown.state, MatterState::Done);
        assert!(
            crate::agent::closed_matters(&store)
                .unwrap()
                .contains_key(&m.id)
        );
        let _ = std::fs::remove_dir_all(d);
    }

    /// v0.8.2: Esc on the full-page matter view goes back to Ongoing; with
    /// a sheet open, Esc closes the sheet first and the matter stays.
    #[test]
    fn esc_on_the_matter_page_returns_to_ongoing() {
        let esc = || Message::Key(keys::Press::plain(keys::K::Escape));
        let mut a = app();
        a.snap.matters = vec![snap_ui3::matter()];
        let _ = a.update(Message::OpenMatter(0));
        assert!(a.matter_open.is_some());
        // A sheet on top: Esc closes it, the matter stays open.
        a.modal = Some(Modal::Help);
        let _ = a.update(esc());
        assert!(a.modal.is_none());
        assert!(a.matter_open.is_some());
        // A focused field keeps its Esc.
        let _ = a.update(Message::Key(keys::Press {
            captured: true,
            ..keys::Press::plain(keys::K::Escape)
        }));
        assert!(a.matter_open.is_some());
        // Now Esc goes back to the list.
        let _ = a.update(esc());
        assert!(a.matter_open.is_none());
        assert_eq!(a.page, Page::Ongoing);
        // On the list, Esc does nothing more.
        let _ = a.update(esc());
        assert_eq!(a.page, Page::Ongoing);
    }

    fn steps_app() -> App {
        let mut a = app();
        let mut m = snap_ui3::matter();
        m.next_steps.push(daily_core::matters::NextStep {
            id: "s3".into(),
            text: "Book the meter swap".into(),
            ..m.next_steps[0].clone()
        });
        a.snap.matters = vec![m];
        a
    }

    /// The last do_it's run ends (done), so the matter is idle again.
    fn finish_last_do_it(a: &mut App) {
        use daily_core::{AgentKind as K, ResultStatus as R};
        let Some(rid) = a.agent_out.last().map(|o| o.request_id().to_owned()) else {
            panic!("nothing sent")
        };
        push(a, result(&rid, K::DoIt, R::Done, None));
    }

    fn sent_steps(a: &App) -> Vec<String> {
        match a.agent_out.last() {
            Some(fix::Outgoing::DoIt { step_ids, .. }) => step_ids.clone(),
            o => panic!("no do_it: {o:?}"),
        }
    }

    /// v0.8.0: the left boxes pick steps; only those go to the agent.
    #[test]
    fn do_selected_sends_only_the_selected_steps() {
        let mut a = steps_app();
        let _ = a.update(Message::StepSelect(0, 0));
        let _ = a.update(Message::StepSelect(0, 2));
        let _ = a.update(Message::StepSelect(0, 1));
        let _ = a.update(Message::StepSelect(0, 1)); // unselected again
        let _ = a.update(Message::DoIt(0, None));
        assert_eq!(sent_steps(&a), vec!["s1".to_owned(), "s3".to_owned()]);
        // On the wire as params.step_ids.
        let Some(out) = a.agent_out.last().cloned() else {
            panic!("nothing sent")
        };
        assert!(matches!(
            out.to_request(),
            crate::agent::Request::DoIt { ref step_ids, .. } if step_ids.len() == 2
        ));
        // Sent: the selection is cleared; nothing picked = all open steps.
        assert!(a.step_select.is_empty());
        a.close_modal();
        // Single flight (v0.10.5): the next one goes once this one is done.
        finish_last_do_it(&mut a);
        let _ = a.update(Message::DoIt(0, None));
        assert_eq!(sent_steps(&a), vec!["s1", "s2", "s3"]);
    }

    /// "Mark done" on the right toggles both ways; done steps can't be
    /// picked and are never sent.
    #[test]
    fn done_steps_are_marked_on_the_right_and_left_out() {
        let mut a = steps_app();
        let _ = a.update(Message::StepSelect(0, 1));
        let _ = a.update(Message::StepToggle(0, 1));
        assert!(ongoing::step_done(&a, &a.snap.matters[0], 1));
        let _ = a.update(Message::StepToggle(0, 1));
        assert!(!ongoing::step_done(&a, &a.snap.matters[0], 1));
        let _ = a.update(Message::StepToggle(0, 1));
        // Selected before it was marked done: not sent.
        let _ = a.update(Message::StepSelect(0, 2));
        // Done: picking it does nothing.
        let _ = a.update(Message::StepSelect(0, 1));
        // s2 was picked before it was marked done: it no longer counts.
        assert_eq!(a.selected_steps(0), vec!["s3"]);
        let _ = a.update(Message::DoIt(0, None));
        assert_eq!(sent_steps(&a), vec!["s3"]);
        // Nothing picked: every step not done.
        a.close_modal();
        finish_last_do_it(&mut a);
        let _ = a.update(Message::DoIt(0, None));
        assert_eq!(sent_steps(&a), vec!["s1", "s3"]);
    }

    /// v0.10.9: Quest's matter page has ONE box per step, on the left: it
    /// marks the step done and open again. No picking, no "Mark done"
    /// column, no hint; "Do all for me" sends the open steps, "Do this" one.
    #[test]
    fn quest_step_rows_have_one_box_that_marks_done() {
        use crate::theme::{Kind, set_kind};
        let mut a = steps_app();
        let mid = a.snap.matters[0].id.clone();
        let _ = a.update(Message::OpenMatter(0));
        // A pick left over from Classic never narrows what Quest sends.
        a.step_select.insert((mid.clone(), "s2".into()));
        a.look = Kind::Quest;
        set_kind(Kind::Quest);
        for gone in [
            "Mark done",
            "Select steps on the left to send only those.",
            "Only the selected steps go to your agent.",
        ] {
            assert!(!on_page(&a, gone), "{gone}");
        }
        assert!(on_page(&a, names::do_selected(0).as_str()));
        assert!(on_page(&a, ongoing::DO_THIS));
        // Picking is gone: the message does nothing in Quest.
        let _ = a.update(Message::StepSelect(0, 2));
        assert!(!a.step_select.contains(&(mid.clone(), "s3".into())));
        // The box: done, then open again; kept as the user's own tick.
        let _ = a.update(Message::StepToggle(0, 1));
        assert!(ongoing::step_done(&a, &a.snap.matters[0], 1));
        assert_eq!(
            a.step_overrides.get(&(mid.clone(), "s2".into())),
            Some(&true)
        );
        let _ = a.update(Message::StepToggle(0, 1));
        assert!(!ongoing::step_done(&a, &a.snap.matters[0], 1));
        assert_eq!(
            a.step_overrides.get(&(mid.clone(), "s2".into())),
            Some(&false)
        );
        let _ = a.update(Message::StepToggle(0, 0));
        // "Do this" on a step: just that step (the first open one is s2).
        let mut sim = iced_test::Simulator::with_size(snap::settings(), snap::SIZE, view(&a));
        assert!(sim.click(ongoing::DO_THIS).is_ok());
        let msgs: Vec<Message> = sim.into_messages().collect();
        assert!(
            msgs.iter().any(|m| matches!(m, Message::DoIt(0, Some(1)))),
            "{msgs:?}"
        );
        let _ = a.update(Message::DoIt(0, Some(1)));
        assert_eq!(sent_steps(&a), vec!["s2"]);
        a.close_modal();
        finish_last_do_it(&mut a);
        // "Do all for me": every open step, never the done one (s1).
        let _ = a.update(Message::OpenMatter(0));
        let _ = a.update(Message::DoIt(0, None));
        assert_eq!(sent_steps(&a), vec!["s2", "s3"]);
        set_kind(Kind::Classic);
    }

    fn on_page(a: &App, l: &str) -> bool {
        iced_test::Simulator::with_size(snap::settings(), snap::SIZE, view(a))
            .find(l)
            .is_ok()
    }

    /// v0.10.9 Bug 1: a long multi-line Done reply (> 2000 chars, bullets,
    /// paragraphs) survives `ingest agent` -> the store -> the activity
    /// list -> the matter page whole: no cut, no "…", every bullet; the card
    /// still flattens it to one line.
    #[test]
    fn long_done_text_survives_ingest_to_matter_page_whole() {
        use crate::theme::Kind;
        let store = daily_store::Store::open_in_memory().unwrap();
        let mut a = app();
        a.snap.matters = vec![snap_ui3::matter()];
        let mid = a.snap.matters[0].id.clone();
        let rid = crate::agent::request_in(
            &store,
            crate::agent::Request::DoIt {
                matter: daily_core::matters::MatterRef {
                    id: mid.clone(),
                    step_id: None,
                },
                prompt: None,
                step_ids: Vec::new(),
            },
            chrono::Utc::now() - chrono::Duration::minutes(2),
        )
        .unwrap();
        let bullets: Vec<String> = (1..=16)
            .map(|i| {
                format!(
                    "Item {i}: ask the depot owner about cabinet slot {i} and confirm \
                     the morning visit window with the installer crew"
                )
            })
            .collect();
        let first = "Status: the questions went to the grid operator on Monday. \
                     The installer answered the same day and the revised diagram is out.";
        let last = "Closing note: nothing else waits on you until the operator replies \
                    with a date for the meter swap at the harbor depot.";
        let long = format!(
            "{first}\n\nNext steps, in order:\n\n{}\n\n{last}",
            bullets
                .iter()
                .map(|b| format!("- {b}"))
                .collect::<Vec<_>>()
                .join("\n")
        );
        assert!(long.chars().count() > 2000, "{}", long.chars().count());
        let ans = serde_json::json!({"schema": "v1", "source": "agent", "items": [{
            "request_id": rid, "kind": "do_it", "status": "done",
            "matter_id": mid, "summary": long,
        }]});
        let ev = std::cell::RefCell::new(Vec::new());
        let out = crate::ingest::ingest_agent(&store, &ans, &|e| ev.borrow_mut().push(e)).unwrap();
        assert_eq!(out["new"], 1, "{out}");
        // Stored whole.
        let stored = crate::agent::stored_result(&store, &rid).unwrap();
        assert_eq!(stored.summary.as_deref(), Some(long.as_str()));
        // Reloaded from the store (as after a restart), then the live event.
        a.tray.load(
            crate::agent::activity_in(&store, chrono::Utc::now()).unwrap(),
            Instant::now(),
        );
        let run = a.matter_run(&mid).expect("run");
        assert_eq!(run.phase, RunPhase::Done);
        assert_eq!(run.detail.as_deref(), Some(long.as_str()));
        for e in ev.into_inner() {
            let _ = a.update(Message::Bus(Bus::Sync(e)));
        }
        let run = a.matter_run(&mid).expect("run");
        assert_eq!(run.detail.as_deref(), Some(long.as_str()));
        // What the matter page renders: every paragraph and bullet, whole.
        let blocks = ongoing::status_blocks(&a, &long, &rid);
        let list = blocks
            .iter()
            .find_map(|b| match b {
                rich::Block::List { items, .. } => Some(items.len()),
                _ => None,
            })
            .expect("a list");
        assert_eq!(list, bullets.len());
        let text = rich::plain(&blocks);
        for l in std::iter::once(first)
            .chain(bullets.iter().map(String::as_str))
            .chain([last])
        {
            assert!(text.contains(l), "missing: {l}");
        }
        assert!(!text.contains('…') && !text.contains("..."));
        // The card line stays one line.
        let card = rich::line(&long, rich::Format::Markdown);
        assert!(card.iter().all(|s| !s.text.contains('\n')));
        // Drawn in both looks with its "Done" label.
        let _ = a.update(Message::OpenMatter(0));
        for k in [Kind::Quest, Kind::Classic] {
            a.look = k;
            assert!(on_page(&a, "Done"), "{k:?}");
        }
    }

    /// Priority bug 2 (v0.5.3): dismissing actions in the matter chat left
    /// the matter soft-locked. Replay with fabricated ids: proposal ->
    /// dismiss (with and without comment) -> Do it for me sends a NEW do_it
    /// (no reuse of the settled request), and the Act chat still sends.
    #[test]
    fn dismiss_never_locks_the_matter() {
        use daily_core::{ActionStatus as S, AgentKind as K, ResultStatus as R};
        let mut a = app();
        a.snap.matters = vec![snap_ui3::matter()];
        let _ = a.update(Message::DoIt(0, None));
        let rid = a.fixes.list[0].request_id.clone();
        let u = snap_ui3::fix_update(&rid, false, 0);
        let n = u.actions.len();
        let proposal = daily_core::Proposal {
            summary: u.summary.clone().unwrap_or_default(),
            actions: u.actions.clone(),
            proposed_at: None,
        };
        push(&mut a, result(&rid, K::DoIt, R::NeedsYou, Some(proposal)));
        // First action: Dismiss, type a reason, Enter.
        let _ = a.update(Message::Fix(fix::Msg::DismissAsk(fix::Slot::Fix(0, 0))));
        let _ = a.update(Message::Fix(fix::Msg::DismissComment(
            "  Already called him  ".into(),
        )));
        let _ = a.update(Message::Fix(fix::Msg::DismissConfirm(true)));
        assert!(matches!(
            a.agent_out.last(),
            Some(fix::Outgoing::Dismiss { comment: Some(c), .. }) if c == "Already called him"
        ));
        // The rest: Dismiss, then Esc (no comment).
        for i in 1..n {
            let _ = a.update(Message::Fix(fix::Msg::DismissAsk(fix::Slot::Fix(0, i))));
            let _ = a.update(Message::Fix(fix::Msg::DismissComment("x".into())));
            let _ = a.update(Message::Key(keys::Press {
                captured: true,
                ..keys::Press::plain(keys::K::Escape)
            }));
            assert!(matches!(
                a.agent_out.last(),
                Some(fix::Outgoing::Dismiss { comment: None, .. })
            ));
        }
        assert!(a.fixes.dismissing.is_none());
        assert!(a.fixes.list[0].resolved());
        let st: Vec<S> = match &a.fixes.list[0].state {
            fix::State::Proposal { actions, .. } => actions.iter().map(|x| x.status).collect(),
            _ => panic!("no proposal"),
        };
        assert!(st.iter().all(|x| *x == S::Dismissed));
        // Do it for me again: a new request, not the dismissed card.
        a.close_modal();
        let sent = a.agent_out.len();
        let _ = a.update(Message::DoIt(0, None));
        assert_eq!(a.agent_out.len(), sent + 1);
        assert!(matches!(
            a.agent_out.last(),
            Some(fix::Outgoing::DoIt { request_id, .. }) if *request_id != rid
        ));
        // The Act chat still sends.
        a.close_modal();
        let _ = a.update(Message::ActFor(FixSubject::Matter(0)));
        let Some(c) = &mut a.chat else {
            panic!("no chat")
        };
        c.content = iced::widget::text_editor::Content::with_text("Try a phone call instead");
        let sent = a.agent_out.len();
        let _ = a.update(Message::Chat(chat::Msg::Send));
        assert_eq!(a.agent_out.len(), sent + 1);
    }

    /// A push removes one card and swaps two: the leaver fades out in its
    /// old slot first (old order kept), then the rest glide from where they
    /// were drawn, then all is at rest.
    #[test]
    fn cards_leave_then_glide_from_their_measured_places() {
        let mut a = app();
        a.snap = demo::snapshot();
        a.rebuild();
        let t = Instant::now();
        a.note_cards(t - Duration::from_secs(10));
        a.drawn = true;
        let order = a.card_layout.clone();
        assert!(order.len() >= 3);
        for (i, id) in order.iter().enumerate() {
            let r = iced::Rectangle::new(
                iced::Point::new(0.0, i as f32 * 300.0),
                iced::Size::new(500.0, 280.0),
            );
            a.note_rect(id, r);
        }
        let idx = |a: &App, id: &str| a.snap.matters.iter().position(|m| m.id == id).unwrap();
        let (x, y) = (idx(&a, &order[0]), idx(&a, &order[1]));
        let px = a.snap.matters[x].priority;
        a.snap.matters[x].priority = a.snap.matters[y].priority + 1;
        a.snap.matters[y].priority = px;
        let gone = idx(&a, &order[2]);
        let gone_id = a.snap.matters.remove(gone).id;
        a.rebuild();
        a.note_cards(t);
        assert_eq!(a.card_leaving.len(), 1);
        assert_eq!(a.card_leaving[0].id, gone_id);
        assert_eq!(a.card_prev, order);
        // 0-200 ms: the leaver fades, nothing moves yet.
        a.clock.now = t + motion::dur::EXIT / 2;
        assert!(a.card_exit().is_some_and(|p| p > 0.0 && p < 1.0));
        // Then the swapped card glides from its measured old place.
        a.clock.now = t + motion::dur::EXIT + motion::dur::REORDER / 4;
        assert!(a.card_exit().is_none());
        match a.card_move(&order[1]) {
            Some((p, CardFrom::Rect(r))) => {
                assert!(p > 0.0 && p < 1.0);
                assert_eq!(r.y, 300.0);
            }
            other => panic!("expected a measured glide, got {other:?}"),
        }
        a.clock.now = t + Duration::from_secs(2);
        assert!(a.card_move(&order[1]).is_none());
    }

    /// v0.5.3: every Activity row opens something.
    #[test]
    fn activity_rows_open_their_matter_card_settings_or_answer() {
        use daily_core::AgentKind as K;
        use daily_core::matters::ActivityState as A;
        let act = tray::tests::activity;
        let mut a = app();
        a.snap.matters = vec![snap_ui3::matter()];
        let mid = a.snap.matters[0].id.clone();
        let mut item = act("fix-item", K::Fix, A::Done, None, 8);
        let mail = fix::Target {
            kind: fix::Kind::Mail,
            id: "mail-1".into(),
        };
        item.item = Some(mail.clone());
        item.target = daily_core::matters::RowTarget::Item {
            item: mail,
            request_id: "fix-item".into(),
        };
        a.tray.load(
            vec![
                act("act-m", K::Act, A::NeedsYou, Some(&mid), 20),
                act("sync-1", K::Sync, A::Done, None, 15),
                act("ask-1", K::Ask, A::Done, None, 10),
                item,
            ],
            Instant::now(),
        );
        let row = |a: &App, id: &str| a.tray.list.iter().position(|e| e.request_id == id).unwrap();
        // A matter request: its Act chat, at that request.
        let _ = a.update(Message::Tray(tray::Msg::Row(row(&a, "act-m"))));
        assert!(matches!(a.modal, Some(Modal::Ai(_))));
        assert_eq!(
            a.chat.as_ref().map(|c| c.matter_id.as_str()),
            Some(mid.as_str())
        );
        assert_eq!(a.chat_focus.as_deref(), Some("act-m"));
        // An item request: its card (rebuilt; no new request).
        let sent = a.agent_out.len();
        let _ = a.update(Message::Tray(tray::Msg::Row(row(&a, "fix-item"))));
        match &a.modal {
            Some(Modal::Ai(s)) => {
                let fi = s.fix.expect("card");
                assert_eq!(a.fixes.list[fi].request_id, "fix-item");
            }
            _ => panic!("card not open"),
        }
        assert_eq!(a.agent_out.len(), sent);
        // Sync now: Settings.
        let _ = a.update(Message::Tray(tray::Msg::Row(row(&a, "sync-1"))));
        assert!(a.modal.is_none());
        assert_eq!(a.page, Page::Settings);
        // A question: its answer expands in the tray.
        a.modal = Some(Modal::Tray);
        let i = row(&a, "ask-1");
        let _ = a.update(Message::Tray(tray::Msg::Row(i)));
        assert_eq!(a.tray.expanded, Some(i));
        // Keyboard: Enter opens the focused row, Delete dismisses it.
        a.tray.focus = Some(row(&a, "ask-1"));
        let _ = a.update(Message::Key(keys::Press::plain(keys::K::Delete)));
        assert!(a.tray.list.iter().all(|e| e.request_id != "ask-1"));
    }

    /// An old failed approve can be dismissed: hidden, no request sent.
    /// A row that still proposes actions also dismisses them at the agent.
    #[test]
    fn dismiss_is_local_except_for_still_proposed_actions() {
        use daily_core::AgentKind as K;
        use daily_core::matters::ActivityState as A;
        let act = tray::tests::activity;
        let mut a = app();
        a.tray.load(
            vec![
                act("approve-old", K::Approve, A::Failed, None, 18 * 60),
                act("act-open", K::Act, A::NeedsYou, Some("m-a"), 5),
            ],
            Instant::now(),
        );
        let sent = a.agent_out.len();
        let i = a
            .tray
            .list
            .iter()
            .position(|e| e.request_id == "approve-old")
            .unwrap();
        let _ = a.update(Message::Tray(tray::Msg::Dismiss(i)));
        assert!(a.tray.list.iter().all(|e| e.request_id != "approve-old"));
        assert_eq!(a.agent_out.len(), sent, "dismissing a row sends nothing");
        assert_eq!(a.tray.badge(), 1);
        let i = a
            .tray
            .list
            .iter()
            .position(|e| e.request_id == "act-open")
            .unwrap();
        let _ = a.update(Message::Tray(tray::Msg::Dismiss(i)));
        assert!(a.tray.list.iter().all(|e| e.request_id != "act-open"));
        assert!(matches!(
            a.agent_out.last(),
            Some(fix::Outgoing::Dismiss { request_id, action_id: None, .. }) if request_id == "act-open"
        ));
        assert_eq!(a.tray.count(tray::State::NeedsYou), 0);
    }

    #[test]
    fn sync_now_runs_until_its_result_and_a_failure_offers_retry() {
        use daily_core::{AgentKind as K, ResultStatus as R};
        let mut a = app();
        let _ = a.update(Message::SyncNow);
        let id = a.sync_now.request_id.clone().unwrap();
        push(&mut a, result(&id, K::Sync, R::Running, None));
        assert_eq!(a.sync_gate(Instant::now()), sync_now::Gate::Running);
        push(&mut a, result(&id, K::Sync, R::Failed, None));
        assert_eq!(a.sync_gate(Instant::now()), sync_now::Gate::Failed);
        assert!(
            a.sync_now.finished.is_none(),
            "no 'Synced' check on failure"
        );
        // Retry is allowed at once.
        let _ = a.update(Message::SyncNow);
        assert_ne!(a.sync_now.request_id.as_deref(), Some(id.as_str()));
        let id2 = a.sync_now.request_id.clone().unwrap();
        push(&mut a, result(&id2, K::Sync, R::Done, None));
        assert!(a.sync_now.finished.is_some());
        assert!(matches!(
            a.sync_gate(Instant::now()),
            sync_now::Gate::Cooling(_)
        ));
    }

    #[test]
    fn sync_now_runs_once_then_cools_down_and_shows_in_the_tray() {
        let mut a = app();
        assert_eq!(a.sync_gate(Instant::now()), sync_now::Gate::Ready);
        let _ = a.update(Message::SyncNow);
        let row = a.tray.list.last().expect("tray row");
        assert_eq!(row.title, "Syncing everything");
        assert_eq!(row.kind, daily_core::AgentKind::Sync);
        // In flight: a second press does nothing.
        assert_eq!(a.sync_gate(Instant::now()), sync_now::Gate::Running);
        let _ = a.update(Message::SyncNow);
        assert_eq!(a.tray.list.len(), 1);
        // Done: cooling down for the rest of the 2 minutes.
        let id = a.sync_now.request_id.clone().unwrap();
        a.tray.set_state(&id, tray::State::Done);
        assert!(matches!(
            a.sync_gate(Instant::now()),
            sync_now::Gate::Cooling(d) if d > Duration::from_secs(100)
        ));
        a.sync_now.started = Some(Instant::now() - sync_now::COOLDOWN);
        assert_eq!(a.sync_gate(Instant::now()), sync_now::Gate::Ready);
    }

    /// v0.8.0 (0.7.0 bug): background source syncs flip `SourceState::Syncing` on and
    /// off; the button used to follow them ("Sync now" <-> "Syncing…" in a loop). Now only
    /// the pressed request decides, and nothing is sent without a press.
    #[test]
    fn sync_button_ignores_background_syncs_and_sends_once_per_press() {
        use daily_core::SourceState;
        let mut a = app();
        assert!(!a.snap.sources.is_empty());
        let flip = |a: &mut App, on: bool| {
            for s in &mut a.snap.sources {
                s.state = if on {
                    SourceState::Syncing
                } else {
                    SourceState::Ok
                };
            }
            let _ = a.update(Message::Tick);
        };
        let syncs = |a: &App| {
            a.tray
                .list
                .iter()
                .filter(|e| e.kind == daily_core::AgentKind::Sync)
                .count()
        };
        // No press: background syncs never show "Syncing…" and never send a request.
        for i in 0..50 {
            flip(&mut a, i % 2 == 0);
            assert_eq!(
                a.sync_gate(Instant::now()),
                sync_now::Gate::Ready,
                "tick {i}"
            );
        }
        assert_eq!(syncs(&a), 0);
        // One press (double-clicked): one request, steady "Syncing…" across many polls.
        let _ = a.update(Message::SyncNow);
        let _ = a.update(Message::SyncNow);
        assert_eq!(syncs(&a), 1);
        for i in 0..50 {
            flip(&mut a, i % 2 == 0);
            assert_eq!(
                a.sync_gate(Instant::now()),
                sync_now::Gate::Running,
                "tick {i}"
            );
        }
        // The result for that request ends it.
        let id = a.sync_now.request_id.clone().unwrap();
        a.tray.set_state(&id, tray::State::Done);
        flip(&mut a, true);
        assert!(matches!(
            a.sync_gate(Instant::now()),
            sync_now::Gate::Cooling(_)
        ));
        // Unanswered: "No answer · Retry" after the timeout, and a retry sends a new one.
        let _ = a.update(Message::SyncNow);
        assert_eq!(syncs(&a), 1, "cooling down: the press is ignored");
        a.sync_now.started = Some(Instant::now() - sync_now::COOLDOWN);
        let _ = a.update(Message::SyncNow);
        assert_eq!(syncs(&a), 2);
        a.sync_now.started = Some(Instant::now() - sync_now::TIMEOUT);
        flip(&mut a, false);
        assert_eq!(a.sync_gate(Instant::now()), sync_now::Gate::TimedOut);
        let _ = a.update(Message::SyncNow);
        assert_eq!(syncs(&a), 3);
        assert_eq!(a.sync_gate(Instant::now()), sync_now::Gate::Running);
    }

    #[test]
    fn a_reply_to_a_thread_you_answered_is_already_replied_and_not_approvable() {
        let mut a = snap_ui3::replied_app();
        let fix::State::Proposal { actions, .. } = &a.fixes.list[0].state else {
            panic!("no proposal")
        };
        let reply = actions
            .iter()
            .position(|x| x.legacy_type == Some(daily_core::ProposalActionType::ReplyMail))
            .unwrap();
        assert!(a.fixes.already_replied(0, reply));
        // Other actions stay approvable.
        assert!(!a.fixes.already_replied(0, 0));
        let before = a.agent_out.len();
        let _ = a.update(Message::Fix(fix::Msg::Approve(0, reply)));
        assert_eq!(a.agent_out.len(), before, "approve must not be sent");
        // Forwards and other actions are never guarded.
        assert!(!a.fixes.already_replied(0, 2));
    }

    #[test]
    fn expired_approve_offers_run_again_which_resends_the_original() {
        let mut a = snap_ui3::expired_app(false);
        let fi = 0;
        assert!(a.fixes.list[fi].expired());
        let old = a.fixes.list[fi].request_id.clone();
        // The tray shows the fix as failed, with the retry.
        let fix_row = a.tray.list.iter().find(|e| e.request_id == old).unwrap();
        assert_eq!(fix_row.state, tray::State::Failed);
        let before = a.agent_out.len();
        let _ = a.update(Message::Tray(tray::Msg::Rerun(fi)));
        assert_eq!(a.agent_out.len(), before + 1);
        let Some(fix::Outgoing::Fix {
            request_id, target, ..
        }) = a.agent_out.last()
        else {
            panic!("not a fix: {:?}", a.agent_out.last())
        };
        assert_ne!(request_id, &old);
        assert_eq!(target, &a.fixes.list[fi].target);
        assert!(matches!(a.fixes.list[fi].state, fix::State::Pending));
        assert!(!a.fixes.list[fi].expired());
        // The new request is in the tray and opens the same card.
        let new_row = a
            .tray
            .list
            .iter()
            .find(|e| &e.request_id == request_id)
            .unwrap();
        assert_eq!(new_row.opens, tray::Opens::Card(fi));
        assert!(matches!(&a.modal, Some(Modal::Ai(s)) if s.fix == Some(fi)));
    }

    #[test]
    fn do_it_on_a_step_queues_do_it_and_shows_in_the_tray() {
        let mut a = app();
        a.snap.matters = vec![snap_ui3::matter()];
        let _ = a.update(Message::DoIt(0, Some(1)));
        let Some(fix::Outgoing::DoIt { matter, .. }) = a.agent_out.last() else {
            panic!("no do_it queued: {:?}", a.agent_out)
        };
        assert_eq!(matter.step_id.as_deref(), Some("s2"));
        assert_eq!(a.fixes.list[0].label, "DO IT FOR ME");
        // A second press while pending sends nothing new.
        let _ = a.update(Message::DoIt(0, Some(1)));
        assert_eq!(a.agent_out.len(), 1);
        // Closing the panel cancels nothing: the tray still has it.
        a.close_modal();
        assert_eq!(a.tray.list.len(), 1);
        assert!(a.tray.list[0].title.starts_with("Do it for me: "));
    }

    #[test]
    fn act_sends_the_typed_instruction_with_the_item() {
        let mut a = app();
        let _ = a.update(Message::ActFor(FixSubject::Item(Sel::Pr(0))));
        assert!(a.fixes.compose.is_some());
        // Empty prompt: nothing is sent.
        let _ = a.update(Message::Fix(fix::Msg::ComposeSend));
        assert!(a.agent_out.is_empty());
        for ch in "rebase it".chars() {
            let _ = a.update(Message::Fix(fix::Msg::ComposeAction(
                iced::widget::text_editor::Action::Edit(iced::widget::text_editor::Edit::Insert(
                    ch,
                )),
            )));
        }
        let _ = a.update(Message::Fix(fix::Msg::ComposeSend));
        let Some(fix::Outgoing::Act { prompt, target, .. }) = a.agent_out.last() else {
            panic!("no act queued: {:?}", a.agent_out)
        };
        assert_eq!(prompt, "rebase it");
        assert_eq!(target.kind, daily_core::AgentItemType::Pr);
        assert!(a.fixes.compose.is_none());
        let Some(Modal::Ai(sheet)) = &a.modal else {
            panic!()
        };
        assert_eq!(sheet.fix, Some(0));
        assert_eq!(a.fixes.list[0].prompt.as_deref(), Some("rebase it"));
        // Closing the panel drops an open prompt box.
        let _ = a.update(Message::ActFor(FixSubject::Item(Sel::Pr(0))));
        a.close_modal();
        assert!(a.fixes.compose.is_none());
    }

    #[test]
    fn palette_ai_action_opens_unfocused_sheet() {
        let mut a = app();
        let _ = a.update(Message::PaletteOpen);
        let _ = a.update(Message::PaletteQuery("let ai".into()));
        let _ = a.update(Message::PaletteSubmit);
        assert!(matches!(a.modal, Some(Modal::Ai(_))));
    }

    #[test]
    fn view_builds_for_every_page_and_modal() {
        let mut a = app();
        for p in [Page::Ongoing, Page::Activity, Page::Ai, Page::Settings] {
            a.page = p;
            let _ = view(&a);
        }
        let _ = a.update(Message::PaletteOpen);
        let _ = view(&a);
        a.modal = Some(Modal::Help);
        let _ = view(&a);
        let _ = a.open_ai(Some(Sel::Pr(0)));
        let _ = view(&a);
        a.modal = None;
        let _ = view(&a);
    }

    #[test]
    fn first_run_is_the_only_screen_until_setup_completes() {
        let (sync, _) = channel();
        let (update, _) = channel();
        let mut snap = fixtures::snapshot();
        snap.setup_complete = false;
        let mut a = App::new(snap, None, Handles { sync, update });
        assert!(a.first_run.is_first_run());
        // Shortcuts (⌘K, g m …) do nothing before setup.
        let _ = a.update(Message::Key(keys::Press {
            key: keys::K::Char('k'),
            command: true,
            other_modifier: false,
            captured: false,
            repeat: false,
        }));
        assert!(a.modal.is_none());
        let _ = view(&a);
        let _ = a.update(Message::Bus(Bus::Sync(SyncEvent::SetupChanged {
            complete: true,
        })));
        assert!(!a.first_run.is_first_run());
        assert!(a.snap.setup_complete);
    }
}

#[cfg(test)]
thread_local! {
    /// Tests: what the visibility probe answers (`None` = unknown).
    static VISIBLE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Whether the window is on screen (AppKit's occlusion state), `None` when
/// unknown.
fn visibility() -> Option<bool> {
    #[cfg(test)]
    {
        VISIBLE.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        daily_notify::app_visible()
    }
}
