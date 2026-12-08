//! `.emlx` files: locating them in the Mail store and turning them into
//! plain text.
//!
//! An `.emlx` file is a decimal byte count on the first line, then that many
//! bytes of RFC 822 message, then an XML property list with Mail's flags.
//! `.partial.emlx` has the same shape with attachments left out.
//!
//! Layout (Mail V10):
//! `V10/<account>/<Box>.mbox[/<Sub>.mbox]/<store-uuid>/Data/<shard>/Messages/<ROWID>.emlx`,
//! where `<shard>` is the decimal digits of `ROWID / 1000` reversed, one per
//! directory level (none when `ROWID < 1000`).

use crate::text;
use daily_core::{Error, Result};
use std::path::{Path, PathBuf};

/// The RFC 822 part of an `.emlx` file. Tolerates a missing or wrong length
/// line by falling back to the whole remainder.
pub fn rfc822_slice(data: &[u8]) -> &[u8] {
    let Some(nl) = data.iter().position(|&b| b == b'\n') else {
        return data;
    };
    let rest = &data[nl + 1..];
    match std::str::from_utf8(&data[..nl])
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
    {
        Some(n) if n <= rest.len() => &rest[..n],
        Some(_) => rest,
        // No length line: treat the whole file as the message.
        None => data,
    }
}

/// Plain-text body of an `.emlx` file: text parts preferred, HTML-only mail
/// converted to text, whitespace normalised.
pub fn body_text(data: &[u8]) -> Result<String> {
    let raw = rfc822_slice(data);
    let msg = mail_parser::MessageParser::default()
        .parse(raw)
        .ok_or_else(|| Error::Parse("unreadable message".into()))?;
    let mut out = String::new();
    for part in msg.text_bodies() {
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&part);
    }
    Ok(text::clean_body(&out))
}

/// Shard directories for a message ROWID: 123456 -> `3/2/1`, 999 -> ``.
pub fn shard(rowid: i64) -> PathBuf {
    let n = rowid / 1000;
    let mut p = PathBuf::new();
    if n > 0 {
        for c in n.to_string().chars().rev() {
            p.push(c.to_string());
        }
    }
    p
}

/// The `.mbox` directory for a mailbox URL under the `V*` root.
pub fn mbox_dir(vroot: &Path, mailbox_url: &str) -> PathBuf {
    let (host, segs) = text::split_mailbox_url(mailbox_url);
    let mut p = vroot.to_path_buf();
    if safe_name(&host) {
        p.push(host);
    }
    for s in segs.iter().filter(|s| safe_name(s)) {
        p.push(format!("{s}.mbox"));
    }
    p
}

/// A URL component is a single name, never a path: refuse traversal.
fn safe_name(s: &str) -> bool {
    !s.is_empty() && s != "." && s != ".." && !s.contains(['/', '\\', '\0'])
}

/// Find the `.emlx` (or `.partial.emlx`) for `rowid`. Tries the computed
/// path first, then a bounded walk of the mailbox directory.
pub fn find(vroot: &Path, mailbox_url: &str, rowid: i64) -> Option<PathBuf> {
    let mbox = mbox_dir(vroot, mailbox_url);
    let names = [format!("{rowid}.emlx"), format!("{rowid}.partial.emlx")];
    let shard = shard(rowid);
    let mut bases = vec![mbox.clone()];
    if let Ok(rd) = std::fs::read_dir(&mbox) {
        for e in rd.flatten() {
            bases.push(e.path().join("Data").join(&shard));
        }
    }
    for base in &bases {
        for n in &names {
            let p = base.join("Messages").join(n);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    walk_for(&mbox, &names, 8, &mut 50_000)
}

fn walk_for(dir: &Path, names: &[String], depth: u32, budget: &mut u32) -> Option<PathBuf> {
    if depth == 0 {
        return None;
    }
    let rd = std::fs::read_dir(dir).ok()?;
    let mut subdirs = Vec::new();
    for e in rd.flatten() {
        if *budget == 0 {
            return None;
        }
        *budget -= 1;
        let name = e.file_name();
        if names.iter().any(|n| name.as_os_str() == n.as_str()) {
            return Some(e.path());
        }
        if e.file_type().is_ok_and(|t| t.is_dir()) {
            subdirs.push(e.path());
        }
    }
    subdirs
        .iter()
        .find_map(|d| walk_for(d, names, depth - 1, budget))
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn emlx(rfc822: &str) -> Vec<u8> {
        let mut v = format!("{}\n", rfc822.len()).into_bytes();
        v.extend_from_slice(rfc822.as_bytes());
        v.extend_from_slice(b"<?xml version=\"1.0\"?><plist><dict/></plist>\n");
        v
    }

    #[test]
    fn slices_length_prefixed() {
        let data = emlx("Subject: x\r\n\r\nhej");
        assert_eq!(rfc822_slice(&data), b"Subject: x\r\n\r\nhej");
        assert_eq!(rfc822_slice(b"Subject: y\n\nz"), b"Subject: y\n\nz");
        assert_eq!(rfc822_slice(b"999\nshort"), b"short");
    }

    #[test]
    fn plain_text_body() {
        let m = "From: A <a@example.com>\r\nSubject: Hello\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\nHello caf=C3=A9!   \r\n\r\n\r\n\r\nRegards\r\n";
        assert_eq!(body_text(&emlx(m)).unwrap(), "Hello café!\n\nRegards");
    }

    #[test]
    fn prefers_text_over_html() {
        let m = "Subject: Alt\r\nMIME-Version: 1.0\r\nContent-Type: multipart/alternative; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\nplain version\r\n--b\r\nContent-Type: text/html\r\n\r\n<p>html version</p>\r\n--b--\r\n";
        assert_eq!(body_text(&emlx(m)).unwrap(), "plain version");
    }

    #[test]
    fn strips_html_only() {
        let m = "Subject: H\r\nContent-Type: text/html\r\n\r\n<html><head><style>p{color:red}</style></head><body><p>Hello <b>world</b></p><script>x()</script></body></html>\r\n";
        let t = body_text(&emlx(m)).unwrap();
        assert!(t.contains("Hello world"), "{t}");
        assert!(!t.contains('<') && !t.contains("color"), "{t}");
    }

    #[test]
    fn shards() {
        assert_eq!(shard(999), PathBuf::new());
        assert_eq!(shard(1234), PathBuf::from("1"));
        assert_eq!(shard(123456), PathBuf::from("3/2/1"));
    }

    #[test]
    fn mbox_dirs_refuse_traversal() {
        let root = Path::new("/r");
        assert_eq!(
            mbox_dir(root, "imap://ACCT/%5BGmail%5D/All%20Mail"),
            PathBuf::from("/r/ACCT/[Gmail].mbox/All Mail.mbox")
        );
        assert_eq!(
            mbox_dir(root, "imap://ACCT/../%2E%2E/x"),
            PathBuf::from("/r/ACCT/x.mbox")
        );
    }
}
