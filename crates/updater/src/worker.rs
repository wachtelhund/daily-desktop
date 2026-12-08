//! The update loop the app runs on its `daily-update` thread, plus the
//! one-shot operations the `daily update …` CLI uses when no app is running.

use crate::health::{self, Persisted};
use crate::install::{self, Config, Staged};
use crate::{
    CHECK_INTERVAL, GithubReleases, LocalDirSource, Release, UpdateSource, UpdateState, Version,
};
use daily_core::Result;
use serde_json::json;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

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

pub struct Updater {
    pub cfg: Config,
    pub source: Box<dyn UpdateSource>,
    pub current: Version,
}

impl Updater {
    /// `DAILY_UPDATE_DIR=<dir>` swaps GitHub for a local release directory
    /// (e2e); otherwise the public GitHub Releases API.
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

    /// A newer release, unless it is the version that was rolled back.
    pub fn check(&self) -> Result<Option<Release>> {
        let skip = Persisted::load(&self.cfg.data_dir).skip_version;
        Ok(crate::check(self.source.as_ref(), &self.current)?
            .filter(|r| skip.as_ref() != Some(&r.version)))
    }

    pub fn stage(&self, release: &Release) -> Result<Staged> {
        install::stage(&self.cfg, self.source.as_ref(), release)
    }

    /// CLI install with no app running: check, stage and swap. No relaunch;
    /// the next launch is guarded by the crash-loop check.
    pub fn install_now(&self) -> Result<Option<Version>> {
        self.require_managed()?;
        let Some(rel) = self.check()? else {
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
            "auto_restart": self.cfg.auto_restart,
            "signed_updates_required": self.cfg.pubkey.is_some(),
        })
    }

    /// Check; if newer and this build can update itself, download + verify +
    /// stage it right away so a restart is instant.
    fn refresh(&self, staged: &mut Option<Staged>, emit: &dyn Fn(UpdateState)) {
        emit(UpdateState::Checking);
        let rel = match self.check() {
            Ok(Some(r)) => r,
            Ok(None) => {
                *staged = None;
                return emit(UpdateState::UpToDate {
                    checked: chrono::Utc::now().to_rfc3339(),
                });
            }
            Err(e) => {
                return emit(UpdateState::Failed {
                    message: e.to_string(),
                });
            }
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
            Err(e) => emit(UpdateState::Failed {
                message: e.to_string(),
            }),
        }
    }

    /// Swap the staged bundle in and hand over to the watchdog.
    fn apply(&self, staged: &Staged) -> Result<()> {
        install::swap(&self.cfg, staged, &self.current)?;
        if health::spawn_watchdog(&self.cfg, &staged.version).is_err() {
            // No previous bundle to watch from: start the new one directly.
            health::launch(&self.cfg.install_path)?;
        }
        Ok(())
    }

    /// The app's background loop. Call after the first frame is up.
    /// `exit` is called after a relaunch was started and must end the process.
    pub fn run(
        &self,
        rx: &Receiver<Action>,
        emit: &dyn Fn(UpdateState),
        idle: &dyn Fn() -> bool,
        exit: &dyn Fn(),
    ) {
        let _ = health::mark_healthy(&self.cfg, &self.current);
        let mut staged: Option<Staged> = None;
        let mut next = Some(Action::Check);
        let mut last_check = Instant::now();
        loop {
            match next.take() {
                Some(Action::Check) => {
                    last_check = Instant::now();
                    self.refresh(&mut staged, emit);
                }
                Some(Action::Install) => {
                    if !self.cfg.managed {
                        emit(UpdateState::Failed {
                            message: "this build is not an installed Daily.app".into(),
                        });
                    } else {
                        if staged.is_none() {
                            last_check = Instant::now();
                            self.refresh(&mut staged, emit);
                        }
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
                Some(Action::Rollback) => match self.rollback() {
                    Ok((from, to)) => {
                        emit(UpdateState::RolledBack {
                            from: from.unwrap_or_else(|| self.current.clone()),
                            to,
                        });
                        if self.cfg.managed && health::launch(&self.cfg.install_path).is_ok() {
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
            let wait = if auto { IDLE_POLL } else { CHECK_INTERVAL };
            next = match rx.recv_timeout(wait) {
                Ok(a) => Some(a),
                Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) if auto && idle() => Some(Action::Install),
                Err(RecvTimeoutError::Timeout) if last_check.elapsed() >= CHECK_INTERVAL => {
                    Some(Action::Check)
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
        let u = updater(&base, "0.0.1");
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
        assert!(u.check().unwrap().is_none());
        make_release(&base.join("releases"), "0.0.3");
        assert_eq!(u.check().unwrap().unwrap().version, v("0.0.3"));
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn up_to_date_when_no_newer_release() {
        let base = tmpdir("uptodate");
        let u = updater(&base, "0.0.2");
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
}
