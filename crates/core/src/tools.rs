//! Find the user's CLIs (`gh`, `claude`, `git`) even when Daily.app was
//! started from Finder or launchd, which give the process a minimal `PATH`
//! (`/usr/bin:/bin:/usr/sbin:/sbin`) without Homebrew or `~/.local/bin`.
//!
//! The search path is built once per process and cached:
//! 1. the inherited `PATH`;
//! 2. the usual install dirs: `/opt/homebrew/bin`, `/usr/local/bin`,
//!    `~/.local/bin`, `~/bin`, `~/.claude/local`;
//! 3. the login shell's `PATH` (`$SHELL -lc 'printf %s "$PATH"'`, bounded by
//!    [`LOGIN_SHELL_TIMEOUT`]); only its `PATH` is read, nothing else.
//!
//! Child processes get the same augmented `PATH` ([`command`]), so tools that
//! spawn helpers of their own (e.g. `claude` running `node`, `gh` running
//! `git`) find them too.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::Duration;

/// Upper bound for asking the login shell for its `PATH` (once per process).
pub const LOGIN_SHELL_TIMEOUT: Duration = Duration::from_secs(3);

/// Set to `1` to skip the login-shell lookup (tests, sandboxes).
pub const NO_LOGIN_SHELL_ENV: &str = "DAILY_NO_LOGIN_SHELL";

/// Well-known install dirs, in priority order after the inherited `PATH`.
pub fn fallback_dirs(home: Option<&Path>) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = vec!["/opt/homebrew/bin".into(), "/usr/local/bin".into()];
    if let Some(h) = home {
        v.push(h.join(".local/bin"));
        v.push(h.join("bin"));
        v.push(h.join(".claude/local"));
    }
    v
}

/// Join `inherited`, `fallback` and `login` into one `PATH` value, keeping
/// the first occurrence of each directory and dropping empty entries. Pure.
pub fn build_search_path(
    inherited: Option<&OsStr>,
    fallback: &[PathBuf],
    login: Option<&OsStr>,
) -> OsString {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let mut add = |d: PathBuf| {
        if !d.as_os_str().is_empty() && !dirs.contains(&d) {
            dirs.push(d);
        }
    };
    if let Some(p) = inherited {
        std::env::split_paths(p).for_each(&mut add);
    }
    fallback.iter().cloned().for_each(&mut add);
    if let Some(p) = login {
        std::env::split_paths(p).for_each(&mut add);
    }
    std::env::join_paths(dirs).unwrap_or_default()
}

/// The login shell's `PATH`, or `None` (no `$SHELL`, timeout, error).
fn login_shell_path() -> Option<OsString> {
    if std::env::var_os(NO_LOGIN_SHELL_ENV).is_some_and(|v| v == "1") {
        return None;
    }
    let shell = std::env::var_os("SHELL").filter(|s| !s.is_empty())?;
    let mut c = Command::new(shell);
    c.args(["-lc", "printf %s \"$PATH\""]);
    let out = crate::process::run(c, None, LOGIN_SHELL_TIMEOUT).ok()?;
    let s = String::from_utf8(out).ok()?;
    let s = s.trim();
    (!s.is_empty()).then(|| s.into())
}

static SEARCH_PATH: OnceLock<OsString> = OnceLock::new();

/// The augmented `PATH` (computed once; may run the login shell once).
/// Never call from the UI thread the first time.
pub fn search_path() -> &'static OsStr {
    SEARCH_PATH.get_or_init(|| {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        build_search_path(
            std::env::var_os("PATH").as_deref(),
            &fallback_dirs(home.as_deref()),
            login_shell_path().as_deref(),
        )
    })
}

fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata()
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

/// Find `name` in `path` (a `PATH`-style list). A `name` containing `/` is
/// taken as a path and only checked. Pure apart from `stat`.
pub fn find_in(name: &str, path: &OsStr) -> Option<PathBuf> {
    if name.contains('/') {
        let p = PathBuf::from(name);
        return is_executable(&p).then_some(p);
    }
    std::env::split_paths(path)
        .map(|d| d.join(name))
        .find(|p| is_executable(p))
}

/// Absolute path of the CLI `name` on the augmented search path.
pub fn resolve(name: &str) -> Option<PathBuf> {
    find_in(name, search_path())
}

/// A `Command` for an already resolved binary, with the augmented `PATH`.
pub fn command(bin: &Path) -> Command {
    let mut c = Command::new(bin);
    c.env("PATH", search_path());
    c
}

/// `~`-relative display form of a resolved path (no usernames in output).
pub fn display(p: &Path) -> String {
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from)
        && let Ok(rest) = p.strip_prefix(&home)
    {
        return format!("~/{}", rest.display());
    }
    p.display().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn temp_dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "daily-tools-{tag}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn fake_bin(dir: &Path, name: &str) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, "#!/bin/sh\necho fake\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    #[test]
    fn stripped_path_still_finds_tools_in_fallback_dirs() {
        // What Finder/launchd hands Daily.app: no Homebrew, no ~/.local/bin.
        let stripped = OsString::from("/usr/bin:/bin:/usr/sbin:/sbin");
        let brew = temp_dir("brew");
        let gh = fake_bin(&brew, "gh");
        assert_ne!(
            find_in("gh", &stripped),
            Some(gh.clone()),
            "not on the stripped PATH"
        );
        let path = build_search_path(Some(&stripped), std::slice::from_ref(&brew), None);
        assert_eq!(find_in("gh", &path), Some(gh));
        let _ = std::fs::remove_dir_all(&brew);
    }

    #[test]
    fn login_shell_path_is_searched_last() {
        let a = temp_dir("first");
        let b = temp_dir("login");
        let first = fake_bin(&a, "claude");
        fake_bin(&b, "claude");
        let only_login = fake_bin(&b, "git-ish");
        let path = build_search_path(
            Some(OsStr::new("/usr/bin:/bin")),
            std::slice::from_ref(&a),
            Some(b.as_os_str()),
        );
        assert_eq!(find_in("claude", &path), Some(first), "earlier dir wins");
        assert_eq!(find_in("git-ish", &path), Some(only_login));
        let _ = std::fs::remove_dir_all(&a);
        let _ = std::fs::remove_dir_all(&b);
    }

    #[test]
    fn search_path_dedups_and_keeps_order() {
        let p = build_search_path(
            Some(OsStr::new("/usr/bin::/bin:/usr/bin")),
            &["/opt/homebrew/bin".into(), "/bin".into()],
            Some(OsStr::new("/opt/homebrew/bin:/x/bin")),
        );
        assert_eq!(p, OsString::from("/usr/bin:/bin:/opt/homebrew/bin:/x/bin"));
    }

    #[test]
    fn fallback_dirs_cover_homebrew_and_user_bins() {
        let v = fallback_dirs(Some(Path::new("/h")));
        for d in [
            "/opt/homebrew/bin",
            "/usr/local/bin",
            "/h/.local/bin",
            "/h/bin",
            "/h/.claude/local",
        ] {
            assert!(v.contains(&PathBuf::from(d)), "{d}");
        }
    }

    #[test]
    fn absolute_names_are_only_checked() {
        let d = temp_dir("abs");
        let p = fake_bin(&d, "tool");
        assert_eq!(
            find_in(p.to_str().unwrap(), OsStr::new("")),
            Some(p.clone())
        );
        assert_eq!(find_in("/nonexistent/tool", OsStr::new("/usr/bin")), None);
        // Not executable -> not found.
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(find_in("tool", d.as_os_str()), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn command_carries_the_augmented_path() {
        let c = command(Path::new("/bin/sh"));
        let path = c
            .get_envs()
            .find(|(k, _)| *k == "PATH")
            .and_then(|(_, v)| v)
            .unwrap();
        assert!(std::env::split_paths(path).any(|d| d == Path::new("/opt/homebrew/bin")));
    }
}
