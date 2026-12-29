//! Tests for main-coordinator merge-import of another same-project v2 coordinator (row 19, #1604).

use super::*;
use crate::coordinators::{
    insert_coordinator, link_thread, list_threads_for, list_work_items, now_iso, read_coordinator,
    read_item_outcome, set_main_coordinator, stamp_coordinator, standing_rules,
    upsert_item_outcome, write_coordinator, write_work_item, CoordinatorMemoryNote,
    CoordinatorVersion, WorkItem,
};
use crate::ids::create_global_session_ref;
use crate::security::SessionRole;

struct MainMergeFixture {
    _temp: tempfile::TempDir,
    state: Arc<AppState>,
    project: String,
    other_project: String,
    main_coord: String,
    sub_v2: String,
    sub_v1: String,
    other_proj_v2: String,
    worker: String,
    standalone: String,
}

impl MainMergeFixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        std::fs::create_dir_all(paths.config_file.parent().expect("config directory"))
            .expect("create config directory");
        let state = test_app_state(paths.clone());
        let db = crate::storage::open_gxserver_database(&paths).expect("db");
        let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let project = repo
            .create_project(
                json!({ "name": "MainMergeApp", "path": temp.path() })
                    .as_object()
                    .expect("params"),
            )
            .expect("project")["projectId"]
            .as_str()
            .expect("projectId")
            .to_string();
        let other_dir = temp.path().join("other");
        std::fs::create_dir_all(&other_dir).expect("other dir");
        let other_project = repo
            .create_project(
                json!({ "name": "OtherApp", "path": other_dir })
                    .as_object()
                    .expect("params"),
            )
            .expect("other project")["projectId"]
            .as_str()
            .expect("projectId")
            .to_string();

        let mk = |pid: &str, title: &str| {
            repo.create_session(
                json!({
                    "agentId": "claude",
                    "kind": "agent",
                    "projectId": pid,
                    "title": title,
                })
                .as_object()
                .expect("params"),
                true,
            )
            .expect("session")["sessionId"]
                .as_str()
                .expect("sessionId")
                .to_string()
        };

        let main_coord = mk(&project, "Project Lead");
        let sub_v2 = mk(&project, "Release PM");
        let sub_v1 = mk(&project, "Legacy v1 PM");
        let other_proj_v2 = mk(&other_project, "Other Project PM");
        let worker = mk(&project, "Sub Worker");
        let standalone = mk(&project, "Normal Chat");

        insert_coordinator(
            &db,
            &project,
            &main_coord,
            "Main coordinator goal",
            "Main standing instructions",
        )
        .expect("insert main");
        stamp_coordinator(
            &db,
            &(project.clone(), main_coord.clone()),
            CoordinatorVersion::V2,
        )
        .expect("stamp main v2");
        set_main_coordinator(&db, &repo, &(project.clone(), main_coord.clone()))
            .expect("set main coordinator");

        insert_coordinator(
            &db,
            &project,
            &sub_v2,
            "Ship 15.1 release smoothly",
            "Always run sealed smoke check before tagging",
        )
        .expect("insert sub_v2");
        stamp_coordinator(
            &db,
            &(project.clone(), sub_v2.clone()),
            CoordinatorVersion::V2,
        )
        .expect("stamp sub_v2");

        insert_coordinator(
            &db,
            &project,
            &sub_v1,
            "Legacy v1 goal",
            "Legacy v1 instructions",
        )
        .expect("insert sub_v1");

        insert_coordinator(
            &db,
            &other_project,
            &other_proj_v2,
            "Other project goal",
            "Other project instructions",
        )
        .expect("insert other_proj_v2");
        stamp_coordinator(
            &db,
            &(other_project.clone(), other_proj_v2.clone()),
            CoordinatorVersion::V2,
        )
        .expect("stamp other_proj_v2");

        // Link `worker` under `sub_v2`.
        link_thread(
            &db,
            &project,
            &sub_v2,
            &project,
            &worker,
            "Verify release scripts",
        )
        .expect("link worker");

        // Seed Control panel configs, memory notes (including one duplicate), standing rules (one
        // confirmed, one unconfirmed), and open/finished work items on both main and sub_v2.
        let now = now_iso();
        let mut main_rec = read_coordinator(&db, &project, &main_coord)
            .expect("read main")
            .expect("main exists");
        main_rec.memory.push(CoordinatorMemoryNote {
            id: "M1".to_string(),
            text: "Shared fact already known by main".to_string(),
            created_at: now.clone(),
            until: None,
            for_release: None,
        });
        write_coordinator(&db, &main_rec).expect("write main");
        db.execute(
            "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3)",
            rusqlite::params![
                format!("coordinatorControl/v1/{project}/{main_coord}"),
                json!({ "config": { "reminders": true } }).to_string(),
                now
            ],
        )
        .expect("main control");

        let mut sub_rec = read_coordinator(&db, &project, &sub_v2)
            .expect("read sub")
            .expect("sub exists");
        sub_rec.memory.push(CoordinatorMemoryNote {
            id: "M1".to_string(),
            text: "Shared fact already known by main".to_string(),
            created_at: now.clone(),
            until: None,
            for_release: None,
        });
        sub_rec.memory.push(CoordinatorMemoryNote {
            id: "M2".to_string(),
            text: "Release signing runs on Mac14".to_string(),
            created_at: now.clone(),
            until: None,
            for_release: None,
        });
        write_coordinator(&db, &sub_rec).expect("write sub");

        let sub_key = (project.clone(), sub_v2.clone());
        let (r1, needs1) = standing_rules::add_standing_rule(
            &db,
            &sub_key,
            standing_rules::RuleTrigger::Always,
            "Include SHA in release notes",
            true,
        )
        .expect("sub confirmed rule");
        assert!(!needs1 && r1.confirmed);
        let (r2, needs2) = standing_rules::add_standing_rule(
            &db,
            &sub_key,
            standing_rules::RuleTrigger::AfterMerge,
            "Ping QA after merge",
            false,
        )
        .expect("sub unconfirmed rule");
        assert!(needs2 && !r2.confirmed);

        db.execute(
            "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3)",
            rusqlite::params![
                format!("coordinatorControl/v1/{project}/{sub_v2}"),
                json!({ "config": { "reminders": false, "autoHeal": false } }).to_string(),
                now
            ],
        )
        .expect("sub control");

        write_work_item(
            &db,
            &sub_key,
            &WorkItem {
                number: 4,
                title: "Check signing pipeline".to_string(),
                status: "now".to_string(),
                created_at: now.clone(),
                updated_at: now.clone(),
                ..WorkItem::default()
            },
        )
        .expect("sub open item");
        upsert_item_outcome(
            &db,
            &sub_key,
            4,
            Some(&now),
            Some("Release ready"),
            Some("Mac14 signed cleanly"),
        );

        // Seed memory & standing rule on sub_v1 and other_proj_v2 too.
        for (pid, sid) in [(&project, &sub_v1), (&other_project, &other_proj_v2)] {
            let mut rec = read_coordinator(&db, pid, sid)
                .expect("read")
                .expect("exists");
            rec.memory.push(CoordinatorMemoryNote {
                id: "M1".to_string(),
                text: "Secret rule note".to_string(),
                created_at: now.clone(),
                until: None,
                for_release: None,
            });
            write_coordinator(&db, &rec).expect("write");
            let _ = standing_rules::add_standing_rule(
                &db,
                &(pid.clone(), sid.clone()),
                standing_rules::RuleTrigger::Always,
                "Rule that must not merge",
                true,
            )
            .expect("rule");
        }

        Self {
            _temp: temp,
            state,
            project,
            other_project,
            main_coord,
            sub_v2,
            sub_v1,
            other_proj_v2,
            worker,
            standalone,
        }
    }

    async fn call_import(&self, token: &str, params: Value) -> (StatusCode, Value) {
        let request = rpc_request(
            crate::coordinators::IMPORT_COORDINATOR_WORK_ENDPOINT,
            token,
            json!({ "protocolVersion": GXSERVER_PROTOCOL_VERSION, "params": params }),
        );
        let response = handle_http_request(self.state.clone(), request)
            .await
            .expect("response");
        let status = response.status();
        let body = response_json(response).await;
        (status, body)
    }
}

#[tokio::test]
async fn main_v2_coordinator_merges_same_project_v2_with_attribution_and_dedupe() {
    let f = MainMergeFixture::new();
    let main_token = f.state.security.session_tokens.mint_session(
        &f.project,
        &f.main_coord,
        SessionRole::Coordinator,
    );
    let sub_ref =
        create_global_session_ref(f.state.metadata.server_id.as_str(), &f.project, &f.sub_v2);

    let (status, body) = f
        .call_import(
            &main_token,
            json!({
                "projectId": f.project,
                "sessionId": f.main_coord,
                "fromProjectId": f.project,
                "fromSessionId": f.sub_v2,
                "noPage": true,
                "noNote": true,
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "main merge import failed: {body}");
    let res = &body["result"];
    assert_eq!(res["mergedFromV2"]["goalAdded"], true);
    assert_eq!(res["mergedFromV2"]["instructionsAdded"], true);
    assert_eq!(res["mergedFromV2"]["memoryNotesAdded"], 1);
    assert_eq!(res["mergedFromV2"]["standingRulesAdded"], 2);
    assert_eq!(res["mergedFromV2"]["itemOutcomesMoved"], 1);
    // Main kept its own Control panel settings, so source's stay in skippedPolicy.
    assert_eq!(res["skippedPolicy"]["controlSettingsSkipped"], true);

    {
        let db = crate::storage::open_gxserver_database(&f.state.paths).expect("db");
        let main_key = (f.project.clone(), f.main_coord.clone());
        let main_rec = read_coordinator(&db, &main_key.0, &main_key.1)
            .expect("read main")
            .expect("main exists");

        // Main kept its own goal untouched.
        assert_eq!(main_rec.goal, "Main coordinator goal");
        // Source's goal and instructions appended with attribution.
        assert!(
            main_rec.instructions.contains(&format!(
                "[From \"Release PM\" ({sub_ref}) — Goal] Ship 15.1 release smoothly"
            )),
            "expected attributed goal in main instructions: {}",
            main_rec.instructions
        );
        assert!(
            main_rec
                .instructions
                .contains(&format!("[From \"Release PM\" ({sub_ref}) — Instructions]\nAlways run sealed smoke check before tagging")),
            "expected attributed instructions in main instructions: {}",
            main_rec.instructions
        );
        // Duplicate memory note NOT added twice; unique note added with attribution.
        assert_eq!(main_rec.memory.len(), 2, "memory: {:?}", main_rec.memory);
        assert!(
            main_rec.memory.iter().any(|m| {
                m.text == format!("[From \"Release PM\" ({sub_ref})] Release signing runs on Mac14")
            }),
            "expected attributed memory note: {:?}",
            main_rec.memory
        );

        // Standing rules merged with attribution; unconfirmed rule stays unconfirmed.
        let rules = standing_rules::read_standing_rules(&db, &main_key);
        assert_eq!(rules.len(), 2);
        let confirmed_rule = rules
            .iter()
            .find(|r| r.when == standing_rules::RuleTrigger::Always)
            .expect("confirmed rule");
        assert!(confirmed_rule.confirmed);
        assert!(confirmed_rule
            .text
            .starts_with(&format!("[From \"Release PM\" ({sub_ref})] ")));
        let unconfirmed_rule = rules
            .iter()
            .find(|r| r.when == standing_rules::RuleTrigger::AfterMerge)
            .expect("unconfirmed rule");
        assert!(
            !unconfirmed_rule.confirmed,
            "unconfirmed rule must stay unconfirmed"
        );
        assert!(unconfirmed_rule
            .text
            .starts_with(&format!("[From \"Release PM\" ({sub_ref})] ")));

        // Main kept its own Control panel settings.
        let main_cfg = crate::coordinators::control::config(&db, &main_key).expect("main cfg");
        assert_eq!(main_cfg.reminders, Some(true));
        assert_eq!(main_cfg.auto_heal, None);

        // Worker thread and open work item (+ outcome) moved to main.
        let threads = list_threads_for(&db, &main_key.0, &main_key.1).expect("threads");
        assert!(threads.iter().any(|t| t.session_id == f.worker));
        let items = list_work_items(&db, &main_key).expect("items");
        assert_eq!(items.len(), 1);
        let outcome = read_item_outcome(&db, &main_key, items[0].number);
        assert_eq!(outcome.done_when, "Mac14 signed cleanly");
    }

    // Second run is idempotent: zero duplicates added!
    let (status2, body2) = f
        .call_import(
            &main_token,
            json!({
                "projectId": f.project,
                "sessionId": f.main_coord,
                "fromProjectId": f.project,
                "fromSessionId": f.sub_v2,
                "noPage": true,
                "noNote": true,
            }),
        )
        .await;
    assert_eq!(status2, StatusCode::OK, "second import failed: {body2}");
    assert_eq!(body2["result"]["mergedFromV2"]["memoryNotesAdded"], 0);
    assert_eq!(body2["result"]["mergedFromV2"]["standingRulesAdded"], 0);
    let db = crate::storage::open_gxserver_database(&f.state.paths).expect("db");
    let main_rec = read_coordinator(&db, &f.project, &f.main_coord)
        .expect("read")
        .expect("exists");
    assert_eq!(main_rec.memory.len(), 2);
    assert_eq!(
        standing_rules::read_standing_rules(&db, &(f.project.clone(), f.main_coord.clone())).len(),
        2
    );
}

#[tokio::test]
async fn workers_and_non_coordinator_chats_are_refused() {
    let f = MainMergeFixture::new();
    let worker_token =
        f.state
            .security
            .session_tokens
            .mint_session(&f.project, &f.worker, SessionRole::Thread);
    let (st_w, body_w) = f
        .call_import(
            &worker_token,
            json!({
                "projectId": f.project,
                "sessionId": f.main_coord,
                "fromProjectId": f.project,
                "fromSessionId": f.sub_v2,
            }),
        )
        .await;
    assert_eq!(
        st_w,
        StatusCode::FORBIDDEN,
        "worker must be refused: {body_w}"
    );

    let standalone_token =
        f.state
            .security
            .session_tokens
            .mint_session(&f.project, &f.standalone, SessionRole::Agent);
    let (st_s, body_s) = f
        .call_import(
            &standalone_token,
            json!({
                "projectId": f.project,
                "sessionId": f.main_coord,
                "fromProjectId": f.project,
                "fromSessionId": f.sub_v2,
            }),
        )
        .await;
    assert_eq!(
        st_s,
        StatusCode::FORBIDDEN,
        "non-coordinator chat must be refused: {body_s}"
    );
}

#[tokio::test]
async fn non_main_cross_project_and_v1_sources_never_merge_notes_or_rules() {
    let f = MainMergeFixture::new();
    let main_token = f.state.security.session_tokens.mint_session(
        &f.project,
        &f.main_coord,
        SessionRole::Coordinator,
    );

    // 1. Main importing from v1 stays data-only (no goal/instructions/memory/rules merged,
    //    and explicit carryNotes refused for non-owner).
    let (st_v1_notes, _) = f
        .call_import(
            &main_token,
            json!({
                "projectId": f.project,
                "sessionId": f.main_coord,
                "fromProjectId": f.project,
                "fromSessionId": f.sub_v1,
                "carryNotes": [1],
            }),
        )
        .await;
    assert_eq!(st_v1_notes, StatusCode::FORBIDDEN);

    let (st_v1, body_v1) = f
        .call_import(
            &main_token,
            json!({
                "projectId": f.project,
                "sessionId": f.main_coord,
                "fromProjectId": f.project,
                "fromSessionId": f.sub_v1,
                "noPage": true,
                "noNote": true,
            }),
        )
        .await;
    assert_eq!(st_v1, StatusCode::OK, "v1 import failed: {body_v1}");
    assert!(body_v1["result"]["mergedFromV2"].is_null());

    // 2. Main importing from a DIFFERENT project stays data-only and refuses carryNotes.
    let (st_cross_notes, _) = f
        .call_import(
            &main_token,
            json!({
                "projectId": f.project,
                "sessionId": f.main_coord,
                "fromProjectId": f.other_project,
                "fromSessionId": f.other_proj_v2,
                "carryNotes": [1],
            }),
        )
        .await;
    assert_eq!(st_cross_notes, StatusCode::FORBIDDEN);

    // 3. Non-main v2 coordinator importing another v2 coordinator stays data-only and refuses carryNotes.
    let sub_token = f.state.security.session_tokens.mint_session(
        &f.project,
        &f.sub_v2,
        SessionRole::Coordinator,
    );
    let (st_non_main_notes, _) = f
        .call_import(
            &sub_token,
            json!({
                "projectId": f.project,
                "sessionId": f.sub_v2,
                "fromProjectId": f.project,
                "fromSessionId": f.main_coord,
                "carryNotes": [1],
            }),
        )
        .await;
    assert_eq!(st_non_main_notes, StatusCode::FORBIDDEN);

    // Verify main coordinator did not inherit any v1 or other-project rules or notes.
    let db = crate::storage::open_gxserver_database(&f.state.paths).expect("db");
    let main_rec = read_coordinator(&db, &f.project, &f.main_coord)
        .expect("read")
        .expect("exists");
    assert_eq!(main_rec.memory.len(), 1);
    assert!(
        standing_rules::read_standing_rules(&db, &(f.project.clone(), f.main_coord.clone()))
            .is_empty()
    );
}
