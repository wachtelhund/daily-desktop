//! macOS privacy permissions (TCC) and source probes. Daily never bypasses TCC: it only reports
//! what is missing, shows the system prompt where macOS has one, and opens the right System
//! Settings pane so the user can click.
//!
//! Probes read metadata and exit codes only, never mail or calendar content, and never print the
//! output of `gh` or `claude`.

use daily_core::{Permission, Result, SourceKind, SourceState, SourceStatus, process};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Grant {
    Granted,
    Denied,
    /// Not asked yet / cannot tell until the source runs once.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionStatus {
    pub permission: Permission,
    pub grant: Grant,
    /// Sources that need it.
    pub needed_by: Vec<SourceKind>,
    /// Which app must hold the permission (TCC attributes it to the responsible app).
    pub binary: String,
    /// What the user has to do.
    pub how: String,
    /// `x-apple.systempreferences:` URL of the pane.
    pub settings_url: &'static str,
}

pub const ALL: [Permission; 3] = [
    Permission::Calendar,
    Permission::FullDiskAccess,
    Permission::Automation,
];

pub fn settings_url(p: Permission) -> &'static str {
    match p {
        Permission::Calendar => {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Calendars"
        }
        Permission::FullDiskAccess => {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles"
        }
        Permission::Automation => {
            "x-apple.systempreferences:com.apple.preference.security?Privacy_Automation"
        }
    }
}

fn needed_by(p: Permission) -> Vec<SourceKind> {
    match p {
        Permission::Calendar => vec![SourceKind::Calendar],
        Permission::FullDiskAccess | Permission::Automation => vec![SourceKind::Mail],
    }
}

fn how(p: Permission, binary: &str) -> String {
    match p {
        Permission::Calendar => format!(
            "Enable the calendar source; macOS then asks once and the user clicks Allow (or toggles {binary} under Privacy & Security > Calendars)."
        ),
        Permission::FullDiskAccess => format!(
            "The user adds {binary} under System Settings > Privacy & Security > Full Disk Access and turns it on, then restarts Daily."
        ),
        Permission::Automation => format!(
            "Only for the Mail fallback: macOS asks the first time {binary} controls Mail; the user clicks OK."
        ),
    }
}

/// The app that macOS holds responsible for `exe`: the enclosing `.app` bundle, or the terminal
/// app when the bare binary runs from a shell.
pub fn responsible_binary(exe: &Path) -> String {
    exe.ancestors()
        .find(|a| a.extension().is_some_and(|e| e == "app"))
        .and_then(|a| a.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "the terminal app that runs `daily`".to_owned())
}

/// `~/Library/Mail` listing: the cheapest Full Disk Access probe. Reads directory names only.
pub fn probe_full_disk_access(home: &Path) -> Grant {
    match std::fs::read_dir(home.join("Library/Mail")) {
        Ok(_) => Grant::Granted,
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => Grant::Denied,
        // EPERM (TCC) maps to "Operation not permitted", which is not PermissionDenied on all
        // Rust versions; check the raw code too.
        Err(e) if e.raw_os_error() == Some(1) => Grant::Denied,
        Err(_) => Grant::Unknown,
    }
}

/// Find `~/Library/Mail/V*/MailData/Envelope Index` (highest version first).
pub fn mail_envelope_index(home: &Path) -> Option<PathBuf> {
    let mut versions: Vec<PathBuf> = std::fs::read_dir(home.join("Library/Mail"))
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with('V') && n[1..].parse::<u32>().is_ok())
        })
        .collect();
    versions.sort_by_key(|p| {
        p.file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n[1..].parse::<u32>().ok())
            .unwrap_or(0)
    });
    versions
        .into_iter()
        .rev()
        .map(|v| v.join("MailData/Envelope Index"))
        .find(|p| p.exists())
}

/// Grant of a permission as seen by the last sync of the sources that need it.
fn grant_from_sources(p: Permission, sources: &[SourceStatus]) -> Grant {
    let users = needed_by(p);
    let mut any_ok = false;
    for s in sources.iter().filter(|s| users.contains(&s.kind)) {
        match &s.state {
            SourceState::PermissionNeeded { permission, .. } if *permission == p => {
                return Grant::Denied;
            }
            SourceState::Ok => any_ok = true,
            _ => {}
        }
    }
    // A mail sync can succeed without Automation (it is only the fallback).
    if any_ok && p != Permission::Automation {
        Grant::Granted
    } else {
        Grant::Unknown
    }
}

/// Report every permission. `home` is probed for Full Disk Access from *this* process, so call it
/// in the app (the binary that needs the grant), not in a CLI fallback, when you can.
pub fn check(home: &Path, exe: &Path, sources: &[SourceStatus]) -> Vec<PermissionStatus> {
    let binary = responsible_binary(exe);
    ALL.iter()
        .map(|&p| {
            let grant = match p {
                Permission::FullDiskAccess => match probe_full_disk_access(home) {
                    Grant::Unknown => grant_from_sources(p, sources),
                    g => g,
                },
                _ => grant_from_sources(p, sources),
            };
            PermissionStatus {
                permission: p,
                grant,
                needed_by: needed_by(p),
                binary: binary.clone(),
                how: how(p, &binary),
                settings_url: settings_url(p),
            }
        })
        .collect()
}

/// Open the System Settings pane for `p` (the user still has to click).
pub fn open_settings(p: Permission) -> Result<()> {
    let mut cmd = Command::new("/usr/bin/open");
    cmd.arg(settings_url(p));
    process::run(cmd, None, PROBE_TIMEOUT).map(|_| ())
}

/// Result of `sources.test`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestResult {
    pub source: SourceKind,
    pub ok: bool,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission: Option<Permission>,
}

/// Exit status only; output (which may mention accounts) is discarded.
/// `program` is resolved like the sources do ([`daily_core::tools`]), so a
/// Finder-launched app finds Homebrew's `gh` too.
pub fn command_succeeds(program: &str, args: &[&str]) -> bool {
    let Some(bin) = daily_core::tools::resolve(program) else {
        return false;
    };
    let mut cmd = daily_core::tools::command(&bin);
    cmd.args(args);
    process::run(cmd, None, PROBE_TIMEOUT).is_ok()
}

/// Probe one source without reading its content. `run` checks a command's exit status
/// (injected so tests never call the real `gh` or `claude`).
pub fn test_source(
    kind: SourceKind,
    home: &Path,
    sources: &[SourceStatus],
    run: &dyn Fn(&str, &[&str]) -> bool,
) -> TestResult {
    let (ok, detail, permission) = match kind {
        SourceKind::Github => {
            if run("gh", &["auth", "status"]) {
                (true, "gh is installed and signed in".to_owned(), None)
            } else {
                (
                    false,
                    "`gh auth status` failed: install gh and let the user run `gh auth login`"
                        .to_owned(),
                    None,
                )
            }
        }
        SourceKind::Ai => {
            if run("claude", &["--version"]) {
                (
                    true,
                    "claude CLI found (Daily calls `claude -p` with a timeout)".to_owned(),
                    None,
                )
            } else {
                (
                    false,
                    "`claude --version` failed: install Claude Code and sign in".to_owned(),
                    None,
                )
            }
        }
        // Pushed by the agent; app::link answers the freshness check before this is reached.
        SourceKind::Arc => (
            false,
            "nothing pushed yet: run `daily ingest arc --json <file>`".to_owned(),
            None,
        ),
        SourceKind::Mail => match probe_full_disk_access(home) {
            Grant::Denied => (
                false,
                "the Mail store is blocked: Full Disk Access is needed".to_owned(),
                Some(Permission::FullDiskAccess),
            ),
            _ => match mail_envelope_index(home) {
                Some(_) => (true, "Mail store found and readable".to_owned(), None),
                None => (
                    false,
                    "no Mail store found: set up an account in Mail.app first".to_owned(),
                    None,
                ),
            },
        },
        SourceKind::Calendar => match grant_from_sources(Permission::Calendar, sources) {
            Grant::Granted => (true, "calendar access granted".to_owned(), None),
            Grant::Denied => (
                false,
                "calendar access denied: the user enables Daily under Privacy & Security > Calendars"
                    .to_owned(),
                Some(Permission::Calendar),
            ),
            Grant::Unknown => (
                false,
                "not synced yet: enable the calendar source; macOS asks once and the user clicks Allow"
                    .to_owned(),
                Some(Permission::Calendar),
            ),
        },
    };
    TestResult {
        source: kind,
        ok,
        detail,
        permission,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("dl-perm-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn st(kind: SourceKind, state: SourceState) -> SourceStatus {
        SourceStatus {
            enabled: true,
            state,
            ..SourceStatus::off(kind)
        }
    }

    #[test]
    fn responsible_binary_names_the_bundle() {
        assert_eq!(
            responsible_binary(Path::new("/Applications/Daily.app/Contents/MacOS/daily")),
            "Daily.app"
        );
        assert!(responsible_binary(Path::new("/usr/local/bin/daily")).contains("terminal"));
    }

    #[test]
    fn fake_mail_store_is_found() {
        let home = tmp("mail");
        assert_eq!(probe_full_disk_access(&home), Grant::Unknown);
        assert!(mail_envelope_index(&home).is_none());
        for v in ["V9", "V10"] {
            let d = home.join("Library/Mail").join(v).join("MailData");
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("Envelope Index"), b"").unwrap();
        }
        std::fs::create_dir_all(home.join("Library/Mail/Vx")).unwrap();
        assert_eq!(probe_full_disk_access(&home), Grant::Granted);
        let idx = mail_envelope_index(&home).unwrap();
        assert!(idx.to_string_lossy().contains("/V10/"));
        let r = test_source(SourceKind::Mail, &home, &[], &|_, _| false);
        assert!(r.ok, "{r:?}");
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn cli_probes_use_exit_status_only() {
        let home = tmp("cli");
        let seen = std::cell::RefCell::new(Vec::new());
        let r = test_source(SourceKind::Github, &home, &[], &|p, a| {
            seen.borrow_mut().push(format!("{p} {}", a.join(" ")));
            true
        });
        assert!(r.ok);
        let r = test_source(SourceKind::Ai, &home, &[], &|p, a| {
            seen.borrow_mut().push(format!("{p} {}", a.join(" ")));
            false
        });
        assert!(!r.ok);
        assert_eq!(*seen.borrow(), ["gh auth status", "claude --version"]);
        assert!(command_succeeds("/usr/bin/true", &[]));
        assert!(!command_succeeds("/usr/bin/false", &[]));
        assert!(!command_succeeds("/nonexistent/daily-probe", &[]));
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn grants_follow_source_states() {
        let home = tmp("grants");
        let srcs = [
            st(
                SourceKind::Calendar,
                SourceState::PermissionNeeded {
                    permission: Permission::Calendar,
                    binary: "Daily.app".into(),
                },
            ),
            st(SourceKind::Mail, SourceState::Ok),
        ];
        let v = check(&home, Path::new("/x/Daily.app/Contents/MacOS/daily"), &srcs);
        assert_eq!(v.len(), 3);
        assert_eq!(v[0].grant, Grant::Denied);
        assert_eq!(v[1].grant, Grant::Granted, "mail synced ok => FDA granted");
        assert_eq!(v[2].grant, Grant::Unknown);
        assert!(v.iter().all(|p| p.binary == "Daily.app"));
        assert!(v[1].settings_url.ends_with("Privacy_AllFiles"));

        let r = test_source(SourceKind::Calendar, &home, &srcs, &|_, _| true);
        assert!(!r.ok);
        assert_eq!(r.permission, Some(Permission::Calendar));
        let ok = [st(SourceKind::Calendar, SourceState::Ok)];
        assert!(test_source(SourceKind::Calendar, &home, &ok, &|_, _| true).ok);
        let _ = std::fs::remove_dir_all(home);
    }
}
