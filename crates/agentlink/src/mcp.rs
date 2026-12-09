//! `nod mcp`: a minimal MCP server over stdio (newline-delimited JSON-RPC 2.0) exposing the
//! control methods as tools. Tool names are the method names with `.` replaced by `_`
//! (`sources.configure` → `sources_configure`). No network; requests go to the same dispatcher
//! as the CLI (the running app over the socket, or the store directly).

use crate::protocol::{METHODS, Request, Response, code};
use serde_json::{Value, json};
use std::io::{BufRead, Write};

/// The protocol revision we answer with when the client asks for one we do not know.
pub const PROTOCOL_VERSION: &str = "2025-06-18";
const KNOWN_VERSIONS: &[&str] = &["2024-11-05", "2025-03-26", "2025-06-18"];

fn tool_name(method: &str) -> String {
    method.replace('.', "_")
}

fn method_for_tool(tool: &str) -> Option<&'static str> {
    METHODS
        .iter()
        .filter(|m| crate::protocol::agent_facing(m))
        .find(|m| tool_name(m.name) == tool)
        .map(|m| m.name)
}

/// The `tools/list` result.
pub fn tools() -> Value {
    let tools: Vec<Value> = METHODS
        .iter()
        .filter(|m| crate::protocol::agent_facing(m))
        .map(|m| {
            json!({
                "name": tool_name(m.name),
                "description": m.description,
                "inputSchema": (m.params_schema)(),
            })
        })
        .collect();
    json!({ "tools": tools })
}

fn error(id: Value, code: i64, message: impl Into<String>) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message.into() } })
}

fn result(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

/// Handle one MCP message; `None` for notifications.
pub fn handle_message(msg: &Value, dispatch: &dyn Fn(Request) -> Response) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg.get("method").and_then(Value::as_str);
    let (Some(id), Some(method)) = (id, method) else {
        // Notifications (initialized, cancelled, …) and stray responses: no reply.
        return None;
    };
    let params = msg.get("params").cloned().unwrap_or(Value::Null);
    Some(match method {
        "initialize" => {
            let asked = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .unwrap_or(PROTOCOL_VERSION);
            let version = if KNOWN_VERSIONS.contains(&asked) {
                asked
            } else {
                PROTOCOL_VERSION
            };
            result(
                id,
                json!({
                    "protocolVersion": version,
                    "capabilities": { "tools": { "listChanged": false } },
                    "serverInfo": { "name": "daily", "version": env!("CARGO_PKG_VERSION") },
                    "instructions": "Local control of the Nod macOS app. Start with `status`; follow `next_steps`. macOS permission prompts must be clicked by the user.",
                }),
            )
        }
        "ping" => result(id, json!({})),
        "tools/list" => result(id, tools()),
        "tools/call" => {
            let Some(name) = params.get("name").and_then(Value::as_str) else {
                return Some(error(id, code::INVALID_PARAMS, "missing tool name"));
            };
            let Some(m) = method_for_tool(name) else {
                return Some(error(
                    id,
                    code::INVALID_PARAMS,
                    format!("unknown tool: {name}"),
                ));
            };
            let args = params.get("arguments");
            let (text, is_error) = match Request::from_rpc(m, args) {
                Ok(req) => {
                    let resp = dispatch(req);
                    if resp.ok {
                        (
                            serde_json::to_string_pretty(&resp.data).unwrap_or_default(),
                            false,
                        )
                    } else {
                        (resp.error.unwrap_or_else(|| "failed".into()), true)
                    }
                }
                Err(e) => (e.message, true),
            };
            result(
                id,
                json!({ "content": [{ "type": "text", "text": text }], "isError": is_error }),
            )
        }
        other => error(
            id,
            code::METHOD_NOT_FOUND,
            format!("method not found: {other}"),
        ),
    })
}

/// Serve MCP on `input`/`output` until EOF.
pub fn serve(
    input: impl BufRead,
    mut output: impl Write,
    dispatch: &dyn Fn(Request) -> Response,
) -> std::io::Result<()> {
    for line in input.lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(Value::Array(_)) => Some(error(
                Value::Null,
                code::INVALID_REQUEST,
                "batches are not supported",
            )),
            Ok(msg) => handle_message(&msg, dispatch),
            Err(e) => Some(error(
                Value::Null,
                code::PARSE_ERROR,
                format!("parse error: {e}"),
            )),
        };
        if let Some(r) = reply {
            serde_json::to_writer(&mut output, &r)?;
            output.write_all(b"\n")?;
            output.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use daily_core::SourceKind;

    fn dispatch(req: Request) -> Response {
        match req {
            Request::SetSource {
                source, enabled, ..
            } => Response::ok(json!({ "kind": source, "enabled": enabled })),
            Request::Status => Response::ok(json!({ "ready": false })),
            _ => Response::err("not here"),
        }
    }

    fn run(lines: &[Value]) -> Vec<Value> {
        let input: String = lines.iter().map(|l| format!("{l}\n")).collect();
        let mut out = Vec::new();
        serve(input.as_bytes(), &mut out, &dispatch).unwrap();
        String::from_utf8(out)
            .unwrap()
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    #[test]
    fn session() {
        let out = run(&[
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"t","version":"0"}}}),
            json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
            json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"sources_configure","arguments":{"source":"github"}}}),
            json!({"jsonrpc":"2.0","id":4,"method":"tools/call","params":{"name":"sync_now","arguments":{}}}),
            json!({"jsonrpc":"2.0","id":5,"method":"tools/call","params":{"name":"sources_test","arguments":{}}}),
            json!({"jsonrpc":"2.0","id":6,"method":"tools/call","params":{"name":"rm_rf"}}),
            json!({"jsonrpc":"2.0","id":7,"method":"resources/list"}),
            json!({"jsonrpc":"2.0","id":8,"method":"ping"}),
        ]);
        assert_eq!(out.len(), 8, "the notification gets no reply");
        assert_eq!(out[0]["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(out[0]["result"]["serverInfo"]["name"], "daily");

        let tools = out[1]["result"]["tools"].as_array().unwrap();
        assert_eq!(
            tools.len(),
            METHODS
                .iter()
                .filter(|m| crate::protocol::agent_facing(m))
                .count()
        );
        assert!(
            !tools
                .iter()
                .filter_map(|t| t["name"].as_str())
                .any(|n| n.starts_with("pair_"))
        );
        let names: Vec<&str> = tools.iter().filter_map(|t| t["name"].as_str()).collect();
        for n in [
            "status",
            "sources_list",
            "sources_configure",
            "sources_test",
            "permissions_check",
            "permissions_request",
            "sync_now",
            "setup_complete",
        ] {
            assert!(names.contains(&n), "missing tool {n}");
        }
        assert!(tools.iter().all(|t| t["inputSchema"]["type"] == "object"));

        assert_eq!(out[2]["result"]["isError"], false);
        let text = out[2]["result"]["content"][0]["text"].as_str().unwrap();
        let v: Value = serde_json::from_str(text).unwrap();
        assert_eq!(v["kind"], json!(SourceKind::Github));
        assert_eq!(v["enabled"], true);

        assert_eq!(out[3]["result"]["isError"], true);
        assert_eq!(out[3]["result"]["content"][0]["text"], "not here");
        assert_eq!(out[4]["result"]["isError"], true, "missing required arg");
        assert_eq!(out[5]["error"]["code"], code::INVALID_PARAMS);
        assert_eq!(out[6]["error"]["code"], code::METHOD_NOT_FOUND);
        assert_eq!(out[7]["result"], json!({}));
    }

    #[test]
    fn unknown_protocol_version_falls_back_and_garbage_is_reported() {
        let out = run(&[
            json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"1999-01-01"}}),
        ]);
        assert_eq!(out[0]["result"]["protocolVersion"], PROTOCOL_VERSION);
        let mut o = Vec::new();
        serve("{oops\n".as_bytes(), &mut o, &dispatch).unwrap();
        let v: Value = serde_json::from_slice(&o).unwrap();
        assert_eq!(v["error"]["code"], code::PARSE_ERROR);
    }
}
