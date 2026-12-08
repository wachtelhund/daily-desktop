//! A release directory on disk, laid out like GitHub Releases:
//!
//! ```text
//! <root>/v0.0.2/Daily-0.0.2-aarch64.zip
//! <root>/v0.0.2/Daily-0.0.2-aarch64.zip.sha256
//! <root>/v0.0.2/Daily-0.0.2-aarch64.zip.minisig   (optional)
//! ```
//!
//! The newest `v*` directory (by semver) is the latest release. Used by the
//! tests and by `scripts/update-e2e.sh` (`DAILY_UPDATE_DIR=<root>`).

use crate::{Asset, Downloaded, Release, UpdateError, UpdateSource, Version, safe_file_name};
use daily_core::Error;
use std::path::{Path, PathBuf};

pub struct LocalDirSource {
    pub root: PathBuf,
}

impl LocalDirSource {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

impl UpdateSource for LocalDirSource {
    fn latest(&self) -> Result<Option<Release>, UpdateError> {
        let entries = match std::fs::read_dir(&self.root) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let mut best: Option<(Version, PathBuf, String)> = None;
        for e in entries.flatten() {
            let tag = e.file_name().to_string_lossy().into_owned();
            let Ok(v) = tag.parse::<Version>() else {
                continue;
            };
            if e.path().is_dir() && best.as_ref().is_none_or(|(b, _, _)| v > *b) {
                best = Some((v, e.path(), tag));
            }
        }
        let Some((version, dir, tag)) = best else {
            return Ok(None);
        };
        let mut assets = Vec::new();
        for e in std::fs::read_dir(&dir)?.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') || !e.path().is_file() {
                continue;
            }
            assets.push(Asset {
                size: e.metadata().map(|m| m.len()).unwrap_or(0),
                url: e.path().display().to_string(),
                name,
            });
        }
        assets.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(Some(Release {
            tag,
            version,
            assets,
        }))
    }

    fn download(&self, release: &Release, dest: &Path) -> Result<Downloaded, UpdateError> {
        std::fs::create_dir_all(dest)?;
        let get = |a: Option<&Asset>| -> Result<Option<PathBuf>, UpdateError> {
            let Some(a) = a else { return Ok(None) };
            let path = dest.join(safe_file_name(&a.name)?);
            std::fs::copy(&a.url, &path)?;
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
