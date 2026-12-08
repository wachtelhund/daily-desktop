//! v0.5.0 rename Daily -> Nod: move the user's data to the new names, once, safely.
//!
//! - `~/.daily` -> `~/.nod` (agent.json, the webhook secret, SETUP.md, setup.json, the socket)
//! - `~/Library/Application Support/Daily` -> `.../Nod` (the cache, outbox, update state)
//!
//! Each move is a `rename` (atomic on one volume; permissions such as the secret's 0600 and the
//! directory's 0700 travel with it), then the old name becomes a relative symlink to the new
//! one, so tools and routines that still use the old paths keep working. Idempotent: an old
//! name that is already a symlink is left alone. When both exist (e.g. Nod ran with an override
//! once), entries missing from the new directory are moved over one by one, nothing in the new
//! directory is overwritten, and whatever could not be moved stays in `<old>.pre-nod` so no
//! file (webhook secret, config, outbox) is ever lost. Stale sockets are not carried over.
//!
//! Explicit overrides (`NOD_HOME` / `DAILY_HOME`, `NOD_DATA_DIR` / `DAILY_DATA_DIR`) are used
//! as given and never migrated.

use std::io;
use std::path::{Path, PathBuf};

/// Socket file names that are never carried over (a socket belongs to a running process).
const SOCKETS: [&str; 2] = ["daily.sock", "nod.sock"];

/// What [`migrate_dir`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Moved {
    /// The old directory does not exist.
    Nothing,
    /// The old name is already a symlink (migrated before).
    AlreadyLinked,
    /// The old directory was renamed to the new one and linked back.
    Renamed,
    /// Both existed: `moved` entries went over; anything left over is in `backup`.
    Merged {
        moved: usize,
        backup: Option<PathBuf>,
    },
}

fn is_symlink(p: &Path) -> io::Result<Option<bool>> {
    match std::fs::symlink_metadata(p) {
        Ok(m) => Ok(Some(m.file_type().is_symlink())),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// The symlink target for `old` -> `new`: relative when they share a parent.
fn link_target(old: &Path, new: &Path) -> PathBuf {
    match (old.parent(), new.parent(), new.file_name()) {
        (Some(a), Some(b), Some(name)) if a == b => PathBuf::from(name),
        _ => new.to_path_buf(),
    }
}

fn link(old: &Path, new: &Path) -> io::Result<()> {
    match std::os::unix::fs::symlink(link_target(old, new), old) {
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && is_symlink(old)? == Some(true) => {
            Ok(())
        }
        r => r,
    }
}

fn unused_backup(old: &Path) -> PathBuf {
    let base = format!("{}.pre-nod", old.display());
    let mut p = PathBuf::from(&base);
    let mut n = 1;
    while std::fs::symlink_metadata(&p).is_ok() {
        n += 1;
        p = PathBuf::from(format!("{base}-{n}"));
    }
    p
}

/// Move the directory `old` to `new` and leave a symlink `old -> new` (see the module docs).
pub fn migrate_dir(old: &Path, new: &Path) -> io::Result<Moved> {
    match is_symlink(old)? {
        None => return Ok(Moved::Nothing),
        Some(true) => return Ok(Moved::AlreadyLinked),
        Some(false) => {}
    }
    if !std::fs::metadata(old)?.is_dir() {
        return Err(io::Error::other(format!(
            "{} is not a directory",
            old.display()
        )));
    }
    if is_symlink(new)?.is_none() {
        if let Some(parent) = new.parent() {
            std::fs::create_dir_all(parent)?;
        }
        match std::fs::rename(old, new) {
            Ok(()) => {}
            // Another process (the app and the CLI starting together) won the race.
            Err(_) if is_symlink(old)? != Some(false) => return Ok(Moved::AlreadyLinked),
            Err(e) => return Err(e),
        }
        link(old, new)?;
        return Ok(Moved::Renamed);
    }
    // Both exist: move what the new directory lacks, never overwrite.
    let mut moved = 0;
    let mut left = 0;
    for entry in std::fs::read_dir(old)? {
        let entry = entry?;
        let name = entry.file_name();
        if SOCKETS.iter().any(|s| name == *s) {
            let _ = std::fs::remove_file(entry.path());
            continue;
        }
        let to = new.join(&name);
        if is_symlink(&to)?.is_none() {
            std::fs::rename(entry.path(), &to)?;
            moved += 1;
        } else {
            left += 1;
        }
    }
    let backup = if left == 0 {
        std::fs::remove_dir(old)?;
        None
    } else {
        let b = unused_backup(old);
        std::fs::rename(old, &b)?;
        Some(b)
    };
    link(old, new)?;
    Ok(Moved::Merged { moved, backup })
}

/// The two default moves for a home directory: `(old, new)`.
pub fn default_moves(home: &Path) -> [(PathBuf, PathBuf); 2] {
    let support = home.join("Library/Application Support");
    [
        (home.join(".daily"), home.join(".nod")),
        (support.join("Daily"), support.join("Nod")),
    ]
}

/// Run the default moves under `home`, skipping a move whose location was overridden.
/// `overridden[i]` matches [`default_moves`]. Never panics; errors are returned per move.
pub fn migrate_home(home: &Path, overridden: [bool; 2]) -> Vec<(PathBuf, io::Result<Moved>)> {
    if home.as_os_str().is_empty() {
        return Vec::new();
    }
    default_moves(home)
        .into_iter()
        .zip(overridden)
        .filter(|(_, o)| !o)
        .map(|((old, new), _)| {
            let r = migrate_dir(&old, &new);
            (old, r)
        })
        .collect()
}

/// [`migrate_home`] for this process: `$HOME`, with the env overrides honoured.
pub fn migrate_on_start() -> Vec<(PathBuf, io::Result<Moved>)> {
    let set = |a: &str, b: &str| std::env::var_os(a).is_some() || std::env::var_os(b).is_some();
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    migrate_home(
        &home,
        [
            set("NOD_HOME", "DAILY_HOME"),
            set("NOD_DATA_DIR", "DAILY_DATA_DIR"),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

    fn temp_home() -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "nod-migrate-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn write(p: &Path, s: &str, mode: u32) {
        std::fs::write(p, s).unwrap();
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    fn old_daily(home: &Path) -> PathBuf {
        let d = home.join(".daily");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700)).unwrap();
        write(
            &d.join("agent.json"),
            r#"{"webhook_url":"https://example.invalid/hook"}"#,
            0o600,
        );
        write(
            &d.join("agent-webhook-secret"),
            "ab".repeat(32).as_str(),
            0o600,
        );
        write(&d.join("SETUP.md"), "# Connect Daily", 0o644);
        std::os::unix::net::UnixListener::bind(d.join("daily.sock")).unwrap();
        let s = home.join("Library/Application Support/Daily");
        std::fs::create_dir_all(&s).unwrap();
        write(&s.join("daily.sqlite"), "db", 0o644);
        d
    }

    fn mode(p: &Path) -> u32 {
        std::fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn renames_links_and_is_idempotent() {
        let home = temp_home();
        old_daily(&home);
        let r = migrate_home(&home, [false, false]);
        assert!(
            r.iter().all(|(_, r)| matches!(r, Ok(Moved::Renamed))),
            "{r:?}"
        );
        let nod = home.join(".nod");
        assert_eq!(mode(&nod), 0o700);
        assert_eq!(mode(&nod.join("agent-webhook-secret")), 0o600);
        assert_eq!(
            std::fs::read_to_string(nod.join("agent-webhook-secret")).unwrap(),
            "ab".repeat(32)
        );
        // Old paths keep working through the relative symlinks.
        assert_eq!(
            std::fs::read_link(home.join(".daily")).unwrap(),
            PathBuf::from(".nod")
        );
        assert!(home.join(".daily/agent.json").is_file());
        assert!(
            home.join("Library/Application Support/Daily/daily.sqlite")
                .is_file()
        );
        assert!(
            home.join("Library/Application Support/Nod/daily.sqlite")
                .is_file()
        );
        // Again: nothing changes.
        let r = migrate_home(&home, [false, false]);
        assert!(
            r.iter().all(|(_, r)| matches!(r, Ok(Moved::AlreadyLinked))),
            "{r:?}"
        );
        // A fresh machine: nothing to do.
        let fresh = temp_home();
        let r = migrate_home(&fresh, [false, false]);
        assert!(r.iter().all(|(_, r)| matches!(r, Ok(Moved::Nothing))));
        assert!(!fresh.join(".nod").exists());
        let _ = std::fs::remove_dir_all(home);
        let _ = std::fs::remove_dir_all(fresh);
    }

    #[test]
    fn both_exist_merge_without_losing_anything() {
        let home = temp_home();
        let old = old_daily(&home);
        let nod = home.join(".nod");
        std::fs::create_dir_all(&nod).unwrap();
        // The new dir already has its own config; the old secret must not be lost.
        write(
            &nod.join("agent.json"),
            r#"{"webhook_url":"https://new.example.invalid/hook"}"#,
            0o600,
        );
        write(&nod.join("SETUP.md"), "# Connect Nod", 0o644);
        let r = migrate_dir(&old, &nod).unwrap();
        let Moved::Merged { moved, backup } = r else {
            panic!("{r:?}")
        };
        assert_eq!(moved, 1, "only the secret was missing");
        assert_eq!(mode(&nod.join("agent-webhook-secret")), 0o600);
        assert!(
            std::fs::read_to_string(nod.join("agent.json"))
                .unwrap()
                .contains("new.example.invalid")
        );
        let backup = backup.expect("the old agent.json and SETUP.md are kept");
        assert!(backup.join("agent.json").is_file());
        assert!(!backup.join("daily.sock").exists(), "stale sockets dropped");
        assert_eq!(std::fs::read_link(&old).unwrap(), PathBuf::from(".nod"));
        // Idempotent afterwards.
        assert_eq!(migrate_dir(&old, &nod).unwrap(), Moved::AlreadyLinked);
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn overrides_are_left_alone() {
        let home = temp_home();
        old_daily(&home);
        let r = migrate_home(&home, [true, false]);
        assert_eq!(r.len(), 1);
        assert!(home.join(".daily").is_dir() && !home.join(".nod").exists());
        assert!(home.join("Library/Application Support/Nod").is_dir());
        let _ = std::fs::remove_dir_all(home);
    }
}
