//! Mail source.
//!
//! Real implementation (to do, owner of this crate): [`LocalMail`] reads an
//! immutable/read-only copy of `~/Library/Mail/V*/MailData/Envelope Index`
//! (SQLite) plus `.emlx` files for bodies, with AppleScript (`osascript`) as a
//! fallback. Needs **Full Disk Access** for the launching binary (the `daily`
//! app, or the terminal when run from a shell). Never writes to Mail.
//!
//! [`FixtureMail`] serves `daily_core::fixtures::mail()` for tests and demo.

use daily_core::{Error, MailItem, MailSource, Permission, Result, SourceKind, fixtures};
use std::path::{Path, PathBuf};

/// Locate the newest `~/Library/Mail/V*/MailData/Envelope Index`.
pub fn find_envelope_index(home: &Path) -> Option<PathBuf> {
    let mail = home.join("Library/Mail");
    let mut best: Option<(u32, PathBuf)> = None;
    for entry in std::fs::read_dir(&mail).ok()?.flatten() {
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
    best.map(|(_, p)| p)
}

/// Reads the local Mail.app store. Stub: reports what it needs.
pub struct LocalMail {
    pub envelope_index: Option<PathBuf>,
}

impl LocalMail {
    pub fn discover() -> Self {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        Self {
            envelope_index: find_envelope_index(&home),
        }
    }

    fn check(&self) -> Result<&Path> {
        match &self.envelope_index {
            None => Err(Error::NotConfigured(SourceKind::Mail)),
            Some(p) => match std::fs::File::open(p) {
                Ok(_) => Ok(p),
                Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                    Err(Error::PermissionDenied {
                        permission: Permission::FullDiskAccess,
                        binary: std::env::current_exe()
                            .map(|p| p.display().to_string())
                            .unwrap_or_default(),
                    })
                }
                Err(e) => Err(e.into()),
            },
        }
    }
}

impl MailSource for LocalMail {
    fn recent(&self, _limit: usize) -> Result<Vec<MailItem>> {
        self.check()?;
        Err(Error::Command(
            "LocalMail::recent not implemented yet".into(),
        ))
    }

    fn body(&self, _id: &str) -> Result<String> {
        self.check()?;
        Err(Error::Command("LocalMail::body not implemented yet".into()))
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
mod tests {
    use super::*;

    #[test]
    fn fixture_recent_is_sorted_and_limited() {
        let v = FixtureMail.recent(2).unwrap();
        assert_eq!(v.len(), 2);
        assert!(v[0].received >= v[1].received);
        assert!(FixtureMail.body(&v[0].id).is_ok());
    }

    #[test]
    fn finds_newest_envelope_index() {
        let home = std::env::temp_dir().join(format!("daily-mail-test-{}", std::process::id()));
        for v in ["V9", "V10", "Vx"] {
            let d = home.join("Library/Mail").join(v).join("MailData");
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("Envelope Index"), b"").unwrap();
        }
        let p = find_envelope_index(&home).unwrap();
        assert!(p.to_string_lossy().contains("/V10/"));
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn missing_store_is_not_configured() {
        let m = LocalMail {
            envelope_index: None,
        };
        assert!(matches!(
            m.recent(10),
            Err(Error::NotConfigured(SourceKind::Mail))
        ));
    }
}
