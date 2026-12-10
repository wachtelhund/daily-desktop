//! The update loop the app runs on its `daily-update` thread, plus the
//! one-shot operations the `daily update …` CLI uses when no app is running.
//!
//! Check pacing (persisted in `update-state.json`, so restarts do not hammer):
//! - automatic checks run at most every [`CHECK_INTERVAL`] (+ jitter); each
//!   launch checks once (after the first frame), also within that window,
//!   unless a server `Retry-After` is in force (v0.10.6);
//! - transient failures (403/429/5xx/network) back off exponentially from
//!   [`CHECK_INTERVAL`] up to [`MAX_BACKOFF`], with jitter, never below the
//!   server's `Retry-After`; they are never shown to the user as a failure;
//! - a manual check (`daily update check`, "install") runs at once, also
//!   during our own backoff; only a server `Retry-After` still in force
//!   defers it.

use crate::health::{self, Persisted, now_secs};
use crate::install::{self, Config, Staged};
use crate::{
    CHECK_INTERVAL, GithubReleases, LocalDirSource, Release, UpdateError, UpdateSource,
    UpdateState, Version,
};
use daily_core::Result;
use serde_json::json;
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

/// Requests to the update worker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Check,
    /// Apply the staged update now (check and stage first if needed), relaunch.
    Install,
    Rollback,
}

/// How often a staged update re-checks for idleness when auto-restart is on.
const IDLE_POLL: Duration = Duration::from_secs(60);

/// Longest wait between checks after repeated transient failures.
pub const MAX_BACKOFF: Duration = Duration::from_secs(12 * 60 * 60);

/// Pseudo-random 0..1000 (no RNG crate needed for jitter).
fn jitter_permille() -> u64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.subsec_nanos() as u64);
    (nanos ^ (u64::from(std::process::id()) << 7)).wrapping_mul(0x9E37_79B9_7F4A_7C15) % 1000
}

/// Delay before the next check: [`CHECK_INTERVAL`] after a success; after the
/// n-th consecutive transient failure `CHECK_INTERVAL * 2^(n-1)` capped at
/// [`MAX_BACKOFF`], never below `retry_after`. Plus up to 10 % jitter.
pub fn next_delay(failures: u32, retry_after: Option<Duration>, jitter_permille: u64) -> Duration {
    let exp = 1u32 << failures.saturating_sub(1).min(10);
    let base = CHECK_INTERVAL
        .saturating_mul(exp)
        .min(MAX_BACKOFF)
        .max(retry_after.unwrap_or_default())
        .max(CHECK_INTERVAL);
    base + Duration::from_secs(base.as_secs() / 10 * jitter_permille.min(999) / 1000)
}

pub struct Updater {
    pub cfg: Config,
    pub source: Box<dyn UpdateSource>,
    pub current: Version,
}

impl Updater {
    /// `DAILY_UPDATE_DIR=<dir>` swaps GitHub for a local release directory
    /// (e2e); otherwise public GitHub Releases (web redirects, no API).
    pub fn from_env(data_dir: PathBuf) -> Self {
        let source: Box<dyn UpdateSource> = match std::env::var_os("DAILY_UPDATE_DIR") {
            Some(d) => Box::new(LocalDirSource::new(d)),
            None => Box::new(GithubReleases::default()),
        };
        Self {
            cfg: Config::from_env(data_dir),
            source,
            current: crate::current_version(),
        }
    }

    /// Seconds until an automatic check is allowed (0 = due now).
    pub fn secs_until_due(&self) -> u64 {
        Persisted::load(&self.cfg.data_dir)
            .next_check
            .map_or(0, |t| t.saturating_sub(now_secs()))
    }

    /// Record a check's outcome in the persisted schedule.
    fn record(&self, ok: bool, retry_after: Option<Duration>) {
        let mut st = Persisted::load(&self.cfg.data_dir);
        let now = now_secs();
        st.last_check = Some(now);
        st.failures = if ok { 0 } else { st.failures.saturating_add(1) };
        let d = next_delay(st.failures, retry_after, jitter_permille());
        st.next_check = Some(now + d.as_secs());
        st.server_wait_until = if ok {
            None
        } else {
            retry_after.map(|r| now + r.as_secs())
        };
        let _ = st.save(&self.cfg.data_dir);
    }

    /// A newer release, unless it is the version that was rolled back.
    ///
    /// `manual`: requested by the user/agent; runs now unless the server's
    /// `Retry-After` is still in force. Automatic checks also respect the
    /// minimum interval and the failure backoff.
    /// A skipped check is a [`UpdateError::Transient`] naming the wait.
    pub fn check(&self, manual: bool) -> Result<Option<Release>, UpdateError> {
        let st = Persisted::load(&self.cfg.data_dir);
        let wait = if manual {
            st.server_wait_until
                .map_or(0, |t| t.saturating_sub(now_secs()))
        } else {
            self.secs_until_due()
        };
        if wait > 0 {
            return Err(UpdateError::Transient {
                message: format!("next check in {wait} s"),
                retry_after: Some(Duration::from_secs(wait)),
            });
        }
        match crate::check(self.source.as_ref(), &self.current) {
            Ok(r) => {
                self.record(true, None);
                Ok(r.filter(|r| st.skip_version.as_ref() != Some(&r.version)))
            }
            Err(e) => {
                match &e {
                    UpdateError::Transient { retry_after, .. } => self.record(false, *retry_after),
                    UpdateError::Other(_) => self.record(true, None),
                }
                Err(e)
            }
        }
    }

    /// Download, verify and stage. A transient download failure backs off.
    pub fn stage(&self, release: &Release) -> Result<Staged, UpdateError> {
        let r = install::stage(&self.cfg, self.source.as_ref(), release);
        if let Err(UpdateError::Transient { retry_after, .. }) = &r {
            self.record(false, *retry_after);
        }
        r
    }

    /// CLI install with no app running: check, stage and swap. No relaunch;
    /// the next launch is guarded by the crash-loop check.
    pub fn install_now(&self) -> Result<Option<Version>> {
        self.require_managed()?;
        let Some(rel) = self.check(true)? else {
            return Ok(None);
        };
        let staged = self.stage(&rel)?;
        let installed = install::bundle_version(&self.cfg.install_path).ok();
        install::swap(
            &self.cfg,
            &staged,
            installed.as_ref().unwrap_or(&self.current),
        )?;
        Ok(Some(staged.version))
    }

    pub fn rollback(&self) -> Result<(Option<Version>, Version)> {
        self.require_managed()?;
        install::rollback(&self.cfg, "requested")
    }

    fn require_managed(&self) -> Result<()> {
        if self.cfg.managed || self.cfg.install_path.exists() {
            Ok(())
        } else {
            Err(daily_core::Error::Command(format!(
                "Daily.app is not installed at {} (set DAILY_INSTALL_PATH)",
                tilde(&self.cfg.install_path)
            )))
        }
    }

    /// Everything `daily update status` shows besides the live state.
    pub fn status(&self) -> serde_json::Value {
        let st = Persisted::load(&self.cfg.data_dir);
        json!({
            "current": self.current.to_string(),
            "install_path": tilde(&self.cfg.install_path),
            "installed": install::bundle_version(&self.cfg.install_path).ok(),
            "previous": install::bundle_version(&self.cfg.previous_path()).ok(),
            "managed": self.cfg.managed,
            "healthy_version": crate::read_health_marker(&self.cfg.data_dir),
            "pending": st.pending,
            "skip_version": st.skip_version,
            "last_rollback": st.last_rollback,
            "last_check": st.last_check,
            "next_check_in_secs": self.secs_until_due(),
            "check_failures": st.failures,
            "auto_restart": self.cfg.auto_restart,
            "signed_updates_required": self.cfg.pubkey.is_some(),
        })
    }

    /// Check; if newer and this build can update itself, download + verify +
    /// stage it right away so a restart is instant. Transient problems leave
    /// the shown state as it was (`shown`) and only reschedule.
    fn refresh(
        &self,
        manual: bool,
        staged: &mut Option<Staged>,
        shown: &UpdateState,
        emit: &dyn Fn(UpdateState),
    ) {
        let quiet = |e: &UpdateError| {
            if e.is_transient() {
                emit(shown.clone());
            } else {
                emit(UpdateState::Failed {
                    message: e.to_string(),
                });
            }
        };
        emit(UpdateState::Checking);
        let rel = match self.check(manual) {
            Ok(Some(r)) => r,
            Ok(None) => {
                *staged = None;
                return emit(UpdateState::UpToDate {
                    checked: chrono::Utc::now().to_rfc3339(),
                });
            }
            Err(e) => return quiet(&e),
        };
        let version = rel.version.clone();
        if staged
            .as_ref()
            .is_some_and(|s| s.version == version && s.app.exists())
        {
            return emit(UpdateState::Ready { version });
        }
        if !self.cfg.managed {
            return emit(UpdateState::Available { version });
        }
        emit(UpdateState::Downloading {
            version: version.clone(),
        });
        match self.stage(&rel) {
            Ok(s) => {
                *staged = Some(s);
                emit(UpdateState::Ready { version });
            }
            // A failed download still tells the user a version exists.
            Err(e) if e.is_transient() => emit(UpdateState::Available { version }),
            Err(e) => quiet(&e),
        }
    }

    /// Swap the staged bundle in and hand over to the watchdog.
    fn apply(&self, staged: &Staged) -> Result<()> {
        // The install path changes for the Daily.app → Nod.app rename.
        let cfg = self
            .cfg
            .retarget(install::swap(&self.cfg, staged, &self.current)?);
        if health::spawn_watchdog(&cfg, &staged.version).is_err() {
            // No previous bundle to watch from: start the new one directly.
            health::launch(&cfg.install_path)?;
        }
        Ok(())
    }

    /// The app's background loop. Call after the first frame is up.
    /// `exit` is called after a relaunch was started and must end the process.
    pub fn run(
        &mut self,
        rx: &Receiver<Action>,
        emit: &dyn Fn(UpdateState),
        idle: &dyn Fn() -> bool,
        exit: &dyn Fn(),
    ) {
        let _ = health::mark_healthy(&self.cfg, &self.current);
        // Installed into Daily.app by a 0.4.x updater: now that this version
        // is healthy, become Nod.app (Daily.app stays as a symlink).
        if let Ok(Some(cfg)) = install::migrate_legacy_install(&self.cfg) {
            self.cfg = cfg;
        }
        // Remember the last state shown, so a transient error can restore it.
        let shown = RefCell::new(UpdateState::Idle);
        let emit = |s: UpdateState| {
            if !matches!(s, UpdateState::Checking | UpdateState::Downloading { .. }) {
                *shown.borrow_mut() = s.clone();
            }
            emit(s);
        };
        let mut staged: Option<Staged> = None;
        // Every launch checks once (v0.10.6), also within the check
        // interval, so a freshly published release shows at once. Like a
        // manual check it still waits out a server `Retry-After` (and stays
        // quiet when offline).
        let mut next = Some((Action::Check, true));
        loop {
            match next.take() {
                Some((Action::Check, manual)) => {
                    let before = shown.borrow().clone();
                    self.refresh(manual, &mut staged, &before, &emit);
                }
                Some((Action::Install, _)) => {
                    if !self.cfg.managed {
                        emit(UpdateState::Failed {
                            message: "this build is not an installed Daily.app".into(),
                        });
                    } else {
                        // Always re-check first: what was staged (or "up to date") may be
                        // stale; a newer release replaces an older staged one. Staging the
                        // same version again is skipped inside `refresh`.
                        let before = shown.borrow().clone();
                        self.refresh(true, &mut staged, &before, &emit);
                        if let Some(s) = staged.take() {
                            emit(UpdateState::Installing {
                                version: s.version.clone(),
                            });
                            match self.apply(&s) {
                                Ok(()) => return exit(),
                                Err(e) => emit(UpdateState::Failed {
                                    message: e.to_string(),
                                }),
                            }
                        }
                    }
                }
                Some((Action::Rollback, _)) => match self.rollback() {
                    Ok((from, to)) => {
                        emit(UpdateState::RolledBack {
                            from: from.unwrap_or_else(|| self.current.clone()),
                            to,
                        });
                        // Restart once this process is gone (it holds the socket).
                        if self.cfg.managed
                            && health::launch_after_exit(&self.cfg.install_path, std::process::id())
                                .is_ok()
                        {
                            return exit();
                        }
                    }
                    Err(e) => emit(UpdateState::Failed {
                        message: e.to_string(),
                    }),
                },
                None => {}
            }
            let auto = self.cfg.auto_restart && staged.is_some();
            let until_due = Duration::from_secs(self.secs_until_due().max(60));
            let wait = if auto {
                IDLE_POLL.min(until_due)
            } else {
                until_due
            };
            next = match rx.recv_timeout(wait) {
                Ok(a) => Some((a, true)),
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) if auto && idle() => Some((Action::Install, false)),
                Err(RecvTimeoutError::Timeout) if self.secs_until_due() == 0 => {
                    Some((Action::Check, false))
                }
                Err(RecvTimeoutError::Timeout) => None,
            };
        }
    }
}

/// Show paths under the home directory as `~/…`.
fn tilde(p: &std::path::Path) -> String {
    match std::env::var_os("HOME")
        .and_then(|h| p.strip_prefix(h).ok().map(|r| r.display().to_string()))
    {
        Some(rest) => format!("~/{rest}"),
        None => p.display().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BUNDLE_ID;
    use crate::install::testutil::*;
    use std::sync::Mutex;
    use std::sync::mpsc::channel;

    fn v(s: &str) -> Version {
        s.parse().unwrap()
    }

    fn updater(base: &std::path::Path, current: &str) -> Updater {
        Updater {
            cfg: config(base),
            source: Box::new(LocalDirSource::new(base.join("releases"))),
            current: v(current),
        }
    }

    #[test]
    fn worker_stages_then_reports_ready() {
        let base = tmpdir("worker");
        let mut u = updater(&base, "0.0.1");
        make_bundle(&u.cfg.install_path, "0.0.1", BUNDLE_ID);
        make_release(&base.join("releases"), "0.0.2");
        let seen = Mutex::new(Vec::new());
        let (tx, rx) = channel();
        drop(tx); // disconnect: the loop returns after the first pass
        u.run(&rx, &|s| seen.lock().unwrap().push(s), &|| false, &|| {
            panic!("must not exit")
        });
        let seen = seen.into_inner().unwrap();
        assert_eq!(
            seen,
            vec![
                UpdateState::Checking,
                UpdateState::Downloading {
                    version: v("0.0.2")
                },
                UpdateState::Ready {
                    version: v("0.0.2")
                },
            ]
        );
        // Running build wrote its health marker; staged but not swapped.
        assert_eq!(crate::read_health_marker(&u.cfg.data_dir), Some(v("0.0.1")));
        assert!(u.cfg.staged_root().exists());
        assert_eq!(
            install::bundle_version(&u.cfg.install_path).unwrap(),
            v("0.0.1")
        );
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn unmanaged_build_only_reports_available() {
        let base = tmpdir("unmanaged");
        let mut u = updater(&base, "0.0.1");
        u.cfg.managed = false;
        make_release(&base.join("releases"), "0.0.2");
        let seen = Mutex::new(Vec::new());
        let (tx, rx) = channel();
        drop(tx);
        u.run(&rx, &|s| seen.lock().unwrap().push(s), &|| false, &|| {});
        assert_eq!(
            seen.into_inner().unwrap().last(),
            Some(&UpdateState::Available {
                version: v("0.0.2")
            })
        );
        assert!(!u.cfg.staged_root().exists());
        assert!(u.install_now().is_err());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn install_now_and_skip_after_rollback() {
        let base = tmpdir("cli");
        let u = updater(&base, "0.0.1");
        make_bundle(&u.cfg.install_path, "0.0.1", BUNDLE_ID);
        make_release(&base.join("releases"), "0.0.2");
        assert_eq!(u.install_now().unwrap(), Some(v("0.0.2")));
        assert_eq!(u.status()["installed"], "0.0.2");
        assert_eq!(u.status()["previous"], "0.0.1");
        u.rollback().unwrap();
        // 0.0.2 was rolled back: no longer offered, but 0.0.3 is.
        assert!(u.check(true).unwrap().is_none());
        make_release(&base.join("releases"), "0.0.3");
        assert_eq!(u.check(true).unwrap().unwrap().version, v("0.0.3"));
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn up_to_date_when_no_newer_release() {
        let base = tmpdir("uptodate");
        let mut u = updater(&base, "0.0.2");
        make_release(&base.join("releases"), "0.0.2");
        let seen = Mutex::new(Vec::new());
        let (tx, rx) = channel();
        drop(tx);
        u.run(&rx, &|s| seen.lock().unwrap().push(s), &|| false, &|| {});
        assert!(matches!(
            seen.into_inner().unwrap().last(),
            Some(UpdateState::UpToDate { .. })
        ));
        let _ = std::fs::remove_dir_all(base);
    }

    /// Fails like a dropped connection (no `Retry-After`) and counts the calls.
    struct Offline(std::sync::atomic::AtomicU32);

    impl UpdateSource for Offline {
        fn latest(&self) -> Result<Option<Release>, UpdateError> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Err(UpdateError::Transient {
                message: "network unreachable".into(),
                retry_after: None,
            })
        }
        fn download(
            &self,
            _: &Release,
            _: &std::path::Path,
        ) -> Result<crate::Downloaded, UpdateError> {
            unreachable!()
        }
    }

    #[test]
    fn manual_check_ignores_own_backoff_but_not_retry_after() {
        let base = tmpdir("manual-backoff");
        let offline = Updater {
            cfg: config(&base),
            source: Box::new(Offline(Default::default())),
            current: v("0.0.1"),
        };
        // Two network failures: automatic checks now back off for a while.
        assert!(offline.check(true).unwrap_err().is_transient());
        assert!(offline.check(true).unwrap_err().is_transient());
        assert!(offline.secs_until_due() > 0);
        assert!(offline.check(false).unwrap_err().is_transient());
        // The network is back and a release is out: a manual check runs at
        // once despite the backoff and finds it.
        make_release(&base.join("releases"), "0.0.2");
        let online = updater(&base, "0.0.1");
        assert!(online.check(false).is_err(), "automatic check still waits");
        assert_eq!(online.check(true).unwrap().unwrap().version, v("0.0.2"));
        let st = Persisted::load(&config(&base).data_dir);
        assert_eq!((st.failures, st.server_wait_until), (0, None));
        let _ = std::fs::remove_dir_all(base);
    }

    /// Answers like a rate-limited GitHub and counts the calls.
    struct RateLimited(std::sync::atomic::AtomicU32);

    impl UpdateSource for RateLimited {
        fn latest(&self) -> Result<Option<Release>, UpdateError> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            Err(UpdateError::Transient {
                message: "GitHub answered HTTP 429".into(),
                retry_after: Some(Duration::from_secs(5 * 3600)),
            })
        }
        fn download(
            &self,
            _: &Release,
            _: &std::path::Path,
        ) -> Result<crate::Downloaded, UpdateError> {
            unreachable!()
        }
    }

    #[test]
    fn backoff_grows_with_jitter_and_honours_retry_after() {
        let m = CHECK_INTERVAL;
        assert_eq!(next_delay(0, None, 0), m);
        assert_eq!(next_delay(1, None, 0), m);
        assert_eq!(next_delay(2, None, 0), m * 2);
        assert_eq!(next_delay(3, None, 0), m * 4);
        assert_eq!(next_delay(30, None, 0), MAX_BACKOFF);
        assert_eq!(
            next_delay(1, Some(Duration::from_secs(7200)), 0),
            Duration::from_secs(7200)
        );
        // Retry-After below the minimum interval does not shorten it.
        assert_eq!(next_delay(1, Some(Duration::from_secs(5)), 0), m);
        let j = next_delay(0, None, 999);
        assert!(j > m && j <= m + m / 10);
    }

    #[test]
    fn rate_limit_is_quiet_and_persisted_across_restarts() {
        let base = tmpdir("ratelimit");
        let calls = std::sync::Arc::new(RateLimited(Default::default()));
        struct Shared(std::sync::Arc<RateLimited>);
        impl UpdateSource for Shared {
            fn latest(&self) -> Result<Option<Release>, UpdateError> {
                self.0.latest()
            }
            fn download(
                &self,
                r: &Release,
                d: &std::path::Path,
            ) -> Result<crate::Downloaded, UpdateError> {
                self.0.download(r, d)
            }
        }
        let mk = || Updater {
            cfg: config(&base),
            source: Box::new(Shared(calls.clone())),
            current: v("0.0.1"),
        };
        let seen = Mutex::new(Vec::new());
        let (tx, rx) = channel();
        drop(tx);
        mk().run(&rx, &|s| seen.lock().unwrap().push(s), &|| false, &|| {});
        // Never shown as a failure: back to the state before the check.
        let seen = seen.into_inner().unwrap();
        assert_eq!(seen, vec![UpdateState::Checking, UpdateState::Idle]);
        let st = Persisted::load(&config(&base).data_dir);
        assert_eq!(st.failures, 1);
        // Retry-After (5 h) wins over the 30 min interval.
        assert!(mk().secs_until_due() >= 5 * 3600);

        // A restart within the window does not check again, nor does a
        // manual check while backing off.
        let (tx, rx) = channel();
        drop(tx);
        mk().run(&rx, &|_| {}, &|| false, &|| {});
        let manual = mk().check(true).unwrap_err();
        assert!(manual.is_transient(), "{manual}");
        assert_eq!(calls.0.load(std::sync::atomic::Ordering::Relaxed), 1);
        let _ = std::fs::remove_dir_all(base);
    }

    /// v0.10.6: a launch checks once even right after a successful check
    /// (a release published since shows at once); automatic checks still
    /// keep the interval.
    #[test]
    fn launch_checks_once_even_within_the_interval() {
        let base = tmpdir("recent");
        let mut u = updater(&base, "0.0.1");
        u.cfg.managed = false;
        make_release(&base.join("releases"), "0.0.2");
        assert!(u.check(false).unwrap().is_some());
        assert!(u.secs_until_due() >= CHECK_INTERVAL.as_secs());
        // Automatic: skipped (transient, quiet). Manual: runs.
        assert!(u.check(false).unwrap_err().is_transient());
        assert!(u.check(true).unwrap().is_some());
        let seen = Mutex::new(Vec::new());
        let (tx, rx) = channel();
        drop(tx);
        u.run(&rx, &|s| seen.lock().unwrap().push(s), &|| false, &|| {});
        assert_eq!(
            seen.into_inner().unwrap(),
            vec![
                UpdateState::Checking,
                UpdateState::Available {
                    version: v("0.0.2")
                }
            ],
            "exactly one launch check"
        );
        let _ = std::fs::remove_dir_all(base);
    }

    /// `latest()` answers from `before` once, then from `after` (a release published while
    /// the app ran). Downloads come from `after`, which holds every release.
    struct Publishing {
        before: LocalDirSource,
        after: LocalDirSource,
        calls: std::sync::atomic::AtomicUsize,
    }

    impl UpdateSource for Publishing {
        fn latest(&self) -> Result<Option<Release>, UpdateError> {
            if self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
                self.before.latest()
            } else {
                self.after.latest()
            }
        }
        fn download(
            &self,
            release: &Release,
            dest: &std::path::Path,
        ) -> Result<crate::Downloaded, UpdateError> {
            self.after.download(release, dest)
        }
    }

    /// Bug (bughunt-1): "Install" applied what had been staged earlier without checking
    /// again, so after a newer release the older staged version went in first and a second
    /// install was needed.
    #[test]
    fn install_rechecks_and_replaces_an_older_staged_version() {
        let base = tmpdir("restage");
        make_release(&base.join("before"), "0.0.2");
        make_release(&base.join("after"), "0.0.2");
        make_release(&base.join("after"), "0.0.3");
        let mut u = Updater {
            cfg: config(&base),
            source: Box::new(Publishing {
                before: LocalDirSource::new(base.join("before")),
                after: LocalDirSource::new(base.join("after")),
                calls: Default::default(),
            }),
            current: v("0.0.1"),
        };
        make_bundle(&u.cfg.install_path, "0.0.1", BUNDLE_ID);
        let seen = Mutex::new(Vec::new());
        let (tx, rx) = channel();
        tx.send(Action::Install).unwrap();
        let exited = std::cell::Cell::new(false);
        u.run(&rx, &|s| seen.lock().unwrap().push(s), &|| false, &|| {
            exited.set(true)
        });
        assert!(exited.get(), "installed and handed over");
        let seen = seen.into_inner().unwrap();
        assert!(
            seen.contains(&UpdateState::Ready {
                version: v("0.0.2")
            }),
            "{seen:?}"
        );
        assert!(
            seen.contains(&UpdateState::Installing {
                version: v("0.0.3")
            }),
            "{seen:?}"
        );
        assert_eq!(
            install::bundle_version(&u.cfg.install_path).unwrap(),
            v("0.0.3")
        );
        let _ = std::fs::remove_dir_all(base);
    }
}
