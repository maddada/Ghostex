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
        set_main_coordinator(&db, &repo, &(project.clone(), main_coord.clone()), None)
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

        link_thread(
            &db,
            &project,
            &worker,
            &project,
            &sub_v2,
            "Verify release scripts",
        )
        .expect("link worker");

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

    async fn call_board(&self, token: &str, params: Value) -> (StatusCode, Value) {
        let request = rpc_request(
            "/api/coordinatorBoard",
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
async fn owner_merge_import_runs_at_once_with_attribution_dedupe_and_deleted_rule_protection() {
    let f = MainMergeFixture::new();
    let owner_token = f.state.auth_token.clone();
    let sub_ref =
        create_global_session_ref(f.state.metadata.server_id.as_str(), &f.project, &f.sub_v2);

    let (status, body) = f
        .call_import(
            &owner_token,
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
    assert_eq!(status, StatusCode::OK, "owner merge import failed: {body}");
    let res = &body["result"];
    assert_eq!(res["mergedFromV2"]["goalAdded"], true);
    assert_eq!(res["mergedFromV2"]["instructionsAdded"], true);
    assert_eq!(res["mergedFromV2"]["memoryNotesAdded"], 1);
    assert_eq!(res["mergedFromV2"]["standingRulesAdded"], 2);
    assert_eq!(res["mergedFromV2"]["itemOutcomesMoved"], 1);
    assert_eq!(res["skippedPolicy"]["controlSettingsSkipped"], true);

    let merged_confirmed_rule_id: String;
    {
        let db = crate::storage::open_gxserver_database(&f.state.paths).expect("db");
        let main_key = (f.project.clone(), f.main_coord.clone());
        let main_rec = read_coordinator(&db, &main_key.0, &main_key.1)
            .expect("read main")
            .expect("main exists");

        // Main kept its own goal untouched; source's records stay kept intact.
        assert_eq!(main_rec.goal, "Main coordinator goal");
        let sub_rec = read_coordinator(&db, &f.project, &f.sub_v2)
            .expect("read sub")
            .expect("sub exists");
        assert_eq!(sub_rec.goal, "Ship 15.1 release smoothly");
        assert_eq!(sub_rec.memory.len(), 2);

        assert!(
            main_rec.instructions.contains(&format!(
                "[From \"Release PM\" ({sub_ref}) — Goal] Ship 15.1 release smoothly"
            )),
            "expected attributed goal in main instructions: {}",
            main_rec.instructions
        );
        assert!(
            main_rec.instructions.contains(&format!(
                "[From \"Release PM\" ({sub_ref}) — Instructions]\nAlways run sealed smoke check before tagging"
            )),
            "expected attributed instructions in main instructions: {}",
            main_rec.instructions
        );
        assert_eq!(main_rec.memory.len(), 2, "memory: {:?}", main_rec.memory);
        assert!(main_rec.memory.iter().any(|m| {
            m.text == format!("[From \"Release PM\" ({sub_ref})] Release signing runs on Mac14")
        }));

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
        merged_confirmed_rule_id = confirmed_rule.id.clone();

        let unconfirmed_rule = rules
            .iter()
            .find(|r| r.when == standing_rules::RuleTrigger::AfterMerge)
            .expect("unconfirmed rule");
        assert!(
            !unconfirmed_rule.confirmed,
            "unconfirmed rule must stay unconfirmed"
        );

        let main_cfg = crate::coordinators::control::config(&db, &main_key).expect("main cfg");
        assert_eq!(main_cfg.reminders, Some(true));
        assert_eq!(main_cfg.auto_heal, None);

        let threads = list_threads_for(&db, &main_key.0, &main_key.1).expect("threads");
        assert!(threads.iter().any(|t| t.session_id == f.worker));
        let items = list_work_items(&db, &main_key).expect("items");
        assert_eq!(items.len(), 1);
        let outcome = read_item_outcome(&db, &main_key, items[0].number);
        assert_eq!(outcome.done_when, "Mac14 signed cleanly");

        // User deletes the merged confirmed rule from main AND source's instructions change.
        standing_rules::remove_standing_rule(&db, &main_key, &merged_confirmed_rule_id, true)
            .expect("delete merged rule");
        let mut sub_edited = sub_rec;
        sub_edited.instructions = "Updated source instructions after first import".to_string();
        write_coordinator(&db, &sub_edited).expect("update sub instructions");
    }

    // Second import MUST NOT re-add the rule the user deleted from main, and MUST report that
    // source's instructions changed since the earlier import under Left behind!
    let (status2, body2) = f
        .call_import(
            &owner_token,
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
    assert_eq!(
        body2["result"]["mergedFromV2"]["standingRulesAdded"], 0,
        "deleted standing rule must NOT be re-added on second import"
    );
    let skipped = body2["result"]["receipt"]["skipped"]
        .as_array()
        .expect("skipped");
    assert!(
        skipped
            .iter()
            .any(|r| r["reason"].as_str() == Some("sourceInstructionsChangedAfterEarlierImport")),
        "changed source instructions must be reported in receipt.skipped: {skipped:?}"
    );
    let left_lines = body2["result"]["skippedPolicy"]["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .filter_map(Value::as_str)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        left_lines.contains("changed since an earlier import"),
        "changed source instructions must be listed under Left behind:\n{left_lines}"
    );

    let db = crate::storage::open_gxserver_database(&f.state.paths).expect("db");
    let rules_after =
        standing_rules::read_standing_rules(&db, &(f.project.clone(), f.main_coord.clone()));
    assert_eq!(
        rules_after.len(),
        1,
        "only the remaining unconfirmed rule should stay; deleted rule must not return"
    );
}

#[tokio::test]
async fn agent_initiated_merge_posts_confirmation_card_and_moves_nothing_until_owner_clicks_take_over(
) {
    let f = MainMergeFixture::new();
    let main_token = f.state.security.session_tokens.mint_session(
        &f.project,
        &f.main_coord,
        SessionRole::Coordinator,
    );
    let owner_token = f.state.auth_token.clone();

    // 1. Main coordinator (agent) calls import -> posts 1-click confirmation card, moves NOTHING.
    let (status, pending) = f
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
    assert_eq!(status, StatusCode::OK, "agent import failed: {pending}");
    assert_eq!(pending["result"]["pendingApproval"], true);
    let tag = pending["result"]["confirmTag"]
        .as_str()
        .expect("confirmTag")
        .to_string();
    assert!(!tag.is_empty());

    // Verify NOTHING moved before owner approval.
    {
        let db = crate::storage::open_gxserver_database(&f.state.paths).expect("db");
        let main_key = (f.project.clone(), f.main_coord.clone());
        assert!(list_work_items(&db, &main_key).expect("items").is_empty());
        assert!(standing_rules::read_standing_rules(&db, &main_key).is_empty());
        assert_eq!(
            list_threads_for(&db, &f.project, &f.sub_v2)
                .expect("sub threads")
                .len(),
            1
        );
    }

    // 2. Repeating the request reuses the open confirmation card (no duplicate card).
    let (st_dup, dup) = f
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
    assert_eq!(st_dup, StatusCode::OK);
    assert_eq!(dup["result"]["alreadyOpen"], true);
    assert_eq!(dup["result"]["confirmTag"], tag);

    // 3. Agent CANNOT approve its own confirmation card!
    let (st_agent_ans, agent_ans) = f
        .call_board(
            &main_token,
            json!({
                "op": "answer",
                "projectId": f.project,
                "sessionId": f.main_coord,
                "item": tag,
                "answer": "Take over",
            }),
        )
        .await;
    assert_ne!(
        st_agent_ans,
        StatusCode::OK,
        "agent must NOT be allowed to approve its own takeover card: {agent_ans}"
    );
    {
        let db = crate::storage::open_gxserver_database(&f.state.paths).expect("db");
        assert!(
            list_work_items(&db, &(f.project.clone(), f.main_coord.clone()))
                .expect("items")
                .is_empty()
        );
    }

    // 4. Owner clicks "Take over" -> executes merge atomically!
    let (st_owner_ans, owner_ans) = f
        .call_board(
            &owner_token,
            json!({
                "op": "answer",
                "projectId": f.project,
                "sessionId": f.main_coord,
                "item": tag,
                "answer": "Take over",
            }),
        )
        .await;
    assert_eq!(
        st_owner_ans,
        StatusCode::OK,
        "owner Take over failed: {owner_ans}"
    );
    assert_eq!(owner_ans["result"]["coordinatorImportExecuted"], true);
    {
        let db = crate::storage::open_gxserver_database(&f.state.paths).expect("db");
        let main_key = (f.project.clone(), f.main_coord.clone());
        assert_eq!(list_work_items(&db, &main_key).expect("items").len(), 1);
        assert_eq!(standing_rules::read_standing_rules(&db, &main_key).len(), 2);
        assert_eq!(
            list_threads_for(&db, &main_key.0, &main_key.1)
                .expect("threads")
                .len(),
            1
        );
    }
}

#[tokio::test]
async fn confirmed_400_char_rule_is_never_shortened_and_dry_run_respects_limits() {
    let f = MainMergeFixture::new();
    let owner_token = f.state.auth_token.clone();
    let sub_key = (f.project.clone(), f.sub_v2.clone());
    let main_key = (f.project.clone(), f.main_coord.clone());

    // Give source a title containing `"] "` and a newline to verify attribution sanitization.
    {
        let db = crate::storage::open_gxserver_database(&f.state.paths).expect("db");
        let repo = DomainRepository::new(&db, f.state.metadata.server_id.as_str());
        let mut upd = Map::new();
        upd.insert("projectId".into(), json!(f.project));
        upd.insert("sessionId".into(), json!(f.sub_v2));
        upd.insert("title".into(), json!("Release ] PM\nLine2"));
        repo.update_session(&upd).expect("rename sub_v2");

        // Replace sub_v2's rules with:
        // (a) an exact 400-char confirmed rule that CANNOT fit even the short `[From G...] ` prefix
        // (b) a 380-char confirmed rule that fits ONLY with the short `[From G...] ` prefix
        for r in standing_rules::read_standing_rules(&db, &sub_key) {
            standing_rules::remove_standing_rule(&db, &sub_key, &r.id, true).expect("clear");
        }
        let rule_400 = format!("{} except when the user says so", "a".repeat(371));
        assert_eq!(rule_400.chars().count(), 400);
        let (r400, _) = standing_rules::add_standing_rule(
            &db,
            &sub_key,
            standing_rules::RuleTrigger::Always,
            &rule_400,
            true,
        )
        .expect("add 400-char confirmed rule");
        assert!(r400.confirmed);

        let rule_380 = format!("{} keep full ending intact", "b".repeat(356));
        assert_eq!(rule_380.chars().count(), 380);
        standing_rules::add_standing_rule(
            &db,
            &sub_key,
            standing_rules::RuleTrigger::Always,
            &rule_380,
            true,
        )
        .expect("add 380-char confirmed rule");

        // Also seed 14 rules on main (1 slot left before MAX_STANDING_RULES = 15) + 1 more short
        // rule on sub_v2 to verify dry_run accurately predicts 1 added, 1 too-long, 1 capped!
        for i in 0..14 {
            standing_rules::add_standing_rule(
                &db,
                &main_key,
                standing_rules::RuleTrigger::Always,
                &format!("Existing main rule {i}"),
                true,
            )
            .expect("seed main rule");
        }
        standing_rules::add_standing_rule(
            &db,
            &sub_key,
            standing_rules::RuleTrigger::Always,
            "Extra rule past cap",
            true,
        )
        .expect("add capped rule");
    }

    // Dry run must predict exact same counts as the real run (1 added, 1 too long, 1 cap)!
    let (st_dry, dry) = f
        .call_import(
            &owner_token,
            json!({
                "projectId": f.project,
                "sessionId": f.main_coord,
                "fromProjectId": f.project,
                "fromSessionId": f.sub_v2,
                "dryRun": true,
                "noPage": true,
                "noNote": true,
            }),
        )
        .await;
    assert_eq!(st_dry, StatusCode::OK, "dry run failed: {dry}");
    assert_eq!(dry["result"]["mergedFromV2"]["standingRulesAdded"], 1);

    let (st_real, real) = f
        .call_import(
            &owner_token,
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
    assert_eq!(st_real, StatusCode::OK, "real import failed: {real}");
    assert_eq!(real["result"]["mergedFromV2"]["standingRulesAdded"], 1);

    let skipped = real["result"]["receipt"]["skipped"]
        .as_array()
        .expect("skipped");
    assert!(
        skipped
            .iter()
            .any(|r| r["reason"].as_str() == Some("ruleTooLongWithAttribution")),
        "400-char rule must be left behind whole with ruleTooLongWithAttribution: {skipped:?}"
    );
    assert!(
        skipped
            .iter()
            .any(|r| r["reason"].as_str() == Some("standingRulesLimitReached")),
        "rule past MAX_STANDING_RULES must be reported as capped: {skipped:?}"
    );

    let db = crate::storage::open_gxserver_database(&f.state.paths).expect("db");
    let main_rules = standing_rules::read_standing_rules(&db, &main_key);
    assert_eq!(main_rules.len(), standing_rules::MAX_STANDING_RULES);
    assert!(
        main_rules
            .iter()
            .all(|r| !r.text.contains("except when the user says so") && !r.text.ends_with("...")),
        "400-char rule must NEVER be truncated into main"
    );
    let short_prefixed = main_rules
        .iter()
        .find(|r| r.text.contains("keep full ending intact"))
        .expect("380-char rule added whole with short prefix");
    assert!(
        short_prefixed
            .text
            .starts_with(&format!("[From {}] ", f.sub_v2)),
        "expected short prefix: {}",
        short_prefixed.text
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

    // 1. Main importing from v1 stays data-only and refuses carryNotes for non-owner.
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

    // 4. Even main coordinator cannot use carryNotes without owner device (`is main` is not a permission).
    let (st_main_carry, _) = f
        .call_import(
            &main_token,
            json!({
                "projectId": f.project,
                "sessionId": f.main_coord,
                "fromProjectId": f.project,
                "fromSessionId": f.sub_v2,
                "carryNotes": [1],
            }),
        )
        .await;
    assert_eq!(st_main_carry, StatusCode::FORBIDDEN);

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

#[tokio::test]
async fn peer_merge_import_requires_relayed_management_header() {
    let _serial = crate::connected_computers::tests::serial();
    let f = MainMergeFixture::new();
    let peer_server_id = "S9m19";
    let grant_req = rpc_request(
        "/api/issueComputerGrant",
        &f.state.auth_token,
        json!({
            "protocolVersion": GXSERVER_PROTOCOL_VERSION,
            "params": {
                "serverId": peer_server_id,
                "name": "PeerLaptop",
                "agentAccess": true,
                "rotate": true,
            }
        }),
    );
    let grant_resp = handle_http_request(f.state.clone(), grant_req)
        .await
        .expect("grant response");
    assert_eq!(grant_resp.status(), StatusCode::OK);
    let grant_body = response_json(grant_resp).await;
    let peer_token = grant_body["result"]["peerToken"]
        .as_str()
        .expect("peerToken")
        .to_string();

    // 1. Peer WITHOUT RELAYED_MANAGEMENT_HEADER (even with a spoofed body flag!) gets the
    //    confirmation card and moves NOTHING.
    let no_hdr_req = rpc_request(
        crate::coordinators::IMPORT_COORDINATOR_WORK_ENDPOINT,
        &peer_token,
        json!({
            "protocolVersion": GXSERVER_PROTOCOL_VERSION,
            "params": {
                "projectId": f.project,
                "sessionId": f.main_coord,
                "fromProjectId": f.project,
                "fromSessionId": f.sub_v2,
                "_relayedImportOwner": true,
                "noPage": true,
                "noNote": true,
            }
        }),
    );
    let no_hdr_resp = handle_http_request(f.state.clone(), no_hdr_req)
        .await
        .expect("peer without header");
    assert_eq!(no_hdr_resp.status(), StatusCode::OK);
    let no_hdr_body = response_json(no_hdr_resp).await;
    assert_eq!(
        no_hdr_body["result"]["pendingApproval"], true,
        "peer without RELAYED_MANAGEMENT_HEADER must get confirmation card: {no_hdr_body}"
    );
    {
        let db = crate::storage::open_gxserver_database(&f.state.paths).expect("db");
        assert!(
            list_work_items(&db, &(f.project.clone(), f.main_coord.clone()))
                .expect("items")
                .is_empty(),
            "nothing may move for peer without RELAYED_MANAGEMENT_HEADER"
        );
    }

    // 2. Peer WITH owner_issued + RELAYED_MANAGEMENT_HEADER=1 runs the takeover at once.
    let mut with_hdr_req = rpc_request(
        crate::coordinators::IMPORT_COORDINATOR_WORK_ENDPOINT,
        &peer_token,
        json!({
            "protocolVersion": GXSERVER_PROTOCOL_VERSION,
            "params": {
                "projectId": f.project,
                "sessionId": f.main_coord,
                "fromProjectId": f.project,
                "fromSessionId": f.sub_v2,
                "noPage": true,
                "noNote": true,
            }
        }),
    );
    with_hdr_req.headers_mut().insert(
        crate::coordinators::RELAYED_MANAGEMENT_HEADER,
        axum::http::HeaderValue::from_static("1"),
    );
    let with_hdr_resp = handle_http_request(f.state.clone(), with_hdr_req)
        .await
        .expect("peer with header");
    assert_eq!(with_hdr_resp.status(), StatusCode::OK);
    let with_hdr_body = response_json(with_hdr_resp).await;
    assert_eq!(
        with_hdr_body["result"]["mergedFromV2"]["goalAdded"], true,
        "owner-relayed peer with RELAYED_MANAGEMENT_HEADER=1 should execute merge: {with_hdr_body}"
    );
    {
        let db = crate::storage::open_gxserver_database(&f.state.paths).expect("db");
        assert_eq!(
            list_work_items(&db, &(f.project.clone(), f.main_coord.clone()))
                .expect("items")
                .len(),
            1
        );
    }
    crate::connected_computers::revoke_grant(peer_server_id, false, std::time::Duration::ZERO);
}

#[tokio::test]
async fn chat_reply_leaves_pending_takeover_card_open_and_dismiss_undo_restores_it() {
    let f = MainMergeFixture::new();
    let main_token = f.state.security.session_tokens.mint_session(
        &f.project,
        &f.main_coord,
        SessionRole::Coordinator,
    );
    let owner_token = f.state.auth_token.clone();

    let (st, pending) = f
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
    assert_eq!(st, StatusCode::OK, "{pending}");
    let tag = pending["result"]["confirmTag"]
        .as_str()
        .expect("confirmTag")
        .to_string();

    // 1. Typing "answering:Q<n> Take over" in chat MUST leave the card open and move nothing.
    {
        let db = crate::storage::open_gxserver_database(&f.state.paths).expect("db");
        let settled = crate::session_needs_you::settle_chat_answers(
            &f.state,
            &db,
            &f.project,
            &f.main_coord,
            &format!("[answering:{tag}] Take over"),
            0,
        )
        .expect("settle_chat_answers");
        assert!(
            !settled,
            "chat reply must NOT settle a pending takeover confirmation card"
        );
        let repo = DomainRepository::new(&db, f.state.metadata.server_id.as_str());
        let sess = repo
            .get_session(&f.project, &f.main_coord)
            .expect("sess")
            .expect("exists");
        assert!(
            crate::session_needs_you::NeedsYouRecord::of(&sess)
                .open
                .iter()
                .any(|it| it.tag.eq_ignore_ascii_case(&tag)),
            "takeover card must remain open after chat reply"
        );
        assert!(
            list_work_items(&db, &(f.project.clone(), f.main_coord.clone()))
                .expect("items")
                .is_empty()
        );
    }

    // 2. Agent CANNOT clear the card with `needs-you done` / `drop`.
    for op in ["done", "drop"] {
        let req = rpc_request(
            "/api/sessionNeedsYou",
            &main_token,
            json!({
                "protocolVersion": GXSERVER_PROTOCOL_VERSION,
                "params": {
                    "op": op,
                    "projectId": f.project,
                    "sessionId": f.main_coord,
                    "tag": tag,
                }
            }),
        );
        let resp = handle_http_request(f.state.clone(), req)
            .await
            .expect("needs-you response");
        assert_ne!(
            resp.status(),
            StatusCode::OK,
            "agent must not be able to {op} pending takeover card"
        );
    }

    // 3. Owner Dismiss -> Undo restores both the card AND its pending entry, so Take over works!
    let (st_dismiss, _) = f
        .call_board(
            &owner_token,
            json!({
                "op": "cancel",
                "projectId": f.project,
                "sessionId": f.main_coord,
                "item": tag,
            }),
        )
        .await;
    assert_eq!(st_dismiss, StatusCode::OK);

    let (st_undo, _) = f
        .call_board(
            &owner_token,
            json!({
                "op": "restore",
                "projectId": f.project,
                "sessionId": f.main_coord,
                "item": tag,
            }),
        )
        .await;
    assert_eq!(st_undo, StatusCode::OK);

    let (st_take, take_body) = f
        .call_board(
            &owner_token,
            json!({
                "op": "answer",
                "projectId": f.project,
                "sessionId": f.main_coord,
                "item": tag,
                "answer": "Take over",
            }),
        )
        .await;
    assert_eq!(st_take, StatusCode::OK, "{take_body}");
    assert_eq!(take_body["result"]["coordinatorImportExecuted"], true);
    let db = crate::storage::open_gxserver_database(&f.state.paths).expect("db");
    assert_eq!(
        list_work_items(&db, &(f.project.clone(), f.main_coord.clone()))
            .expect("items")
            .len(),
        1
    );
}

#[tokio::test]
async fn distinct_user_from_notes_are_not_conflated_by_deduplication() {
    let f = MainMergeFixture::new();
    let owner_token = f.state.auth_token.clone();
    let now = now_iso();
    {
        let db = crate::storage::open_gxserver_database(&f.state.paths).expect("db");
        let mut main_rec = read_coordinator(&db, &f.project, &f.main_coord)
            .expect("read")
            .expect("exists");
        main_rec.memory.push(CoordinatorMemoryNote {
            id: "M9".to_string(),
            text: "[From Bob] call back".to_string(),
            created_at: now.clone(),
            until: None,
            for_release: None,
        });
        write_coordinator(&db, &main_rec).expect("write main");

        let mut sub_rec = read_coordinator(&db, &f.project, &f.sub_v2)
            .expect("read")
            .expect("exists");
        sub_rec.memory.push(CoordinatorMemoryNote {
            id: "M9".to_string(),
            text: "[From Ann] call back".to_string(),
            created_at: now,
            until: None,
            for_release: None,
        });
        write_coordinator(&db, &sub_rec).expect("write sub");
    }

    let (st, body) = f
        .call_import(
            &owner_token,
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
    assert_eq!(st, StatusCode::OK, "{body}");
    let db = crate::storage::open_gxserver_database(&f.state.paths).expect("db");
    let main_rec = read_coordinator(&db, &f.project, &f.main_coord)
        .expect("read")
        .expect("exists");
    assert!(
        main_rec
            .memory
            .iter()
            .any(|m| m.text.contains("[From Bob] call back")),
        "Bob note must remain"
    );
    assert!(
        main_rec
            .memory
            .iter()
            .any(|m| m.text.contains("[From Ann] call back")),
        "Ann note must NOT be conflated with Bob note: {:?}",
        main_rec.memory
    );
}
