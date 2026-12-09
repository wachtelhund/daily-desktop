//! Where the connection secret (HMAC key or header value) lives: the macOS Keychain, item
//! service [`SERVICE`], account [`ACCOUNT`]. Never on disk in plaintext, never in argv, never
//! logged.
//!
//! The production backend drives `/usr/bin/security`:
//! - write: `security -i` reads `add-generic-password -U -s … -a … -X <hex>` from **stdin**, so
//!   the value is neither in the process list nor subject to shell-style quoting;
//! - read: `security find-generic-password -s … -a … -w` (value on stdout);
//! - delete: `security delete-generic-password -s … -a …`.
//!
//! Items created through `security` trust that tool in their access list, so reading them back
//! does not prompt again after an (ad-hoc signed) update replaces Nod's binary.
//! `security -i` does not report failures in its exit status: every write is read back.

use daily_core::process;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;
use std::time::Duration;

pub const SERVICE: &str = "dev.wachtelhund.nod";
pub const ACCOUNT: &str = "agent-webhook";

/// A secret value. `Debug` is redacted; there is no `Display`.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretValue(String);

impl std::fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretValue(<redacted>)")
    }
}

impl SecretValue {
    /// Accepts printable ASCII without leading/trailing space, 16..=4096 characters
    /// (header values such as `Bearer …` contain inner spaces).
    pub fn new(s: &str) -> Result<Self, KeychainError> {
        let ok_chars = s.bytes().all(|b| (0x20..0x7f).contains(&b));
        if ok_chars && s.trim() == s && (16..=4096).contains(&s.len()) {
            Ok(Self(s.to_owned()))
        } else {
            Err(KeychainError::Invalid(
                "the secret must be 16 to 4096 printable ASCII characters, no line breaks or surrounding spaces".into(),
            ))
        }
    }

    pub fn expose(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeychainError {
    /// The Keychain cannot be used right now (locked, no GUI session such as ssh, denied).
    Unavailable(String),
    /// The value is not acceptable.
    Invalid(String),
}

impl std::fmt::Display for KeychainError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            KeychainError::Unavailable(m) => write!(f, "Keychain unavailable: {m}"),
            KeychainError::Invalid(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for KeychainError {}

/// Storage for the one connection secret.
pub trait SecretStore: Send + Sync {
    fn get(&self) -> Result<Option<SecretValue>, KeychainError>;
    fn set(&self, value: &SecretValue) -> Result<(), KeychainError>;
    fn delete(&self) -> Result<(), KeychainError>;
}

/// The macOS Keychain through `/usr/bin/security`.
pub struct SecurityCli {
    /// The `security` program (tests point this at a stub).
    pub program: PathBuf,
    /// A specific keychain file; `None` = the user's default keychain.
    pub keychain: Option<PathBuf>,
    pub service: String,
    pub account: String,
}

impl Default for SecurityCli {
    fn default() -> Self {
        Self {
            program: "/usr/bin/security".into(),
            keychain: None,
            service: SERVICE.into(),
            account: ACCOUNT.into(),
        }
    }
}

const TIMEOUT: Duration = Duration::from_secs(15);

fn hex(b: &[u8]) -> String {
    use std::fmt::Write;
    b.iter()
        .fold(String::with_capacity(b.len() * 2), |mut s, x| {
            let _ = write!(s, "{x:02x}");
            s
        })
}

/// `security` reports "could not be found" for a missing item (exit 44).
fn is_not_found(msg: &str) -> bool {
    msg.contains("could not be found") || msg.contains("exit status: 44")
}

impl SecurityCli {
    fn base(&self) -> Command {
        Command::new(&self.program)
    }

    fn item_args(&self, c: &mut Command) {
        c.args(["-s", &self.service, "-a", &self.account]);
    }

    fn keychain_arg(&self, c: &mut Command) {
        if let Some(k) = &self.keychain {
            c.arg(k);
        }
    }

    /// The error text without anything the value could appear in.
    fn unavailable(e: &daily_core::Error) -> KeychainError {
        KeychainError::Unavailable(match e {
            daily_core::Error::Command(m) => m.clone(),
            other => other.to_string(),
        })
    }
}

impl SecretStore for SecurityCli {
    fn get(&self) -> Result<Option<SecretValue>, KeychainError> {
        let mut c = self.base();
        c.arg("find-generic-password");
        self.item_args(&mut c);
        c.arg("-w");
        self.keychain_arg(&mut c);
        match process::run(c, None, TIMEOUT) {
            Ok(out) => {
                let text = String::from_utf8_lossy(&out);
                let v = text.strip_suffix('\n').unwrap_or(&text);
                // A value Nod did not write (or one `security` printed as hex) is not used.
                SecretValue::new(v).map(Some).map_err(|_| {
                    KeychainError::Invalid("the Keychain item is not a valid Nod secret".into())
                })
            }
            Err(e) if is_not_found(&e.to_string()) => Ok(None),
            Err(e) => Err(Self::unavailable(&e)),
        }
    }

    fn set(&self, value: &SecretValue) -> Result<(), KeychainError> {
        let mut line = format!(
            "add-generic-password -U -s {} -a {} -X {}",
            self.service,
            self.account,
            hex(value.expose().as_bytes())
        );
        if let Some(k) = &self.keychain {
            line.push(' ');
            line.push_str(&k.to_string_lossy());
        }
        line.push('\n');
        let mut c = self.base();
        c.arg("-i");
        process::run(c, Some(line.as_bytes()), TIMEOUT).map_err(|e| Self::unavailable(&e))?;
        // `security -i` exits 0 even when a command failed: verify.
        match self.get()? {
            Some(v) if v == *value => Ok(()),
            _ => Err(KeychainError::Unavailable(
                "the value could not be stored (read-back did not match)".into(),
            )),
        }
    }

    fn delete(&self) -> Result<(), KeychainError> {
        let mut c = self.base();
        c.arg("delete-generic-password");
        self.item_args(&mut c);
        self.keychain_arg(&mut c);
        match process::run(c, None, TIMEOUT) {
            Ok(_) => Ok(()),
            Err(e) if is_not_found(&e.to_string()) => Ok(()),
            Err(e) => Err(Self::unavailable(&e)),
        }
    }
}

/// In-memory store for tests (and an "unavailable" switch to simulate a locked Keychain).
#[derive(Default)]
pub struct MemoryStore {
    value: Mutex<Option<SecretValue>>,
    unavailable: std::sync::atomic::AtomicBool,
}

impl MemoryStore {
    pub fn set_unavailable(&self, on: bool) {
        self.unavailable
            .store(on, std::sync::atomic::Ordering::Relaxed);
    }
    fn check(&self) -> Result<(), KeychainError> {
        if self.unavailable.load(std::sync::atomic::Ordering::Relaxed) {
            Err(KeychainError::Unavailable("locked (simulated)".into()))
        } else {
            Ok(())
        }
    }
}

impl SecretStore for MemoryStore {
    fn get(&self) -> Result<Option<SecretValue>, KeychainError> {
        self.check()?;
        Ok(self.value.lock().map_or(None, |g| g.clone()))
    }
    fn set(&self, value: &SecretValue) -> Result<(), KeychainError> {
        self.check()?;
        if let Ok(mut g) = self.value.lock() {
            *g = Some(value.clone());
        }
        Ok(())
    }
    fn delete(&self) -> Result<(), KeychainError> {
        self.check()?;
        if let Ok(mut g) = self.value.lock() {
            *g = None;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::tmpdir;
    use std::os::unix::fs::PermissionsExt;

    /// A stand-in for `/usr/bin/security`: keeps the item in a file, logs argv (never the
    /// value: the test checks that), and fails like the real tool when told to.
    fn stub(dir: &std::path::Path) -> SecurityCli {
        let prog = dir.join("security");
        let script = r#"#!/bin/sh
d=$(dirname "$0")
echo "$*" >> "$d/argv.log"
[ -f "$d/locked" ] && { echo "security: SecKeychainSearchCopyNext: User interaction is not allowed." >&2; exit 36; }
case "$1" in
  -i)
    read -r cmd rest
    hex=$(printf '%s\n' "$rest" | sed -n 's/.* -X \([0-9a-f]*\).*/\1/p')
    printf '%s' "$hex" | xxd -r -p > "$d/item"
    ;;
  find-generic-password)
    [ -f "$d/item" ] || { echo "security: The specified item could not be found in the keychain." >&2; exit 44; }
    cat "$d/item"; echo
    ;;
  delete-generic-password)
    [ -f "$d/item" ] || { echo "security: The specified item could not be found in the keychain." >&2; exit 44; }
    rm -f "$d/item"
    ;;
esac
"#;
        std::fs::write(&prog, script).unwrap();
        std::fs::set_permissions(&prog, std::fs::Permissions::from_mode(0o755)).unwrap();
        SecurityCli {
            program: prog,
            ..Default::default()
        }
    }

    #[test]
    fn security_cli_roundtrip_keeps_the_value_out_of_argv() {
        let d = tmpdir("kc");
        let kc = stub(&d);
        assert_eq!(kc.get().unwrap(), None);
        let v = SecretValue::new(r#"Bearer a"b\c d 0123456789"#).unwrap();
        kc.set(&v).unwrap();
        assert_eq!(kc.get().unwrap(), Some(v.clone()));
        let argv = std::fs::read_to_string(d.join("argv.log")).unwrap();
        assert!(
            !argv.contains("0123456789"),
            "secret leaked into argv: {argv}"
        );
        assert!(argv.contains("find-generic-password -s dev.wachtelhund.nod -a agent-webhook -w"));
        kc.delete().unwrap();
        assert_eq!(kc.get().unwrap(), None);
        kc.delete().unwrap(); // idempotent
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn locked_keychain_is_unavailable() {
        let d = tmpdir("kclocked");
        let kc = stub(&d);
        std::fs::write(d.join("locked"), "").unwrap();
        assert!(matches!(kc.get(), Err(KeychainError::Unavailable(_))));
        let v = SecretValue::new("0123456789abcdef0123").unwrap();
        assert!(matches!(kc.set(&v), Err(KeychainError::Unavailable(_))));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn secret_rules_and_redaction() {
        assert!(SecretValue::new("short").is_err());
        assert!(SecretValue::new(" leading-space-0123456").is_err());
        assert!(SecretValue::new("line\nbreak-0123456789").is_err());
        let v = SecretValue::new("Bearer abcdefghijklmnop").unwrap();
        assert_eq!(format!("{v:?}"), "SecretValue(<redacted>)");
    }
}
