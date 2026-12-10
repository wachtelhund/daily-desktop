//! First-time bot setup (v0.10.8): whether the guide is finished, in
//! `<NOD_HOME or ~/.nod>/onboarding.json`. Local only: never sent to the agent.
//!
//! Absent = never decided. Existing users are migrated on start ([`migrate`]): any matters,
//! a configured agent or any synced data mark it done, so they never see the guide.

use std::cell::RefCell;
use std::path::PathBuf;

thread_local! {
    /// Tests point each test thread at its own file.
    static PATH: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// How the guide ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Done {
    /// The user's bot made contact.
    Connected,
    /// "Skip for now".
    Skipped,
    /// An existing user on upgrade (data or an agent already there).
    Migrated,
}

#[derive(Debug, serde::Serialize, serde::Deserialize)]
struct Saved {
    done: Done,
}

/// `<NOD_HOME or ~/.nod>/onboarding.json` (tests: a private temp file).
pub fn path() -> PathBuf {
    if let Some(p) = PATH.with(|d| d.borrow().clone()) {
        return p;
    }
    if cfg!(test) {
        return std::env::temp_dir()
            .join(format!("nod-test-onboarding-{}", std::process::id()))
            .join("onboarding.json");
    }
    daily_agentlink::setup::setup_dir().join("onboarding.json")
}

#[cfg(test)]
pub fn set_path_for_tests(p: Option<PathBuf>) {
    PATH.with(|x| *x.borrow_mut() = p);
}

/// How the guide ended, if it did (an unreadable file counts as done: never trap anyone).
pub fn load() -> Option<Done> {
    let b = std::fs::read(path()).ok()?;
    Some(
        serde_json::from_slice::<Saved>(&b)
            .map(|s| s.done)
            .unwrap_or(Done::Migrated),
    )
}

/// Save how it ended (atomic: temp file, then rename).
pub fn save(done: Done) -> std::io::Result<()> {
    let target = path();
    let dir = target
        .parent()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    std::fs::create_dir_all(&dir)?;
    let tmp = dir.join(format!(".onboarding.{}.tmp", std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec_pretty(&Saved { done })?)?;
    std::fs::rename(&tmp, &target)
}

/// Save off the UI thread (a tiny file; failures only logged). Tests never write it.
pub fn save_async(done: Done) {
    #[cfg(test)]
    let _ = done;
    #[cfg(not(test))]
    std::thread::spawn(move || {
        if let Err(e) = save(done) {
            log::warn!("onboarding: save failed: {e}");
        }
    });
}

/// The state on start: `saved`, or (nothing saved) `Migrated` when the user already has
/// something (`existing`); the caller saves that so the decision sticks.
pub fn migrate(saved: Option<Done>, existing: bool) -> Option<Done> {
    match saved {
        None if existing => Some(Done::Migrated),
        s => s,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saves_loads_and_migrates() {
        let d = std::env::temp_dir().join(format!("nod-onb-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        set_path_for_tests(Some(d.join("onboarding.json")));
        assert_eq!(load(), None);
        // A brand-new user: nothing saved, nothing to migrate.
        assert_eq!(migrate(None, false), None);
        // An existing user: migrated (saved by the app so it sticks).
        assert_eq!(migrate(None, true), Some(Done::Migrated));
        save(Done::Migrated).unwrap();
        assert_eq!(load(), Some(Done::Migrated));
        save(Done::Skipped).unwrap();
        assert_eq!(migrate(load(), true), Some(Done::Skipped));
        std::fs::write(path(), b"not json").unwrap();
        assert_eq!(load(), Some(Done::Migrated));
        set_path_for_tests(None);
        let _ = std::fs::remove_dir_all(d);
    }
}
