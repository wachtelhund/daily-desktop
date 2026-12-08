//! Headless screenshots of every screen (`scripts/snap.sh`).
//!
//! Each screen is an [`App`] state built from [`demo`] data with a fixed
//! "now", rendered by `iced_test`'s simulator (tiny-skia, no window, works
//! with the screen locked) at 1440x900 logical px, 2x scale, into `$SNAP_DIR`.
//!
//! Adding a screen: push a `(name, description, App)` in [`screens`]. Page
//! owners add their own states (selected item, open sheet, empty state …).

use super::*;
use crate::theme::size;
use daily_core::{Permission, SourceKind, SourceState};
use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const SIZE: (f32, f32) = (1440.0, 900.0);

/// An [`App`] on demo data at the fixed demo "now", first frame already drawn.
pub fn demo_app(snap: Snapshot) -> App {
    let (sync, _) = std::sync::mpsc::channel();
    let (update, _) = std::sync::mpsc::channel();
    let mut a = App::new(snap, None, Handles { sync, update });
    a.now = demo::now();
    a.week_start = derived::monday_of(a.now.date_naive());
    a.cal_day = a.now.date_naive();
    a.drawn = true;
    a.rebuild();
    settle(&mut a);
    a
}

/// Every animation finished (static screenshots).
fn settle(a: &mut App) {
    let t0 = a.clock.boot;
    a.page_since = t0;
    a.cards_since = t0;
    a.modal_since = t0;
    a.clock.now = t0 + std::time::Duration::from_secs(30);
}

/// Fabricated agent traffic for the activity rail (ids from the demo snapshot).
fn demo_activity(a: &mut App) {
    use daily_core::{
        ActionStatus, AgentDelivery, AgentItem, AgentItemType, AgentKind, AgentResult, Proposal,
        ResultStatus,
    };
    let now = demo::now().with_timezone(&chrono::Utc);
    let ago = |s: i64| now - chrono::Duration::seconds(s);
    let long = demo::is_long();
    let item = |kind, id: &str| {
        Some(AgentItem {
            kind,
            id: id.to_owned(),
        })
    };
    let result = |id: &str, kind, status, it| AgentResult {
        request_id: id.to_owned(),
        kind,
        status,
        summary: None,
        draft: None,
        error: None,
        link: None,
        actions: Vec::new(),
        proposal: None,
        item: it,
        matter_id: None,
        received_at: now,
        error_code: None,
    };
    let mail0 = a.snap.mail[0].id.clone();
    let mail2 = a.snap.mail[2].id.clone();
    let pr0 = a.snap.pull_requests[0].id.clone();
    let arc0 = a.snap.arc[0].id.clone();
    let f = &mut a.activity;
    // Oldest first: the feed shows newest on top.
    let mut done = result(
        "req-ask",
        AgentKind::Ask,
        ResultStatus::Done,
        item(AgentItemType::Pr, &pr0),
    );
    done.link = Some("https://github.com/acme/app/pull/88#comment".into());
    f.on_request(
        "req-ask",
        AgentKind::Ask,
        AgentDelivery::Delivered,
        ago(3 * 3600),
    );
    f.on_result(done, ago(3 * 3600));
    let mut failed = result(
        "req-fix-arc",
        AgentKind::Fix,
        ResultStatus::Failed,
        item(AgentItemType::Arc, &arc0),
    );
    failed.error = Some(if long {
        "The Arc API answered 503 Service Unavailable three times in a row while fetching the commissioning checklist; the agent gave up after the retry budget".into()
    } else {
        "Arc did not answer (503)".into()
    });
    f.on_request(
        "req-fix-arc",
        AgentKind::Fix,
        AgentDelivery::Delivered,
        ago(40 * 60),
    );
    f.on_result(failed, ago(40 * 60));
    f.on_request(
        "req-read",
        AgentKind::MarkRead,
        AgentDelivery::Retrying {
            attempts: 2,
            next_attempt: now,
            error: "connection refused".into(),
        },
        ago(9 * 60),
    );
    f.on_request(
        "req-draft",
        AgentKind::DraftReply,
        AgentDelivery::Delivered,
        ago(95),
    );
    a.activity.on_result(
        AgentResult {
            item: item(AgentItemType::Mail, &mail2),
            ..result(
                "req-draft",
                AgentKind::DraftReply,
                ResultStatus::Running,
                None,
            )
        },
        ago(95),
    );
    let mut fix = result(
        "req-fix",
        AgentKind::Fix,
        ResultStatus::Done,
        item(AgentItemType::Mail, &mail0),
    );
    let forward = if long {
        "Forward the countersigned pilot contract and the data-retention addendum to legal, finance and the customer's procurement team"
    } else {
        "Forward the contract to legal"
    };
    fix.proposal = Some(Proposal {
        summary: "Get the redlines signed before Friday".into(),
        actions: vec![
            super::activity::tests::action(
                "a1",
                forward,
                ActionStatus::Done,
                Some("https://mail.example.invalid/sent/1"),
            ),
            super::activity::tests::action(
                "a2",
                "Reply to Maya with the timeline",
                ActionStatus::Running,
                None,
            ),
            super::activity::tests::action(
                "a3",
                "Add a note on the Arc project",
                ActionStatus::Proposed,
                None,
            ),
        ],
        proposed_at: None,
    });
    a.activity.on_request(
        "req-fix",
        AgentKind::Fix,
        AgentDelivery::Delivered,
        ago(4 * 60),
    );
    a.activity.on_result(fix, ago(4 * 60));
}

fn with(mut a: App, f: impl FnOnce(&mut App)) -> App {
    f(&mut a);
    a
}

/// Every screen: (file name, what it shows, state).
pub fn screens() -> Vec<(&'static str, &'static str, App)> {
    let mut v = core_screens();
    v.extend(super::snap_ui3::screens());
    v
}

fn core_screens() -> Vec<(&'static str, &'static str, App)> {
    let first_run = {
        let mut s = demo::snapshot();
        s.setup_complete = false;
        s.sources = demo::sources(|_| SourceState::Off);
        s
    };
    let setup = {
        let mut s = first_run.clone();
        s.sources = demo::sources(|k| match k {
            SourceKind::Mail => SourceState::Ok,
            SourceKind::Calendar => SourceState::PermissionNeeded {
                permission: Permission::Calendar,
                binary: "Daily.app".into(),
            },
            SourceKind::Github => SourceState::Syncing,
            SourceKind::Ai | SourceKind::Arc => SourceState::Off,
        });
        s
    };
    vec![
        (
            "first-run",
            "First launch: the one button",
            demo_app(first_run.clone()),
        ),
        (
            "ongoing-home",
            "Ongoing (home): agent matters with status, steps and Do it for me",
            demo_app(demo::snapshot()),
        ),
        (
            "matter-detail",
            "A matter: full next steps, Do it preview, Sources collapsed",
            with(demo_app(demo::snapshot()), |a| {
                let _ = a.update(Message::OpenMatter(0));
            }),
        ),
        (
            "matter-detail-sources-open",
            "A matter with the Sources chips shown",
            with(demo_app(demo::snapshot()), |a| {
                let _ = a.update(Message::OpenMatter(0));
                let _ = a.update(Message::ToggleSources);
            }),
        ),
        (
            "settings",
            "Settings: agent connection and source health",
            with(demo_app(demo::snapshot()), |a| a.page = Page::Settings),
        ),
        (
            "ongoing-empty",
            "Ongoing before the agent has pushed any matters",
            with(demo_app(demo::snapshot()), |a| {
                a.snap.matters.clear();
                a.rebuild();
            }),
        ),
        (
            "first-run-clicked",
            "After the click: open-agent actions and the webhook hint",
            with(demo_app(first_run.clone()), |a| {
                a.first_run.force_prompt_ready()
            }),
        ),
        (
            "setup-progress",
            "Agent connected: live setup checklist",
            with(demo_app(setup), |a| a.first_run.force_connected()),
        ),
        (
            "home-do-next",
            "Do next: ranked items across all sources, agent activity rail",
            with(demo_app(demo::snapshot()), |a| a.page = Page::Overview),
        ),
        (
            "activity-feed",
            "Home with live agent activity: fix running, done with links, retrying, failed",
            with(demo_app(demo::snapshot()), |a| {
                a.page = Page::Overview;
                demo_activity(a);
            }),
        ),
        (
            "evidence-mail",
            "Evidence: a matter's mail thread opened from its Sources chips (read-only, back to the matter)",
            with(demo_app(demo::snapshot()), |a| {
                a.page = Page::Ongoing;
                let _ = a.update(Message::OpenEvidence(0, 0));
                let _ = a.update(Message::MailBody(
                    a.sel_mail.clone().unwrap_or_default(),
                    Ok(demo::mail_body()),
                ));
            }),
        ),
        (
            "evidence-unresolved",
            "Evidence without a local copy (a chat thread): open the original",
            with(demo_app(demo::snapshot()), |a| {
                a.page = Page::Ongoing;
                // Harbor Street grid matter, its Discord source.
                let mi = a
                    .snap
                    .matters
                    .iter()
                    .position(|m| m.id == "m-harbor-depot-grid")
                    .unwrap_or(0);
                let si = a.snap.matters[mi]
                    .sources
                    .iter()
                    .position(|s| s.kind == daily_core::matters::MatterSourceType::Discord)
                    .unwrap_or(0);
                let _ = a.update(Message::OpenEvidence(mi as u32, si as u32));
            }),
        ),
        (
            "mail",
            "Mail, nothing selected",
            with(demo_app(demo::snapshot()), |a| a.page = Page::Mail),
        ),
        (
            "mail-thread",
            "Mail with a thread, AI insight and draft",
            with(demo_app(demo::snapshot()), |a| {
                a.page = Page::Mail;
                let _ = a.select(Sel::Mail(0));
            }),
        ),
        (
            "mail-reader",
            "Mail reader: rendered body (links, bold, signature), quoted history collapsed",
            with(demo_app(demo::snapshot()), |a| {
                a.page = Page::Mail;
                let _ = a.select(Sel::Mail(0));
                let _ = a.update(Message::MailBody(
                    a.sel_mail.clone().unwrap_or_default(),
                    Ok(demo::mail_body()),
                ));
            }),
        ),
        (
            "mail-act",
            "Act on a mail: the prompt box with the mail attached",
            with(demo_app(demo::snapshot()), |a| {
                a.page = Page::Mail;
                let _ = a.select(Sel::Mail(0));
                let _ = a.update(Message::MailBody(
                    a.sel_mail.clone().unwrap_or_default(),
                    Ok(demo::mail_body()),
                ));
                let _ = a.update(Message::ActFor(super::FixSubject::Item(Sel::Mail(0))));
            }),
        ),
        (
            "mail-draft-pending",
            "Reply draft requested from the user's agent: drafting card with sweep",
            with(demo_app(demo::snapshot()), |a| {
                a.page = Page::Mail;
                let _ = a.select(Sel::Mail(0));
                let _ = a.update(Message::MailBody(
                    a.sel_mail.clone().unwrap_or_default(),
                    Ok(demo::mail_body()),
                ));
                let _ = a.update(Message::AgentDraft);
                if let Some(d) = a.draft_req.as_mut() {
                    d.since = a.clock.now - std::time::Duration::from_millis(14_600);
                }
            }),
        ),
        (
            "mail-draft-ready",
            "The agent's reply draft landed in the editor",
            with(demo_app(demo::snapshot()), |a| {
                a.page = Page::Mail;
                let _ = a.select(Sel::Mail(0));
                let _ = a.update(Message::MailBody(
                    a.sel_mail.clone().unwrap_or_default(),
                    Ok(demo::mail_body()),
                ));
                let _ = a.update(Message::AgentDraft);
                let request_id = a
                    .draft_req
                    .as_ref()
                    .map(|d| d.request_id.clone())
                    .unwrap_or_default();
                let _ = a.update(Message::AgentDrafted {
                    request_id,
                    result: Ok(demo::agent_draft()),
                });
            }),
        ),
        (
            "mail-draft-failed",
            "The agent could not draft: error with Retry",
            with(demo_app(demo::snapshot()), |a| {
                a.page = Page::Mail;
                let _ = a.select(Sel::Mail(0));
                let _ = a.update(Message::AgentDraft);
                let request_id = a
                    .draft_req
                    .as_ref()
                    .map(|d| d.request_id.clone())
                    .unwrap_or_default();
                let _ = a.update(Message::AgentDrafted {
                    request_id,
                    result: Err("Mailbox is locked for maintenance; try again in a minute.".into()),
                });
            }),
        ),
        (
            "calendar",
            "Week calendar with an event selected",
            with(demo_app(demo::snapshot()), |a| {
                a.page = Page::Calendar;
                let _ = a.select(Sel::Event(3));
            }),
        ),
        (
            "mail-filter-empty",
            "Mail, Starred filter with nothing starred",
            with(demo_app(demo::snapshot()), |a| {
                a.page = Page::Mail;
                for m in &mut a.snap.mail {
                    m.flagged = false;
                }
                a.rebuild();
                a.mail_filter = derived::MailFilter::Starred;
            }),
        ),
        (
            "mail-empty",
            "Mail before the agent has pushed any",
            with(
                demo_app(Snapshot {
                    setup_complete: true,
                    sources: demo::sources(|_| SourceState::Ok),
                    ..Snapshot::default()
                }),
                |a| a.page = Page::Mail,
            ),
        ),
        (
            "calendar-today",
            "Week calendar, today's agenda, nothing selected",
            with(demo_app(demo::snapshot()), |a| a.page = Page::Calendar),
        ),
        (
            "calendar-empty",
            "Calendar before the agent has pushed any events",
            with(
                demo_app(Snapshot {
                    setup_complete: true,
                    sources: demo::sources(|_| SourceState::Ok),
                    ..Snapshot::default()
                }),
                |a| a.page = Page::Calendar,
            ),
        ),
        (
            "github",
            "GitHub with a PR selected",
            with(demo_app(demo::snapshot()), |a| {
                a.page = Page::Github;
                let _ = a.select(Sel::Pr(0));
            }),
        ),
        (
            "palette",
            "Command palette (Cmd+K) with a query",
            with(demo_app(demo::snapshot()), |a| {
                let _ = a.open_palette();
                let _ = a.update(Message::PaletteQuery("roadmap".into()));
            }),
        ),
        (
            "activity-fixtures",
            "Activity tray over Ongoing: running, needs you, queued, done and failed requests",
            with(demo_app(demo::snapshot()), |a| {
                a.page = Page::Ongoing;
                // The tray measures age against the wall clock: keep the
                // fixtures' ages (seconds to minutes) relative to now.
                let by = chrono::Utc::now() - demo::now().with_timezone(&chrono::Utc);
                let entries = demo::activity()
                    .into_iter()
                    .map(|mut e| {
                        e.created_at += by;
                        e.finished_at = e.finished_at.map(|t| t + by);
                        e
                    })
                    .collect();
                a.tray.load(entries, a.clock.now);
                let _ = super::update(a, Message::Navigate(Page::Activity));
            }),
        ),
        (
            "palette-matters",
            "Command palette, empty query: ongoing matters first",
            with(demo_app(demo::snapshot()), |a| {
                let _ = a.open_palette();
            }),
        ),
        (
            "ai-sheet",
            "Let AI fix it, on the urgent mail",
            with(demo_app(demo::snapshot()), |a| {
                a.page = Page::Mail;
                let _ = a.select(Sel::Mail(0));
                let _ = a.open_ai(Some(Sel::Mail(0)));
            }),
        ),
        (
            "update-pill",
            "Update ready indicator",
            with(demo_app(demo::snapshot()), |a| {
                a.update = UpdateState::Ready {
                    version: "0.2.1".parse().expect("version"),
                };
            }),
        ),
        (
            "empty",
            "First sync: nothing cached yet, skeletons (no spinners)",
            demo_app(Snapshot {
                setup_complete: true,
                sources: demo::sources(|_| SourceState::Syncing)
                    .into_iter()
                    .map(|mut s| {
                        s.last_sync = None;
                        s.item_count = 0;
                        s
                    })
                    .collect(),
                ..Snapshot::default()
            }),
        ),
    ]
}

pub fn settings() -> iced::Settings {
    iced::Settings {
        fonts: theme::FONT_FILES
            .iter()
            .map(|f| Cow::Borrowed(*f))
            .collect(),
        default_font: theme::SANS,
        default_text_size: size::BODY.into(),
        ..Default::default()
    }
}

/// Render one app state to `<dir>/<name>.png` at 1440x900 (@2x).
pub fn render(app: &App, dir: &Path, name: &str) -> PathBuf {
    render_at(app, dir, name, SIZE)
}

/// Render one app state at a logical window `size` (@2x).
pub fn render_at(app: &App, dir: &Path, name: &str, size: (f32, f32)) -> PathBuf {
    let mut sim = iced_test::Simulator::with_size(settings(), size, view(app));
    let shot = sim.snapshot(&theme::theme()).expect("snapshot");
    // iced_test names the file `<stem>-<renderer>.png` and only writes it when absent.
    let tmp = format!("{name}_tmp");
    let prefix = format!("{tmp}-");
    let clean = || {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let f = entry.file_name();
            if f.to_string_lossy().starts_with(&prefix) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    };
    clean();
    shot.matches_image(dir.join(format!("{tmp}.png")))
        .expect("write png");
    let written = std::fs::read_dir(dir)
        .expect("snap dir")
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .is_some_and(|f| f.to_string_lossy().starts_with(&prefix))
        })
        .expect("png written");
    let out = dir.join(format!("{name}.png"));
    std::fs::rename(&written, &out).expect("rename png");
    out
}

/// `SNAP_SIZES=900x600,1440x900` -> logical sizes.
fn sizes() -> Option<Vec<(f32, f32)>> {
    let v = std::env::var("SNAP_SIZES").ok()?;
    let parsed: Vec<_> = v
        .split(',')
        .filter_map(|s| {
            let (w, h) = s.trim().split_once('x')?;
            Some((w.parse().ok()?, h.parse().ok()?))
        })
        .collect();
    (!parsed.is_empty()).then_some(parsed)
}

#[test]
#[ignore = "renders PNGs; run through scripts/snap.sh"]
fn snap_all() {
    let dir = PathBuf::from(std::env::var("SNAP_DIR").unwrap_or_else(|_| "snap".into()));
    std::fs::create_dir_all(&dir).expect("snap dir");
    let only = std::env::var("SNAP_ONLY").ok();
    // SNAP_SETS=demo,long (default demo).
    let sets = std::env::var("SNAP_SETS").unwrap_or_else(|_| "demo".into());
    let sizes = sizes();
    let mut index = String::from(
        "# Screens\n\nRendered by `scripts/snap.sh` (@2x). `-long` = long-text / HTML-entity stress fixtures; `@WxH` = window size.\n\n| Screen | Shows |\n| --- | --- |\n",
    );
    for set in sets.split(',') {
        let long = set.trim() == "long";
        demo::set_long(long);
        for (name, what, app) in screens() {
            if only
                .as_deref()
                .is_some_and(|o| !o.split(',').any(|x| x == name))
            {
                continue;
            }
            let base = if long {
                format!("{name}-long")
            } else {
                name.to_owned()
            };
            match &sizes {
                None => {
                    index.push_str(&format!("| [{base}]({base}.png) | {what} |\n"));
                    let p = render(&app, &dir, &base);
                    println!("snap: {}", p.display());
                }
                Some(list) => {
                    let mut links = Vec::new();
                    for &(w, h) in list {
                        let file = format!("{base}@{w}x{h}");
                        let p = render_at(&app, &dir, &file, (w, h));
                        println!("snap: {}", p.display());
                        links.push(format!("[{w}x{h}]({file}.png)"));
                    }
                    index.push_str(&format!("| {base} {} | {what} |\n", links.join(" ")));
                }
            }
        }
    }
    demo::set_long(false);
    std::fs::write(dir.join("INDEX.md"), index).expect("index");
}

#[test]
fn every_long_screen_builds() {
    demo::set_long(true);
    for (_, _, app) in screens() {
        let _ = view(&app);
    }
    demo::set_long(false);
}

// --- Animation frames (`scripts/snap.sh --frames`) ---------------------------------

/// Timestamps (ms after the animation starts) rendered for each animation.
pub const FRAMES_MS: [u64; 6] = [0, 80, 160, 320, 600, 900];

/// An animation: name, what it shows, and the app at `t` after its start.
type Anim = (&'static str, &'static str, fn(Duration) -> App);

/// Everything long settled, then `f` starts its animation at the returned origin.
fn at(mut a: App, t: Duration, f: impl FnOnce(&mut App, Instant)) -> App {
    let t0 = a.clock.boot + Duration::from_secs(60);
    let old = t0 - Duration::from_secs(30);
    a.clock.boot = old;
    a.page_since = old;
    a.cards_since = old;
    a.modal_since = old;
    f(&mut a, t0);
    a.clock.now = t0 + t;
    a
}

pub fn animations() -> Vec<Anim> {
    vec![
        (
            "boot",
            "Boot: cached overview at once, scanline sweep + card cascade",
            |t| {
                at(demo_app(demo::snapshot()), t, |a, t0| {
                    a.clock.boot = t0;
                    a.cards_since = t0;
                })
            },
        ),
        (
            "view",
            "View transition into Calendar (spring slide + fade)",
            |t| {
                at(demo_app(demo::snapshot()), t, |a, t0| {
                    a.page = Page::Calendar;
                    a.page_since = t0;
                    a.cards_since = t0;
                })
            },
        ),
        (
            "palette",
            "Command palette open (spring scale + fade)",
            |t| {
                at(demo_app(demo::snapshot()), t, |a, t0| {
                    let _ = a.open_palette();
                    a.modal_since = t0;
                })
            },
        ),
    ]
}

/// Tile frames side by side at half resolution into one PNG.
fn contact_sheet(frames: &[PathBuf], out: &Path) {
    let decode = |p: &Path| {
        let dec = png::Decoder::new(std::io::BufReader::new(
            std::fs::File::open(p).expect("open frame"),
        ));
        let mut r = dec.read_info().expect("png info");
        let mut buf = vec![0; r.output_buffer_size().expect("size")];
        let info = r.next_frame(&mut buf).expect("png frame");
        assert_eq!(info.color_type, png::ColorType::Rgba, "rgba frames");
        (info.width as usize, info.height as usize, buf)
    };
    let imgs: Vec<_> = frames.iter().map(|p| decode(p)).collect();
    let (w, h) = (imgs[0].0 / 4, imgs[0].1 / 4);
    let gap = 8;
    let sw = imgs.len() * w + (imgs.len() + 1) * gap;
    let sh = h + 2 * gap;
    let mut sheet = vec![0u8; sw * sh * 4];
    for px in sheet.chunks_mut(4) {
        px.copy_from_slice(&[0x0a, 0x04, 0x14, 0xff]);
    }
    for (n, (iw, _, buf)) in imgs.iter().enumerate() {
        let ox = gap + n * (w + gap);
        for y in 0..h {
            for x in 0..w {
                // 4x4 box filter.
                let mut acc = [0u32; 4];
                for dy in 0..4 {
                    for dx in 0..4 {
                        let i = ((y * 4 + dy) * iw + x * 4 + dx) * 4;
                        for c in 0..4 {
                            acc[c] += u32::from(buf[i + c]);
                        }
                    }
                }
                let o = ((gap + y) * sw + ox + x) * 4;
                for c in 0..4 {
                    sheet[o + c] = (acc[c] / 16) as u8;
                }
            }
        }
    }
    let mut enc = png::Encoder::new(
        std::io::BufWriter::new(std::fs::File::create(out).expect("sheet")),
        sw as u32,
        sh as u32,
    );
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .expect("header")
        .write_image_data(&sheet)
        .expect("sheet data");
}

#[test]
#[ignore = "renders PNG frame sequences; run through scripts/snap.sh --frames"]
fn snap_frames() {
    let dir = PathBuf::from(std::env::var("SNAP_DIR").unwrap_or_else(|_| "snap".into()));
    std::fs::create_dir_all(&dir).expect("snap dir");
    let only = std::env::var("SNAP_ONLY").ok();
    let ms: Vec<u64> = std::env::var("SNAP_FRAMES_MS").ok().map_or_else(
        || FRAMES_MS.to_vec(),
        |v| v.split(',').filter_map(|x| x.trim().parse().ok()).collect(),
    );
    let mut index = String::from(
        "# Animations\n\nFrames at fixed timestamps (`scripts/snap.sh --frames`); `anim-<name>-sheet.png` tiles them.\n\n| Animation | Shows | Frames (ms) |\n| --- | --- | --- |\n",
    );
    for (name, what, make) in animations() {
        let list = ms.iter().map(u64::to_string).collect::<Vec<_>>().join(", ");
        index.push_str(&format!(
            "| [{name}](anim-{name}-sheet.png) | {what} | {list} |\n"
        ));
        if only
            .as_deref()
            .is_some_and(|o| !o.split(',').any(|x| x == name))
        {
            continue;
        }
        let mut frames = Vec::new();
        for (i, &t) in ms.iter().enumerate() {
            let app = make(Duration::from_millis(t));
            frames.push(render(&app, &dir, &format!("anim-{name}-{i:02}")));
        }
        let sheet = dir.join(format!("anim-{name}-sheet.png"));
        contact_sheet(&frames, &sheet);
        println!("snap: {}", sheet.display());
    }
    std::fs::write(dir.join("ANIM.md"), index).expect("anim index");
}

#[test]
fn every_animation_builds() {
    for (_, _, make) in animations() {
        for t in FRAMES_MS {
            let _ = view(&make(Duration::from_millis(t)));
        }
    }
}

#[test]
fn every_screen_builds() {
    for (_, _, app) in screens() {
        let _ = view(&app);
    }
}
