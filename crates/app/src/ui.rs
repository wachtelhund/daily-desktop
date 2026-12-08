//! The window. State is a [`Snapshot`] loaded synchronously from the store in
//! `boot` (so the first frame already shows cached data), then patched by
//! [`Bus`] messages streamed from background threads. No spinners; no IO here.

use crate::runtime::{self, Bus, Handles};
use crate::startup;
use crate::theme::{self, color, size, space};
use crate::vlist;
use chrono::{DateTime, Datelike, Local, Timelike};
use daily_agentlink::{AgentOpened, AgentTarget, SetupEvent, SetupPhase};
use daily_core::{ItemRef, MailItem, PrRole, Snapshot, SourceState, SyncEvent};
use daily_updater::UpdateState;
use iced::widget::{Column, button, column, container, row, scrollable, text};
use iced::{Alignment, Element, Length, Subscription, Task};
use std::sync::Arc;
use std::time::Instant;

/// Fixed row height of virtualised lists (see `vlist`).
const ROW_H: f32 = 56.0;
/// Most mail the Mail page holds in memory (paged from the store).
const MAIL_PAGE_MAX: usize = 20_000;

fn mail_list_id() -> iced::widget::Id {
    iced::widget::Id::new("mail-list")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Overview,
    Mail,
    Calendar,
    Github,
}

impl Page {
    const ALL: [Page; 4] = [Page::Overview, Page::Mail, Page::Calendar, Page::Github];

    fn label(self) -> &'static str {
        match self {
            Page::Overview => "Översikt",
            Page::Mail => "Mejl",
            Page::Calendar => "Kalender",
            Page::Github => "GitHub",
        }
    }

    fn shortcut(self) -> &'static str {
        match self {
            Page::Overview => "g o",
            Page::Mail => "g m",
            Page::Calendar => "g k",
            Page::Github => "g p",
        }
    }
}

pub struct App {
    snap: Snapshot,
    page: Page,
    /// First-run state machine (only `Complete` is persisted, as `snap.setup_complete`).
    phase: SetupPhase,
    /// The last handshake (its prompt feeds the open-agent actions).
    handshake: Option<daily_agentlink::Handshake>,
    /// One line of feedback under the first-run button.
    link_note: Option<Result<String, String>>,
    update: UpdateState,
    load_error: Option<String>,
    /// Set once the first frame has been drawn (stops the frame probe).
    drawn: bool,
    /// Full mail list for the Mail page (loaded off the UI thread on demand;
    /// until then the snapshot's mail is shown).
    mail_all: Option<Arc<Vec<MailItem>>>,
    mail_scroll: vlist::Scroll,
    /// `--bench-scroll` state.
    scroll_bench: Option<ScrollBench>,
    _handles: Handles,
}

#[derive(Debug, Clone)]
pub enum Message {
    ConnectAgent,
    Navigate(Page),
    Handshake(Result<daily_agentlink::Handshake, String>),
    OpenAgent(AgentTarget),
    AgentOpened(AgentTarget, Result<AgentOpened, String>),
    Bus(Bus),
    Restart,
    /// First redraw after boot (frame probe).
    Drawn,
    MailLoaded(Result<Arc<Vec<MailItem>>, String>),
    MailScrolled(vlist::Scroll),
    /// A frame was drawn while `--bench-scroll` runs.
    BenchFrame(Instant),
}

/// `--bench-scroll`: scroll the 5k-mail list one step per frame and record
/// frame intervals and `view` build times.
#[derive(Default)]
struct ScrollBench {
    last: Option<Instant>,
    intervals_ms: Vec<f64>,
}

/// Frames measured by `--bench-scroll`.
const BENCH_FRAMES: usize = 300;
/// Scroll step per frame (px): fast, continuous scrolling.
const BENCH_STEP: f32 = 37.0;

static VIEW_MS: std::sync::Mutex<Vec<f64>> = std::sync::Mutex::new(Vec::new());

fn load_mail() -> Task<Message> {
    Task::perform(
        async {
            daily_store::Store::open(&daily_store::default_path())
                .and_then(|s| s.mail_page(None, MAIL_PAGE_MAX))
                .map(Arc::new)
                .map_err(|e| e.to_string())
        },
        Message::MailLoaded,
    )
}

pub fn run() -> iced::Result {
    startup::mark("ui::run");
    // Fonts + snapshot load in parallel with window and GPU setup.
    startup::prewarm();
    let mut app = iced::application(boot, update, view)
        .title("Daily")
        .theme(|_: &App| theme::theme())
        .subscription(subscription)
        .default_font(theme::SANS)
        .window_size((1200.0, 800.0))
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
    startup::mark("boot done");
    (
        App {
            phase: SetupPhase::initial(snap.setup_complete),
            snap,
            page: Page::Overview,
            handshake: None,
            link_note: None,
            update: UpdateState::Idle,
            load_error,
            drawn: false,
            mail_all: None,
            mail_scroll: vlist::Scroll::default(),
            scroll_bench: None,
            _handles: handles,
        },
        Task::none(),
    )
}

fn update(app: &mut App, msg: Message) -> Task<Message> {
    match msg {
        Message::ConnectAgent => {
            // Writes one small file and runs `pbcopy`: fast, but keep it off the UI thread anyway.
            return Task::perform(
                async {
                    daily_agentlink::handshake(
                        &daily_agentlink::setup_dir(),
                        &daily_agentlink::current_cli(),
                    )
                    .map_err(|e| e.to_string())
                },
                Message::Handshake,
            );
        }
        Message::Handshake(r) => {
            let (ev, note) = match &r {
                Ok(hs) => (
                    SetupEvent::HandshakeDone { copied: hs.copied },
                    Ok(if hs.copied {
                        "Prompt copied. Paste it into your agent (Claude Code, Codex, Grok Bot, …)."
                            .to_owned()
                    } else {
                        format!("Ask your agent to follow {}.", hs.setup_file)
                    }),
                ),
                Err(e) => (SetupEvent::HandshakeFailed, Err(e.clone())),
            };
            app.phase = app.phase.next(ev);
            app.link_note = Some(note);
            app.handshake = r.ok();
        }
        Message::OpenAgent(target) => {
            let Some(prompt) = app.handshake.as_ref().map(|h| h.prompt.clone()) else {
                return Task::none();
            };
            // Writes a small file and runs `open`/`pbcopy`: keep it off the UI thread.
            return Task::perform(
                async move {
                    daily_agentlink::open_agent(target, &daily_agentlink::setup_dir(), &prompt)
                        .map_err(|e| e.to_string())
                },
                move |r| Message::AgentOpened(target, r),
            );
        }
        Message::AgentOpened(target, r) => {
            app.link_note = Some(match r {
                Ok(AgentOpened::Terminal) => {
                    Ok("Terminal opened with Claude Code. Waiting for it to set Daily up.".into())
                }
                Ok(AgentOpened::Copied) => Ok(format!(
                    "Prompt copied for {}. Paste it there.",
                    match target {
                        AgentTarget::Codex => "Codex",
                        AgentTarget::GrokBot => "Grok Bot",
                        AgentTarget::ClaudeCode => "Claude Code",
                    }
                )),
                Err(e) => Err(e),
            });
        }
        Message::Navigate(p) => {
            app.page = p;
            if p == Page::Mail {
                return load_mail();
            }
        }
        Message::MailLoaded(Ok(v)) => {
            app.mail_all = Some(v);
            if startup::bench_scroll() && app.scroll_bench.is_none() {
                app.scroll_bench = Some(ScrollBench::default());
            }
        }
        Message::MailLoaded(Err(e)) => app.load_error = Some(e),
        Message::MailScrolled(s) => app.mail_scroll = s,
        Message::BenchFrame(t) => return bench_frame(app, t),
        Message::Bus(Bus::Sync(e)) => {
            if let SyncEvent::SetupChanged { complete } = e {
                app.phase = app.phase.next(if complete {
                    SetupEvent::SetupCompleted
                } else {
                    SetupEvent::Reset
                });
            }
            let mail_changed = matches!(e, SyncEvent::Mail(_));
            app.snap.apply(e);
            if mail_changed && app.page == Page::Mail {
                return load_mail();
            }
        }
        Message::Bus(Bus::AgentContact) => app.phase = app.phase.next(SetupEvent::AgentContact),
        Message::Bus(Bus::Update(s)) => app.update = s,
        Message::Drawn => {
            app.drawn = true;
            startup::first_frame();
            if startup::bench() {
                println!("{}", startup::bench_line());
                return iced::exit();
            }
            if startup::bench_scroll() {
                app.page = Page::Mail;
                return load_mail();
            }
        }
        Message::Restart => {
            // Install + relaunch belongs to the updater (owner: daily-update).
        }
    }
    Task::none()
}

fn bench_frame(app: &mut App, t: Instant) -> Task<Message> {
    let Some(b) = app.scroll_bench.as_mut() else {
        return Task::none();
    };
    if let Some(last) = b.last {
        b.intervals_ms.push((t - last).as_secs_f64() * 1000.0);
    }
    b.last = Some(t);
    if b.intervals_ms.len() >= BENCH_FRAMES {
        let views = VIEW_MS.lock().map(|v| v.clone()).unwrap_or_default();
        println!(
            "{}",
            scroll_report(
                &b.intervals_ms,
                &views,
                app.mail_all.as_ref().map_or(0, |v| v.len())
            )
        );
        return iced::exit();
    }
    iced::widget::operation::scroll_by(
        mail_list_id(),
        iced::widget::scrollable::AbsoluteOffset {
            x: 0.0,
            y: BENCH_STEP,
        },
    )
}

fn pct(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    sorted[((sorted.len() - 1) as f64 * p).round() as usize]
}

/// One machine-readable line: frame interval and view-build percentiles.
fn scroll_report(intervals: &[f64], views: &[f64], rows: usize) -> String {
    let mut i = intervals.to_vec();
    i.sort_by(f64::total_cmp);
    let mut v = views.to_vec();
    v.sort_by(f64::total_cmp);
    let over = intervals.iter().filter(|x| **x > 17.5).count();
    format!(
        "rows={rows} frames={} frame_p50_ms={:.2} frame_p95_ms={:.2} frame_max_ms={:.2} frames_over_17_5ms={over} view_p50_ms={:.3} view_p95_ms={:.3} view_max_ms={:.3}",
        i.len(),
        pct(&i, 0.5),
        pct(&i, 0.95),
        pct(&i, 1.0),
        pct(&v, 0.5),
        pct(&v, 0.95),
        pct(&v, 1.0),
    )
}

fn subscription(app: &App) -> Subscription<Message> {
    let bus = Subscription::run(bus_stream);
    if app.scroll_bench.is_some() {
        Subscription::batch([bus, iced::window::frames().map(Message::BenchFrame)])
    } else if app.drawn {
        bus
    } else {
        // Probe for the first redraw; dropped right after so it costs nothing later.
        Subscription::batch([bus, iced::window::frames().map(|_| Message::Drawn)])
    }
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

// ---------------------------------------------------------------------------
// View
// ---------------------------------------------------------------------------

fn view(app: &App) -> Element<'_, Message> {
    if !app.drawn {
        startup::mark("view");
    }
    let body = if app.phase.is_first_run() {
        first_run(app)
    } else {
        shell(app)
    };
    container(body)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(theme::app_bg)
        .into()
}

fn mono<'a>(s: impl text::IntoFragment<'a>) -> text::Text<'a> {
    text(s).font(theme::MONO)
}

fn muted<'a>(s: impl text::IntoFragment<'a>) -> text::Text<'a> {
    text(s).size(size::SMALL).color(color::TEXT_MUTED)
}

/// First launch: ONE button and nothing else. After the click, one line of feedback and the
/// open-agent actions; once the agent talks to the socket, its progress.
fn first_run(app: &App) -> Element<'_, Message> {
    if app.phase == SetupPhase::AgentConnected {
        return container(setup_checklist(app)).center(Length::Fill).into();
    }
    let mut col = column![
        button(
            text("Connect your local agent")
                .size(size::TITLE)
                .font(theme::SANS_SEMIBOLD)
        )
        .padding([space::MD, space::XL])
        .style(theme::button_primary)
        .on_press(Message::ConnectAgent),
    ]
    .spacing(space::LG)
    .align_x(Alignment::Center);

    match app.phase {
        SetupPhase::FirstRun | SetupPhase::Complete => {}
        SetupPhase::PromptReady { .. } => {
            let mut actions = row![].spacing(space::SM);
            for t in AgentTarget::ALL {
                actions = actions.push(
                    button(text(t.label()).size(size::SMALL))
                        .padding([space::XS, space::MD])
                        .style(theme::button_ghost)
                        .on_press(Message::OpenAgent(t)),
                );
            }
            col = col.push(actions);
        }
        SetupPhase::AgentConnected => {}
    }
    // Feedback appears only after a click.
    match &app.link_note {
        Some(Ok(line)) => col = col.push(muted(line.as_str())),
        Some(Err(e)) => col = col.push(text(e.as_str()).size(size::SMALL).color(color::ORANGE)),
        _ => {}
    }
    container(col).center(Length::Fill).into()
}

/// Dot and colour for a source state (rail footer, first-run checklist).
fn state_mark(s: &SourceState) -> (&'static str, iced::Color) {
    match s {
        SourceState::Ok => ("●", color::CYAN),
        SourceState::Syncing => ("◌", color::VIOLET),
        SourceState::Off => ("○", color::TEXT_MUTED),
        SourceState::PermissionNeeded { .. }
        | SourceState::SetupNeeded { .. }
        | SourceState::Error { .. } => ("●", color::ORANGE),
    }
}

/// The live checklist while the agent configures Daily: one row per source, nothing to click.
fn setup_checklist(app: &App) -> Element<'_, Message> {
    let (green, total) = daily_agentlink::state::progress(&app.snap.sources);
    let mut col = column![
        row![
            text("Your agent is setting up Daily")
                .size(size::TITLE)
                .font(theme::SANS_SEMIBOLD),
            mono(format!("{green}/{total}"))
                .size(size::TITLE)
                .color(color::CYAN),
        ]
        .spacing(space::MD)
        .align_y(Alignment::Center)
    ]
    .spacing(space::SM)
    .width(Length::Fixed(space::CHECKLIST));
    for kind in daily_core::SourceKind::ALL {
        let status = app.snap.sources.iter().find(|s| s.kind == kind);
        let state = status
            .filter(|s| s.enabled)
            .map_or(SourceState::Off, |s| s.state.clone());
        let (dot, c) = state_mark(&state);
        let detail = if state == SourceState::Off {
            "waiting".to_owned()
        } else {
            state.describe_en()
        };
        col = col.push(
            row![
                mono(dot).size(size::SMALL).color(c),
                text(kind.label_en())
                    .size(size::BODY)
                    .width(Length::Fixed(space::CHECKLIST_LABEL)),
                text(detail)
                    .size(size::SMALL)
                    .color(if state.needs_action() {
                        color::ORANGE
                    } else {
                        color::TEXT_MUTED
                    }),
            ]
            .spacing(space::MD)
            .align_y(Alignment::Center),
        );
    }
    col.into()
}

fn shell(app: &App) -> Element<'_, Message> {
    let mut nav = Column::new()
        .spacing(space::XS)
        .padding(space::MD)
        .width(Length::Fixed(space::RAIL));
    nav = nav.push(
        container(
            mono("DAILY")
                .size(size::TITLE)
                .font(theme::MONO_BOLD)
                .color(color::CYAN),
        )
        .padding([space::SM, space::MD]),
    );
    for p in Page::ALL {
        nav = nav.push(
            button(
                row![
                    text(p.label()).size(size::BODY),
                    iced::widget::space::horizontal(),
                    mono(p.shortcut())
                        .size(size::CAPTION)
                        .color(color::TEXT_MUTED)
                ]
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([space::SM, space::MD])
            .style(theme::nav_item(app.page == p))
            .on_press(Message::Navigate(p)),
        );
    }
    nav = nav.push(iced::widget::space::vertical());
    nav = nav.push(sources_footer(app));
    let rail = container(nav).height(Length::Fill).style(theme::rail);

    let content = match app.page {
        Page::Overview => overview(app),
        Page::Mail => mail_page(app),
        Page::Calendar => list_page("Kalender", event_rows(app, usize::MAX)),
        Page::Github => list_page("GitHub", github_rows(app, usize::MAX)),
    };
    row![
        rail,
        container(content).width(Length::Fill).height(Length::Fill)
    ]
    .into()
}

fn sources_footer(app: &App) -> Element<'_, Message> {
    let mut col = Column::new().spacing(space::XS);
    if let Some(e) = &app.load_error {
        col = col.push(text(e.clone()).size(size::CAPTION).color(color::ORANGE));
    }
    for s in &app.snap.sources {
        let (dot, c) = state_mark(&s.state);
        col = col.push(
            row![
                mono(dot).size(size::CAPTION).color(c),
                muted(s.kind.label_sv()),
                iced::widget::space::horizontal(),
                mono(s.item_count.to_string())
                    .size(size::CAPTION)
                    .color(color::TEXT_MUTED)
            ]
            .spacing(space::SM)
            .align_y(Alignment::Center),
        );
    }
    col = col.push(
        mono(format!("v{}", daily_updater::CURRENT_VERSION))
            .size(size::CAPTION)
            .color(color::TEXT_MUTED),
    );
    col.into()
}

const WEEKDAYS: [&str; 7] = [
    "måndag", "tisdag", "onsdag", "torsdag", "fredag", "lördag", "söndag",
];
const MONTHS: [&str; 12] = [
    "januari",
    "februari",
    "mars",
    "april",
    "maj",
    "juni",
    "juli",
    "augusti",
    "september",
    "oktober",
    "november",
    "december",
];

fn date_title(now: DateTime<Local>) -> String {
    let wd = WEEKDAYS[now.weekday().num_days_from_monday() as usize];
    let mut t = format!("{wd} {} {}", now.day(), MONTHS[now.month0() as usize]);
    if let Some(first) = t.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    t
}

fn greeting(now: DateTime<Local>) -> &'static str {
    match now.hour() {
        5..=9 => "God morgon",
        10..=17 => "Hej",
        _ => "God kväll",
    }
}

fn header(app: &App) -> Element<'_, Message> {
    let now = Local::now();
    let mut right = row![].spacing(space::SM).align_y(Alignment::Center);
    if let UpdateState::Ready { version } | UpdateState::Available { version } = &app.update {
        let ready = matches!(app.update, UpdateState::Ready { .. });
        let label = if ready {
            "Uppdatering redo"
        } else {
            "Ny version"
        };
        let mut pill = row![
            text(label).size(size::SMALL),
            mono(format!("v{version}")).size(size::SMALL)
        ]
        .spacing(space::SM)
        .align_y(Alignment::Center);
        if ready {
            pill = pill.push(
                button(text("Starta om").size(size::SMALL))
                    .padding([space::XXS, space::SM])
                    .style(theme::button_ghost)
                    .on_press(Message::Restart),
            );
        }
        right = right.push(
            container(pill)
                .padding([space::XS, space::MD])
                .style(theme::indicator),
        );
    }
    row![
        column![
            row![
                muted("Översikt"),
                mono(format!("· v.{}", now.iso_week().week()))
                    .size(size::SMALL)
                    .color(color::TEXT_MUTED)
            ]
            .spacing(space::XS),
            text(date_title(now))
                .size(size::HEADLINE)
                .font(theme::SANS_BOLD),
        ]
        .spacing(space::XS),
        iced::widget::space::horizontal(),
        right,
    ]
    .align_y(Alignment::Center)
    .into()
}

fn kpi<'a>(label: &'a str, n: usize, accent: iced::Color) -> Element<'a, Message> {
    container(
        column![
            mono(n.to_string())
                .size(size::KPI)
                .font(theme::MONO_BOLD)
                .color(accent),
            muted(label)
        ]
        .spacing(space::XS),
    )
    .padding(space::LG)
    .width(Length::Fill)
    .style(theme::card)
    .into()
}

fn card<'a>(title: &'a str, body: Element<'a, Message>) -> Element<'a, Message> {
    container(
        column![
            text(title).size(size::TITLE).font(theme::SANS_SEMIBOLD),
            body
        ]
        .spacing(space::MD),
    )
    .padding(space::LG)
    .width(Length::Fill)
    .style(theme::card)
    .into()
}

fn overview(app: &App) -> Element<'_, Message> {
    let now = Local::now();
    let today = now.date_naive();
    let meetings = app
        .snap
        .events
        .iter()
        .filter(|e| e.start.with_timezone(&Local).date_naive() == today)
        .count();
    let to_answer = app.snap.mail.iter().filter(|m| m.needs_reply).count();
    let prs = app.snap.pull_requests.len();

    let kpis = row![
        kpi("Möten i dag", meetings, color::CYAN),
        kpi("Mejl att svara på", to_answer, color::MAGENTA),
        kpi("PR:er", prs, color::CYAN),
    ]
    .spacing(space::LG);

    let brief: Element<'_, Message> = match &app.snap.brief {
        Some(b) => {
            let mut c = column![
                muted(format!("{},", greeting(now))),
                text("Det här väntar på dig i dag")
                    .size(size::HEADLINE)
                    .font(theme::SANS_BOLD),
                text(&b.text).size(size::BODY),
            ]
            .spacing(space::SM);
            for (i, p) in b.priorities.iter().enumerate() {
                let mut line = column![text(&p.title).size(size::BODY).font(theme::SANS_SEMIBOLD)];
                if let Some(why) = &p.why {
                    line = line.push(muted(why));
                }
                c = c.push(
                    row![
                        mono(format!("{}", i + 1))
                            .size(size::SMALL)
                            .font(theme::MONO_BOLD)
                            .color(color::MAGENTA),
                        line
                    ]
                    .spacing(space::MD),
                );
            }
            c.into()
        }
        None => column![
            muted(format!("{},", greeting(now))),
            text("Det här väntar på dig i dag")
                .size(size::HEADLINE)
                .font(theme::SANS_BOLD),
            muted("Briefen skrivs när AI-källan är kopplad."),
        ]
        .spacing(space::SM)
        .into(),
    };
    let brief = container(brief)
        .padding(space::XL)
        .width(Length::FillPortion(7))
        .style(theme::card_accent);
    let cal = container(card("Kalender", event_rows(app, 6))).width(Length::FillPortion(5));

    let lower = row![
        card("Mejl som behöver svar", mail_rows(app, 6)),
        card("GitHub", github_rows(app, 6))
    ]
    .spacing(space::LG);

    scrollable(
        column![
            header(app),
            kpis,
            row![brief, cal].spacing(space::LG),
            lower
        ]
        .spacing(space::XL)
        .padding(space::XXL),
    )
    .height(Length::Fill)
    .into()
}

fn list_page<'a>(title: &'a str, rows: Element<'a, Message>) -> Element<'a, Message> {
    scrollable(
        column![
            text(title).size(size::HEADLINE).font(theme::SANS_BOLD),
            card(title, rows)
        ]
        .spacing(space::XL)
        .padding(space::XXL),
    )
    .height(Length::Fill)
    .into()
}

fn empty<'a>(s: &'a str) -> Element<'a, Message> {
    muted(s).into()
}

fn item_row<'a>(
    lead: String,
    lead_color: iced::Color,
    title: &'a str,
    sub: String,
    tag: Option<(String, iced::Color)>,
) -> Element<'a, Message> {
    let mut r = row![
        mono(lead)
            .size(size::SMALL)
            .color(lead_color)
            .width(Length::Fixed(56.0)),
        column![text(title).size(size::BODY), muted(sub)]
            .spacing(space::XXS)
            .width(Length::Fill),
    ]
    .spacing(space::MD)
    .align_y(Alignment::Center);
    if let Some((t, c)) = tag {
        r = r.push(
            container(text(t).size(size::CAPTION))
                .padding([space::XXS, space::SM])
                .style(theme::pill(c)),
        );
    }
    r.into()
}

/// The Mail page: every cached mail in one virtualised list.
fn mail_page(app: &App) -> Element<'_, Message> {
    let t = app.scroll_bench.is_some().then(Instant::now);
    let items: &[MailItem] = match &app.mail_all {
        Some(v) => v,
        None => &app.snap.mail,
    };
    let body: Element<'_, Message> = if items.is_empty() {
        empty("Inga mejl.")
    } else {
        vlist::view(
            mail_list_id(),
            items,
            ROW_H,
            app.mail_scroll,
            |m| mail_row(app, m),
            |v| Message::MailScrolled(vlist::Scroll::from_viewport(&v)),
        )
    };
    let page = column![
        row![
            text("Mejl").size(size::HEADLINE).font(theme::SANS_BOLD),
            mono(items.len().to_string())
                .size(size::SMALL)
                .color(color::TEXT_MUTED),
        ]
        .spacing(space::MD)
        .align_y(Alignment::Center),
        container(body)
            .padding(space::LG)
            .style(theme::card)
            .height(Length::Fill),
    ]
    .spacing(space::XL)
    .padding(space::XXL)
    .into();
    if let (Some(t), Ok(mut v)) = (t, VIEW_MS.lock()) {
        v.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    page
}

fn mail_row<'a>(app: &'a App, m: &'a MailItem) -> Element<'a, Message> {
    let when = m.received.with_timezone(&Local).format("%H:%M").to_string();
    let tag = app.snap.insight_for(&ItemRef::Mail(m.id.clone())).map(|i| {
        let label = match i.priority {
            daily_core::Priority::Urgent => "Brådskande",
            daily_core::Priority::High => "Viktigt",
            daily_core::Priority::Normal => "Normal",
            daily_core::Priority::Low => "Låg",
        };
        (label.to_owned(), theme::priority_color(i.priority))
    });
    item_row(
        when,
        color::TEXT_MUTED,
        &m.subject,
        m.from_name.clone(),
        tag,
    )
}

fn mail_rows(app: &App, limit: usize) -> Element<'_, Message> {
    let items: Vec<_> = app
        .snap
        .mail
        .iter()
        .filter(|m| m.needs_reply || limit == usize::MAX)
        .take(limit)
        .collect();
    if items.is_empty() {
        return empty("Inga mejl väntar på svar.");
    }
    let mut c = Column::new().spacing(space::MD);
    for m in items {
        let when = m.received.with_timezone(&Local).format("%H:%M").to_string();
        let tag = app.snap.insight_for(&ItemRef::Mail(m.id.clone())).map(|i| {
            let label = match i.priority {
                daily_core::Priority::Urgent => "Brådskande",
                daily_core::Priority::High => "Viktigt",
                daily_core::Priority::Normal => "Normal",
                daily_core::Priority::Low => "Låg",
            };
            (label.to_owned(), theme::priority_color(i.priority))
        });
        c = c.push(item_row(
            when,
            color::TEXT_MUTED,
            &m.subject,
            m.from_name.clone(),
            tag,
        ));
    }
    c.into()
}

fn event_rows(app: &App, limit: usize) -> Element<'_, Message> {
    if app.snap.events.is_empty() {
        return empty("Inga möten.");
    }
    let mut c = Column::new().spacing(space::MD);
    for e in app.snap.events.iter().take(limit) {
        let start = e.start.with_timezone(&Local);
        let lead = if e.all_day {
            "heldag".to_owned()
        } else {
            start.format("%H:%M").to_string()
        };
        let mins = (e.end - e.start).num_minutes();
        let tag = matches!(e.attendance, daily_core::Attendance::NeedsAction)
            .then(|| ("Svara".to_owned(), color::MAGENTA));
        c = c.push(item_row(
            lead,
            color::CYAN,
            &e.title,
            format!("{} · {mins} min", e.calendar),
            tag,
        ));
    }
    c.into()
}

fn github_rows(app: &App, limit: usize) -> Element<'_, Message> {
    if app.snap.pull_requests.is_empty() && app.snap.issues.is_empty() {
        return empty("Inget väntar på GitHub.");
    }
    let mut c = Column::new().spacing(space::MD);
    for p in app.snap.pull_requests.iter().take(limit) {
        let role = match p.role {
            PrRole::ReviewRequested => ("Granska".to_owned(), color::MAGENTA),
            PrRole::Authored => match p.ci {
                daily_core::CiState::Failing => ("CI rött".to_owned(), color::ORANGE),
                _ => ("Din".to_owned(), color::CYAN),
            },
        };
        c = c.push(item_row(
            format!("#{}", p.number),
            color::CYAN,
            &p.title,
            p.repo.clone(),
            Some(role),
        ));
    }
    for i in app
        .snap
        .issues
        .iter()
        .take(limit.saturating_sub(app.snap.pull_requests.len()))
    {
        c = c.push(item_row(
            format!("#{}", i.number),
            color::TEXT_MUTED,
            &i.title,
            i.repo.clone(),
            Some(("Ärende".to_owned(), color::TEXT_MUTED)),
        ));
    }
    c.into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use daily_core::SyncEvent;

    #[test]
    fn swedish_date_title() {
        let d = Local.with_ymd_and_hms(2026, 12, 8, 9, 0, 0).unwrap();
        assert_eq!(date_title(d), "Tisdag 8 december");
        assert_eq!(greeting(d), "God morgon");
    }

    #[test]
    fn sync_event_reaches_snapshot() {
        let mut s = Snapshot::default();
        s.apply(SyncEvent::SetupChanged { complete: true });
        assert!(s.setup_complete);
    }
}
