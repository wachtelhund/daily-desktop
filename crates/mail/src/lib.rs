//! Mail source.
//!
//! [`LocalMail`] reads Mail.app's local store, read-only:
//!
//! * the list comes from `~/Library/Mail/V*/MailData/Envelope Index`
//!   (SQLite), opened as a private copy-on-write snapshot so Mail is never
//!   locked (see [`envelope`]);
//! * bodies come from the `.emlx` files next to it (see [`emlx`]), plain text
//!   preferred, HTML converted to text;
//! * threads come from Mail's `conversation_id`;
//! * incremental sync uses the message ROWID as a cursor
//!   ([`LocalMail::recent_since`]).
//!
//! Reading the store needs **Full Disk Access** for the launching binary
//! (`Daily.app`, or the terminal app when `daily` runs inside one). Without it
//! every call fails with [`Error::PermissionDenied`] naming
//! [`Permission::FullDiskAccess`] and the binary, unless the AppleScript
//! fallback (Automation → Mail, only while Mail is running) can answer.
//! Nothing here ever writes to Mail.
//!
//! [`FixtureMail`] serves `daily_core::fixtures::mail()` for tests and demo.

pub mod applescript;
pub mod emlx;
pub mod envelope;
pub mod text;

use daily_core::{Error, MailItem, MailSource, Permission, Result, fixtures};
use envelope::Envelope;
use std::path::{Path, PathBuf};

/// Locate the newest `~/Library/Mail/V*/MailData/Envelope Index`.
/// Returns `None` when it is missing *or* unreadable; use
/// [`locate_envelope_index`] to tell the two apart.
pub fn find_envelope_index(home: &Path) -> Option<PathBuf> {
    locate_envelope_index(home).ok().flatten()
}

/// Like [`find_envelope_index`], but reports a permission error (TCC hides
/// `~/Library/Mail` without Full Disk Access) instead of `None`.
pub fn locate_envelope_index(home: &Path) -> Result<Option<PathBuf>> {
    let mail = home.join("Library/Mail");
    let rd = match std::fs::read_dir(&mail) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            return Err(full_disk_access());
        }
        Err(e) => return Err(e.into()),
    };
    let mut best: Option<(u32, PathBuf)> = None;
    for entry in rd.flatten() {
        let name = entry.file_name();
        let Some(v) = name
            .to_str()
            .and_then(|n| n.strip_prefix('V'))
            .and_then(|n| n.parse::<u32>().ok())
        else {
            continue;
        };
        let p = entry.path().join("MailData/Envelope Index");
        if p.exists() && best.as_ref().is_none_or(|(bv, _)| v > *bv) {
            best = Some((v, p));
        }
    }
    Ok(best.map(|(_, p)| p))
}

/// The binary macOS attributes a privacy permission to: the `.app` bundle when
/// running from one, else the terminal app hosting the process, else the
/// executable itself.
pub fn responsible_binary() -> String {
    let exe = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    if let Some(i) = exe.find(".app/Contents/MacOS/") {
        return exe[..i + 4].to_owned();
    }
    match std::env::var("TERM_PROGRAM") {
        Ok(t) if !t.is_empty() => format!("{t} (terminal running {exe})"),
        _ => exe,
    }
}

fn full_disk_access() -> Error {
    Error::PermissionDenied {
        permission: Permission::FullDiskAccess,
        binary: responsible_binary(),
    }
}

/// Map an IO permission failure on the store to the typed handshake error.
fn map_perm(e: Error) -> Error {
    match e {
        Error::Io(io) if io.kind() == std::io::ErrorKind::PermissionDenied => full_disk_access(),
        other => other,
    }
}

/// Incremental-sync cursor: the highest Envelope Index ROWID already seen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct MailCursor(pub i64);

/// Reads the local Mail.app store.
pub struct LocalMail {
    /// Home directory whose `Library/Mail` is read.
    pub home: PathBuf,
    /// Explicit index path; `None` means locate it under `home` on every call
    /// (so Full Disk Access granted while running takes effect at once).
    pub envelope_index: Option<PathBuf>,
    /// Use `osascript` when the store is unreadable.
    pub applescript_fallback: bool,
}

impl LocalMail {
    pub fn discover() -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        Self {
            home,
            envelope_index: None,
            applescript_fallback: true,
        }
    }

    /// A source over an explicit index (tests, tools). No fallback.
    pub fn at(envelope_index: PathBuf) -> Self {
        Self {
            home: PathBuf::new(),
            envelope_index: Some(envelope_index),
            applescript_fallback: false,
        }
    }

    fn index(&self) -> Result<PathBuf> {
        if let Some(p) = &self.envelope_index {
            return Ok(p.clone());
        }
        locate_envelope_index(&self.home)?.ok_or_else(|| Error::SetupNeeded {
            tool: "mail".into(),
            hint: "Mail has no account: open Mail and add an account".into(),
        })
    }

    /// The `V*` directory holding the `.emlx` tree.
    fn vroot(index: &Path) -> PathBuf {
        index
            .parent()
            .and_then(Path::parent)
            .map(Path::to_path_buf)
            .unwrap_or_default()
    }

    /// Snapshot open with an immutable-open fallback (e.g. no temp space).
    fn open_fresh(index: &Path) -> Result<Envelope> {
        match Envelope::snapshot(index).map_err(map_perm) {
            Ok(e) => Ok(e),
            Err(e @ Error::PermissionDenied { .. }) => Err(e),
            Err(_) => Envelope::immutable(index).map_err(map_perm),
        }
    }

    /// Run `f` on the store, falling back to AppleScript on a permission error.
    fn with_store<T>(
        &self,
        f: impl FnOnce(&Path) -> Result<T>,
        fallback: impl FnOnce() -> Result<T>,
    ) -> Result<T> {
        let res = self.index().and_then(|i| f(&i)).map_err(map_perm);
        match res {
            Err(e @ Error::PermissionDenied { .. }) if self.applescript_fallback => {
                // Full Disk Access is the fix we ask for; the fallback only
                // bridges the gap while Mail happens to be running.
                fallback().map_err(|_| e)
            }
            other => other,
        }
    }

    /// New inbox messages since `cursor` (all recent ones when `None`),
    /// newest first, plus the cursor for the next call.
    pub fn recent_since(
        &self,
        cursor: Option<MailCursor>,
        limit: usize,
    ) -> Result<(Vec<MailItem>, MailCursor)> {
        self.with_store(
            |index| {
                let env = Self::open_fresh(index)?;
                let next = MailCursor(env.max_rowid()?);
                let after = cursor.map_or(0, |c| c.0);
                Ok((
                    env.inbox(after, limit)?,
                    next.max(cursor.unwrap_or_default()),
                ))
            },
            || {
                // No ROWID cursor through AppleScript: return the newest page;
                // the caller merges by id.
                Ok((applescript::recent(limit)?, cursor.unwrap_or_default()))
            },
        )
    }

    /// Every message of a thread (all mailboxes), oldest first.
    pub fn thread(&self, thread_id: &str) -> Result<Vec<MailItem>> {
        let index = self.index().map_err(map_perm)?;
        Self::open_fresh(&index)?.thread(thread_id)
    }

    fn body_from_store(&self, index: &Path, rowid: i64) -> Result<String> {
        let located = match Envelope::immutable(index)
            .map_err(map_perm)
            .and_then(|e| e.locate(rowid))
        {
            Ok(Some(l)) => Some(l),
            Err(e @ Error::PermissionDenied { .. }) => return Err(e),
            // Not in the main file yet (still in the WAL) or a torn read.
            _ => Self::open_fresh(index)?.locate(rowid)?,
        };
        let Some((url, summary)) = located else {
            return Err(Error::Parse(format!("no such mail: {rowid}")));
        };
        if let Some(path) = emlx::find(&Self::vroot(index), &url, rowid) {
            let data = std::fs::read(&path).map_err(|e| map_perm(e.into()))?;
            return emlx::body_text(&data);
        }
        // Body not downloaded: ask Mail if allowed, else the stored summary.
        if self.applescript_fallback
            && let Ok(b) = applescript::body(rowid)
        {
            return Ok(b);
        }
        summary
            .map(|s| text::clean_body(&s))
            .ok_or_else(|| Error::Parse(format!("body not downloaded: {rowid}")))
    }
}

fn parse_id(id: &str) -> Result<i64> {
    id.parse()
        .map_err(|_| Error::Parse(format!("bad mail id: {id}")))
}

/// The `macos-local` mail provider (opt-in: `daily sources enable mail --provider macos-local`).
impl daily_core::MailProvider for LocalMail {
    fn provider(&self) -> daily_core::ProviderId {
        daily_core::ProviderId::MacosLocal
    }
}

impl MailSource for LocalMail {
    fn recent(&self, limit: usize) -> Result<Vec<MailItem>> {
        self.recent_since(None, limit).map(|(v, _)| v)
    }

    fn body(&self, id: &str) -> Result<String> {
        let rowid = parse_id(id)?;
        self.with_store(
            |index| self.body_from_store(index, rowid),
            || applescript::body(rowid),
        )
    }
}

/// Demo/test source.
#[derive(Default)]
pub struct FixtureMail;

impl MailSource for FixtureMail {
    fn recent(&self, limit: usize) -> Result<Vec<MailItem>> {
        let mut v = fixtures::mail();
        v.sort_by_key(|m| std::cmp::Reverse(m.received));
        v.truncate(limit);
        Ok(v)
    }

    fn body(&self, id: &str) -> Result<String> {
        fixtures::mail()
            .into_iter()
            .find(|m| m.id == id)
            .map(|m| m.snippet)
            .ok_or_else(|| Error::Parse(format!("no such mail: {id}")))
    }
}

#[cfg(test)]
mod tests;
