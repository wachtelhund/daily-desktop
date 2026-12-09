//! The connection to the user's own agent (v0.6.0): webhook URL + auth.
//!
//! - `~/.nod/agent.json` (0600, dir 0700): `webhook_url`, `agent_name`?, `auth`? (`"hmac"`, the
//!   default, or `"header"`), `header_name`? (header mode). Only header mode writes the two
//!   new keys, so an hmac config stays readable by Nod 0.5.x.
//! - The secret (HMAC key, or the header's value) lives ONLY in the Keychain
//!   ([`keychain::SERVICE`] / [`keychain::ACCOUNT`]). Never on disk in plaintext, never in argv,
//!   never in logs or errors.
//! - Auth `hmac`: `X-Daily-Signature` and `X-Nod-Signature`, both
//!   `t=<unix seconds>,v1=<hex HMAC-SHA256(secret, "<t>.<raw body>")>`. Auth `header`:
//!   `<header_name>: <secret>` (e.g. `Authorization: Bearer …`).
//! - Migration from 0.5.x: `~/.nod/agent-webhook-secret` → Keychain (hmac), read back, THEN the
//!   file is deleted. When the Keychain is unavailable the file stays (and keeps signing) and
//!   the move is retried on the next start ([`migrate`]).
//! - No default connection: a fresh install has none until [`connect`].
//! - [`ping`]: an explicit connection test (`kind: "ping"`); the agent answers 2xx and does
//!   nothing else. Never sent automatically.

use daily_agentlink::webhook::{self, AgentConfig};
use daily_core::{Error, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::time::Instant;

pub mod keychain;
pub mod pair;
pub mod transport;

pub use keychain::{KeychainError, MemoryStore, SecretStore, SecretValue, SecurityCli};

pub const AGENT_JSON: &str = webhook::AGENT_JSON;
/// The 0.5.x plaintext secret, migrated into the Keychain.
pub const LEGACY_SECRET_FILE: &str = webhook::SECRET_FILE;
pub const SIGNATURE_HEADERS: [&str; 2] = ["X-Daily-Signature", "X-Nod-Signature"];

/// How requests are authenticated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AuthMode {
    /// HMAC signature headers (the 0.5.x scheme, plus `X-Nod-Signature`).
    Hmac,
    /// A custom header carrying the secret as its value.
    Header { name: String },
}

impl AuthMode {
    pub fn label(&self) -> &'static str {
        match self {
            AuthMode::Hmac => "hmac",
            AuthMode::Header { .. } => "header",
        }
    }
}

/// URL + name + auth mode (the secret is separate, in the Keychain).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    pub webhook_url: String,
    pub agent_name: Option<String>,
    pub auth: AuthMode,
}

/// `agent.json` on disk.
#[derive(Debug, Serialize, Deserialize)]
struct Stored {
    webhook_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    agent_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    auth: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    header_name: Option<String>,
}

/// Header names the secret may not be sent in (transport or signature headers).
const RESERVED_HEADERS: [&str; 7] = [
    "content-type",
    "content-length",
    "host",
    "transfer-encoding",
    "connection",
    "x-daily-signature",
    "x-nod-signature",
];

fn check_header_name(name: &str) -> Result<()> {
    let token = |c: char| c.is_ascii_alphanumeric() || "!#$%&'*+-.^_`|~".contains(c);
    if name.is_empty() || name.len() > 64 || !name.chars().all(token) {
        return Err(Error::Parse(
            "header name: 1 to 64 characters, letters, digits and - only (e.g. Authorization)"
                .into(),
        ));
    }
    if RESERVED_HEADERS.contains(&name.to_ascii_lowercase().as_str()) {
        return Err(Error::Parse(format!(
            "header name {name} is reserved; use e.g. Authorization"
        )));
    }
    Ok(())
}

impl Connection {
    /// The 0.5.x config type (URL checks, loopback http) for this connection.
    pub fn agent_config(&self) -> AgentConfig {
        AgentConfig {
            webhook_url: self.webhook_url.clone(),
            agent_name: self.agent_name.clone(),
        }
    }

    pub fn check(&self) -> Result<()> {
        self.agent_config().check()?;
        if let Some(n) = &self.agent_name
            && (n.chars().count() > 64 || n.chars().any(char::is_control))
        {
            return Err(Error::Parse("agent name: at most 64 characters".into()));
        }
        if let AuthMode::Header { name } = &self.auth {
            check_header_name(name)?;
        }
        Ok(())
    }

    pub fn display_name(&self) -> String {
        self.agent_config().agent_name().to_owned()
    }

    fn to_stored(&self) -> Stored {
        let (auth, header_name) = match &self.auth {
            // Omitted for hmac: older Nod versions reject unknown keys.
            AuthMode::Hmac => (None, None),
            AuthMode::Header { name } => (Some("header".to_owned()), Some(name.clone())),
        };
        Stored {
            webhook_url: self.webhook_url.clone(),
            agent_name: self.agent_name.clone().filter(|n| !n.trim().is_empty()),
            auth,
            header_name,
        }
    }

    fn from_stored(s: Stored) -> Result<Self> {
        let auth = match s.auth.as_deref() {
            None | Some("hmac") => AuthMode::Hmac,
            Some("header") => AuthMode::Header {
                name: s.header_name.ok_or_else(|| {
                    Error::Parse("agent.json: auth \"header\" needs header_name".into())
                })?,
            },
            Some(_) => {
                return Err(Error::Parse(
                    "agent.json: auth must be \"hmac\" or \"header\"".into(),
                ));
            }
        };
        let c = Connection {
            webhook_url: s.webhook_url,
            agent_name: s.agent_name,
            auth,
        };
        c.check()?;
        Ok(c)
    }
}

pub fn config_path(dir: &Path) -> PathBuf {
    dir.join(AGENT_JSON)
}

pub fn legacy_secret_path(dir: &Path) -> PathBuf {
    dir.join(LEGACY_SECRET_FILE)
}

/// Read `agent.json`. `Ok(None)` when there is none. Errors never echo the file (the URL
/// may carry a token).
pub fn load(dir: &Path) -> Result<Option<Connection>> {
    let text = match std::fs::read_to_string(config_path(dir)) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let s: Stored = serde_json::from_str(&text).map_err(|e| {
        Error::Parse(format!(
            "agent.json is not valid (line {}, column {})",
            e.line(),
            e.column()
        ))
    })?;
    Connection::from_stored(s).map(Some)
}

pub(crate) fn private_dir(dir: &Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    Ok(())
}

/// Write `dir/name` (0600, dir 0700) atomically: a private temp file, then rename.
pub(crate) fn write_private(dir: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    private_dir(dir)?;
    let tmp = dir.join(format!(".{name}.tmp-{}", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    f.write_all(bytes)?;
    f.write_all(b"\n")?;
    f.sync_all()?;
    std::fs::rename(&tmp, dir.join(name))?;
    Ok(())
}

/// Write `agent.json` (0600) atomically.
pub fn save(dir: &Path, c: &Connection) -> Result<()> {
    c.check()?;
    write_private(dir, AGENT_JSON, &serde_json::to_vec_pretty(&c.to_stored())?)
}

/// 32 random bytes as 64 hex characters (the 0.5.x format), for "Generate HMAC secret".
pub fn generate_hmac_secret() -> Result<SecretValue> {
    use std::io::Read;
    let mut b = [0u8; 32];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
    let hex: String = b.iter().map(|x| format!("{x:02x}")).collect();
    SecretValue::new(&hex).map_err(|e| Error::Parse(e.to_string()))
}

fn keychain_err(e: KeychainError) -> Error {
    Error::Command(e.to_string())
}

/// Connect (or reconnect): store the secret in the Keychain and verify it, then write
/// `agent.json`, then remove any plaintext secret left from 0.5.x. Nothing is written when the
/// Keychain is unavailable.
pub fn connect(
    dir: &Path,
    store: &dyn SecretStore,
    c: &Connection,
    secret: &SecretValue,
) -> Result<()> {
    c.check()?;
    store.set(secret).map_err(keychain_err)?;
    match store.get().map_err(keychain_err)? {
        Some(v) if v == *secret => {}
        _ => {
            return Err(Error::Command(
                "the Keychain did not return the stored secret; nothing changed".into(),
            ));
        }
    }
    save(dir, c)?;
    remove_if_exists(&legacy_secret_path(dir))?;
    Ok(())
}

fn remove_if_exists(p: &Path) -> Result<()> {
    match std::fs::remove_file(p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// What [`disconnect`] did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Disconnected {
    pub config_removed: bool,
    /// `false` when the Keychain was unavailable (the item is removed on a later disconnect).
    pub keychain_cleared: bool,
}

/// Forget the agent: `agent.json`, the Keychain item and any legacy secret file.
pub fn disconnect(dir: &Path, store: &dyn SecretStore) -> Result<Disconnected> {
    let config_removed = config_path(dir).exists();
    remove_if_exists(&config_path(dir))?;
    remove_if_exists(&legacy_secret_path(dir))?;
    let keychain_cleared = store.delete().is_ok();
    Ok(Disconnected {
        config_removed,
        keychain_cleared,
    })
}

/// The legacy plaintext secret, when present and well-formed.
fn legacy_secret(dir: &Path) -> Option<SecretValue> {
    let text = std::fs::read_to_string(legacy_secret_path(dir)).ok()?;
    SecretValue::new(text.trim()).ok()
}

/// Is a 0.5.x secret file still waiting to move into the Keychain? (No Keychain access: cheap
/// enough for the Settings notice.)
pub fn migration_pending(dir: &Path) -> bool {
    legacy_secret_path(dir).is_file()
}

/// Result of [`migrate`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "migration", rename_all = "snake_case")]
pub enum Migration {
    /// No plaintext secret on disk.
    NotNeeded,
    /// Moved into the Keychain, verified, file deleted.
    Migrated,
    /// The file stays (and keeps working); retried on the next start.
    Pending { reason: String },
}

/// Move `~/.nod/agent-webhook-secret` into the Keychain (hmac mode): store, read back to
/// verify, THEN delete the file. Idempotent; never logs the value.
pub fn migrate(dir: &Path, store: &dyn SecretStore) -> Migration {
    if !migration_pending(dir) {
        return Migration::NotNeeded;
    }
    let Some(file) = legacy_secret(dir) else {
        return Migration::Pending {
            reason: format!("{LEGACY_SECRET_FILE} is malformed; reconnect the agent"),
        };
    };
    let pending = |reason: String| Migration::Pending { reason };
    match store.get() {
        Err(e) => return pending(e.to_string()),
        // Already there (an earlier run stored it but could not delete the file).
        Ok(Some(v)) if v == file => {}
        // A different secret in the Keychain: the file is not ours to overwrite it with.
        Ok(Some(_)) => {
            return pending(
                "the Keychain holds a different secret; reconnect the agent to resolve".into(),
            );
        }
        Ok(None) => {
            if let Err(e) = store.set(&file) {
                return pending(e.to_string());
            }
            match store.get() {
                Ok(Some(v)) if v == file => {}
                Ok(_) => return pending("read-back did not match".into()),
                Err(e) => return pending(e.to_string()),
            }
        }
    }
    match std::fs::remove_file(legacy_secret_path(dir)) {
        Ok(()) => Migration::Migrated,
        Err(e) => pending(format!("could not delete the old file: {}", e.kind())),
    }
}

/// Where the secret is, for `nod agent status` and Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretState {
    Keychain,
    /// 0.5.x file still on disk (used until it moves).
    FileMigrationPending,
    Missing,
    /// The Keychain could not be asked (locked, ssh session).
    KeychainUnavailable,
}

impl SecretState {
    pub fn label(self) -> &'static str {
        match self {
            SecretState::Keychain => "secret in Keychain",
            SecretState::FileMigrationPending => "secret file (migration pending)",
            SecretState::Missing => "no secret: run `nod agent connect`",
            SecretState::KeychainUnavailable => "Keychain unavailable (locked or no login session)",
        }
    }
}

pub fn secret_state(dir: &Path, store: &dyn SecretStore) -> SecretState {
    if migration_pending(dir) {
        return SecretState::FileMigrationPending;
    }
    match store.get() {
        Ok(Some(_)) => SecretState::Keychain,
        Ok(None) => SecretState::Missing,
        Err(_) => SecretState::KeychainUnavailable,
    }
}

/// The secret to send with: the Keychain, else a not-yet-migrated 0.5.x file (delivery keeps
/// working while the Keychain is unavailable).
pub fn load_secret(dir: &Path, store: &dyn SecretStore) -> Result<Option<SecretValue>> {
    match store.get() {
        Ok(Some(v)) => Ok(Some(v)),
        Ok(None) => Ok(legacy_secret(dir)),
        Err(e) => legacy_secret(dir).map(Some).ok_or_else(|| keychain_err(e)),
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// `t=<t>,v1=<hex>`: the 0.5.x signature, keyed with the secret's text.
pub fn signature(secret: &SecretValue, t: i64, body: &[u8]) -> String {
    let mut msg = format!("{t}.").into_bytes();
    msg.extend_from_slice(body);
    format!(
        "t={t},v1={}",
        hex(&webhook::hmac_sha256(secret.expose().as_bytes(), &msg))
    )
}

/// The auth headers for one request body (besides `Content-Type`).
pub fn auth_headers(
    auth: &AuthMode,
    secret: &SecretValue,
    t: i64,
    body: &[u8],
) -> Vec<(String, String)> {
    match auth {
        AuthMode::Hmac => {
            let sig = signature(secret, t, body);
            SIGNATURE_HEADERS
                .iter()
                .map(|h| ((*h).to_owned(), sig.clone()))
                .collect()
        }
        AuthMode::Header { name } => vec![(name.clone(), secret.expose().to_owned())],
    }
}

/// The connection-test body. The agent must answer 2xx and take no action.
pub fn ping_body() -> Result<Vec<u8>> {
    ping_body_with(webhook::new_request_id()?.as_str(), None)
}

/// A ping body with a given id and, if any, the user's `preferences` (v0.8.0: every request
/// carries them).
pub fn ping_body_with(
    request_id: &str,
    preferences: Option<&serde_json::Value>,
) -> Result<Vec<u8>> {
    let mut v = json!({
        "schema": webhook::SCHEMA,
        "request_id": request_id,
        "kind": "ping",
        "title": "Connection test",
    });
    if let Some(p) = preferences {
        v["preferences"] = p.clone();
    }
    Ok(serde_json::to_vec(&v)?)
}

/// Outcome of [`ping`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PingResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub http: Option<u16>,
    pub latency_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The ping's request id (the agent may answer it with a `ping` result).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
}

/// Send one connection test now (explicit user action only).
pub fn ping(
    c: &Connection,
    secret: &SecretValue,
    send: &transport::Sender<'_>,
    now_unix: i64,
) -> Result<PingResult> {
    ping_with(c, secret, send, now_unix, None)
}

/// [`ping`] carrying the user's `preferences`; the result names the request id.
pub fn ping_with(
    c: &Connection,
    secret: &SecretValue,
    send: &transport::Sender<'_>,
    now_unix: i64,
    preferences: Option<&serde_json::Value>,
) -> Result<PingResult> {
    let request_id = webhook::new_request_id()?;
    let body = ping_body_with(&request_id, preferences)?;
    let headers = auth_headers(&c.auth, secret, now_unix, &body);
    let started = Instant::now();
    let out = send(&c.agent_config(), &body, &headers);
    let latency_ms = started.elapsed().as_millis() as u64;
    Ok(match out {
        Ok(code) => PingResult {
            ok: (200..300).contains(&code),
            http: Some(code),
            latency_ms,
            error: (!(200..300).contains(&code))
                .then(|| format!("the webhook answered HTTP {code}")),
            request_id: Some(request_id),
        },
        Err(e) => PingResult {
            ok: false,
            http: None,
            latency_ms,
            error: Some(e),
            request_id: Some(request_id),
        },
    })
}

/// `nod agent status` fields for the connection (presence and state only, never values).
pub fn status_json(dir: &Path, store: &dyn SecretStore) -> serde_json::Value {
    let cfg = load(dir);
    let state = secret_state(dir, store);
    json!({
        "connected": matches!(cfg, Ok(Some(_))) && matches!(state, SecretState::Keychain | SecretState::FileMigrationPending),
        "auth": cfg.as_ref().ok().and_then(Option::as_ref).map(|c| c.auth.label()),
        "header_name": cfg.as_ref().ok().and_then(Option::as_ref).and_then(|c| match &c.auth {
            AuthMode::Header { name } => Some(name.clone()),
            AuthMode::Hmac => None,
        }),
        "secret_state": state,
        "secret": state.label(),
    })
}

#[cfg(test)]
pub(crate) mod testutil {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    pub fn tmpdir(tag: &str) -> PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let d = std::env::temp_dir().join(format!(
            "nod-conn-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
}

#[cfg(test)]
mod tests {
    use super::testutil::tmpdir;
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn mode(p: &Path) -> u32 {
        std::fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    fn hmac_conn() -> Connection {
        Connection {
            webhook_url: "https://agent.example.invalid/nod".into(),
            agent_name: Some("Test Agent".into()),
            auth: AuthMode::Hmac,
        }
    }

    /// A 0.5.x install: agent.json + plaintext secret (0600) in a 0700 dir.
    fn legacy_install(d: &Path) -> String {
        std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::write(
            d.join(AGENT_JSON),
            r#"{"webhook_url": "https://agent.example.invalid/nod", "agent_name": "Old Agent"}"#,
        )
        .unwrap();
        let secret = generate_hmac_secret().unwrap().expose().to_owned();
        std::fs::write(legacy_secret_path(d), format!("{secret}\n")).unwrap();
        std::fs::set_permissions(
            legacy_secret_path(d),
            std::fs::Permissions::from_mode(0o600),
        )
        .unwrap();
        secret
    }

    #[test]
    fn connect_stores_secret_only_in_the_keychain() {
        let d = tmpdir("connect");
        let kc = MemoryStore::default();
        let s = generate_hmac_secret().unwrap();
        connect(&d, &kc, &hmac_conn(), &s).unwrap();
        assert_eq!(kc.get().unwrap(), Some(s.clone()));
        assert_eq!(mode(&config_path(&d)), 0o600);
        assert_eq!(mode(&d), 0o700);
        let text = std::fs::read_to_string(config_path(&d)).unwrap();
        assert!(!text.contains(s.expose()));
        // hmac writes no new keys: Nod 0.5.x still reads it.
        assert!(daily_agentlink::webhook::load_config(&d).unwrap().is_some());
        assert_eq!(load(&d).unwrap(), Some(hmac_conn()));
        assert_eq!(secret_state(&d, &kc), SecretState::Keychain);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn header_mode_roundtrip_and_headers() {
        let d = tmpdir("header");
        let kc = MemoryStore::default();
        let c = Connection {
            auth: AuthMode::Header {
                name: "Authorization".into(),
            },
            ..hmac_conn()
        };
        let s = SecretValue::new("Bearer test-token-0123456789").unwrap();
        connect(&d, &kc, &c, &s).unwrap();
        assert_eq!(load(&d).unwrap(), Some(c.clone()));
        assert_eq!(
            auth_headers(&c.auth, &s, 1, b"{}"),
            vec![(
                "Authorization".into(),
                "Bearer test-token-0123456789".into()
            )]
        );
        for bad in ["", "Content-Type", "x-nod-signature", "Bad Name", "a:b"] {
            let c = Connection {
                auth: AuthMode::Header { name: bad.into() },
                ..hmac_conn()
            };
            assert!(connect(&d, &kc, &c, &s).is_err(), "{bad:?}");
        }
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn hmac_headers_match_the_05x_signature() {
        // A 0.5.x secret file and its signer; the migrated value must sign identically.
        let d = tmpdir("compat");
        let legacy = daily_agentlink::webhook::load_or_create_secret(&d).unwrap();
        let s = legacy_secret(&d).unwrap();
        let h = auth_headers(&AuthMode::Hmac, &s, 1_765_000_000, br#"{"a":1}"#);
        assert_eq!(h.len(), 2);
        assert_eq!(
            (h[0].0.as_str(), h[1].0.as_str()),
            ("X-Daily-Signature", "X-Nod-Signature")
        );
        assert_eq!(h[0].1, h[1].1);
        assert_eq!(h[0].1, legacy.signature(1_765_000_000, br#"{"a":1}"#));
        assert!(legacy.verify(&h[0].1, br#"{"a":1}"#));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn connect_refuses_when_keychain_is_unavailable() {
        let d = tmpdir("locked");
        let kc = MemoryStore::default();
        kc.set_unavailable(true);
        let s = generate_hmac_secret().unwrap();
        assert!(connect(&d, &kc, &hmac_conn(), &s).is_err());
        assert!(
            !config_path(&d).exists(),
            "no config without a stored secret"
        );
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn migration_moves_verifies_then_deletes() {
        let d = tmpdir("migrate");
        let secret = legacy_install(&d);
        let kc = MemoryStore::default();
        assert_eq!(secret_state(&d, &kc), SecretState::FileMigrationPending);
        assert_eq!(migrate(&d, &kc), Migration::Migrated);
        assert_eq!(kc.get().unwrap().unwrap().expose(), secret);
        assert!(!legacy_secret_path(&d).exists());
        assert_eq!(secret_state(&d, &kc), SecretState::Keychain);
        assert_eq!(migrate(&d, &kc), Migration::NotNeeded);
        // agent.json untouched (hmac, name kept).
        let c = load(&d).unwrap().unwrap();
        assert_eq!(
            (c.auth, c.agent_name.as_deref()),
            (AuthMode::Hmac, Some("Old Agent"))
        );
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn locked_keychain_keeps_the_file_and_delivery_working() {
        let d = tmpdir("pending");
        let secret = legacy_install(&d);
        let kc = MemoryStore::default();
        kc.set_unavailable(true);
        assert!(matches!(migrate(&d, &kc), Migration::Pending { .. }));
        assert_eq!(mode(&legacy_secret_path(&d)), 0o600);
        assert_eq!(secret_state(&d, &kc), SecretState::FileMigrationPending);
        // Signing still works from the file.
        assert_eq!(load_secret(&d, &kc).unwrap().unwrap().expose(), secret);
        // Next start: Keychain back, migration completes.
        kc.set_unavailable(false);
        assert_eq!(migrate(&d, &kc), Migration::Migrated);
        assert_eq!(load_secret(&d, &kc).unwrap().unwrap().expose(), secret);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn migration_never_overwrites_a_different_keychain_secret() {
        let d = tmpdir("conflict");
        legacy_install(&d);
        let kc = MemoryStore::default();
        let other = generate_hmac_secret().unwrap();
        kc.set(&other).unwrap();
        assert!(matches!(migrate(&d, &kc), Migration::Pending { .. }));
        assert_eq!(kc.get().unwrap(), Some(other));
        assert!(legacy_secret_path(&d).exists());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn disconnect_forgets_everything() {
        let d = tmpdir("disconnect");
        legacy_install(&d);
        let kc = MemoryStore::default();
        kc.set(&generate_hmac_secret().unwrap()).unwrap();
        let r = disconnect(&d, &kc).unwrap();
        assert!(r.config_removed && r.keychain_cleared);
        assert!(!config_path(&d).exists() && !legacy_secret_path(&d).exists());
        assert_eq!(kc.get().unwrap(), None);
        assert_eq!(load(&d).unwrap(), None);
        assert_eq!(secret_state(&d, &kc), SecretState::Missing);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn ping_reports_status_and_sends_auth() {
        let s = generate_hmac_secret().unwrap();
        let seen = std::sync::Mutex::new(Vec::new());
        let send = |_: &AgentConfig, b: &[u8], h: &[(String, String)]| {
            seen.lock().unwrap().push((h.to_vec(), b.to_vec()));
            Ok(204)
        };
        let r = ping(&hmac_conn(), &s, &send, 1_765_000_000).unwrap();
        assert!(r.ok && r.http == Some(204) && r.error.is_none());
        let (h, b) = seen.lock().unwrap()[0].clone();
        let v: serde_json::Value = serde_json::from_slice(&b).unwrap();
        assert_eq!(
            (v["kind"].as_str(), v["schema"].as_str()),
            (Some("ping"), Some("v1"))
        );
        assert_eq!(v["title"], "Connection test");
        assert!(v["request_id"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(h.iter().any(|(k, _)| k == "X-Nod-Signature"));
        let r = ping(&hmac_conn(), &s, &|_, _, _| Ok(401), 0).unwrap();
        assert!(!r.ok && r.http == Some(401) && r.error.is_some());
        let r = ping(
            &hmac_conn(),
            &s,
            &|_, _, _| Err("could not reach".into()),
            0,
        )
        .unwrap();
        assert!(!r.ok && r.http.is_none());
    }

    #[test]
    fn status_never_shows_values() {
        let d = tmpdir("status");
        let kc = MemoryStore::default();
        let s = generate_hmac_secret().unwrap();
        connect(&d, &kc, &hmac_conn(), &s).unwrap();
        let v = status_json(&d, &kc);
        assert_eq!(v["secret"], "secret in Keychain");
        assert_eq!(v["connected"], true);
        assert!(!v.to_string().contains(s.expose()));
        let _ = std::fs::remove_dir_all(d);
    }
}
