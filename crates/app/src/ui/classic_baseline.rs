//! Classic stays pixel-for-pixel (v0.9.0): every snap screen, drawn in the
//! Classic look, must match the hash recorded before the theme system came
//! in (`classic-baseline.txt`). A screen with no recorded hash is skipped.
//!
//! An intended Classic change: re-record with
//! `CLASSIC_BASELINE_WRITE=1 cargo test -p daily-app classic_is_pixel_identical -- --ignored`
//! and say so in the commit.

use super::snap;
use std::path::{Path, PathBuf};

const BASELINE: &str = include_str!("classic-baseline.txt");

/// Screens that show the wall clock (relative times) or a running sweep
/// (it reads the process-wide reduce-motion flag other tests flip): never
/// recorded.
const VOLATILE: [&str; 10] = [
    "ongoing-card-working",
    "topbar-pill-needs-you",
    "activity-fixtures",
    "tray-pill",
    "tray-running-and-done",
    "tray-needs-you",
    "tray-rows-actions",
    "tray-proposal-expired",
    "fix-do-it",
    // v0.10.4: "Atlas is working… Ns" and the working sweep follow the clock.
    "act-quick-sent",
    // The working marker's breath is set from the clock.
    "quest-markers",
];

/// FNV-1a 64 (stable across Rust versions, unlike `DefaultHasher`).
fn fnv(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

fn hashes(dir: &Path) -> Vec<(String, String)> {
    snap::screens()
        .into_iter()
        // Screens drawn in the Quest look are not Classic's to guard.
        .filter(|(_, _, app)| app.look == crate::theme::Kind::Classic)
        .map(|(name, _, app)| {
            let p = snap::render(&app, dir, name);
            let h = fnv(&std::fs::read(&p).expect("png"));
            (name.to_owned(), h)
        })
        .collect()
}

#[test]
#[ignore = "run alone by scripts/gate.sh: other tests flip process-wide demo/motion flags"]
fn classic_is_pixel_identical() {
    let dir: PathBuf = std::env::temp_dir().join(format!("nod-classic-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    crate::theme::set_kind(crate::theme::Kind::Classic);
    let now = hashes(&dir);
    let _ = std::fs::remove_dir_all(&dir);
    if std::env::var_os("CLASSIC_BASELINE_WRITE").is_some() {
        let out: String = now
            .iter()
            .filter(|(n, _)| !VOLATILE.contains(&n.as_str()))
            .map(|(n, h)| format!("{n} {h}\n"))
            .collect();
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ui/classic-baseline.txt");
        std::fs::write(path, out).expect("write baseline");
        return;
    }
    let mut changed = Vec::new();
    for (name, h) in &now {
        let want = BASELINE
            .lines()
            .find_map(|l| l.strip_prefix(&format!("{name} ")));
        if want.is_some_and(|w| w != h) {
            changed.push(name.as_str());
        }
    }
    assert!(
        changed.is_empty(),
        "Classic changed on: {changed:?} (see ui/classic_baseline.rs)"
    );
}
