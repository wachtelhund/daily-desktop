//! Every JSON example in `docs/agent-protocol.md` and the agent integration guides is checked
//! against the real parsers.
//!
//! Each ```json block must be directly preceded by a marker line `<!-- check: <what> -->`:
//! `mail`, `calendar`, `projects`, `matters`, `memory`, `agent` (results), `request` (a webhook
//! body), or `pending-request` / `pending-agent` / `pending-matters` for shapes of a Nod version
//! that has not shipped yet. Pending examples must be valid JSON, and today's parser must still
//! reject them. When the code lands, that check fails: switch the marker to `request` / `agent`
//! / `matters`. `pending-json` is for feeds with no parser yet (only checked as JSON).

use daily_agentlink::ingest;
use daily_agentlink::webhook::{RequestBody, hmac_sha256};
use serde_json::Value;

const DOC: &str = include_str!("../../../docs/agent-protocol.md");
/// Every agent-facing document (name, text).
const DOCS: &[(&str, &str)] = &[
    ("docs/agent-protocol.md", DOC),
    (
        "docs/agent-setup.md",
        include_str!("../../../docs/agent-setup.md"),
    ),
    (
        "integrations/grokbot/INSTRUCTIONS.md",
        include_str!("../../../integrations/grokbot/INSTRUCTIONS.md"),
    ),
    (
        "integrations/grokbot/SETUP.md",
        include_str!("../../../integrations/grokbot/SETUP.md"),
    ),
    (
        "integrations/grokbot/routines/realtime-mail.md",
        include_str!("../../../integrations/grokbot/routines/realtime-mail.md"),
    ),
    (
        "integrations/grokbot/routines/hourly-sync.md",
        include_str!("../../../integrations/grokbot/routines/hourly-sync.md"),
    ),
    (
        "integrations/grokbot/routines/app-requests.md",
        include_str!("../../../integrations/grokbot/routines/app-requests.md"),
    ),
];
const PROJECTS_BASE: &str = "https://projects.example.invalid/";
/// The only real URLs the docs may use: raw files of this public repository (the connection
/// link points at docs/agent-setup.md there).
const REPO_RAW: &str = "https://raw.githubusercontent.com/wachtelhund/daily-desktop/main/";

struct Example {
    file: &'static str,
    check: String,
    line: usize,
    json: String,
}

fn examples(file: &'static str, text: &str) -> Vec<Example> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if lines[i].trim() == "```json" {
            let marker = i
                .checked_sub(1)
                .and_then(|j| lines[j].trim().strip_prefix("<!-- check: "))
                .and_then(|m| m.strip_suffix(" -->"))
                .unwrap_or_else(|| {
                    panic!("{file}:{}: ```json block without a check marker", i + 1)
                });
            let start = i + 1;
            let end = (start..lines.len())
                .find(|&j| lines[j].trim() == "```")
                .unwrap_or_else(|| panic!("{file}:{}: unclosed ```json block", i + 1));
            out.push(Example {
                file,
                check: marker.to_owned(),
                line: i + 1,
                json: lines[start..end].join("\n"),
            });
            i = end;
        }
        i += 1;
    }
    out
}

fn request(v: &Value) -> Result<(), String> {
    let body: RequestBody = serde_json::from_value(v.clone()).map_err(|e| e.to_string())?;
    body.validate().map_err(|e| e.to_string())
}

fn agent(v: &Value) -> Result<(), String> {
    let b = ingest::parse_agent(v).map_err(|e| format!("{e:?}"))?;
    let warnings: Vec<_> = b.items.iter().flat_map(|i| &i.item_warnings).collect();
    match warnings.is_empty() && b.warnings.is_empty() {
        true => Ok(()),
        false => Err(format!("warnings: {warnings:?} {:?}", b.warnings)),
    }
}

fn check(ex: &Example) -> Result<(), String> {
    let v: Value = serde_json::from_str(&ex.json).map_err(|e| format!("not JSON: {e}"))?;
    let err = |e: ingest::IngestError| format!("{e:?}");
    match ex.check.as_str() {
        "mail" => ingest::parse_mail(&v).map(drop).map_err(err),
        "calendar" => ingest::parse_events(&v).map(drop).map_err(err),
        "projects" => {
            let b = ingest::parse_arc(&v, Some(PROJECTS_BASE)).map_err(err)?;
            match b.warnings.is_empty() {
                true => Ok(()),
                false => Err(format!("warnings: {:?}", b.warnings)),
            }
        }
        "matters" => {
            let b = ingest::parse_matters(&v).map_err(err)?;
            match b.warnings.is_empty() {
                true => Ok(()),
                false => Err(format!("warnings: {:?}", b.warnings)),
            }
        }
        "memory" => {
            let b = ingest::parse_memory(&v).map_err(err)?;
            match b.warnings.is_empty() {
                true => Ok(()),
                false => Err(format!("warnings: {:?}", b.warnings)),
            }
        }
        "sources" => {
            let b = ingest::sources::parse_sources(&v).map_err(err)?;
            match b.warnings.is_empty() {
                true => Ok(()),
                false => Err(format!("warnings: {:?}", b.warnings)),
            }
        }
        "items" => {
            let b = ingest::sources::parse_items(&v).map_err(err)?;
            match b.warnings.is_empty() {
                true => Ok(()),
                false => Err(format!("warnings: {:?}", b.warnings)),
            }
        }
        "agent" => agent(&v),
        // The connection test body (built by Nod's connection crate, not a webhook request
        // kind): exactly these four keys.
        "ping" => {
            let o = v.as_object().ok_or("not an object")?;
            let mut keys: Vec<&str> = o.keys().map(String::as_str).collect();
            keys.sort_unstable();
            match keys == ["kind", "request_id", "schema", "title"]
                && v["schema"] == "v1"
                && v["kind"] == "ping"
                && v["title"] == "Connection test"
            {
                true => Ok(()),
                false => Err("a ping body is {schema:\"v1\", request_id, kind:\"ping\", title:\"Connection test\"}".into()),
            }
        }
        "request" => request(&v),
        "pending-request" => match request(&v) {
            Ok(()) => Err("this Nod now accepts it: change the marker to `request`".into()),
            Err(_) => Ok(()),
        },
        // A feed whose parser does not exist yet (sources, items): valid JSON only. Switch the
        // marker to the feed's own check once the parser lands.
        "pending-json" => Ok(()),
        "pending-matters" => match ingest::parse_matters(&v) {
            Ok(b) if b.warnings.is_empty() => {
                Err("this Nod now accepts it: change the marker to `matters`".into())
            }
            _ => Ok(()),
        },
        "pending-agent" => match agent(&v) {
            Ok(()) => Err("this Nod now accepts it: change the marker to `agent`".into()),
            Err(_) => Ok(()),
        },
        other => Err(format!("unknown check marker {other:?}")),
    }
}

#[test]
fn every_doc_example_matches_the_parser() {
    let all: Vec<Example> = DOCS.iter().flat_map(|(f, t)| examples(f, t)).collect();
    assert!(all.len() >= 20, "found only {} examples", all.len());
    let failures: Vec<String> = all
        .iter()
        .filter_map(|ex| {
            check(ex)
                .err()
                .map(|e| format!("{}:{} ({}): {e}", ex.file, ex.line, ex.check))
        })
        .collect();
    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
    for kind in [
        "mail", "calendar", "projects", "matters", "memory", "agent", "request",
    ] {
        assert!(
            all.iter()
                .any(|e| e.file == "docs/agent-protocol.md" && e.check == kind),
            "no {kind} example in the doc"
        );
    }
}

/// The signature test vector in the doc matches Nod's own HMAC.
#[test]
fn signature_test_vector_matches() {
    let body = r#"{"schema":"v1","request_id":"r-ping-1","kind":"ping","title":"Connection test"}"#;
    let mac = hmac_sha256(
        b"example-secret-not-real",
        format!("1765180800.{body}").as_bytes(),
    );
    let hex: String = mac.iter().map(|b| format!("{b:02x}")).collect();
    assert!(
        DOC.contains(&format!("`{body}` gives\n`v1={hex}`")),
        "v1={hex}"
    );
}

/// Docs use only example.invalid hosts or `<placeholders>`: no real webhook or internal URLs.
#[test]
fn doc_urls_are_examples_only() {
    for (file, text) in DOCS {
        for (n, line) in text.lines().enumerate() {
            for (i, _) in line.match_indices("https://") {
                let host: String = line[i + 8..]
                    .chars()
                    .take_while(|c| c.is_ascii_alphanumeric() || ".-<>".contains(*c))
                    .collect();
                let own_repo = line[i..].starts_with(REPO_RAW);
                assert!(
                    own_repo
                        || host.is_empty()
                        || host.starts_with('<')
                        || host.ends_with("example.invalid"),
                    "{file}:{}: {host}",
                    n + 1
                );
            }
        }
    }
}

/// The guides stay generic: placeholders, no personal names or ids.
#[test]
fn grokbot_guides_use_placeholders() {
    for (file, text) in DOCS.iter().filter(|(f, _)| f.starts_with("integrations/")) {
        assert!(
            text.contains("{{AGENT_NAME}}"),
            "{file}: use {{{{AGENT_NAME}}}}"
        );
        for (n, line) in text.lines().enumerate() {
            let real_address = line.contains('@')
                && !line.contains("{{USER_EMAIL}}")
                && !line.contains("example.invalid");
            assert!(!real_address, "{file}:{}: use {{{{USER_EMAIL}}}}", n + 1);
        }
    }
}
