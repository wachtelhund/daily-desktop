//! Launch health, automatic rollback and relaunch.
//!
//! - After a swap the install is *pending* (`update-state.json`).
//! - The new version writes `healthy-version` once it is up
//!   ([`mark_healthy`]), which clears the pending record.
//! - The **watchdog** is the previous (known-good) binary, started detached
//!   right before the old app exits. It launches the new version and waits
//!   [`Config::health_grace`] for the marker; without it, it stops the new
//!   process, rolls back and launches the restored version.
//! - The **startup guard** runs first thing on every GUI launch. A pending
//!   version that starts more than [`MAX_LAUNCHES`] times without ever getting
//!   healthy (a crash loop) is rolled back too.

use crate::install::{self, Config, bundle_exe};
use crate::{HEALTH_MARKER, Version, write_health_marker};
use daily_core::{Error, Result, process};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const STATE_FILE: &str = "update-state.json";
pub const PID_FILE: &str = "daily.pid";
/// Launches of a pending version without a health marker before rollback.
pub const MAX_LAUNCHES: u32 = 3;

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pending {
    pub version: Version,
    pub previous: Option<Version>,
    pub launches: u32,
    pub installed_at: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RollbackNote {
    pub from: Option<Version>,
    pub to: Version,
    pub at: u64,
    pub reason: String,
}

/// Update bookkeeping kept in the data directory.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Persisted {
    /// Installed but not yet confirmed healthy.
    #[serde(default)]
    pub pending: Option<Pending>,
    /// A version that was rolled back; not offered again.
    #[serde(default)]
    pub skip_version: Option<Version>,
    #[serde(default)]
    pub last_rollback: Option<RollbackNote>,
    /// Unix time of the last release check that reached the server.
    #[serde(default)]
    pub last_check: Option<u64>,
    /// No automatic check before this unix time (min interval, backoff,
    /// `Retry-After`). Persisted so restarts do not hammer GitHub.
    #[serde(default)]
    pub next_check: Option<u64>,
    /// Consecutive transient failures (rate limit, 5xx, network).
    #[serde(default)]
    pub failures: u32,
    /// The server asked us to wait until this unix time (`Retry-After`).
    /// Even manual checks honour it; our own backoff does not stop them.
    #[serde(default)]
    pub server_wait_until: Option<u64>,
}

impl Persisted {
    pub fn load(dir: &Path) -> Self {
        std::fs::read(dir.join(STATE_FILE))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    /// Write via a temp file + rename, so a crash never leaves half a file.
    pub fn save(&self, dir: &Path) -> Result<()> {
        std::fs::create_dir_all(dir)?;
        let tmp = dir.join(format!("{STATE_FILE}.tmp"));
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(tmp, dir.join(STATE_FILE))?;
        Ok(())
    }
}

/// What [`startup_guard`] decided.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardOutcome {
    Continue,
    /// The running version crash-looped and was rolled back; the caller
    /// should launch the restored install and exit.
    RolledBack {
        from: Option<Version>,
        to: Version,
    },
}

/// Run first on every GUI launch (one small file read and write).
pub fn startup_guard(cfg: &Config, current: &Version) -> GuardOutcome {
    let _ = std::fs::create_dir_all(&cfg.data_dir);
    let _ = std::fs::write(cfg.data_dir.join(PID_FILE), std::process::id().to_string());
    let mut state = Persisted::load(&cfg.data_dir);
    let Some(p) = state.pending.as_mut().filter(|p| p.version == *current) else {
        return GuardOutcome::Continue;
    };
    p.launches += 1;
    if p.launches <= MAX_LAUNCHES || !cfg.managed {
        let _ = state.save(&cfg.data_dir);
        return GuardOutcome::Continue;
    }
    match install::rollback(cfg, "crash loop: never became healthy") {
        Ok((from, to)) => GuardOutcome::RolledBack { from, to },
        Err(_) => GuardOutcome::Continue,
    }
}

/// The running version is up: write the marker and confirm a pending install.
pub fn mark_healthy(cfg: &Config, current: &Version) -> Result<()> {
    write_health_marker(&cfg.data_dir, current)?;
    let mut state = Persisted::load(&cfg.data_dir);
    if state
        .pending
        .as_ref()
        .is_some_and(|p| p.version == *current)
    {
        state.pending = None;
        state.save(&cfg.data_dir)?;
    }
    Ok(())
}

/// Was `version`'s marker written at or after `since`?
fn healthy_since(dir: &Path, version: &Version, since: SystemTime) -> bool {
    let path = dir.join(HEALTH_MARKER);
    let fresh = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .is_ok_and(|t| t >= since);
    fresh && crate::read_health_marker(dir).as_ref() == Some(version)
}

fn pid_alive(pid: u32) -> bool {
    let mut c = Command::new("/bin/kill");
    c.args(["-0", &pid.to_string()]);
    process::run(c, None, Duration::from_secs(5)).is_ok()
}

/// The command that launches an installed bundle, or `None` for `DAILY_LAUNCH=none`.
///
/// Default: `open -n <app>` (LaunchServices, so macOS attributes permissions to
/// the app), passing `DAILY_*` and `NOD_*` variables through with `--env`.
/// `DAILY_LAUNCH=exec` runs the bundle's executable directly instead;
/// `DAILY_LAUNCH=none` launches nothing (headless e2e: a version that never
/// comes up).
fn launch_argv(app: &Path) -> Option<Vec<std::ffi::OsString>> {
    let mode = std::env::var("DAILY_LAUNCH").unwrap_or_default();
    if mode == "none" {
        return None;
    }
    if mode == "exec" {
        return Some(vec![bundle_exe(app).into()]);
    }
    let mut argv: Vec<std::ffi::OsString> = vec!["/usr/bin/open".into(), "-n".into()];
    for (k, v) in std::env::vars() {
        if k.starts_with("DAILY_") || k.starts_with("NOD_") {
            argv.push("--env".into());
            argv.push(format!("{k}={v}").into());
        }
    }
    argv.push(app.into());
    Some(argv)
}

fn spawn_detached(argv: &[std::ffi::OsString]) -> Result<()> {
    use std::os::unix::process::CommandExt;
    let Some((prog, args)) = argv.split_first() else {
        return Ok(());
    };
    Command::new(prog)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()?;
    Ok(())
}

/// Launch an installed bundle detached from this process.
pub fn launch(app: &Path) -> Result<()> {
    match launch_argv(app) {
        Some(argv) => spawn_detached(&argv),
        None => Ok(()),
    }
}

/// Launch `app` once process `pid` has exited (at most 15 s), from a detached
/// helper shell. Use it to restart in place: a new instance started while the
/// old one still holds the control socket would refuse to serve it.
pub fn launch_after_exit(app: &Path, pid: u32) -> Result<()> {
    let Some(argv) = launch_argv(app) else {
        return Ok(());
    };
    // Paths and env values go in as arguments, never into the script text.
    let script = r#"pid=$1; shift; i=0
while kill -0 "$pid" 2>/dev/null && [ "$i" -lt 150 ]; do sleep 0.1; i=$((i+1)); done
exec "$@""#;
    let mut full: Vec<std::ffi::OsString> = vec![
        "/bin/sh".into(),
        "-c".into(),
        script.into(),
        "nod-relaunch".into(),
        pid.to_string().into(),
    ];
    full.extend(argv);
    spawn_detached(&full)
}

/// Start the watchdog for `version` from the previous (known-good) bundle,
/// detached, then the caller exits. The watchdog launches the new version.
pub fn spawn_watchdog(cfg: &Config, version: &Version) -> Result<()> {
    let exe = bundle_exe(&cfg.previous_path());
    if !exe.is_file() {
        return Err(Error::Command(
            "no previous bundle to run the watchdog".into(),
        ));
    }
    use std::os::unix::process::CommandExt;
    Command::new(exe)
        .args(["__update-watchdog", "--version", &version.to_string()])
        .args(["--parent", &std::process::id().to_string()])
        .env("DAILY_INSTALL_PATH", &cfg.install_path)
        .env("DAILY_DATA_DIR", &cfg.data_dir)
        .env(
            "DAILY_HEALTH_GRACE_SECS",
            cfg.health_grace.as_secs().to_string(),
        )
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()?;
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum WatchdogOutcome {
    Healthy { version: Version },
    RolledBack { from: Option<Version>, to: Version },
}

/// The watchdog: wait for `parent` to exit, launch the new install with
/// `launcher`, wait for its health marker, roll back if it never comes.
pub fn watchdog(
    cfg: &Config,
    version: &Version,
    parent: Option<u32>,
    launcher: &dyn Fn(&Path) -> Result<()>,
) -> Result<WatchdogOutcome> {
    if let Some(pid) = parent {
        let until = Instant::now() + Duration::from_secs(15);
        while pid_alive(pid) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    let start = SystemTime::now();
    launcher(&cfg.install_path)?;
    let deadline = Instant::now() + cfg.health_grace;
    while Instant::now() < deadline {
        if healthy_since(&cfg.data_dir, version, start) {
            return Ok(WatchdogOutcome::Healthy {
                version: version.clone(),
            });
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    // Unhealthy: stop the new process if it is still running, then roll back.
    let pid_file = cfg.data_dir.join(PID_FILE);
    let fresh = std::fs::metadata(&pid_file)
        .and_then(|m| m.modified())
        .is_ok_and(|t| t >= start);
    if fresh
        && let Some(pid) = std::fs::read_to_string(&pid_file)
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .filter(|p| *p != std::process::id())
    {
        let mut c = Command::new("/bin/kill");
        c.arg(pid.to_string());
        let _ = process::run(c, None, Duration::from_secs(5));
        // Let it release the control socket before the restored one starts.
        let until = Instant::now() + Duration::from_secs(10);
        while pid_alive(pid) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    let (from, to) = install::rollback(cfg, "no health marker within the grace period")?;
    launcher(&cfg.install_path)?;
    Ok(WatchdogOutcome::RolledBack { from, to })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BUNDLE_ID;
    use crate::install::testutil::*;
    use crate::install::{bundle_version, swap, unpack};

    fn v(s: &str) -> Version {
        s.parse().unwrap()
    }

    /// Install 0.0.1, then swap in 0.0.2 (pending).
    fn installed_update(tag: &str) -> (std::path::PathBuf, Config) {
        let base = tmpdir(tag);
        let cfg = config(&base);
        make_bundle(&cfg.install_path, "0.0.1", BUNDLE_ID);
        let zip = make_release(&base.join("releases"), "0.0.2");
        let staged = unpack(&cfg, &zip, &v("0.0.2")).unwrap();
        swap(&cfg, &staged, &v("0.0.1")).unwrap();
        (base, cfg)
    }

    #[test]
    fn healthy_launch_confirms_install() {
        let (base, cfg) = installed_update("healthy");
        let dir = cfg.data_dir.clone();
        let out = watchdog(&cfg, &v("0.0.2"), None, &|_| {
            write_health_marker(&dir, &v("0.0.2"))
        })
        .unwrap();
        assert_eq!(
            out,
            WatchdogOutcome::Healthy {
                version: v("0.0.2")
            }
        );
        assert_eq!(bundle_version(&cfg.install_path).unwrap(), v("0.0.2"));
        mark_healthy(&cfg, &v("0.0.2")).unwrap();
        assert!(Persisted::load(&cfg.data_dir).pending.is_none());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn missing_health_marker_rolls_back() {
        let (base, cfg) = installed_update("unhealthy");
        // A stale marker from the old version must not count.
        write_health_marker(&cfg.data_dir, &v("0.0.1")).unwrap();
        let launches = std::sync::atomic::AtomicU32::new(0);
        let out = watchdog(&cfg, &v("0.0.2"), None, &|_| {
            launches.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        })
        .unwrap();
        assert_eq!(
            out,
            WatchdogOutcome::RolledBack {
                from: Some(v("0.0.2")),
                to: v("0.0.1")
            }
        );
        // Launched the new version, then the restored one.
        assert_eq!(launches.into_inner(), 2);
        assert_eq!(bundle_version(&cfg.install_path).unwrap(), v("0.0.1"));
        let st = Persisted::load(&cfg.data_dir);
        assert_eq!(st.skip_version, Some(v("0.0.2")));
        assert!(st.pending.is_none());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn crash_loop_rolls_back_on_startup() {
        let (base, cfg) = installed_update("loop");
        for _ in 0..MAX_LAUNCHES {
            assert_eq!(startup_guard(&cfg, &v("0.0.2")), GuardOutcome::Continue);
        }
        assert_eq!(
            startup_guard(&cfg, &v("0.0.2")),
            GuardOutcome::RolledBack {
                from: Some(v("0.0.2")),
                to: v("0.0.1")
            }
        );
        assert_eq!(bundle_version(&cfg.install_path).unwrap(), v("0.0.1"));
        // The restored version is not pending: no further rollbacks.
        assert_eq!(startup_guard(&cfg, &v("0.0.1")), GuardOutcome::Continue);
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn healthy_version_is_not_rolled_back() {
        let (base, cfg) = installed_update("ok");
        startup_guard(&cfg, &v("0.0.2"));
        mark_healthy(&cfg, &v("0.0.2")).unwrap();
        for _ in 0..MAX_LAUNCHES + 2 {
            assert_eq!(startup_guard(&cfg, &v("0.0.2")), GuardOutcome::Continue);
        }
        assert_eq!(bundle_version(&cfg.install_path).unwrap(), v("0.0.2"));
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn state_file_roundtrip_and_garbage() {
        let base = tmpdir("state");
        assert_eq!(Persisted::load(&base), Persisted::default());
        std::fs::write(base.join(STATE_FILE), b"{not json").unwrap();
        assert_eq!(Persisted::load(&base), Persisted::default());
        let s = Persisted {
            skip_version: Some(v("1.2.3")),
            ..Default::default()
        };
        s.save(&base).unwrap();
        assert_eq!(Persisted::load(&base), s);
        let _ = std::fs::remove_dir_all(base);
    }
}
