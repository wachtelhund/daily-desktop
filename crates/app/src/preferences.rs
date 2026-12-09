//! Settings > Behavior (v0.8.0): `<NOD_HOME or ~/.nod>/preferences.json` (0600, atomic write).
//! Read on every request Nod queues (sent as top-level `preferences`); the notifier reads
//! `quiet_hours`. Instructions are the user's words: never logged.

use chrono::Utc;
use daily_core::Result;
use daily_core::preferences::Preferences;
use std::cell::RefCell;
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::PathBuf;

thread_local! {
    /// Tests point each test thread at its own file.
    static PATH: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// `<NOD_HOME or ~/.nod>/preferences.json` (tests: a private temp file).
pub fn path() -> PathBuf {
    if let Some(p) = PATH.with(|d| d.borrow().clone()) {
        return p;
    }
    if cfg!(test) {
        return std::env::temp_dir()
            .join(format!("nod-test-prefs-{}", std::process::id()))
            .join("preferences.json");
    }
    daily_agentlink::setup::setup_dir().join("preferences.json")
}

#[cfg(test)]
pub fn set_path_for_tests(p: Option<PathBuf>) {
    PATH.with(|x| *x.borrow_mut() = p);
}

/// The saved preferences, normalized (the defaults when none are saved or the file is unreadable).
pub fn load() -> Preferences {
    let mut p: Preferences = std::fs::read(path())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    p.normalize();
    p
}

#[allow(dead_code, reason = "called by Settings > Behavior (daily-ui2)")]
/// Save (normalized, `updated_at` = now) atomically: a 0600 temp file in the same dir, then
/// rename. Returns what was stored (the view shows "Saved" and re-renders from it).
pub fn save(mut p: Preferences) -> Result<Preferences> {
    p.normalize();
    p.updated_at = Some(Utc::now());
    let target = path();
    let dir = target
        .parent()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    std::fs::create_dir_all(&dir)?;
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))?;
    let tmp = dir.join(format!(".preferences.{}.tmp", std::process::id()));
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)?;
    f.write_all(&serde_json::to_vec_pretty(&p)?)?;
    f.sync_all()?;
    drop(f);
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    std::fs::rename(&tmp, &target)?;
    Ok(p)
}
