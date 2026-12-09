//! The `daily` control CLI an agent uses:
//! `nod setup|status|sources|ingest|permissions|sync|update|mcp`, each with `--json`.
//!
//! Every command becomes one [`Request`]. It goes to the running app over the unix socket
//! (`~/.nod/nod.sock`); when the app is not running it is handled directly on the store.
//! `nod mcp` serves the same requests as MCP tools over stdio.

use crate::{link, runtime};
use clap::{Parser, Subcommand, ValueEnum};
use daily_agentlink::{Request, Response, UpdateAction};
use daily_core::{Permission, ProviderId, SourceKind, SourceState};
use daily_store::Store;
use serde_json::{Value, json};
use std::process::ExitCode;
use std::time::Duration;

#[derive(Parser)]
#[command(name = "nod", version = daily_updater::CURRENT_VERSION, about = "nod: the command line of Quest! (a nod is enough, then it gets done).")]
pub struct Cli {
    /// Print machine-readable JSON instead of text.
    #[arg(long, global = true)]
    pub json: bool,
    /// Open the window, print the time to first frame, and exit.
    #[arg(long)]
    pub bench_startup: bool,
    /// Cycle pages, palette and boot motion every frame; print frame-time p50/p99 and exit.
    #[arg(long)]
    pub bench_anim: bool,
    #[command(subcommand)]
    pub cmd: Option<Cmd>,
}

#[derive(Subcommand)]
pub enum Cmd {
    /// Agent handshake: write ~/.nod/SETUP.md and setup.json, print the setup prompt.
    Setup {
        /// Mark setup as done (the agent runs this last).
        #[arg(long)]
        complete: bool,
        /// Also copy the prompt to the clipboard.
        #[arg(long)]
        copy: bool,
    },
    /// App, source, permission and update status, with the next setup steps.
    Status,
    /// List, enable, disable or test sources (mail, calendar, github, ai).
    Sources {
        #[command(subcommand)]
        action: Option<SourcesCmd>,
    },
    /// Push data the agent fetched (schema v1): `nod ingest mail|calendar|arc|agent|matters|memory --json <file|->`.
    Ingest {
        #[arg(value_enum)]
        feed: FeedArg,
        /// The JSON payload: a file path, or `-` for stdin (default).
        #[arg(value_name = "FILE|-", default_value = "-")]
        input: String,
    },
    /// macOS privacy permissions (only for the macos-local provider): check, or request one.
    Permissions {
        #[command(subcommand)]
        action: Option<PermissionsCmd>,
    },
    /// Sync now (all sources, or one).
    Sync { source: Option<SourceKind> },
    /// Self-update control.
    Update {
        #[arg(value_enum, default_value = "status")]
        action: UpdateCmd,
    },
    /// The user's agent webhook: config, secret and outbox (counts only).
    Agent {
        #[command(subcommand)]
        action: Option<AgentCmd>,
    },
    /// Desktop notifications and the dock badge for agent requests: on, off or status.
    Notifications {
        #[arg(value_enum, default_value = "status")]
        action: NotifyCmd,
    },
    /// Per-matter memory (decisions and facts) and the Act chat, stored on this Mac.
    Memory {
        #[command(subcommand)]
        action: MemoryCmd,
    },
    /// Serve the control tools as an MCP server over stdio.
    Mcp,
    /// Internal: the post-update watchdog, run from the previous bundle.
    #[command(name = "__update-watchdog", hide = true)]
    UpdateWatchdog {
        #[arg(long)]
        version: String,
        #[arg(long)]
        parent: Option<u32>,
    },
    /// Development helpers.
    #[command(hide = true)]
    Dev {
        #[command(subcommand)]
        action: DevCmd,
    },
}

#[derive(Subcommand)]
pub enum SourcesCmd {
    List,
    /// Turn a source on. Mail and calendar default to the agent-bridge provider.
    Enable {
        source: SourceKind,
        /// mail/calendar: agent-bridge (default, the agent pushes data) or macos-local.
        #[arg(long, value_enum)]
        provider: Option<ProviderArg>,
    },
    Disable {
        source: SourceKind,
    },
    /// Same as `enable`, or `--disable`.
    Configure {
        source: SourceKind,
        #[arg(long)]
        disable: bool,
        #[arg(long, value_enum)]
        provider: Option<ProviderArg>,
        /// arc: the Arc base URL pushed links must start with (`https://<host>/`).
        #[arg(long, value_name = "URL")]
        base_url: Option<String>,
        /// mail: your own address (repeat for several; replaces the list). Stays on this Mac;
        /// Nod never proposes a reply you already sent.
        #[arg(long, value_name = "EMAIL")]
        me: Vec<String>,
        /// mail: forget your addresses.
        #[arg(long)]
        clear_me: bool,
    },
    /// Check a source can work (tool signed in, permission granted). Exit code 1 if not.
    Test {
        source: SourceKind,
    },
}

#[derive(Subcommand)]
pub enum PermissionsCmd {
    Check,
    /// Show the macOS prompt or open the System Settings pane.
    Request {
        #[arg(value_enum)]
        permission: PermArg,
    },
}

#[derive(Clone, Copy, ValueEnum)]
pub enum PermArg {
    Calendar,
    #[value(name = "full_disk_access", alias = "full-disk-access", alias = "fda")]
    FullDiskAccess,
    Automation,
}

impl From<PermArg> for Permission {
    fn from(p: PermArg) -> Self {
        match p {
            PermArg::Calendar => Permission::Calendar,
            PermArg::FullDiskAccess => Permission::FullDiskAccess,
            PermArg::Automation => Permission::Automation,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub enum ProviderArg {
    AgentBridge,
    MacosLocal,
}

impl From<ProviderArg> for ProviderId {
    fn from(p: ProviderArg) -> Self {
        match p {
            ProviderArg::AgentBridge => ProviderId::AgentBridge,
            ProviderArg::MacosLocal => ProviderId::MacosLocal,
        }
    }
}

#[derive(Clone, Copy, ValueEnum)]
pub enum FeedArg {
    Mail,
    Calendar,
    /// Arc projects and sites.
    Arc,
    /// The agent's results for requests Nod sent to its webhook.
    Agent,
    /// What is going on: matters abstracted by the agent (Nod's home).
    Matters,
    /// Decisions and facts per matter (schema 1, merge).
    Memory,
    /// Declare which sources exist (Settings > Sources, matter chips).
    Sources,
    /// Generic evidence items of one declared source.
    Items,
}

#[derive(Subcommand)]
pub enum MemoryCmd {
    /// A matter's decisions, facts and chat turns (counts; the texts with --json).
    Show { matter_id: String },
}

#[derive(Subcommand)]
pub enum AgentCmd {
    /// Connection, auth mode, where the secret is, outbox depth and last delivery.
    Status,
    /// Connect your agent: webhook URL + auth. The secret goes to the Keychain only.
    Connect {
        /// The agent's webhook URL (https; http only to localhost).
        #[arg(long)]
        url: String,
        /// `hmac`: signature headers. `header`: a custom header carrying the secret.
        #[arg(long, value_enum, default_value = "hmac")]
        auth: AuthArg,
        /// The header name for `--auth header` (e.g. Authorization).
        #[arg(long)]
        header_name: Option<String>,
        /// The agent's name, shown in the app.
        #[arg(long)]
        name: Option<String>,
        /// Read the secret (HMAC key or header value) from stdin.
        #[arg(
            long,
            conflicts_with = "generate_secret",
            required_unless_present = "generate_secret"
        )]
        secret_stdin: bool,
        /// Generate an HMAC secret and print it once (give it to your agent).
        #[arg(long)]
        generate_secret: bool,
    },
    /// Forget the agent: agent.json and the Keychain item.
    Disconnect,
    /// Pair with a connection link's code (run by the agent on this Mac). hmac: Nod makes the
    /// secret and prints it once; header mode: the header value comes on stdin.
    /// Pair with a connection link's code, read from stdin (`--code-stdin`).
    ///
    /// stdin: line 1 = the code (or the whole link); with `--secret-stdin` too, line 2 = the
    /// secret. With only `--secret-stdin` (deprecated positional code), stdin is the secret.
    #[command(verbatim_doc_comment)]
    Pair {
        /// Deprecated (0.7.0): the code as an argument is visible in the process list. Use
        /// --code-stdin.
        #[arg(conflicts_with = "code_stdin", required_unless_present = "code_stdin")]
        code: Option<String>,
        /// Read the code (or the whole link) from stdin, line 1.
        #[arg(long)]
        code_stdin: bool,
        /// The agent's webhook URL (https; http only to localhost).
        #[arg(long)]
        url: String,
        #[arg(long, value_enum, default_value = "hmac")]
        auth: AuthArg,
        /// The header name for `--auth header` (e.g. Authorization).
        #[arg(long)]
        header_name: Option<String>,
        /// The agent's name, shown in the app.
        #[arg(long)]
        name: Option<String>,
        /// Read the secret from stdin (line 2 with --code-stdin; required for header mode;
        /// hmac generates one otherwise).
        #[arg(long)]
        secret_stdin: bool,
    },
    /// Print a new one-time connection link (valid 15 minutes; the previous one stops working).
    Link,
    /// Send one connection test (`kind: ping`) now and show ok / HTTP status / latency.
    Ping,
    /// Outbox counts (pending, retrying, delivered, marks waiting).
    Outbox,
    /// Send one signed test request to the webhook now (exit code 1 if it is not delivered).
    Test,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum AuthArg {
    Hmac,
    Header,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum NotifyCmd {
    On,
    Off,
    Status,
}

#[derive(Clone, Copy, ValueEnum)]
pub enum UpdateCmd {
    Check,
    Install,
    Status,
    Rollback,
}

#[derive(Subcommand)]
pub enum DevCmd {
    /// Fill the cache with fictional fixture data and mark setup done.
    SeedFixtures {
        /// Also add this many fictional mails (list/scroll benchmarks).
        #[arg(long, default_value_t = 0)]
        mail: usize,
    },
    /// Clear setup state (back to the first-run screen).
    Reset,
    /// Development builds: run the background runtime (sync, agent delivery, control socket)
    /// without a window, until killed (scripts/clean-e2e.sh).
    Headless,
    /// Development builds: queue a request to the agent as the UI would.
    Request {
        /// Only `do_it` for now.
        kind: String,
        #[arg(long)]
        matter: String,
        #[arg(long)]
        step: Option<String>,
    },
}

fn auth_mode(
    auth: AuthArg,
    header_name: Option<String>,
) -> daily_core::Result<daily_connection::AuthMode> {
    match (auth, header_name) {
        (AuthArg::Hmac, None) => Ok(daily_connection::AuthMode::Hmac),
        (AuthArg::Header, Some(name)) => Ok(daily_connection::AuthMode::Header { name }),
        (AuthArg::Hmac, Some(_)) => Err(daily_core::Error::Parse(
            "--header-name is only for --auth header".into(),
        )),
        (AuthArg::Header, None) => Err(daily_core::Error::Parse(
            "--auth header needs --header-name (e.g. Authorization)".into(),
        )),
    }
}

/// A secret from stdin (never argv), at most 8 KiB.
fn read_secret_stdin() -> daily_core::Result<String> {
    use std::io::Read;
    let mut s = String::new();
    std::io::stdin().take(8192).read_to_string(&mut s)?;
    Ok(s)
}

/// What a command printed, and whether it succeeded.
struct Out {
    value: Value,
    ok: bool,
    kind: Kind,
}

#[derive(Clone, Copy)]
enum Kind {
    Status,
    Sources,
    Permissions,
    Test,
    Setup,
    Ingest,
    Agent,
    Link,
    Other,
}

pub fn run(cli: Cli, cmd: Cmd) -> ExitCode {
    if matches!(cmd, Cmd::Mcp) {
        let stdin = std::io::stdin().lock();
        let stdout = std::io::stdout().lock();
        return match daily_agentlink::mcp::serve(stdin, stdout, &|r| to_response(dispatch(r))) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("nod mcp: {e}");
                ExitCode::FAILURE
            }
        };
    }
    match run_cmd(cmd, cli.json) {
        Ok(out) => {
            if cli.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&out.value).unwrap_or_default()
                );
            } else {
                print!("{}", render(out.kind, &out.value));
            }
            if out.ok {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(e) => {
            if cli.json {
                println!("{}", json!({ "ok": false, "error": e.to_string() }));
            } else {
                eprintln!("daily: {e}");
            }
            ExitCode::FAILURE
        }
    }
}

fn to_response(r: daily_core::Result<Value>) -> Response {
    match r {
        Ok(v) => Response::ok(v),
        Err(e) => Response::err(e.to_string()),
    }
}

/// Ask the running app; `None` if it is not running.
fn ask_app(req: &Request) -> Option<daily_core::Result<Value>> {
    let resp =
        daily_agentlink::request(&runtime::socket_path(), req, Duration::from_secs(15)).ok()?;
    Some(if resp.ok {
        Ok(resp.data)
    } else {
        Err(daily_core::Error::Command(resp.error.unwrap_or_default()))
    })
}

fn open_store() -> daily_core::Result<Store> {
    Store::open(&daily_store::default_path())
}

/// The running app if there is one, else the store directly.
pub fn dispatch(req: Request) -> daily_core::Result<Value> {
    if matches!(req, Request::Update { .. }) {
        return dispatch_update(req);
    }
    ask_app(&req).unwrap_or_else(|| direct(req))
}

/// Updates fall back to working locally only when no app listens at all: an
/// app that cut the reply short is restarting into the update, and a second,
/// local install would swap the new version over itself.
fn dispatch_update(req: Request) -> daily_core::Result<Value> {
    let reply = daily_agentlink::request(&runtime::socket_path(), &req, Duration::from_secs(15));
    match reply {
        Ok(r) if r.ok => Ok(r.data),
        Ok(r) => Err(daily_core::Error::Command(r.error.unwrap_or_default())),
        Err(daily_core::Error::Io(e))
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
            ) =>
        {
            direct(req)
        }
        Err(e) => Err(daily_core::Error::Command(format!(
            "the running app did not answer ({e}); it may be restarting into an update, see `nod update status`"
        ))),
    }
}

/// Handle a request without the app (it is not running).
fn direct(req: Request) -> daily_core::Result<Value> {
    match req {
        Request::Status => {
            runtime::status_json(&open_store()?, &daily_updater::UpdateState::Idle, false)
        }
        Request::Sources => crate::ingest::sources_json(&open_store()?),
        Request::SetSource {
            source,
            enabled,
            provider,
            base_url,
            me,
        } => {
            let (s, _) = link::configure(
                &mut open_store()?,
                source,
                enabled,
                provider,
                base_url.as_deref(),
                me.as_deref(),
            )?;
            Ok(serde_json::to_value(s)?)
        }
        Request::IngestArc { batch } => {
            crate::ingest::ingest(&mut open_store()?, SourceKind::Arc, &batch, &|_| {})
        }
        Request::IngestAgent { batch } => {
            crate::ingest::ingest_agent(&open_store()?, &batch, &|_| {})
        }
        Request::IngestMatters { batch } => {
            crate::ingest::ingest_matters(&mut open_store()?, &batch, &|_| {})
        }
        Request::IngestSources { batch } => {
            crate::ingest::ingest_sources(&mut open_store()?, &batch, &|_| {})
        }
        Request::IngestItems { batch } => {
            crate::ingest::ingest_items(&mut open_store()?, &batch, &|_| {})
        }
        Request::PairStart => crate::connect::pair_start(),
        Request::PairStatus => crate::connect::pair_status(),
        // No app: queued in the outbox; the app delivers it when it starts.
        Request::DevRequest {
            kind,
            matter_id,
            step_id,
        } => crate::devtools::request(&kind, matter_id, step_id),
        Request::AgentStatus => {
            let mut v = crate::agent::status_json(&open_store()?)?;
            v["app_running"] = json!(false);
            Ok(v)
        }
        Request::TestSource { source } => {
            let store = open_store()?;
            match link::bridge_test(&store, source)? {
                Some(v) => Ok(v),
                None => link::test_source_json(source, &store.source_statuses()?),
            }
        }
        Request::Permissions => {
            let store = open_store()?;
            Ok(link::permissions_json(
                &store,
                &store.source_statuses()?,
                false,
            ))
        }
        Request::IngestMail { batch } => {
            crate::ingest::ingest(&mut open_store()?, SourceKind::Mail, &batch, &|_| {})
        }
        Request::IngestCalendar { batch } => {
            crate::ingest::ingest(&mut open_store()?, SourceKind::Calendar, &batch, &|_| {})
        }
        Request::RequestPermission { permission } => {
            link::request_permission(permission, &open_store()?.source_statuses()?, None)
        }
        Request::Sync { source } => {
            let mut store = open_store()?;
            let req = source.map_or(runtime::SyncRequest::All, runtime::SyncRequest::One);
            let mut tasks = runtime::sync::tasks(runtime::fixtures_mode(), None);
            runtime::sync::run_pass(&mut store, &mut tasks, req, &|_| {})?;
            Ok(serde_json::to_value(store.source_statuses()?)?)
        }
        Request::SetupComplete => {
            open_store()?.set_setup_complete(true)?;
            Ok(json!({ "setup_complete": true, "app_running": false }))
        }
        Request::Update { action } => {
            // No app running: do the work here (no relaunch).
            let u = daily_updater::Updater::from_env(daily_store::data_dir());
            let mut out = json!({ "app_running": false });
            match action {
                UpdateAction::Status => {}
                UpdateAction::Check => out["update"] = json!(runtime::update::check_update(&u)),
                UpdateAction::Install => out["installed"] = json!(u.install_now()?),
                UpdateAction::Rollback => {
                    let (from, to) = u.rollback()?;
                    out["rolled_back"] = json!({ "from": from, "to": to });
                }
            }
            out["details"] = u.status();
            Ok(out)
        }
    }
}

fn run_cmd(cmd: Cmd, as_json: bool) -> daily_core::Result<Out> {
    let out = |kind, value| Out {
        value,
        ok: true,
        kind,
    };
    Ok(match cmd {
        Cmd::Setup { complete: true, .. } => out(Kind::Other, dispatch(Request::SetupComplete)?),
        Cmd::Setup {
            complete: false,
            copy,
        } => {
            let cli = daily_agentlink::current_cli();
            let mut hs = daily_agentlink::setup::write_setup_files(
                &daily_agentlink::setup_dir(),
                &cli,
                &daily_agentlink::setup::home_dir(),
            )?;
            if copy {
                hs.copied = daily_agentlink::copy_to_clipboard(&hs.prompt).is_ok();
            }
            // Lets a running app know an agent is here (moves the first-run screen along).
            let status = dispatch(Request::Status).ok();
            let mut v = serde_json::to_value(&hs)?;
            if let (Some(o), Some(s)) = (v.as_object_mut(), status) {
                o.insert("app_running".into(), s["app_running"].clone());
                o.insert("next_steps".into(), s["next_steps"].clone());
            }
            out(Kind::Setup, v)
        }
        Cmd::Status => out(Kind::Status, dispatch(Request::Status)?),
        Cmd::Sources { action } => match action {
            None | Some(SourcesCmd::List) => out(Kind::Sources, dispatch(Request::Sources)?),
            Some(SourcesCmd::Enable { source, provider }) => {
                set_source(source, true, provider.map(Into::into), None, None)?
            }
            Some(SourcesCmd::Disable { source }) => set_source(source, false, None, None, None)?,
            Some(SourcesCmd::Configure {
                source,
                disable,
                provider,
                base_url,
                me,
                clear_me,
            }) => {
                let me = if clear_me {
                    Some(Vec::new())
                } else {
                    Some(me).filter(|m| !m.is_empty())
                };
                set_source(source, !disable, provider.map(Into::into), base_url, me)?
            }
            Some(SourcesCmd::Test { source }) => {
                let v = dispatch(Request::TestSource { source })?;
                Out {
                    ok: v["ok"] == true,
                    value: v,
                    kind: Kind::Test,
                }
            }
        },
        Cmd::Permissions { action } => match action {
            None | Some(PermissionsCmd::Check) => {
                out(Kind::Permissions, dispatch(Request::Permissions)?)
            }
            Some(PermissionsCmd::Request { permission }) => out(
                Kind::Other,
                dispatch(Request::RequestPermission {
                    permission: permission.into(),
                })?,
            ),
        },
        Cmd::Sync { source } => out(Kind::Other, dispatch(Request::Sync { source })?),
        Cmd::Ingest {
            feed: FeedArg::Memory,
            input,
        } => {
            let v = read_payload(&input)?;
            let b = daily_agentlink::ingest::parse_memory(&v)
                .map_err(|e| daily_core::Error::Parse(e.to_string()))?;
            out(
                Kind::Ingest,
                crate::memory::apply_batch(&b, chrono::Utc::now())?,
            )
        }
        Cmd::Memory {
            action: MemoryCmd::Show { matter_id },
        } => {
            let m = crate::memory::memory(&matter_id)?;
            let turns = crate::memory::thread(&matter_id);
            let mut v = json!({
                "matter_id": matter_id,
                "decisions": m.decisions.len(),
                "facts": m.facts.len(),
                "turns": turns.len(),
            });
            // The texts only as JSON, on request, to this terminal (never logged).
            if as_json {
                v["memory"] = serde_json::to_value(&m)?;
                v["thread"] = serde_json::to_value(&turns)?;
            }
            out(Kind::Other, v)
        }
        Cmd::Ingest { feed, input } => {
            let batch = read_payload(&input)?;
            let req = match feed {
                FeedArg::Mail => Request::IngestMail { batch },
                FeedArg::Calendar => Request::IngestCalendar { batch },
                FeedArg::Arc => Request::IngestArc { batch },
                FeedArg::Agent => Request::IngestAgent { batch },
                FeedArg::Matters => Request::IngestMatters { batch },
                FeedArg::Sources => Request::IngestSources { batch },
                FeedArg::Items => Request::IngestItems { batch },
                FeedArg::Memory => unreachable!("handled above"),
            };
            out(Kind::Ingest, dispatch(req)?)
        }
        Cmd::Agent {
            action: Some(AgentCmd::Test),
        } => {
            let v = crate::agent::test_delivery(&open_store()?)?;
            Out {
                ok: v["delivered"] == true,
                value: v,
                kind: Kind::Other,
            }
        }
        Cmd::Agent {
            action:
                Some(AgentCmd::Connect {
                    url,
                    auth,
                    header_name,
                    name,
                    secret_stdin,
                    generate_secret: _,
                }),
        } => {
            use crate::connect::{ConnectArgs, SecretSource};
            let auth = auth_mode(auth, header_name)?;
            let secret = if secret_stdin {
                SecretSource::Stdin(read_secret_stdin()?)
            } else {
                SecretSource::Generate
            };
            out(
                Kind::Other,
                crate::connect::connect(ConnectArgs {
                    url,
                    name,
                    auth,
                    secret,
                })?,
            )
        }
        Cmd::Agent {
            action: Some(AgentCmd::Disconnect),
        } => out(Kind::Other, crate::connect::disconnect()?),
        Cmd::Agent {
            action:
                Some(AgentCmd::Pair {
                    code,
                    code_stdin,
                    url,
                    auth,
                    header_name,
                    name,
                    secret_stdin,
                }),
        } => {
            let auth = auth_mode(auth, header_name)?;
            if code.is_some() {
                eprintln!(
                    "warning: a pairing code on the command line is visible to other processes; \
                     this form is deprecated, use `nod agent pair --code-stdin` (code on stdin)"
                );
            }
            let stdin = if code_stdin || secret_stdin {
                read_secret_stdin()?
            } else {
                String::new()
            };
            let (from_stdin, secret) =
                crate::connect::split_pair_stdin(&stdin, code_stdin, secret_stdin)?;
            let code = code.or(from_stdin).unwrap_or_default();
            let v = crate::connect::pair(crate::connect::PairArgs {
                code,
                url,
                name,
                auth,
                secret,
            })?;
            Out {
                ok: v["paired"] == true,
                value: v,
                kind: Kind::Other,
            }
        }
        Cmd::Agent {
            action: Some(AgentCmd::Link),
        } => {
            let v = dispatch(Request::PairStart)?;
            Out {
                ok: true,
                value: v,
                kind: Kind::Link,
            }
        }
        Cmd::Agent {
            action: Some(AgentCmd::Ping),
        } => {
            let v = crate::connect::ping()?;
            Out {
                ok: v["ok"] == true,
                value: v,
                kind: Kind::Other,
            }
        }
        Cmd::Agent { action } => {
            let v = dispatch(Request::AgentStatus)?;
            match action {
                Some(AgentCmd::Outbox) => out(Kind::Other, v["outbox"].clone()),
                _ => out(Kind::Agent, v),
            }
        }
        Cmd::Update { action } => {
            let action = match action {
                UpdateCmd::Check => UpdateAction::Check,
                UpdateCmd::Install => UpdateAction::Install,
                UpdateCmd::Status => UpdateAction::Status,
                UpdateCmd::Rollback => UpdateAction::Rollback,
            };
            out(Kind::Other, dispatch(Request::Update { action })?)
        }
        Cmd::Notifications { action } => {
            let store = open_store()?;
            match action {
                NotifyCmd::On => store.set_kv(daily_notify::SETTING_KEY, "on")?,
                NotifyCmd::Off => store.set_kv(daily_notify::SETTING_KEY, "off")?,
                NotifyCmd::Status => {}
            }
            out(Kind::Other, crate::notify::status_json(&store)?)
        }
        Cmd::Mcp => out(Kind::Other, Value::Null),
        Cmd::UpdateWatchdog { version, parent } => {
            let u = daily_updater::Updater::from_env(daily_store::data_dir());
            let res = daily_updater::health::watchdog(
                &u.cfg,
                &version.parse()?,
                parent,
                &daily_updater::health::launch,
            )?;
            out(Kind::Other, json!(res))
        }
        Cmd::Dev {
            action: DevCmd::Headless,
        } => {
            crate::devtools::headless()?;
            out(Kind::Other, json!({ "stopped": true }))
        }
        Cmd::Dev {
            action: DevCmd::Request { kind, matter, step },
        } => out(
            Kind::Other,
            dispatch(Request::DevRequest {
                kind,
                matter_id: matter,
                step_id: step,
            })?,
        ),
        Cmd::Dev {
            action: DevCmd::SeedFixtures { mail },
        } => {
            let mut store = open_store()?;
            store.save_snapshot(&daily_core::fixtures::snapshot())?;
            if mail > 0 {
                store.upsert(&daily_core::fixtures::bulk_mail(mail))?;
            }
            out(Kind::Other, json!({ "seeded": true, "extra_mail": mail }))
        }
        Cmd::Dev {
            action: DevCmd::Reset,
        } => {
            open_store()?.set_setup_complete(false)?;
            out(Kind::Other, json!({ "setup_complete": false }))
        }
    })
}

/// Read an ingest payload from a file or stdin (`-`), bounded by the schema's size limit.
fn read_payload(input: &str) -> daily_core::Result<Value> {
    use std::io::Read;
    let limit = daily_agentlink::ingest::MAX_PAYLOAD_BYTES;
    let mut buf = Vec::new();
    let reader: Box<dyn Read> = if input == "-" {
        Box::new(std::io::stdin().lock())
    } else {
        Box::new(
            std::fs::File::open(input)
                .map_err(|e| daily_core::Error::Command(format!("cannot read {input}: {e}")))?,
        )
    };
    reader.take(limit as u64 + 1).read_to_end(&mut buf)?;
    if buf.len() > limit {
        return Err(daily_core::Error::Parse(format!(
            "payload is larger than {} MiB; split it into several merge batches",
            limit / (1024 * 1024)
        )));
    }
    if buf.iter().all(u8::is_ascii_whitespace) {
        return Err(daily_core::Error::Parse(
            "empty input: pass a JSON file or pipe JSON into `-`".into(),
        ));
    }
    serde_json::from_slice(&buf).map_err(|e| {
        daily_core::Error::Parse(format!(
            "input is not valid JSON (line {}, column {}): {e}",
            e.line(),
            e.column()
        ))
    })
}

fn set_source(
    source: SourceKind,
    enabled: bool,
    provider: Option<ProviderId>,
    base_url: Option<String>,
    me: Option<Vec<String>>,
) -> daily_core::Result<Out> {
    Ok(Out {
        value: dispatch(Request::SetSource {
            source,
            enabled,
            provider,
            base_url,
            me,
        })?,
        ok: true,
        kind: Kind::Sources,
    })
}

// ---------------------------------------------------------------------------
// Text output
// ---------------------------------------------------------------------------

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

/// Declared sources, generically: label, id, kind, status, count, error.
fn declared_lines(o: &mut String, list: &Value, agent_declared: bool) {
    let list: Vec<&Value> = list.as_array().into_iter().flatten().collect();
    if list.is_empty() {
        o.push_str(
            "Declared sources: none yet (the agent declares them with `nod ingest sources`)\n",
        );
        return;
    }
    o.push_str(if agent_declared {
        "Declared sources:\n"
    } else {
        "Declared sources (derived until the agent declares them):\n"
    });
    for x in list {
        let mark = match s(&x["status"]) {
            "ok" => "✓",
            "stale" => "…",
            _ => "✗",
        };
        let mut line = format!(
            "  {mark} {:<16} {} · {} · {} items",
            s(&x["label"]),
            s(&x["id"]),
            s(&x["kind"]),
            x["item_count"].as_u64().unwrap_or(0)
        );
        if let Some(e) = x["error"].as_str() {
            line.push_str(&format!(" · {e}"));
        }
        o.push_str(&line);
        o.push('\n');
    }
}

fn source_line(v: &Value) -> String {
    let enabled = v["enabled"].as_bool().unwrap_or(false);
    let state: SourceState = serde_json::from_value(v["state"].clone()).unwrap_or(SourceState::Off);
    let mark = match (&state, enabled) {
        (_, false) | (SourceState::Off, _) => "○",
        (SourceState::Ok, _) => "✓",
        (SourceState::Syncing, _) => "…",
        _ => "✗",
    };
    let detail = match &state {
        _ if !enabled => "off".to_owned(),
        SourceState::Ok => format!("ok · {} items", v["item_count"]),
        other => other.describe(),
    };
    format!("  {mark} {:<9} {detail}\n", s(&v["kind"]))
}

/// `provider: agent-bridge · last push 12 min ago (gmail) · 240 items` for mail/calendar.
fn provider_line(p: &Value) -> Option<String> {
    let name = p["provider"].as_str()?;
    let mut line = format!("              provider {name}");
    if name == "agent-bridge" {
        match p["age_minutes"].as_i64() {
            None => line.push_str(" · nothing pushed yet"),
            Some(m) => {
                let age = if m < 60 {
                    format!("{m} min")
                } else {
                    format!("{} h", m / 60)
                };
                line.push_str(&format!(" · last push {age} ago"));
                if let Some(src) = p["source"].as_str() {
                    line.push_str(&format!(" ({src})"));
                }
                line.push_str(&format!(" · {} items", p["items"]));
                if p["stale"] == true {
                    line.push_str(" · STALE");
                }
            }
        }
    }
    line.push('\n');
    Some(line)
}

fn perm_line(v: &Value) -> String {
    let mark = match s(&v["grant"]) {
        "granted" => "✓",
        "denied" => "✗",
        _ => "?",
    };
    format!(
        "  {mark} {:<17} {} · {}\n",
        s(&v["permission"]).replace('_', " "),
        s(&v["grant"]),
        s(&v["binary"])
    )
}

fn render(kind: Kind, v: &Value) -> String {
    let mut o = String::new();
    match kind {
        Kind::Status => {
            o.push_str(&format!(
                "Quest! v{} · app {} · setup {} · sources {} ready{}\n",
                s(&v["version"]),
                if v["app_running"] == true {
                    "running"
                } else {
                    "not running"
                },
                if v["setup_complete"] == true {
                    "complete"
                } else {
                    "not complete"
                },
                s(&v["progress"]),
                if v["ready"] == true { " ✓" } else { "" },
            ));
            declared_lines(&mut o, &v["declared_sources"], v["agent_declared"] == true);
            o.push_str("Local sources:\n");
            for x in v["sources"].as_array().into_iter().flatten() {
                o.push_str(&source_line(x));
                if let Some(l) = provider_line(&v["providers"][s(&x["kind"])]) {
                    o.push_str(&l);
                }
            }
            let needed: Vec<&Value> = v["permissions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|p| p["needed"] == true)
                .collect();
            if needed.is_empty() {
                o.push_str("Permissions: none needed (no source uses macos-local)\n");
            } else {
                o.push_str("Permissions:\n");
                for x in needed {
                    o.push_str(&perm_line(x));
                }
            }
            let steps: Vec<&Value> = v["next_steps"].as_array().into_iter().flatten().collect();
            if steps.is_empty() {
                o.push_str("All green. Nothing left to do.\n");
            } else {
                o.push_str("Next steps:\n");
                for (i, st) in steps.iter().enumerate() {
                    o.push_str(&format!("  {}. {}\n", i + 1, s(st)));
                }
            }
        }
        Kind::Sources => match v {
            Value::Object(m) if m.contains_key("local") => {
                declared_lines(&mut o, &v["sources"], v["agent_declared"] == true);
                o.push_str("Local sources:\n");
                for x in v["local"].as_array().into_iter().flatten() {
                    o.push_str(&source_line(x));
                }
            }
            Value::Array(a) => a.iter().for_each(|x| o.push_str(&source_line(x))),
            one => o.push_str(&source_line(one)),
        },
        Kind::Permissions => {
            for x in v["permissions"].as_array().into_iter().flatten() {
                o.push_str(&perm_line(x));
                o.push_str(&format!("      {}\n", s(&x["how"])));
            }
        }
        Kind::Test => o.push_str(&format!(
            "{} {}: {}\n",
            if v["ok"] == true { "✓" } else { "✗" },
            s(&v["source"]),
            s(&v["detail"])
        )),
        Kind::Setup => {
            o.push_str(&format!(
                "Wrote {} and {}.\nRead {} and follow it.\n",
                s(&v["setup_file"]),
                s(&v["setup_json"]),
                s(&v["setup_file"])
            ));
            if v["copied"] == true {
                o.push_str("Prompt copied to the clipboard.\n");
            }
            o.push_str(&format!("\nPrompt:\n{}\n", s(&v["prompt"])));
        }
        Kind::Ingest if v["feed"] == "memory" => {
            o.push_str(&format!(
                "✓ memory: {} matters · {} added · {} replaced · {} duplicates · {} removed\n",
                v["matters"], v["added"], v["replaced"], v["duplicates"], v["removed"]
            ));
            for w in v["warnings"].as_array().into_iter().flatten() {
                o.push_str(&format!("  warning: {}\n", s(w)));
            }
        }
        Kind::Ingest if v["feed"] == "agent" => {
            o.push_str(&format!(
                "✓ agent: {} received · {} new · {} updated · {} ignored\n",
                v["received"], v["new"], v["updated"], v["ignored"]
            ));
            for w in v["warnings"].as_array().into_iter().flatten() {
                o.push_str(&format!("  warning: {}\n", s(w)));
            }
        }
        Kind::Agent => {
            o.push_str(&format!(
                "Agent: {} · config {} · {}\n",
                s(&v["agent_name"]),
                s(&v["config"]),
                s(&v["secret"])
            ));
            let ob = &v["outbox"];
            o.push_str(&format!(
                "Outbox: {} pending ({} retrying) · {} delivered · {} marks waiting\n",
                ob["pending"], ob["retrying"], ob["delivered"], ob["marks_waiting"]
            ));
            o.push_str(&format!(
                "Last delivery: {}\n",
                v["last_delivery"].as_str().unwrap_or("never")
            ));
        }
        Kind::Ingest => {
            o.push_str(&format!(
                "✓ {}: {} received · {} new · {} updated · {} deleted · {} total ({}{})\n",
                s(&v["feed"]),
                v["received"],
                v["new"],
                v["updated"],
                v["deleted"],
                v["total"],
                s(&v["mode"]),
                v["source"]
                    .as_str()
                    .or(v["source_id"].as_str())
                    .map(|x| format!(", {x}"))
                    .unwrap_or_default(),
            ));
            for w in v["warnings"].as_array().into_iter().flatten() {
                o.push_str(&format!("  warning: {}\n", s(w)));
            }
            if v["more_warnings"].as_u64().unwrap_or(0) > 0 {
                o.push_str(&format!("  … and {} more warnings\n", v["more_warnings"]));
            }
        }
        Kind::Link => {
            o.push_str(v["link"].as_str().unwrap_or_default());
            o.push('\n');
        }
        Kind::Other => {
            o.push_str(&serde_json::to_string_pretty(v).unwrap_or_default());
            o.push('\n');
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn parses_agent_commands() {
        let p = |args: &[&str]| Cli::try_parse_from(args).map(|c| (c.json, c.cmd.is_some()));
        assert_eq!(p(&["daily", "status", "--json"]).unwrap(), (true, true));
        assert!(p(&["daily", "--json", "sources", "test", "github"]).is_ok());
        assert!(p(&["daily", "sources", "enable", "mail"]).is_ok());
        assert!(p(&["daily", "sources", "configure", "ai", "--disable"]).is_ok());
        assert!(p(&["daily", "permissions", "request", "full_disk_access"]).is_ok());
        assert!(p(&["daily", "permissions", "request", "fda"]).is_ok());
        assert!(p(&["daily", "permissions"]).is_ok());
        assert!(p(&["daily", "sync", "github"]).is_ok());
        assert!(p(&["daily", "setup", "--complete"]).is_ok());
        assert!(p(&["daily", "mcp"]).is_ok());
        assert!(p(&["daily", "ingest", "mail", "--json", "-"]).is_ok());
        assert!(p(&["daily", "ingest", "calendar", "--json", "events.json"]).is_ok());
        assert!(p(&["daily", "ingest", "github", "-"]).is_err());
        assert!(p(&["nod", "ingest", "memory", "--json", "seed.json"]).is_ok());
        assert!(p(&["nod", "memory", "show", "m-1", "--json"]).is_ok());
        assert!(p(&["nod", "memory", "show"]).is_err());
        assert!(
            p(&[
                "daily",
                "sources",
                "enable",
                "mail",
                "--provider",
                "macos-local"
            ])
            .is_ok()
        );
        assert!(p(&["daily", "sources", "enable", "mail", "--provider", "gmail"]).is_err());
        let c = Cli::try_parse_from(["daily", "ingest", "mail", "--json", "f.json"]).unwrap();
        assert!(c.json);
        assert!(matches!(c.cmd, Some(Cmd::Ingest { ref input, .. }) if input == "f.json"));
        assert_eq!(p(&["daily"]).unwrap(), (false, false));
        assert!(p(&["daily", "sources", "enable", "fax"]).is_err());
    }

    #[test]
    fn status_renders_text() {
        let store = Store::open_in_memory().unwrap();
        runtime::set_source(&store, SourceKind::Github, true).unwrap();
        let v = runtime::status_json(&store, &daily_updater::UpdateState::Idle, false).unwrap();
        let t = render(Kind::Status, &v);
        assert!(t.contains("app not running"));
        // GitHub was enabled, so it counts (an existing install that uses gh).
        assert!(t.contains("sources 0/3 ready"), "{t}");
        assert!(t.contains("github"));
        assert!(t.contains("Next steps:"));
        assert!(t.contains("setup --complete"));
        let line = source_line(&json!({
            "kind": "mail", "enabled": true, "item_count": 0,
            "state": {"state": "setup_needed", "tool": "mail", "hint": "Mail has no account: open Mail and add an account"}
        }));
        assert!(line.contains("✗ mail      setup needed: Mail has no account"));
        assert!(!line.contains("sv:"));
        assert!(
            t.contains("provider agent-bridge · nothing pushed yet"),
            "{t}"
        );
        assert!(t.contains("Permissions: none needed"), "{t}");
        let line = source_line(&json!({
            "kind": "calendar", "enabled": true, "item_count": 0,
            "state": {"state": "permission_needed", "permission": "calendar", "binary": "Daily.app"}
        }));
        assert!(line.contains("needs Calendar for Daily.app"));
        let t = render(
            Kind::Test,
            &json!({"source": "ai", "ok": false, "detail": "missing"}),
        );
        assert_eq!(t, "✗ ai: missing\n");
    }
}
