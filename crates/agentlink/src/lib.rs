//! First-run agent handshake and the local control interface.
//!
//! First run: the UI shows one button, "Connect your local agent". Clicking it calls
//! [`handshake`]: it writes `~/.nod/SETUP.md` and `~/.nod/setup.json` (instructions for the
//! user's agent: Claude Code, Codex, Grok Bot, …) and copies a short bilingual prompt that points
//! at them to the clipboard; [`open_agent`] can also open Terminal running `claude`. The agent
//! then drives the app through the `daily` CLI, which talks to the running app over a unix socket
//! at `~/.nod/nod.sock` (mode 0600; no TCP, no network), or through `nod mcp`.
//!
//! Modules:
//! - [`protocol`]: [`Request`] / [`Response`], JSON-RPC 2.0 method names, line handling.
//! - [`server`]: the socket server and client.
//! - [`state`]: the first-run state machine and setup progress.
//! - [`setup`]: SETUP.md, setup.json, the prompt, clipboard, open-agent actions.
//! - [`permissions`]: macOS permission reporting and source probes.
//! - [`ingest`]: the agent-bridge push schema `v1` (validation; the app writes the cache).
//! - [`mcp`]: the stdio MCP server.

pub mod ingest;
pub mod mcp;
pub mod permissions;
pub mod protocol;
pub mod server;
pub mod setup;
pub mod state;
pub mod webhook;

pub use protocol::{METHODS, Request, Response, UpdateAction};
pub use server::{ControlHandler, LEGACY_SOCKET_NAME, SOCKET_NAME, request, serve, socket_path};
pub use setup::{
    AgentOpened, AgentTarget, Handshake, bot_prompt, copy_to_clipboard, current_cli, handshake,
    open_agent, setup_dir, setup_markdown, setup_prompt, tilde,
};
pub use state::{SetupEvent, SetupPhase};
