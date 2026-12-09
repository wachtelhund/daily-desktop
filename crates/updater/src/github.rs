//! GitHub Releases without the REST API (whose unauthenticated limit is 60
//! requests per hour per IP and gets exhausted).
//!
//! - Latest version: `GET https://github.com/<repo>/releases/latest` **without**
//!   following redirects; the `Location` header names the tag
//!   (`…/releases/tag/vX.Y.Z`). With no release, GitHub redirects to
//!   `…/releases` (or answers 404).
//! - Assets: `https://github.com/<repo>/releases/download/<tag>/<name>`
//!   (followed redirects to GitHub's asset CDN).
//!
//! HTTP goes through the system `curl` (`--proto =https`, bounded timeouts).
//! 403, 429, 5xx and network errors are [`UpdateError::Transient`]; the
//! worker backs off and never shows them as a failure.

use crate::{
    Asset, Downloaded, Release, UpdateError, UpdateSource, archive_name, legacy_archive_name,
    safe_file_name,
};
use daily_core::{Error, process};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// Release repo; override with `DAILY_UPDATE_REPO`.
pub const DEFAULT_REPO: &str = "wachtelhund/daily-desktop";

pub struct GithubReleases {
    pub repo: String,
    /// `https://github.com` (tests point it elsewhere).
    pub web_base: String,
    pub curl: String,
    pub timeout: Duration,
}

impl Default for GithubReleases {
    fn default() -> Self {
        Self {
            repo: std::env::var("DAILY_UPDATE_REPO").unwrap_or_else(|_| DEFAULT_REPO.to_owned()),
            web_base: "https://github.com".into(),
            curl: "/usr/bin/curl".into(),
            timeout: Duration::from_secs(30),
        }
    }
}

/// What the `releases/latest` probe answered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Probe {
    /// Redirected to `…/releases/tag/<tag>`.
    Tag(String),
    /// No release published yet.
    NoRelease,
}

/// Parse the response headers of the `releases/latest` probe (`curl -D -`).
/// Only the last response block counts (curl prints one per hop; we do not
/// follow redirects, but a proxy may add a `100`/`200 Connection established`).
pub fn parse_probe(headers: &str) -> Result<Probe, UpdateError> {
    let blocks: Vec<&str> = headers
        .split("\r\n\r\n")
        .flat_map(|b| b.split("\n\n"))
        .filter(|b| b.trim_start().starts_with("HTTP/"))
        .collect();
    let block = blocks
        .last()
        .copied()
        .ok_or_else(|| UpdateError::Transient {
            message: "no HTTP response".into(),
            retry_after: None,
        })?;
    let mut lines = block.lines();
    let status: u16 = lines
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| UpdateError::Transient {
            message: "malformed HTTP status line".into(),
            retry_after: None,
        })?;
    let header = |name: &str| {
        block.lines().find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.trim()
                .eq_ignore_ascii_case(name)
                .then(|| v.trim().to_owned())
        })
    };
    match status {
        301 | 302 | 303 | 307 | 308 => {
            let loc = header("location").unwrap_or_default();
            let path = loc.split(['?', '#']).next().unwrap_or("");
            match path.rsplit_once("/releases/tag/") {
                Some((_, tag)) if !tag.is_empty() && !tag.contains('/') => {
                    Ok(Probe::Tag(percent_decode(tag)))
                }
                _ if path.trim_end_matches('/').ends_with("/releases") => Ok(Probe::NoRelease),
                _ => Err(UpdateError::Other(Error::Parse(format!(
                    "unexpected redirect for latest release: {path}"
                )))),
            }
        }
        404 => Ok(Probe::NoRelease),
        403 | 408 | 425 | 429 | 500..=599 => Err(UpdateError::Transient {
            message: format!("GitHub answered HTTP {status}"),
            retry_after: header("retry-after").as_deref().and_then(parse_retry_after),
        }),
        200 => Err(UpdateError::Other(Error::Parse(
            "releases/latest did not redirect".into(),
        ))),
        s => Err(UpdateError::Other(Error::Parse(format!(
            "unexpected HTTP {s} for latest release"
        )))),
    }
}

/// `Retry-After` in seconds (the HTTP-date form is treated as unknown).
pub fn parse_retry_after(v: &str) -> Option<Duration> {
    v.trim().parse::<u64>().ok().map(Duration::from_secs)
}

/// Tags are plain `vX.Y.Z`; decode the few escapes GitHub might use.
fn percent_decode(s: &str) -> String {
    s.replace("%2B", "+").replace("%2b", "+")
}

impl GithubReleases {
    fn base_cmd(&self, timeout: Duration) -> Command {
        let mut c = Command::new(&self.curl);
        c.args([
            "-sS",
            "--proto",
            "=https",
            "--proto-redir",
            "=https",
            "--max-time",
            &timeout.as_secs().to_string(),
            "-A",
            "daily-updater",
        ]);
        c
    }

    fn check_https(url: &str) -> Result<(), UpdateError> {
        if url.starts_with("https://") {
            Ok(())
        } else {
            Err(UpdateError::Other(Error::Parse(format!(
                "refusing non-HTTPS URL: {url}"
            ))))
        }
    }

    pub fn latest_url(&self) -> String {
        format!("{}/{}/releases/latest", self.web_base, self.repo)
    }

    pub fn asset_url(&self, tag: &str, name: &str) -> String {
        format!(
            "{}/{}/releases/download/{tag}/{name}",
            self.web_base, self.repo
        )
    }

    /// Download one asset (following redirects to the CDN) to `out`.
    /// `Ok(false)` when it does not exist (404).
    fn fetch(&self, url: &str, out: &Path) -> Result<bool, UpdateError> {
        Self::check_https(url)?;
        let timeout = Duration::from_secs(600);
        let mut c = self.base_cmd(timeout);
        c.args(["-L", "-o"])
            .arg(out)
            .args(["-w", "%{http_code}"])
            .arg(url);
        let out_s = process::run(c, None, timeout + Duration::from_secs(5))
            .map_err(UpdateError::network)?;
        let code: u16 = String::from_utf8_lossy(&out_s).trim().parse().unwrap_or(0);
        match code {
            200..=299 => Ok(true),
            404 => {
                let _ = std::fs::remove_file(out);
                Ok(false)
            }
            c => {
                let _ = std::fs::remove_file(out);
                if c == 403 || c == 408 || c == 429 || c >= 500 || c == 0 {
                    Err(UpdateError::Transient {
                        message: format!("download answered HTTP {c}"),
                        retry_after: None,
                    })
                } else {
                    Err(UpdateError::Other(Error::Parse(format!(
                        "download answered HTTP {c}"
                    ))))
                }
            }
        }
    }
}

impl UpdateSource for GithubReleases {
    fn latest(&self) -> Result<Option<Release>, UpdateError> {
        let url = self.latest_url();
        Self::check_https(&url)?;
        // Headers only, no redirect following: one cheap request, no API quota.
        let mut c = self.base_cmd(self.timeout);
        c.args(["-o", "/dev/null", "-D", "-"]).arg(&url);
        let headers = process::run(c, None, self.timeout + Duration::from_secs(5))
            .map_err(UpdateError::network)?;
        let tag = match parse_probe(&String::from_utf8_lossy(&headers))? {
            Probe::NoRelease => return Ok(None),
            Probe::Tag(t) => t,
        };
        let version = tag.parse().map_err(UpdateError::Other)?;
        // Both names: releases from v0.5.0 on carry Nod-…, older ones only Daily-….
        let assets = [archive_name(&version), legacy_archive_name(&version)]
            .into_iter()
            .flat_map(|zip| [format!("{zip}.sha256"), format!("{zip}.minisig"), zip])
            .map(|name| Asset {
                url: self.asset_url(&tag, &name),
                name,
                size: 0,
            })
            .collect();
        Ok(Some(Release {
            tag,
            version,
            assets,
        }))
    }

    fn download(&self, release: &Release, dest: &Path) -> Result<Downloaded, UpdateError> {
        std::fs::create_dir_all(dest)?;
        let get = |name: &str| -> Result<Option<PathBuf>, UpdateError> {
            let path = dest.join(safe_file_name(name)?);
            let url = self.asset_url(&release.tag, name);
            Ok(self.fetch(&url, &path)?.then_some(path))
        };
        // The Nod archive first; a release without it falls back to the legacy name.
        for zip in [
            archive_name(&release.version),
            legacy_archive_name(&release.version),
        ] {
            let Some(archive) = get(&zip)? else { continue };
            let checksum = get(&format!("{zip}.sha256"))?
                .ok_or_else(|| assets_missing(&format!("{zip}.sha256")))?;
            return Ok(Downloaded {
                archive,
                checksum,
                // Optional: a 404 just means the release is unsigned.
                signature: get(&format!("{zip}.minisig"))?,
            });
        }
        Err(assets_missing(&archive_name(&release.version)))
    }
}

/// A published release without its assets is usually still uploading them: try again later
/// (with the usual backoff) instead of failing the update.
fn assets_missing(name: &str) -> UpdateError {
    UpdateError::Transient {
        message: format!("the release has no {name} yet (assets still uploading?)"),
        retry_after: Some(ASSET_RETRY),
    }
}

/// When to look again for assets that were missing.
const ASSET_RETRY: Duration = Duration::from_secs(5 * 60);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redirect_to_tag() {
        let h = "HTTP/2 302 \r\ndate: x\r\nlocation: https://github.com/o/r/releases/tag/v0.0.3\r\n\r\n";
        assert_eq!(parse_probe(h).unwrap(), Probe::Tag("v0.0.3".into()));
        // Header names are case-insensitive.
        let h = "HTTP/1.1 302 Found\nLocation: https://github.com/o/r/releases/tag/v1.2.3?x=1\n\n";
        assert_eq!(parse_probe(h).unwrap(), Probe::Tag("v1.2.3".into()));
    }

    #[test]
    fn no_release_yet() {
        let h = "HTTP/2 302 \r\nlocation: https://github.com/o/r/releases\r\n\r\n";
        assert_eq!(parse_probe(h).unwrap(), Probe::NoRelease);
        assert_eq!(
            parse_probe("HTTP/2 404 \r\n\r\n").unwrap(),
            Probe::NoRelease
        );
    }

    #[test]
    fn rate_limits_are_transient_with_retry_after() {
        for (status, ra) in [(403, Some(60)), (429, Some(120)), (503, None)] {
            let extra = ra.map_or(String::new(), |s| format!("retry-after: {s}\r\n"));
            let h = format!("HTTP/2 {status} \r\n{extra}\r\n");
            match parse_probe(&h) {
                Err(UpdateError::Transient { retry_after, .. }) => {
                    assert_eq!(retry_after, ra.map(Duration::from_secs))
                }
                other => panic!("{status}: {other:?}"),
            }
        }
    }

    #[test]
    fn odd_answers_are_not_transient() {
        assert!(matches!(
            parse_probe("HTTP/2 200 \r\n\r\n"),
            Err(UpdateError::Other(_))
        ));
        assert!(matches!(
            parse_probe("HTTP/2 302 \r\nlocation: https://evil.example/x\r\n\r\n"),
            Err(UpdateError::Other(_))
        ));
        assert!(matches!(
            parse_probe(""),
            Err(UpdateError::Transient { .. })
        ));
    }

    #[test]
    fn urls_and_https_only() {
        let g = GithubReleases {
            repo: "o/r".into(),
            ..Default::default()
        };
        assert_eq!(g.latest_url(), "https://github.com/o/r/releases/latest");
        assert_eq!(
            g.asset_url("v0.0.2", "Daily-0.0.2-aarch64.zip"),
            "https://github.com/o/r/releases/download/v0.0.2/Daily-0.0.2-aarch64.zip"
        );
        let plain = GithubReleases {
            web_base: "http://example.com".into(),
            ..Default::default()
        };
        assert!(matches!(plain.latest(), Err(UpdateError::Other(_))));
    }

    #[test]
    fn retry_after_forms() {
        assert_eq!(parse_retry_after(" 30 "), Some(Duration::from_secs(30)));
        assert_eq!(parse_retry_after("Wed, 21 Oct 2015 07:28:00 GMT"), None);
    }

    /// A stand-in for curl: answers each asset URL from a table in a file next to it
    /// (`<asset name> <http code> [exit code]`), writing a small body for 2xx.
    fn fake_curl(dir: &Path, table: &str) -> GithubReleases {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join("table"), table).unwrap();
        let script = r#"#!/bin/sh
d=$(dirname "$0"); out=""; url=""
while [ $# -gt 0 ]; do
  case "$1" in -o) out=$2; shift ;; -w|-A|--proto|--proto-redir|--max-time) shift ;; -*) ;; *) url=$1 ;; esac
  shift
done
name=${url##*/}
line=$(grep "^$name " "$d/table")
code=$(echo "$line" | cut -d' ' -f2); ex=$(echo "$line" | cut -d' ' -f3)
[ -n "$code" ] || code=404
case "$code" in 2*) printf 'partial' > "$out" ;; esac
[ -n "$ex" ] && { echo "curl: ($ex) transfer closed with outstanding read data remaining" >&2; exit "$ex"; }
printf '%s' "$code"
"#;
        let curl = dir.join("curl");
        std::fs::write(&curl, script).unwrap();
        std::fs::set_permissions(&curl, std::fs::Permissions::from_mode(0o755)).unwrap();
        GithubReleases {
            repo: "example/nod".into(),
            web_base: "https://example.invalid".into(),
            curl: curl.to_string_lossy().into_owned(),
            timeout: Duration::from_secs(10),
        }
    }

    fn release(v: &str) -> Release {
        Release {
            version: v.parse().unwrap(),
            tag: format!("v{v}"),
            assets: Vec::new(),
        }
    }

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nod-gh-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn release_without_assets_yet_is_transient() {
        let d = tmp("noassets");
        let gh = fake_curl(&d.join("bin"), "");
        let e = gh.download(&release("0.8.2"), &d.join("dl")).unwrap_err();
        assert!(e.is_transient(), "{e}");
        assert!(e.to_string().contains("Nod-0.8.2-aarch64.zip"), "{e}");
        // The zip is there but its checksum is not uploaded yet.
        let gh = fake_curl(&d.join("bin2"), "Nod-0.8.2-aarch64.zip 200\n");
        let e = gh.download(&release("0.8.2"), &d.join("dl2")).unwrap_err();
        assert!(e.is_transient() && e.to_string().contains(".sha256"), "{e}");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn interrupted_download_is_transient() {
        let d = tmp("cut");
        let gh = fake_curl(&d.join("bin"), "Nod-0.8.2-aarch64.zip 200 18\n");
        let e = gh.download(&release("0.8.2"), &d.join("dl")).unwrap_err();
        assert!(e.is_transient(), "{e}");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn complete_release_downloads() {
        let d = tmp("ok");
        let gh = fake_curl(
            &d.join("bin"),
            "Nod-0.8.2-aarch64.zip 200\nNod-0.8.2-aarch64.zip.sha256 200\n",
        );
        let got = gh.download(&release("0.8.2"), &d.join("dl")).unwrap();
        assert!(got.archive.is_file() && got.checksum.is_file() && got.signature.is_none());
        let _ = std::fs::remove_dir_all(d);
    }
}
