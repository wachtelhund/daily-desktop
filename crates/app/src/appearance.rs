//! Settings > Appearance (v0.9.0): the look, Classic (default) or Quest, in
//! `<NOD_HOME or ~/.nod>/appearance.json`. Local only: never sent to the agent.

use crate::theme::Kind;
use std::cell::RefCell;
use std::path::PathBuf;

thread_local! {
    /// Tests point each test thread at its own file.
    static PATH: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct Saved {
    #[serde(default)]
    theme: Kind,
}

/// `<NOD_HOME or ~/.nod>/appearance.json` (tests: a private temp file).
pub fn path() -> PathBuf {
    if let Some(p) = PATH.with(|d| d.borrow().clone()) {
        return p;
    }
    if cfg!(test) {
        return std::env::temp_dir()
            .join(format!("nod-test-appearance-{}", std::process::id()))
            .join("appearance.json");
    }
    daily_agentlink::setup::setup_dir().join("appearance.json")
}

#[cfg(test)]
pub fn set_path_for_tests(p: Option<PathBuf>) {
    PATH.with(|x| *x.borrow_mut() = p);
}

/// The saved look; Classic when nothing (or nothing readable) is saved, so
/// new and existing users both start on Classic.
pub fn load() -> Kind {
    std::fs::read(path())
        .ok()
        .and_then(|b| serde_json::from_slice::<Saved>(&b).ok())
        .map(|s| s.theme)
        .unwrap_or_default()
}

/// Save the look (atomic: temp file, then rename).
pub fn save(theme: Kind) -> std::io::Result<()> {
    let target = path();
    let dir = target
        .parent()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    std::fs::create_dir_all(&dir)?;
    let tmp = dir.join(format!(".appearance.{}.tmp", std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec_pretty(&Saved { theme })?)?;
    std::fs::rename(&tmp, &target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "nod-appearance-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&d);
        d.join("appearance.json")
    }

    #[test]
    fn classic_when_nothing_is_saved_or_unreadable() {
        let p = temp();
        set_path_for_tests(Some(p.clone()));
        assert_eq!(load(), Kind::Classic);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, b"not json").unwrap();
        assert_eq!(load(), Kind::Classic);
        // An existing file from before (unknown fields only): Classic.
        std::fs::write(&p, br#"{"other":1}"#).unwrap();
        assert_eq!(load(), Kind::Classic);
        set_path_for_tests(None);
    }

    #[test]
    fn the_choice_survives_a_restart() {
        let p = temp();
        set_path_for_tests(Some(p.clone()));
        save(Kind::Quest).unwrap();
        assert_eq!(load(), Kind::Quest);
        assert!(std::fs::read_to_string(&p).unwrap().contains("\"quest\""));
        save(Kind::Classic).unwrap();
        assert_eq!(load(), Kind::Classic);
        set_path_for_tests(None);
    }
}
