//! `nod agent connect|disconnect|ping` (and the same calls for Settings > Agent / onboarding).
//! Owner: daily-update. The secret goes to the Keychain only; outputs never contain it, except
//! a generated HMAC secret, which is shown exactly once so the user can give it to their agent.

use crate::agent;
use daily_connection::{AuthMode, Connection, SecretStore, SecretValue};
use daily_core::{Error, Result};
use serde_json::{Value, json};
use std::path::Path;

/// Where the secret for `connect` comes from.
pub enum SecretSource {
    /// Read from stdin (one line; the trailing newline is dropped).
    Stdin(String),
    /// Generate a new HMAC secret (shown once in the output).
    Generate,
}

pub struct ConnectArgs {
    pub url: String,
    pub name: Option<String>,
    pub auth: AuthMode,
    pub secret: SecretSource,
}

/// Connect (or reconnect) the agent.
pub fn connect(args: ConnectArgs) -> Result<Value> {
    connect_in(&agent::dir(), agent::secret_store().as_ref(), args)
}

pub fn connect_in(dir: &Path, store: &dyn SecretStore, args: ConnectArgs) -> Result<Value> {
    let (secret, generated) = match args.secret {
        SecretSource::Generate => {
            if !matches!(args.auth, AuthMode::Hmac) {
                return Err(Error::Parse(
                    "--generate-secret is for --auth hmac; header mode takes the value your agent gave you"
                        .into(),
                ));
            }
            (daily_connection::generate_hmac_secret()?, true)
        }
        SecretSource::Stdin(text) => {
            let line = text.strip_suffix('\n').unwrap_or(&text);
            let line = line.strip_suffix('\r').unwrap_or(line);
            (
                SecretValue::new(line).map_err(|e| Error::Parse(e.to_string()))?,
                false,
            )
        }
    };
    let c = Connection {
        webhook_url: args.url,
        agent_name: args.name,
        auth: args.auth,
    };
    daily_connection::connect(dir, store, &c, &secret)?;
    let mut v = json!({
        "connected": true,
        "agent_name": c.display_name(),
        "auth": c.auth.label(),
        "secret": "secret in Keychain",
    });
    if generated {
        // Shown once; afterwards it only exists in the Keychain.
        v["generated_secret"] = json!(secret.expose());
    }
    Ok(v)
}

pub fn disconnect() -> Result<Value> {
    let d = daily_connection::disconnect(&agent::dir(), agent::secret_store().as_ref())?;
    Ok(serde_json::to_value(d)?)
}

/// `nod agent ping`: one connection test now. Explicit only, never automatic.
pub fn ping() -> Result<Value> {
    ping_in(
        &agent::dir(),
        agent::secret_store().as_ref(),
        &daily_connection::transport::curl_send,
    )
}

pub fn ping_in(
    dir: &Path,
    store: &dyn SecretStore,
    send: &daily_connection::transport::Sender<'_>,
) -> Result<Value> {
    let Some(c) = daily_connection::load(dir)? else {
        return Ok(json!({ "ok": false, "error": "no agent connected: run `nod agent connect`" }));
    };
    let Some(secret) = daily_connection::load_secret(dir, store)? else {
        return Ok(json!({ "ok": false, "error": "no secret: run `nod agent connect`" }));
    };
    let now = chrono::Utc::now().timestamp();
    Ok(serde_json::to_value(daily_connection::ping(
        &c, &secret, send, now,
    )?)?)
}

// ---------------------------------------------------------------------------
// "Copy connection link" pairing (v0.7.0)
// ---------------------------------------------------------------------------

fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// `pair.start` / `nod agent link`: a new one-time link (the old one stops working).
pub fn pair_start() -> Result<Value> {
    pair_start_in(&agent::dir(), now())
}

pub fn pair_start_in(dir: &Path, now: i64) -> Result<Value> {
    let s = daily_connection::pair::start(dir, now)?;
    Ok(json!({ "link": s.link, "expires_at": s.expires_at,
               "valid_secs": daily_connection::pair::TTL_SECS }))
}

/// `pair.status`: `none`, `waiting` (+ `expires_at`), `connected` (+ `agent_name`, `host`)
/// or `expired` (+ `burned`).
pub fn pair_status() -> Result<Value> {
    Ok(serde_json::to_value(daily_connection::pair::status(
        &agent::dir(),
        now(),
    )?)?)
}

/// Split `nod agent pair` stdin into (code, secret): with both flags line 1 is the code and
/// line 2 the secret; with one flag all of stdin (one line) is that value.
pub fn split_pair_stdin(
    stdin: &str,
    code_stdin: bool,
    secret_stdin: bool,
) -> Result<(Option<String>, Option<String>)> {
    let mut lines = stdin.lines().map(|l| l.trim_end_matches('\r'));
    let mut take = |what: &str| {
        lines
            .next()
            .map(str::to_owned)
            .filter(|l| !l.trim().is_empty())
            .ok_or_else(|| Error::Parse(format!("stdin: missing the {what} line")))
    };
    let code = if code_stdin {
        Some(take("code")?)
    } else {
        None
    };
    let secret = if secret_stdin {
        Some(take(if code_stdin {
            "secret (line 2)"
        } else {
            "secret"
        })?)
    } else {
        None
    };
    if lines.any(|l| !l.trim().is_empty()) {
        return Err(Error::Parse(
            "stdin: unexpected extra lines (line 1 = code, line 2 = secret)".into(),
        ));
    }
    Ok((code, secret))
}

/// `nod agent pair --code-stdin --url …`, run by the agent on this Mac.
pub struct PairArgs {
    pub code: String,
    pub url: String,
    pub name: Option<String>,
    pub auth: AuthMode,
    /// The secret from stdin; `None` = generate an HMAC secret (hmac mode only).
    pub secret: Option<String>,
}

pub fn pair(args: PairArgs) -> Result<Value> {
    pair_in(
        &agent::dir(),
        agent::secret_store().as_ref(),
        args,
        &daily_connection::transport::curl_send,
        now(),
    )
}

/// Check everything that does not depend on the code first (bad arguments cost no attempt),
/// then redeem the code; the connection is saved inside the redeem, and the code is consumed
/// only if that worked. Then one signed ping.
pub fn pair_in(
    dir: &Path,
    store: &dyn SecretStore,
    args: PairArgs,
    send: &daily_connection::transport::Sender<'_>,
    now: i64,
) -> Result<Value> {
    let c = Connection {
        webhook_url: args.url,
        agent_name: args.name,
        auth: args.auth,
    };
    c.check()?;
    let given = match args.secret {
        Some(text) => {
            let line = text.strip_suffix('\n').unwrap_or(&text);
            let line = line.strip_suffix('\r').unwrap_or(line);
            Some(SecretValue::new(line).map_err(|e| Error::Parse(e.to_string()))?)
        }
        None if matches!(c.auth, AuthMode::Header { .. }) => {
            return Err(Error::Parse(
                "--auth header needs the header value on stdin (--secret-stdin)".into(),
            ));
        }
        None => None,
    };
    let generated = given.is_none();
    let redeemed = daily_connection::pair::redeem(dir, &args.code, now, || {
        let secret = match given {
            Some(s) => s,
            None => daily_connection::generate_hmac_secret()?,
        };
        daily_connection::connect(dir, store, &c, &secret)?;
        let paired = daily_connection::pair::Paired {
            agent_name: c.display_name(),
            host: daily_connection::pair::host_of(&c.webhook_url),
            at: now,
        };
        Ok((secret, paired))
    })?;
    let secret = match redeemed {
        Ok(s) => s,
        Err(refused) => return Ok(json!({ "paired": false, "error": refused.to_string() })),
    };
    let ping = daily_connection::ping(&c, &secret, send, now)?;
    let mut v = json!({
        "paired": true,
        "agent_name": c.display_name(),
        "auth": c.auth.label(),
        "secret_storage": "Nod keeps the secret in the macOS Keychain",
        "ping": ping,
    });
    if generated {
        // Printed once, here, for the agent's own secret store.
        v["secret"] = json!(secret.expose());
        v["secret_note"] =
            json!("store this HMAC secret in your secret store now; Nod never shows it again");
    }
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use daily_connection::MemoryStore;

    fn tmp(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("nod-connect-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn generated_secret_is_shown_once_and_kept_in_the_keychain() {
        let d = tmp("gen");
        let kc = MemoryStore::default();
        let v = connect_in(
            &d,
            &kc,
            ConnectArgs {
                url: "https://agent.example.invalid/hook".into(),
                name: Some("Test Agent".into()),
                auth: AuthMode::Hmac,
                secret: SecretSource::Generate,
            },
        )
        .unwrap();
        let shown = v["generated_secret"].as_str().unwrap().to_owned();
        assert_eq!(kc.get().unwrap().unwrap().expose(), shown);
        let on_disk = std::fs::read_to_string(d.join("agent.json")).unwrap();
        assert!(!on_disk.contains(&shown));
        // Ping signs with it; the result carries no secret.
        let p = ping_in(&d, &kc, &|_, _, h| {
            assert_eq!(h.len(), 2);
            Ok(200)
        })
        .unwrap();
        assert_eq!(p["ok"], true);
        assert!(!p.to_string().contains(&shown));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn header_mode_from_stdin() {
        let d = tmp("hdr");
        let kc = MemoryStore::default();
        let v = connect_in(
            &d,
            &kc,
            ConnectArgs {
                url: "https://agent.example.invalid/hook".into(),
                name: None,
                auth: AuthMode::Header {
                    name: "Authorization".into(),
                },
                secret: SecretSource::Stdin("Bearer test-token-0123456789\n".into()),
            },
        )
        .unwrap();
        assert!(v.get("generated_secret").is_none());
        assert_eq!(
            kc.get().unwrap().unwrap().expose(),
            "Bearer test-token-0123456789"
        );
        let p = ping_in(&d, &kc, &|_, _, h| {
            assert_eq!(h[0].0, "Authorization");
            Ok(503)
        })
        .unwrap();
        assert_eq!(
            (p["ok"].as_bool(), p["http"].as_u64()),
            (Some(false), Some(503))
        );
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn ping_without_connection_says_so() {
        let d = tmp("none");
        let p = ping_in(&d, &MemoryStore::default(), &|_, _, _| panic!("no send")).unwrap();
        assert_eq!(p["ok"], false);
        let _ = std::fs::remove_dir_all(d);
    }

    fn pair_args(code: &str, auth: AuthMode, secret: Option<&str>) -> PairArgs {
        PairArgs {
            code: code.into(),
            url: "https://agent.example.invalid/hook".into(),
            name: Some("Test Agent".into()),
            auth,
            secret: secret.map(str::to_owned),
        }
    }

    fn link_code(v: &Value) -> String {
        v["link"]
            .as_str()
            .unwrap()
            .rsplit_once("#nod-pair=")
            .unwrap()
            .1
            .to_owned()
    }

    #[test]
    fn pair_happy_path_generates_signs_and_consumes() {
        let d = tmp("pairhappy");
        let kc = MemoryStore::default();
        let started = pair_start_in(&d, 1000).unwrap();
        let code = link_code(&started);
        let sent = std::sync::Mutex::new(Vec::new());
        let v = pair_in(
            &d,
            &kc,
            pair_args(&code, AuthMode::Hmac, None),
            &|_, b, h| {
                sent.lock().unwrap().push((b.to_vec(), h.to_vec()));
                Ok(204)
            },
            1001,
        )
        .unwrap();
        assert_eq!(v["paired"], true);
        assert_eq!(v["ping"]["ok"], true);
        let secret = v["secret"].as_str().unwrap().to_owned();
        assert_eq!(kc.get().unwrap().unwrap().expose(), secret);
        let (body, headers) = sent.lock().unwrap()[0].clone();
        let sv = SecretValue::new(&secret).unwrap();
        let t = headers[0]
            .1
            .split(',')
            .next()
            .unwrap()
            .trim_start_matches("t=")
            .parse()
            .unwrap();
        assert_eq!(headers[0].1, daily_connection::signature(&sv, t, &body));
        for f in ["agent.json", "pairing.json"] {
            let text = std::fs::read_to_string(d.join(f)).unwrap();
            assert!(!text.contains(&secret) && !text.contains(&code), "{f}");
        }
        let st = daily_connection::pair::status(&d, 1002).unwrap();
        assert!(
            matches!(st, daily_connection::pair::Status::Connected { ref agent_name, .. } if agent_name == "Test Agent")
        );
        // One use only.
        let again = pair_in(
            &d,
            &kc,
            pair_args(&code, AuthMode::Hmac, None),
            &|_, _, _| Ok(200),
            1003,
        )
        .unwrap();
        assert_eq!(again["paired"], false);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn pair_header_mode_needs_stdin_and_bad_args_cost_no_attempt() {
        let d = tmp("pairhdr");
        let kc = MemoryStore::default();
        let code = link_code(&pair_start_in(&d, 1000).unwrap());
        let hdr = AuthMode::Header {
            name: "Authorization".into(),
        };
        for _ in 0..6 {
            assert!(
                pair_in(
                    &d,
                    &kc,
                    pair_args(&code, hdr.clone(), None),
                    &|_, _, _| Ok(200),
                    1001
                )
                .is_err()
            );
        }
        let v = pair_in(
            &d,
            &kc,
            pair_args(&code, hdr, Some("Bearer test-token-0123456789\n")),
            &|_, _, h| {
                assert_eq!(
                    h[0],
                    (
                        "Authorization".into(),
                        "Bearer test-token-0123456789".into()
                    )
                );
                Ok(200)
            },
            1002,
        )
        .unwrap();
        assert_eq!(v["paired"], true);
        assert!(v.get("secret").is_none(), "a given secret is never echoed");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn pair_stdin_lines() {
        let s = |a: &str, c, k| split_pair_stdin(a, c, k);
        assert_eq!(
            s("NODP-1\n", true, false).unwrap(),
            (Some("NODP-1".into()), None)
        );
        assert_eq!(
            s("NODP-1\r\nBearer x y\n", true, true).unwrap(),
            (Some("NODP-1".into()), Some("Bearer x y".into()))
        );
        assert_eq!(s("tok\n", false, true).unwrap(), (None, Some("tok".into())));
        assert_eq!(s("", false, false).unwrap(), (None, None));
        assert!(s("NODP-1\n", true, true).is_err(), "secret line missing");
        assert!(s("\n", true, false).is_err());
        assert!(s("a\nb\n", true, false).is_err(), "extra line");
    }

    #[test]
    fn pair_failing_keychain_keeps_the_code() {
        let d = tmp("pairkc");
        let kc = MemoryStore::default();
        let code = link_code(&pair_start_in(&d, 1000).unwrap());
        kc.set_unavailable(true);
        assert!(
            pair_in(
                &d,
                &kc,
                pair_args(&code, AuthMode::Hmac, None),
                &|_, _, _| Ok(200),
                1001
            )
            .is_err()
        );
        kc.set_unavailable(false);
        let v = pair_in(
            &d,
            &kc,
            pair_args(&code, AuthMode::Hmac, None),
            &|_, _, _| Ok(200),
            1002,
        )
        .unwrap();
        assert_eq!(v["paired"], true);
        let _ = std::fs::remove_dir_all(d);
    }
}
