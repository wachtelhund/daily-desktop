//! How `gh` is invoked. [`GhRunner`] is the seam tests use to feed canned JSON;
//! [`ProcessRunner`] is the real, bounded subprocess.

use daily_core::{Error, Result, process, tools};
use std::time::Duration;

/// Runs `gh <args>` and returns its stdout. Implementations must be bounded
/// (never hang) and must never read `gh`'s credentials themselves.
pub trait GhRunner: Send + Sync {
    fn run(&self, args: &[&str]) -> Result<Vec<u8>>;
}

/// Spawns the real `gh` binary through [`daily_core::process::run`].
#[derive(Debug, Clone)]
pub struct ProcessRunner {
    pub bin: String,
    pub timeout: Duration,
}

impl Default for ProcessRunner {
    fn default() -> Self {
        Self {
            bin: "gh".into(),
            timeout: Duration::from_secs(20),
        }
    }
}

impl ProcessRunner {
    /// Absolute path of `gh`: the inherited `PATH`, Homebrew and user bin
    /// dirs, then the login shell's `PATH` (Finder/launchd start Daily.app
    /// with a minimal `PATH`). See [`daily_core::tools`].
    pub fn resolve(&self) -> Option<std::path::PathBuf> {
        tools::resolve(&self.bin)
    }
}

impl GhRunner for ProcessRunner {
    fn run(&self, args: &[&str]) -> Result<Vec<u8>> {
        let Some(bin) = self.resolve() else {
            return Err(not_installed());
        };
        let mut c = tools::command(&bin);
        c.args(args)
            // Never prompt, never print update banners or colour codes.
            .env("GH_PROMPT_DISABLED", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .env("NO_COLOR", "1")
            .env("CLICOLOR", "0");
        process::run(c, None, self.timeout).map_err(classify)
    }
}

/// Map "gh is not installed" and "gh is not signed in" to
/// [`Error::SetupNeeded`]; everything else passes through unchanged.
///
/// `gh` exits with status 4 when authentication is required and prints
/// "... please run: gh auth login".
pub fn classify(e: Error) -> Error {
    match e {
        Error::Io(io) if io.kind() == std::io::ErrorKind::NotFound => not_installed(),
        Error::Command(msg) if is_auth_failure(&msg) => setup_needed(),
        other => other,
    }
}

fn is_auth_failure(msg: &str) -> bool {
    msg.starts_with("exit status: 4")
        || msg.contains("gh auth login")
        || msg.contains("not logged in")
        || msg.contains("authentication required")
}

fn not_installed() -> Error {
    Error::SetupNeeded {
        tool: "gh".into(),
        hint: "gh not found on PATH, /opt/homebrew/bin, /usr/local/bin, ~/.local/bin, ~/bin \
               or the login shell PATH: install the GitHub CLI (brew install gh)"
            .into(),
    }
}

pub(crate) fn setup_needed() -> Error {
    Error::SetupNeeded {
        tool: "gh".into(),
        hint: "gh is not signed in: the user runs `gh auth login`".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_binary_is_setup_needed() {
        let r = ProcessRunner {
            bin: "/nonexistent/gh".into(),
            timeout: Duration::from_secs(1),
        };
        let e = r.run(&["--version"]).unwrap_err();
        assert!(matches!(e, Error::SetupNeeded { ref tool, .. } if tool == "gh"));
    }

    #[test]
    fn auth_failures_are_setup_needed() {
        for msg in [
            "exit status: 4: To get started with GitHub CLI, please run:  gh auth login",
            "exit status: 1: You are not logged into any GitHub hosts. Run gh auth login",
        ] {
            assert!(matches!(
                classify(Error::Command(msg.into())),
                Error::SetupNeeded { .. }
            ));
        }
    }

    #[test]
    fn other_failures_pass_through() {
        let e = classify(Error::Command("exit status: 1: HTTP 502".into()));
        assert!(matches!(e, Error::Command(_)));
        let e = classify(Error::Timeout(Duration::from_secs(1)));
        assert!(matches!(e, Error::Timeout(_)));
    }

    #[test]
    fn real_process_runner_is_bounded() {
        // `sh` stands in for gh: proves the timeout reaches the child.
        let r = ProcessRunner {
            bin: "sh".into(),
            timeout: Duration::from_millis(100),
        };
        let e = r.run(&["-c", "sleep 5"]).unwrap_err();
        assert!(matches!(e, Error::Timeout(_)));
    }
}
