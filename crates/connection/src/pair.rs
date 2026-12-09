//! "Copy connection link" pairing (v0.7.0).
//!
//! The link is [`setup_url`] + `#nod-pair=<CODE>`, CODE = `NODP-XXXX-XXXX-XXXX-XXXX` (16 Crockford
//! base32 characters, 80 bits from the OS CSPRNG). The link holds no URL, secret or name of
//! this Mac: it is a short-lived bearer pairing code, not a credential.
//!
//! `~/.nod/pairing.json` (0600) keeps only SHA-256(salt ‖ code) with a per-code salt, the expiry
//! ([`TTL_SECS`]), wrong attempts (at most [`MAX_ATTEMPTS`], then the code is dead) and, once
//! used, who connected. One code at a time: a new link replaces the old one. A code is
//! consumed only after the connection was saved ([`complete`]). All changes happen under an
//! exclusive lock on `pairing.lock`, so two concurrent `nod agent pair` calls cannot both win.

use daily_core::{Error, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Read;
use std::path::{Path, PathBuf};

/// Where the agent-facing instructions live; the pairing code rides in the fragment.
pub const SETUP_URL: &str =
    "https://raw.githubusercontent.com/wachtelhund/daily-desktop/main/docs/agent-setup.md";
pub const FRAGMENT: &str = "#nod-pair=";
pub const CODE_PREFIX: &str = "NODP-";
pub const TTL_SECS: i64 = 15 * 60;
pub const MAX_ATTEMPTS: u32 = 5;
pub const PAIRING_FILE: &str = "pairing.json";
const LOCK_FILE: &str = "pairing.lock";
const CROCKFORD: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// The setup URL (`NOD_SETUP_URL` overrides it, for tests).
pub fn setup_url() -> String {
    std::env::var("NOD_SETUP_URL")
        .ok()
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| SETUP_URL.to_owned())
}

/// A pairing code. `Debug` is redacted; only the link builder and the user's clipboard see it.
#[derive(Clone, PartialEq, Eq)]
pub struct Code(String);

impl std::fmt::Debug for Code {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Code(<redacted>)")
    }
}

impl Code {
    /// `NODP-XXXX-XXXX-XXXX-XXXX`.
    pub fn expose(&self) -> &str {
        &self.0
    }

    /// The 16 code characters, canonical (no prefix or dashes).
    fn canonical(&self) -> String {
        canonical(&self.0).unwrap_or_default()
    }
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0u8; N];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
    Ok(b)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// A fresh code: 10 random bytes = 80 bits = 16 base32 characters (no bias).
pub fn generate_code() -> Result<Code> {
    let b = random::<10>()?;
    let mut bits: u128 = 0;
    for x in b {
        bits = (bits << 8) | u128::from(x);
    }
    let chars: String = (0..16)
        .rev()
        .map(|i| CROCKFORD[((bits >> (i * 5)) & 31) as usize] as char)
        .collect();
    Ok(Code(format!(
        "{CODE_PREFIX}{}-{}-{}-{}",
        &chars[0..4],
        &chars[4..8],
        &chars[8..12],
        &chars[12..16]
    )))
}

/// Read a code as typed or pasted: the bare code, with or without `NODP-`, any case, dashes or
/// spaces, or the whole link. Crockford aliases: O → 0, I/L → 1. `None` when it cannot be one.
pub fn canonical(input: &str) -> Option<String> {
    let s = input.trim();
    let s = s.rsplit_once(FRAGMENT).map_or(s, |(_, c)| c);
    let s = s.to_ascii_uppercase();
    let mut out = String::with_capacity(20);
    for c in s.chars() {
        let c = match c {
            '-' | ' ' => continue,
            'O' => '0',
            'I' | 'L' => '1',
            c if CROCKFORD.contains(&(c as u8)) && c.is_ascii() => c,
            _ => return None,
        };
        out.push(c);
    }
    // "NODP" with its O read as a zero, however it was separated.
    if out.len() == 20 && out.starts_with("N0DP") {
        out.drain(..4);
    }
    (out.len() == 16).then_some(out)
}

pub fn link(code: &Code) -> String {
    format!("{}{FRAGMENT}{}", setup_url(), code.expose())
}

/// Who paired (shown in the UI; never the secret).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Paired {
    pub agent_name: String,
    /// The webhook URL's host only.
    pub host: String,
    pub at: i64,
}

/// `pairing.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Record {
    salt: String,
    hash: String,
    created_at: i64,
    expires_at: i64,
    attempts: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    paired: Option<Paired>,
}

/// `pair.status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Status {
    /// No link was made (or it was cleared).
    None,
    Waiting {
        expires_at: i64,
    },
    Connected {
        agent_name: String,
        host: String,
        at: i64,
    },
    /// Expired, or burned by too many wrong codes.
    Expired {
        burned: bool,
    },
}

/// Why a code was refused. The messages are meant for the agent running `nod agent pair`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    NoActiveCode,
    Expired,
    AlreadyUsed,
    /// Too many wrong codes: this link is dead.
    Burned,
    Wrong {
        attempts_left: u32,
    },
    Malformed,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let new = "ask the user to copy a new connection link in Quest!";
        match self {
            Refused::NoActiveCode => write!(f, "no pairing link is active: {new}"),
            Refused::Expired => write!(f, "the pairing link has expired: {new}"),
            Refused::AlreadyUsed => write!(f, "the pairing link was already used: {new}"),
            Refused::Burned => write!(f, "too many wrong codes, the pairing link is dead: {new}"),
            Refused::Wrong { attempts_left } => write!(
                f,
                "wrong pairing code ({attempts_left} tries left); use the code from the link exactly"
            ),
            Refused::Malformed => f.write_str(
                "not a pairing code: expected NODP-XXXX-XXXX-XXXX-XXXX (from the link's #nod-pair=)",
            ),
        }
    }
}

impl std::error::Error for Refused {}

fn path(dir: &Path) -> PathBuf {
    dir.join(PAIRING_FILE)
}

fn hash(salt: &[u8], canonical: &str) -> String {
    let mut h = Sha256::new();
    h.update(salt);
    h.update(canonical.as_bytes());
    hex(&h.finalize())
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    s.len()
        .is_multiple_of(2)
        .then(|| {
            (0..s.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
                .collect()
        })
        .flatten()
}

/// Constant-time equality for two hex digests.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// Hold the pairing lock for the life of the guard.
struct Lock(#[allow(dead_code, reason = "held for its Drop")] std::fs::File);

fn lock(dir: &Path) -> Result<Lock> {
    use std::os::unix::fs::OpenOptionsExt;
    crate::private_dir(dir)?;
    let f = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .mode(0o600)
        .open(dir.join(LOCK_FILE))?;
    f.lock()?;
    Ok(Lock(f))
}

fn load(dir: &Path) -> Result<Option<Record>> {
    match std::fs::read_to_string(path(dir)) {
        Ok(t) => Ok(serde_json::from_str(&t).ok()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

fn save(dir: &Path, r: &Record) -> Result<()> {
    crate::write_private(dir, PAIRING_FILE, &serde_json::to_vec_pretty(r)?)
}

/// What [`start`] made: the link (with the code) and when it stops working.
#[derive(Debug, Clone)]
pub struct Started {
    pub code: Code,
    pub link: String,
    pub expires_at: i64,
}

/// Make a new link. Replaces any earlier code (that one stops working at once).
pub fn start(dir: &Path, now: i64) -> Result<Started> {
    let _l = lock(dir)?;
    let code = generate_code()?;
    let salt = random::<16>()?;
    let r = Record {
        salt: hex(&salt),
        hash: hash(&salt, &code.canonical()),
        created_at: now,
        expires_at: now + TTL_SECS,
        attempts: 0,
        paired: None,
    };
    save(dir, &r)?;
    Ok(Started {
        link: link(&code),
        expires_at: r.expires_at,
        code,
    })
}

fn burned(r: &Record) -> bool {
    r.attempts >= MAX_ATTEMPTS
}

pub fn status(dir: &Path, now: i64) -> Result<Status> {
    Ok(match load(dir)? {
        None => Status::None,
        Some(Record {
            paired: Some(p), ..
        }) => Status::Connected {
            agent_name: p.agent_name,
            host: p.host,
            at: p.at,
        },
        Some(r) if burned(&r) => Status::Expired { burned: true },
        Some(r) if now >= r.expires_at => Status::Expired { burned: false },
        Some(r) => Status::Waiting {
            expires_at: r.expires_at,
        },
    })
}

/// Check `input` and, if it is right, run `connect` (which saves the connection) while still
/// holding the lock; the code is consumed only when `connect` succeeded. A wrong code counts
/// as an attempt; anything else (expired, used, a failing `connect`) does not.
pub fn redeem<T>(
    dir: &Path,
    input: &str,
    now: i64,
    connect: impl FnOnce() -> Result<(T, Paired)>,
) -> Result<std::result::Result<T, Refused>> {
    let _l = lock(dir)?;
    let Some(mut r) = load(dir)? else {
        return Ok(Err(Refused::NoActiveCode));
    };
    if r.paired.is_some() {
        return Ok(Err(Refused::AlreadyUsed));
    }
    if burned(&r) {
        return Ok(Err(Refused::Burned));
    }
    if now >= r.expires_at {
        return Ok(Err(Refused::Expired));
    }
    let salt = unhex(&r.salt).ok_or_else(|| Error::Parse("pairing.json is damaged".into()))?;
    let right = canonical(input).is_some_and(|c| same(&hash(&salt, &c), &r.hash));
    if !right {
        r.attempts += 1;
        save(dir, &r)?;
        if canonical(input).is_none() && !burned(&r) {
            return Ok(Err(Refused::Malformed));
        }
        return Ok(Err(if burned(&r) {
            Refused::Burned
        } else {
            Refused::Wrong {
                attempts_left: MAX_ATTEMPTS - r.attempts,
            }
        }));
    }
    let (out, paired) = connect()?;
    r.paired = Some(paired);
    // The hash is useless now; drop it so nothing about the code is left.
    r.hash.clear();
    r.salt.clear();
    save(dir, &r)?;
    Ok(Ok(out))
}

/// The host part of a webhook URL (for "Connected: <name> (<host>)").
pub fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let auth = rest.split(['/', '?', '#']).next().unwrap_or("");
    auth.rsplit_once('@').map_or(auth, |(_, h)| h).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testutil::tmpdir;
    use std::os::unix::fs::PermissionsExt;

    fn ok_connect() -> Result<((), Paired)> {
        Ok((
            (),
            Paired {
                agent_name: "Test Agent".into(),
                host: "agent.example.invalid".into(),
                at: 1,
            },
        ))
    }

    #[test]
    fn code_format_and_parsing() {
        let c = generate_code().unwrap();
        let s = c.expose();
        assert_eq!(s.len(), "NODP-XXXX-XXXX-XXXX-XXXX".len());
        assert!(s.starts_with("NODP-"));
        assert_ne!(generate_code().unwrap(), c);
        let canon = canonical(s).unwrap();
        assert_eq!(canon.len(), 16);
        assert_eq!(
            canonical(&s.to_lowercase()).as_deref(),
            Some(canon.as_str())
        );
        assert_eq!(
            canonical(&s.replace('-', " ")).as_deref(),
            Some(canon.as_str())
        );
        assert_eq!(canonical(&link(&c)).as_deref(), Some(canon.as_str()));
        assert_eq!(
            canonical("nodp-oooo-iiii-llll-0000"),
            canonical("0000-1111-1111-0000")
        );
        assert_eq!(canonical("NODP-UUUU-0000-0000-0000"), None);
        assert_eq!(canonical("NODP-0000"), None);
        assert_eq!(format!("{c:?}"), "Code(<redacted>)");
    }

    #[test]
    fn link_has_nothing_but_the_setup_url_and_code() {
        let c = generate_code().unwrap();
        let l = link(&c);
        assert_eq!(l, format!("{SETUP_URL}#nod-pair={}", c.expose()));
    }

    #[test]
    fn only_a_salted_hash_is_stored() {
        let d = tmpdir("pairstore");
        let s = start(&d, 1000).unwrap();
        let text = std::fs::read_to_string(path(&d)).unwrap();
        assert!(!text.contains(s.code.expose()));
        assert!(!text.contains(&s.code.canonical()));
        let mode = std::fs::metadata(path(&d)).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(s.expires_at, 1000 + TTL_SECS);
        assert_eq!(
            status(&d, 1001).unwrap(),
            Status::Waiting { expires_at: 1900 }
        );
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn happy_path_is_one_time() {
        let d = tmpdir("pairok");
        let s = start(&d, 1000).unwrap();
        redeem(&d, s.code.expose(), 1010, ok_connect)
            .unwrap()
            .unwrap();
        assert!(matches!(
            status(&d, 1011).unwrap(),
            Status::Connected { .. }
        ));
        assert_eq!(
            redeem(&d, s.code.expose(), 1012, ok_connect).unwrap(),
            Err(Refused::AlreadyUsed)
        );
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn five_wrong_codes_burn_it() {
        let d = tmpdir("pairburn");
        let s = start(&d, 1000).unwrap();
        let wrong = generate_code().unwrap();
        for left in (1..MAX_ATTEMPTS).rev() {
            assert_eq!(
                redeem(&d, wrong.expose(), 1001, ok_connect).unwrap(),
                Err(Refused::Wrong {
                    attempts_left: left
                })
            );
        }
        assert_eq!(
            redeem(&d, wrong.expose(), 1001, ok_connect).unwrap(),
            Err(Refused::Burned)
        );
        // Even the right code is refused now.
        assert_eq!(
            redeem(&d, s.code.expose(), 1002, ok_connect).unwrap(),
            Err(Refused::Burned)
        );
        assert_eq!(status(&d, 1003).unwrap(), Status::Expired { burned: true });
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn expiry_and_replacement() {
        let d = tmpdir("pairexp");
        let s = start(&d, 1000).unwrap();
        assert_eq!(
            redeem(&d, s.code.expose(), 1000 + TTL_SECS, ok_connect).unwrap(),
            Err(Refused::Expired)
        );
        assert_eq!(
            status(&d, 1000 + TTL_SECS).unwrap(),
            Status::Expired { burned: false }
        );
        let old = start(&d, 2000).unwrap();
        let new = start(&d, 2001).unwrap();
        assert_eq!(
            redeem(&d, old.code.expose(), 2002, ok_connect).unwrap(),
            Err(Refused::Wrong { attempts_left: 4 })
        );
        redeem(&d, new.code.expose(), 2003, ok_connect)
            .unwrap()
            .unwrap();
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn failed_connect_does_not_consume() {
        let d = tmpdir("pairfail");
        let s = start(&d, 1000).unwrap();
        let r: Result<std::result::Result<(), Refused>> = redeem(&d, s.code.expose(), 1001, || {
            Err(Error::Command("Keychain locked".into()))
        });
        assert!(r.is_err());
        assert!(matches!(status(&d, 1002).unwrap(), Status::Waiting { .. }));
        redeem(&d, s.code.expose(), 1003, ok_connect)
            .unwrap()
            .unwrap();
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn hosts() {
        assert_eq!(
            host_of("https://agent.example.invalid/hook?x=1"),
            "agent.example.invalid"
        );
        assert_eq!(host_of("http://127.0.0.1:8080/h"), "127.0.0.1:8080");
        assert_eq!(
            host_of("https://user:pw@agent.example.invalid/h"),
            "agent.example.invalid"
        );
    }
}
