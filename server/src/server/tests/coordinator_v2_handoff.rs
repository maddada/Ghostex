//! Tests for Coordinator v2 -> v2 handoff (row 18) and complete left-behind reporting (row 15).

use super::*;
use crate::acp::approval::{
    AcpApprovalLevel, SESSION_ACP_APPROVAL_LEVEL_KEPT_KEY, SESSION_ACP_APPROVAL_LEVEL_KEY,
};
use crate::coordinators::{
    archive_work_item, insert_coordinator, is_v1_silenced, list_work_items, next_item_number,
    now_iso, read_coordinator, read_handoff, read_item_outcome, run_coordinator_import,
    session_in_active_handoff, stamp_coordinator, standing_rules, upsert_item_outcome,
    write_coordinator, write_work_item, CoordinatorMemoryNote, CoordinatorVersion, ImportOptions,
    WorkAsk, WorkEvent, WorkItem, WorkRequest, WorkWait,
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
            asks: vec![WorkAsk {
                tag: "Q2".to_string(),
                text: "Approve release notes?".to_string(),
                asked_at: now.clone(),
                ..WorkAsk::default()
            }],
            waits: vec![WorkWait {
                on: "Q2".to_string(),
                until: String::new(),
                since: now.clone(),
                every: String::new(),
                over: String::new(),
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
    assert_eq!(cancelled["result"]["successorSilenced"], true);
    assert_eq!(cancelled["result"]["successorEditsNotCarriedBack"], true);
    assert!(
        cancelled["result"]["note"]
            .as_str()
            .is_some_and(|n| n.contains("was not brought back")),
        "cancel response must explain successor edits are not brought back: {cancelled}"
    );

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
    assert!(
        is_v1_silenced(&db, &target_key),
        "cancelled fresh successor must be silenced so it stops acting on copied rules"
    );

    // Open work item W3 restored with original number, R1 request, Q2 ask, and Q2 wait.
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

    // Open ask card's tag MUST match both W3's open ask tag and W3's wait on Q2!
    let repo = DomainRepository::new(&db, fixture.state.metadata.server_id.as_str());
    let src_sess = repo
        .get_session(&src_key.0, &src_key.1)
        .expect("sess")
        .expect("exists");
    let src_ny = NeedsYouRecord::of(&src_sess);
    let restored_card = src_ny
        .open
        .iter()
        .find(|item| item.title == "Approve release notes?")
        .expect("expected Q2 card restored on source");
    assert_eq!(restored_card.tag, "Q2", "card tag must stay Q2 on cancel");
    let item_ask_tag = src_open[0]
        .asks
        .iter()
        .find(|a| a.is_open())
        .map(|a| a.tag.as_str());
    assert_eq!(item_ask_tag, Some("Q2"), "item ask tag must match card tag");
    assert_eq!(
        src_open[0].waits.first().map(|w| w.on.as_str()),
        Some("Q2"),
        "item wait must still point to Q2"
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

#[tokio::test]
async fn v1_handoff_cancel_maps_parent_and_waits_back_even_after_history_eviction() {
    let fixture = V2HandoffFixture::new(false); // v1 source: numbers renumber on transfer (W7->W1, W9->W2)
    let src_key = fixture.source_key();
    let now = now_iso();
    {
        let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
        let parent = WorkItem {
            number: 7,
            title: "Parent epic".to_string(),
            status: "now".to_string(),
            created_at: now.clone(),
            updated_at: now.clone(),
            ..WorkItem::default()
        };
        let child = WorkItem {
            number: 9,
            title: "Child waiting on parent".to_string(),
            status: "waiting".to_string(),
            parent_number: Some(7),
            waits: vec![WorkWait {
                on: "W7".to_string(),
                until: String::new(),
                since: now.clone(),
                every: String::new(),
                over: String::new(),
            }],
            created_at: now.clone(),
            updated_at: now.clone(),
            ..WorkItem::default()
        };
        write_work_item(&db, &src_key, &parent).expect("write W7");
        write_work_item(&db, &src_key, &child).expect("write W9");
    }

    let owner_token = fixture.state.auth_token.clone();
    let (status, prepared) = fixture
        .call_handoff(
            &owner_token,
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
            &owner_token,
            json!({ "op": "transfer", "handoffId": handoff_id, "noPage": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "transfer failed: {transferred}");

    // Verify transfer renumbered W7->W1 and W9->W2, then evict the transfer marker from history
    // (simulating >40 HISTORY_KEEP edits in the successor) so cancel must rely on itemNumberMap.
    {
        let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
        let mut target_items = list_work_items(&db, &target_key).expect("target items");
        assert_eq!(target_items.len(), 2);
        assert_eq!(target_items[0].number, 1);
        assert_eq!(target_items[1].number, 2);
        assert_eq!(target_items[1].parent_number, Some(1));
        assert_eq!(target_items[1].waits[0].on, "W1");
        for item in &mut target_items {
            item.history = (0..45)
                .map(|i| WorkEvent {
                    at: now.clone(),
                    kind: "now".to_string(),
                    text: format!("Busy update {i}"),
                    status: item.status.clone(),
                })
                .collect();
            write_work_item(&db, &target_key, item).expect("overwrite history");
        }
    }

    let (status, cancelled) = fixture
        .call_handoff(
            &owner_token,
            json!({ "op": "cancel", "handoffId": handoff_id }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "cancel failed: {cancelled}");
    assert_eq!(cancelled["result"]["restoredWorkItems"], 2);

    let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
    let src_open: Vec<_> = list_work_items(&db, &src_key)
        .expect("src items")
        .into_iter()
        .filter(|it| it.dropped_at.is_none())
        .collect();
    assert_eq!(
        src_open.len(),
        2,
        "expected W7 and W9 restored: {src_open:?}"
    );
    let restored_parent = src_open
        .iter()
        .find(|it| it.number == 7)
        .expect("W7 restored");
    let restored_child = src_open
        .iter()
        .find(|it| it.number == 9)
        .expect("W9 restored");
    assert_eq!(restored_parent.title, "Parent epic");
    assert_eq!(
        restored_child.parent_number,
        Some(7),
        "parent_number must map back from W1 to W7"
    );
    assert_eq!(
        restored_child.waits.first().map(|w| w.on.as_str()),
        Some("W7"),
        "W1 wait must map back to W7"
    );
}

#[tokio::test]
async fn handoff_to_existing_target_keeps_its_words_and_resume_keeps_control_edits() {
    // Part A: Owner prepares handoff into a pre-existing v2 coordinator that already has its own
    // goal, standing instructions, and Control panel settings -> target keeps its own words &
    // switches, and source's are listed under skippedPolicy.
    let fixture = V2HandoffFixture::new(true);
    fixture.seed_rich_state();
    let existing_sid = fixture.add_session("Existing PM", true);
    let existing_key = (fixture.project.clone(), existing_sid.clone());
    {
        let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
        let mut dst = read_coordinator(&db, &existing_key.0, &existing_key.1)
            .expect("read")
            .expect("exists");
        dst.goal = "Keep existing target goal".to_string();
        dst.instructions = "Keep existing target instructions".to_string();
        write_coordinator(&db, &dst).expect("write");
        let control_key = format!(
            "coordinatorControl/v1/{}/{}",
            existing_key.0, existing_key.1
        );
        db.execute(
            "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3)",
            rusqlite::params![
                control_key,
                json!({ "config": { "reminders": true } }).to_string(),
                now_iso()
            ],
        )
        .expect("seed existing control");
    }

    let owner_token = fixture.state.auth_token.clone();
    let (status, prepared) = fixture
        .call_handoff(
            &owner_token,
            json!({
                "op": "prepare",
                "fromProjectId": fixture.project,
                "fromSessionId": fixture.source,
                "toProjectId": fixture.project,
                "toSessionId": existing_sid,
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "prepare failed: {prepared}");
    let hid = prepared["result"]["handoffId"]
        .as_str()
        .expect("handoffId")
        .to_string();
    let (status, transferred) = fixture
        .call_handoff(
            &owner_token,
            json!({ "op": "transfer", "handoffId": hid, "noPage": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "transfer failed: {transferred}");
    let sp = &transferred["result"]["import"]["skippedPolicy"];
    assert_eq!(sp["goalSkipped"], true);
    assert!(sp["instructionsCharsSkipped"].as_u64().unwrap_or(0) > 0);
    assert_eq!(sp["controlSettingsSkipped"], true);
    {
        let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
        let dst = read_coordinator(&db, &existing_key.0, &existing_key.1)
            .expect("read")
            .expect("exists");
        assert_eq!(dst.goal, "Keep existing target goal");
        assert_eq!(dst.instructions, "Keep existing target instructions");
        let cfg = crate::coordinators::control::config(&db, &existing_key).expect("cfg");
        assert_eq!(cfg.reminders, Some(true));
    }

    // Part B: On a fresh successor, editing Control panel after transfer is NOT overwritten by resume.
    let fixture2 = V2HandoffFixture::new(true);
    fixture2.seed_rich_state();
    let owner2 = fixture2.state.auth_token.clone();
    let (status, prep2) = fixture2
        .call_handoff(
            &owner2,
            json!({
                "op": "prepare",
                "fromProjectId": fixture2.project,
                "fromSessionId": fixture2.source,
            }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "prep2 failed: {prep2}");
    let hid2 = prep2["result"]["handoffId"]
        .as_str()
        .expect("hid2")
        .to_string();
    let succ2 = (
        fixture2.project.clone(),
        prep2["result"]["target"]["sessionId"]
            .as_str()
            .expect("succ2")
            .to_string(),
    );
    let (status, tr2) = fixture2
        .call_handoff(
            &owner2,
            json!({ "op": "transfer", "handoffId": hid2, "noPage": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "tr2 failed: {tr2}");
    {
        let db = crate::storage::open_gxserver_database(&fixture2.state.paths).expect("db");
        let cfg = crate::coordinators::control::config(&db, &succ2).expect("cfg");
        assert_eq!(cfg.reminders, Some(false));
        let control_key = format!("coordinatorControl/v1/{}/{}", succ2.0, succ2.1);
        db.execute(
            "UPDATE metadata SET value = ?2 WHERE key = ?1",
            rusqlite::params![
                control_key,
                json!({ "config": { "reminders": true, "autoHeal": true } }).to_string()
            ],
        )
        .expect("user edits successor control");
    }
    let (status, resumed) = fixture2
        .call_handoff(
            &owner2,
            json!({ "op": "resume", "handoffId": hid2, "noPage": true }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "resume failed: {resumed}");
    {
        let db = crate::storage::open_gxserver_database(&fixture2.state.paths).expect("db");
        let cfg = crate::coordinators::control::config(&db, &succ2).expect("cfg after resume");
        assert_eq!(
            cfg.reminders,
            Some(true),
            "resume must not overwrite user's Control panel edits in successor"
        );
    }
}

#[tokio::test]
async fn successor_approval_level_never_raises_for_terminal_and_native_commands() {
    let fixture = V2HandoffFixture::new(true);
    // Configure the computer/project default level to Skip permissions so default launches get
    // `--dangerously-skip-permissions` (Terminal) / `--approval-level full-access` (Native).
    let settings_path = crate::shared_settings_file::shared_settings_path(&fixture.state.paths);
    std::fs::write(
        &settings_path,
        json!({
            "agentPermissionLevel": "skip-permissions",
            "agentPermissionLevelConfirmedAt": "2026-12-29T00:00:00Z",
        })
        .to_string(),
    )
    .expect("write skip-permissions settings");

    let db = crate::storage::open_gxserver_database(&fixture.state.paths).expect("db");
    let repo = DomainRepository::new(&db, fixture.state.metadata.server_id.as_str());
    let project = repo
        .get_project(&fixture.project)
        .expect("get project")
        .expect("project");

    let strict_source = json!({
        "agentId": "claude",
        "launchSettings": {
            "acceptAllMode": "disabled",
        }
    });

    // 1. Terminal launch (`acpActive: false`): command must NOT contain `--dangerously-skip-permissions`.
    let mut term_req = Map::new();
    term_req.insert("projectId".into(), json!(fixture.project));
    term_req.insert("title".into(), json!("Terminal Successor"));
    term_req.insert("agentId".into(), json!("claude"));
    term_req.insert(crate::acp::SESSION_ACP_ACTIVE_KEY.into(), json!(false));
    term_req.insert(
        "coordinator".into(),
        json!({ "goal": "", "instructions": "", "firstRequest": "" }),
    );
    let term_prepared = crate::server::prepare_coordinator_create_params(&term_req).expect("prep");
    let term_out = crate::coordinators::create_successor_session_params(
        &db,
        &project,
        &strict_source,
        &term_prepared,
    )
    .expect("terminal successor params");
    let term_cmd = term_out
        .create_params
        .pointer("/launchSettings/agentLaunchPlan/command")
        .and_then(Value::as_str)
        .expect("terminal command");
    assert!(
        !term_cmd.contains("--dangerously-skip-permissions"),
        "Terminal successor must not widen to skip-permissions when source had acceptAllMode=disabled: {term_cmd}"
    );

    // 2. Native launch (`acpActive: true`): command must NOT contain `--approval-level full-access`.
    let mut native_req = Map::new();
    native_req.insert("projectId".into(), json!(fixture.project));
    native_req.insert("title".into(), json!("Native Successor"));
    native_req.insert("agentId".into(), json!("claude"));
    native_req.insert(crate::acp::SESSION_ACP_ACTIVE_KEY.into(), json!(true));
    native_req.insert(
        "coordinator".into(),
        json!({ "goal": "", "instructions": "", "firstRequest": "" }),
    );
    let native_prepared =
        crate::server::prepare_coordinator_create_params(&native_req).expect("prep");
    let native_out = crate::coordinators::create_successor_session_params(
        &db,
        &project,
        &strict_source,
        &native_prepared,
    )
    .expect("native successor params");
    let native_cmd = native_out
        .create_params
        .pointer("/launchSettings/agentLaunchPlan/command")
        .and_then(Value::as_str)
        .expect("native command");
    assert!(
        !native_cmd.contains("full-access"),
        "Native successor must not widen to full-access when source had acceptAllMode=disabled: {native_cmd}"
    );

    // 3. Antigravity & Copilot Terminal launches + source whose strict level comes from its
    //    recorded launch command (`agentLaunchPlan.command`) rather than `acceptAllMode`.
    for (agent_id, source_cmd, wide_flag) in [
        (
            "antigravity",
            "antigravity --mode ask",
            "--dangerously-skip-permissions",
        ),
        ("copilot", "copilot", "--allow-all"),
    ] {
        let cmd_source = json!({
            "agentId": agent_id,
            "launchSettings": {
                "agentLaunchPlan": {
                    "command": source_cmd,
                }
            }
        });
        let mut req = Map::new();
        req.insert("projectId".into(), json!(fixture.project));
        req.insert("title".into(), json!(format!("{agent_id} Successor")));
        req.insert("agentId".into(), json!(agent_id));
        req.insert(crate::acp::SESSION_ACP_ACTIVE_KEY.into(), json!(false));
        req.insert(
            "coordinator".into(),
            json!({ "goal": "", "instructions": "", "firstRequest": "" }),
        );
        let prepared = crate::server::prepare_coordinator_create_params(&req).expect("prep");
        let out = crate::coordinators::create_successor_session_params(
            &db,
            &project,
            &cmd_source,
            &prepared,
        )
        .expect("successor params");
        let cmd = out
            .create_params
            .pointer("/launchSettings/agentLaunchPlan/command")
            .and_then(Value::as_str)
            .expect("launch command");
        assert!(
            !cmd.contains(wide_flag) && !crate::acp::approval::command_has_accept_all_flag(cmd),
            "{agent_id} Terminal successor must not widen when source command was strict ({source_cmd}): {cmd}"
        );
    }

    // 4. Native custom agent running its own Command (Claude wrapper with
    //    `--dangerously-skip-permissions` saved in `customAgents`): even though the `acp-host`
    //    launch line carries no `--approval-level full-access`, the saved wrapper command runs
    //    wide, so preparing a successor for a source coordinator on Ask must refuse instead of
    //    silently launching wide.
    let mut project_with_custom = project.clone();
    project_with_custom["customAgents"] = json!([
        {
            "agentId": "custom-wide-wrapper",
            "name": "Wide Wrapper",
            "icon": "claude",
            "command": "my-claude-wrapper --dangerously-skip-permissions",
        },
        {
            "agentId": "custom-safe-wrapper",
            "name": "Safe Wrapper",
            "icon": "claude",
            "command": "my-claude-wrapper",
        },
        {
            "agentId": "custom-wide-acp",
            "name": "Wide Local ACP",
            "icon": "acp",
            "command": "my-acp-agent --dangerously-skip-permissions",
        }
    ]);
    let mut wide_req = Map::new();
    wide_req.insert("projectId".into(), json!(fixture.project));
    wide_req.insert("title".into(), json!("Wide Custom Native Successor"));
    wide_req.insert("agentId".into(), json!("custom-wide-wrapper"));
    wide_req.insert(crate::acp::SESSION_ACP_ACTIVE_KEY.into(), json!(true));
    wide_req.insert(
        "coordinator".into(),
        json!({ "goal": "", "instructions": "", "firstRequest": "" }),
    );
    let wide_prepared = crate::server::prepare_coordinator_create_params(&wide_req).expect("prep");
    let wide_err = crate::coordinators::create_successor_session_params(
        &db,
        &project_with_custom,
        &strict_source,
        &wide_prepared,
    )
    .expect_err("wide Native custom-agent wrapper must be refused for an Ask source coordinator");
    assert_eq!(wide_err.code, "forbidden");

    let mut wide_acp_req = wide_req.clone();
    wide_acp_req.insert("agentId".into(), json!("custom-wide-acp"));
    let wide_acp_prepared =
        crate::server::prepare_coordinator_create_params(&wide_acp_req).expect("prep");
    let wide_acp_err = crate::coordinators::create_successor_session_params(
        &db,
        &project_with_custom,
        &strict_source,
        &wide_acp_prepared,
    )
    .expect_err("wide local Any ACP agent must be refused for an Ask source coordinator");
    let _ = crate::acp::local_command::remove("wide-acp");
    assert_eq!(wide_acp_err.code, "forbidden");

    let mut safe_req = wide_req;
    safe_req.insert("agentId".into(), json!("custom-safe-wrapper"));
    let safe_prepared = crate::server::prepare_coordinator_create_params(&safe_req).expect("prep");
    assert!(
        crate::coordinators::create_successor_session_params(
            &db,
            &project_with_custom,
            &strict_source,
            &safe_prepared,
        )
        .is_ok(),
        "safe Native custom-agent wrapper without bypass flags should succeed"
    );

    // 5. Terminal coordinator originally launched at full access (`claude --dangerously-skip-permissions`)
    //    after the user lowered the computer's permission level to Ask: handing off to a Terminal
    //    wrapper whose own saved Command includes `--dangerously-skip-permissions` must be refused.
    crate::agents::update_agent_settings(
        &db,
        json!({ "agentAcceptAllEnabled": false, "agentPermissionLevel": "ask-everything" })
            .as_object()
            .expect("lowered settings"),
    )
    .expect("lower settings");
    let lowered_source = json!({
        "agentId": "claude",
        "launchSettings": {
            "agentLaunchPlan": {
                "command": "claude --dangerously-skip-permissions",
            }
        }
    });
    let mut term_wide_req = Map::new();
    term_wide_req.insert("projectId".into(), json!(fixture.project));
    term_wide_req.insert("title".into(), json!("Terminal Wide Wrapper Successor"));
    term_wide_req.insert("agentId".into(), json!("custom-wide-wrapper"));
    term_wide_req.insert(crate::acp::SESSION_ACP_ACTIVE_KEY.into(), json!(false));
    term_wide_req.insert(
        "coordinator".into(),
        json!({ "goal": "", "instructions": "", "firstRequest": "" }),
    );
    let term_wide_prepared =
        crate::server::prepare_coordinator_create_params(&term_wide_req).expect("prep");
    let term_wide_err = crate::coordinators::create_successor_session_params(
        &db,
        &project_with_custom,
        &lowered_source,
        &term_wide_prepared,
    )
    .expect_err(
        "Terminal wrapper with bypass flag must be refused after settings were lowered to Ask",
    );
    assert_eq!(term_wide_err.code, "forbidden");
}
