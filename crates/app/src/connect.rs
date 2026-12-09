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
}
