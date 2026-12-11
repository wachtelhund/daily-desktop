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

fn with(mut a: App, f: impl FnOnce(&mut App)) -> App {
    f(&mut a);
    a
}

/// Every screen: (file name, what it shows, state).
pub fn screens() -> Vec<(&'static str, &'static str, App)> {
    let mut v = core_screens();
    v.extend(super::snap_ui3::screens());
    v.extend(super::snap_theme::screens());
    v.extend(super::snooze::screens());
    v.extend(super::snap_find::screens());
    v.extend(super::quick::screens());
    v.extend(guide_screens());
    v.extend(super::undo::screens());
    v.extend(super::waiting::screens());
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
                binary: "Nod.app".into(),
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
            "action-legacy-mail",
            "A legacy reply_mail action, normalized into the generic action card",
            legacy_mail_app(),
        ),
        (
            "action-generic",
            "Agent-defined actions: three kinds, one with a textarea, one danger",
            generic_actions_app(),
        ),
        (
            "matter-actions",
            "Matter detail: the matter's own actions (proposed, running, done)",
            matter_actions_app(),
        ),
        (
            "draft-preview",
            "v0.10.4: a matter's draft reply as a quiet preview with Edit",
            draft_app(0),
        ),
        (
            "draft-edit",
            "v0.10.4: the reply's message edited in place (Done, Esc keeps it)",
            draft_app(1),
        ),
        (
            "draft-edited",
            "v0.10.4: after editing: an \"edited\" hint and Reset on the changed fields",
            draft_app(2),
        ),
        (
            "chat-dismiss-comment",
            "Chat: Dismiss pressed on a matter action, optional comment open",
            chat_dismiss_app(false),
        ),
        (
            "chat-after-dismiss",
            "Chat right after a dismiss: input and Do it for me stay live",
            chat_dismiss_app(true),
        ),
        (
            "chat-ask-changes",
            "v0.10.10: Ask for changes pressed on a matter action, \"What should change?\" open",
            chat_ask_changes_app(false),
        ),
        (
            "chat-changes-asked",
            "v0.10.10: after Ask for changes: the action greyed as Changes asked, the agent working",
            chat_ask_changes_app(true),
        ),
        (
            "matter-steps-select",
            "Matter steps: two picked for the agent, one marked done",
            steps_select_app(),
        ),
        (
            "settings-agent-status",
            "Settings > Agent: status card, everything ok",
            agent_status_app(false),
        ),
        (
            "settings-agent-failed",
            "Settings > Agent: last delivery failed, requests retrying",
            agent_status_app(true),
        ),
        (
            "onboarding-link",
            "Onboarding: one button, Copy connection link",
            link_app(0),
        ),
        (
            "link-copied",
            "Connection link copied: valid 15 minutes, waiting, countdown",
            link_app(1),
        ),
        (
            "link-connected",
            "Connection link used: connected agent",
            link_app(2),
        ),
        (
            "link-expired",
            "Settings > Agent: the link expired",
            link_app(3),
        ),
        (
            "act-chat-empty",
            "Act on a matter: a new chat thread",
            chat_app(0),
        ),
        (
            "act-chat-thread",
            "Act chat: history, a sent and a proposed action inline",
            chat_app(1),
        ),
        (
            "act-summary",
            "Act chat with a thread: the summary box shown (Hide summary)",
            with(chat_app(1), |a| {
                let _ = a.update(Message::ToggleSummary);
            }),
        ),
        (
            "act-summary-empty",
            "Act on a matter with an empty thread: the summary, contextual placeholder",
            chat_app(0),
        ),
        (
            "chat-formatted",
            "Act chat: a markdown reply (list, bold, link, code, small table)",
            with(chat_app(0), |a| {
                use super::chat::{Role, Turn};
                let at = |m: i64| {
                    (demo::now() - chrono::Duration::minutes(m)).with_timezone(&chrono::Utc)
                };
                let Some(c) = a.chat.as_mut() else {
                    return;
                };
                c.history = vec![
                    Turn {
                        role: Role::User,
                        text: "Where do we stand on the grid connection?".into(),
                        ts: at(6),
                        request_id: "req-fmt".into(),
                        format: Default::default(),
                    },
                    Turn {
                        role: Role::Agent,
                        text: "**Short version:** the application is accepted; one document is missing.\n\n\
                               ### What is left\n\
                               1. Send the revised single-line diagram (`rev C`)\n\
                               2. Confirm the capacity with the depot owner\n   \
                               - *Lena Ortiz* prefers a call before Thursday\n\
                               3. Book the transformer survey\n\n\
                               | Item | Owner | Due |\n|---|---|---|\n\
                               | Diagram | You | Fri 11 Dec |\n| Capacity | Lena Ortiz | Thu 10 Dec |\n\n\
                               Details are in the [operator portal](https://grid.example.invalid/applications/1182)."
                            .into(),
                        ts: at(5),
                        request_id: "req-fmt".into(),
                        format: Default::default(),
                    },
                ];
            }),
        ),
        (
            "chat-inline-list",
            "Act chat: an agent reply sent as one line with inline ' - **date:**' items",
            with(chat_app(0), |a| set_turns(a, INLINE_LIST)),
        ),
        (
            "act-summary-long",
            "Act summary: a long 'Latest from your agent' (excerpt)",
            with(chat_app(0), |a| {
                set_turns(a, LONG_REPLY);
                let _ = a.update(Message::ToggleSummary);
            }),
        ),
        (
            "act-summary-expanded",
            "Act summary: 'Show more' opens the whole latest text (scrolls inside)",
            with(chat_app(0), |a| {
                set_turns(a, LONG_REPLY);
                let _ = a.update(Message::ToggleSummary);
                let _ = a.update(Message::ToggleLatest);
            }),
        ),
        (
            "act-chat-memory",
            "Act chat: Decisions & facts, one fact in edit mode",
            with(chat_app(1), |a| {
                use super::memory::{Editing, Entry, Kind};
                let Some(c) = a.chat.as_mut() else {
                    return;
                };
                let e = |id: &str, kind, key: Option<&str>, t: &str| Entry {
                    id: id.into(),
                    kind,
                    key: key.map(Into::into),
                    text: t.into(),
                };
                c.memory.entries = vec![
                    e(
                        "d-1",
                        Kind::Decision,
                        None,
                        "Keep the 1.2 MW inverter; no second transformer.",
                    ),
                    e(
                        "d-2",
                        Kind::Decision,
                        None,
                        "Survey on site, not remote, with the depot owner present.",
                    ),
                    e(
                        "f-1",
                        Kind::Fact,
                        Some("Application"),
                        "WG-2026-0418, accepted 2 Dec",
                    ),
                    e(
                        "f-2",
                        Kind::Fact,
                        Some("Depot owner"),
                        "Lena Ortiz, facilities lead",
                    ),
                ];
                c.memory.open = true;
                c.memory.editing = Some(Editing {
                    id: Some("f-1".into()),
                    kind: Kind::Fact,
                    key: "Application".into(),
                    text: "WG-2026-0418, accepted 2 Dec, valid 12 months".into(),
                });
            }),
        ),
        (
            "act-chat-running",
            "Act chat: the agent is working on the latest message",
            chat_app(2),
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
            "settings-sources",
            "Settings > Sources: only what the agent declared (three sources, one failing)",
            with(demo_app(demo::snapshot()), |a| a.page = Page::Settings),
        ),
        (
            "evidence-generic",
            "Evidence: a generic item from a declared source (title, subtitle, fields, body, open)",
            with(demo_app(demo::snapshot()), |a| {
                a.page = Page::Ongoing;
                let si = a.snap.matters[0].sources.len().saturating_sub(1) as u32;
                let _ = a.update(Message::OpenEvidence(0, si));
            }),
        ),
        (
            "settings-behavior",
            "Settings > Behavior: instructions, language, tone, surface/mute lists, quiet hours",
            with(demo_app(demo::snapshot()), |a| {
                a.page = Page::Settings;
                a.settings_tab = super::settings::Tab::Behavior;
                a.behavior = super::behavior::State::new(demo_preferences());
                let _ = a.update(Message::Behavior(super::behavior::Msg::Saved(0, Ok(()))));
            }),
        ),
        (
            "settings-behavior-kinds",
            "Settings > Behavior: ask before only these kinds (suggested from proposals)",
            with(demo_app(demo::snapshot()), |a| {
                a.page = Page::Settings;
                a.settings_tab = super::settings::Tab::Behavior;
                let mut p = demo_preferences();
                p.confirm.policy = super::behavior::Policy::Kinds;
                p.confirm.kinds = vec!["mail.send".into(), "calendar.reply".into()];
                a.behavior = super::behavior::State::new(p);
                for (m, kind) in a.snap.matters.iter_mut().zip([
                    "mail.send",
                    "tracker.comment",
                    "calendar.reply",
                    "doc.share",
                ]) {
                    m.actions.push(
                        serde_json::from_value(serde_json::json!({
                            "id": format!("a-{kind}"), "kind": kind, "label": "Example action"
                        }))
                        .expect("fixture action"),
                    );
                }
                let _ = a.update(Message::Behavior(super::behavior::Msg::Saved(0, Ok(()))));
            }),
        ),
        (
            "onboarding-no-sources",
            "Agent connected, no sources declared yet",
            with(demo_app(first_run.clone()), |a| {
                a.snap.declared.clear();
                a.first_run.force_connected();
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
        default_font: theme::DEFAULT_FONT,
        default_text_size: size::BODY.into(),
        ..Default::default()
    }
}

/// Render one app state to `<dir>/<name>.png` at 1440x900 (@2x).
pub fn render(app: &App, dir: &Path, name: &str) -> PathBuf {
    render_at(app, dir, name, SIZE)
}

/// Lay out and draw `app` once without writing a file (so what it records
/// while drawing, e.g. where the Ongoing cards are, is there).
pub fn draw_once(app: &App) {
    let mut sim = iced_test::Simulator::with_size(settings(), SIZE, view(app));
    let _ = sim.snapshot(&theme::theme());
}

/// Render one app state at a logical window `size` (@2x).
pub fn render_at(app: &App, dir: &Path, name: &str, size: (f32, f32)) -> PathBuf {
    // A first draw records where the cards are, so the auras behind them
    // (drawn before the cards) sit at their final places, as the app's next frame would.
    let mut sim = iced_test::Simulator::with_size(settings(), size, view(app));
    let _ = sim.snapshot(&theme::theme());
    drop(sim);
    render_el(view(app), dir, name, size)
}

/// Render any element (sheets that are not an app state) at `size` (@2x),
/// in the look currently set (`theme::set_kind`).
pub fn render_el(el: Element<'_, Message>, dir: &Path, name: &str, size: (f32, f32)) -> PathBuf {
    let mut sim = iced_test::Simulator::with_size(settings(), size, el);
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
    // SNAP_SETS=demo,long,quest (default demo). quest = every screen in the
    // Quest look -> <screen>-quest.png.
    let sets = std::env::var("SNAP_SETS").unwrap_or_else(|_| "demo".into());
    let sizes = sizes();
    let mut index = String::from(
        "# Screens\n\nRendered by `scripts/snap.sh` (@2x). `-long` = long-text / HTML-entity stress fixtures; `@WxH` = window size.\n\n| Screen | Shows |\n| --- | --- |\n",
    );
    for set in sets.split(',') {
        let long = set.trim() == "long";
        let quest = set.trim() == "quest";
        demo::set_long(long);
        for (name, what, mut app) in screens() {
            if quest {
                app.look = theme::Kind::Quest;
            }
            if only
                .as_deref()
                .is_some_and(|o| !o.split(',').any(|x| x == name))
            {
                continue;
            }
            let base = if long {
                format!("{name}-long")
            } else if quest {
                format!("{name}-quest")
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
pub type Anim = (&'static str, &'static str, fn(Duration) -> App);

/// Everything long settled, then `f` starts its animation at the returned origin.
pub fn at(mut a: App, t: Duration, f: impl FnOnce(&mut App, Instant)) -> App {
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
    let mut v = base_animations();
    v.extend(super::snap_ui3::animations());
    v
}

fn base_animations() -> Vec<Anim> {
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
            "View transition into Settings (spring slide + fade)",
            |t| {
                at(demo_app(demo::snapshot()), t, |a, t0| {
                    a.page = Page::Settings;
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

/// The Act chat on a fabricated matter. `stage` 0 = empty, 1 = a thread
/// with an inline proposal (one action sent, one proposed), 2 = plus a
/// message the agent is still working on.
fn chat_app(stage: u8) -> App {
    use super::chat::{Role, Turn};
    use super::fix::{Action, ActionStatus as S, Update};
    use daily_core::ProposalActionType as T;
    use daily_core::Recipient;
    let mut a = demo_app(demo::snapshot());
    a.agent_missing = false;
    let mi = a
        .snap
        .matters
        .iter()
        .position(|m| m.title.starts_with("Harbor Street"))
        .unwrap_or(0) as u32;
    let _ = a.update(Message::ActFor(FixSubject::Matter(mi)));
    a.agent_name = Some("Atlas".into());
    a.modal_since = a.clock.boot;
    if stage == 0 {
        return a;
    }
    let at = |min: i64| (demo::now() - chrono::Duration::minutes(min)).with_timezone(&chrono::Utc);
    let ago = |secs: u64| {
        a.clock
            .now
            .checked_sub(Duration::from_secs(secs))
            .unwrap_or(a.clock.now)
    };
    let (old, fresh) = (ago(18 * 60), ago(14));
    let Some(c) = a.chat.as_mut() else {
        return a;
    };
    c.history = vec![
        Turn {
            format: Default::default(),
            role: Role::User,
            text: "Where are we with Westbrook Grid?".into(),
            ts: at(52),
            request_id: "req-demo-1".into(),
        },
        Turn {
            format: Default::default(),
            role: Role::Agent,
            text: "They accepted the application on 2 December. The only open point: they want \
                   the single-line diagram redrawn with the new 1.2 MW inverter. Nothing else is \
                   waiting on their side."
                .into(),
            ts: at(51),
            request_id: "req-demo-1".into(),
        },
    ];
    let (target, title) = (c.target(), c.title.clone());
    let out = a.fixes.send_act(
        target.clone(),
        title.clone(),
        "Send them the updated diagram and book the transformer survey.".into(),
        old,
    );
    let action = |id: &str, kind, title: &str, preview: &str, status| Action {
        action_id: id.into(),
        legacy_type: Some(kind),
        title: title.into(),
        preview: preview.into(),
        editable_text: None,
        to: vec![],
        cc: vec![],
        subject: None,
        target: None,
        status,
        link: None,
        error: None,
        error_code: None,
        exec: None,
        wire: None,
        reply_guard: None,
        ..Default::default()
    };
    let mut sent = action(
        "a1",
        T::ReplyMail,
        "Send the updated diagram to Westbrook Grid",
        "Replies in the thread \"Harbor Street connection\" with the revised diagram attached.",
        S::Sent,
    );
    sent.to = vec![Recipient {
        name: Some("Westbrook Grid connections".into()),
        email: "connections@example.invalid".into(),
    }];
    sent.subject = Some("Re: Harbor Street connection".into());
    a.fixes.apply(Update {
        format: Default::default(),
        request_id: out.request_id().to_owned(),
        working: false,
        failed: None,
        summary: Some(
            "The diagram is sent. The survey needs a date from the depot owner first, so I drafted the request."
                .into(),
        ),
        actions: vec![
            sent,
            action(
                "a2",
                T::CalendarReply,
                "Propose Thursday 10:00 for the transformer survey",
                "Sends a calendar invite to Lena Ortiz (depot owner) for Thu 10 Dec, 10:00 to 11:30, on site.",
                S::Proposed,
            ),
        ],
    });
    if stage == 2 {
        let _ = a.fixes.send_act(
            target,
            title,
            "Also tell Lena the survey takes about 90 minutes and needs the gate key.".into(),
            fresh,
        );
    }
    a
}

/// A Fix on a PR whose (fabricated) proposal uses the legacy action shape.
fn legacy_mail_app() -> App {
    let mut a = demo_app(demo::snapshot());
    a.agent_missing = false;
    let _ = a.fix_for(FixSubject::Item(Sel::Pr(0)));
    a.agent_name = Some("Atlas".into());
    a.modal_since = a.clock.boot;
    let rid = a
        .fixes
        .list
        .last()
        .map(|f| f.request_id.clone())
        .unwrap_or_default();
    a.fixes.apply(super::snap_ui3::fix_update(&rid, false, 0));
    a
}

/// Fabricated agent-defined actions (v0.5.3 shape).
fn agent_action(
    id: &str,
    kind: &str,
    label: &str,
    description: &str,
    fields: Vec<daily_core::ActionField>,
) -> super::fix::Action {
    super::fix::Action {
        action_id: id.into(),
        kind: kind.into(),
        label: label.into(),
        description: Some(description.into()),
        params: Some(serde_json::json!({ "ref": format!("demo-{id}") })),
        fields,
        status: super::fix::ActionStatus::Proposed,
        ..Default::default()
    }
}

fn field(name: &str, label: &str, multi: bool, value: &str) -> daily_core::ActionField {
    daily_core::ActionField {
        name: name.into(),
        label: label.into(),
        kind: if multi {
            daily_core::FieldType::Textarea
        } else {
            daily_core::FieldType::Text
        },
        value: value.into(),
        required: multi,
    }
}

/// A Fix whose proposal has three agent-defined actions of different kinds.
fn generic_actions_app() -> App {
    let mut a = legacy_mail_app();
    let rid = a
        .fixes
        .list
        .last()
        .map(|f| f.request_id.clone())
        .unwrap_or_default();
    if let Some(f) = a.fixes.list.last_mut() {
        f.state = super::fix::State::Pending;
    }
    let mut reply = agent_action(
        "a1",
        "mail.reply",
        "Reply to Lena with the survey slot",
        "Replies in the thread \"Harbor Street survey\" to Lena Ortiz <lena@example.invalid> with the message below.",
        vec![field(
            "body",
            "Message",
            true,
            "Hi Lena, Thursday 10:00 works for the transformer survey. It takes about 90 minutes; could someone bring the gate key?",
        )],
    );
    reply.confirm_text = Some("Approve & send".into());
    let note = agent_action(
        "a2",
        "arc.note",
        "Note the survey date on the Harbor Street project",
        "Adds a note to the Harbor Street project: transformer survey Thu 10 Dec, 10:00, on site.",
        vec![],
    );
    let mut restart = agent_action(
        "a3",
        "site.restart",
        "Restart the depot charger controller",
        "Power-cycles the charger controller at Harbor Street. All 12 chargers stop for about two minutes; sessions in progress end.",
        vec![field(
            "reason",
            "Reason (logged)",
            false,
            "Firmware 3.1 stuck after update",
        )],
    );
    restart.danger = true;
    restart.confirm_text = Some("Restart now".into());
    a.fixes.apply(super::fix::Update {
        format: Default::default(),
        request_id: rid,
        working: false,
        failed: None,
        summary: Some(
            "Three things would move this along. The restart interrupts charging, so it asks twice."
                .into(),
        ),
        actions: vec![reply, note, restart],
    });
    a
}

/// The Harbor Street matter's detail with its own actions.
fn matter_actions_app() -> App {
    use super::fix::ActionStatus as S;
    let mut a = demo_app(demo::snapshot());
    let mi = a
        .snap
        .matters
        .iter()
        .position(|m| m.title.starts_with("Harbor Street"))
        .unwrap_or(0);
    let mut send = agent_action(
        "ma1",
        "mail.send",
        "Send the signed diagram to Westbrook Grid",
        "Sends the signed single-line diagram (PDF) to connections@example.invalid, subject \"Harbor Street: signed SLD\".",
        vec![field(
            "body",
            "Message",
            true,
            "Hello, attached is the signed single-line diagram for Harbor Street with the 1.2 MW inverter. Best regards",
        )],
    );
    send.confirm_text = Some("Approve & send".into());
    let mut book = agent_action(
        "ma2",
        "calendar.book",
        "Book the transformer survey",
        "Creates the event Thu 10 Dec 10:00 to 11:30 at the depot and invites Lena Ortiz.",
        vec![],
    );
    book.status = S::Running;
    let mut log = agent_action(
        "ma3",
        "arc.note",
        "Log the accepted application",
        "Adds the application number to the Harbor Street project.",
        vec![],
    );
    log.status = S::Done;
    log.link = Some("https://example.invalid/arc/harbor-street".into());
    a.snap.matters[mi].actions = vec![send, book, log];
    let _ = a.update(Message::OpenMatter(mi as u32));
    a.page_since = a.clock.boot;
    a
}

/// v0.10.4: the Harbor Street matter with a proposed reply (subject + message).
/// `stage` 0 = preview, 1 = editing the message, 2 = both fields edited.
fn draft_app(stage: u8) -> App {
    use super::fix::{DraftKey, Msg, Slot};
    let mut a = demo_app(demo::snapshot());
    let mi = a
        .snap
        .matters
        .iter()
        .position(|m| m.title.starts_with("Harbor Street"))
        .unwrap_or(0);
    let body = "Hi Lena, Thursday 10:00 works for the transformer survey. It takes about 90 minutes; could someone bring the gate key?";
    let subject = "Re: Harbor Street survey";
    let mut reply = agent_action(
        "md1",
        "mail.reply",
        "Reply to Lena with the survey slot",
        "Replies in the thread \"Harbor Street survey\" to Lena Ortiz <lena@example.invalid>.",
        vec![
            field("subject", "Subject", false, subject),
            field("body", "Message", true, body),
        ],
    );
    reply.confirm_text = Some("Approve & send".into());
    let id = a.snap.matters[mi].id.clone();
    a.snap.matters[mi].actions = vec![reply];
    let _ = a.update(Message::OpenMatter(mi as u32));
    let slot = Slot::Matter(mi as u32, 0);
    let key = |f: &str| DraftKey::new(&id, "md1", f);
    if stage >= 1 {
        let _ = a.update(Message::Fix(Msg::Edit(
            slot,
            key("body"),
            body.into(),
            true,
        )));
        // The user rewrites the ending.
        let _ = a.update(Message::Fix(Msg::EditAction(
            iced::widget::text_editor::Action::Move(iced::widget::text_editor::Motion::DocumentEnd),
        )));
        for c in " I will be there at 09:45.".chars() {
            let _ = a.update(Message::Fix(Msg::EditAction(
                iced::widget::text_editor::Action::Edit(iced::widget::text_editor::Edit::Insert(c)),
            )));
        }
    }
    if stage >= 2 {
        let _ = a.update(Message::Fix(Msg::EditDone));
        let _ = a.update(Message::Fix(Msg::Field(
            key("subject"),
            subject.into(),
            "Re: Harbor Street survey on Thursday".into(),
        )));
    }
    a.page_since = a.clock.boot;
    a
}

/// The chat with the matter's own actions; Dismiss pressed on the first
/// (comment open), or `done`: dismissed with a comment, thread turn added.
fn chat_dismiss_app(done: bool) -> App {
    use super::fix::ActionStatus as S;
    let mut a = chat_app(1);
    let Some(mi) = a
        .chat
        .as_ref()
        .and_then(|c| a.snap.matters.iter().position(|m| m.id == c.matter_id))
    else {
        return a;
    };
    let mut reply = agent_action(
        "ma1",
        "mail.reply",
        "Ask Westbrook Grid for the account and portal details",
        "Replies to connections@example.invalid asking for the customer account number and portal login for the connection.",
        vec![field(
            "body",
            "Message",
            true,
            "Hello, could you send the customer account number and the portal details for Harbor Street? Thanks",
        )],
    );
    reply.confirm_text = Some("Approve & send".into());
    let note = agent_action(
        "ma2",
        "arc.note",
        "Log the redraw request",
        "Adds a note to the Harbor Street project: SLD redraw requested by Westbrook Grid.",
        vec![],
    );
    if done {
        reply.status = S::Dismissed;
        let ts = (demo::now() - chrono::Duration::minutes(1)).with_timezone(&chrono::Utc);
        if let Some(c) = a.chat.as_mut() {
            c.history.push(super::chat::Turn {
                format: Default::default(),
                role: super::chat::Role::User,
                text: "Dismissed \"Ask Westbrook Grid for the account and portal details\": Already called them"
                    .into(),
                ts,
                request_id: "req-demo-dismiss".into(),
            });
        }
    }
    a.snap.matters[mi].actions = vec![reply, note];
    if !done {
        let _ = a.update(Message::Fix(super::fix::Msg::DismissAsk(
            super::fix::Slot::Matter(mi as u32, 0),
        )));
        let _ = a.update(Message::Fix(super::fix::Msg::DismissComment(
            "Already called them".into(),
        )));
    }
    a
}

/// "Ask for changes" on the chat's matter action: the field open with an
/// instruction typed, or sent (the action superseded, a revision pending).
fn chat_ask_changes_app(sent: bool) -> App {
    use super::fix::{Msg, Slot};
    use iced::widget::text_editor::{Action, Edit};
    let mut a = chat_dismiss_app(false);
    let Some(mi) = a
        .chat
        .as_ref()
        .and_then(|c| a.snap.matters.iter().position(|m| m.id == c.matter_id))
    else {
        return a;
    };
    let _ = a.update(Message::Fix(Msg::ReviseAsk(Slot::Matter(mi as u32, 0))));
    let _ = a.update(Message::Fix(Msg::ReviseEdit(Action::Edit(Edit::Paste(
        std::sync::Arc::new("Make it shorter, and ask for the connection date too".into()),
    )))));
    if sent {
        let _ = a.update(Message::Fix(Msg::ReviseSend));
    }
    a
}

/// "Copy connection link": 0 onboarding, 1 copied + waiting, 2 connected
/// (onboarding), 3 expired (Settings, no agent yet).
fn link_app(stage: u8) -> App {
    use super::pair::{Msg, State, Status};
    let mut a = demo_app(demo::snapshot());
    a.agent_missing = true;
    let t0 = demo::now().with_timezone(&chrono::Utc);
    if stage >= 1 {
        a.pair.start();
        a.pair.started(Ok(t0 + chrono::Duration::minutes(15)), t0);
        a.pair.now = Some(t0 + chrono::Duration::seconds(48));
    }
    if stage == 2 {
        let _ = a.update(Message::Pair(Msg::Status(Ok(Status::Connected {
            name: "Atlas".into(),
            host: Some("agent.example.invalid".into()),
        }))));
    }
    if stage == 3 {
        a.pair.state = State::Expired;
        a.page = Page::Settings;
        a.page_since = a.clock.boot;
        return a;
    }
    a.modal = Some(Modal::Connect);
    a.modal_since = a.clock.boot;
    a
}

/// Fabricated Behavior settings (neutral names, example domains).
fn demo_preferences() -> super::behavior::Preferences {
    let mut p = super::behavior::Preferences {
        instructions: "I run the depot projects. Keep customer replies short and friendly; \
            anything about contracts goes past me first."
            .into(),
        language: "sv".into(),
        ..Default::default()
    };
    p.surface.people = vec!["anna@example.invalid".into(), "Example Person".into()];
    p.surface.domains = vec!["northwind.example".into()];
    p.surface.projects = vec!["Depot grid".into()];
    p.mute.domains = vec!["newsletter.example.invalid".into()];
    p.quiet_hours.enabled = true;
    p
}

/// Settings > Agent status card (fabricated): all well, or the last
/// delivery failed with requests retrying (test connection failed too).
fn agent_status_app(failed: bool) -> App {
    use super::connect::{Delivery, Ping, Status};
    let mut a = demo_app(demo::snapshot());
    let now = demo::now().with_timezone(&chrono::Utc);
    let min = |m: i64| now - chrono::Duration::minutes(m);
    a.agent_missing = false;
    a.agent_name = Some("Atlas".into());
    a.agent_status = Some(Status {
        name: "Atlas".into(),
        host: Some("agent.example.invalid".into()),
        last_answered: Some(min(if failed { 47 } else { 4 })),
        last_delivery: Some(Delivery {
            ok: !failed,
            at: min(if failed { 3 } else { 2 }),
            error: failed.then(|| "HTTP 502 from agent.example.invalid".into()),
        }),
        pending: if failed { 3 } else { 0 },
        retrying: if failed { 2 } else { 0 },
    });
    a.agent_ping = Some(Some(Ok(if failed {
        Ping {
            ok: false,
            http: Some(502),
            latency_ms: 310,
            error: None,
        }
    } else {
        Ping {
            ok: true,
            http: Some(200),
            latency_ms: 142,
            error: None,
        }
    })));
    a.page = Page::Settings;
    a.page_since = a.clock.boot;
    a
}

/// The Harbor Street matter page: steps 1 and 3 picked ("Do selected (2)"),
/// step 2 marked done by the user.
fn steps_select_app() -> App {
    let mut a = demo_app(demo::snapshot());
    let mi = a
        .snap
        .matters
        .iter()
        .position(|m| m.title.starts_with("Harbor Street"))
        .unwrap_or(0);
    let m = &a.snap.matters[mi];
    let id = m.id.clone();
    let steps: Vec<String> = m.next_steps.iter().map(|s| s.id.clone()).collect();
    for (i, sid) in steps.iter().enumerate() {
        // Everything open, then step 2 done by the user.
        a.step_overrides.insert((id.clone(), sid.clone()), i == 1);
    }
    for i in [0usize, 2] {
        if let Some(sid) = steps.get(i) {
            a.step_select.insert((id.clone(), sid.clone()));
        }
    }
    let _ = a.update(Message::OpenMatter(mi as u32));
    a.page_since = a.clock.boot;
    a
}

/// An agent reply exactly as one agent sent it: no line breaks, inline
/// " - **date:**" items (fabricated content).
const INLINE_LIST: &str = "Here is where the grid connection stands after this week's calls: \
    - **24 nov:** Westbrook Grid confirmed they received the application and opened case 1182. \
    - **1 dec:** They asked for the single-line diagram again with the new 1.2 MW inverter. \
    - **3 dec:** The depot owner agreed to a site visit, but only on a weekday morning. \
    - **7 dec:** The revised diagram (rev C) went out; no reply yet. \
    - **8 dec:** Lena Ortiz asked whether the transformer survey can move to next week. \
    The open question is the capacity confirmation; nothing else blocks the offer.";

/// A long agent reply in markdown (over the summary's excerpt length).
const LONG_REPLY: &str = "**Short version:** the application is accepted and one document is missing.\n\n\
    ### What happens next\n\
    1. Send the revised single-line diagram (`rev C`) to Westbrook Grid\n\
    2. Confirm the 1.2 MW capacity with the depot owner before Thursday\n\
    3. Book the transformer survey once the owner gives a date\n\n\
    The operator usually answers within five working days. If they ask for a new load \
    profile, the measurements from October are still valid, so nothing has to be redone. \
    I will follow up on Monday if there is no reply by then, and I will keep the depot \
    owner in the loop on every message that mentions the site visit.";

/// The open chat's history: your question, then `reply` from the agent.
fn set_turns(a: &mut App, reply: &str) {
    use super::chat::{Role, Turn};
    let at = |m: i64| (demo::now() - chrono::Duration::minutes(m)).with_timezone(&chrono::Utc);
    let Some(c) = a.chat.as_mut() else {
        return;
    };
    c.history = vec![
        Turn {
            role: Role::User,
            text: "What happened with the grid connection this week?".into(),
            ts: at(6),
            request_id: "req-long".into(),
            format: Default::default(),
        },
        Turn {
            role: Role::Agent,
            text: reply.into(),
            ts: at(5),
            request_id: "req-long".into(),
            format: Default::default(),
        },
    ];
}

/// v0.10.8: the first-time bot setup guide (Quest only: Classic keeps its
/// first-run screen, so these are not in the Classic baseline).
fn guide_screens() -> Vec<(&'static str, &'static str, App)> {
    let fresh = |stage: u8| {
        let mut a = demo_app(Snapshot::default());
        a.first_run = super::first_run::State::new(false);
        a.look = theme::Kind::Quest;
        a.agent_missing = true;
        if stage >= 1 {
            let _ = a.update(Message::Guide(super::guide::Msg::Prompt(Ok(String::new()))));
        }
        if stage == 2 {
            let _ = a.update(Message::Bus(super::Bus::AgentContact));
        }
        a.rebuild();
        a
    };
    vec![
        (
            "first-time-guide",
            "First-time setup (Quest): three steps, waiting for your bot",
            fresh(0),
        ),
        (
            "first-time-guide-copied",
            "First-time setup (Quest): prompt copied, still waiting",
            fresh(1),
        ),
        (
            "first-time-guide-connected",
            "First-time setup (Quest): Connected!, Open Quest Log",
            fresh(2),
        ),
    ]
}
