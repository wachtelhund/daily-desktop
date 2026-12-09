//! Personal matters (v0.10.0): where the user's own matters are kept. They are rows of the
//! store's matter collection under [`PERSONAL_PREFIX`] ids, so every matter path (the home,
//! the detail view, requests about a matter, memory) works on them unchanged, while agent
//! pushes skip them (`ingest::apply_matters`). Nothing here is sent to the agent; only "Hand
//! to agent" does that, through the ordinary `act` request.
//!
//! Writes run on a short worker thread: the UI has already applied the change in memory.

use daily_core::Result;
use daily_core::matters::Matter;
use daily_core::personal::PERSONAL_PREFIX;
use daily_store::{Collection, Store};

/// A new personal matter id: `user-<uuid>`.
pub fn new_id() -> String {
    match daily_agentlink::webhook::new_request_id() {
        Ok(u) => format!("{PERSONAL_PREFIX}{u}"),
        // No randomness available: the clock is unique enough for one user's typing.
        Err(_) => format!(
            "{PERSONAL_PREFIX}{}",
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or_default()
        ),
    }
}

/// Create or update `m` in `store`.
pub fn save_in(store: &Store, m: &Matter) -> Result<()> {
    debug_assert!(m.is_personal());
    store.upsert_shared(std::slice::from_ref(m))
}

/// Delete personal matter `id` from `store` (agent matters are never deleted here).
pub fn delete_in(store: &mut Store, id: &str) -> Result<bool> {
    if !daily_core::personal::is_personal_id(id) {
        return Ok(false);
    }
    Ok(store.delete(Collection::Matters, &[id])? > 0)
}

/// [`save_in`] on the app's store, off the calling thread.
pub fn save(m: Matter) {
    std::thread::spawn(move || {
        if let Err(e) = Store::open(&daily_store::default_path()).and_then(|s| save_in(&s, &m)) {
            log::warn!("personal matter: save failed: {e}");
        }
    });
}

/// [`delete_in`] on the app's store, off the calling thread.
pub fn delete(id: String) {
    std::thread::spawn(move || {
        if let Err(e) =
            Store::open(&daily_store::default_path()).and_then(|mut s| delete_in(&mut s, &id))
        {
            log::warn!("personal matter: delete failed: {e}");
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{NaiveDate, Utc};
    use daily_core::personal::Draft;
    use serde_json::json;

    fn draft(t: &str) -> Draft {
        Draft {
            title: t.into(),
            steps: "First\nSecond".into(),
            ..Draft::default()
        }
    }

    fn mine(id: &str) -> Matter {
        let today = NaiveDate::from_ymd_opt(2026, 12, 9).unwrap();
        draft("Renew the passport")
            .build(id, None, today, Utc::now())
            .unwrap()
    }

    fn push(store: &mut Store, v: serde_json::Value) -> serde_json::Value {
        let b = daily_agentlink::ingest::parse_matters(&v).unwrap();
        crate::ingest::apply_matters(store, b, Utc::now())
            .unwrap()
            .0
    }

    fn agent_matter(id: &str) -> serde_json::Value {
        let mut m = daily_agentlink::ingest::sample_matters()["items"][0].clone();
        m["id"] = json!(id);
        m
    }

    #[test]
    fn ids_are_personal_and_unique() {
        let (a, b) = (new_id(), new_id());
        assert!(a.starts_with(PERSONAL_PREFIX) && a != b);
    }

    #[test]
    fn agent_pushes_never_touch_personal_matters() {
        let mut store = Store::open_in_memory().unwrap();
        let m = mine("user-1");
        save_in(&store, &m).unwrap();
        push(
            &mut store,
            json!({"schema": "v1", "mode": "merge", "items": [agent_matter("m-a"), agent_matter("m-b")]}),
        );
        // Replace with a set that does not name it.
        let out = push(
            &mut store,
            json!({"schema": "v1", "mode": "replace", "items": [agent_matter("m-c")]}),
        );
        assert_eq!(out["deleted"], 2, "{out}");
        let mut ids = store.ids(Collection::Matters).unwrap();
        ids.sort();
        assert_eq!(ids, ["m-c", "user-1"]);
        // Merge tombstones and an agent matter posing as a personal one are ignored.
        let mut fake = agent_matter("user-1");
        fake["title"] = json!("Overwritten");
        let out = push(
            &mut store,
            json!({"schema": "v1", "mode": "merge", "items": [], "deleted": ["user-1"]}),
        );
        assert_eq!(out["deleted"], 0, "{out}");
        let out = push(
            &mut store,
            json!({"schema": "v1", "mode": "merge", "items": [fake]}),
        );
        assert_eq!(out["received"], 0, "{out}");
        assert!(
            out["warnings"][0]
                .as_str()
                .unwrap()
                .contains("the user's own matters"),
            "{out}"
        );
        let kept: Vec<Matter> = store.get_many(&["user-1"]).unwrap();
        assert_eq!(kept[0].title, "Renew the passport");
        // An empty replace keeps it too.
        push(
            &mut store,
            json!({"schema": "v1", "mode": "replace", "items": []}),
        );
        assert_eq!(store.ids(Collection::Matters).unwrap(), ["user-1"]);
        // The snapshot shows it with the agent's matters.
        assert!(
            store
                .load_snapshot()
                .unwrap()
                .matters
                .iter()
                .any(Matter::is_personal)
        );
    }

    #[test]
    fn create_edit_delete_round_trip() {
        let mut store = Store::open_in_memory().unwrap();
        let mut m = mine("user-2");
        save_in(&store, &m).unwrap();
        daily_core::personal::tick(&mut m, "s1", true, Utc::now());
        save_in(&store, &m).unwrap();
        let got: Vec<Matter> = store.get_many(&["user-2"]).unwrap();
        assert!(got[0].next_steps[0].done);
        // Only personal ids are deleted here.
        push(
            &mut store,
            json!({"schema": "v1", "mode": "merge", "items": [agent_matter("m-x")]}),
        );
        assert!(!delete_in(&mut store, "m-x").unwrap());
        assert!(delete_in(&mut store, "user-2").unwrap());
        assert!(!delete_in(&mut store, "user-2").unwrap());
        assert_eq!(store.ids(Collection::Matters).unwrap(), ["m-x"]);
    }
}
