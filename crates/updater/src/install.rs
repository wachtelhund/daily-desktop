//! Staging and the atomic bundle swap.
//!
//! Layout next to the install (one directory, so every rename stays on one
//! filesystem and is atomic):
//!
//! ```text
//! ~/Applications/Daily.app            the installed version
//! ~/Applications/Daily.app.previous   the version before it (rollback target)
//! ~/Applications/.Daily.app.staged/   a verified, unpacked update waiting for a restart
//! ```
//!
//! Downloads land in `<data dir>/updates/<version>/` and are removed once the
//! archive is unpacked.

use crate::health::{Pending, Persisted, RollbackNote, now_secs};
use crate::{
    BUNDLE_EXE, BUNDLE_ID, Downloaded, HEALTH_GRACE, Release, UpdateError, UpdateSource, Version,
};
use daily_core::{Error, Result, process};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// Where the app is installed and how updates behave.
#[derive(Debug, Clone)]
pub struct Config {
    /// The installed bundle, e.g. `~/Applications/Daily.app`.
    pub install_path: PathBuf,
    /// Data directory (health marker, update state, download cache).
    pub data_dir: PathBuf,
    /// May this process replace `install_path`? True when it runs from that
    /// bundle or `DAILY_INSTALL_PATH` is set; a `cargo run` build only reports
    /// that an update exists.
    pub managed: bool,
    /// Time a new version has to write its health marker.
    pub health_grace: Duration,
    /// Restart into a staged update by itself when the user is idle.
    pub auto_restart: bool,
    /// Minisign public key (base64); when set, signatures are required.
    pub pubkey: Option<String>,
}

/// The bundle that contains `exe` (`X.app/Contents/MacOS/<exe>` → `X.app`).
pub fn bundle_of(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let app = contents.parent()?;
    (macos.file_name()? == "MacOS"
        && contents.file_name()? == "Contents"
        && app.extension()? == "app")
        .then(|| app.to_path_buf())
}

impl Config {
    /// Resolve from the environment:
    /// - install path: `DAILY_INSTALL_PATH`, else the bundle this binary runs
    ///   from, else `~/Applications/Daily.app`;
    /// - `DAILY_HEALTH_GRACE_SECS` (default 20), `DAILY_UPDATE_AUTO_RESTART=1`;
    /// - public key: `DAILY_UPDATE_PUBKEY` at build time (never at run time,
    ///   so an environment variable cannot weaken verification).
    pub fn from_env(data_dir: PathBuf) -> Self {
        let own_bundle = std::env::current_exe()
            .ok()
            .and_then(|e| bundle_of(&e.canonicalize().unwrap_or(e)));
        let (install_path, managed) = match std::env::var_os("DAILY_INSTALL_PATH") {
            Some(p) => (PathBuf::from(p), true),
            None => match own_bundle {
                Some(b) => (b, true),
                None => (default_install_path(), false),
            },
        };
        let health_grace = std::env::var("DAILY_HEALTH_GRACE_SECS")
            .ok()
            .and_then(|s| s.parse().ok())
            .map_or(HEALTH_GRACE, Duration::from_secs);
        Self {
            install_path,
            data_dir,
            managed,
            health_grace,
            auto_restart: std::env::var("DAILY_UPDATE_AUTO_RESTART").is_ok_and(|v| v == "1"),
            pubkey: crate::BUILTIN_PUBKEY.map(str::to_owned),
        }
    }

    fn sibling(&self, name: String) -> PathBuf {
        self.install_path.with_file_name(name)
    }
    fn app_name(&self) -> String {
        self.install_path
            .file_name()
            .map_or_else(|| "Daily.app".into(), |n| n.to_string_lossy().into_owned())
    }
    pub fn previous_path(&self) -> PathBuf {
        self.sibling(format!("{}.previous", self.app_name()))
    }
    pub fn staged_root(&self) -> PathBuf {
        self.sibling(format!(".{}.staged", self.app_name()))
    }
    fn scratch_path(&self, what: &str) -> PathBuf {
        self.sibling(format!(".{}.{what}", self.app_name()))
    }
    pub fn downloads_dir(&self, v: &Version) -> PathBuf {
        self.data_dir.join("updates").join(v.to_string())
    }
}

pub fn default_install_path() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Applications/Daily.app")
}

/// A verified update, unpacked next to the install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Staged {
    pub version: Version,
    /// The unpacked `Daily.app` inside [`Config::staged_root`].
    pub app: PathBuf,
}

/// Read one key from a bundle's `Contents/Info.plist`.
pub fn bundle_info(app: &Path, key: &str) -> Result<String> {
    let mut c = Command::new("/usr/bin/plutil");
    c.args(["-extract", key, "raw", "-o", "-"])
        .arg(app.join("Contents/Info.plist"));
    let out = process::run(c, None, Duration::from_secs(10))?;
    Ok(String::from_utf8_lossy(&out).trim().to_owned())
}

/// The version of an installed or staged bundle.
pub fn bundle_version(app: &Path) -> Result<Version> {
    bundle_info(app, "CFBundleShortVersionString")?.parse()
}

pub fn bundle_exe(app: &Path) -> PathBuf {
    app.join("Contents/MacOS").join(BUNDLE_EXE)
}

fn remove_dir_if_exists(p: &Path) -> Result<()> {
    match std::fs::remove_dir_all(p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Download, verify and unpack `release` next to the install.
/// Nothing in the install changes; on any error the staging area is cleaned.
pub fn stage(
    cfg: &Config,
    source: &dyn UpdateSource,
    release: &Release,
) -> Result<Staged, UpdateError> {
    let dl = cfg.downloads_dir(&release.version);
    remove_dir_if_exists(&dl)?;
    let result = (|| {
        let d: Downloaded = source.download(release, &dl)?;
        crate::verify(&d, cfg.pubkey.as_deref())?;
        Ok(unpack(cfg, &d.archive, &release.version)?)
    })();
    let _ = remove_dir_if_exists(&dl);
    if result.is_err() {
        let _ = remove_dir_if_exists(&cfg.staged_root());
    }
    result
}

/// Unpack a verified archive into the staging root and check the bundle.
pub fn unpack(cfg: &Config, archive: &Path, version: &Version) -> Result<Staged> {
    let root = cfg.staged_root();
    remove_dir_if_exists(&root)?;
    if let Some(parent) = root.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::create_dir_all(&root)?;
    // `ditto` keeps bundle metadata and the code signature intact.
    let mut c = Command::new("/usr/bin/ditto");
    c.args(["-x", "-k"]).arg(archive).arg(&root);
    process::run(c, None, Duration::from_secs(300))?;

    let mut apps = std::fs::read_dir(&root)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "app"));
    let app = match (apps.next(), apps.next()) {
        (Some(a), None) => a,
        _ => return Err(Error::Parse("archive must hold exactly one .app".into())),
    };
    // Reject symlinked bundles or executables (could point anywhere).
    let meta = std::fs::symlink_metadata(&app)?;
    let exe_meta = std::fs::symlink_metadata(bundle_exe(&app))
        .map_err(|_| Error::Parse("bundle has no executable".into()))?;
    if !meta.is_dir() || !exe_meta.is_file() {
        return Err(Error::Parse("bundle layout is invalid".into()));
    }
    let id = bundle_info(&app, "CFBundleIdentifier")?;
    if id != BUNDLE_ID {
        return Err(Error::Parse(format!("unexpected bundle id {id}")));
    }
    let v = bundle_version(&app)?;
    if v != *version {
        return Err(Error::Parse(format!(
            "bundle version {v} does not match release {version}"
        )));
    }
    Ok(Staged {
        version: version.clone(),
        app,
    })
}

/// Swap a staged bundle in: `Daily.app` → `Daily.app.previous`,
/// staged → `Daily.app`. Both are renames within one directory. If the second
/// rename fails the first is undone. Records the install as pending until the
/// new version reports healthy.
pub fn swap(cfg: &Config, staged: &Staged, current: &Version) -> Result<()> {
    let install = &cfg.install_path;
    let prev = cfg.previous_path();
    if let Some(parent) = install.parent() {
        std::fs::create_dir_all(parent)?;
    }
    // The installed version may differ from the running one (e.g. the CLI).
    let installed = bundle_version(install).ok();
    if installed.as_ref() == Some(&staged.version) {
        let _ = remove_dir_if_exists(&cfg.staged_root());
        return Err(Error::Command(format!(
            "{} is already installed",
            staged.version
        )));
    }
    if prev.exists() {
        let trash = cfg.scratch_path("trash");
        remove_dir_if_exists(&trash)?;
        std::fs::rename(&prev, &trash)?;
        remove_dir_if_exists(&trash)?;
    }
    let had_install = install.exists();
    if had_install {
        std::fs::rename(install, &prev)?;
    }
    if let Err(e) = std::fs::rename(&staged.app, install) {
        if had_install {
            let _ = std::fs::rename(&prev, install);
        }
        return Err(e.into());
    }
    let _ = remove_dir_if_exists(&cfg.staged_root());

    let mut state = Persisted::load(&cfg.data_dir);
    state.pending = Some(Pending {
        version: staged.version.clone(),
        previous: had_install.then(|| installed.unwrap_or_else(|| current.clone())),
        launches: 0,
        installed_at: now_secs(),
    });
    state.save(&cfg.data_dir)?;
    Ok(())
}

/// Swap `Daily.app` and `Daily.app.previous` back. Returns `(from, to)`.
/// The version rolled back from is kept as the new `.previous` and is
/// skipped by later checks (newer releases are still offered).
pub fn rollback(cfg: &Config, reason: &str) -> Result<(Option<Version>, Version)> {
    let install = &cfg.install_path;
    let prev = cfg.previous_path();
    if !prev.exists() {
        return Err(Error::Command("no previous version to roll back to".into()));
    }
    let to = bundle_version(&prev)?;
    let from = bundle_version(install).ok();
    let tmp = cfg.scratch_path("rollback");
    remove_dir_if_exists(&tmp)?;
    let had_install = install.exists();
    if had_install {
        std::fs::rename(install, &tmp)?;
    }
    if let Err(e) = std::fs::rename(&prev, install) {
        if had_install {
            let _ = std::fs::rename(&tmp, install);
        }
        return Err(e.into());
    }
    if had_install {
        std::fs::rename(&tmp, &prev)?;
    }

    let mut state = Persisted::load(&cfg.data_dir);
    state.pending = None;
    state.skip_version = from.clone();
    state.last_rollback = Some(RollbackNote {
        from: from.clone(),
        to: to.clone(),
        at: now_secs(),
        reason: reason.to_owned(),
    });
    state.save(&cfg.data_dir)?;
    Ok((from, to))
}

#[cfg(test)]
pub(crate) mod testutil {
    //! Fabricated bundles and release directories (no real data, no network).
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    pub fn tmpdir(tag: &str) -> PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let d = std::env::temp_dir().join(format!(
            "daily-upd-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// A minimal `Daily.app` whose executable is a shell script.
    pub fn make_bundle(app: &Path, version: &str, id: &str) {
        let macos = app.join("Contents/MacOS");
        std::fs::create_dir_all(&macos).unwrap();
        std::fs::write(
            app.join("Contents/Info.plist"),
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>{id}</string>
<key>CFBundleShortVersionString</key><string>{version}</string>
<key>CFBundleExecutable</key><string>daily</string>
</dict></plist>
"#
            ),
        )
        .unwrap();
        let exe = macos.join("daily");
        std::fs::write(&exe, format!("#!/bin/sh\necho {version}\n")).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// `<root>/v<ver>/Daily-<ver>-aarch64.zip` + `.sha256`, like release.sh.
    pub fn make_release(root: &Path, version: &str) -> PathBuf {
        make_release_with_id(root, version, BUNDLE_ID)
    }

    pub fn make_release_with_id(root: &Path, version: &str, id: &str) -> PathBuf {
        let build = root.join(format!(".build-{version}"));
        let app = build.join("Daily.app");
        make_bundle(&app, version, id);
        let dir = root.join(format!("v{version}"));
        std::fs::create_dir_all(&dir).unwrap();
        let zip = dir.join(format!("Daily-{version}-aarch64.zip"));
        let st = Command::new("/usr/bin/ditto")
            .args(["-c", "-k", "--keepParent"])
            .arg(&app)
            .arg(&zip)
            .status()
            .unwrap();
        assert!(st.success());
        let out = Command::new("/usr/bin/shasum")
            .args(["-a", "256"])
            .arg(&zip)
            .output()
            .unwrap();
        let hex = String::from_utf8_lossy(&out.stdout)
            .split_whitespace()
            .next()
            .unwrap()
            .to_owned();
        std::fs::write(
            dir.join(format!("Daily-{version}-aarch64.zip.sha256")),
            format!("{hex}  Daily-{version}-aarch64.zip\n"),
        )
        .unwrap();
        let _ = std::fs::remove_dir_all(&build);
        zip
    }

    pub fn config(base: &Path) -> Config {
        Config {
            install_path: base.join("Applications/Daily.app"),
            data_dir: base.join("data"),
            managed: true,
            health_grace: Duration::from_millis(400),
            auto_restart: false,
            pubkey: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testutil::*;
    use super::*;
    use crate::LocalDirSource;

    fn v(s: &str) -> Version {
        s.parse().unwrap()
    }

    #[test]
    fn finds_own_bundle() {
        assert_eq!(
            bundle_of(Path::new("/x/Daily.app/Contents/MacOS/daily")),
            Some(PathBuf::from("/x/Daily.app"))
        );
        assert_eq!(bundle_of(Path::new("/x/target/release/daily")), None);
    }

    #[test]
    fn stage_and_swap_then_rollback() {
        let base = tmpdir("swap");
        let cfg = config(&base);
        make_bundle(&cfg.install_path, "0.0.1", BUNDLE_ID);
        let src = LocalDirSource::new(base.join("releases"));
        make_release(&src.root, "0.0.2");

        let rel = crate::check(&src, &v("0.0.1")).unwrap().unwrap();
        let staged = stage(&cfg, &src, &rel).unwrap();
        assert_eq!(staged.version, v("0.0.2"));
        // Staging touches nothing in the install, and the download cache is gone.
        assert_eq!(bundle_version(&cfg.install_path).unwrap(), v("0.0.1"));
        assert!(!cfg.downloads_dir(&v("0.0.2")).exists());

        swap(&cfg, &staged, &v("0.0.1")).unwrap();
        assert_eq!(bundle_version(&cfg.install_path).unwrap(), v("0.0.2"));
        // A second swap of the same version is refused and keeps .previous.
        let again = stage(&cfg, &src, &rel).unwrap();
        assert!(swap(&cfg, &again, &v("0.0.1")).is_err());
        assert!(!cfg.staged_root().exists());
        assert_eq!(bundle_version(&cfg.previous_path()).unwrap(), v("0.0.1"));
        assert!(!cfg.staged_root().exists());
        let st = Persisted::load(&cfg.data_dir);
        let p = st.pending.unwrap();
        assert_eq!((p.version, p.previous), (v("0.0.2"), Some(v("0.0.1"))));

        let (from, to) = rollback(&cfg, "manual").unwrap();
        assert_eq!((from, to), (Some(v("0.0.2")), v("0.0.1")));
        assert_eq!(bundle_version(&cfg.install_path).unwrap(), v("0.0.1"));
        // The version rolled back from is kept and skipped.
        assert_eq!(bundle_version(&cfg.previous_path()).unwrap(), v("0.0.2"));
        let st = Persisted::load(&cfg.data_dir);
        assert!(st.pending.is_none());
        assert_eq!(st.skip_version, Some(v("0.0.2")));
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn checksum_failure_leaves_install_untouched() {
        let base = tmpdir("sum");
        let cfg = config(&base);
        make_bundle(&cfg.install_path, "0.0.1", BUNDLE_ID);
        let src = LocalDirSource::new(base.join("releases"));
        let zip = make_release(&src.root, "0.0.2");
        // Corrupt the archive after its checksum was written.
        let mut bytes = std::fs::read(&zip).unwrap();
        let n = bytes.len() / 2;
        bytes[n] ^= 0xff;
        std::fs::write(&zip, bytes).unwrap();

        let rel = crate::check(&src, &v("0.0.1")).unwrap().unwrap();
        let err = stage(&cfg, &src, &rel).unwrap_err();
        assert!(err.to_string().contains("SHA256 mismatch"), "{err}");
        assert_eq!(bundle_version(&cfg.install_path).unwrap(), v("0.0.1"));
        assert!(!cfg.staged_root().exists());
        assert!(!cfg.previous_path().exists());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn rejects_foreign_or_mislabelled_bundles() {
        let base = tmpdir("id");
        let cfg = config(&base);
        let src = LocalDirSource::new(base.join("releases"));
        make_release_with_id(&src.root, "0.0.2", "com.example.other");
        let rel = src.latest().unwrap().unwrap();
        let err = stage(&cfg, &src, &rel).unwrap_err();
        assert!(err.to_string().contains("bundle id"), "{err}");

        // A v0.0.3 directory whose bundle says 0.0.2.
        let zip = make_release(&src.root, "0.0.2");
        let d3 = src.root.join("v0.0.3");
        std::fs::create_dir_all(&d3).unwrap();
        std::fs::copy(&zip, d3.join("Daily-0.0.3-aarch64.zip")).unwrap();
        std::fs::copy(
            zip.with_extension("zip.sha256"),
            d3.join("Daily-0.0.3-aarch64.zip.sha256"),
        )
        .unwrap();
        let rel = src.latest().unwrap().unwrap();
        assert_eq!(rel.version, v("0.0.3"));
        let err = stage(&cfg, &src, &rel).unwrap_err();
        assert!(err.to_string().contains("does not match"), "{err}");
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn required_signature_must_be_present() {
        let base = tmpdir("sig");
        let mut cfg = config(&base);
        // Any well-formed key: the release has no .minisig at all.
        cfg.pubkey = Some("RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3".into());
        let src = LocalDirSource::new(base.join("releases"));
        make_release(&src.root, "0.0.2");
        let rel = src.latest().unwrap().unwrap();
        let err = stage(&cfg, &src, &rel).unwrap_err();
        assert!(err.to_string().contains("not signed"), "{err}");
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn rollback_without_previous_fails() {
        let base = tmpdir("noprev");
        let cfg = config(&base);
        make_bundle(&cfg.install_path, "0.0.1", BUNDLE_ID);
        assert!(rollback(&cfg, "manual").is_err());
        assert_eq!(bundle_version(&cfg.install_path).unwrap(), v("0.0.1"));
        let _ = std::fs::remove_dir_all(base);
    }
}
