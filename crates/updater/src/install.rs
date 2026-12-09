//! Staging and the atomic bundle swap.
//!
//! Layout next to the install (one directory, so every rename stays on one
//! filesystem and is atomic):
//!
//! ```text
//! ~/Applications/Nod.app            the installed version
//! ~/Applications/Nod.app.previous   the version before it (rollback target)
//! ~/Applications/.Nod.app.staged/   a verified, unpacked update waiting for a restart
//! ~/Applications/Daily.app          (after the rename) a symlink to Nod.app, so
//!                                   Daily.app/Contents/MacOS/daily keeps working
//! ```
//!
//! Rename (v0.5.0, Daily → Nod): a staged `Nod.app` whose install target is
//! `Daily.app` lands as `Nod.app` next to it, the old bundle becomes
//! `Nod.app.previous` and `Daily.app` becomes a symlink ([`swap`]). The 0.4.x
//! updater cannot do that (it renames the staged bundle to `Daily.app`), so a
//! healthy Nod running from a real `Daily.app` moves itself
//! ([`migrate_legacy_install`]).
//!
//! Downloads land in `<data dir>/updates/<version>/` and are removed once the
//! archive is unpacked.

use crate::health::{Pending, Persisted, RollbackNote, now_secs};
use crate::{
    ACCEPTED_BUNDLE_IDS, APP_NAME, BUNDLE_EXE, Downloaded, HEALTH_GRACE, LEGACY_APP_NAME,
    LEGACY_BUNDLE_EXE, Release, UpdateError, UpdateSource, Version,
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
    ///   from, else `~/Applications/Nod.app`; a symlink (e.g. `Daily.app` after
    ///   the rename) resolves to its target;
    /// - `DAILY_HEALTH_GRACE_SECS` (default 20), `DAILY_UPDATE_AUTO_RESTART=1`;
    /// - public key: `DAILY_UPDATE_PUBKEY` at build time (never at run time,
    ///   so an environment variable cannot weaken verification).
    pub fn from_env(data_dir: PathBuf) -> Self {
        let own_bundle = std::env::current_exe()
            .ok()
            .and_then(|e| bundle_of(&e.canonicalize().unwrap_or(e)));
        let (install_path, managed) = match std::env::var_os("DAILY_INSTALL_PATH") {
            Some(p) => (resolve_symlink(PathBuf::from(p)), true),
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

    /// The same settings for another install path.
    pub fn retarget(&self, install_path: PathBuf) -> Self {
        Self {
            install_path,
            ..self.clone()
        }
    }

    fn sibling(&self, name: String) -> PathBuf {
        self.install_path.with_file_name(name)
    }
    fn app_name(&self) -> String {
        self.install_path
            .file_name()
            .map_or_else(|| APP_NAME.into(), |n| n.to_string_lossy().into_owned())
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
        .join("Applications")
        .join(APP_NAME)
}

/// A symlinked install path (`Daily.app` → `Nod.app`) means its target.
fn resolve_symlink(p: PathBuf) -> PathBuf {
    match std::fs::symlink_metadata(&p) {
        Ok(m) if m.file_type().is_symlink() => std::fs::canonicalize(&p).unwrap_or(p),
        _ => p,
    }
}

/// A verified update, unpacked next to the install.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Staged {
    pub version: Version,
    /// The unpacked `Nod.app` inside [`Config::staged_root`].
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

/// The bundle's executable: `nod`, or `daily` in a pre-rename bundle.
pub fn bundle_exe(app: &Path) -> PathBuf {
    let dir = app.join("Contents/MacOS");
    let nod = dir.join(BUNDLE_EXE);
    if nod.exists() {
        return nod;
    }
    let legacy = dir.join(LEGACY_BUNDLE_EXE);
    if legacy.exists() { legacy } else { nod }
}

/// The Team ID a bundle is signed with, from `codesign -dv`. `None` for ad-hoc or unsigned
/// bundles (and when `codesign` cannot read it).
pub fn team_id(app: &Path) -> Option<String> {
    let mut c = Command::new("/usr/bin/codesign");
    c.args(["-dv", "--verbose=2"]).arg(app);
    // `codesign -d` writes its report to stderr.
    let out = c
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .output()
        .ok()?;
    parse_team_id(&String::from_utf8_lossy(&out.stderr))
}

/// `TeamIdentifier=ABCDE12345` from `codesign -dv` output; "not set" (ad-hoc) gives `None`.
pub fn parse_team_id(codesign_dv: &str) -> Option<String> {
    codesign_dv
        .lines()
        .find_map(|l| l.strip_prefix("TeamIdentifier="))
        .map(str::trim)
        .filter(|t| {
            t.len() == 10
                && t.chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
        })
        .map(str::to_owned)
}

/// The code requirement an update must meet when the installed app is signed by `team`:
/// an Apple-issued Developer ID certificate of the same team.
pub fn team_requirement(team: &str) -> String {
    format!(
        "anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists \
         and certificate leaf[field.1.2.840.113635.100.6.1.13] exists \
         and certificate leaf[subject.OU] = \"{team}\""
    )
}

/// v0.7.1: once the installed app is signed with a Developer ID, an update must carry a valid
/// signature (`codesign --verify --strict --deep`) from the same team. An ad-hoc install
/// (0.7.0 and earlier, local builds) accepts any bundle that passed the other checks.
pub fn check_signature(installed: &Path, staged: &Path) -> Result<()> {
    let Some(team) = team_id(installed) else {
        return Ok(());
    };
    check_signature_for_team(&team, staged)
}

pub fn check_signature_for_team(team: &str, staged: &Path) -> Result<()> {
    let mut c = Command::new("/usr/bin/codesign");
    c.args(["--verify", "--strict", "--deep", "-R"])
        .arg(format!("={}", team_requirement(team)))
        .arg(staged);
    process::run(c, None, Duration::from_secs(60))
        .map(|_| ())
        .map_err(|_| {
            Error::Parse(format!(
                "the update is not signed by this app's developer (team {team}); refusing it"
            ))
        })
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
        let staged = unpack(cfg, &d.archive, &release.version)?;
        if cfg.managed {
            check_signature(&cfg.install_path, &staged.app)?;
        }
        Ok(staged)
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
    if !ACCEPTED_BUNDLE_IDS.contains(&id.as_str()) {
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

/// Swap a staged bundle in: `Nod.app` → `Nod.app.previous`, staged →
/// `Nod.app`. Both are renames within one directory. If the second rename
/// fails the first is undone. Records the install as pending until the new
/// version reports healthy. Returns the install path, which differs from
/// `cfg.install_path` for the rename: `Daily.app` + staged `Nod.app` installs
/// `Nod.app` (old bundle → `Nod.app.previous`) and leaves `Daily.app` as a
/// symlink to it.
pub fn swap(cfg: &Config, staged: &Staged, current: &Version) -> Result<PathBuf> {
    let install = &cfg.install_path;
    let target = match staged.app.file_name() {
        Some(n) if Some(n) != install.file_name() => install.with_file_name(n),
        _ => install.clone(),
    };
    let renamed = target != *install;
    let tcfg = cfg.retarget(target.clone());
    let prev = tcfg.previous_path();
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
    let discard = |p: &Path, tag: &str| -> Result<()> {
        if std::fs::symlink_metadata(p).is_ok() {
            let trash = tcfg.scratch_path(tag);
            remove_dir_if_exists(&trash)?;
            std::fs::rename(p, &trash)?;
            remove_dir_if_exists(&trash)?;
        }
        Ok(())
    };
    discard(&prev, "trash")?;
    if renamed {
        // A stray Nod.app next to the Daily.app being updated is stale.
        discard(&target, "trash")?;
    }
    let had_install = install.exists();
    if had_install {
        std::fs::rename(install, &prev)?;
    }
    if let Err(e) = std::fs::rename(&staged.app, &target) {
        if had_install {
            let _ = std::fs::rename(&prev, install);
        }
        return Err(e.into());
    }
    if renamed {
        // Daily.app/Contents/MacOS/daily keeps working through the link.
        let _ = std::os::unix::fs::symlink(staged.app.file_name().unwrap_or_default(), install);
        // The pre-rename rollback target is two versions old now.
        let _ = remove_dir_if_exists(&cfg.previous_path());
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
    Ok(target)
}

/// After the 0.4.x updater installed Nod into `Daily.app`: once Nod is
/// healthy, move the real bundle to `Nod.app`, `Daily.app.previous` to
/// `Nod.app.previous`, and leave `Daily.app` as a symlink to `Nod.app`.
/// Returns the new config, or `None` when there is nothing to do (already
/// migrated, not a Nod bundle, or `Nod.app` exists: never clobbered).
pub fn migrate_legacy_install(cfg: &Config) -> Result<Option<Config>> {
    let install = &cfg.install_path;
    if install.file_name() != Some(std::ffi::OsStr::new(LEGACY_APP_NAME)) {
        return Ok(None);
    }
    let Ok(meta) = std::fs::symlink_metadata(install) else {
        return Ok(None);
    };
    if !meta.is_dir() || bundle_info(install, "CFBundleExecutable")? != BUNDLE_EXE {
        return Ok(None);
    }
    let target = install.with_file_name(APP_NAME);
    if std::fs::symlink_metadata(&target).is_ok() {
        return Ok(None);
    }
    std::fs::rename(install, &target)?;
    if let Err(e) = std::os::unix::fs::symlink(APP_NAME, install) {
        // Keep the old path working at any cost: undo.
        let _ = std::fs::rename(&target, install);
        return Err(e.into());
    }
    let new = cfg.retarget(target);
    let (old_prev, new_prev) = (cfg.previous_path(), new.previous_path());
    if old_prev.exists() && std::fs::symlink_metadata(&new_prev).is_err() {
        std::fs::rename(old_prev, new_prev)?;
    }
    Ok(Some(new))
}

/// Swap `Nod.app` and `Nod.app.previous` back. Returns `(from, to)`.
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

    /// What a fabricated bundle looks like.
    #[derive(Clone, Copy)]
    pub enum Kind {
        /// Nod (v0.5.0+): exe `nod` plus a `daily` copy (as bundle.sh).
        Nod,
        /// Pre-rename Daily (0.4.x): exe `daily` only.
        Legacy,
    }

    /// A minimal Nod bundle whose executable is a shell script.
    pub fn make_bundle(app: &Path, version: &str, id: &str) {
        make_bundle_kind(app, version, id, Kind::Nod)
    }

    pub fn make_bundle_kind(app: &Path, version: &str, id: &str, kind: Kind) {
        let macos = app.join("Contents/MacOS");
        std::fs::create_dir_all(&macos).unwrap();
        let exe_name = match kind {
            Kind::Nod => BUNDLE_EXE,
            Kind::Legacy => LEGACY_BUNDLE_EXE,
        };
        std::fs::write(
            app.join("Contents/Info.plist"),
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>{id}</string>
<key>CFBundleShortVersionString</key><string>{version}</string>
<key>CFBundleExecutable</key><string>{exe_name}</string>
</dict></plist>
"#
            ),
        )
        .unwrap();
        let exe = macos.join(exe_name);
        std::fs::write(&exe, format!("#!/bin/sh\necho {version}\n")).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        if let Kind::Nod = kind {
            std::fs::copy(&exe, macos.join(LEGACY_BUNDLE_EXE)).unwrap();
        }
    }

    /// `<root>/v<ver>/Nod-<ver>-aarch64.zip` + `.sha256`, like release.sh.
    pub fn make_release(root: &Path, version: &str) -> PathBuf {
        make_release_with_id(root, version, crate::BUNDLE_ID)
    }

    pub fn make_release_with_id(root: &Path, version: &str, id: &str) -> PathBuf {
        make_release_as(root, version, id, &format!("Nod-{version}-aarch64.zip"))
    }

    /// Zip a Nod.app with bundle id `id` as `<root>/v<ver>/<zip_name>`.
    pub fn make_release_as(root: &Path, version: &str, id: &str, zip_name: &str) -> PathBuf {
        let build = root.join(format!(".build-{version}-{zip_name}"));
        let app = build.join(APP_NAME);
        make_bundle(&app, version, id);
        let dir = root.join(format!("v{version}"));
        std::fs::create_dir_all(&dir).unwrap();
        let zip = dir.join(zip_name);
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
            dir.join(format!("{zip_name}.sha256")),
            format!("{hex}  {zip_name}\n"),
        )
        .unwrap();
        let _ = std::fs::remove_dir_all(&build);
        zip
    }

    pub fn config(base: &Path) -> Config {
        Config {
            install_path: base.join("Applications").join(APP_NAME),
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
        make_bundle(&cfg.install_path, "0.0.1", crate::BUNDLE_ID);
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
        make_bundle(&cfg.install_path, "0.0.1", crate::BUNDLE_ID);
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
        make_bundle(&cfg.install_path, "0.0.1", crate::BUNDLE_ID);
        assert!(rollback(&cfg, "manual").is_err());
        assert_eq!(bundle_version(&cfg.install_path).unwrap(), v("0.0.1"));
        let _ = std::fs::remove_dir_all(base);
    }

    /// Daily.app (0.4.x) + staged Nod.app → Nod.app, Daily.app symlink.
    #[test]
    fn rename_swap_from_daily_app() {
        let base = tmpdir("rename");
        let mut cfg = config(&base);
        cfg.install_path = base.join("Applications").join(LEGACY_APP_NAME);
        make_bundle_kind(
            &cfg.install_path,
            "0.4.1",
            crate::LEGACY_BUNDLE_ID,
            Kind::Legacy,
        );
        // A leftover rollback target from 0.4.x.
        make_bundle_kind(
            &cfg.previous_path(),
            "0.4.0",
            crate::LEGACY_BUNDLE_ID,
            Kind::Legacy,
        );
        let src = LocalDirSource::new(base.join("releases"));
        make_release(&src.root, "0.5.0");
        let rel = src.latest().unwrap().unwrap();
        let staged = stage(&cfg, &src, &rel).unwrap();
        let installed = swap(&cfg, &staged, &v("0.4.1")).unwrap();

        let nod = base.join("Applications").join(APP_NAME);
        assert_eq!(installed, nod);
        assert_eq!(bundle_version(&nod).unwrap(), v("0.5.0"));
        let link = std::fs::read_link(&cfg.install_path).unwrap();
        assert_eq!(link, Path::new(APP_NAME));
        // The old path and the old executable name keep working.
        let out = Command::new(cfg.install_path.join("Contents/MacOS/daily"))
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "0.5.0");
        let ncfg = cfg.retarget(nod.clone());
        assert_eq!(bundle_version(&ncfg.previous_path()).unwrap(), v("0.4.1"));
        assert!(!cfg.previous_path().exists());
        // A config built from the symlink resolves to Nod.app.
        assert_eq!(
            resolve_symlink(cfg.install_path.clone()),
            nod.canonicalize().unwrap()
        );

        // Rollback restores 0.4.1 behind both paths.
        let (from, to) = rollback(&ncfg, "manual").unwrap();
        assert_eq!((from, to), (Some(v("0.5.0")), v("0.4.1")));
        assert_eq!(bundle_version(&cfg.install_path).unwrap(), v("0.4.1"));
        assert_eq!(
            bundle_exe(&cfg.install_path),
            cfg.install_path.join("Contents/MacOS/daily")
        );
        let _ = std::fs::remove_dir_all(base);
    }

    /// What the 0.4.x updater leaves (Nod content in a real Daily.app) is
    /// moved to Nod.app once; a second run does nothing.
    #[test]
    fn migrates_nod_content_out_of_daily_app() {
        let base = tmpdir("migrate");
        let mut cfg = config(&base);
        cfg.install_path = base.join("Applications").join(LEGACY_APP_NAME);
        make_bundle(&cfg.install_path, "0.5.0", crate::LEGACY_BUNDLE_ID);
        make_bundle_kind(
            &cfg.previous_path(),
            "0.4.1",
            crate::LEGACY_BUNDLE_ID,
            Kind::Legacy,
        );

        let new = migrate_legacy_install(&cfg).unwrap().unwrap();
        let nod = base.join("Applications").join(APP_NAME);
        assert_eq!(new.install_path, nod);
        assert_eq!(bundle_version(&nod).unwrap(), v("0.5.0"));
        assert!(
            std::fs::symlink_metadata(&cfg.install_path)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(bundle_version(&new.previous_path()).unwrap(), v("0.4.1"));
        assert!(!cfg.previous_path().exists());
        assert!(migrate_legacy_install(&cfg).unwrap().is_none());
        assert!(migrate_legacy_install(&new).unwrap().is_none());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn migration_leaves_legacy_content_and_existing_nod_alone() {
        let base = tmpdir("nomigrate");
        let mut cfg = config(&base);
        cfg.install_path = base.join("Applications").join(LEGACY_APP_NAME);
        // Still Daily 0.4.x content (e.g. after a rollback): untouched.
        make_bundle_kind(
            &cfg.install_path,
            "0.4.1",
            crate::LEGACY_BUNDLE_ID,
            Kind::Legacy,
        );
        assert!(migrate_legacy_install(&cfg).unwrap().is_none());
        // Nod content, but a Nod.app already exists: never clobbered.
        let _ = std::fs::remove_dir_all(&cfg.install_path);
        make_bundle(&cfg.install_path, "0.5.0", crate::BUNDLE_ID);
        make_bundle(
            &base.join("Applications").join(APP_NAME),
            "0.5.1",
            crate::BUNDLE_ID,
        );
        assert!(migrate_legacy_install(&cfg).unwrap().is_none());
        assert!(cfg.install_path.is_dir());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn prefers_nod_archive_and_accepts_legacy_id() {
        let base = tmpdir("assets");
        let cfg = config(&base);
        let src = LocalDirSource::new(base.join("releases"));
        make_release_as(
            &src.root,
            "0.5.0",
            crate::LEGACY_BUNDLE_ID,
            "Daily-0.5.0-aarch64.zip",
        );
        // Only the legacy asset: it is used, and its legacy id is accepted.
        let rel = src.latest().unwrap().unwrap();
        assert_eq!(rel.archive().unwrap().name, "Daily-0.5.0-aarch64.zip");
        assert_eq!(
            rel.checksum().unwrap().name,
            "Daily-0.5.0-aarch64.zip.sha256"
        );
        stage(&cfg, &src, &rel).unwrap();
        // Both: the Nod archive wins.
        make_release(&src.root, "0.5.0");
        let rel = src.latest().unwrap().unwrap();
        assert_eq!(rel.archive().unwrap().name, "Nod-0.5.0-aarch64.zip");
        assert_eq!(rel.checksum().unwrap().name, "Nod-0.5.0-aarch64.zip.sha256");
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn team_id_parsing() {
        let dv = "Executable=/x/Nod.app/Contents/MacOS/nod\nIdentifier=dev.wachtelhund.nod\nTeamIdentifier=AB12CD34EF\n";
        assert_eq!(parse_team_id(dv).as_deref(), Some("AB12CD34EF"));
        assert_eq!(
            parse_team_id("Signature=adhoc\nTeamIdentifier=not set\n"),
            None
        );
        assert_eq!(parse_team_id("TeamIdentifier=ab\"cd\n"), None);
        assert!(team_requirement("AB12CD34EF").contains("leaf[subject.OU] = \"AB12CD34EF\""));
    }

    #[test]
    fn ad_hoc_install_accepts_any_update_but_a_team_install_refuses_ad_hoc() {
        let d = tmpdir("team");
        let app = d.join("Nod.app");
        make_bundle(&app, "0.0.2", crate::BUNDLE_ID);
        // A real Mach-O main executable, so the bundle can carry a code signature.
        let exe = app.join("Contents/MacOS").join(crate::BUNDLE_EXE);
        let _ = std::fs::remove_file(&exe);
        std::fs::copy("/usr/bin/true", &exe).unwrap();
        // Only the main executable: an unsigned nested script would fail signing.
        let _ = std::fs::remove_file(app.join("Contents/MacOS").join(crate::LEGACY_BUNDLE_EXE));
        let mut c = Command::new("/usr/bin/codesign");
        c.args(["--force", "--sign", "-", "--timestamp=none"])
            .arg(&app);
        process::run(c, None, Duration::from_secs(60)).unwrap();
        assert_eq!(team_id(&app), None, "ad-hoc has no team");
        check_signature(&app, &app).unwrap();
        assert!(check_signature_for_team("AB12CD34EF", &app).is_err());
        let _ = std::fs::remove_dir_all(d);
    }
}
