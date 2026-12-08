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
    a
}

fn with(mut a: App, f: impl FnOnce(&mut App)) -> App {
    f(&mut a);
    a
}

/// Every screen: (file name, what it shows, state).
pub fn screens() -> Vec<(&'static str, &'static str, App)> {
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
            SourceKind::Ai => SourceState::Off,
        });
        s
    };
    vec![
        (
            "first-run",
            "First launch: the one button",
            demo_app(first_run),
        ),
        (
            "setup-progress",
            "Agent connected: live setup checklist",
            with(demo_app(setup), |a| a.first_run.force_connected()),
        ),
        ("overview", "Overview dashboard", demo_app(demo::snapshot())),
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
            "ai-sheet",
            "Let AI fix it, on the urgent mail",
            with(demo_app(demo::snapshot()), |a| {
                a.page = Page::Mail;
                let _ = a.select(Sel::Mail(0));
                let _ = a.open_ai(Sel::Mail(0));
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
            "Overview with an empty cache (sources syncing)",
            demo_app(Snapshot {
                setup_complete: true,
                sources: demo::sources(|_| SourceState::Syncing),
                ..Snapshot::default()
            }),
        ),
    ]
}

fn settings() -> iced::Settings {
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

/// Render one app state to `<dir>/<name>.png`.
pub fn render(app: &App, dir: &Path, name: &str) -> PathBuf {
    let mut sim = iced_test::Simulator::with_size(settings(), SIZE, view(app));
    let shot = sim.snapshot(&theme::theme()).expect("snapshot");
    // iced_test names the file `<stem>-<renderer>.png` and only writes it when absent.
    let stem = dir.join(name);
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let f = entry.file_name();
        let f = f.to_string_lossy();
        if f.starts_with(&format!("{name}-")) && f.ends_with(".png") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    shot.matches_image(stem.with_extension("png"))
        .expect("write png");
    let written = std::fs::read_dir(dir)
        .expect("snap dir")
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .is_some_and(|f| f.to_string_lossy().starts_with(&format!("{name}-")))
        })
        .expect("png written");
    let out = dir.join(format!("{name}.png"));
    std::fs::rename(&written, &out).expect("rename png");
    out
}

#[test]
#[ignore = "renders PNGs; run through scripts/snap.sh"]
fn snap_all() {
    let dir = PathBuf::from(std::env::var("SNAP_DIR").unwrap_or_else(|_| "snap".into()));
    std::fs::create_dir_all(&dir).expect("snap dir");
    let only = std::env::var("SNAP_ONLY").ok();
    let mut index = String::from(
        "# Screens\n\nRendered by `scripts/snap.sh` from demo data (1440x900 @2x).\n\n| Screen | Shows |\n| --- | --- |\n",
    );
    for (name, what, app) in screens() {
        index.push_str(&format!("| [{name}]({name}.png) | {what} |\n"));
        if only
            .as_deref()
            .is_some_and(|o| !o.split(',').any(|x| x == name))
        {
            continue;
        }
        let p = render(&app, &dir, name);
        println!("snap: {}", p.display());
    }
    std::fs::write(dir.join("INDEX.md"), index).expect("index");
}

#[test]
fn every_screen_builds() {
    for (_, _, app) in screens() {
        let _ = view(&app);
    }
}
