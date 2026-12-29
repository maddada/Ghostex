//! Tests for Coordinator v2 -> v2 handoff (row 18) and complete left-behind reporting (row 15).

use super::*;
use crate::acp::approval::{
    AcpApprovalLevel, SESSION_ACP_APPROVAL_LEVEL_KEPT_KEY, SESSION_ACP_APPROVAL_LEVEL_KEY,
};
use crate::coordinators::{
    archive_work_item, insert_coordinator, list_work_items, next_item_number, now_iso,
    read_coordinator, read_handoff, read_item_outcome, run_coordinator_import,
    session_in_active_handoff, stamp_coordinator, standing_rules, upsert_item_outcome,
    write_coordinator, write_work_item, CoordinatorMemoryNote, CoordinatorVersion, ImportOptions,
    WorkItem, WorkRequest,
};
use crate::security::SessionRole;
use crate::session_needs_you::{NeedsYouItem, NeedsYouRecord};

struct V2HandoffFixture {
    _temp: tempfile::TempDir,
    state: Arc<AppState>,
    project: String,
    source: String,
}

impl V2HandoffFixture {
    fn new(v2_source: bool) -> Self {
        let temp = tempfile::tempdir().expect("tempdir");
        let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
        std::fs::create_dir_all(paths.config_file.parent().expect("config directory"))
            .expect("create config directory");
        let state = test_app_state(paths.clone());
        let db = crate::storage::open_gxserver_database(&paths).expect("db");
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let project = repository
            .create_project(
                json!({ "name": "HandoffV2App", "path": temp.path() })
                    .as_object()
                    .expect("params"),
            )
            .expect("project")["projectId"]
            .as_str()
            .expect("projectId")
            .to_string();
        let source = repository
            .create_session(
                json!({
                    "agentId": "claude",
                    "kind": "agent",
                    "projectId": project,
                    "title": "Main PM",
                })
                .as_object()
                .expect("params"),
                true,
            )
            .expect("session")["sessionId"]
            .as_str()
            .expect("sessionId")
            .to_string();
        insert_coordinator(
            &db,
            &project,
            &source,
            "Lead Ghostex 15.1",
            "Keep tests sealed",
        )
        .expect("insert coordinator");
        if v2_source {
            stamp_coordinator(
                &db,
                &(project.clone(), source.clone()),
                CoordinatorVersion::V2,
            )
            .expect("stamp v2");
        }
        Self {
            _temp: temp,
            state,
            project,
            source,
        }
    }

    fn source_key(&self) -> (String, String) {
        (self.project.clone(), self.source.clone())
    }

    fn add_session(&self, title: &str, v2: bool) -> String {
        let db = crate::storage::open_gxserver_database(&self.state.paths).expect("db");
        let repository = DomainRepository::new(&db, self.state.metadata.server_id.as_str());
        let sid = repository
            .create_session(
                json!({
                    "agentId": "claude",
                    "kind": "agent",
                    "projectId": self.project,
                    "title": title,
                })
                .as_object()
                .expect("params"),
                true,
            )
            .expect("session")["sessionId"]
            .as_str()
            .expect("sessionId")
            .to_string();
        insert_coordinator(&db, &self.project, &sid, "", "").expect("insert coordinator");
        if v2 {
            stamp_coordinator(
                &db,
                &(self.project.clone(), sid.clone()),
                CoordinatorVersion::V2,
            )
            .expect("stamp v2");
        }
        sid
    }

    fn seed_rich_state(&self) {
        let db = crate::storage::open_gxserver_database(&self.state.paths).expect("db");
        let key = self.source_key();
        let now = now_iso();

        // Memory notes: one normal fact + one reminder-style note.
        let mut coord = read_coordinator(&db, &key.0, &key.1)
            .expect("read coord")
            .expect("coord exists");
        coord.memory.push(CoordinatorMemoryNote {
            id: "M1".to_string(),
            text: "Always prefer sealed test servers".to_string(),
            created_at: now.clone(),
            until: None,
            for_release: None,
        });
        coord.memory.push(CoordinatorMemoryNote {
            id: "M2".to_string(),
            text: "Reminder: check 15.1 changelog before ship".to_string(),
            created_at: now.clone(),
            until: None,
            for_release: None,
        });
        write_coordinator(&db, &coord).expect("write coord");

        // Standing rules: one confirmed (`always`), one unconfirmed (`after-merge`).
        let (r1, needs1) = standing_rules::add_standing_rule(
            &db,
            &key,
            standing_rules::RuleTrigger::Always,
            "Keep summaries under 3 sentences",
            true,
        )
        .expect("add confirmed rule");
        assert!(!needs1 && r1.confirmed);
        let (r2, needs2) = standing_rules::add_standing_rule(
            &db,
            &key,
            standing_rules::RuleTrigger::AfterMerge,
            "Run smoke check after merge",
            false,
        )
        .expect("add unconfirmed rule");
        assert!(needs2 && !r2.confirmed);
        standing_rules::attach_confirm_tag(&db, &key, &r2.id, "Q99");

        // Custom Control panel setting.
        let control_key = format!("coordinatorControl/v1/{}/{}", key.0, key.1);
        db.execute(
            "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3)",
            rusqlite::params![
                control_key,
                json!({ "config": { "reminders": false, "autoHeal": false } }).to_string(),
                now
            ],
        )
        .expect("seed control config");

        // Linked user request R1 + open work item W3 (with item outcome), finished W5, archived W8.
        db.execute(
            "INSERT INTO coordinator_user_requests \
             (coordinatorProjectId, coordinatorSessionId, requestNumber, text, createdAt, skippedReason, skippedAt) \
             VALUES (?1, ?2, 1, 'Close all v1 coordinator gaps', ?3, '', NULL)",
            rusqlite::params![key.0, key.1, now],
        )
        .expect("seed request");
        let open_item = WorkItem {
            number: 3,
            title: "Open v2 task".to_string(),
            status: "now".to_string(),
            requests: vec![WorkRequest {
                id: "R1".to_string(),
                text: "Close all v1 coordinator gaps".to_string(),
                at: now.clone(),
            }],
            created_at: now.clone(),
            updated_at: now.clone(),
            ..WorkItem::default()
        };
        write_work_item(&db, &key, &open_item).expect("write open W3");
        upsert_item_outcome(
            &db,
            &key,
            3,
            Some(&now),
            Some("Merged on main"),
            Some("Tests green and verified"),
        );

        let finished_item = WorkItem {
            number: 5,
            title: "Already finished task".to_string(),
            status: "finished".to_string(),
            finished_at: Some(now.clone()),
            created_at: now.clone(),
            updated_at: now.clone(),
            ..WorkItem::default()
        };
        write_work_item(&db, &key, &finished_item).expect("write finished W5");

        let archived_item = WorkItem {
            number: 8,
            title: "Archived old task".to_string(),
            status: "finished".to_string(),
            finished_at: Some(now.clone()),
            created_at: now.clone(),
            updated_at: now.clone(),
            ..WorkItem::default()
        };
        archive_work_item(&db, &key, &archived_item).expect("archive W8");

        // Open standalone ask Q2.
        let mut ny = NeedsYouRecord::default();
        ny.last = 2;
        ny.open.push(NeedsYouItem {
            tag: "Q2".to_string(),
            title: "Approve release notes?".to_string(),
            detail: "Pick one".to_string(),
            command: String::new(),
            answers: vec!["Yes".to_string()],
            recommended: "Yes".to_string(),
            answer_details: Default::default(),
            opens_chat: Vec::new(),
            asked_at: now.clone(),
            notified: false,
            snoozed_until: None,
            kind: String::new(),
            holds: false,
            screen_target: None,
        });
        crate::session_needs_you::write_record(&db, &key.0, &key.1, &ny).expect("write needs-you");

        // Automation reporting explicitly to source session.
        let report_to = json!({
            "kind": "session",
            "projectId": key.0,
            "sessionId": key.1,
            "title": "Main PM",
        })
        .to_string();
        db.execute(
            "INSERT INTO automations \
             (automationId, projectId, agentId, name, prompt, enabled, scheduleJson, executionModeJson, nextRunAt, createdAt, updatedAt, reportToJson) \
             VALUES ('auto-1', ?1, 'claude', 'Nightly check', 'Check main', 1, '{}', '{}', NULL, ?2, ?2, ?3)",
            rusqlite::params![key.0, now, report_to],
        )
        .expect("seed automation");
    }

    async fn call_handoff(&self, token: &str, params: Value) -> (StatusCode, Value) {
        let request = rpc_request(
            "/api/roleHandoff",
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
async fn v2_handoff_moves_everything_except_finished_work_and_keeps_numbers() {
    let fixture = V2HandoffFixture::new(true);
    fixture.seed_rich_state();

    // Source coordinator itself prepares its own fresh v2 successor.
    let source_token = fixture.state.security.session_tokens.mint_session(
        &fixture.project,
        &fixture.source,
        SessionRole::Coordinator,
    );
    let (status, prepared) = fixture
        .call_handoff(
            &source_token,
            json!({
                "op": "prepare",
                "fromProjectId": fixture.project,
                "fromSessionId": fixture.source,
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "prepare failed: {prepared}");
    assert_eq!(prepared["result"]["carryV2State"], true);
    let handoff_id = prepared["result"]["handoffId"]
        .as_str()
        .expect("handoffId")
        .to_string();
    let target_sid = prepared["result"]["target"]["sessionId"]
        .as_str()
        .expect("target sessionId")
        .to_string();
    let target_key = (fixture.project.clone(), target_sid.clone());

    // Transfer carries all v2 state + open work while leaving finished work behind.
    let (status, transferred) = fixture
        .call_handoff(
            &source_token,
            json!({ "op": "transfer", "handoffId": handoff_id, "noPage": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "transfer failed: {transferred}");
    assert_eq!(transferred["result"]["state"], "transferred");
    let imp = &transferred["result"]["import"];
    assert_eq!(imp["v2StateMoved"]["goal"], true);
    assert_eq!(imp["v2StateMoved"]["instructions"], true);
    assert_eq!(imp["v2StateMoved"]["memoryNotes"], 2);
    assert_eq!(imp["v2StateMoved"]["standingRules"], 2);
    assert_eq!(imp["v2StateMoved"]["controlSettings"], true);
    assert_eq!(imp["v2StateMoved"]["itemOutcomes"], 1);
    assert_eq!(imp["v2StateMoved"]["numbersPreserved"], true);
    // Reminder-style memory note stayed a memory note in v2->v2, NOT turned into a Later item.
    assert_eq!(imp["counts"]["reminders"], 0);
    assert_eq!(imp["skippedPolicy"]["finishedWorkLeftBehind"], 2);

    {
        let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
        let dst = read_coordinator(&db, &target_key.0, &target_key.1)
            .expect("read dst")
            .expect("dst coord");
        assert_eq!(dst.goal, "Lead Ghostex 15.1");
        assert_eq!(dst.instructions, "Keep tests sealed");
        assert_eq!(dst.memory.len(), 2);

        // Source remained intact before commit.
        let src = read_coordinator(&db, &fixture.project, &fixture.source)
            .expect("read src")
            .expect("src coord");
        assert_eq!(src.goal, "Lead Ghostex 15.1");
        assert_eq!(src.memory.len(), 2);

        // Standing rules copied; unconfirmed rule stays unconfirmed with cleared confirm_tag.
        let dst_rules = standing_rules::read_standing_rules(&db, &target_key);
        assert_eq!(dst_rules.len(), 2);
        let unconfirmed = dst_rules
            .iter()
            .find(|r| r.when == standing_rules::RuleTrigger::AfterMerge)
            .expect("after-merge rule");
        assert!(
            !unconfirmed.confirmed,
            "unconfirmed rule must stay unconfirmed"
        );
        assert!(unconfirmed.confirm_tag.is_empty());

        // Control panel settings copied.
        let dst_cfg = crate::coordinators::control::config(&db, &target_key).expect("dst cfg");
        assert_eq!(dst_cfg.reminders, Some(false));
        assert_eq!(dst_cfg.auto_heal, Some(false));

        // Open item kept its original number W3, item outcome moved, finished W5 stayed behind.
        let dst_items = list_work_items(&db, &target_key).expect("dst items");
        assert_eq!(dst_items.len(), 1);
        assert_eq!(dst_items[0].number, 3);
        let dst_outcome = read_item_outcome(&db, &target_key, 3);
        assert_eq!(dst_outcome.target, "Merged on main");
        assert_eq!(dst_outcome.done_when, "Tests green and verified");

        // Next number counts above source's archived W8 -> 9.
        assert_eq!(next_item_number(&db, &target_key).expect("next num"), 9);

        // Automation still points to source before commit!
        let before_commit = crate::automations::list_automations_reporting_to_session(
            &db,
            &fixture.project,
            &fixture.source,
        )
        .expect("autos before commit");
        assert_eq!(before_commit.len(), 1);
    }

    // Successor acknowledges and commits; automation moves atomically on commit.
    let target_token = fixture.state.security.session_tokens.mint_session(
        &fixture.project,
        &target_sid,
        SessionRole::Coordinator,
    );
    let (status, acked) = fixture
        .call_handoff(
            &target_token,
            json!({ "op": "ack", "handoffId": handoff_id }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "ack failed: {acked}");

    let (status, committed) = fixture
        .call_handoff(
            &source_token,
            json!({ "op": "commit", "handoffId": handoff_id }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "commit failed: {committed}");
    assert_eq!(committed["result"]["state"], "committed");
    assert_eq!(
        committed["result"]["movedAutomations"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );

    let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
    let on_target = crate::automations::list_automations_reporting_to_session(
        &db,
        &target_key.0,
        &target_key.1,
    )
    .expect("autos on target");
    assert_eq!(on_target.len(), 1);
    assert_eq!(on_target[0].0, "auto-1");
}

#[tokio::test]
async fn coordinator_cannot_prepare_handoff_to_arbitrary_existing_target() {
    let fixture = V2HandoffFixture::new(true);
    let other_v2 = fixture.add_session("Other Coordinator", true);
    let source_token = fixture.state.security.session_tokens.mint_session(
        &fixture.project,
        &fixture.source,
        SessionRole::Coordinator,
    );
    let (status, body) = fixture
        .call_handoff(
            &source_token,
            json!({
                "op": "prepare",
                "fromProjectId": fixture.project,
                "fromSessionId": fixture.source,
                "toProjectId": fixture.project,
                "toSessionId": other_v2,
            }),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "expected 403: {body}");
}

#[tokio::test]
async fn v2_handoff_cancel_after_transfer_restores_everything_atomically() {
    let fixture = V2HandoffFixture::new(true);
    fixture.seed_rich_state();
    let source_token = fixture.state.security.session_tokens.mint_session(
        &fixture.project,
        &fixture.source,
        SessionRole::Coordinator,
    );
    let (status, prepared) = fixture
        .call_handoff(
            &source_token,
            json!({
                "op": "prepare",
                "fromProjectId": fixture.project,
                "fromSessionId": fixture.source,
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "prepare failed: {prepared}");
    let handoff_id = prepared["result"]["handoffId"]
        .as_str()
        .expect("handoffId")
        .to_string();
    let target_sid = prepared["result"]["target"]["sessionId"]
        .as_str()
        .expect("target sessionId")
        .to_string();
    let target_key = (fixture.project.clone(), target_sid);

    let (status, transferred) = fixture
        .call_handoff(
            &source_token,
            json!({ "op": "transfer", "handoffId": handoff_id, "noPage": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "transfer failed: {transferred}");

    let (status, cancelled) = fixture
        .call_handoff(
            &source_token,
            json!({ "op": "cancel", "handoffId": handoff_id }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "cancel failed: {cancelled}");
    assert_eq!(cancelled["result"]["state"], "cancelled");
    assert_eq!(cancelled["result"]["restoredWorkItems"], 1);

    let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
    let src_key = fixture.source_key();
    assert_eq!(
        read_handoff(&db, &handoff_id)
            .expect("read")
            .expect("rec")
            .state,
        "cancelled"
    );
    assert!(session_in_active_handoff(&db, &src_key).is_none());

    // Open work item W3 restored with original number & R1 request; no duplicate Later items.
    let src_open: Vec<_> = list_work_items(&db, &src_key)
        .expect("src items")
        .into_iter()
        .filter(|it| it.dropped_at.is_none() && it.finished_at.is_none() && it.status != "finished")
        .collect();
    assert_eq!(
        src_open.len(),
        1,
        "expected only W3 open on source: {src_open:?}"
    );
    assert_eq!(src_open[0].number, 3);
    assert_eq!(src_open[0].requests.len(), 1);
    assert_eq!(src_open[0].requests[0].id, "R1");

    // Target no longer holds the open item.
    assert!(list_work_items(&db, &target_key)
        .expect("dst items")
        .is_empty());

    // Open ask Q2 is back on source.
    let repo = DomainRepository::new(&db, fixture.state.metadata.server_id.as_str());
    let src_sess = repo
        .get_session(&src_key.0, &src_key.1)
        .expect("sess")
        .expect("exists");
    let src_ny = NeedsYouRecord::of(&src_sess);
    assert!(
        src_ny
            .open
            .iter()
            .any(|item| item.title == "Approve release notes?"),
        "expected Q2 restored on source: {:?}",
        src_ny.open
    );

    // Source goal, instructions, memory, and standing rules stayed completely intact.
    let src_coord = read_coordinator(&db, &src_key.0, &src_key.1)
        .expect("read")
        .expect("coord");
    assert_eq!(src_coord.goal, "Lead Ghostex 15.1");
    assert_eq!(src_coord.memory.len(), 2);
    assert_eq!(standing_rules::read_standing_rules(&db, &src_key).len(), 2);
}

#[tokio::test]
async fn v1_import_reports_all_left_behind_items_in_policy_receipt_and_html() {
    let fixture = V2HandoffFixture::new(false); // v1 source
    fixture.seed_rich_state();
    let dest_v2 = fixture.add_session("Fresh v2", true);
    let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
    let repo = DomainRepository::new(&db, fixture.state.metadata.server_id.as_str());
    let opts = ImportOptions {
        no_page: false,
        no_note: true,
        transfer_pending: true,
        model_fallback: Some(crate::coordinators::ModelFallbackInfo {
            requested_model: Some("legacy-model".into()),
            requested_effort: Some("max".into()),
            dropped_model: Some("legacy-model".into()),
            dropped_effort: Some("max".into()),
        }),
        ..ImportOptions::default()
    };
    let (res, _, _) = run_coordinator_import(
        &fixture.state,
        &db,
        &repo,
        &fixture.source_key(),
        &(fixture.project.clone(), dest_v2),
        &opts,
    )
    .expect("v1 import");

    let sp = &res["skippedPolicy"];
    assert_eq!(sp["goalSkipped"], true);
    assert!(sp["instructionsCharsSkipped"].as_u64().unwrap_or(0) > 0);
    assert_eq!(sp["memoryRulesSkipped"], 1);
    assert_eq!(sp["standingRulesSkipped"], 2);
    assert_eq!(sp["controlSettingsSkipped"], true);
    assert_eq!(sp["itemOutcomesSkipped"], 1);
    assert_eq!(sp["workNumbersReset"], true);
    assert_eq!(sp["finishedWorkLeftBehind"], 2);
    assert_eq!(
        sp["automationsLeftBehind"].as_array().map(Vec::len),
        Some(1)
    );
    let lines: Vec<&str> = sp["lines"]
        .as_array()
        .expect("lines")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let joined = lines.join("\n");
    for expected in [
        "Coordinator goal",
        "Standing instructions",
        "Coordinator standing rules",
        "Control panel settings",
        "Work item targets",
        "Work item numbers start again at W1",
        "Finished work stays in the old chat",
        "Nightly check",
        "legacy-model",
    ] {
        assert!(
            joined.contains(expected),
            "expected `{expected}` in skippedPolicy.lines:\n{joined}"
        );
    }

    // Check receipt.skipped includes structured entries for standing rules, control, automation, etc.
    let skipped = res["receipt"]["skipped"]
        .as_array()
        .expect("receipt.skipped");
    for kind in [
        "standingRule",
        "controlSettings",
        "itemOutcome",
        "workNumbers",
        "finishedWork",
        "automation",
        "modelFallback",
    ] {
        assert!(
            skipped.iter().any(|row| row["kind"].as_str() == Some(kind)),
            "expected kind `{kind}` in receipt.skipped: {skipped:?}"
        );
    }
}

#[tokio::test]
async fn successor_approval_level_carries_stricter_and_never_raises() {
    let fixture = V2HandoffFixture::new(true);
    let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
    let repo = DomainRepository::new(&db, fixture.state.metadata.server_id.as_str());
    let project = repo
        .get_project(&fixture.project)
        .expect("get project")
        .expect("project");

    let mut base_req = Map::new();
    base_req.insert("projectId".into(), json!(fixture.project));
    base_req.insert("title".into(), json!("Successor"));
    base_req.insert("agentId".into(), json!("claude"));
    base_req.insert(
        "coordinator".into(),
        json!({ "goal": "", "instructions": "", "firstRequest": "" }),
    );
    let prepared_req = crate::server::prepare_coordinator_create_params(&base_req).expect("prep");

    // Case 1: Source has FullAccess permissions, default resolves stricter -> never raise permissions.
    let permissive_source = json!({
        "agentId": "claude",
        "runtimeSettings": {
            SESSION_ACP_APPROVAL_LEVEL_KEY: AcpApprovalLevel::FullAccess.as_str(),
            SESSION_ACP_APPROVAL_LEVEL_KEPT_KEY: true,
        }
    });
    let out_no_raise = crate::coordinators::create_successor_session_params(
        &db,
        &project,
        &permissive_source,
        &prepared_req,
    )
    .expect("resolve permissive");
    let default_level = out_no_raise
        .create_params
        .pointer(&format!(
            "/runtimeSettings/{SESSION_ACP_APPROVAL_LEVEL_KEY}"
        ))
        .and_then(Value::as_str)
        .and_then(AcpApprovalLevel::parse)
        .unwrap_or(AcpApprovalLevel::Ask);
    if default_level != AcpApprovalLevel::FullAccess {
        assert!(
            out_no_raise.approval_not_raised.is_some(),
            "must report approvalNotRaised when source ({:?}) exceeds default ({:?})",
            AcpApprovalLevel::FullAccess,
            default_level
        );
    }

    // Case 2: Source has strictest level (Ask) -> carried without raising and without warning.
    let strict_source = json!({
        "agentId": "claude",
        "runtimeSettings": {
            SESSION_ACP_APPROVAL_LEVEL_KEY: AcpApprovalLevel::Ask.as_str(),
            SESSION_ACP_APPROVAL_LEVEL_KEPT_KEY: true,
        }
    });
    let out_strict = crate::coordinators::create_successor_session_params(
        &db,
        &project,
        &strict_source,
        &prepared_req,
    )
    .expect("resolve strict");
    let carried_level = out_strict
        .create_params
        .pointer(&format!(
            "/runtimeSettings/{SESSION_ACP_APPROVAL_LEVEL_KEY}"
        ))
        .and_then(Value::as_str)
        .and_then(AcpApprovalLevel::parse)
        .unwrap_or(AcpApprovalLevel::Ask);
    assert_eq!(carried_level, AcpApprovalLevel::Ask);
    assert!(out_strict.approval_not_raised.is_none());
}
