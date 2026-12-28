use super::*;
use crate::coordinators::turns::{idle_floor, note_turn_start};
use crate::coordinators::work::{derive, turn_problems, WorkContext, WorkItem, WorkThread};
use chrono::{Duration, Utc};
use serde_json::json;

fn coord() -> SessionKey {
    ("P2alb".to_string(), "Gcoord".to_string())
}

fn thread(id: &str) -> SessionKey {
    ("P2alb".to_string(), id.to_string())
}

fn memory_db() -> Connection {
    let mut db = Connection::open_in_memory().unwrap();
    crate::storage::run_gxserver_migrations(&mut db).unwrap();
    db
}

fn set_asked_at(db: &Connection, id: i64, at: DateTime<Utc>) {
    let iso = at.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
    db.execute(
        "UPDATE coordinator_coming_pages SET askedAt = ?2 WHERE id = ?1",
        params![id, iso],
    )
    .unwrap();
}

fn open_ids(db: &Connection, coordinator: &SessionKey) -> Vec<i64> {
    open_pages_of(db, coordinator)
        .into_iter()
        .map(|p| p.id)
        .collect()
}

/// Repro of row 276 ("Gx Air prototype: round 1" replaced by "Gx Air prototype: all 53 screens"):
/// a `source = "updating"` coming page held by the coordinator is settled when a replacement page
/// is published under a different title via `--replaces`.
#[test]
fn replaced_page_under_another_title_settles_coordinator_updating_row() {
    let db = memory_db();
    let c = coord();
    let id = add_coming_page(
        &db,
        &c,
        None,
        &c,
        "Gx Air prototype: round 1",
        "bring all 53 screens",
        "updating",
    )
    .unwrap();

    let settled = note_page_shown_with_replaced(
        &db,
        &c,
        "Gx Air prototype: all 53 screens",
        Some(Path::new("/tmp/round1-all.html")),
        "04fb90e4dc8d6702ab40c407feb92595",
        &["Gx Air prototype: round 1".to_string()],
    );
    assert!(settled);
    assert!(open_ids(&db, &c).is_empty());

    let shown_page_id: Option<String> = db
        .query_row(
            "SELECT shownPageId FROM coordinator_coming_pages WHERE id = ?1",
            params![id],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(
        shown_page_id.as_deref(),
        Some("04fb90e4dc8d6702ab40c407feb92595")
    );
}

/// Repro of row 301 ("Capy against Agent 37, Instabox and Boat"): an already-stuck
/// `source = "updating"` row whose visual page no longer has an active `changeRequest` on disk
/// goes away by itself after the update, while a genuinely updating page with an active
/// `changeRequest` stays visible.
#[test]
fn orphaned_updating_row_prunes_itself_while_active_update_stays() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("state.db");
    let mut db = Connection::open(&db_path).unwrap();
    crate::storage::run_gxserver_migrations(&mut db).unwrap();
    let pages_dir = dir.path().join("visual-pages");
    std::fs::create_dir_all(&pages_dir).unwrap();

    let c = coord();
    let now = Utc::now();

    // Active updating page still on disk with `changeRequest` and no `answeredAt`/`retiredAt`.
    let active_page_id = "11111111111111111111111111111111";
    std::fs::write(
        pages_dir.join(format!("{active_page_id}.json")),
        serde_json::to_string(&json!({
            "title": "Still being revised",
            "sessionRef": format!("S1u:{}:{}", c.0, c.1),
            "changeRequest": {
                "note": "fix spacing",
                "requestedAtMs": (now - Duration::minutes(2)).timestamp_millis(),
                "targetState": "sent"
            }
        }))
        .unwrap(),
    )
    .unwrap();

    // Already-answered page (no `changeRequest`) — like Capy row 301.
    let answered_page_id = "22222222222222222222222222222222";
    std::fs::write(
        pages_dir.join(format!("{answered_page_id}.json")),
        serde_json::to_string(&json!({
            "title": "Capy against Agent 37, Instabox and Boat",
            "sessionRef": format!("S1u:{}:{}", c.0, c.1),
            "answeredAt": (now - Duration::hours(10)).to_rfc3339()
        }))
        .unwrap(),
    )
    .unwrap();

    let stuck_id = add_coming_page(
        &db,
        &c,
        None,
        &c,
        "Capy against Agent 37, Instabox and Boat",
        "keep this page and make a new cost page",
        "updating",
    )
    .unwrap();
    set_asked_at(&db, stuck_id, now - Duration::hours(12));

    let active_id = add_coming_page(
        &db,
        &c,
        None,
        &c,
        "Still being revised",
        "fix spacing",
        "updating",
    )
    .unwrap();
    set_asked_at(&db, active_id, now - Duration::minutes(2));

    // Brand-new updating row within the 15s grace window must never be pruned prematurely.
    let fresh_id = add_coming_page(&db, &c, None, &c, "Just clicked", "tweak", "updating").unwrap();
    set_asked_at(&db, fresh_id, now - Duration::seconds(2));

    let kept =
        prune_settled_coming_pages(&db, &c, open_pages_of(&db, &c), &[], Some(dir.path()), now);
    let kept_ids: Vec<i64> = kept.iter().map(|p| p.id).collect();
    assert_eq!(kept_ids, vec![active_id, fresh_id]);
    assert_eq!(open_ids(&db, &c), vec![active_id, fresh_id]);
}

/// Two pages promised by one thread: showing one (even with a different title) ends only the
/// matching page, never the other; showing a page with no source file never clears by position.
#[test]
fn two_pages_on_one_thread_ends_only_the_matching_one() {
    let db = memory_db();
    let c = coord();
    let t = thread("Gworker1");

    let air_id = add_coming_page(
        &db,
        &c,
        None,
        &t,
        "Gx Air prototype: round 1",
        "show the Gx Air screens",
        "flag",
    )
    .unwrap();
    let capy_id = add_coming_page(
        &db,
        &c,
        None,
        &t,
        "Capy price comparison",
        "compare Capy costs against Agent 37",
        "flag",
    )
    .unwrap();

    // A page with no source file and unrelated title must NOT clear either row (CDXC 2026-12-10).
    assert!(!note_page_shown(&db, &t, "Machine status", None, "aaaa"));
    assert_eq!(open_ids(&db, &c), vec![air_id, capy_id]);

    // Thread publishes a file about Capy under a different title -> ends ONLY Capy, keeps Gx Air.
    assert!(note_page_shown(
        &db,
        &t,
        "How much more expensive is Capy?",
        Some(Path::new("/tmp/w1184/capy-costs.html")),
        "bbbb"
    ));
    assert_eq!(open_ids(&db, &c), vec![air_id]);

    // Thread then publishes the Gx Air file under a different title -> ends the remaining page.
    assert!(note_page_shown(
        &db,
        &t,
        "All 53 screens ready",
        Some(Path::new("/tmp/air/all-53.html")),
        "cccc"
    ));
    assert!(open_ids(&db, &c).is_empty());
}

/// Post-update self-heal: a thread that already published one page (recorded in
/// `session_chat_resources`) settles only the matching coming page on refresh, and a second
/// refresh does not reuse that same published page to close a second coming page on that thread.
#[test]
fn prune_reconciles_already_shown_thread_pages_one_to_one() {
    let db = memory_db();
    let c = coord();
    let t = thread("Gworker2");
    let now = Utc::now();

    let air_id = add_coming_page(&db, &c, None, &t, "Gx Air layout", "screens", "flag").unwrap();
    let capy_id = add_coming_page(&db, &c, None, &t, "Capy cost table", "costs", "flag").unwrap();
    set_asked_at(&db, air_id, now - Duration::hours(3));
    set_asked_at(&db, capy_id, now - Duration::hours(3));

    let entries = json!([
        {
            "id": "7e5ecd9c670dc0eb2d832d15666a16ae",
            "kind": "page",
            "title": "How much more expensive is Capy?",
            "atMs": (now - Duration::hours(2)).timestamp_millis(),
            "status": "other",
            "fromThread": {
                "projectId": t.0,
                "sessionId": t.1,
                "title": "Capy price comparison"
            }
        }
    ]);
    db.execute(
        "INSERT INTO session_chat_resources (projectId, sessionId, entriesJson, pagesJson, entryCount, updatedAt) \
         VALUES (?1, ?2, ?3, ?3, 1, ?4)",
        params![c.0, c.1, entries.to_string(), now.to_rfc3339()],
    )
    .unwrap();

    // First prune settles ONLY Capy; Gx Air stays open.
    let kept1 = prune_settled_coming_pages(&db, &c, open_pages_of(&db, &c), &[], None, now);
    assert_eq!(kept1.iter().map(|p| p.id).collect::<Vec<_>>(), vec![air_id]);

    // Second prune must NOT consume the same page ID again to drop Gx Air.
    let kept2 = prune_settled_coming_pages(&db, &c, open_pages_of(&db, &c), &[], None, now);
    assert_eq!(kept2.iter().map(|p| p.id).collect::<Vec<_>>(), vec![air_id]);
}

/// Work item finished or dropped settles its thread's coming page; an open work item keeps it.
#[test]
fn work_item_finish_drops_coming_page_while_open_item_keeps_it() {
    let db = memory_db();
    let c = coord();
    let t = thread("Gworker3");
    let now = Utc::now();

    let id = add_coming_page(&db, &c, None, &t, "Design options", "show options", "flag").unwrap();
    set_asked_at(&db, id, now - Duration::hours(1));

    let open_item = WorkItem {
        number: 10,
        title: "Design options".to_string(),
        status: "moving".to_string(),
        threads: vec![WorkThread {
            server_id: String::new(),
            project_id: t.0.clone(),
            session_id: t.1.clone(),
        }],
        created_at: (now - Duration::hours(1)).to_rfc3339(),
        updated_at: now.to_rfc3339(),
        ..Default::default()
    };
    let kept = prune_settled_coming_pages(
        &db,
        &c,
        open_pages_of(&db, &c),
        &[open_item.clone()],
        None,
        now,
    );
    assert_eq!(kept.len(), 1);

    let mut finished_item = open_item;
    finished_item.status = "finished".to_string();
    finished_item.finished_at = Some(now.to_rfc3339());
    let kept_after =
        prune_settled_coming_pages(&db, &c, open_pages_of(&db, &c), &[finished_item], None, now);
    assert!(kept_after.is_empty());
    assert!(open_ids(&db, &c).is_empty());
}

/// Thread states over time: ended, closed (with or without report), crashed (`agentExited`),
/// sleeping (local), and finished-without-report threads are never shown as `building` or
/// stuck `almost`; active working/waiting/unfinished/offline-remote threads stay `building`.
#[test]
fn page_state_transitions_never_leave_ended_threads_building() {
    let now = Utc::now();
    let asked_at = (now - Duration::minutes(30)).to_rfc3339();
    let reported_after = (now - Duration::minutes(5)).to_rfc3339();
    let page = ComingPage {
        id: 1,
        coordinator: coord(),
        builder_server_id: None,
        builder: thread("G1"),
        title: "Report".to_string(),
        ask: String::new(),
        source: "flag".to_string(),
        asked_at,
        request: None,
    };

    assert_eq!(
        page_state(&page, Some(&json!({ "state": "working" })), None, now).0,
        "building"
    );
    assert_eq!(
        page_state(
            &page,
            Some(&json!({ "state": "waiting", "waitKind": "approval" })),
            None,
            now
        )
        .0,
        "building"
    );
    assert_eq!(
        page_state(
            &page,
            Some(&json!({ "state": "waiting", "waitKind": "agentExited" })),
            None,
            now
        )
        .0,
        "stopped"
    );
    assert_eq!(
        page_state(&page, Some(&json!({ "state": "closed" })), None, now).0,
        "stopped"
    );
    assert_eq!(
        page_state(
            &page,
            Some(&json!({ "state": "closed" })),
            Some(&reported_after),
            now
        )
        .0,
        "stopped"
    );
    assert_eq!(
        page_state(
            &page,
            Some(&json!({ "state": "done" })),
            Some(&reported_after),
            now
        )
        .0,
        "stopped"
    );
    assert_eq!(
        page_state(&page, Some(&json!({ "state": "sleeping" })), None, now).0,
        "stopped"
    );
    assert_eq!(
        page_state(
            &page,
            Some(&json!({
                "serverId": "S90",
                "state": "sleeping",
                "detail": "Its computer isn't connected"
            })),
            None,
            now
        )
        .0,
        "building"
    );
    assert_eq!(
        page_state(&page, Some(&json!({ "state": "finished" })), None, now).0,
        "stopped"
    );
    assert_eq!(
        page_state(
            &page,
            Some(&json!({ "state": "finished", "unfinished": "jobRunning" })),
            None,
            now
        )
        .0,
        "building"
    );
    assert_eq!(
        page_state(
            &page,
            Some(&json!({ "state": "finished" })),
            Some(&reported_after),
            now
        )
        .0,
        "almost"
    );
    assert_eq!(page_state(&page, None, None, now).0, "stopped");
}

/// A page the coordinator holds itself stays in the user's Inbox while fresh (< 24h), then
/// leaves the user's Inbox after a day and notifies the coordinator via `turn_problems`.
#[test]
fn stale_coordinator_owned_page_leaves_user_inbox_and_notifies_coordinator() {
    let db = memory_db();
    let c = coord();
    let now = Utc::now();

    let fresh_id = add_coming_page(&db, &c, None, &c, "Fresh own page", "soon", "own").unwrap();
    set_asked_at(&db, fresh_id, now - Duration::hours(2));

    let stale_id = add_coming_page(&db, &c, None, &c, "Forgotten own page", "old", "own").unwrap();
    set_asked_at(&db, stale_id, now - Duration::hours(25));

    let pages = open_pages_of(&db, &c);
    let reported = vec![(fresh_id, None, false), (stale_id, None, true)];

    // User's Inbox (`exclude_stale_own = true`) sees only the fresh page.
    let inbox = coming_pages_value(&pages, &[], &reported, now, true);
    let inbox_rows = inbox.as_array().unwrap();
    assert_eq!(inbox_rows.len(), 1);
    assert_eq!(inbox_rows[0]["id"], fresh_id.to_string());
    assert_eq!(inbox_rows[0]["state"], "building");
    assert_eq!(inbox_rows[0]["source"], "own");

    // Coordinator's own list (`exclude_stale_own = false`) still sees the stale row as `stale`.
    let coord_list = coming_pages_value(&pages, &[], &reported, now, false);
    let stale_row = coord_list
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == stale_id.to_string())
        .unwrap();
    assert_eq!(stale_row["state"], "stale");

    // Coordinator's problem check surfaces the stale row (not the fresh one).
    let stale = stale_coordinator_pages(&db, &c, now);
    assert_eq!(stale.len(), 1);
    assert_eq!(stale[0].id, stale_id);

    let work = json!({
        "items": [],
        "staleComingPages": [{
            "id": stale_id.to_string(),
            "title": "Forgotten own page",
            "age": "25h",
        }]
    });
    let problems = turn_problems(&work);
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].kind, "stale_page");
    assert_eq!(problems[0].reference, format!("P{stale_id}"));
    assert!(problems[0].detail.contains("ghostex coordinator page drop"));
}

/// Requirement 4 small fixes: a `moving` work item whose attached thread is resolved (`done`) or
/// sleeping drops to `idle` immediately unless the coordinator updated it after the thread ended,
/// and `idle_floor` caps quiet coordinators at 24h so abandoned `moving` items leave In progress.
#[test]
fn done_or_sleeping_thread_and_quiet_coordinator_leave_in_progress() {
    let now = Utc::now();
    let t = thread("Gdone");
    let item_created = (now - Duration::hours(2)).to_rfc3339();
    let resolved_at = (now - Duration::hours(1)).to_rfc3339();

    let item = WorkItem {
        number: 42,
        title: "Resolved thread task".to_string(),
        status: "moving".to_string(),
        threads: vec![WorkThread {
            server_id: String::new(),
            project_id: t.0.clone(),
            session_id: t.1.clone(),
        }],
        created_at: item_created.clone(),
        updated_at: item_created.clone(),
        ..Default::default()
    };

    let done_rows = vec![json!({
        "projectId": t.0,
        "sessionId": t.1,
        "state": "done",
        "resolvedAt": resolved_at,
        "activeAt": resolved_at,
    })];
    let ctx = WorkContext::new(&done_rows, std::slice::from_ref(&item))
        .with_now(now)
        .with_idle_floor(Some(now - Duration::hours(3)));
    assert_eq!(derive(&item, &ctx).0, "idle");

    // If the coordinator explicitly updated the item AFTER the thread resolved, it stays moving.
    let mut updated_item = item.clone();
    updated_item.record(
        "now",
        "Reviewing final output",
        &(now - Duration::minutes(10)).to_rfc3339(),
    );
    let ctx2 = WorkContext::new(&done_rows, std::slice::from_ref(&updated_item))
        .with_now(now)
        .with_idle_floor(Some(now - Duration::hours(3)));
    assert_eq!(derive(&updated_item, &ctx2).0, "moving");

    // Quiet coordinator whose previous turn was 3 days ago: `idle_floor` advances to ~24h ago so
    // an item last touched 2 days ago drops out of In progress.
    let db = memory_db();
    let c = coord();
    let mut starts = HashMap::new();
    note_turn_start(
        &db,
        &mut starts,
        &c,
        &(now - Duration::days(3)).to_rfc3339(),
    );
    note_turn_start(
        &db,
        &mut starts,
        &c,
        &(now - Duration::days(2)).to_rfc3339(),
    );
    let floor = idle_floor(&starts, &c, now);
    assert!(floor >= now - Duration::hours(25));
    assert!(floor <= now - Duration::hours(23));
}
