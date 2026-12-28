//! Concurrency and lock-order test for W1291: work item number allocation (`W<n>`) across
//! `handle_work_request("add")`, `board::handle_board_request` thread pins, `brief_import`-style
//! inserts, `transfer_items`, and `run_coordinator_import`, plus sibling allocators (`Q<n>` asks /
//! `next-tag`, `R<n>` user requests, global `Gxxxx` session IDs) alongside continuous
//! `presentation_write` traffic.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Barrier};

use serde_json::{json, Map};

use super::*;
use crate::coordinators::{
    handle_board_request, handle_work_request, insert_coordinator, insert_new_work_item,
    insert_work_item_strict, list_user_requests, list_work_items, now_iso, record_user_request,
    run_coordinator_import, stamp_coordinator, transfer_items, CoordinatorVersion, ImportOptions,
    WorkItem,
};

#[test]
fn concurrent_work_item_and_number_allocations_never_overwrite_or_deadlock() {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    std::fs::create_dir_all(paths.config_file.parent().expect("config dir"))
        .expect("create config dir");
    let state = test_app_state(paths.clone());

    let db = crate::storage::open_gxserver_database(&paths).expect("open db");
    let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let project = repo
        .create_project(
            json!({ "name": "RaceApp", "path": temp.path() })
                .as_object()
                .expect("obj"),
        )
        .expect("project")["projectId"]
        .as_str()
        .expect("projectId")
        .to_string();

    let make_session = |title: &str| {
        repo.create_session(
            json!({
                "agentId": "claude",
                "kind": "agent",
                "projectId": project,
                "title": title,
            })
            .as_object()
            .expect("obj"),
            true,
        )
        .expect("session")["sessionId"]
            .as_str()
            .expect("sessionId")
            .to_string()
    };

    let target_sid = make_session("Target Coordinator");
    let target_key = (project.clone(), target_sid.clone());
    insert_coordinator(&db, &project, &target_sid, "Ship safely", "").expect("coord");
    stamp_coordinator(&db, &target_key, CoordinatorVersion::V2).expect("v2");

    // 1. Strict insert refuses overwriting an existing work item number.
    let now = now_iso();
    let mut seed = WorkItem {
        number: 0,
        title: "Seed W1".to_string(),
        status: "later".to_string(),
        created_at: now.clone(),
        updated_at: now.clone(),
        ..WorkItem::default()
    };
    let seed_num = insert_new_work_item(&db, &target_key, &mut seed).expect("seed W1");
    assert_eq!(seed_num, 1);

    let duplicate_attempt = WorkItem {
        number: 1,
        title: "Intruder W1".to_string(),
        status: "moving".to_string(),
        created_at: now.clone(),
        updated_at: now.clone(),
        ..WorkItem::default()
    };
    assert!(
        insert_work_item_strict(&db, &target_key, &duplicate_attempt).is_err(),
        "strict insert must refuse an already-taken work item number"
    );
    let after_refusal = list_work_items(&db, &target_key).expect("list");
    assert_eq!(after_refusal.len(), 1);
    assert_eq!(after_refusal[0].title, "Seed W1");

    // Pre-create source coordinators for concurrent `transfer_items` and `run_coordinator_import`.
    let transfer_src_sid = make_session("Transfer Source");
    let transfer_src_key = (project.clone(), transfer_src_sid.clone());
    insert_coordinator(&db, &project, &transfer_src_sid, "", "").expect("transfer coord");
    stamp_coordinator(&db, &transfer_src_key, CoordinatorVersion::V2).expect("v2");
    for i in 0..2 {
        let mut item = WorkItem {
            number: 0,
            title: format!("TransferItem-{i}"),
            status: "moving".to_string(),
            created_at: now.clone(),
            updated_at: now.clone(),
            ..WorkItem::default()
        };
        insert_new_work_item(&db, &transfer_src_key, &mut item).expect("seed transfer item");
    }

    let import_src_sid = make_session("Import Source");
    let import_src_key = (project.clone(), import_src_sid.clone());
    insert_coordinator(&db, &project, &import_src_sid, "", "").expect("import coord");
    stamp_coordinator(&db, &import_src_key, CoordinatorVersion::V2).expect("v2");
    for i in 0..2 {
        let mut item = WorkItem {
            number: 0,
            title: format!("ImportItem-{i}"),
            status: "later".to_string(),
            created_at: now.clone(),
            updated_at: now.clone(),
            ..WorkItem::default()
        };
        insert_new_work_item(&db, &import_src_key, &mut item).expect("seed import item");
    }

    // Pre-create sessions for board thread pins and a bystander for continuous presentation_write.
    let pin_sids: Vec<String> = (0..2)
        .map(|i| make_session(&format!("BoardPin-{i}")))
        .collect();
    let bystander = make_session("Presentation Bystander");
    drop(db);

    // 2. Blast all work-item creation paths at once alongside continuous presentation_write traffic.
    let stop_presentation = Arc::new(AtomicBool::new(false));
    let pres_stop = stop_presentation.clone();
    let pres_state = state.clone();
    let pres_paths = paths.clone();
    let pres_project = project.clone();
    let pres_bystander = bystander.clone();
    let pres_handle = std::thread::spawn(move || {
        let _prev = crate::storage::set_off_worker(true);
        let db = crate::storage::open_gxserver_database(&pres_paths).expect("pres db");
        let repo = DomainRepository::new(&db, pres_state.metadata.server_id.as_str());
        while !pres_stop.load(Ordering::Relaxed) {
            crate::server::presentation_write(&pres_state, &db, |events| {
                crate::server::queue_session_change(events, &repo, &pres_project, &pres_bystander)
            })
            .expect("presentation_write must not deadlock or hit SQLITE_BUSY");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    });

    // 5 work add + 2 board thread pins + 2 brief-import style inserts + 1 transfer + 1 import = 11 threads
    let barrier = Arc::new(Barrier::new(11));
    let mut handles = Vec::new();

    for i in 0..5 {
        let b = barrier.clone();
        let p = paths.clone();
        let key = target_key.clone();
        handles.push(std::thread::spawn(move || {
            let _prev = crate::storage::set_off_worker(true);
            let db = crate::storage::open_gxserver_database(&p).expect("db");
            let mut params = Map::new();
            params.insert("op".into(), json!("add"));
            params.insert("title".into(), json!(format!("WorkAdd-{i}")));
            b.wait();
            let (out, _) = handle_work_request(&db, &key, &[], &params, 0, &Default::default())
                .expect("work add");
            vec![out["number"].as_i64().expect("number")]
        }));
    }

    for (i, pin_sid) in pin_sids.iter().enumerate() {
        let b = barrier.clone();
        let p = paths.clone();
        let key = target_key.clone();
        let pid = project.clone();
        let sid = pin_sid.clone();
        handles.push(std::thread::spawn(move || {
            let _prev = crate::storage::set_off_worker(true);
            let db = crate::storage::open_gxserver_database(&p).expect("db");
            let threads = vec![json!({
                "projectId": pid,
                "sessionId": sid,
                "title": format!("BoardPin-{i}"),
            })];
            let mut params = Map::new();
            params.insert("op".into(), json!("move"));
            params.insert("threadProjectId".into(), json!(pid));
            params.insert("threadSessionId".into(), json!(sid));
            params.insert("group".into(), json!("next"));
            b.wait();
            handle_board_request(&db, &key, &threads, &params).expect("board move pin");
            Vec::<i64>::new()
        }));
    }

    for i in 0..2 {
        let b = barrier.clone();
        let p = paths.clone();
        let key = target_key.clone();
        handles.push(std::thread::spawn(move || {
            let _prev = crate::storage::set_off_worker(true);
            let db = crate::storage::open_gxserver_database(&p).expect("db");
            let now = now_iso();
            let mut item = WorkItem {
                number: 0,
                title: format!("BriefImport-{i}"),
                status: "later".to_string(),
                created_at: now.clone(),
                updated_at: now,
                ..WorkItem::default()
            };
            b.wait();
            let tx =
                rusqlite::Transaction::new_unchecked(&db, rusqlite::TransactionBehavior::Immediate)
                    .expect("brief immediate tx");
            let num = insert_new_work_item(&tx, &key, &mut item).expect("brief insert");
            tx.commit().expect("brief commit");
            vec![num]
        }));
    }

    {
        let b = barrier.clone();
        let p = paths.clone();
        let src = transfer_src_key.clone();
        let dst = target_key.clone();
        handles.push(std::thread::spawn(move || {
            let _prev = crate::storage::set_off_worker(true);
            let db = crate::storage::open_gxserver_database(&p).expect("db");
            b.wait();
            let out = transfer_items(&db, &src, &dst, &[], true, &now_iso()).expect("transfer");
            out["transferred"]
                .as_array()
                .expect("transferred")
                .iter()
                .filter_map(|row| row["to"].as_str()?.strip_prefix('W')?.parse::<i64>().ok())
                .collect::<Vec<_>>()
        }));
    }

    {
        let b = barrier.clone();
        let p = paths.clone();
        let st = state.clone();
        let src = import_src_key.clone();
        let dst = target_key.clone();
        handles.push(std::thread::spawn(move || {
            let _prev = crate::storage::set_off_worker(true);
            let db = crate::storage::open_gxserver_database(&p).expect("db");
            let repo = DomainRepository::new(&db, st.metadata.server_id.as_str());
            let opts = ImportOptions {
                no_page: true,
                no_note: true,
                ..ImportOptions::default()
            };
            b.wait();
            let (out, _, _) =
                run_coordinator_import(&st, &db, &repo, &src, &dst, &opts).expect("import");
            out["workItems"]
                .as_array()
                .expect("workItems")
                .iter()
                .filter_map(|row| row["to"].as_str()?.strip_prefix('W')?.parse::<i64>().ok())
                .collect::<Vec<_>>()
        }));
    }

    let mut returned_numbers = Vec::new();
    for h in handles {
        returned_numbers.extend(h.join().expect("worker panicked"));
    }

    let db = crate::storage::open_gxserver_database(&paths).expect("verify db");
    let final_items = list_work_items(&db, &target_key).expect("list final");
    // 1 seed + 5 work add + 2 board pins + 2 brief import + 2 transfer + 2 import = 14 items.
    assert_eq!(
        final_items.len(),
        14,
        "expected all 14 work items to survive without overwrites, got: {:?}",
        final_items
            .iter()
            .map(|it| (it.number, &it.title))
            .collect::<Vec<_>>()
    );
    let unique_returned: HashSet<i64> = returned_numbers.iter().copied().collect();
    assert_eq!(
        unique_returned.len(),
        returned_numbers.len(),
        "duplicate W<n> returned to concurrent callers: {returned_numbers:?}"
    );
    let titles: HashSet<&str> = final_items.iter().map(|it| it.title.as_str()).collect();
    for expected in [
        "Seed W1",
        "WorkAdd-0",
        "WorkAdd-1",
        "WorkAdd-2",
        "WorkAdd-3",
        "WorkAdd-4",
        "BoardPin-0",
        "BoardPin-1",
        "BriefImport-0",
        "BriefImport-1",
        "TransferItem-0",
        "TransferItem-1",
        "ImportItem-0",
        "ImportItem-1",
    ] {
        assert!(titles.contains(expected), "lost work item {expected:?}");
    }
    drop(db);

    // 3. Sibling allocators under concurrency: Q<n> (`item ask` + `reserve_tag`), R<n>
    // (`record_user_request`), and global `Gxxxx` session IDs (`create_session`).
    let q_barrier = Arc::new(Barrier::new(6));
    let mut q_handles = Vec::new();
    // Two asks hit the SAME item W1 and two hit W2/W3, racing two `reserve_tag` (`next-tag`) calls.
    for (idx, item_num) in [(0, 1i64), (1, 1i64), (2, 2i64), (3, 3i64)] {
        let b = q_barrier.clone();
        let p = paths.clone();
        let key = target_key.clone();
        q_handles.push(std::thread::spawn(move || {
            let _prev = crate::storage::set_off_worker(true);
            let db = crate::storage::open_gxserver_database(&p).expect("db");
            let mut params = Map::new();
            params.insert("op".into(), json!("ask"));
            params.insert("item".into(), json!(format!("W{item_num}")));
            params.insert("text".into(), json!(format!("Choose path for ask {idx}?")));
            params.insert("answers".into(), json!("Yes,No"));
            params.insert("fromNeedsYou".into(), json!(true));
            b.wait();
            let (out, _) = handle_work_request(&db, &key, &[], &params, 0, &Default::default())
                .expect("item ask");
            out["asks"]
                .as_array()
                .expect("asks")
                .iter()
                .find(|a| a["text"] == format!("Choose path for ask {idx}?"))
                .and_then(|a| a["tag"].as_str())
                .expect("tag")
                .to_string()
        }));
    }
    for _ in 0..2 {
        let b = q_barrier.clone();
        let p = paths.clone();
        let key = target_key.clone();
        q_handles.push(std::thread::spawn(move || {
            let _prev = crate::storage::set_off_worker(true);
            let db = crate::storage::open_gxserver_database(&p).expect("db");
            b.wait();
            let num = crate::session_needs_you::reserve_tag(&db, &key, 0).expect("reserve_tag");
            format!("Q{num}")
        }));
    }
    let q_tags: Vec<String> = q_handles
        .into_iter()
        .map(|h| h.join().expect("q worker panicked"))
        .collect();
    let unique_q: HashSet<&String> = q_tags.iter().collect();
    assert_eq!(
        unique_q.len(),
        6,
        "concurrent item ask + next-tag produced duplicate Q tags: {q_tags:?}"
    );
    let db = crate::storage::open_gxserver_database(&paths).expect("check W1 asks");
    let w1 = list_work_items(&db, &target_key)
        .expect("list")
        .into_iter()
        .find(|it| it.number == 1)
        .expect("W1");
    assert_eq!(
        w1.asks.len(),
        2,
        "both concurrent asks on W1 must survive without overwriting each other"
    );
    drop(db);

    // 4. Concurrent R<n> (`record_user_request`) must never lose requests on PK collision.
    let r_barrier = Arc::new(Barrier::new(6));
    let mut r_handles = Vec::new();
    for i in 0..6 {
        let b = r_barrier.clone();
        let p = paths.clone();
        let key = target_key.clone();
        r_handles.push(std::thread::spawn(move || {
            let _prev = crate::storage::set_off_worker(true);
            let db = crate::storage::open_gxserver_database(&p).expect("db");
            b.wait();
            record_user_request(
                &db,
                &key,
                &format!("Please implement distinct feature request number {i} for the release"),
            )
            .expect("record_user_request")
            .expect("recorded")
            .number
        }));
    }
    let r_nums: Vec<i64> = r_handles
        .into_iter()
        .map(|h| h.join().expect("r worker panicked"))
        .collect();
    let unique_r: HashSet<i64> = r_nums.iter().copied().collect();
    assert_eq!(unique_r.len(), 6, "duplicate R<n> numbers: {r_nums:?}");
    let db = crate::storage::open_gxserver_database(&paths).expect("check R");
    assert_eq!(
        list_user_requests(&db, &target_key).expect("list R").len(),
        6
    );
    drop(db);

    // 5. Concurrent `create_session` across threads must produce globally unique session IDs.
    let s_barrier = Arc::new(Barrier::new(6));
    let mut s_handles = Vec::new();
    for i in 0..6 {
        let b = s_barrier.clone();
        let p = paths.clone();
        let pid = project.clone();
        let srv = state.metadata.server_id.clone();
        s_handles.push(std::thread::spawn(move || {
            let _prev = crate::storage::set_off_worker(true);
            let db = crate::storage::open_gxserver_database(&p).expect("db");
            let repo = DomainRepository::new(&db, srv.as_str());
            let params = json!({
                "agentId": "claude",
                "kind": "agent",
                "projectId": pid,
                "title": format!("ConcurrentSession-{i}"),
            });
            b.wait();
            repo.create_session(params.as_object().expect("obj"), true)
                .expect("create_session")["sessionId"]
                .as_str()
                .expect("sid")
                .to_string()
        }));
    }
    let s_ids: Vec<String> = s_handles
        .into_iter()
        .map(|h| h.join().expect("session worker panicked"))
        .collect();
    let unique_s: HashSet<&String> = s_ids.iter().collect();
    assert_eq!(unique_s.len(), 6, "duplicate session IDs: {s_ids:?}");

    stop_presentation.store(true, Ordering::Relaxed);
    pres_handle.join().expect("presentation writer panicked");
}
