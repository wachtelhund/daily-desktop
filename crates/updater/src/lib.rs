//! Self-update (milestone 1).
//!
//! Flow (see ARCHITECTURE.md, "Self-update"):
//! check (after first frame, then every 30 min) → download → verify SHA256
//! (+ minisign signature when a public key is built in) → unpack next to the
//! install → atomic rename swap of the .app bundle → relaunch. The previous
//! bundle is kept; a launch-health marker written after a successful start
//! lets the watchdog (and the startup guard) roll back automatically when the
//! new version never gets healthy.
//!
//! Releases come from GitHub Releases on the public repo over plain HTTPS
//! (the unauthenticated REST API + asset download URLs). No auth, no tokens.
//! HTTP goes through the system `curl` (ships with macOS) with bounded
//! timeouts, which keeps a TLS stack out of the binary.
//!
//! Modules:
//! - [`local`]: [`LocalDirSource`], a release directory on disk (tests, e2e).
//! - [`install`]: [`Config`], staging, atomic swap, rollback.
//! - [`health`]: persisted update state, startup guard, watchdog, relaunch.
//! - [`worker`]: the background loop the app runs; emits [`UpdateState`].

use daily_core::{Error, Result, process};
use serde::{Deserialize, Serialize};
use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

pub mod github;
pub mod health;
pub mod install;
pub mod local;
pub mod worker;

pub use github::{DEFAULT_REPO, GithubReleases};
pub use health::{GuardOutcome, Persisted, startup_guard};
pub use install::{Config, Staged};
pub use local::LocalDirSource;
pub use worker::{Action, Updater};

/// The running build's version. Normally the workspace (Cargo) version;
/// `DAILY_BUILD_VERSION` at build time overrides it, explicitly, for the
/// local update e2e (`scripts/update-e2e.sh`) and `scripts/release.sh`.
pub const CURRENT_VERSION: &str = match option_env!("DAILY_BUILD_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

/// Minisign public key (base64 line of `minisign.pub`) baked in at build time
/// with `DAILY_UPDATE_PUBKEY`. When present, every update must carry a valid
/// `.minisig`; when absent, updates are verified by SHA256 only.
pub const BUILTIN_PUBKEY: Option<&str> = option_env!("DAILY_UPDATE_PUBKEY");

/// Bundle identifier written by `scripts/bundle.sh` (v0.5.0+: Nod).
pub const BUNDLE_ID: &str = "dev.wachtelhund.nod";

/// The pre-rename identifier. The 0.4.x updater only accepts this id, so the
/// compatibility asset (`Daily-<v>-aarch64.zip`) carries Nod.app with it.
pub const LEGACY_BUNDLE_ID: &str = "dev.wachtelhund.daily";

/// Identifiers a staged bundle may carry.
pub const ACCEPTED_BUNDLE_IDS: [&str; 2] = [BUNDLE_ID, LEGACY_BUNDLE_ID];

/// Executable inside `Nod.app/Contents/MacOS/`.
pub const BUNDLE_EXE: &str = "nod";

/// Pre-rename executable; kept in the bundle as a copy of `nod` so
/// `~/Applications/Daily.app/Contents/MacOS/daily` keeps working.
pub const LEGACY_BUNDLE_EXE: &str = "daily";

/// Installed bundle name, and the pre-rename one.
pub const APP_NAME: &str = "Nod.app";
pub const LEGACY_APP_NAME: &str = "Daily.app";

/// Release archive name for a version (Apple silicon build).
pub fn archive_name(v: &Version) -> String {
    format!("Nod-{v}-aarch64.zip")
}

/// The archive name the 0.4.x updater looks for (contains Nod.app, legacy id).
pub fn legacy_archive_name(v: &Version) -> String {
    format!("Daily-{v}-aarch64.zip")
}

/// How often to check after the launch check.
pub const CHECK_INTERVAL: Duration = Duration::from_secs(30 * 60);

/// Seconds a new version has to write its health marker before rollback.
pub const HEALTH_GRACE: Duration = Duration::from_secs(20);

// ---------------------------------------------------------------------------
// Versions
// ---------------------------------------------------------------------------

/// Minimal semver: `MAJOR.MINOR.PATCH` with optional leading `v` and
/// optional `-pre` suffix (a pre-release sorts below its release).
/// Serialized as its string form (`"0.0.2"`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Version {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
    pub pre: Option<String>,
}

impl std::str::FromStr for Version {
    type Err = Error;
    fn from_str(s: &str) -> Result<Self> {
        let s = s.trim().trim_start_matches('v');
        let (core, pre) = match s.split_once('-') {
            Some((c, p)) => (c, Some(p.to_owned())),
            None => (s, None),
        };
        let mut it = core.split('.').map(|p| {
            p.parse::<u64>()
                .map_err(|_| Error::Parse(format!("bad version: {s}")))
        });
        let v = Version {
            major: it
                .next()
                .ok_or_else(|| Error::Parse(format!("bad version: {s}")))??,
            minor: it.next().unwrap_or(Ok(0))?,
            patch: it.next().unwrap_or(Ok(0))?,
            pre,
        };
        if it.next().is_some() {
            return Err(Error::Parse(format!("bad version: {s}")));
        }
        Ok(v)
    }
}

impl TryFrom<String> for Version {
    type Error = Error;
    fn try_from(s: String) -> Result<Self> {
        s.parse()
    }
}

impl From<Version> for String {
    fn from(v: Version) -> Self {
        v.to_string()
    }
}

impl Ord for Version {
    fn cmp(&self, o: &Self) -> Ordering {
        (self.major, self.minor, self.patch)
            .cmp(&(o.major, o.minor, o.patch))
            .then_with(|| match (&self.pre, &o.pre) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => a.cmp(b),
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, o: &Self) -> Option<Ordering> {
        Some(self.cmp(o))
    }
}

impl std::fmt::Display for Version {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if let Some(p) = &self.pre {
            write!(f, "-{p}")?;
        }
        Ok(())
    }
}

pub fn current_version() -> Version {
    CURRENT_VERSION.parse().expect("package version is semver")
}

// ---------------------------------------------------------------------------
// Releases and the update source
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asset {
    pub name: String,
    pub size: u64,
    /// HTTPS download URL.
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    pub tag: String,
    pub version: Version,
    pub assets: Vec<Asset>,
}

impl Release {
    /// `Nod-<ver>-aarch64.zip`, else the legacy `Daily-<ver>-aarch64.zip`,
    /// else any `.zip`; plus its `.sha256` and an optional `.minisig`.
    pub fn archive(&self) -> Option<&Asset> {
        let named = |n: String| self.assets.iter().find(move |a| a.name == n);
        named(archive_name(&self.version))
            .or_else(|| named(legacy_archive_name(&self.version)))
            .or_else(|| self.assets.iter().find(|a| a.name.ends_with(".zip")))
    }
    /// The checksum for [`Release::archive`]: `<archive>.sha256`, else any `.sha256`.
    pub fn checksum(&self) -> Option<&Asset> {
        self.sidecar(".sha256")
    }
    pub fn signature(&self) -> Option<&Asset> {
        self.sidecar(".minisig")
    }
    fn sidecar(&self, ext: &str) -> Option<&Asset> {
        let want = self.archive().map(|a| format!("{}{ext}", a.name));
        self.assets
            .iter()
            .find(|a| Some(&a.name) == want.as_ref())
            .or_else(|| self.assets.iter().find(|a| a.name.ends_with(ext)))
    }
}

/// Files a download produced, in a private staging directory.
#[derive(Debug, Clone)]
pub struct Downloaded {
    pub archive: PathBuf,
    pub checksum: PathBuf,
    pub signature: Option<PathBuf>,
}

/// Why an update step failed. Transient errors (rate limits, 5xx, network)
/// are retried with backoff and never shown to the user as a failure.
#[derive(Debug)]
pub enum UpdateError {
    Transient {
        message: String,
        /// The server's `Retry-After`, when it sent one.
        retry_after: Option<Duration>,
    },
    Other(Error),
}

impl UpdateError {
    /// A failure to reach the server at all (curl error, timeout).
    pub fn network(e: Error) -> Self {
        UpdateError::Transient {
            message: e.to_string(),
            retry_after: None,
        }
    }
    pub fn is_transient(&self) -> bool {
        matches!(self, UpdateError::Transient { .. })
    }
}

impl std::fmt::Display for UpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UpdateError::Transient { message, .. } => {
                write!(f, "temporarily unavailable: {message}")
            }
            UpdateError::Other(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for UpdateError {}

impl From<Error> for UpdateError {
    fn from(e: Error) -> Self {
        UpdateError::Other(e)
    }
}

impl From<std::io::Error> for UpdateError {
    fn from(e: std::io::Error) -> Self {
        UpdateError::Other(e.into())
    }
}

impl From<UpdateError> for Error {
    fn from(e: UpdateError) -> Self {
        match e {
            UpdateError::Other(e) => e,
            t => Error::Command(t.to_string()),
        }
    }
}

/// Where releases come from. Blocking; call from a background thread.
pub trait UpdateSource: Send + Sync {
    /// The newest published release, if any.
    fn latest(&self) -> Result<Option<Release>, UpdateError>;
    /// Download the release's assets into `dest`.
    fn download(&self, release: &Release, dest: &Path) -> Result<Downloaded, UpdateError>;
}

/// Test/demo source with a fixed answer.
pub struct FixtureSource(pub Option<Release>);

impl UpdateSource for FixtureSource {
    fn latest(&self) -> Result<Option<Release>, UpdateError> {
        Ok(self.0.clone())
    }
    fn download(&self, _release: &Release, _dest: &Path) -> Result<Downloaded, UpdateError> {
        Err(Error::Command("fixture source cannot download".into()).into())
    }
}

/// Asset names come from the network: reduce them to a bare file name so a
/// download can never write outside its staging directory.
pub fn safe_file_name(name: &str) -> Result<&std::ffi::OsStr> {
    match Path::new(name).file_name() {
        Some(n) if n == std::ffi::OsStr::new(name) && !name.starts_with('.') => Ok(n),
        _ => Err(Error::Parse(format!("bad asset name: {name}"))),
    }
}

// ---------------------------------------------------------------------------
// State machine (what the UI indicator and `daily update status` show)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum UpdateState {
    Idle,
    Checking,
    UpToDate {
        checked: String,
    },
    /// A newer release exists. Shown when this build cannot update itself
    /// (not running from an installed bundle); otherwise it is staged at once.
    Available {
        version: Version,
    },
    Downloading {
        version: Version,
    },
    /// Verified and staged; a restart switches to it.
    Ready {
        version: Version,
    },
    /// Swapping bundles and relaunching.
    Installing {
        version: Version,
    },
    RolledBack {
        from: Version,
        to: Version,
    },
    Failed {
        message: String,
    },
}

/// Compare the newest release with the running version.
pub fn check(source: &dyn UpdateSource, current: &Version) -> Result<Option<Release>, UpdateError> {
    Ok(source.latest()?.filter(|r| r.version > *current))
}

/// Parse a `.sha256` file: `<hex>  <name>` (shasum format) or bare hex.
fn expected_sha256(checksum_file: &Path) -> Result<String> {
    let text = std::fs::read_to_string(checksum_file)?;
    let hex = text
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if hex.len() == 64 && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(hex)
    } else {
        Err(Error::Parse("malformed .sha256 file".into()))
    }
}

/// Verify a `.sha256` file against the archive.
/// Hashing uses `shasum -a 256` (ships with macOS) to keep the binary small.
pub fn verify_sha256(archive: &Path, checksum_file: &Path) -> Result<()> {
    let expected = expected_sha256(checksum_file)?;
    let mut c = Command::new("/usr/bin/shasum");
    c.args(["-a", "256"]).arg(archive);
    let out =
        String::from_utf8_lossy(&process::run(c, None, Duration::from_secs(120))?).into_owned();
    let actual = out
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if actual == expected {
        Ok(())
    } else {
        Err(Error::Parse("SHA256 mismatch".into()))
    }
}

/// Verify a minisign signature of the archive with a base64 public key.
pub fn verify_signature(archive: &Path, signature: &Path, pubkey_b64: &str) -> Result<()> {
    let pk = minisign_verify::PublicKey::from_base64(pubkey_b64.trim())
        .map_err(|e| Error::Parse(format!("bad update public key: {e}")))?;
    let sig = minisign_verify::Signature::decode(&std::fs::read_to_string(signature)?)
        .map_err(|e| Error::Parse(format!("bad signature file: {e}")))?;
    let data = std::fs::read(archive)?;
    pk.verify(&data, &sig, false)
        .map_err(|e| Error::Parse(format!("signature check failed: {e}")))
}

/// Verify a download: SHA256 always; the signature when a key is configured
/// (then a missing signature is an error).
pub fn verify(d: &Downloaded, pubkey: Option<&str>) -> Result<()> {
    verify_sha256(&d.archive, &d.checksum)?;
    match (pubkey, &d.signature) {
        (Some(k), Some(sig)) => verify_signature(&d.archive, sig, k),
        (Some(_), None) => Err(Error::Parse("release is not signed".into())),
        (None, _) => Ok(()),
    }
}

/// Name of the launch-health marker file in the data directory.
pub const HEALTH_MARKER: &str = "healthy-version";

/// Written once the first frame is up and the store opened.
pub fn write_health_marker(dir: &Path, version: &Version) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join(HEALTH_MARKER), version.to_string())?;
    Ok(())
}

pub fn read_health_marker(dir: &Path) -> Option<Version> {
    std::fs::read_to_string(dir.join(HEALTH_MARKER))
        .ok()?
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Quest! rename (v0.9.0) changes only the shown name. Installed 0.4.x-0.8.x
    /// updaters look for exactly these; changing one strands them (docs/NAMING.md).
    #[test]
    fn names_installed_updaters_depend_on_are_kept() {
        let v: Version = "0.9.0".parse().unwrap();
        assert_eq!(archive_name(&v), "Nod-0.9.0-aarch64.zip");
        assert_eq!(legacy_archive_name(&v), "Daily-0.9.0-aarch64.zip");
        assert_eq!(BUNDLE_ID, "dev.wachtelhund.nod");
        assert_eq!(LEGACY_BUNDLE_ID, "dev.wachtelhund.daily");
        assert_eq!(BUNDLE_EXE, "nod");
        assert_eq!(APP_NAME, "Nod.app");
        assert_eq!(crate::github::DEFAULT_REPO, "wachtelhund/daily-desktop");
    }

    fn v(s: &str) -> Version {
        s.parse().unwrap()
    }

    #[test]
    fn semver_ordering() {
        assert!(v("v0.0.2") > v("0.0.1"));
        assert!(v("0.10.0") > v("0.9.9"));
        assert!(v("1.0.0") > v("1.0.0-rc1"));
        assert_eq!(v("1.2"), v("1.2.0"));
        assert!("x.y".parse::<Version>().is_err());
        assert!("1.2.3.4".parse::<Version>().is_err());
        assert_eq!(v("v1.2.3-beta").to_string(), "1.2.3-beta");
    }

    #[test]
    fn current_version_parses() {
        let _ = current_version();
    }

    #[test]
    fn check_only_offers_newer() {
        let rel = Release {
            tag: "v0.0.2".into(),
            version: v("0.0.2"),
            assets: vec![],
        };
        let src = FixtureSource(Some(rel));
        assert!(check(&src, &v("0.0.1")).unwrap().is_some());
        assert!(check(&src, &v("0.0.2")).unwrap().is_none());
        assert!(check(&FixtureSource(None), &v("0.0.1")).unwrap().is_none());
    }

    #[test]
    fn sha256_verification() {
        let dir = std::env::temp_dir().join(format!("daily-upd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let a = dir.join("a.zip");
        std::fs::write(&a, b"abc").unwrap();
        let good = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        std::fs::write(dir.join("ok.sha256"), format!("{good}  a.zip\n")).unwrap();
        std::fs::write(dir.join("bad.sha256"), "00".repeat(32)).unwrap();
        verify_sha256(&a, &dir.join("ok.sha256")).unwrap();
        assert!(verify_sha256(&a, &dir.join("bad.sha256")).is_err());
        write_health_marker(&dir, &v("0.0.1")).unwrap();
        assert_eq!(read_health_marker(&dir), Some(v("0.0.1")));
        let _ = std::fs::remove_dir_all(dir);
    }
}
