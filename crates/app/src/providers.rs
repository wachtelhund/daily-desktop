//! Data providers for mail and calendar: which backend feeds a source, chosen per source and
//! kept in the cache (`provider.<source>`).
//!
//! - `agent-bridge` (default): the user's agent pushes data (`nod ingest`, `ingest.*`). The
//!   app never polls anything; the sync task only checks freshness. Bodies and the extra v1
//!   fields live in the kv table next to the items.
//! - `macos-local` (opt-in): the Mac's Mail store / EventKit, polled by the existing tasks.
//!
//! Demo mode (`DAILY_FIXTURES=1`) always uses the fixture sources.

use crate::runtime::sync::{Ctx, SyncTask};
use chrono::{DateTime, Utc};
use daily_core::{
    CalendarEvent, CalendarProvider, CalendarSource, Error, MailItem, MailProvider, MailSource,
    ProviderId, Result, SourceKind, Window,
};
use daily_store::{Collection, Store};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;

/// A pushed source counts as stale after this long without a push (`DAILY_STALE_HOURS`).
pub const STALE_AFTER_HOURS: i64 = daily_agentlink::setup::STALE_AFTER_HOURS as i64;

pub fn stale_after() -> chrono::Duration {
    let h = std::env::var("DAILY_STALE_HOURS")
        .ok()
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|h| *h > 0)
        .unwrap_or(STALE_AFTER_HOURS);
    chrono::Duration::hours(h)
}

fn provider_key(kind: SourceKind) -> String {
    format!("provider.{kind}")
}

pub fn body_key(id: &str) -> String {
    format!("bridge.body.mail.{id}")
}

pub fn meta_key(c: Collection, id: &str) -> String {
    format!("{}{id}", meta_prefix(c))
}

/// Prefix of every pushed body key.
pub const BODY_PREFIX: &str = "bridge.body.mail.";

/// Prefix of every extra-fields key of one collection.
pub fn meta_prefix(c: Collection) -> String {
    format!("bridge.meta.{}.", c.as_str())
}

/// The bridge kv prefixes that belong to the items of `c`.
fn bridge_prefixes(c: Collection) -> Vec<String> {
    let mut v = vec![meta_prefix(c)];
    if c == Collection::Mail {
        v.push(BODY_PREFIX.to_owned());
    }
    v
}

/// Remove pushed bodies and extra fields whose item is no longer in the cache (left behind by
/// older versions, a provider switch, or items removed another way). Returns how many went.
pub fn prune_bridge_kv(store: &mut Store, c: Collection) -> Result<usize> {
    let ids: std::collections::HashSet<String> = store.ids(c)?.into_iter().collect();
    let mut gone = Vec::new();
    for prefix in bridge_prefixes(c) {
        gone.extend(
            store
                .kv_keys_with_prefix(&prefix)?
                .into_iter()
                .filter(|k| !ids.contains(&k[prefix.len()..])),
        );
    }
    if gone.is_empty() {
        return Ok(0);
    }
    store.delete_kv_many(&gone)
}

fn stats_key(kind: SourceKind) -> String {
    format!("bridge.stats.{kind}")
}

/// The provider a source uses now (`None` for sources without a choice: github, ai).
pub fn provider_for(store: &Store, kind: SourceKind) -> Result<Option<ProviderId>> {
    let Some(default) = ProviderId::default_for(kind) else {
        return Ok(None);
    };
    Ok(Some(
        store
            .get_kv(&provider_key(kind))?
            .and_then(|v| v.parse().ok())
            .unwrap_or(default),
    ))
}

/// Choose a provider. Returns whether it changed; on a change the source's cached items and
/// push statistics are cleared so two providers' data never mix.
pub fn set_provider(store: &mut Store, kind: SourceKind, p: ProviderId) -> Result<bool> {
    if !ProviderId::available_for(kind).contains(&p) {
        return Err(Error::Parse(format!("{kind} has no provider {p}")));
    }
    if provider_for(store, kind)? == Some(p) {
        store.set_kv(&provider_key(kind), p.as_str())?;
        return Ok(false);
    }
    store.set_kv(&provider_key(kind), p.as_str())?;
    store.delete_kv_many(&[stats_key(kind)])?;
    let c = match kind {
        SourceKind::Mail => {
            store.replace::<MailItem>(&[])?;
            Some(Collection::Mail)
        }
        SourceKind::Calendar => {
            store.replace::<CalendarEvent>(&[])?;
            Some(Collection::Events)
        }
        SourceKind::Arc => {
            store.replace::<daily_core::ArcItem>(&[])?;
            Some(Collection::Arc)
        }
        SourceKind::Github | SourceKind::Ai => None,
    };
    // The pushed bodies and extra fields go with the items.
    for prefix in c.map(bridge_prefixes).unwrap_or_default() {
        store.delete_kv_prefix(&prefix)?;
    }
    Ok(true)
}

/// kv key of the Arc base URL allowed in pushed Arc links (local config, never in the repo).
pub const ARC_BASE_KEY: &str = "arc.base_url";

/// The configured Arc base URL (`https://host/`), if any.
pub fn arc_base(store: &Store) -> Option<String> {
    store.get_kv(ARC_BASE_KEY).ok().flatten()
}

/// kv: the user's own mail addresses (JSON list, lowercase). Local only, never in the repo.
pub const MAIL_ME_KEY: &str = "mail.me";
/// Most addresses in the "me" list.
pub const MAX_ME: usize = 20;

/// The user's own addresses (`nod sources configure mail --me <email>`), lowercase.
pub fn mail_me(store: &Store) -> Vec<String> {
    store
        .get_kv(MAIL_ME_KEY)
        .ok()
        .flatten()
        .and_then(|j| serde_json::from_str(&j).ok())
        .unwrap_or_default()
}

/// Replace the "me" list (empty clears it). Returns how many addresses are stored.
pub fn set_mail_me(store: &Store, addrs: &[String]) -> Result<usize> {
    let mut v: Vec<String> = Vec::new();
    for a in addrs.iter().map(|a| a.trim().to_ascii_lowercase()) {
        if a.is_empty() {
            continue;
        }
        let ok = a.len() <= 320
            && a.split_once('@')
                .is_some_and(|(l, d)| !l.is_empty() && d.contains('.'))
            && !a.chars().any(|c| c.is_whitespace() || c.is_control());
        if !ok {
            return Err(daily_core::Error::Parse(
                "--me takes an email address such as you@example.com".into(),
            ));
        }
        if !v.contains(&a) {
            v.push(a);
        }
    }
    if v.len() > MAX_ME {
        return Err(daily_core::Error::Parse(format!(
            "at most {MAX_ME} addresses"
        )));
    }
    store.set_kv(MAIL_ME_KEY, &serde_json::to_string(&v)?)?;
    Ok(v.len())
}

/// Set the Arc base URL; a trailing `/` is added. Errors if it is not an https URL.
pub fn set_arc_base(store: &Store, url: &str) -> Result<String> {
    let mut u = url.trim().to_owned();
    if !u.ends_with('/') {
        u.push('/');
    }
    if !daily_agentlink::ingest::valid_arc_base(&u) {
        return Err(daily_core::Error::Parse(
            "the Arc base URL must look like https://<host>/".into(),
        ));
    }
    store.set_kv(ARC_BASE_KEY, &u)?;
    Ok(u)
}

/// What the last pushes did, kept per source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IngestStats {
    pub last_ingest: DateTime<Utc>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub batches: u64,
    pub last_received: usize,
    pub last_new: usize,
    pub last_deleted: usize,
    pub total: usize,
    /// The process that wrote the push: the open app refreshes from the cache when another
    /// process (`nod ingest` with the app busy, a second CLI) wrote it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writer_pid: Option<u32>,
}

pub fn stats(store: &Store, kind: SourceKind) -> Option<IngestStats> {
    store
        .get_kv(&stats_key(kind))
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_str(&v).ok())
}

pub fn put_stats(store: &Store, kind: SourceKind, s: &IngestStats) -> Result<()> {
    store.set_kv(&stats_key(kind), &serde_json::to_string(s)?)
}

/// Freshness of a pushed source: the item count, or `SetupNeeded` telling the agent what to do.
pub fn bridge_check(store: &Store, kind: SourceKind, now: DateTime<Utc>) -> Result<u32> {
    let what = kind.as_str();
    if kind == SourceKind::Arc && arc_base(store).is_none() {
        return Err(Error::SetupNeeded {
            tool: ProviderId::AgentBridge.as_str().into(),
            hint: "set the Arc base URL: `nod sources configure arc --base-url https://<arc host>/`, then push with `nod ingest arc --json <file>`".into(),
        });
    }
    let Some(s) = stats(store, kind) else {
        let fetch = match kind {
            SourceKind::Arc => "read the projects and sites from Arc",
            _ => &format!("fetch {what} with your own connection"),
        };
        return Err(Error::SetupNeeded {
            tool: ProviderId::AgentBridge.as_str().into(),
            hint: format!(
                "waiting for the agent's first push: {fetch} and run `nod ingest {what} --json <file>` (see ~/.nod/SETUP.md)"
            ),
        });
    };
    let age = now - s.last_ingest;
    // Arc changes slowly: a daily push is enough.
    let limit = if kind == SourceKind::Arc {
        stale_after().max(chrono::Duration::hours(26))
    } else {
        stale_after()
    };
    if age > limit {
        return Err(Error::SetupNeeded {
            tool: ProviderId::AgentBridge.as_str().into(),
            hint: format!(
                "stale: no {what} pushed for {} h; push fresh data with `nod ingest {what}`",
                age.num_hours()
            ),
        });
    }
    Ok(s.total as u32)
}

/// Provider details for `nod status`.
pub fn info_json(store: &Store, kind: SourceKind, now: DateTime<Utc>) -> Value {
    let Ok(Some(p)) = provider_for(store, kind) else {
        return Value::Null;
    };
    let available: Vec<&str> = ProviderId::available_for(kind)
        .iter()
        .map(|p| p.as_str())
        .collect();
    if !p.is_push() {
        return json!({ "provider": p, "available": available });
    }
    match stats(store, kind) {
        None => {
            json!({ "provider": p, "available": available, "last_ingest": null, "stale": false })
        }
        Some(s) => json!({
            "provider": p,
            "available": available,
            "last_ingest": s.last_ingest,
            "age_minutes": (now - s.last_ingest).num_minutes(),
            "stale": now - s.last_ingest > stale_after(),
            "stale_after_hours": stale_after().num_hours(),
            "source": s.source,
            "batches": s.batches,
            "last_batch": { "received": s.last_received, "new": s.last_new, "deleted": s.last_deleted },
            "items": s.total,
        }),
    }
}

// ---------------------------------------------------------------------------
// agent-bridge providers (serve what was pushed)
// ---------------------------------------------------------------------------

fn open_store() -> Result<Store> {
    Store::open(&daily_store::default_path())
}

/// Mail pushed by the agent, read from the cache.
pub struct BridgeMail;

impl MailSource for BridgeMail {
    fn recent(&self, limit: usize) -> Result<Vec<MailItem>> {
        open_store()?.mail_page(None, limit)
    }

    fn body(&self, id: &str) -> Result<String> {
        open_store()?
            .get_kv(&body_key(id))?
            .ok_or_else(|| Error::Parse(format!("no body was pushed for mail {id}")))
    }
}

impl MailProvider for BridgeMail {
    fn provider(&self) -> ProviderId {
        ProviderId::AgentBridge
    }
}

/// Events pushed by the agent, read from the cache.
#[expect(
    dead_code,
    reason = "the CalendarProvider for agent-bridge; the UI still reads events from the snapshot"
)]
pub struct BridgeCalendar;

impl CalendarSource for BridgeCalendar {
    fn events(&self, window: Window) -> Result<Vec<CalendarEvent>> {
        open_store()?.events_between(window, usize::MAX)
    }
}

impl CalendarProvider for BridgeCalendar {
    fn provider(&self) -> ProviderId {
        ProviderId::AgentBridge
    }
}

/// The mail provider for one-shot jobs (reading pane, AI drafts).
pub fn mail_source(fixtures: bool) -> Box<dyn MailProvider> {
    struct Fixture;
    impl MailSource for Fixture {
        fn recent(&self, limit: usize) -> Result<Vec<MailItem>> {
            daily_mail::FixtureMail.recent(limit)
        }
        fn body(&self, id: &str) -> Result<String> {
            daily_mail::FixtureMail.body(id)
        }
    }
    impl MailProvider for Fixture {
        fn provider(&self) -> ProviderId {
            ProviderId::AgentBridge
        }
    }
    if fixtures {
        return Box::new(Fixture);
    }
    let p = open_store()
        .and_then(|s| provider_for(&s, SourceKind::Mail))
        .ok()
        .flatten();
    match p {
        Some(ProviderId::MacosLocal) => Box::new(daily_mail::LocalMail::discover()),
        _ => Box::new(BridgeMail),
    }
}

/// Stored extra fields of one item (labels, colour, attendees, source). Readers outside
/// tests (the UI) can use the same key: [`meta_key`].
#[cfg(test)]
pub fn meta(store: &Store, c: Collection, id: &str) -> Option<daily_agentlink::ingest::Meta> {
    store
        .get_kv(&meta_key(c, id))
        .ok()
        .flatten()
        .and_then(|v| serde_json::from_str(&v).ok())
}

// ---------------------------------------------------------------------------
// Sync routing
// ---------------------------------------------------------------------------

/// Wraps a source's pull task: runs it only when the source uses `macos-local` (or in demo
/// mode); with `agent-bridge` it only checks freshness. Reads the provider on every run, so a
/// switch takes effect without a restart.
pub struct Routed {
    kind: SourceKind,
    pull: Box<dyn SyncTask>,
    fixtures: bool,
    /// What the last run found: on agent-bridge the pull task's own pace and triggers (a
    /// 3 s EventKit poll for calendar) do not apply; pushes update the status themselves.
    bridged: bool,
}

/// How often a pushed source's freshness is re-checked (the stale threshold is hours).
pub const BRIDGE_CHECK: Duration = Duration::from_secs(60);

pub fn routed(kind: SourceKind, pull: Box<dyn SyncTask>, fixtures: bool) -> Box<dyn SyncTask> {
    Box::new(Routed {
        kind,
        pull,
        fixtures,
        bridged: false,
    })
}

impl Routed {
    fn pulls(&self, store: &Store) -> bool {
        self.fixtures
            || provider_for(store, self.kind).ok().flatten() == Some(ProviderId::MacosLocal)
    }
}

impl SyncTask for Routed {
    fn kind(&self) -> SourceKind {
        self.kind
    }

    fn interval(&self) -> Duration {
        if self.bridged {
            BRIDGE_CHECK
        } else {
            self.pull.interval()
        }
    }

    fn wants_run(&mut self) -> bool {
        // Bridged: time-based only (BRIDGE_CHECK). The pull task's trigger is still drained,
        // so a later switch to macos-local starts clean.
        let pull_wants = self.pull.wants_run();
        self.bridged || pull_wants
    }

    fn run(&mut self, ctx: &mut Ctx<'_>) -> Result<u32> {
        self.bridged = !self.pulls(ctx.store);
        if self.bridged {
            bridge_check(ctx.store, self.kind, Utc::now())
        } else {
            self.pull.run(ctx)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fast;
    impl SyncTask for Fast {
        fn kind(&self) -> SourceKind {
            SourceKind::Calendar
        }
        fn interval(&self) -> Duration {
            Duration::from_secs(3)
        }
        fn wants_run(&mut self) -> bool {
            false
        }
        fn run(&mut self, _: &mut Ctx<'_>) -> Result<u32> {
            Ok(7)
        }
    }

    /// On agent-bridge the 3 s calendar poll does not apply: no status churn every 3 s.
    #[test]
    fn bridged_sources_check_freshness_slowly() {
        let mut s = Store::open_in_memory().unwrap();
        let mut t = Routed {
            kind: SourceKind::Calendar,
            pull: Box::new(Fast),
            fixtures: false,
            bridged: false,
        };
        assert!(!t.wants_run());
        let r = t.run(&mut Ctx {
            store: &mut s,
            emit: &|_| {},
        });
        assert!(r.is_err(), "nothing pushed yet");
        assert_eq!(t.interval(), BRIDGE_CHECK);
        assert!(t.wants_run());
        set_provider(&mut s, SourceKind::Calendar, ProviderId::MacosLocal).unwrap();
        let r = t.run(&mut Ctx {
            store: &mut s,
            emit: &|_| {},
        });
        assert_eq!(r.unwrap(), 7);
        assert_eq!(t.interval(), Duration::from_secs(3));
    }

    #[test]
    fn default_and_switch() {
        let mut s = Store::open_in_memory().unwrap();
        assert_eq!(
            provider_for(&s, SourceKind::Mail).unwrap(),
            Some(ProviderId::AgentBridge)
        );
        assert_eq!(provider_for(&s, SourceKind::Github).unwrap(), None);
        s.put_mail(&daily_core::fixtures::mail()).unwrap();
        assert!(!set_provider(&mut s, SourceKind::Mail, ProviderId::AgentBridge).unwrap());
        assert!(
            s.count(Collection::Mail).unwrap() > 0,
            "no change keeps data"
        );
        assert!(set_provider(&mut s, SourceKind::Mail, ProviderId::MacosLocal).unwrap());
        assert_eq!(
            s.count(Collection::Mail).unwrap(),
            0,
            "a switch clears the cache"
        );
        assert_eq!(
            provider_for(&s, SourceKind::Mail).unwrap(),
            Some(ProviderId::MacosLocal)
        );
        assert!(set_provider(&mut s, SourceKind::Github, ProviderId::MacosLocal).is_err());
    }

    #[test]
    fn freshness() {
        let s = Store::open_in_memory().unwrap();
        let now = Utc::now();
        let e = bridge_check(&s, SourceKind::Mail, now).unwrap_err();
        assert!(
            e.to_string().contains("waiting for the agent's first push"),
            "{e}"
        );
        let st = IngestStats {
            last_ingest: now - chrono::Duration::hours(1),
            source: Some("gmail".into()),
            batches: 1,
            last_received: 3,
            last_new: 3,
            last_deleted: 0,
            total: 3,
            writer_pid: None,
        };
        put_stats(&s, SourceKind::Mail, &st).unwrap();
        assert_eq!(bridge_check(&s, SourceKind::Mail, now).unwrap(), 3);
        let later = now + chrono::Duration::hours(STALE_AFTER_HOURS + 1);
        let e = bridge_check(&s, SourceKind::Mail, later).unwrap_err();
        assert!(
            e.to_string().contains("stale: no mail pushed for 8 h"),
            "{e}"
        );
        let info = info_json(&s, SourceKind::Mail, later);
        assert_eq!(info["provider"], "agent-bridge");
        assert_eq!(info["stale"], true);
        assert_eq!(info["items"], 3);
        assert_eq!(info["source"], "gmail");
    }

    /// Bug hunt 1: switching a source's provider cleared its items but left the pushed bodies
    /// and extra fields in kv for good.
    #[test]
    fn provider_switch_clears_bridge_kv() {
        let mut s = Store::open_in_memory().unwrap();
        s.set_kv_many(&[
            (body_key("m:1@example.com"), "body".into()),
            (meta_key(Collection::Mail, "m:1@example.com"), "{}".into()),
            (meta_key(Collection::Events, "e1"), "{}".into()),
        ])
        .unwrap();
        assert!(set_provider(&mut s, SourceKind::Mail, ProviderId::MacosLocal).unwrap());
        assert!(s.kv_keys_with_prefix(BODY_PREFIX).unwrap().is_empty());
        assert!(
            s.kv_keys_with_prefix(&meta_prefix(Collection::Mail))
                .unwrap()
                .is_empty()
        );
        // Other sources keep theirs.
        assert_eq!(
            s.kv_keys_with_prefix(&meta_prefix(Collection::Events))
                .unwrap()
                .len(),
            1
        );
    }
}
