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

pub mod health;
pub mod install;
pub mod local;
pub mod worker;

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

/// Bundle identifier written by `scripts/bundle.sh`; staged bundles must match.
pub const BUNDLE_ID: &str = "dev.wachtelhund.daily";

/// Executable inside `Daily.app/Contents/MacOS/`.
pub const BUNDLE_EXE: &str = "daily";

/// Release archive name for a version (Apple silicon build).
pub fn archive_name(v: &Version) -> String {
    format!("Daily-{v}-aarch64.zip")
}

/// Release repo; override with `DAILY_UPDATE_REPO`.
pub const DEFAULT_REPO: &str = "wachtelhund/daily-desktop";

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
    /// `Daily-<ver>-aarch64.zip` (any `.zip` as a fallback), its `.sha256`,
    /// and an optional `.minisig`.
    pub fn archive(&self) -> Option<&Asset> {
        let want = archive_name(&self.version);
        self.assets
            .iter()
            .find(|a| a.name == want)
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

/// Where releases come from. Blocking; call from a background thread.
pub trait UpdateSource: Send + Sync {
    /// The newest published release, if any.
    fn latest(&self) -> Result<Option<Release>>;
    /// Download the release's assets into `dest`.
    fn download(&self, release: &Release, dest: &Path) -> Result<Downloaded>;
}

/// GitHub Releases over unauthenticated HTTPS.
pub struct GithubReleases {
    pub repo: String,
    pub api_base: String,
    pub curl: String,
    pub timeout: Duration,
}

impl Default for GithubReleases {
    fn default() -> Self {
        Self {
            repo: std::env::var("DAILY_UPDATE_REPO").unwrap_or_else(|_| DEFAULT_REPO.to_owned()),
            api_base: "https://api.github.com".into(),
            curl: "/usr/bin/curl".into(),
            timeout: Duration::from_secs(30),
        }
    }
}

#[derive(Deserialize)]
struct ApiRelease {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    assets: Vec<ApiAsset>,
}

#[derive(Deserialize)]
struct ApiAsset {
    name: String,
    #[serde(default)]
    size: u64,
    browser_download_url: String,
}

/// Parse `GET /repos/{repo}/releases/latest`.
pub fn parse_api_release(json: &[u8]) -> Result<Option<Release>> {
    let r: ApiRelease = serde_json::from_slice(json)?;
    if r.draft {
        return Ok(None);
    }
    Ok(Some(Release {
        version: r.tag_name.parse()?,
        tag: r.tag_name,
        assets: r
            .assets
            .into_iter()
            .map(|a| Asset {
                name: a.name,
                size: a.size,
                url: a.browser_download_url,
            })
            .collect(),
    }))
}

impl GithubReleases {
    fn curl(&self, url: &str, out: Option<&Path>, timeout: Duration) -> Result<Vec<u8>> {
        if !url.starts_with("https://") {
            return Err(Error::Parse(format!("refusing non-HTTPS URL: {url}")));
        }
        let mut c = Command::new(&self.curl);
        c.args([
            "-fsSL",
            "--proto",
            "=https",
            "--max-time",
            &timeout.as_secs().to_string(),
        ])
        .args([
            "-H",
            "Accept: application/vnd.github+json",
            "-A",
            "daily-updater",
        ]);
        if let Some(o) = out {
            c.arg("-o").arg(o);
        }
        c.arg(url);
        process::run(c, None, timeout + Duration::from_secs(5))
    }
}

impl UpdateSource for GithubReleases {
    fn latest(&self) -> Result<Option<Release>> {
        let url = format!("{}/repos/{}/releases/latest", self.api_base, self.repo);
        match self.curl(&url, None, self.timeout) {
            Ok(out) => parse_api_release(&out),
            // 404: no release published yet.
            Err(Error::Command(m)) if m.contains("error: 404") => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn download(&self, release: &Release, dest: &Path) -> Result<Downloaded> {
        std::fs::create_dir_all(dest)?;
        let get = |a: Option<&Asset>| -> Result<Option<PathBuf>> {
            let Some(a) = a else { return Ok(None) };
            let path = dest.join(safe_file_name(&a.name)?);
            self.curl(&a.url, Some(&path), Duration::from_secs(600))?;
            Ok(Some(path))
        };
        Ok(Downloaded {
            archive: get(release.archive())?
                .ok_or_else(|| Error::Parse("release has no .zip".into()))?,
            checksum: get(release.checksum())?
                .ok_or_else(|| Error::Parse("release has no .sha256".into()))?,
            signature: get(release.signature())?,
        })
    }
}

/// Test/demo source with a fixed answer.
pub struct FixtureSource(pub Option<Release>);

impl UpdateSource for FixtureSource {
    fn latest(&self) -> Result<Option<Release>> {
        Ok(self.0.clone())
    }
    fn download(&self, _release: &Release, _dest: &Path) -> Result<Downloaded> {
        Err(Error::Command("fixture source cannot download".into()))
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
pub fn check(source: &dyn UpdateSource, current: &Version) -> Result<Option<Release>> {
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
    fn parses_release_and_assets() {
        let r = parse_api_release(
            br#"{"tag_name":"v0.0.2","draft":false,"assets":[
                {"name":"Daily-0.0.2-macos.zip","size":10,"browser_download_url":"https://example.com/a.zip"},
                {"name":"Daily-0.0.2-macos.zip.sha256","size":1,"browser_download_url":"https://example.com/a.sha256"}]}"#,
        )
        .unwrap()
        .unwrap();
        assert_eq!(r.version, v("0.0.2"));
        assert!(r.archive().is_some() && r.checksum().is_some() && r.signature().is_none());
        assert!(
            parse_api_release(br#"{"tag_name":"v1.0.0","draft":true}"#)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn refuses_plain_http() {
        let g = GithubReleases {
            api_base: "http://example.com".into(),
            ..Default::default()
        };
        assert!(matches!(g.latest(), Err(Error::Parse(_))));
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
