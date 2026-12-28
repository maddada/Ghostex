use super::*;
use crate::coordinators::work::{turn_problems, WorkItem, WorkThread};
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
/// goes away by itself after the update, while genuinely updating pages (including those with
/// titles longer than `TITLE_MAX_CHARS` that are clipped in SQLite) stay visible.
#[test]
fn orphaned_updating_row_prunes_itself_while_active_and_long_title_updates_stay() {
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

    // Active updating page whose title exceeds TITLE_MAX_CHARS (120 chars): stored clipped in DB,
    // full unclipped string on disk — must NOT be pruned after 15s.
    let long_title = "Very long Live page title covering sidebar spacing, inbox filters, review actions, dark and light themes, mobile cards, and keyboard navigation across every pane in detail";
    assert!(long_title.chars().count() > TITLE_MAX_CHARS);
    let long_page_id = "33333333333333333333333333333333";
    std::fs::write(
        pages_dir.join(format!("{long_page_id}.json")),
        serde_json::to_string(&json!({
            "title": long_title,
            "sessionRef": format!("S1u:{}:{}", c.0, c.1),
            "changeRequest": {
                "note": "tweak header",
                "requestedAtMs": (now - Duration::minutes(5)).timestamp_millis(),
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

    let long_id =
        add_coming_page(&db, &c, None, &c, long_title, "tweak header", "updating").unwrap();
    set_asked_at(&db, long_id, now - Duration::minutes(5));

    // Brand-new updating row within the 15s grace window must never be pruned prematurely.
    let fresh_id = add_coming_page(&db, &c, None, &c, "Just clicked", "tweak", "updating").unwrap();
    set_asked_at(&db, fresh_id, now - Duration::seconds(2));

    let kept =
        prune_settled_coming_pages(&db, &c, open_pages_of(&db, &c), &[], Some(dir.path()), now);
    let kept_ids: Vec<i64> = kept.iter().map(|p| p.id).collect();
    assert_eq!(kept_ids, vec![active_id, long_id, fresh_id]);
    assert_eq!(open_ids(&db, &c), vec![active_id, long_id, fresh_id]);
}

/// If a visual-page record on disk is half-written / unreadable (`ReadFailed`), we must not treat
/// it as "no active change request" and must keep the updating row intact.
#[test]
fn unreadable_page_record_never_drops_updating_row() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("state.db");
    let mut db = Connection::open(&db_path).unwrap();
    crate::storage::run_gxserver_migrations(&mut db).unwrap();
    let pages_dir = dir.path().join("visual-pages");
    std::fs::create_dir_all(&pages_dir).unwrap();

    let c = coord();
    let now = Utc::now();
    let page_id = "44444444444444444444444444444444";
    let page_path = pages_dir.join(format!("{page_id}.json"));
    std::fs::write(
        &page_path,
        serde_json::to_string(&json!({
            "title": "Being updated right now",
            "sessionRef": format!("S1u:{}:{}", c.0, c.1),
            "changeRequest": {
                "note": "revise",
                "requestedAtMs": (now - Duration::minutes(1)).timestamp_millis(),
                "targetState": "sent"
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let updating_id = add_coming_page(
        &db,
        &c,
        None,
        &c,
        "Being updated right now",
        "revise",
        "updating",
    )
    .unwrap();
    set_asked_at(&db, updating_id, now - Duration::minutes(1));

    // Hydrate the active index cleanly first.
    let kept_first =
        prune_settled_coming_pages(&db, &c, open_pages_of(&db, &c), &[], Some(dir.path()), now);
    assert_eq!(kept_first.len(), 1);

    // Simulate a half-written JSON file on disk -> ReadFailed must abort pruning safely.
    std::fs::write(
        &page_path,
        "{\"title\": \"Being updated right now\", \"changeRequest\": {",
    )
    .unwrap();
    let kept_corrupt =
        prune_settled_coming_pages(&db, &c, open_pages_of(&db, &c), &[], Some(dir.path()), now);
    assert_eq!(kept_corrupt.len(), 1);
    assert_eq!(open_ids(&db, &c), vec![updating_id]);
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

/// Post-update self-heal: a page with NO source file (like "Machine", built from a reply) NEVER
/// settles a thread's requested page by position on refresh (CDXC 2026-12-10); a page WITH a
/// source file settles only the matching coming page 1-to-1 and is never consumed twice.
#[test]
fn prune_reconciles_already_shown_thread_pages_one_to_one_and_ignores_sourceless() {
    let db = memory_db();
    let c = coord();
    let t = thread("Gworker2");
    let now = Utc::now();

    let air_id = add_coming_page(&db, &c, None, &t, "Gx Air layout", "screens", "flag").unwrap();
    let capy_id = add_coming_page(&db, &c, None, &t, "Capy cost table", "costs", "flag").unwrap();
    set_asked_at(&db, air_id, now - Duration::hours(3));
    set_asked_at(&db, capy_id, now - Duration::hours(3));

    // A sourceless page ("Machine") published by the thread must NOT settle either coming page.
    let sourceless_entries = json!([
        {
            "id": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "kind": "page",
            "title": "Machine",
            "atMs": (now - Duration::hours(2)).timestamp_millis(),
            "status": "other",
            "fromThread": {
                "projectId": t.0,
                "sessionId": t.1,
                "title": "Worker"
            }
        }
    ]);
    db.execute(
        "INSERT INTO session_chat_resources (projectId, sessionId, entriesJson, pagesJson, entryCount, updatedAt) \
         VALUES (?1, ?2, ?3, ?3, 1, ?4)",
        params![c.0, c.1, sourceless_entries.to_string(), now.to_rfc3339()],
    )
    .unwrap();
    let kept_after_machine =
        prune_settled_coming_pages(&db, &c, open_pages_of(&db, &c), &[], None, now);
    assert_eq!(
        kept_after_machine.iter().map(|p| p.id).collect::<Vec<_>>(),
        vec![air_id, capy_id]
    );

    // Now add a real file-backed page for Capy; only Capy settles, and Gx Air stays open across
    // repeated refreshes.
    let entries = json!([
        {
            "id": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "kind": "page",
            "title": "Machine",
            "atMs": (now - Duration::hours(2)).timestamp_millis(),
            "status": "other",
            "fromThread": {
                "projectId": t.0,
                "sessionId": t.1,
                "title": "Worker"
            }
        },
        {
            "id": "7e5ecd9c670dc0eb2d832d15666a16ae",
            "kind": "page",
            "title": "How much more expensive is Capy?",
            "source": "/tmp/w1184/capy-plain.html",
            "atMs": (now - Duration::hours(1)).timestamp_millis(),
            "status": "other",
            "fromThread": {
                "projectId": t.0,
                "sessionId": t.1,
                "title": "Capy price comparison"
            }
        }
    ]);
    db.execute(
        "UPDATE session_chat_resources SET entriesJson = ?3, pagesJson = ?3, entryCount = 2 WHERE projectId = ?1 AND sessionId = ?2",
        params![c.0, c.1, entries.to_string()],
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

/// Thread states over time: closed (with or without report), crashed (`agentExited`), and
/// sleeping-without-report threads are `stopped`; a thread that already reported and then went to
/// sleep stays `almost`; active working/waiting/unfinished/offline-remote threads stay `building`.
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
    // Sleeping without reporting -> stopped; sleeping AFTER handing in report -> still almost.
    assert_eq!(
        page_state(&page, Some(&json!({ "state": "sleeping" })), None, now).0,
        "stopped"
    );
    assert_eq!(
        page_state(
            &page,
            Some(&json!({ "state": "sleeping" })),
            Some(&reported_after),
            now
        )
        .0,
        "almost"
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
        "building"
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

/// A page the coordinator holds itself (`source = "own"`) stays in the user's Inbox while fresh
/// (< 24h), then leaves the user's Inbox after a day and notifies the coordinator via
/// `turn_problems`; an open user Ask-for-changes (`source = "updating"`) is never hidden by the
/// 24h stale rule.
#[test]
fn stale_coordinator_owned_page_leaves_user_inbox_while_active_updating_stays() {
    let db = memory_db();
    let c = coord();
    let now = Utc::now();

    let fresh_id = add_coming_page(&db, &c, None, &c, "Fresh own page", "soon", "own").unwrap();
    set_asked_at(&db, fresh_id, now - Duration::hours(2));

    let stale_id = add_coming_page(&db, &c, None, &c, "Forgotten own page", "old", "own").unwrap();
    set_asked_at(&db, stale_id, now - Duration::hours(25));

    let open_update_id = add_coming_page(
        &db,
        &c,
        None,
        &c,
        "Waiting computer page update",
        "please revise",
        "updating",
    )
    .unwrap();
    set_asked_at(&db, open_update_id, now - Duration::hours(30));

    let pages = open_pages_of(&db, &c);
    let reported = vec![
        (fresh_id, None, false),
        (stale_id, None, true),
        (open_update_id, None, false),
    ];

    // User's Inbox (`exclude_stale_own = true`) sees the fresh own page AND the open updating row,
    // omitting only the stale coordinator-own row.
    let inbox = coming_pages_value(&pages, &[], &reported, now, true);
    let inbox_ids: Vec<&str> = inbox
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|row| row["id"].as_str())
        .collect();
    assert_eq!(
        inbox_ids,
        vec![fresh_id.to_string(), open_update_id.to_string()]
    );

    // Coordinator's own list (`exclude_stale_own = false`) still sees the stale row as `stale`.
    let coord_list = coming_pages_value(&pages, &[], &reported, now, false);
    let stale_row = coord_list
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == stale_id.to_string())
        .unwrap();
    assert_eq!(stale_row["state"], "stale");

    // Coordinator's problem check surfaces only the stale `own` row.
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
