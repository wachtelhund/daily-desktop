//! The window. State is a [`Snapshot`] loaded synchronously from the store in
//! `boot` (so the first frame already shows cached data), then patched by
//! [`Bus`] messages streamed from background threads. No spinners; no IO here:
//! mail bodies, AI tasks and links run as one-shot jobs (`crate::jobs`).
//!
//! Per-frame work is kept small: everything a list shows is pre-formatted in
//! [`derived::Derived`] when data changes, list messages carry `u32` indices
//! (no string clones per row), and the mail list is virtualised.

mod activity;
mod ai_page;
mod ai_sheet;
mod anim;
mod arc;
mod bench;
#[cfg(test)]
mod demo;
mod derived;
mod first_run;
mod fix;
mod fuzzy;
mod github;
mod horizon;
mod keys;
mod notify_ui;
mod ongoing;
mod overview;
mod page;
mod pages;
mod palette;
mod settings;
mod shell;
#[cfg(test)]
mod snap;
#[cfg(test)]
mod snap_ui3;
mod sync_now;
mod textfit;
mod tray;
mod update_pill;
mod widgets;

use pages::{calendar, mail};

use crate::jobs;
use crate::motion;
use crate::runtime::{self, Bus, Handles, SyncRequest};
use crate::startup;
use crate::theme::{self, space};
use crate::vlist;
use chrono::{DateTime, Local, NaiveDate};
use daily_agentlink::UpdateAction;
use daily_core::{ItemRef, Snapshot, SyncEvent};
use daily_updater::UpdateState;
use derived::{Derived, MailFilter, Target};
use iced::widget::{container, mouse_area, opaque, stack};
use iced::widget::{operation, text_editor};
use iced::{Element, Length, Subscription, Task, keyboard};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// Decode HTML entities that leak from providers (`&amp;`, `&#39;`,
/// `&amp;lt;` …) in every text the UI shows, once per data change. Borrowing
/// fast path: strings without '&' are not touched.
/// The webhook `item` for a Do-next entry.
fn kind_item(kind: daily_core::rank::DoKind, id: &str) -> daily_core::AgentItem {
    use daily_core::AgentItemType as T;
    use daily_core::rank::DoKind as K;
    daily_core::AgentItem {
        kind: match kind {
            K::Mail => T::Mail,
            K::Event => T::Event,
            K::Pr => T::Pr,
            K::Issue => T::Issue,
            K::Arc => T::Arc,
        },
        id: id.to_owned(),
    }
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Page {
    /// Home: what the agent is working on, as matters (dd-ui).
    Ongoing,
    /// Every request to the agent and where it stands: opens dd-ui3's tray
    /// panel over the current page (never the current page itself).
    Activity,
    /// "Do next": the ranked list across sources (the v0.3.0 home).
    Overview,
    Mail,
    Calendar,
    Github,
    Arc,
    Ai,
    /// Source health and the agent connection.
    Settings,
}

impl Page {
    const ALL: [Page; 9] = [
        Page::Ongoing,
        Page::Activity,
        Page::Mail,
        Page::Calendar,
        Page::Github,
        Page::Arc,
        Page::Overview,
        Page::Ai,
        Page::Settings,
    ];
    /// The sidebar (and the palette's GO TO). Raw item lists (mail,
    /// calendar, GitHub, Arc, Do next, AI) are evidence, not destinations:
    /// reachable from a matter's sources, or "Open raw sources (debug)".
    pub const NAV: [Page; 3] = [Page::Ongoing, Page::Activity, Page::Settings];

    fn label(self) -> &'static str {
        match self {
            Page::Ongoing => "Ongoing",
            Page::Activity => "Activity",
            Page::Overview => "Do next",
            Page::Mail => "Mail",
            Page::Calendar => "Calendar",
            Page::Github => "GitHub",
            Page::Arc => "Arc",
            Page::Ai => "AI",
            Page::Settings => "Settings",
        }
    }

    /// Sidebar glyph.
    fn icon(self) -> &'static str {
        match self {
            Page::Ongoing => "◈",
            Page::Activity => "≋",
            Page::Overview => "≡",
            Page::Mail => "✉",
            Page::Calendar => "▦",
            Page::Github => "⑂",
            Page::Arc => "◭",
            Page::Ai => "✦",
            Page::Settings => "⚙",
        }
    }

    fn shortcut(self) -> &'static str {
        match self {
            Page::Ongoing => "g o",
            Page::Activity => "g y",
            Page::Overview => "g d",
            Page::Mail => "g m",
            Page::Calendar => "g k",
            Page::Github => "g p",
            Page::Arc => "g r",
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

/// What a Fix button is for: a snapshot item or an Arc item (by index).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixSubject {
    Item(Sel),
    Arc(u32),
    /// An agent matter (index into `Snapshot::matters`).
    Matter(u32),
}

#[derive(Debug)]
enum Modal {
    Palette,
    Help,
    Ai(Box<ai_sheet::Sheet>),
    /// The global activity tray.
    Tray,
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
    /// When the current page was entered by navigation (view transition).
    page_since: Instant,
    /// Origin of the card entrance cascade (boot and page changes).
    cards_since: Instant,
    /// When the current modal opened.
    modal_since: Instant,
    handles: Handles,
    shortcuts: keys::Shortcuts,
    modal: Option<Modal>,
    /// One-line feedback in the rail ("Kopierat", "Synkar …").
    notice: Option<&'static str>,

    // Mail
    mail_filter: MailFilter,
    sel_mail: Option<String>,
    mail_scroll: vlist::Scroll,
    /// `--bench-scroll` state.
    scroll_bench: Option<bench::ScrollBench>,
    /// `--bench-anim` state.
    anim_bench: Option<bench::AnimBench>,
    /// Live agent requests and results (Home rail).
    activity: activity::Feed,
    /// Ongoing: the matter open in the detail view (by id: survives pushes).
    matter_open: Option<String>,
    /// Ongoing detail: the Sources expander is open.
    sources_open: bool,
    /// Ongoing: the "Nothing for you right now" footer is open.
    quiet_open: bool,
    /// Next-step checkboxes the user toggled: (matter id, step id) -> done.
    /// Local state that outlives agent pushes; each toggle is also sent.
    step_overrides: std::collections::HashMap<(String, String), bool>,
    /// The global activity tray (every request, survives panel close).
    tray: tray::Tray,
    sync_now: sync_now::SyncNow,
    mail_body: Option<(String, Result<String, String>)>,
    /// The loaded body, rendered once (links, quotes, signature) for the reader.
    mail_render: Option<(String, pages::mail_body::Rendered)>,
    /// Quoted history expanded in the reader.
    show_quoted: bool,
    draft: text_editor::Content,
    draft_for: Option<String>,
    /// Where the editor's draft came from (label above the editor).
    draft_source: DraftSource,
    /// The latest `draft_reply` request to the user's agent, if any.
    draft_req: Option<DraftReq>,
    /// Local read state set by the user (optimistic), kept over stale
    /// refreshes until it expires (the agent applies it in the meantime).
    read_local: HashMap<String, (bool, Instant)>,
    /// Evidence open on Ongoing: (matter id, source index).
    evidence: Option<(String, usize)>,

    // Calendar
    week_start: NaiveDate,
    sel_event: Option<String>,
    /// The day shown in the calendar's agenda and mini month.
    cal_day: NaiveDate,

    // GitHub
    sel_gh: Option<ItemRef>,
    gh_tab: github::Tab,

    /// Fix requests to the user's agent and their proposals.
    fixes: fix::Fixes,
    /// `agent_name` from the local agent config ("Your agent" when unset).
    agent_name: Option<String>,
    /// No usable agent config: AI features show "Connect your agent".
    agent_missing: bool,
    /// Requests go to the real outbox (off in tests and snaps).
    agent_live: bool,
    /// Requests for the agent outbox (dd-link drains this; tests read it).
    agent_out: Vec<fix::Outgoing>,

    // Palette
    query: String,
    results: Vec<u32>,
    palette_sel: usize,

    ai_seq: u64,
}

/// Where the reply draft in the editor came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftSource {
    None,
    /// The local AI's draft from the insight ("Offline draft").
    Offline,
    /// The user's agent answered a `draft_reply` request.
    Agent,
}

/// An open `draft_reply` request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftReq {
    pub mail_id: String,
    pub request_id: String,
    pub since: Instant,
    /// `Some` once the agent reported a failure.
    pub error: Option<String>,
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
    /// "Sync now" (top bar, palette, `r`).
    SyncNow,
    /// One second passed while "Sync now" counts down (redraw only).
    Second,
    Key(keys::Press),
    Restart,
    /// First redraw after boot (frame probe).
    Drawn,
    /// A frame while something animates (motion clock).
    Frame(Instant),
    /// Window focus changed (ambient motion pauses when unfocused).
    Focus(bool),
    /// Desktop notifications: dock badge change or a banner click (dd-gh).
    Notify(crate::notify::UiEvent),

    Select(Sel),
    /// Click on a Do-next row (index into `derived.do_next`).
    DoOpen(usize),
    /// Go to the item's page and select it.
    Show(Sel),
    /// Ongoing: open a matter's detail (index into `snap.matters`).
    OpenMatter(u32),
    CloseMatter,
    /// Ongoing detail: show/hide the Sources chips.
    ToggleSources,
    /// Ongoing: show/hide the non-actionable matters.
    ToggleQuiet,
    /// Toggle next step `.1` of matter `.0` (local + step_done/step_undone).
    StepToggle(u32, u32),
    Open(Sel),
    CopyLink(Sel),

    MailFilter(MailFilter),
    MailScrolled(vlist::Scroll),
    /// Full mail list for the Mail page, paged from the store off the UI thread.
    MailLoaded(Result<Vec<daily_core::MailItem>, String>),
    /// A frame was drawn while `--bench-scroll` runs.
    BenchFrame(Instant),
    MailBody(String, Result<String, String>),
    DraftEdit(text_editor::Action),
    CopyDraft,
    /// Show / hide quoted history in the reader.
    ToggleQuoted,
    /// Open source `.1` of matter `.0` as read-only evidence.
    OpenEvidence(u32, u32),
    /// Back from evidence to the matter.
    CloseEvidence,
    /// `u` / button: mark the open mail unread (locally now, agent queued).
    MarkUnread,
    /// Ask the user's agent to draft a reply to the open mail.
    AgentDraft,
    /// The agent answered a `draft_reply` request (`daily ingest agent`).
    AgentDrafted {
        request_id: String,
        result: Result<String, String>,
    },
    /// Open a link (mail body, agent results and actions); only https opens.
    OpenLink(String),

    GhTab(github::Tab),
    /// Open an Arc item in the browser.
    ArcOpen(u32),
    /// Ask the agent to fix an item (opens the AI panel with the proposal).
    FixFor(FixSubject),
    /// A proposal card interaction.
    Fix(fix::Msg),
    /// "Act": open the prompt box for an item (tell the agent what to do).
    ActFor(FixSubject),
    /// "Do it for me" on a matter (index) or one of its steps (step index).
    DoIt(u32, Option<u32>),
    /// The activity tray (pill, rows).
    Tray(tray::Msg),

    WeekShift(i32),
    WeekToday,
    /// Show this day in the agenda (and its week in the grid).
    CalDay(NaiveDate),
    OpenVideo(u32),

    PaletteOpen,
    PaletteQuery(String),
    PaletteRun(usize),
    PaletteSubmit,
    HelpOpen,
    CloseModal,

    AiFor(Sel),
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
    // Reduce motion: DAILY_REDUCE_MOTION=1|0 wins, else macOS setting (read off-thread).
    match std::env::var("DAILY_REDUCE_MOTION").as_deref() {
        Ok("1") => motion::set_reduced(true),
        Ok("0") => {}
        _ => {
            std::thread::spawn(|| motion::set_reduced(motion::system_reduce_motion()));
        }
    }
    let mut app = iced::application(boot, update, view)
        .title("Daily")
        .theme(|_: &App| theme::theme())
        .subscription(subscription)
        .default_font(theme::SANS)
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
    // What was set in motion before a restart is still in the tray.
    app.tray.load(crate::agent::activity(), Instant::now());
    app.agent_missing = !crate::agent::configured();
    app.agent_name = Some(crate::agent::agent_name());
    startup::mark("boot done");
    (app, Task::none())
}

impl App {
    fn new(snap: Snapshot, load_error: Option<String>, handles: Handles) -> Self {
        let mut snap = snap;
        decode_snapshot(&mut snap);
        let now = Local::now();
        let week_start = derived::monday_of(now.date_naive());
        let derived = Derived::build(&snap, now, week_start);
        let first_run = first_run::State::new(snap.setup_complete);
        let boot_t = Instant::now();
        Self {
            snap,
            derived,
            now,
            page: Page::Ongoing,
            first_run,
            update: UpdateState::Idle,
            load_error,
            drawn: false,
            clock: motion::Clock::new(boot_t),
            page_since: boot_t - Duration::from_secs(60),
            cards_since: boot_t,
            modal_since: boot_t,
            handles,
            shortcuts: keys::Shortcuts::default(),
            modal: None,
            notice: None,
            mail_filter: MailFilter::default(),
            sel_mail: None,
            mail_scroll: vlist::Scroll::default(),
            scroll_bench: None,
            anim_bench: None,
            activity: activity::Feed::default(),
            matter_open: None,
            sources_open: false,
            quiet_open: false,
            step_overrides: std::collections::HashMap::new(),
            tray: tray::Tray::default(),
            sync_now: sync_now::SyncNow::default(),
            mail_body: None,
            mail_render: None,
            show_quoted: false,
            draft: text_editor::Content::new(),
            draft_for: None,
            draft_source: DraftSource::None,
            draft_req: None,
            read_local: HashMap::new(),
            evidence: None,
            week_start,
            sel_event: None,
            cal_day: now.date_naive(),
            sel_gh: None,
            gh_tab: github::Tab::default(),
            fixes: fix::Fixes::default(),
            agent_name: None,
            agent_missing: false,
            agent_live: false,
            agent_out: Vec::new(),
            query: String::new(),
            results: Vec::new(),
            palette_sel: 0,
            ai_seq: 0,
        }
    }

    /// Start motion for what changed in this update.
    fn after_update(&mut self, page_before: Page, modal_before: bool) {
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
            self.clock.keep_until(
                (t + motion::Spring::VIEW.settle()).max(motion::stagger_end(t, CASCADE_MAX)),
            );
        }
        if self.modal.is_some() && !modal_before {
            let t = Instant::now();
            self.modal_since = t;
            self.clock.keep_until(t + motion::Spring::SNAPPY.settle());
        }
        // Ambient motion: first-run grid drift and breathing dots, the agent
        // "working" sweep while a fix is pending or running or a reply is being
        // drafted, and the pulse of agent requests still running on Home.
        self.clock.continuous = self.first_run.is_first_run()
            || self.fixes.animating()
            || self.draft_pending().is_some()
            || (self.page == Page::Overview && self.activity.live())
            || self.tray.animating()
            || matches!(self.modal, Some(Modal::Tray));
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
        if self.agent_live
            && let Err(e) = crate::agent::tick_step(&key.0, &key.1, done)
        {
            log::warn!("agent outbox: {e}");
            self.notice = Some("Could not queue the request for your agent");
        }
        Task::none()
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
        motion::Tween::spring(self.page_since, motion::Spring::VIEW).at(self.clock.now)
    }

    /// Progress of card `i`'s entrance on the current page.
    #[allow(dead_code)] // used by pages as they adopt the cascade
    fn card_progress(&self, i: usize) -> f32 {
        motion::stagger(self.cards_since, i, self.clock.now)
    }

    fn rebuild(&mut self) {
        decode_snapshot(&mut self.snap);
        self.apply_read_local();
        self.derived = Derived::build(&self.snap, self.now, self.week_start);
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
        let Some(s) = m.sources.get(si as usize) else {
            return Task::none();
        };
        self.matter_open = Some(m.id.clone());
        self.evidence = Some((m.id.clone(), si as usize));
        self.page = Page::Ongoing;
        match pages::evidence::resolve(&self.snap, s) {
            Some(pages::evidence::Item::Mail(i)) => {
                // Load the body even when this mail was open before.
                self.sel_mail = None;
                self.select(Sel::Mail(i as u32))
            }
            _ => Task::none(),
        }
    }

    /// Ask the user's agent for a reply draft to the open mail.
    fn request_draft(&mut self) {
        let Some(m) = self
            .sel_mail
            .as_deref()
            .and_then(|id| self.snap.mail.iter().find(|m| m.id == id))
        else {
            return;
        };
        let r = crate::agent_req::request(crate::agent_req::Req::DraftReply {
            mail_id: m.id.clone(),
            thread_id: m.thread_id.clone(),
            instruction: None,
        });
        self.draft_req = Some(match r {
            Ok(request_id) => DraftReq {
                mail_id: m.id.clone(),
                request_id,
                since: Instant::now(),
                error: None,
            },
            Err(e) => DraftReq {
                mail_id: m.id.clone(),
                request_id: String::new(),
                since: Instant::now(),
                error: Some(format!("Could not queue the request: {e}")),
            },
        });
    }

    /// The activity tray panel is open.
    pub fn tray_open(&self) -> bool {
        matches!(self.modal, Some(Modal::Tray))
    }

    /// A draft request for the open mail that is still waiting.
    pub fn draft_pending(&self) -> Option<&DraftReq> {
        self.draft_req
            .as_ref()
            .filter(|d| d.error.is_none() && self.sel_mail.as_deref() == Some(d.mail_id.as_str()))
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

    /// The selection on the current page, if any.
    fn current_sel(&self) -> Option<Sel> {
        match self.page {
            Page::Mail => self.resolve(&ItemRef::Mail(self.sel_mail.clone()?)),
            Page::Calendar => self.resolve(&ItemRef::Event(self.sel_event.clone()?)),
            Page::Github => self.resolve(self.sel_gh.as_ref()?),
            // Arc items are not AI subjects (read-only, no Sel); activity is a panel.
            Page::Arc | Page::Activity => None,
            Page::Ongoing | Page::Overview | Page::Ai | Page::Settings => self
                .derived
                .mail_list(MailFilter::Important)
                .first()
                .map(|&i| Sel::Mail(i)),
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
                // Draft editor: the AI draft for this mail, if any.
                let draft = self.derived.mail[i as usize]
                    .insight
                    .and_then(|x| self.snap.insights[x as usize].draft.as_deref())
                    .unwrap_or("");
                self.draft_source = if draft.trim().is_empty() {
                    DraftSource::None
                } else {
                    DraftSource::Offline
                };
                self.draft =
                    text_editor::Content::with_text(&daily_core::text::decode_entities(draft));
                self.draft_for = Some(id.clone());
                // Opening a mail reads it: instantly here, queued for the agent.
                self.set_read(&id, true);
                self.mail_body = None;
                self.mail_render = None;
                self.show_quoted = false;
                let scroll = self.mail_scroll_offset_to_show(i);
                let fetch = Task::perform(jobs::mail_body(id.clone()), move |r| {
                    Message::MailBody(id.clone(), r)
                });
                Task::batch([scroll, fetch])
            }
            Sel::Event(i) => {
                if let Some(e) = self.snap.events.get(i as usize) {
                    self.sel_event = Some(e.id.clone());
                    self.cal_day = e.start.with_timezone(&Local).date_naive();
                    let wk = derived::monday_of(self.cal_day);
                    if wk != self.week_start {
                        self.week_start = wk;
                        self.rebuild();
                    }
                }
                Task::none()
            }
            Sel::Pr(_) | Sel::Issue(_) => {
                if let Some(t) = github::tab_of(self, s) {
                    self.gh_tab = t;
                }
                self.sel_gh = self.item_ref(s);
                Task::none()
            }
        }
    }

    fn mail_scroll_offset_to_show(&self, idx: u32) -> Task<Message> {
        let list = self.derived.mail_list(self.mail_filter);
        match list.iter().position(|&i| i == idx) {
            Some(pos) => match mail::offset_to_show(self.mail_scroll, pos) {
                Some(y) => operation::scroll_to(
                    mail::LIST_ID,
                    operation::AbsoluteOffset {
                        x: None,
                        y: Some(y),
                    },
                ),
                None => Task::none(),
            },
            None => Task::none(),
        }
    }

    /// `j` / `k` on the current page.
    fn step(&mut self, delta: i32) -> Task<Message> {
        let order: Vec<Sel> = match self.page {
            Page::Mail | Page::Ongoing | Page::Overview | Page::Ai | Page::Settings => self
                .derived
                .mail_list(self.mail_filter)
                .iter()
                .map(|&i| Sel::Mail(i))
                .collect(),
            Page::Calendar => calendar::order(&self.derived.week, &self.snap.events),
            Page::Github => github::order(self),
            Page::Arc | Page::Activity => Vec::new(),
        };
        if order.is_empty() {
            return Task::none();
        }
        if matches!(self.page, Page::Ongoing | Page::Overview | Page::Ai) {
            self.page = Page::Mail;
        }
        let cur = self
            .current_sel()
            .filter(|_| !matches!(self.page, Page::Ongoing | Page::Overview))
            .and_then(|c| order.iter().position(|&x| x == c));
        let next = match cur {
            None => 0,
            Some(p) => (p as i64 + i64::from(delta)).clamp(0, order.len() as i64 - 1) as usize,
        };
        self.select(order[next])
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
        let local = out.request_id().to_owned();
        let (kind, title, opens) = self.tray_entry(&out);
        if self.agent_live {
            match crate::agent::request(out.to_request()) {
                Ok(id) => {
                    self.record_sent(&id, &out);
                    self.tray.record(id.clone(), kind, title, opens);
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
        self.tray.record(row_id, kind, title, opens);
        local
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
                self.record_sent(&id, &out);
                self.tray.record(id.clone(), kind, title, opens);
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
        }
    }

    /// Show a just-queued request in Agent activity at once (the worker
    /// reports delivery later on the bus).
    fn record_sent(&mut self, id: &str, out: &fix::Outgoing) {
        use daily_core::{AgentDelivery, AgentKind};
        let (kind, item) = match out {
            fix::Outgoing::Fix { target, .. } => (AgentKind::Fix, Some(target.clone())),
            fix::Outgoing::Act { target, .. } => (AgentKind::Act, Some(target.clone())),
            fix::Outgoing::Ask { item, .. } => (AgentKind::Ask, item.clone()),
            fix::Outgoing::DoIt { matter, .. } => (
                AgentKind::DoIt,
                Some(daily_core::AgentItem {
                    kind: daily_core::AgentItemType::Matter,
                    id: matter.id.clone(),
                }),
            ),
            fix::Outgoing::Approve { .. } => (AgentKind::Approve, None),
            fix::Outgoing::Dismiss { .. } => (AgentKind::Dismiss, None),
        };
        let state = if crate::agent::configured() {
            AgentDelivery::Queued
        } else {
            AgentDelivery::NotConfigured
        };
        self.activity
            .on_queued(id, kind, item, state, chrono::Utc::now());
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
            FixSubject::Arc(i) => {
                let a = self.snap.arc.get(i as usize)?;
                (
                    Target {
                        kind: Kind::Arc,
                        id: a.id.clone(),
                    },
                    dec(&a.name),
                )
            }
        })
    }

    /// Fix button: send (or reuse) a fix request and show its card in the
    /// AI panel, focused on the item.
    fn fix_for(&mut self, subj: FixSubject) -> Task<Message> {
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
            FixSubject::Arc(_) | FixSubject::Matter(_) => None,
        };
        self.close_modal();
        self.refresh_agent();
        let mut sheet = ai_sheet::Sheet::new(self, sel);
        sheet.fix = self.fixes.for_target(&target);
        self.modal = Some(Modal::Ai(Box::new(sheet)));
        Task::none()
    }

    /// Refresh the tray from the persisted activity list (live app only).
    fn reload_tray(&mut self) {
        if self.agent_live {
            self.tray.load(crate::agent::activity(), Instant::now());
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
            tray::Msg::Row(i) => {
                let Some(e) = self.tray.list.get(i) else {
                    return Task::none();
                };
                match e.opens {
                    // Reopen the card, even long after its panel was closed.
                    tray::Opens::Card(fi) if fi < self.fixes.list.len() => {
                        self.close_modal();
                        let mut sheet = ai_sheet::Sheet::new(self, None);
                        sheet.fix = Some(fi);
                        self.modal = Some(Modal::Ai(Box::new(sheet)));
                    }
                    _ => {
                        self.tray.expanded = if self.tray.expanded == Some(i) {
                            None
                        } else {
                            Some(i)
                        };
                    }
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

    /// "Do it for me": send it and show its card in the AI panel.
    fn do_it(&mut self, mi: u32, step: Option<u32>) -> Task<Message> {
        let Some((target, title)) = self.fix_target(FixSubject::Matter(mi)) else {
            return Task::none();
        };
        let step = step.and_then(|si| {
            let s = self
                .snap
                .matters
                .get(mi as usize)?
                .next_steps
                .get(si as usize)?;
            Some((s.id.clone(), s.text.clone()))
        });
        if let Some(out) = self.fixes.do_it(target, title, step, Instant::now()) {
            let local = out.request_id().to_owned();
            let id = self.send(out);
            self.fixes.rekey(&local, &id);
        }
        self.close_modal();
        self.refresh_agent();
        let mut sheet = ai_sheet::Sheet::new(self, None);
        sheet.fix = self.fixes.list.len().checked_sub(1);
        self.modal = Some(Modal::Ai(Box::new(sheet)));
        Task::none()
    }

    /// Act button: open the AI panel with the prompt box for the item.
    fn act_for(&mut self, subj: FixSubject) -> Task<Message> {
        let Some((target, title)) = self.fix_target(subj) else {
            return Task::none();
        };
        let sel = match subj {
            FixSubject::Item(s) => Some(s),
            FixSubject::Arc(_) | FixSubject::Matter(_) => None,
        };
        self.close_modal();
        self.refresh_agent();
        self.fixes.compose(target, title);
        let sheet = ai_sheet::Sheet::new(self, sel);
        self.modal = Some(Modal::Ai(Box::new(sheet)));
        operation::focus(fix::ACT_INPUT_ID)
    }

    /// Close any modal. Nothing is cancelled: requests keep going and show
    /// in the activity tray (a local offline draft still saves itself).
    fn close_modal(&mut self) {
        self.fixes.compose = None;
        self.modal = None;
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
            Target::Mail(i) => {
                self.page = Page::Mail;
                if !self.derived.mail_list(self.mail_filter).contains(&i) {
                    self.mail_filter = MailFilter::All;
                }
                self.select(Sel::Mail(i))
            }
            Target::Event(i) => {
                self.page = Page::Calendar;
                self.select(Sel::Event(i))
            }
            Target::Pr(i) => {
                self.page = Page::Github;
                self.select(Sel::Pr(i))
            }
            Target::Issue(i) => {
                self.page = Page::Github;
                self.select(Sel::Issue(i))
            }
            Target::Arc(i) => {
                if let Some(a) = self.snap.arc.get(i as usize) {
                    jobs::open_url(&a.url);
                }
                Task::none()
            }
            Target::RawSources => {
                self.page = Page::Mail;
                Task::none()
            }
            Target::Matter(i) => {
                if let Some(m) = self.snap.matters.get(i as usize) {
                    self.matter_open = Some(m.id.clone());
                    self.page = Page::Ongoing;
                }
                Task::none()
            }
        }
    }

    /// "Sync now" gate: running while a source syncs or its tray row is
    /// live; then a cooldown from the last start.
    fn sync_gate(&self, now: Instant) -> sync_now::Gate {
        let syncing = self
            .snap
            .sources
            .iter()
            .any(|s| s.state == daily_core::SourceState::Syncing);
        let row_live = self.sync_now.request_id.as_deref().is_some_and(|id| {
            self.tray
                .list
                .iter()
                .any(|e| e.request_id == id && e.state.live())
        });
        self.sync_now.gate(now, syncing || row_live)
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
            sync_now::Gate::Ready => {}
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
        let Some(action) = self
            .shortcuts
            .handle(p, Instant::now(), self.modal.is_some())
        else {
            return Task::none();
        };
        let palette = matches!(self.modal, Some(Modal::Palette));
        match action {
            A::Go(g) => {
                self.page = match g {
                    Go::Ongoing => Page::Ongoing,
                    Go::Activity => Page::Activity,
                    Go::Overview => Page::Overview,
                    Go::Mail => Page::Mail,
                    Go::Calendar => Page::Calendar,
                    Go::Github => Page::Github,
                    Go::Arc => Page::Arc,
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
            A::Up | A::Down => Task::none(),
            A::CommandEnter => match &self.modal {
                Some(Modal::Palette) => {
                    let t = self.palette_target(self.palette_sel);
                    let sel = match t {
                        Some(Target::Pr(i)) => Some(Sel::Pr(i)),
                        Some(Target::Issue(i)) => Some(Sel::Issue(i)),
                        _ => None,
                    };
                    match sel.and_then(|s| self.url(s)).map(str::to_owned) {
                        Some(u) => {
                            self.modal = None;
                            self.copy(u)
                        }
                        None => Task::none(),
                    }
                }
                Some(Modal::Ai(_)) => self.update(Message::AiSubmit),
                _ => Task::none(),
            },
            A::Open => match self.current_sel() {
                Some(s @ (Sel::Pr(_) | Sel::Issue(_))) if self.page == Page::Github => {
                    self.update(Message::Open(s))
                }
                Some(s @ Sel::Mail(_)) if self.page == Page::Overview => {
                    self.page = Page::Mail;
                    self.select(s)
                }
                _ => Task::none(),
            },
            A::Next => self.step(1),
            A::Prev => self.step(-1),
            A::Ai => {
                let s = self.current_sel();
                self.open_ai(s)
            }
            A::PrevWeek | A::NextWeek if self.page == Page::Calendar => {
                self.update(Message::WeekShift(if action == A::NextWeek {
                    1
                } else {
                    -1
                }))
            }
            A::PrevWeek | A::NextWeek => Task::none(),
            A::MarkUnread if self.page == Page::Mail => self.update(Message::MarkUnread),
            A::MarkUnread => Task::none(),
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
                if let Some(m) = self.snap.matters.get(i as usize) {
                    self.matter_open = Some(m.id.clone());
                    self.sources_open = false;
                    self.evidence = None;
                    self.page = Page::Ongoing;
                }
            }
            Message::CloseMatter => {
                self.matter_open = None;
                self.evidence = None;
            }
            Message::ToggleSources => self.sources_open = !self.sources_open,
            Message::ToggleQuiet => self.quiet_open = !self.quiet_open,
            Message::StepToggle(mi, si) => return self.step_toggle(mi, si),
            Message::Bus(Bus::Sync(e)) => {
                trace_bus(&e);
                if let SyncEvent::AgentResult(res) = &e
                    && res.kind == daily_core::AgentKind::DraftReply
                    && res.status.is_final()
                {
                    let result = if res.status.is_failure() {
                        Err(res
                            .error
                            .clone()
                            .unwrap_or_else(|| "The agent could not draft a reply.".into()))
                    } else {
                        res.draft
                            .clone()
                            .filter(|d| !d.trim().is_empty())
                            .ok_or_else(|| "The agent sent no draft.".into())
                    };
                    let _ = self.update(Message::AgentDrafted {
                        request_id: res.request_id.clone(),
                        result,
                    });
                }
                if let SyncEvent::SetupChanged { complete } = e {
                    self.first_run.on_setup_changed(complete);
                }
                let mail_changed = matches!(
                    e,
                    SyncEvent::Mail(_)
                        | SyncEvent::MailUpserted { .. }
                        | SyncEvent::Removed {
                            feed: daily_core::Feed::Mail,
                            ..
                        }
                );
                if matches!(e, SyncEvent::SourceStatus(_)) {
                    self.notice = None;
                }
                if let SyncEvent::AgentResult(r) = &e {
                    match r.kind {
                        // Fix and Act answers both carry a proposal for a card.
                        daily_core::AgentKind::Fix => {
                            self.fixes.apply(fix::Update::from(r));
                        }
                        daily_core::AgentKind::Ask => {
                            if let Some(Modal::Ai(sheet)) = &mut self.modal {
                                sheet.on_agent(r);
                            }
                        }
                        _ => {
                            // Kinds added later (e.g. act) land on their card by id.
                            self.fixes.apply(fix::Update::from(r));
                        }
                    }
                }
                match e {
                    SyncEvent::AgentRequest {
                        request_id,
                        kind,
                        state,
                    } => {
                        self.tray.on_delivery(&request_id, &state);
                        self.reload_tray();
                        self.activity
                            .on_request(&request_id, kind, state, chrono::Utc::now());
                        return Task::none();
                    }
                    SyncEvent::AgentResult(r) => {
                        // An approve's own failure (e.g. the proposal expired)
                        // lands on the card it approved from.
                        if r.kind == daily_core::AgentKind::Approve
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
                        self.activity.on_result(r, chrono::Utc::now());
                        return Task::none();
                    }
                    _ => {}
                }
                self.snap.apply(e);
                self.rebuild();
                if mail_changed && self.page == Page::Mail {
                    // The bus carries the bounded snapshot list; reload the full one.
                    return load_mail();
                }
            }
            Message::Bus(Bus::Update(s)) => self.update = s,
            Message::Bus(Bus::AgentContact) => self.first_run.on_agent_contact(),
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
                if startup::bench_scroll() {
                    self.page = Page::Mail;
                    return load_mail();
                }
            }
            Message::Frame(t) => {
                self.clock.tick(t);
                if self.anim_bench.is_some() {
                    return bench::anim_frame(self, t);
                }
            }
            Message::Focus(f) => {
                self.clock.focused = f;
                crate::notify::set_app_active(f);
            }
            Message::Notify(ev) => return self.on_notify(ev),
            Message::SyncNow => return self.sync_now(),
            Message::Second => {}
            Message::Tick => {
                self.tray.prune(Instant::now());
                let was_current = self.week_start == derived::monday_of(self.now.date_naive());
                let was_today = self.cal_day == self.now.date_naive();
                self.now = Local::now();
                if was_current {
                    self.week_start = derived::monday_of(self.now.date_naive());
                }
                if was_today {
                    self.cal_day = self.now.date_naive();
                }
                self.notice = None;
                self.rebuild();
            }
            Message::Key(p) => return self.on_key(p),
            Message::Restart => {
                // Install + relaunch is the updater's job (owner: daily-update).
                let _ = self.handles.update.send(UpdateAction::Install);
            }

            Message::Select(s) => return self.select(s),
            Message::DoOpen(n) => {
                let Some(r) = self.derived.do_next.get(n) else {
                    return Task::none();
                };
                if let Some(s) = r.sel {
                    return self.update(Message::Show(s));
                }
                if let Some(u) = &r.url {
                    jobs::open_url(u);
                }
            }
            Message::Show(s) => {
                return self.run_target(match s {
                    Sel::Mail(i) => Target::Mail(i),
                    Sel::Event(i) => Target::Event(i),
                    Sel::Pr(i) => Target::Pr(i),
                    Sel::Issue(i) => Target::Issue(i),
                });
            }
            Message::Open(s) => {
                if let Some(u) = self.url(s) {
                    jobs::open_url(u);
                }
            }
            Message::CopyLink(s) => {
                if let Some(u) = self.url(s).map(str::to_owned) {
                    return self.copy(u);
                }
            }

            Message::MailFilter(f) => {
                self.mail_filter = f;
                self.mail_scroll = vlist::Scroll {
                    offset_y: 0.0,
                    ..self.mail_scroll
                };
                return operation::scroll_to(
                    mail::LIST_ID,
                    operation::AbsoluteOffset {
                        x: None,
                        y: Some(0.0),
                    },
                );
            }
            Message::MailScrolled(s) => self.mail_scroll = s,
            Message::MailLoaded(Ok(v)) => {
                // The full list replaces the snapshot's bounded one; derived is
                // rebuilt once here, never per frame.
                self.snap.mail = v;
                self.rebuild();
                if startup::bench_scroll() && self.scroll_bench.is_none() {
                    self.scroll_bench = Some(bench::ScrollBench::default());
                }
            }
            Message::MailLoaded(Err(e)) => self.load_error = Some(e),
            Message::BenchFrame(t) => return bench::frame(self, t),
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
            Message::DraftEdit(a) => self.draft.perform(a),
            Message::ToggleQuoted => self.show_quoted = !self.show_quoted,
            Message::OpenEvidence(mi, si) => return self.open_evidence(mi, si),
            Message::CloseEvidence => self.evidence = None,
            Message::MarkUnread => {
                if let Some(id) = self.sel_mail.clone() {
                    self.set_read(&id, false);
                }
            }
            Message::AgentDraft => self.request_draft(),
            Message::AgentDrafted { request_id, result } => {
                let Some(req) = self
                    .draft_req
                    .as_mut()
                    .filter(|d| d.request_id == request_id)
                else {
                    // Not ours (or superseded by a newer request).
                    return Task::none();
                };
                match result {
                    Ok(text) => {
                        if self.draft_for.as_deref() == Some(req.mail_id.as_str()) {
                            self.draft = text_editor::Content::with_text(
                                &daily_core::text::decode_entities(&text),
                            );
                            self.draft_source = DraftSource::Agent;
                        }
                        self.draft_req = None;
                    }
                    Err(e) => req.error = Some(e),
                }
            }
            Message::OpenLink(u) => jobs::open_url(&u),
            Message::CopyDraft => {
                let t = self.draft.text();
                if !t.trim().is_empty() {
                    return self.copy(t);
                }
            }

            Message::FixFor(subj) => return self.fix_for(subj),
            Message::ActFor(subj) => return self.act_for(subj),
            Message::DoIt(m, step) => return self.do_it(m, step),
            Message::Tray(m) => return self.tray_msg(m),
            Message::Fix(fix::Msg::Retry(fi)) => {
                self.rerun_card(fi);
                self.sync_tray_cards();
            }
            Message::Fix(m) => {
                if let Some(out) = self.fixes.update(m, Instant::now()) {
                    let local = out.request_id().to_owned();
                    let new_card = matches!(
                        out,
                        fix::Outgoing::Fix { .. }
                            | fix::Outgoing::Act { .. }
                            | fix::Outgoing::DoIt { .. }
                    );
                    let id = self.send(out);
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
            Message::ArcOpen(i) => {
                if let Some(u) = arc::url(self, i) {
                    jobs::open_url(u);
                }
            }
            Message::GhTab(t) => {
                if self.gh_tab != t {
                    self.gh_tab = t;
                    self.sel_gh = None;
                }
            }

            Message::WeekShift(d) => {
                self.week_start += chrono::Duration::weeks(i64::from(d));
                self.cal_day += chrono::Duration::weeks(i64::from(d));
                self.rebuild();
            }
            Message::WeekToday => {
                self.cal_day = self.now.date_naive();
                self.week_start = derived::monday_of(self.cal_day);
                self.rebuild();
            }
            Message::CalDay(d) => {
                self.cal_day = d;
                let wk = derived::monday_of(d);
                if wk != self.week_start {
                    self.week_start = wk;
                    self.rebuild();
                }
            }
            Message::OpenVideo(i) => {
                if let Some(u) = self
                    .snap
                    .events
                    .get(i as usize)
                    .and_then(|e| e.video_url.as_deref())
                {
                    jobs::open_url(u);
                }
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

            Message::AiFor(s) => return self.open_ai(Some(s)),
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
                    text,
                    insight: Some(ins),
                } = &e
                {
                    if let ItemRef::Mail(id) = &ins.item
                        && self.draft_for.as_deref() == Some(id.as_str())
                    {
                        self.draft = text_editor::Content::with_text(text);
                    }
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

/// Most mail the Mail page holds in memory (paged from the store).
const MAIL_PAGE_MAX: usize = 20_000;

fn load_mail() -> Task<Message> {
    Task::perform(
        async {
            daily_store::Store::open(&daily_store::default_path())
                .and_then(|s| s.mail_page(None, MAIL_PAGE_MAX))
                .map_err(|e| e.to_string())
        },
        Message::MailLoaded,
    )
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
            | Message::BenchFrame(_)
            | Message::Handshake(_)
            | Message::AgentOpened(..)
            | Message::MailLoaded(_)
            | Message::MailBody(..)
    ) {
        runtime::update::note_user_input();
    }
    let before = app.page;
    let modal_before = app.modal.is_some();
    let task = app.update(msg);
    app.after_update(before, modal_before);
    if app.page == Page::Mail && before != Page::Mail {
        // Entering the Mail page (click, shortcut, palette): load every cached mail.
        return Task::batch([task, load_mail()]);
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
    if !matches!(app.sync_gate(Instant::now()), sync_now::Gate::Ready) {
        base.push(Subscription::run(second_stream));
    }
    if app.scroll_bench.is_some() {
        Subscription::batch(
            base.into_iter()
                .chain([iced::window::frames().map(Message::BenchFrame)]),
        )
    } else if app.drawn && app.clock.animating() {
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
        keyboard::Key::Character(c) => {
            let mut it = c.chars();
            match (it.next(), it.next()) {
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
    let first = app.first_run.is_first_run();
    let body = if first {
        // Before setup the first-run screen is the ONLY thing shown (first_run.rs).
        first_run::view(&app.first_run, &app.snap, &app.clock)
    } else {
        shell::view(app)
    };
    let base = container(body)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(theme::app_bg);
    // Boot sweep plays over the (already correct) first frame.
    let base: Element<'_, Message> = match anim::scanline(app.clock.boot_progress()) {
        Some(line) => stack![base, line].into(),
        None => base.into(),
    };
    let Some(modal) = app.modal.as_ref().filter(|_| !first) else {
        return base;
    };
    let (sheet, top) = match modal {
        Modal::Palette => (
            anim::scale_in(
                palette::view(app),
                motion::Tween::spring(app.modal_since, motion::Spring::SNAPPY).at(app.clock.now),
                theme::color::BG_RAISED,
            ),
            true,
        ),
        Modal::Help => (palette::help(), false),
        Modal::Ai(s) => (ai_sheet::view(app, s), false),
        Modal::Tray => (tray::panel(app), false),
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
        Modal::Help => container(opaque(sheet)).center(Length::Fill),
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
    fn selecting_mail_loads_its_draft() {
        let mut a = app();
        let _ = a.update(Message::Select(Sel::Mail(0)));
        assert_eq!(a.sel_mail.as_deref(), Some("fixture-mail-1"));
        assert!(a.draft.text().starts_with("Hi Anna"));
        let _ = a.update(Message::Select(Sel::Mail(1)));
        assert!(a.draft.text().trim().is_empty());
    }

    #[test]
    fn opening_mail_reads_it_optimistically_and_u_marks_unread() {
        let mut a = app();
        let id = a.snap.mail[0].id.clone();
        a.snap.mail[0].unread = true;
        a.rebuild();
        let _ = a.update(Message::Select(Sel::Mail(0)));
        assert!(!a.snap.mail[0].unread);
        assert!(
            crate::agent_req::sent()
                .iter()
                .any(|(_, r)| *r == crate::agent_req::Req::MarkRead(vec![id.clone()]))
        );
        // A stale refresh (still unread at the source) does not flip it back.
        let mut stale = a.snap.mail.clone();
        stale[0].unread = true;
        let _ = a.update(Message::MailLoaded(Ok(stale)));
        assert!(!a.snap.mail[0].unread);
        // `u` in the mail page marks it unread again and queues that.
        a.page = Page::Mail;
        let _ = a.update(Message::Key(keys::Press::plain(keys::K::Char('u'))));
        assert!(a.snap.mail[0].unread);
        assert!(
            crate::agent_req::sent()
                .iter()
                .any(|(_, r)| *r == crate::agent_req::Req::MarkUnread(vec![id.clone()]))
        );
    }

    #[test]
    fn agent_draft_pending_then_result_or_error() {
        let mut a = app();
        let _ = a.update(Message::Select(Sel::Mail(1)));
        let _ = a.update(Message::AgentDraft);
        let rid = a.draft_pending().expect("pending").request_id.clone();
        // Somebody else's result is ignored.
        let _ = a.update(Message::AgentDrafted {
            request_id: "other".into(),
            result: Ok("nope".into()),
        });
        assert!(a.draft_pending().is_some());
        // Failure: error state, retry makes a new pending request.
        let _ = a.update(Message::AgentDrafted {
            request_id: rid.clone(),
            result: Err("busy".into()),
        });
        assert!(a.draft_pending().is_none());
        assert_eq!(
            a.draft_req.as_ref().and_then(|d| d.error.as_deref()),
            Some("busy")
        );
        let _ = a.update(Message::AgentDraft);
        let rid2 = a.draft_pending().expect("pending again").request_id.clone();
        assert_ne!(rid, rid2);
        let _ = a.update(Message::AgentDrafted {
            request_id: rid2,
            result: Ok("Hej Anna,\n\nlåter bra.".into()), // english-check: allow-swedish-fixture
        });
        assert!(a.draft_req.is_none());
        assert_eq!(a.draft_source, DraftSource::Agent);
        assert!(a.draft.text().starts_with("Hej Anna"));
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
        a.page = Page::Mail;
        // Through the app's update (with its after-update hook), as iced runs it.
        let _ = super::update(&mut a, Message::Navigate(Page::Activity));
        assert_eq!(a.page, Page::Mail);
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
        let _ = a.update(Message::PaletteOpen);
        let _ = a.update(Message::PaletteQuery("open raw sources".into()));
        let _ = a.update(Message::PaletteSubmit);
        assert_eq!(a.page, Page::Mail);
    }

    #[test]
    fn keyboard_navigation_and_j_k() {
        let mut a = app();
        let t = keys::Press {
            key: keys::K::Char('g'),
            command: false,
            other_modifier: false,
            captured: false,
            repeat: false,
        };
        let _ = a.update(Message::Key(t));
        let _ = a.update(Message::Key(keys::Press {
            key: keys::K::Char('m'),
            ..t
        }));
        assert_eq!(a.page, Page::Mail);
        let _ = a.update(Message::Key(keys::Press {
            key: keys::K::Char('j'),
            ..t
        }));
        assert_eq!(a.sel_mail.as_deref(), Some("fixture-mail-1"));
        let _ = a.update(Message::Key(keys::Press {
            key: keys::K::Char('j'),
            ..t
        }));
        assert_eq!(a.sel_mail.as_deref(), Some("fixture-mail-2"));
        let _ = a.update(Message::Key(keys::Press {
            key: keys::K::Char('a'),
            ..t
        }));
        let Some(Modal::Ai(sheet)) = &a.modal else {
            panic!("AI sheet should open")
        };
        // Fixture mail 2 needs a reply: the sheet opens in draft mode.
        assert_eq!(sheet.mode, ai_sheet::Mode::Draft);
    }

    #[test]
    fn ai_draft_result_lands_in_editor() {
        let mut a = app();
        let _ = a.update(Message::Select(Sel::Mail(0)));
        let _ = a.update(Message::AiFor(Sel::Mail(0)));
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
        assert_eq!(a.draft.text().trim(), "New draft");
        let Some(Modal::Ai(sheet)) = &a.modal else {
            panic!()
        };
        assert_eq!(sheet.result_text(), Some("New draft"));
    }

    #[test]
    fn ai_plan_proposes_and_never_acts() {
        let mut a = app();
        let _ = a.update(Message::AiFor(Sel::Pr(0)));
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
        let _ = a.update(Message::AiFor(Sel::Pr(0)));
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

    #[test]
    fn a_reply_to_a_thread_you_answered_is_already_replied_and_not_approvable() {
        let mut a = snap_ui3::replied_app();
        let fix::State::Proposal { actions, .. } = &a.fixes.list[0].state else {
            panic!("no proposal")
        };
        let reply = actions
            .iter()
            .position(|x| x.kind == daily_core::ProposalActionType::ReplyMail)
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
    fn fix_button_queues_a_fix_and_shows_the_card() {
        let mut a = app();
        let _ = a.update(Message::FixFor(FixSubject::Item(Sel::Pr(0))));
        assert!(matches!(
            a.agent_out.last(),
            Some(fix::Outgoing::Fix { .. })
        ));
        let Some(Modal::Ai(sheet)) = &a.modal else {
            panic!()
        };
        assert_eq!(sheet.fix, Some(0));
        // A second press reuses the live fix.
        let _ = a.update(Message::FixFor(FixSubject::Item(Sel::Pr(0))));
        assert_eq!(a.agent_out.len(), 1);
        assert!(a.clock.continuous || a.fixes.animating());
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
        for p in Page::ALL {
            a.page = p;
            let _ = view(&a);
        }
        let _ = a.update(Message::PaletteOpen);
        let _ = view(&a);
        a.modal = Some(Modal::Help);
        let _ = view(&a);
        let _ = a.update(Message::AiFor(Sel::Pr(0)));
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
