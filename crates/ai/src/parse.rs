//! Parsing of `claude -p` output: the JSON envelope, stream-json lines, and
//! tolerant extraction/repair of the JSON the model wrote.

use crate::error::{AiError, AiResult};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

/// Envelope printed by `--output-format json` (and the last `result` line of
/// `stream-json`). Unknown fields are ignored.
#[derive(Debug, Deserialize)]
struct Envelope {
    #[serde(default)]
    is_error: bool,
    #[serde(default)]
    subtype: Option<String>,
    #[serde(default)]
    result: Option<String>,
    /// Present when `--json-schema` was passed and the model's answer validated.
    #[serde(default)]
    structured_output: Option<Value>,
}

/// Lower-cased substrings that mean "the CLI is not logged in".
const LOGIN_HINTS: &[&str] = &[
    "/login",
    "not logged in",
    "please log in",
    "invalid api key",
    "authentication_error",
    "oauth token",
    "credit balance",
];

/// Map an error message from the CLI to a typed error.
pub(crate) fn classify_error(msg: &str) -> AiError {
    let lower = msg.to_lowercase();
    if LOGIN_HINTS.iter().any(|h| lower.contains(h)) {
        return AiError::CLAUDE;
    }
    AiError::Command(first_line(msg, 200))
}

/// First non-empty line, at most `max` chars, never any later lines.
pub(crate) fn first_line(s: &str, max: usize) -> String {
    let line = s
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    truncate_chars(line, max).to_owned()
}

/// Truncate to at most `max` chars on a char boundary.
pub fn truncate_chars(s: &str, max: usize) -> &str {
    match s.char_indices().nth(max) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

fn from_envelope(env: Envelope) -> AiResult<String> {
    if env.is_error || env.subtype.as_deref().is_some_and(|s| s != "success") {
        let msg = env
            .result
            .or(env.subtype)
            .unwrap_or_else(|| "unknown error".into());
        return Err(classify_error(&msg));
    }
    if let Some(v) = env.structured_output.filter(|v| !v.is_null()) {
        return Ok(v.to_string());
    }
    env.result
        .ok_or_else(|| AiError::Parse("claude envelope has no result".into()))
}

/// Extract the model's text from a `--output-format json` envelope. With
/// `--json-schema`, the validated `structured_output` wins over `result`.
pub fn parse_envelope(out: &[u8]) -> AiResult<String> {
    let text = std::str::from_utf8(out).map_err(|e| AiError::Parse(e.to_string()))?;
    // Some CLI versions print a warning line before the envelope.
    let json = text
        .lines()
        .rev()
        .find(|l| l.trim_start().starts_with('{'))
        .ok_or_else(|| AiError::Parse("no envelope in claude output".into()))?;
    from_envelope(serde_json::from_str(json)?)
}

/// One interesting line of `--output-format stream-json`.
#[derive(Debug, PartialEq)]
pub enum StreamItem {
    /// A partial text chunk (needs `--include-partial-messages`).
    Delta(String),
    /// The final result (or a typed error).
    Done(AiResult<String>),
}

/// Parse one stream-json line. Unknown or uninteresting lines give `None`.
pub fn parse_stream_line(line: &str) -> Option<StreamItem> {
    let line = line.trim();
    if !line.starts_with('{') {
        return None;
    }
    let v: Value = serde_json::from_str(line).ok()?;
    match v.get("type")?.as_str()? {
        "stream_event" => {
            let ev = v.get("event")?;
            if ev.get("type")?.as_str()? != "content_block_delta" {
                return None;
            }
            let delta = ev.get("delta")?;
            if delta.get("type")?.as_str()? != "text_delta" {
                return None;
            }
            Some(StreamItem::Delta(delta.get("text")?.as_str()?.to_owned()))
        }
        "result" => {
            let env: Envelope = match serde_json::from_value(v) {
                Ok(e) => e,
                Err(e) => return Some(StreamItem::Done(Err(e.into()))),
            };
            Some(StreamItem::Done(from_envelope(env)))
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// JSON extraction and repair
// ---------------------------------------------------------------------------

/// The body of the first ``` fenced block, if any.
fn fenced(text: &str) -> Option<&str> {
    let start = text.find("```")?;
    let after = &text[start + 3..];
    // Skip an info string such as `json`.
    let body_start = after.find('\n').map(|i| i + 1).unwrap_or(0);
    let body = &after[body_start..];
    let end = body.find("```").unwrap_or(body.len());
    Some(&body[..end])
}

/// From the first `{`/`[`, the balanced JSON value (string-aware). If the text
/// ends early (truncated output), the missing closers are appended.
fn balanced(text: &str) -> Option<String> {
    let start = text.find(['{', '['])?;
    let mut stack = Vec::new();
    let mut in_str = false;
    let mut escaped = false;
    for (i, ch) in text[start..].char_indices() {
        if in_str {
            match ch {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => in_str = false,
                _ => {}
            }
            continue;
        }
        match ch {
            '"' => in_str = true,
            '{' => stack.push('}'),
            '[' => stack.push(']'),
            '}' | ']' => {
                if stack.pop() != Some(ch) {
                    return None;
                }
                if stack.is_empty() {
                    return Some(text[start..start + i + 1].to_owned());
                }
            }
            _ => {}
        }
    }
    // Truncated: close what is open.
    let mut s = text[start..].trim_end().to_owned();
    if in_str {
        if escaped {
            s.pop();
        }
        s.push('"');
    }
    let trimmed = s.trim_end_matches([',', ':', ' ', '\n', '\t', '\r']).len();
    s.truncate(trimmed);
    while let Some(c) = stack.pop() {
        s.push(c);
    }
    Some(s)
}

/// Remove commas directly before `}`/`]` (outside strings).
fn strip_trailing_commas(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut in_str = false;
    let mut escaped = false;
    let chars: Vec<char> = s.chars().collect();
    for (i, &ch) in chars.iter().enumerate() {
        if in_str {
            match ch {
                _ if escaped => escaped = false,
                '\\' => escaped = true,
                '"' => in_str = false,
                _ => {}
            }
            out.push(ch);
            continue;
        }
        if ch == '"' {
            in_str = true;
        }
        if ch == ',' {
            let next = chars[i + 1..].iter().find(|c| !c.is_whitespace());
            if matches!(next, Some('}' | ']') | None) {
                continue;
            }
        }
        out.push(ch);
    }
    out
}

/// Pull a JSON value out of model text: plain JSON, fenced JSON, JSON with
/// prose around it, trailing commas, or truncated output.
pub fn extract_json_value(text: &str) -> AiResult<Value> {
    let text = text.trim();
    if let Ok(v) = serde_json::from_str::<Value>(text) {
        return Ok(v);
    }
    let mut candidates: Vec<&str> = Vec::with_capacity(2);
    if let Some(f) = fenced(text) {
        candidates.push(f);
    }
    candidates.push(text);
    for c in candidates {
        let Some(b) = balanced(c) else { continue };
        if let Ok(v) = serde_json::from_str::<Value>(&b) {
            return Ok(v);
        }
        if let Ok(v) = serde_json::from_str::<Value>(&strip_trailing_commas(&b)) {
            return Ok(v);
        }
    }
    Err(AiError::Parse("no valid JSON in model output".into()))
}

/// [`extract_json_value`] then deserialize into `T`.
pub fn extract_json<T: DeserializeOwned>(text: &str) -> AiResult<T> {
    Ok(serde_json::from_value(extract_json_value(text)?)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn envelope_result_structured_and_errors() {
        assert_eq!(
            parse_envelope(br#"{"type":"result","is_error":false,"result":"hej"}"#).unwrap(),
            "hej"
        );
        let s = parse_envelope(
            br#"{"type":"result","subtype":"success","is_error":false,"result":"x","structured_output":{"a":1}}"#,
        )
        .unwrap();
        assert_eq!(s, r#"{"a":1}"#);
        assert_eq!(
            parse_envelope(br#"{"is_error":true,"result":"Overloaded"}"#).unwrap_err(),
            AiError::Command("Overloaded".into())
        );
        assert!(
            parse_envelope(
                r#"{"is_error":true,"result":"Not logged in · Please run /login"}"#.as_bytes()
            )
            .unwrap_err()
            .is_setup_needed()
        );
        assert!(
            parse_envelope(b"warning: something\n{\"result\":\"ok\"}\n")
                .unwrap()
                .eq("ok")
        );
        assert!(parse_envelope(b"").is_err());
    }

    #[test]
    fn stream_lines() {
        assert_eq!(
            parse_stream_line(r#"{"type":"system","subtype":"init"}"#),
            None
        );
        assert_eq!(
            parse_stream_line(
                r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hej"}}}"#
            ),
            Some(StreamItem::Delta("Hej".into()))
        );
        assert_eq!(
            parse_stream_line(
                r#"{"type":"result","subtype":"success","is_error":false,"result":"Bye"}"#
            ),
            Some(StreamItem::Done(Ok("Bye".into())))
        );
        assert!(matches!(
            parse_stream_line(r#"{"type":"result","subtype":"error_max_turns","is_error":true}"#),
            Some(StreamItem::Done(Err(AiError::Command(_))))
        ));
        assert_eq!(parse_stream_line("not json"), None);
    }

    #[test]
    fn extract_variants() {
        let want = serde_json::json!({"a": [1, 2]});
        for text in [
            r#"{"a":[1,2]}"#,
            "```json\n{\"a\":[1,2]}\n```",
            "Here is the answer:\n{\"a\":[1,2]}\nHope this helps!",
            "{\"a\":[1,2,],}",
            "{\"a\":[1,2",
        ] {
            assert_eq!(extract_json_value(text).unwrap(), want, "{text}");
        }
        assert_eq!(
            extract_json_value(r#"{"t":"a } b ] c","x":"esc\"aped"}"#).unwrap()["t"],
            "a } b ] c"
        );
        // Truncated inside a string.
        assert_eq!(
            extract_json_value(r#"{"text":"Calm da"#).unwrap()["text"],
            "Calm da"
        );
        assert!(extract_json_value("no json here").is_err());
        assert!(extract_json_value("{]").is_err());
    }

    #[test]
    fn truncate_is_char_safe() {
        assert_eq!(truncate_chars("\u{e5}\u{e4}\u{f6}", 2), "\u{e5}\u{e4}");
        assert_eq!(truncate_chars("ab", 5), "ab");
        assert_eq!(first_line("\n  line one \nline two", 100), "line one");
    }
}
