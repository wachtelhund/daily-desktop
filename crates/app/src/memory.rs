//! Per-matter memory (v0.5.2), in `<NOD_HOME or ~/.nod>/memory.sqlite` (dir 0700, file 0600):
//! the Act chat turns, decisions and facts. Texts are the user's and the agent's words: never
//! logged or printed (the CLI prints counts; `nod memory show` prints locally on request).
//!
//! - A user turn is added when a matter `act` (or `do_it`) is queued; the agent turn for that
//!   `request_id` is upserted from results: the summary (or error) plus one line per proposal
//!   action, `[<action_id> <type>: <status>] <title>`, rewritten as statuses move.
//! - Results may carry `memory_add` / `memory_remove`; `nod ingest memory` merges a file.
//! - Views re-read when [`revision`] changes (or on `AgentResult` events).

#![allow(
    dead_code,
    reason = "the decisions & facts editing API is for the Act chat view (daily-ui)"
)]

use chrono::{DateTime, Utc};
use daily_agentlink::ingest::MemoryBatch;
use daily_core::matters::{
    MEMORY_SEND_MAX, Memory, MemoryChange, MemorySource, THREAD_SEND_MAX, TURN_TEXT_MAX, Turn,
};
use daily_core::{AgentResult, Error, Result};
use daily_store::memory::{Added, MemoryDb};
use std::cell::RefCell;
use std::path::PathBuf;

/// Most turns kept per matter.
pub const MAX_TURNS: usize = 200;

thread_local! {
    /// Tests point each test thread at its own file.
    static PATH: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// `<NOD_HOME or ~/.nod>/memory.sqlite` (tests: a private temp file).
pub fn path() -> PathBuf {
    if let Some(p) = PATH.with(|d| d.borrow().clone()) {
        return p;
    }
    if cfg!(test) {
        return std::env::temp_dir()
            .join(format!("nod-test-memory-{}", std::process::id()))
            .join("memory.sqlite");
    }
    daily_agentlink::setup::setup_dir().join("memory.sqlite")
}

/// Use `p` as the memory database on this thread (tests).
#[cfg(test)]
pub fn set_path_for_tests(p: Option<PathBuf>) {
    PATH.with(|x| *x.borrow_mut() = p);
}

pub fn open() -> Result<MemoryDb> {
    MemoryDb::open(&path())
}

fn new_id(prefix: &str) -> Result<String> {
    Ok(format!(
        "{prefix}{}",
        daily_agentlink::webhook::new_request_id()?
    ))
}

// --- chat -------------------------------------------------------------------

/// The chat of a matter, oldest first (`[]` if none or unreadable).
pub fn thread(matter_id: &str) -> Vec<Turn> {
    open()
        .and_then(|db| db.turns(matter_id))
        .unwrap_or_default()
}

/// Add the user's message.
pub fn add_user(matter_id: &str, request_id: &str, text: &str, at: DateTime<Utc>) -> Result<()> {
    open()?.add_user_turn(matter_id, request_id, text, at, MAX_TURNS)
}

fn wire_str<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_value(v)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// What the chat shows for a result: the summary (or error) and one line per action.
pub fn agent_text(r: &AgentResult) -> String {
    let mut lines: Vec<String> = Vec::new();
    if let Some(s) = r.summary.as_deref().or(r.error.as_deref()) {
        let s = s.trim();
        if !s.is_empty() {
            lines.push(s.to_owned());
        }
    }
    let html = r.format == daily_core::format::MessageFormat::Html;
    for a in r.proposal.iter().flat_map(|p| &p.actions) {
        let line = format!(
            "[{} {}: {}] {}",
            a.action_id,
            wire_str(&a.kind),
            wire_str(&a.status),
            a.title
        );
        // In an HTML turn the action lines are text: escaped, one per line.
        lines.push(if html {
            line.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
        } else {
            line
        });
    }
    lines.join(if html { "<br>\n" } else { "\n" })
}

/// Upsert the agent turn for `r` (by `request_id`). No text yet (still running, nothing said)
/// = no turn. Returns whether the chat changed.
pub fn upsert_agent(matter_id: &str, r: &AgentResult) -> Result<bool> {
    let text = agent_text(r);
    if text.is_empty() {
        return Ok(false);
    }
    open()?.upsert_agent_turn(
        matter_id,
        &r.request_id,
        &text,
        r.format,
        r.received_at,
        MAX_TURNS,
    )
}

/// Cut to [`TURN_TEXT_MAX`] characters, with "…" when cut.
pub fn cut(text: &str) -> String {
    if text.chars().count() <= TURN_TEXT_MAX {
        return text.to_owned();
    }
    let mut s: String = text.chars().take(TURN_TEXT_MAX).collect();
    s.push('…');
    s
}

/// The `thread` for a new request: the last <= 20 turns, oldest first, texts cut.
pub fn thread_for_request(matter_id: &str) -> Result<Vec<Turn>> {
    let t = open()?.turns(matter_id)?;
    let skip = t.len().saturating_sub(THREAD_SEND_MAX);
    Ok(t.into_iter()
        .skip(skip)
        .map(|mut x| {
            x.text = cut(&x.text);
            x
        })
        .collect())
}

// --- decisions and facts --------------------------------------------------------

/// All decisions and facts of a matter, newest last.
pub fn memory(matter_id: &str) -> Result<Memory> {
    open()?.memory(matter_id, None)
}

/// The `memory` for a new request: the newest 50 of each, newest last.
pub fn memory_for_request(matter_id: &str) -> Result<Memory> {
    open()?.memory(matter_id, Some(MEMORY_SEND_MAX))
}

/// Bumped on every change (chat or memory): re-read when it moves.
pub fn revision() -> i64 {
    open().and_then(|db| db.revision()).unwrap_or(0)
}

fn need_text(text: &str) -> Result<()> {
    if text.trim().is_empty() {
        return Err(Error::Command("Write something first.".into()));
    }
    Ok(())
}

/// The user adds a decision. Returns its id (an identical one is reused).
pub fn add_decision(matter_id: &str, text: &str) -> Result<String> {
    need_text(text)?;
    let a = open()?.put_decision(
        matter_id,
        None,
        &new_id("d-")?,
        text,
        Utc::now(),
        MemorySource::User,
        None,
    )?;
    Ok(a.id().to_owned())
}

/// The user adds a fact (`key` optional; the same key replaces). Returns its id.
pub fn add_fact(matter_id: &str, key: Option<&str>, text: &str) -> Result<String> {
    need_text(text)?;
    let a = open()?.put_fact(
        matter_id,
        None,
        &new_id("f-")?,
        key,
        text,
        Utc::now(),
        MemorySource::User,
        None,
    )?;
    Ok(a.id().to_owned())
}

fn owner(db: &MemoryDb, id: &str) -> Result<String> {
    db.matter_of(id)?
        .ok_or_else(|| Error::Command("That entry is gone.".into()))
}

/// The user edits a decision.
pub fn edit_decision(id: &str, text: &str) -> Result<()> {
    need_text(text)?;
    let db = open()?;
    let m = owner(&db, id)?;
    db.put_decision(&m, Some(id), id, text, Utc::now(), MemorySource::User, None)?;
    Ok(())
}

/// The user edits a fact (key and text).
pub fn edit_fact(id: &str, key: Option<&str>, text: &str) -> Result<()> {
    need_text(text)?;
    let db = open()?;
    let m = owner(&db, id)?;
    db.put_fact(
        &m,
        Some(id),
        id,
        key,
        text,
        Utc::now(),
        MemorySource::User,
        None,
    )?;
    Ok(())
}

/// The user deletes a decision or fact.
pub fn delete(id: &str) -> Result<()> {
    open()?.remove(None, &[id.to_owned()])?;
    Ok(())
}

/// What applying memory changes did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Applied {
    pub added: usize,
    pub replaced: usize,
    pub duplicates: usize,
    pub removed: usize,
}

impl Applied {
    pub fn add(&mut self, o: Applied) {
        self.added += o.added;
        self.replaced += o.replaced;
        self.duplicates += o.duplicates;
        self.removed += o.removed;
    }
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "added": self.added, "replaced": self.replaced,
            "duplicates": self.duplicates, "removed": self.removed,
        })
    }
}

/// Apply adds (upsert by id; new ids; same fact key replaces; identical decision text deduped),
/// then removals, to one matter. Absent ts/source/request_id are filled from the arguments.
pub fn apply_in(
    db: &MemoryDb,
    matter_id: &str,
    c: &MemoryChange,
    ts: DateTime<Utc>,
    request_id: Option<&str>,
) -> Result<Applied> {
    let mut n = Applied::default();
    let mut count = |a: Added| match a {
        Added::New(_) => n.added += 1,
        Added::Replaced(_) => n.replaced += 1,
        Added::Duplicate(_) => n.duplicates += 1,
    };
    for d in &c.decisions {
        count(db.put_decision(
            matter_id,
            d.id.as_deref(),
            &new_id("d-")?,
            &d.text,
            d.ts.unwrap_or(ts),
            d.source.unwrap_or(MemorySource::Agent),
            d.request_id.as_deref().or(request_id),
        )?);
    }
    for f in &c.facts {
        count(db.put_fact(
            matter_id,
            f.id.as_deref(),
            &new_id("f-")?,
            f.key.as_deref(),
            &f.text,
            f.ts.unwrap_or(ts),
            f.source.unwrap_or(MemorySource::Agent),
            f.request_id.as_deref().or(request_id),
        )?);
    }
    n.removed = db.remove(Some(matter_id), &c.remove)?;
    Ok(n)
}

/// `nod ingest memory`: merge every matter of the file.
pub fn apply_batch(b: &MemoryBatch, now: DateTime<Utc>) -> Result<serde_json::Value> {
    let db = open()?;
    let mut n = Applied::default();
    for m in &b.matters {
        n.add(apply_in(&db, &m.matter_id, &m.change, now, None)?);
    }
    let mut v = n.json();
    v["feed"] = "memory".into();
    v["matters"] = b.matters.len().into();
    v["warnings"] = b
        .warnings
        .iter()
        .take(25)
        .cloned()
        .collect::<Vec<_>>()
        .into();
    v["more_warnings"] = b.warnings.len().saturating_sub(25).into();
    Ok(v)
}
