//! v0.10.10: a result with both a summary and a proposal shows the same text
//! in the same place live and after a restart (the activity list rebuilt from
//! the store), and a pending proposal survives the restart.

use super::*;
use daily_core::fixtures;
use std::sync::mpsc::channel;

fn app() -> App {
    let (sync, _) = channel();
    let (update, _) = channel();
    let mut a = App::new(fixtures::snapshot(), None, Handles { sync, update });
    a.snap.matters = vec![snap_ui3::matter()];
    a.rebuild();
    a
}

/// Long, multi-paragraph texts (fabricated): nothing may cut them.
fn long(head: &str) -> String {
    let lines: Vec<String> = (1..=12)
        .map(|i| format!("- {head} point {i}: confirm the visit window with the installer crew"))
        .collect();
    format!(
        "{head}: the full text.\n\n{}\n\n{head} ends here.",
        lines.join("\n")
    )
}

/// A do_it on the fixture matter, answered with a summary and a different proposal.
fn answered(store: &daily_store::Store, main: &str, prop: &str) -> (String, Vec<SyncEvent>) {
    let mid = snap_ui3::matter().id;
    let rid = crate::agent::request_in(
        store,
        crate::agent::Request::DoIt {
            matter: daily_core::matters::MatterRef {
                id: mid.clone(),
                step_id: None,
            },
            prompt: None,
            step_ids: Vec::new(),
        },
        chrono::Utc::now() - chrono::Duration::minutes(2),
    )
    .unwrap();
    let ans = serde_json::json!({"schema": "v1", "source": "agent", "items": [{
        "request_id": rid, "kind": "do_it", "status": "needs_you", "matter_id": mid,
        "summary": main,
        "proposal": {"summary": prop, "actions": [{"action_id": "a1", "type": "send_mail",
            "title": "Ask for the meter number", "preview": "Send",
            "to": [{"email": "sam@example.invalid"}], "editable_text": "Hi Sam",
            "status": "proposed"}]},
    }]});
    let ev = std::cell::RefCell::new(Vec::new());
    let out = crate::ingest::ingest_agent(store, &ans, &|e| ev.borrow_mut().push(e)).unwrap();
    assert_eq!(out["new"], 1, "{out}");
    (rid, ev.into_inner())
}

/// After a restart: the activity list from the store.
fn restarted(store: &daily_store::Store) -> App {
    let mut b = app();
    b.tray.load(
        crate::agent::activity_in(store, chrono::Utc::now()).unwrap(),
        Instant::now(),
    );
    b
}

/// Review on the card: the drawer's card, filled from the stored result as
/// `apply_stored` does in the live app (tests have no default store).
fn review(a: &mut App, store: &daily_store::Store, rid: &str) -> usize {
    let _ = a.update(Message::DoIt(0, None));
    let fi = a
        .fixes
        .list
        .iter()
        .position(|f| f.request_id == rid)
        .expect("card");
    if matches!(a.fixes.list[fi].state, fix::State::Pending) {
        let r = crate::agent::stored_result(store, rid).unwrap();
        a.fixes.apply(fix::Update::from(&r));
    }
    fi
}

/// Every text the UI shows for the run: tray row, card line, drawer, matter page.
#[derive(Debug, PartialEq)]
struct Shown {
    row: Option<String>,
    card: Option<options::Status>,
    drawer: Option<String>,
    page: (Option<String>, Option<String>),
}

fn shown(a: &mut App, store: &daily_store::Store, rid: &str) -> Shown {
    let mid = a.snap.matters[0].id.clone();
    let row = a
        .tray
        .list
        .iter()
        .find(|e| e.request_id == rid)
        .and_then(|e| e.text().map(str::to_owned));
    let card = options::status(a, &a.snap.matters[0].clone());
    let run = a.matter_run(&mid).expect("run");
    let page = (run.detail, run.proposal);
    let fi = review(a, store, rid);
    let drawer = match &a.fixes.list[fi].state {
        fix::State::Proposal { summary, .. } => Some(summary.clone()),
        _ => None,
    };
    a.close_modal();
    Shown {
        row,
        card,
        drawer,
        page,
    }
}

/// The bug: live showed the proposal's summary, a reload the main summary.
#[test]
fn proposal_text_is_the_same_live_and_after_restart() {
    let store = daily_store::Store::open_in_memory().unwrap();
    let (main, prop) = (long("Result"), long("Proposal"));
    let mut live = app();
    // The request is on the list before its answer, as in the live app.
    live.tray.load(
        crate::agent::activity_in(&store, chrono::Utc::now()).unwrap(),
        Instant::now(),
    );
    let (rid, events) = answered(&store, &main, &prop);
    live.tray.load(
        crate::agent::activity_in(&store, chrono::Utc::now()).unwrap(),
        Instant::now(),
    );
    for e in events {
        let _ = live.update(Message::Bus(Bus::Sync(e)));
    }
    let before = shown(&mut live, &store, &rid);
    // The rule: Review places show the proposal, the matter page the result
    // with the proposal as its own block; every text whole.
    assert_eq!(before.row.as_deref(), Some(prop.as_str()));
    assert_eq!(
        before.card,
        Some(options::Status::NeedsYou(Some(prop.clone())))
    );
    assert_eq!(before.drawer.as_deref(), Some(prop.as_str()));
    assert_eq!(before.page, (Some(main.clone()), Some(prop.clone())));
    // A refresh of the persisted list (reload_tray) in the same session.
    live.tray.load(
        crate::agent::activity_in(&store, chrono::Utc::now()).unwrap(),
        Instant::now(),
    );
    assert_eq!(shown(&mut live, &store, &rid), before);
    // A restart.
    let mut after = restarted(&store);
    assert_eq!(shown(&mut after, &store, &rid), before);
    // The matter page draws both, each under its label.
    let _ = after.update(Message::OpenMatter(0));
    assert!(on_page(&after, "Needs you"));
    assert!(on_page(&after, ongoing::PROPOSAL_LABEL));
}

/// Same text twice: no extra block; only a proposal: its text everywhere.
#[test]
fn one_text_shows_once() {
    for (main, prop) in [("Ask Sam.", "Ask Sam."), ("", "Ask Sam.")] {
        let store = daily_store::Store::open_in_memory().unwrap();
        let (rid, _) = answered(&store, main, prop);
        let mut b = restarted(&store);
        let s = shown(&mut b, &store, &rid);
        assert_eq!(s.page, (Some("Ask Sam.".into()), None), "{main:?}");
        assert_eq!(s.row.as_deref(), Some("Ask Sam."));
        let _ = b.update(Message::OpenMatter(0));
        assert!(!on_page(&b, ongoing::PROPOSAL_LABEL));
    }
}

/// Approve / dismiss requests the app sent, persisted as the live `send` does.
fn persist(a: &mut App, store: &daily_store::Store) {
    for o in std::mem::take(&mut a.agent_out) {
        crate::agent::request_in(store, o.to_request(), chrono::Utc::now()).unwrap();
    }
}

fn approves(a: &App) -> usize {
    a.agent_out
        .iter()
        .filter(|o| matches!(o, fix::Outgoing::Approve { .. }))
        .count()
}

/// A pending proposal survives a restart: still Review with the same text,
/// Accept goes out exactly once; a dismissed one stays gone after a restart.
#[test]
fn pending_proposal_survives_restart() {
    let store = daily_store::Store::open_in_memory().unwrap();
    let (rid, _) = answered(&store, "Drafted a mail to Sam.", "Mail Sam");
    let mut b = restarted(&store);
    let mid = b.snap.matters[0].id.clone();
    assert_eq!(b.offer(&mid, false), Offer::Review(rid.clone()));
    let fi = review(&mut b, &store, &rid);
    assert!(b.fixes.has_proposed(fi));
    let _ = b.update(Message::Fix(fix::Msg::Approve(fi, 0)));
    let _ = b.update(Message::Fix(fix::Msg::Approve(fi, 0)));
    assert_eq!(approves(&b), 1);
    persist(&mut b, &store);
    // Restart again before the agent answers: no second Accept to press.
    let mut c = restarted(&store);
    assert_ne!(c.offer(&mid, false), Offer::Review(rid.clone()));

    // Dismiss, then restart: gone for good.
    let store = daily_store::Store::open_in_memory().unwrap();
    let (rid, _) = answered(&store, "Drafted a mail to Sam.", "Mail Sam");
    let mut d = restarted(&store);
    let fi = review(&mut d, &store, &rid);
    let _ = d.update(Message::Fix(fix::Msg::Dismiss(fi, None)));
    assert!(d.fixes.list[fi].resolved());
    // Live, the request goes through dd-link (dismissed at once in the store)
    // and the watcher refreshes the list.
    persist(&mut d, &store);
    d.reload_list(&store);
    assert_eq!(d.offer(&mid, false), Offer::Send);
    let mut e = restarted(&store);
    assert_eq!(e.offer(&mid, false), Offer::Send, "dismissed stays gone");
    // The same push again (the agent repeats itself): never flashes back.
    for ev in answered_again(&store, &rid) {
        let _ = e.update(Message::Bus(Bus::Sync(ev)));
    }
    e.reload_list(&store);
    assert_eq!(e.offer(&mid, false), Offer::Send);
    // And the approved one, after the approve's own result: done, not Review.
    c.reload_list(&store);
    assert!(!matches!(c.offer(&mid, false), Offer::Review(_)));
}

impl App {
    fn reload_list(&mut self, store: &daily_store::Store) {
        self.tray.load(
            crate::agent::activity_in(store, chrono::Utc::now()).unwrap(),
            Instant::now(),
        );
    }
}

/// The agent pushes request `rid`'s proposal again, unchanged.
fn answered_again(store: &daily_store::Store, rid: &str) -> Vec<SyncEvent> {
    let ans = serde_json::json!({"schema": "v1", "source": "agent", "items": [{
        "request_id": rid, "kind": "do_it", "status": "needs_you",
        "proposal": {"summary": "Mail Sam", "actions": [{"action_id": "a1", "type": "send_mail",
            "title": "Ask for the meter number", "preview": "Send",
            "to": [{"email": "sam@example.invalid"}], "editable_text": "Hi Sam",
            "status": "proposed"}]},
    }]});
    let ev = std::cell::RefCell::new(Vec::new());
    crate::ingest::ingest_agent(store, &ans, &|e| ev.borrow_mut().push(e)).unwrap();
    ev.into_inner()
}

/// Old activity lists (no `proposal_summary`) still load: the summary only.
#[test]
fn old_activity_without_proposal_summary_loads() {
    let old = serde_json::json!({
        "request_id": "r-old", "title": "Do it for me", "kind": "do_it",
        "created_at": "2026-12-01T10:00:00Z", "state": "done", "summary": "Sent it.",
    });
    let e: daily_core::matters::ActivityEntry = serde_json::from_value(old).unwrap();
    assert_eq!(e.proposal_summary, None);
    let mut t = tray::Tray::default();
    t.load(vec![e], Instant::now());
    assert_eq!(t.list[0].text(), Some("Sent it."));
}

fn on_page(a: &App, l: &str) -> bool {
    iced_test::Simulator::with_size(snap::settings(), snap::SIZE, view(a))
        .find(l)
        .is_ok()
}

/// Decision (v0.10.10): a failed run shows its error in the Activity row and
/// on the card line, live and after a restart; its proposal stays readable in
/// the drawer under the error.
#[test]
fn failed_run_shows_the_error_live_and_after_restart() {
    let store = daily_store::Store::open_in_memory().unwrap();
    let (main, prop) = ("Drafted a mail to Sam.", "Mail Sam");
    let err = "The mail connector is offline.";
    let mut live = app();
    let (rid, _) = answered(&store, main, prop);
    live.reload_list(&store);
    let ans = serde_json::json!({"schema": "v1", "source": "agent", "items": [{
        "request_id": rid, "kind": "do_it", "status": "failed", "error": err,
    }]});
    let ev = std::cell::RefCell::new(Vec::new());
    crate::ingest::ingest_agent(&store, &ans, &|e| ev.borrow_mut().push(e)).unwrap();
    for e in ev.into_inner() {
        let _ = live.update(Message::Bus(Bus::Sync(e)));
    }
    let check = |a: &mut App, when: &str| {
        let row = a.tray.list.iter().find(|e| e.request_id == rid).unwrap();
        assert_eq!(row.text(), Some(err), "{when}: row");
        let m = a.snap.matters[0].clone();
        assert_eq!(
            options::status(a, &m),
            Some(options::Status::Failed(Some(err.into()))),
            "{when}: card"
        );
        // The drawer: the error, and the proposal under it.
        a.fixes.adopt(
            rid.clone(),
            fix::Target {
                kind: fix::Kind::Matter,
                id: m.id.clone(),
            },
            m.title.clone(),
            fix::READY,
            None,
            Instant::now(),
        );
        let r = crate::agent::stored_result(&store, &rid).unwrap();
        a.fixes.apply(fix::Update::from(&r));
        let f = a.fixes.list.iter().find(|f| f.request_id == rid).unwrap();
        match &f.state {
            fix::State::Failed { error, proposal } => {
                assert_eq!(error, err, "{when}");
                assert_eq!(proposal.as_deref(), Some(prop), "{when}");
            }
            s => panic!("{when}: {s:?}"),
        }
    };
    check(&mut live, "live");
    live.reload_list(&store);
    check(&mut live, "refresh");
    check(&mut restarted(&store), "restart");
    // Drawn: the error and the labelled proposal.
    let fi = live
        .fixes
        .list
        .iter()
        .position(|f| f.request_id == rid)
        .unwrap();
    let mut sim = iced_test::Simulator::with_size(
        snap::settings(),
        snap::SIZE,
        fix::card(&live.fixes, fi, "Agent", Instant::now()),
    );
    assert!(sim.find(ongoing::PROPOSAL_LABEL).is_ok());
}
