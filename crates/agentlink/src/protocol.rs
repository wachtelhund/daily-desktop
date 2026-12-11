//! Wire protocol: [`Request`] / [`Response`], plus the JSON-RPC 2.0 method names that map onto them.
//!
//! Two framings share one socket, one JSON object per line:
//!
//! - **Command form** (what the `daily` CLI sends): `{"cmd":"set_source","source":"github","enabled":true}`
//!   answered with `{"ok":true,"data":…}` or `{"ok":false,"error":"…"}`.
//! - **JSON-RPC 2.0** (for agents that speak it):
//!   `{"jsonrpc":"2.0","id":1,"method":"sources.configure","params":{"source":"github"}}`
//!   answered with `{"jsonrpc":"2.0","id":1,"result":…}` or `{"jsonrpc":"2.0","id":1,"error":{…}}`.
//!
//! Both decode to the same [`Request`], so the app handles one enum.

use daily_core::{Permission, ProviderId, SourceKind};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// Requests the `daily` CLI, an MCP client or an agent speaking JSON directly can send.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    /// App + sources + permissions + update status, with the next setup steps.
    Status,
    /// List sources with their state.
    Sources,
    /// Enable/disable a source (the agent does this during setup).
    SetSource {
        source: SourceKind,
        #[serde(default = "yes")]
        enabled: bool,
        /// Switch the source's provider (mail and calendar: `agent-bridge` or `macos-local`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider: Option<ProviderId>,
        /// Arc only: the allowed URL prefix of pushed Arc links (`https://<host>/`).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base_url: Option<String>,
        /// Mail only: the user's own addresses (replaces the list; `[]` clears it). Kept on
        /// this Mac; Nod uses them to never propose a reply the user already sent.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        me: Option<Vec<String>>,
    },
    /// Check that a source can work right now (tool signed in, permission granted, store present).
    /// Reads nothing but metadata and exit codes; never prints source content.
    TestSource { source: SourceKind },
    /// Report the macOS privacy permissions Nod needs and whether they are granted.
    Permissions,
    /// Bring up the macOS prompt or the System Settings pane for one permission.
    /// The user still has to click; TCC is never bypassed.
    RequestPermission { permission: Permission },
    /// Sync one source now, or all when `source` is `None`.
    Sync {
        #[serde(default)]
        source: Option<SourceKind>,
    },
    /// The agent finished setup: leave the first-run screen.
    SetupComplete,
    /// Self-update control (`nod update check|install|status|rollback`).
    Update { action: UpdateAction },
    /// Agent-bridge push of mail (schema `v1`, see [`crate::ingest`]).
    IngestMail { batch: Value },
    /// Agent-bridge push of calendar events (schema `v1`).
    IngestCalendar { batch: Value },
    /// Arc projects and sites (schema `v1`).
    IngestArc { batch: Value },
    /// The agent's results for requests Nod sent over the webhook (schema `v1`).
    IngestAgent { batch: Value },
    /// What is going on: matters abstracted by the agent (schema `v1`).
    IngestMatters { batch: Value },
    /// Declare which sources exist (schema `v1`, Nod >= 0.6.0).
    IngestSources { batch: Value },
    /// Generic evidence items of one declared source (schema `v1`, Nod >= 0.6.0).
    IngestItems { batch: Value },
    /// Agent webhook config, secret presence and outbox counts (never the URL or secret).
    AgentStatus,
    /// "Copy connection link": a new one-time pairing link (Nod >= 0.7.0). For the app's own UI
    /// and `nod agent link`; not an MCP tool.
    PairStart,
    /// Pairing state: none, waiting, connected or expired (Nod >= 0.7.0).
    PairStatus,
    /// Development builds only (scripts/clean-e2e.sh): queue a request to the agent as the UI
    /// would, e.g. `do_it` on a matter. Not a method (no MCP tool); release builds refuse it.
    DevRequest {
        kind: String,
        matter_id: String,
        #[serde(default)]
        step_id: Option<String>,
    },
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateAction {
    Check,
    Install,
    Status,
    Rollback,
}

/// One JSON-RPC method, with a short description (shared by `nod mcp` and SETUP.md).
#[derive(Debug, Clone, Copy)]
pub struct Method {
    /// JSON-RPC method name, e.g. `sources.configure`.
    pub name: &'static str,
    /// The `cmd` tag it maps to.
    cmd: &'static str,
    /// Fixed params merged in (used for `update.*`).
    fixed: Option<(&'static str, &'static str)>,
    /// Params are not fields but one value nested under this key (ingest: `batch`).
    wrap: Option<&'static str>,
    pub description: &'static str,
    /// JSON schema of the params object.
    pub params_schema: fn() -> Value,
}

/// Methods an agent may use (MCP tools, SETUP.md). Pairing is the user's own act: the link is
/// made in Nod's UI (or `nod agent link`), never through an agent's tools.
pub fn agent_facing(m: &Method) -> bool {
    !m.name.starts_with("pair.")
}

fn no_params() -> Value {
    json!({ "type": "object", "properties": {}, "additionalProperties": false })
}

fn source_param() -> Value {
    json!({
        "type": "object",
        "properties": { "source": { "type": "string", "enum": ["mail", "calendar", "github", "ai"] } },
        "required": ["source"],
        "additionalProperties": false
    })
}

fn configure_params() -> Value {
    json!({
        "type": "object",
        "properties": {
            "source": { "type": "string", "enum": ["mail", "calendar", "github", "ai", "arc"] },
            "enabled": { "type": "boolean", "default": true },
            "provider": { "type": "string", "enum": ["agent-bridge", "macos-local"],
                          "description": "mail/calendar only; default agent-bridge" },
            "base_url": { "type": "string",
                          "description": "arc only: the Arc base URL, https://<host>/" },
            "me": { "type": "array", "items": { "type": "string" },
                    "description": "mail only: the user's own addresses (replaces the list)" }
        },
        "required": ["source"],
        "additionalProperties": false
    })
}

fn optional_source() -> Value {
    json!({
        "type": "object",
        "properties": { "source": { "type": "string", "enum": ["mail", "calendar", "github", "ai"] } },
        "additionalProperties": false
    })
}

fn permission_param() -> Value {
    json!({
        "type": "object",
        "properties": { "permission": { "type": "string", "enum": ["calendar", "full_disk_access", "automation"] } },
        "required": ["permission"],
        "additionalProperties": false
    })
}

fn ingest_mail_params() -> Value {
    json!({
        "type": "object",
        "description": "Schema v1 mail batch: {schema:\"v1\", source?, mode?: merge|replace, items: [{id, thread_id?, from:{name?,email}, to?, subject, snippet?, body_text?, date (RFC 3339), unread, starred, labels}], deleted?: [id]}",
        "properties": {
            "schema": { "const": "v1" },
            "source": { "type": "string" },
            "mode": { "type": "string", "enum": ["merge", "replace"] },
            "items": { "type": "array", "items": { "type": "object" } },
            "deleted": { "type": "array", "items": { "type": "string" } }
        },
        "required": ["schema"]
    })
}

fn ingest_arc_params() -> Value {
    json!({
        "type": "object",
        "description": "Schema v1 Arc batch: {schema:\"v1\", source?: \"arc\", mode?: merge|replace, items: [{id, kind: project|site, name, status?, phase?, next_step?, due?, owner?, site?, updated_at?, url}], deleted?: [id]}",
        "properties": {
            "schema": { "const": "v1" },
            "source": { "type": "string" },
            "mode": { "type": "string", "enum": ["merge", "replace"] },
            "items": { "type": "array", "items": { "type": "object" } },
            "deleted": { "type": "array", "items": { "type": "string" } }
        },
        "required": ["schema", "items"]
    })
}

fn ingest_matters_params() -> Value {
    json!({
        "type": "object",
        "description": "Schema v1 matters: {schema:\"v1\", source?: \"agent\", mode?: merge|replace, generated_at?, items: [{id, title, status, state: active|waiting|blocked|done, priority (1 = most important), phase?, progress? (0..1), blocking?, waiting_on?, waiting_since? (RFC 3339), next_steps?: [{id, text, done, do_it?}], do_it?: {label, preview}, due?, updated_at, sources?: [{source_id, id, label?} | legacy {type: mail|thread|pr|issue|arc|event|discord|doc|other, ref, label, url?}], tags?}], deleted?: [id]}",
        "properties": {
            "schema": { "const": "v1" },
            "source": { "type": "string" },
            "mode": { "enum": ["merge", "replace"] },
            "generated_at": { "type": "string" },
            "items": { "type": "array", "items": { "type": "object" } },
            "deleted": { "type": "array", "items": { "type": "string" } }
        },
        "required": ["schema", "items"]
    })
}

fn ingest_sources_params() -> Value {
    json!({
        "type": "object",
        "description": "Schema v1 source declaration: {schema:\"v1\", source?: \"agent\", mode?: replace|merge, sources: [{id ([a-z0-9._-]{1,40}), label (<= 40), kind (free text; mail and calendar get special views), icon?: mail|calendar|code|ticket|folder|doc|chat|people|bolt|dot, status?: ok|error|stale, item_count?, synced_at? (RFC 3339), error? (<= 300), url? (https)}], deleted?: [id] (merge only)}. replace = the full list; sources not listed disappear from Settings.",
        "properties": {
            "schema": { "const": "v1" },
            "source": { "type": "string" },
            "mode": { "type": "string", "enum": ["replace", "merge"] },
            "sources": { "type": "array", "items": { "type": "object" } },
            "deleted": { "type": "array", "items": { "type": "string" } }
        },
        "required": ["schema", "sources"]
    })
}

fn ingest_items_params() -> Value {
    json!({
        "type": "object",
        "description": "Schema v1 evidence items of one declared source: {schema:\"v1\", source_id, mode?: merge|replace, items: [{id (<= 200), title (<= 300), subtitle? (<= 300), url? (https), timestamp? (RFC 3339), fields?: {name: value} (<= 20, values <= 500), body? (plain text, <= 20000)}], deleted?: [id]}. Updates the source's item_count and synced_at.",
        "properties": {
            "schema": { "const": "v1" },
            "source_id": { "type": "string" },
            "mode": { "type": "string", "enum": ["merge", "replace"] },
            "items": { "type": "array", "items": { "type": "object" } },
            "deleted": { "type": "array", "items": { "type": "string" } }
        },
        "required": ["schema", "source_id", "items"]
    })
}

fn ingest_agent_params() -> Value {
    json!({
        "type": "object",
        "description": "Schema v1 agent results: {schema:\"v1\", source?: \"agent\", items: [{request_id, kind, status: pending|running|needs_you|done|failed|ok|error, matter_id?, summary?, draft?, error?, link?, actions?: [{title, detail, tag}], proposal?: {summary, actions: [{action_id, type, title, preview, editable_text?, to?, target?, status, link?, error?}]}}]}",
        "properties": {
            "schema": { "const": "v1" },
            "source": { "const": "agent" },
            "items": { "type": "array", "items": { "type": "object" } }
        },
        "required": ["schema", "items"]
    })
}

fn ingest_calendar_params() -> Value {
    json!({
        "type": "object",
        "description": "Schema v1 calendar batch: {schema:\"v1\", source?, mode?: merge|replace, window?: {from,to} (replace only), items: [{id, calendar, title, start, end, all_day, location?, attendees_count?, meeting_url?, color?, response?}], deleted?: [id]}",
        "properties": {
            "schema": { "const": "v1" },
            "source": { "type": "string" },
            "mode": { "type": "string", "enum": ["merge", "replace"] },
            "window": { "type": "object" },
            "items": { "type": "array", "items": { "type": "object" } },
            "deleted": { "type": "array", "items": { "type": "string" } }
        },
        "required": ["schema"]
    })
}

/// Every JSON-RPC method the control socket (and `nod mcp`) accepts.
pub const METHODS: &[Method] = &[
    Method {
        name: "status",
        cmd: "status",
        fixed: None,
        wrap: None,
        description: "Nod's version, whether setup is complete, each source's state, the macOS permissions, and the next setup steps. `ready` is true when every source is green.",
        params_schema: no_params,
    },
    Method {
        name: "sources.list",
        cmd: "sources",
        fixed: None,
        wrap: None,
        description: "List the declared sources (id, label, kind, icon, status, item_count, synced_at, error, url, origin) and the local sources Nod can read itself (enabled flag, state, last sync).",
        params_schema: no_params,
    },
    Method {
        name: "sources.configure",
        cmd: "set_source",
        fixed: None,
        wrap: None,
        description: "Enable (default) or disable one source. Enabling queues a sync of that source.",
        params_schema: configure_params,
    },
    Method {
        name: "sources.test",
        cmd: "test_source",
        fixed: None,
        wrap: None,
        description: "Check that one source can work now: gh signed in, claude CLI present, Mail store readable (Full Disk Access), Calendar access. Returns ok plus a short detail; never returns mail or calendar content.",
        params_schema: source_param,
    },
    Method {
        name: "permissions.check",
        cmd: "permissions",
        fixed: None,
        wrap: None,
        description: "Which macOS privacy permissions Nod needs (Calendar, Full Disk Access, Automation), which binary must hold each, and whether it is granted.",
        params_schema: no_params,
    },
    Method {
        name: "permissions.request",
        cmd: "request_permission",
        fixed: None,
        wrap: None,
        description: "Show the macOS prompt or open the right System Settings pane for one permission. The user must click Allow / toggle it themselves; ask them to.",
        params_schema: permission_param,
    },
    Method {
        name: "sync.now",
        cmd: "sync",
        fixed: None,
        wrap: None,
        description: "Sync all enabled sources now, or only `source`.",
        params_schema: optional_source,
    },
    Method {
        name: "setup.complete",
        cmd: "setup_complete",
        fixed: None,
        wrap: None,
        description: "Finish setup: the app leaves the first-run screen and shows the overview.",
        params_schema: no_params,
    },
    Method {
        name: "ingest.mail",
        cmd: "ingest_mail",
        fixed: None,
        wrap: Some("batch"),
        description: "Push mail the agent fetched (e.g. from Gmail) in schema v1. Upserts by id (idempotent); mode replace makes the batch the full set; deleted removes ids. Returns counts, never content.",
        params_schema: ingest_mail_params,
    },
    Method {
        name: "ingest.calendar",
        cmd: "ingest_calendar",
        fixed: None,
        wrap: Some("batch"),
        description: "Push calendar events the agent fetched (e.g. from Google Calendar) in schema v1. Upserts by id; mode replace (optionally within window) makes the batch the full set; deleted removes ids.",
        params_schema: ingest_calendar_params,
    },
    Method {
        name: "ingest.arc",
        cmd: "ingest_arc",
        fixed: None,
        wrap: Some("batch"),
        description: "Push Arc projects and sites (read-only) in schema v1. Links must start with the Arc base URL configured with sources.configure {source: arc, base_url}.",
        params_schema: ingest_arc_params,
    },
    Method {
        name: "ingest.agent",
        cmd: "ingest_agent",
        fixed: None,
        wrap: Some("batch"),
        description: "Report results for requests Nod sent to the agent's webhook (draft_reply, ask, fix/act proposals and action status, including mail sending/sent). Upserts by request_id and action_id; absent fields keep their value.",
        params_schema: ingest_agent_params,
    },
    Method {
        name: "ingest.matters",
        cmd: "ingest_matters",
        fixed: None,
        wrap: Some("batch"),
        description: "Push what is going on: matters abstracted from your research (title, one-line status, state, priority, next steps for the user, Do it for me, source references). Nod's home shows these instead of raw mails or issues. replace = the whole set.",
        params_schema: ingest_matters_params,
    },
    Method {
        name: "ingest.sources",
        cmd: "ingest_sources",
        fixed: None,
        wrap: Some("batch"),
        description: "Declare which sources exist (Settings > Sources and matter chips show only these): id, label, kind, icon, status, item_count, synced_at, error, url. replace = the full list. Declare every source you deliver, including mail and calendar.",
        params_schema: ingest_sources_params,
    },
    Method {
        name: "ingest.items",
        cmd: "ingest_items",
        fixed: None,
        wrap: Some("batch"),
        description: "Push generic evidence items (title, subtitle, fields, body, url) of one declared source; matters reference them with sources: [{source_id, id}]. Upserts by id; replace = all items of that source.",
        params_schema: ingest_items_params,
    },
    Method {
        name: "agent.status",
        cmd: "agent_status",
        fixed: None,
        wrap: None,
        description: "Agent webhook: config present, secret present, outbox depth, last delivery. Never the URL or the secret.",
        params_schema: no_params,
    },
    Method {
        name: "pair.start",
        cmd: "pair_start",
        fixed: None,
        wrap: None,
        description: "Make a new one-time connection link (valid 15 minutes; the old one stops working). Returns {link, expires_at}. For the user's own UI, not for agents.",
        params_schema: no_params,
    },
    Method {
        name: "pair.status",
        cmd: "pair_status",
        fixed: None,
        wrap: None,
        description: "Connection link state: none, waiting (expires_at), connected (agent_name, host) or expired (burned).",
        params_schema: no_params,
    },
    Method {
        name: "update.status",
        cmd: "update",
        wrap: None,
        fixed: Some(("action", "status")),
        description: "Self-update state.",
        params_schema: no_params,
    },
    Method {
        name: "update.check",
        cmd: "update",
        wrap: None,
        fixed: Some(("action", "check")),
        description: "Check for a newer Nod release.",
        params_schema: no_params,
    },
    Method {
        name: "update.install",
        cmd: "update",
        wrap: None,
        fixed: Some(("action", "install")),
        description: "Install the newer release (the app restarts).",
        params_schema: no_params,
    },
    Method {
        name: "update.rollback",
        cmd: "update",
        wrap: None,
        fixed: Some(("action", "rollback")),
        description: "Restore the previous Nod version.",
        params_schema: no_params,
    },
];

/// Look up a JSON-RPC method by name.
pub fn method(name: &str) -> Option<&'static Method> {
    METHODS.iter().find(|m| m.name == name)
}

/// JSON-RPC error codes (subset of the spec).
pub mod code {
    pub const PARSE_ERROR: i64 = -32700;
    pub const INVALID_REQUEST: i64 = -32600;
    pub const METHOD_NOT_FOUND: i64 = -32601;
    pub const INVALID_PARAMS: i64 = -32602;
    /// The app handled the request and reported a failure.
    pub const APP_ERROR: i64 = -32000;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RpcError {
    pub code: i64,
    pub message: String,
}

impl RpcError {
    pub fn new(code: i64, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl Request {
    /// Decode a JSON-RPC method + params into a [`Request`].
    pub fn from_rpc(method_name: &str, params: Option<&Value>) -> Result<Self, RpcError> {
        let m = method(method_name).ok_or_else(|| {
            RpcError::new(
                code::METHOD_NOT_FOUND,
                format!("unknown method: {method_name}"),
            )
        })?;
        if let Some(key) = m.wrap {
            let mut obj = Map::new();
            obj.insert("cmd".into(), Value::String(m.cmd.into()));
            obj.insert(key.into(), params.cloned().unwrap_or(Value::Null));
            return serde_json::from_value(Value::Object(obj))
                .map_err(|e| RpcError::new(code::INVALID_PARAMS, format!("{method_name}: {e}")));
        }
        let mut obj = match params {
            None | Some(Value::Null) => Map::new(),
            Some(Value::Object(o)) => o.clone(),
            Some(_) => {
                return Err(RpcError::new(
                    code::INVALID_PARAMS,
                    "params must be an object",
                ));
            }
        };
        if obj.contains_key("cmd") {
            return Err(RpcError::new(code::INVALID_PARAMS, "unexpected param: cmd"));
        }
        obj.insert("cmd".into(), Value::String(m.cmd.into()));
        if let Some((k, v)) = m.fixed {
            obj.insert(k.into(), Value::String(v.into()));
        }
        serde_json::from_value(Value::Object(obj))
            .map_err(|e| RpcError::new(code::INVALID_PARAMS, format!("{method_name}: {e}")))
    }

    /// The JSON-RPC method name for this request.
    pub fn method_name(&self) -> &'static str {
        match self {
            Request::Status => "status",
            Request::Sources => "sources.list",
            Request::SetSource { .. } => "sources.configure",
            Request::TestSource { .. } => "sources.test",
            Request::Permissions => "permissions.check",
            Request::RequestPermission { .. } => "permissions.request",
            Request::Sync { .. } => "sync.now",
            Request::SetupComplete => "setup.complete",
            Request::Update { action } => match action {
                UpdateAction::Check => "update.check",
                UpdateAction::Install => "update.install",
                UpdateAction::Status => "update.status",
                UpdateAction::Rollback => "update.rollback",
            },
            Request::IngestMail { .. } => "ingest.mail",
            Request::IngestCalendar { .. } => "ingest.calendar",
            Request::IngestArc { .. } => "ingest.arc",
            Request::IngestAgent { .. } => "ingest.agent",
            Request::IngestMatters { .. } => "ingest.matters",
            Request::IngestSources { .. } => "ingest.sources",
            Request::IngestItems { .. } => "ingest.items",
            Request::AgentStatus => "agent.status",
            Request::PairStart => "pair.start",
            Request::PairStatus => "pair.status",
            Request::DevRequest { .. } => "dev.request",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub data: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl Response {
    pub fn ok(data: Value) -> Self {
        Self {
            ok: true,
            data,
            error: None,
        }
    }
    pub fn err(msg: impl Into<String>) -> Self {
        Self {
            ok: false,
            data: Value::Null,
            error: Some(msg.into()),
        }
    }
}

/// Handle one line from the socket (either framing). Returns the reply line, or `None` for a
/// JSON-RPC notification (no `id`), which gets no reply.
pub fn handle_line(line: &str, handle: &dyn Fn(Request) -> Response) -> Option<Value> {
    let v: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => return Some(json!(Response::err(format!("bad request: {e}")))),
    };
    if v.get("jsonrpc").is_none() {
        let resp = match serde_json::from_value::<Request>(v) {
            Ok(req) => handle(req),
            Err(e) => Response::err(format!("bad request: {e}")),
        };
        return Some(json!(resp));
    }
    let id = v.get("id").cloned();
    let result = rpc_dispatch(&v, handle);
    let id = id?;
    Some(match result {
        Ok(data) => json!({ "jsonrpc": "2.0", "id": id, "result": data }),
        Err(e) => {
            json!({ "jsonrpc": "2.0", "id": id, "error": { "code": e.code, "message": e.message } })
        }
    })
}

fn rpc_dispatch(v: &Value, handle: &dyn Fn(Request) -> Response) -> Result<Value, RpcError> {
    if v.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Err(RpcError::new(
            code::INVALID_REQUEST,
            "jsonrpc must be \"2.0\"",
        ));
    }
    let name = v
        .get("method")
        .and_then(Value::as_str)
        .ok_or_else(|| RpcError::new(code::INVALID_REQUEST, "missing method"))?;
    let req = Request::from_rpc(name, v.get("params"))?;
    let resp = handle(req);
    if resp.ok {
        Ok(resp.data)
    } else {
        Err(RpcError::new(
            code::APP_ERROR,
            resp.error.unwrap_or_else(|| "failed".into()),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn echo(req: Request) -> Response {
        match req {
            Request::Sources => Response::err("boom"),
            other => Response::ok(json!({ "method": other.method_name() })),
        }
    }

    #[test]
    fn command_json_shape() {
        let j = serde_json::to_string(&Request::SetSource {
            source: SourceKind::Github,
            enabled: true,
            provider: None,
            base_url: None,
            me: None,
        })
        .unwrap();
        assert_eq!(
            j,
            r#"{"cmd":"set_source","source":"github","enabled":true}"#
        );
        let r: Request = serde_json::from_str(r#"{"cmd":"update","action":"rollback"}"#).unwrap();
        assert_eq!(
            r,
            Request::Update {
                action: UpdateAction::Rollback
            }
        );
        let r: Request = serde_json::from_str(r#"{"cmd":"sync"}"#).unwrap();
        assert_eq!(r, Request::Sync { source: None });
        let r: Request =
            serde_json::from_str(r#"{"cmd":"request_permission","permission":"full_disk_access"}"#)
                .unwrap();
        assert_eq!(
            r,
            Request::RequestPermission {
                permission: Permission::FullDiskAccess
            }
        );
    }

    #[test]
    fn every_method_roundtrips() {
        let samples = [
            (json!({}), "status"),
            (json!({}), "sources.list"),
            (json!({"source": "mail"}), "sources.configure"),
            (json!({"source": "ai"}), "sources.test"),
            (json!({}), "permissions.check"),
            (json!({"permission": "calendar"}), "permissions.request"),
            (json!({}), "sync.now"),
            (json!({}), "setup.complete"),
            (json!({"schema": "v1"}), "ingest.mail"),
            (json!({"schema": "v1"}), "ingest.calendar"),
            (json!({"schema": "v1"}), "ingest.arc"),
            (json!({"schema": "v1"}), "ingest.agent"),
            (json!({"schema": "v1"}), "ingest.matters"),
            (json!({"schema": "v1"}), "ingest.sources"),
            (json!({"schema": "v1"}), "ingest.items"),
            (json!({}), "agent.status"),
            (json!({}), "pair.start"),
            (json!({}), "pair.status"),
            (json!({}), "update.status"),
            (json!({}), "update.check"),
            (json!({}), "update.install"),
            (json!({}), "update.rollback"),
        ];
        assert_eq!(samples.len(), METHODS.len());
        for (params, name) in samples {
            let req = Request::from_rpc(name, Some(&params)).unwrap();
            assert_eq!(req.method_name(), name);
        }
    }

    #[test]
    fn configure_defaults_to_enabled() {
        let r = Request::from_rpc("sources.configure", Some(&json!({"source": "github"}))).unwrap();
        assert_eq!(
            r,
            Request::SetSource {
                source: SourceKind::Github,
                enabled: true,
                provider: None,
                base_url: None,
                me: None
            }
        );
        let r = Request::from_rpc(
            "sources.configure",
            Some(&json!({"source": "mail", "provider": "macos-local"})),
        )
        .unwrap();
        assert!(matches!(
            r,
            Request::SetSource {
                provider: Some(ProviderId::MacosLocal),
                ..
            }
        ));
        let r =
            Request::from_rpc("ingest.mail", Some(&json!({"schema": "v1", "items": []}))).unwrap();
        assert_eq!(
            r,
            Request::IngestMail {
                batch: json!({"schema": "v1", "items": []})
            }
        );
        let j = serde_json::to_value(&r).unwrap();
        assert_eq!(j["cmd"], "ingest_mail");
        let r = Request::from_rpc(
            "sources.configure",
            Some(&json!({"source": "github", "enabled": false})),
        )
        .unwrap();
        assert!(matches!(r, Request::SetSource { enabled: false, .. }));
    }

    #[test]
    fn rpc_errors() {
        let e = Request::from_rpc("nope", None).unwrap_err();
        assert_eq!(e.code, code::METHOD_NOT_FOUND);
        let e = Request::from_rpc("sources.test", Some(&json!({}))).unwrap_err();
        assert_eq!(e.code, code::INVALID_PARAMS);
        let e = Request::from_rpc("sources.test", Some(&json!({"source": "fax"}))).unwrap_err();
        assert_eq!(e.code, code::INVALID_PARAMS);
        let e = Request::from_rpc("status", Some(&json!([1]))).unwrap_err();
        assert_eq!(e.code, code::INVALID_PARAMS);
        let e = Request::from_rpc("status", Some(&json!({"cmd": "sync"}))).unwrap_err();
        assert_eq!(e.code, code::INVALID_PARAMS);
    }

    #[test]
    fn handle_line_both_framings() {
        let r = handle_line(r#"{"cmd":"status"}"#, &echo).unwrap();
        assert_eq!(r, json!({"ok": true, "data": {"method": "status"}}));

        let r = handle_line(
            r#"{"jsonrpc":"2.0","id":7,"method":"sync.now","params":{"source":"github"}}"#,
            &echo,
        )
        .unwrap();
        assert_eq!(
            r,
            json!({"jsonrpc": "2.0", "id": 7, "result": {"method": "sync.now"}})
        );

        let r = handle_line(
            r#"{"jsonrpc":"2.0","id":"a","method":"sources.list"}"#,
            &echo,
        )
        .unwrap();
        assert_eq!(r["error"]["code"], code::APP_ERROR);
        assert_eq!(r["error"]["message"], "boom");

        let r = handle_line(r#"{"jsonrpc":"2.0","id":1,"method":"x"}"#, &echo).unwrap();
        assert_eq!(r["error"]["code"], code::METHOD_NOT_FOUND);

        // Notification: handled, no reply.
        assert!(handle_line(r#"{"jsonrpc":"2.0","method":"status"}"#, &echo).is_none());

        let r = handle_line("not json", &echo).unwrap();
        assert_eq!(r["ok"], false);
        let r = handle_line(r#"{"cmd":"fly"}"#, &echo).unwrap();
        assert_eq!(r["ok"], false);
    }
}
