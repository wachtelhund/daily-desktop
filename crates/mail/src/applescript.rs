//! AppleScript (`osascript`) fallback for when the Mail store cannot be read
//! (no Full Disk Access). Needs Automation → Mail for the launching binary.
//!
//! The script never launches Mail: if Mail is not running it answers
//! `NOT_RUNNING` and we fall back to reporting the missing permission.
//! Properties are fetched as whole lists (one Apple event per property, not
//! per message) to stay fast.

use crate::text;
use chrono::{TimeZone, Utc};
use daily_core::{Error, MailItem, Permission, Result, process};
use std::process::Command;
use std::time::Duration;

const TIMEOUT: Duration = Duration::from_secs(20);
const FS: char = '\u{1f}';
const RS: char = '\u{1e}';
const NOT_RUNNING: &str = "NOT_RUNNING";

/// The list script for at most `limit` inbox messages.
pub fn list_script(limit: usize) -> String {
    format!(
        r#"if application "Mail" is not running then return "{NOT_RUNNING}"
set fs to character id 31
set rs to character id 30
set epoch to current date
set day of epoch to 1
set year of epoch to 1970
set month of epoch to January
set time of epoch to 0
set tz to time to GMT
tell application "Mail"
  set n to count of messages of inbox
  if n > {limit} then set n to {limit}
  if n = 0 then return ""
  set ids to id of messages 1 thru n of inbox
  set subs to subject of messages 1 thru n of inbox
  set snds to sender of messages 1 thru n of inbox
  set dts to date received of messages 1 thru n of inbox
  set rds to read status of messages 1 thru n of inbox
  set fls to flagged status of messages 1 thru n of inbox
end tell
set out to {{}}
repeat with i from 1 to n
  -- AppleScript integers stop at 2^29, so send days and seconds-of-day.
  set secs to ((item i of dts) - epoch) - tz
  set d to (secs div 86400) as integer
  set r to (secs - d * 86400) as integer
  set end of out to ((item i of ids) as text) & fs & (item i of subs) & fs & (item i of snds) & fs & (d as text) & fs & (r as text) & fs & ((item i of rds) as text) & fs & ((item i of fls) as text)
end repeat
set AppleScript's text item delimiters to rs
return out as text"#
    )
}

/// The body script for one message id.
pub fn body_script(id: i64) -> String {
    format!(
        r#"if application "Mail" is not running then return "{NOT_RUNNING}"
tell application "Mail"
  return content of (first message of inbox whose id is {id})
end tell"#
    )
}

/// Parse the list script's output into mail items, newest first.
pub fn parse_list(out: &str) -> Result<Vec<MailItem>> {
    let out = out.trim_end_matches(['\n', '\r']);
    if out == NOT_RUNNING {
        return Err(Error::Command("Mail is not running".into()));
    }
    let mut v = Vec::new();
    for rec in out.split(RS).filter(|r| !r.trim().is_empty()) {
        let f: Vec<&str> = rec.split(FS).collect();
        if f.len() != 7 {
            return Err(Error::Parse(format!(
                "osascript: expected 7 fields, got {}",
                f.len()
            )));
        }
        let num = |s: &str| {
            s.trim()
                .parse::<i64>()
                .map_err(|_| Error::Parse("osascript: bad date".into()))
        };
        let secs = num(f[3])? * 86_400 + num(f[4])?;
        let (name, addr) = text::split_sender(f[2]);
        let from_name = if name.is_empty() {
            addr.split('@').next().unwrap_or_default().to_owned()
        } else {
            name
        };
        v.push(MailItem {
            id: f[0].trim().to_owned(),
            thread_id: None,
            from_name,
            from_addr: addr,
            subject: f[1].to_owned(),
            snippet: String::new(),
            received: Utc.timestamp_opt(secs, 0).single().unwrap_or_default(),
            unread: f[5].trim() != "true",
            flagged: f[6].trim() == "true",
            // Without the store we cannot see the thread; unread is the best
            // available hint.
            needs_reply: f[5].trim() != "true",
            mailbox: "INBOX".into(),
        });
    }
    v.sort_by_key(|m| std::cmp::Reverse(m.received));
    Ok(v)
}

fn osascript(script: &str) -> Result<String> {
    let mut cmd = Command::new("osascript");
    cmd.arg("-");
    match process::run(cmd, Some(script.as_bytes()), TIMEOUT) {
        Ok(out) => Ok(String::from_utf8_lossy(&out).into_owned()),
        Err(Error::Command(msg)) if msg.contains("-1743") || msg.contains("Not authorized") => {
            Err(Error::PermissionDenied {
                permission: Permission::Automation,
                binary: crate::responsible_binary(),
            })
        }
        Err(e) => Err(e),
    }
}

pub fn recent(limit: usize) -> Result<Vec<MailItem>> {
    let mut v = parse_list(&osascript(&list_script(limit))?)?;
    v.truncate(limit);
    Ok(v)
}

pub fn body(id: i64) -> Result<String> {
    let out = osascript(&body_script(id))?;
    if out.trim_end() == NOT_RUNNING {
        return Err(Error::Command("Mail is not running".into()));
    }
    Ok(text::clean_body(&out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_records() {
        let out = format!(
            "12{FS}Lunch?{FS}Ada L <ada@example.com>{FS}19675{FS}80000{FS}false{FS}true{RS}\
             13{FS}Re: Plan{FS}bob@example.com{FS}19675{FS}80500{FS}true{FS}false\n"
        );
        let v = parse_list(&out).unwrap();
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].id, "13");
        assert_eq!(v[0].received.timestamp(), 19675 * 86_400 + 80500);
        assert_eq!(v[0].from_name, "bob");
        assert!(!v[0].unread && !v[0].flagged);
        assert_eq!(v[1].from_name, "Ada L");
        assert_eq!(v[1].from_addr, "ada@example.com");
        assert!(v[1].unread && v[1].flagged && v[1].needs_reply);
    }

    #[test]
    fn empty_and_not_running() {
        assert!(parse_list("\n").unwrap().is_empty());
        assert!(matches!(
            parse_list("NOT_RUNNING\n"),
            Err(Error::Command(_))
        ));
        assert!(matches!(parse_list("1\u{1f}x"), Err(Error::Parse(_))));
    }

    #[test]
    fn scripts_are_bounded_and_never_launch_mail() {
        let s = list_script(50);
        assert!(s.starts_with("if application \"Mail\" is not running"));
        assert!(s.contains("if n > 50 then set n to 50"));
        assert!(body_script(7).contains("whose id is 7"));
    }
}
