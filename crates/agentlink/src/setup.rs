//! The handshake: everything the "Connect your local agent" button and `daily setup` produce.
//!
//! - `~/.daily/SETUP.md`: step-by-step instructions for the agent (English; agents read English
//!   best, and the prompt itself is bilingual).
//! - `~/.daily/setup.json`: the same, machine-readable (CLI, socket, methods, sources, permissions).
//! - A short prompt (Swedish + English) for the clipboard.
//! - Open-agent actions: open Terminal running `claude` with the prompt, or copy it for any other
//!   agent (Codex, Grok Bot, …).
//!
//! Nothing written here contains secrets; paths under the home directory are written as `~/…`.

use crate::permissions;
use crate::protocol::METHODS;
use daily_core::{Result, SourceKind, process};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const SETUP_MD: &str = "SETUP.md";
pub const SETUP_JSON: &str = "setup.json";
/// Bumped when the meaning of setup.json changes.
pub const SETUP_SCHEMA: u32 = 1;

/// `~/.daily` (overridable with `DAILY_HOME`).
pub fn setup_dir() -> PathBuf {
    if let Some(d) = std::env::var_os("DAILY_HOME") {
        return PathBuf::from(d);
    }
    home_dir().join(".daily")
}

pub fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
}

/// Show a path under `home` as `~/…`.
pub fn tilde_in(p: &Path, home: &Path) -> String {
    if !home.as_os_str().is_empty()
        && let Ok(rest) = p.strip_prefix(home)
    {
        return if rest.as_os_str().is_empty() {
            "~".to_owned()
        } else {
            format!("~/{}", rest.display())
        };
    }
    p.display().to_string()
}

/// Show a path under `$HOME` as `~/…` (never print absolute home paths).
pub fn tilde(p: &Path) -> String {
    tilde_in(p, &home_dir())
}

/// Quote for a POSIX shell (single quotes; `~/` kept outside the quotes so it still expands).
pub fn shell_quote(s: &str) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || "/._-+=:,@%".contains(c);
    if let Some(rest) = s.strip_prefix("~/") {
        if rest.chars().all(safe) {
            return s.to_owned();
        }
        return format!("~/{}", shell_quote(rest));
    }
    if !s.is_empty() && s.chars().all(safe) {
        return s.to_owned();
    }
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// How the agent should invoke the CLI: the bare name when the binary's directory is on `PATH`,
/// otherwise its (`~`-shortened, shell-quoted) path.
pub fn cli_command(exe: &Path, path_env: Option<&std::ffi::OsStr>, home: &Path) -> String {
    let name = exe
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "daily".into());
    let on_path = exe
        .parent()
        .is_some_and(|dir| path_env.is_some_and(|p| std::env::split_paths(p).any(|d| d == dir)));
    if on_path || exe.parent().is_none_or(|d| d.as_os_str().is_empty()) {
        name
    } else {
        shell_quote(&tilde_in(exe, home))
    }
}

/// The CLI command for the current process.
pub fn current_cli() -> String {
    match std::env::current_exe() {
        Ok(exe) => cli_command(&exe, std::env::var_os("PATH").as_deref(), &home_dir()),
        Err(_) => "daily".into(),
    }
}

/// The short prompt the user pastes into their agent (Swedish first, then English).
pub fn setup_prompt(cli: &str, setup_dir_display: &str) -> String {
    format!(
        "Sätt upp min Daily-app (lokal macOS-app): kör `{cli} setup`, läs {setup_dir_display}/{SETUP_MD} och följ den. \
Koppla källorna Mejl, Kalender, GitHub (gh) och AI (claude CLI), be mig klicka Tillåt där macOS kräver det, \
och kör `{cli} status` tills allt är grönt.\n\n\
Set up my Daily app (a local macOS app): run `{cli} setup`, read {setup_dir_display}/{SETUP_MD} and follow it. \
Configure the sources Mail, Calendar, GitHub (gh) and AI (claude CLI), ask me to click Allow where macOS \
requires it, then run `{cli} status` until everything is green."
    )
}

/// The full instructions an agent follows to set Daily up.
pub fn setup_markdown(cli: &str, socket_display: &str) -> String {
    let mut methods = String::new();
    for m in METHODS.iter().filter(|m| !m.name.starts_with("update.")) {
        methods.push_str(&format!("- `{}`: {}\n", m.name, m.description));
    }
    format!(
        r#"# Connect Daily to this Mac

You are the user's local agent. Daily is a local macOS app with no logins,
API keys or OAuth. You configure its sources with the `daily` CLI once; after
that Daily syncs on its own, without you. Everything stays on this machine and
Daily only reads (Mail, Calendar, GitHub). Every CLI command takes `--json`.

CLI: `{cli}`

## Steps

1. `{cli} status`: see what is configured. The `next_steps` field lists
   what is left, in order.
2. **GitHub**: check `gh auth status` succeeds (exit code only; never print
   tokens). If it fails, ask the user to run `gh auth login` themselves.
   Then `{cli} sources enable github` and `{cli} sources test github`.
3. **AI**: check the `claude` CLI is installed and signed in
   (`claude -p "ping" --output-format json` returns JSON). Then
   `{cli} sources enable ai` and `{cli} sources test ai`.
4. **Calendar**: `{cli} sources enable calendar`. macOS then shows a
   Calendar access prompt for Daily: ask the user to click **Allow**.
   If it was denied earlier, run `{cli} permissions request calendar`
   (opens System Settings) and ask the user to turn Daily on.
5. **Mail**: Daily reads the local Mail store read-only and needs **Full Disk
   Access**. Run `{cli} permissions request full_disk_access` (opens
   System Settings > Privacy & Security > Full Disk Access) and ask the user to
   add and enable the app named by `{cli} permissions` (`binary`), then
   restart Daily. Then `{cli} sources enable mail` and
   `{cli} sources test mail`.
6. `{cli} sync`, then repeat `{cli} status` until every source is
   `ok` (`ready: true`). Fix what `next_steps` says.
7. `{cli} setup --complete`: Daily leaves the first-run screen.
8. Tell the user which sources are connected.

## Rules

- macOS privacy prompts (TCC) must be clicked by the user. Never try to bypass
  them, edit TCC databases or script clicks; ask the user.
- Never read, print or store secrets, tokens or keys (gh, claude, keychains).
- Do not print mail or calendar content; counts and states are enough.
- Daily is read-only; do not change Mail, Calendar or GitHub data.

## Control interface (optional)

The CLI talks to the running app over a unix socket at `{socket_display}`
(owner-only, no network). You can also speak JSON-RPC 2.0 there, one object
per line, e.g. `{{"jsonrpc":"2.0","id":1,"method":"status"}}`, or run
`{cli} mcp` as a stdio MCP server exposing the same tools. Methods:

{methods}"#
    )
}

/// The machine-readable twin of SETUP.md.
pub fn setup_json(cli: &str, setup_dir_display: &str, socket_display: &str) -> Value {
    let sources: Vec<Value> = SourceKind::ALL
        .iter()
        .map(|k| {
            let (needs, check): (Vec<&str>, &str) = match k {
                SourceKind::Mail => (vec!["full_disk_access"], "Mail store readable"),
                SourceKind::Calendar => (vec!["calendar"], "EventKit access granted"),
                SourceKind::Github => (vec![], "gh auth status"),
                SourceKind::Ai => (vec![], "claude CLI installed and signed in"),
            };
            json!({
                "id": k.as_str(),
                "label": k.label_sv(),
                "permissions": needs,
                "check": check,
                "enable": format!("{cli} sources enable {k}"),
                "test": format!("{cli} sources test {k}"),
            })
        })
        .collect();
    let perms: Vec<Value> = permissions::ALL
        .iter()
        .map(|p| {
            json!({
                "id": serde_json::to_value(p).unwrap_or(Value::Null),
                "name": p.to_string(),
                "user_action_required": true,
                "request": format!("{cli} permissions request {}", serde_json::to_value(p).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()),
            })
        })
        .collect();
    let methods: Vec<Value> = METHODS
        .iter()
        .map(|m| json!({ "name": m.name, "description": m.description, "params": (m.params_schema)() }))
        .collect();
    json!({
        "schema": SETUP_SCHEMA,
        "app": "Daily",
        "version": env!("CARGO_PKG_VERSION"),
        "cli": cli,
        "setup_md": format!("{setup_dir_display}/{SETUP_MD}"),
        "socket": socket_display,
        "protocol": "json-rpc 2.0 or {\"cmd\":…} lines over a unix socket; `daily mcp` for MCP over stdio",
        "steps": [
            format!("{cli} status"),
            format!("{cli} sources enable github"),
            format!("{cli} sources enable ai"),
            format!("{cli} sources enable calendar"),
            format!("{cli} permissions request full_disk_access"),
            format!("{cli} sources enable mail"),
            format!("{cli} sync"),
            format!("{cli} status"),
            format!("{cli} setup --complete"),
        ],
        "done_when": "status.ready == true and status.setup_complete == true",
        "sources": sources,
        "permissions": perms,
        "methods": methods,
    })
}

/// Result of [`handshake`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Handshake {
    /// `~/…` form, for display.
    pub setup_file: String,
    pub setup_json: String,
    pub cli: String,
    pub prompt: String,
    pub copied: bool,
}

/// Paths shown to the agent, as `~/…`.
struct Shown {
    dir: String,
    socket: String,
}

fn shown(dir: &Path, home: &Path) -> Shown {
    Shown {
        dir: tilde_in(dir, home),
        socket: tilde_in(&dir.join(crate::server::SOCKET_NAME), home),
    }
}

/// Write SETUP.md and setup.json into `dir` (0700 when created). Does not touch the clipboard.
pub fn write_setup_files(dir: &Path, cli: &str, home: &Path) -> Result<Handshake> {
    crate::server::ensure_private_dir(dir)?;
    let s = shown(dir, home);
    write_atomic(
        &dir.join(SETUP_MD),
        setup_markdown(cli, &s.socket).as_bytes(),
    )?;
    let j = serde_json::to_vec_pretty(&setup_json(cli, &s.dir, &s.socket))?;
    write_atomic(&dir.join(SETUP_JSON), &j)?;
    Ok(Handshake {
        setup_file: format!("{}/{SETUP_MD}", s.dir),
        setup_json: format!("{}/{SETUP_JSON}", s.dir),
        cli: cli.to_owned(),
        prompt: setup_prompt(cli, &s.dir),
        copied: false,
    })
}

/// The button: write the setup files and copy the prompt to the clipboard.
pub fn handshake(dir: &Path, cli: &str) -> Result<Handshake> {
    let mut hs = write_setup_files(dir, cli, &home_dir())?;
    hs.copied = copy_to_clipboard(&hs.prompt).is_ok();
    Ok(hs)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

/// Copy text with `pbcopy` (bounded).
pub fn copy_to_clipboard(text: &str) -> Result<()> {
    process::run(
        std::process::Command::new("/usr/bin/pbcopy"),
        Some(text.as_bytes()),
        Duration::from_secs(2),
    )
    .map(|_| ())
}

// ---------------------------------------------------------------------------
// Open-agent actions
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentTarget {
    /// Open Terminal running `claude` with the prompt.
    ClaudeCode,
    /// Copy the prompt for Codex.
    Codex,
    /// Copy the prompt for Grok Bot.
    GrokBot,
}

impl AgentTarget {
    pub const ALL: [AgentTarget; 3] = [Self::ClaudeCode, Self::Codex, Self::GrokBot];

    pub fn label(self) -> &'static str {
        match self {
            Self::ClaudeCode => "Open Claude Code in Terminal",
            Self::Codex => "Copy for Codex",
            Self::GrokBot => "Copy for Grok Bot",
        }
    }
}

/// What an open-agent action did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentOpened {
    Terminal,
    Copied,
}

pub const LAUNCHER: &str = "connect-claude.command";

/// The `.command` file Terminal runs for [`AgentTarget::ClaudeCode`]: starts `claude` with the
/// prompt in the home directory, or explains what is missing.
pub fn claude_launcher(prompt: &str) -> String {
    format!(
        "#!/bin/zsh -l\n\
# Written by Daily (\"Connect your local agent\"). Safe to delete.\n\
cd ~ || exit 1\n\
if ! command -v claude >/dev/null 2>&1; then\n  \
echo 'Claude Code (claude) was not found on PATH. Install it, or paste the prompt into your agent.'\n  \
exit 1\n\
fi\n\
exec claude {}\n",
        shell_quote(prompt)
    )
}

/// Run an open-agent action. Opening Terminal uses `open -a Terminal <file.command>`, which needs
/// no Automation permission.
pub fn open_agent(target: AgentTarget, dir: &Path, prompt: &str) -> Result<AgentOpened> {
    match target {
        AgentTarget::ClaudeCode => {
            crate::server::ensure_private_dir(dir)?;
            let file = dir.join(LAUNCHER);
            std::fs::write(&file, claude_launcher(prompt))?;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o700))?;
            let mut cmd = std::process::Command::new("/usr/bin/open");
            cmd.args(["-a", "Terminal"]).arg(&file);
            process::run(cmd, None, Duration::from_secs(10))?;
            Ok(AgentOpened::Terminal)
        }
        AgentTarget::Codex | AgentTarget::GrokBot => {
            copy_to_clipboard(prompt)?;
            Ok(AgentOpened::Copied)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("dl-setup-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        p
    }

    #[test]
    fn setup_markdown_covers_the_flow() {
        let md = setup_markdown("daily", "~/.daily/daily.sock");
        for needle in [
            "daily setup --complete",
            "daily sources enable github",
            "daily sources enable ai",
            "daily sources enable calendar",
            "daily sources enable mail",
            "daily permissions request full_disk_access",
            "daily status",
            "Full Disk Access",
            "click **Allow**",
            "Never try to bypass",
            "Never read, print or store secrets",
            "~/.daily/daily.sock",
            "`sources.configure`",
            "`permissions.request`",
            "`setup.complete`",
            "daily mcp",
        ] {
            assert!(md.contains(needle), "SETUP.md misses {needle:?}");
        }
        assert!(
            !md.contains("`update."),
            "update methods are not part of setup"
        );
    }

    #[test]
    fn prompt_is_bilingual_and_short() {
        let p = setup_prompt("daily", "~/.daily");
        assert!(p.contains("Sätt upp min Daily-app"));
        assert!(p.contains("Set up my Daily app"));
        assert!(p.contains("~/.daily/SETUP.md"));
        assert!(p.contains("`daily setup`"));
        assert!(p.contains("`daily status`"));
        assert!(p.len() < 800);
    }

    #[test]
    fn written_files_have_no_home_paths_and_are_private() {
        let home = tmp("home");
        let dir = home.join(".daily");
        let exe = home.join("bin dir/daily");
        let cli = cli_command(&exe, None, &home);
        assert_eq!(cli, "~/'bin dir/daily'");
        let hs = write_setup_files(&dir, &cli, &home).unwrap();
        assert_eq!(hs.setup_file, "~/.daily/SETUP.md");
        assert_eq!(hs.setup_json, "~/.daily/setup.json");
        assert!(!hs.copied);
        let home_s = home.to_string_lossy().into_owned();
        for f in [SETUP_MD, SETUP_JSON] {
            let p = dir.join(f);
            let body = std::fs::read_to_string(&p).unwrap();
            assert!(!body.contains(&home_s), "{f} embeds an absolute home path");
            assert_eq!(
                std::fs::metadata(&p).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        assert_eq!(
            std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let j: Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join(SETUP_JSON)).unwrap()).unwrap();
        assert_eq!(j["schema"], SETUP_SCHEMA);
        assert_eq!(j["socket"], "~/.daily/daily.sock");
        assert_eq!(j["sources"].as_array().unwrap().len(), 4);
        assert_eq!(j["permissions"].as_array().unwrap().len(), 3);
        assert_eq!(
            j["permissions"][1]["request"],
            "~/'bin dir/daily' permissions request full_disk_access"
        );
        assert_eq!(j["methods"].as_array().unwrap().len(), METHODS.len());
        // Rewriting is idempotent (atomic replace).
        write_setup_files(&dir, &cli, &home).unwrap();
        let _ = std::fs::remove_dir_all(home);
    }

    #[test]
    fn cli_command_prefers_bare_name_on_path() {
        let home = Path::new("/h");
        let exe = Path::new("/h/.local/bin/daily");
        let path = std::ffi::OsString::from("/usr/bin:/h/.local/bin");
        assert_eq!(cli_command(exe, Some(&path), home), "daily");
        assert_eq!(cli_command(exe, None, home), "~/.local/bin/daily");
        assert_eq!(
            cli_command(
                Path::new("/Applications/Daily.app/Contents/MacOS/daily"),
                None,
                home
            ),
            "/Applications/Daily.app/Contents/MacOS/daily"
        );
    }

    #[test]
    fn quoting() {
        assert_eq!(shell_quote("daily"), "daily");
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
        assert_eq!(shell_quote(""), "''");
        assert_eq!(shell_quote("~/a b"), "~/'a b'");
        assert_eq!(tilde_in(Path::new("/h"), Path::new("/h")), "~");
        assert_eq!(tilde_in(Path::new("/x/y"), Path::new("/h")), "/x/y");
    }

    #[test]
    fn launcher_runs_claude_with_quoted_prompt() {
        let s = claude_launcher("run `daily setup`; it's fine $(nope)");
        assert!(s.starts_with("#!/bin/zsh -l\n"));
        assert!(s.contains(r"exec claude 'run `daily setup`; it'\''s fine $(nope)'"));
        assert!(s.contains("command -v claude"));
    }
}
