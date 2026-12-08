//! Small pure text helpers: percent coding of Mail's mailbox URLs, snippets,
//! sender parsing and body clean-up.

/// Decode `%XX` escapes. Invalid escapes are kept as they are; invalid UTF-8
/// is replaced.
pub fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2]))
        {
            out.push(h << 4 | l);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// Encode a filesystem path for an SQLite `file:` URI.
pub fn percent_encode_path(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for &c in s.as_bytes() {
        if c.is_ascii_alphanumeric() || matches!(c, b'/' | b'-' | b'_' | b'.' | b'~') {
            out.push(c as char);
        } else {
            out.push_str(&format!("%{c:02X}"));
        }
    }
    out
}

/// Split a Mail mailbox URL (`imap://ACCOUNT/INBOX`, `ews://ACCOUNT/Sent%20Items`,
/// `local:///Mailboxes/Archive`) into `(host, decoded path segments)`.
pub fn split_mailbox_url(url: &str) -> (String, Vec<String>) {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.rsplit('@').next().unwrap_or(host);
    let segs = path
        .split('/')
        .filter(|s| !s.is_empty())
        .map(percent_decode)
        .collect();
    (percent_decode(host), segs)
}

/// Last decoded path segment of a mailbox URL ("INBOX", "Sent Items").
pub fn mailbox_name(url: &str) -> String {
    split_mailbox_url(url).1.pop().unwrap_or_default()
}

// Mailbox names as localized by Mail/servers: English plus Swedish (parser input, not UI text).
const INBOX_NAMES: &[&str] = &["inbox", "inkorg", "inkorgen"]; // english-check: allow-swedish-fixture
const SENT_NAMES: &[&str] = &[
    "sent",
    "sent messages",
    "sent items",
    "sent mail",
    "skickat",              // english-check: allow-swedish-fixture
    "skickade",             // english-check: allow-swedish-fixture
    "skickade meddelanden", // english-check: allow-swedish-fixture
    "skickade objekt",      // english-check: allow-swedish-fixture
    "skickad e-post",       // english-check: allow-swedish-fixture
];

pub fn is_inbox(url: &str) -> bool {
    let n = mailbox_name(url).to_lowercase();
    INBOX_NAMES.contains(&n.as_str())
}

pub fn is_sent(url: &str) -> bool {
    let n = mailbox_name(url).to_lowercase();
    SENT_NAMES.contains(&n.as_str())
}

/// Collapse all whitespace runs to one space and cut at `max` characters
/// (on a char boundary, with an ellipsis).
pub fn snippet(s: &str, max: usize) -> String {
    if max == 0 {
        return String::new();
    }
    let mut out = String::with_capacity(s.len().min(max * 4));
    let mut n = 0;
    for word in s.split_whitespace() {
        if n > 0 {
            out.push(' ');
            n += 1;
        }
        for c in word.chars() {
            out.push(c);
            n += 1;
            if n > max {
                break;
            }
        }
        if n > max {
            break;
        }
    }
    if n > max {
        let cut = out
            .char_indices()
            .nth(max - 1)
            .map_or(out.len(), |(i, _)| i);
        out.truncate(cut);
        out.truncate(out.trim_end().len());
        out.push('…');
    }
    out
}

/// Parse `"Name" <addr>`, `Name <addr>` or a bare `addr` into (name, addr).
pub fn split_sender(s: &str) -> (String, String) {
    let s = s.trim();
    if let Some(open) = s.rfind('<')
        && let Some(close) = s[open..].find('>')
    {
        let addr = s[open + 1..open + close].trim().to_owned();
        let name = s[..open].trim().trim_matches('"').trim().to_owned();
        return (name, addr);
    }
    (String::new(), s.to_owned())
}

/// Normalise a plain-text body: CRLF to LF, trailing spaces removed, at most
/// one blank line in a row, trimmed.
pub fn clean_body(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut blank = 0;
    for line in s.lines() {
        let line = line.trim_end();
        if line.is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        out.push_str(line);
        out.push('\n');
    }
    out.trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_and_encodes() {
        assert_eq!(percent_decode("Sent%20Items"), "Sent Items");
        assert_eq!(percent_decode("bad%zzx%4"), "bad%zzx%4");
        assert_eq!(percent_decode("Caf%C3%A9"), "Café");
        assert_eq!(
            percent_encode_path("/a b/Envelope Index"),
            "/a%20b/Envelope%20Index"
        );
    }

    #[test]
    fn mailbox_urls() {
        let (h, s) = split_mailbox_url("imap://ACCT-1/%5BGmail%5D/Sent%20Mail");
        assert_eq!(h, "ACCT-1");
        assert_eq!(s, vec!["[Gmail]", "Sent Mail"]);
        assert!(is_sent("imap://ACCT-1/%5BGmail%5D/Sent%20Mail"));
        assert!(is_inbox("ews://ACCT-2/Inkorgen")); // english-check: allow-swedish-fixture (Swedish Mail mailbox name)
        assert!(is_inbox("imap://user@ACCT-3/INBOX"));
        assert!(!is_inbox("imap://ACCT-3/INBOX/Sub"));
        assert_eq!(split_mailbox_url("imap://user@ACCT-3/INBOX").0, "ACCT-3");
    }

    #[test]
    fn snippets() {
        assert_eq!(snippet("  hi\n\n  there  ", 50), "hi there");
        assert_eq!(snippet("abcdefghij", 5), "abcd…");
        assert_eq!(snippet("ab cd", 5), "ab cd");
        assert_eq!(snippet("", 5), "");
    }

    #[test]
    fn senders() {
        assert_eq!(
            split_sender("\"Ada L\" <ada@example.com>"),
            ("Ada L".into(), "ada@example.com".into())
        );
        assert_eq!(
            split_sender("bob@example.com"),
            (String::new(), "bob@example.com".into())
        );
    }

    #[test]
    fn cleans_body() {
        assert_eq!(clean_body("a  \r\n\r\n\r\n\r\nb\r\n"), "a\n\nb");
    }
}
