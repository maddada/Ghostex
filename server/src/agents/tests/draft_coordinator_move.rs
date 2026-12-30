use super::*;
use crate::coordinators::{
    add_standing_rule, attach_confirm_tag, coordinator_release, coordinator_version,
    guide_read_state, hold_done_card, insert_coordinator, is_coordinator_v2, latest_release,
    mark_compaction_needs_summary, promote_session_to_coordinator, read_coordinator,
    read_item_outcomes, read_metadata, read_standing_rules, remove_standing_rule,
    upsert_item_outcome, write_metadata, CoordinatorVersion, HeldDoneCard, RuleTrigger,
};
use crate::domain::DomainRepository;
use crate::zmx::ZmxServerContext;
use serde_json::{json, Map, Value};

fn make_two_projects(
    repository: &DomainRepository<'_>,
    root: &std::path::Path,
) -> (String, String) {
    let make = |name: &str| {
        let dir = root.join(name);
        std::fs::create_dir_all(&dir).expect("project dir");
        repository
            .create_project(
                json!({ "name": name, "path": dir.to_string_lossy() })
                    .as_object()
                    .expect("project params"),
            )
            .expect("create project")["projectId"]
            .as_str()
            .expect("projectId")
            .to_string()
    };
    (make("project-a"), make("project-b"))
}

fn create_claude_draft(repository: &DomainRepository<'_>, project_id: &str) -> String {
    let mut runtime = Map::new();
    runtime.insert("agentName".into(), json!("claude"));
    runtime.insert("titleSource".into(), json!("placeholder"));
    runtime.insert(DRAFT_STATUS_KEY.into(), json!(DRAFT_STATUS_DRAFT));
    let session = repository
        .create_session(
            json!({
                "projectId": project_id,
                "kind": "agent",
                "agentId": "claude",
                "title": "Coordinator",
                "runtimeSettings": runtime,
            })
            .as_object()
            .expect("session params"),
            false,
        )
        .expect("create draft");
    session["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_string()
}

fn zmx_context() -> ZmxServerContext {
    ZmxServerContext {
        auth_token_file: String::new(),
        base_url: "http://127.0.0.1:0".to_string(),
    }
}

#[test]
fn moving_a_v2_coordinator_draft_there_and_back_keeps_v2_and_latest_metadata() {
    let (temp, db) = open_test_database();
    let repository = DomainRepository::new(&db, "S1t");
    let (project_a, project_b) = make_two_projects(&repository, temp.path());
    let sid = create_claude_draft(&repository, &project_a);
    let key_a = (project_a.clone(), sid.clone());
    let key_b = (project_b.clone(), sid.clone());

    let promote = json!({
        "projectId": project_a,
        "sessionId": sid,
        "goal": "Ship 15.1",
        "forDraft": true,
        "control": {
            "goal": "Ship 15.1",
            "config": { "workItems": false, "autoHeal": true }
        }
    });
    promote_session_to_coordinator(&db, "S1t", promote.as_object().expect("promote params"))
        .expect("promote draft to v2 coordinator");
    upsert_item_outcome(
        &db,
        &key_a,
        7,
        Some("2026-12-29T10:00:00Z"),
        Some("ship"),
        Some("tests pass"),
    );
    let (confirmed_rule, _) = add_standing_rule(
        &db,
        &key_a,
        RuleTrigger::Always,
        "Keep database moves atomic",
        true,
    )
    .expect("confirmed standing rule");
    let (pending_rule, needs_confirm) = add_standing_rule(
        &db,
        &key_a,
        RuleTrigger::AfterMerge,
        "Notify channel after merge",
        false,
    )
    .expect("pending standing rule");
    assert!(needs_confirm);
    attach_confirm_tag(&db, &key_a, &pending_rule.id, "Q42");
    hold_done_card(
        &db,
        &key_a,
        HeldDoneCard {
            item: 5,
            headline: "Part done".to_string(),
            note: String::new(),
            thread: "worker".to_string(),
        },
    );
    mark_compaction_needs_summary(&db, &key_a);

    assert!(is_coordinator_v2(&db, &key_a));
    assert_eq!(
        coordinator_release(&db, &key_a),
        latest_release(CoordinatorVersion::V2)
    );

    // Move A -> B.
    let move_to_b = json!({
        "projectId": project_a,
        "sessionId": sid,
        "targetProjectId": project_b,
    });
    move_draft_session(
        &repository,
        &db,
        move_to_b.as_object().expect("move params"),
        &zmx_context(),
    )
    .expect("move coordinator draft A -> B");

    assert!(
        read_coordinator(&db, &project_a, &sid)
            .expect("read old")
            .is_none(),
        "old project should no longer hold the coordinator row"
    );
    assert!(
        read_coordinator(&db, &project_b, &sid)
            .expect("read new")
            .is_some(),
        "target project should hold the moved coordinator row"
    );
    assert!(
        is_coordinator_v2(&db, &key_b),
        "moved v2 coordinator draft must stay v2"
    );
    assert_eq!(
        coordinator_release(&db, &key_b),
        latest_release(CoordinatorVersion::V2),
        "moved v2 coordinator draft must keep its v2 release"
    );
    assert!(
        !is_coordinator_v2(&db, &key_a),
        "old project key must not retain stale v2 rollout state"
    );
    assert_eq!(
        guide_read_state(&db, &repository, &key_b).expect("guide state")["state"],
        json!("unread"),
        "new-coordinator guide marker must follow the moved draft"
    );
    assert_eq!(
        crate::coordinators::control::config(&db, &key_b)
            .expect("control config")
            .work_items,
        Some(false),
        "coordinator control settings must follow the moved draft"
    );
    assert_eq!(
        read_item_outcomes(&db, &key_b)
            .get(&7)
            .map(|m| m.done_when.as_str()),
        Some("tests pass"),
        "item outcome metadata must follow the moved draft"
    );
    let rules_b = read_standing_rules(&db, &key_b);
    assert_eq!(rules_b.len(), 2);
    assert_eq!(
        rules_b
            .iter()
            .find(|r| r.id == pending_rule.id)
            .map(|r| r.confirm_tag.as_str()),
        Some("Q42"),
        "in-place move must keep confirm_tag on pending rules"
    );
    assert_eq!(
        read_metadata(&db, &format!("heldDoneCards:{}:{}", key_b.0, key_b.1)).expect("held cards")
            ["cards"][0]["item"],
        json!(5),
        "held Finished cards must follow the moved draft"
    );
    assert_eq!(
        read_metadata(&db, &format!("coordinatorDrift:{}:{}", key_b.0, key_b.1)).expect("drift")
            ["pendingPostCompactSummary"],
        json!(true),
        "drift record must follow the moved draft"
    );
    assert!(
        read_standing_rules(&db, &key_a).is_empty(),
        "old key must not keep stale standing rules"
    );
    assert!(
        read_item_outcomes(&db, &key_a).is_empty(),
        "old key must not keep stale item outcomes"
    );

    // Edit state in B (change control, delete both rules, add a new outcome), and also plant a
    // stale older release on A (as a pre-fix 15.0.0 move left behind), then move back B -> A.
    write_metadata(
        &db,
        &format!("coordinatorControl/v1/{}/{}", key_b.0, key_b.1),
        &json!({
            "config": { "workItems": true, "autoHeal": false },
            "firstRequest": "",
            "nonce": "updated-in-b",
        }),
    )
    .expect("update control in B");
    remove_standing_rule(&db, &key_b, &confirmed_rule.id, true).expect("delete confirmed rule");
    remove_standing_rule(&db, &key_b, &pending_rule.id, true).expect("delete pending rule");
    assert!(read_standing_rules(&db, &key_b).is_empty());
    upsert_item_outcome(
        &db,
        &key_b,
        9,
        Some("2026-12-29T11:00:00Z"),
        Some("return"),
        Some("kept on move back"),
    );
    let mut stale_rollout = read_metadata(&db, "coordinatorV2Rollout").expect("rollout");
    stale_rollout["releases"][format!("{}:{}", key_a.0, key_a.1)] = json!("2.1");
    write_metadata(&db, "coordinatorV2Rollout", &stale_rollout).expect("plant stale release");

    let move_back_to_a = json!({
        "projectId": project_b,
        "sessionId": sid,
        "targetProjectId": project_a,
    });
    move_draft_session(
        &repository,
        &db,
        move_back_to_a.as_object().expect("move back params"),
        &zmx_context(),
    )
    .expect("move coordinator draft back B -> A");

    assert!(is_coordinator_v2(&db, &key_a));
    assert_eq!(
        coordinator_release(&db, &key_a),
        latest_release(CoordinatorVersion::V2),
        "source release must replace a stale older release left at target"
    );
    let config_a = crate::coordinators::control::config(&db, &key_a).expect("config on A");
    assert_eq!(
        config_a.work_items,
        Some(true),
        "changed control in B must win over old A value"
    );
    assert_eq!(
        config_a.auto_heal,
        Some(false),
        "turned-off control in B must stay off after moving back to A"
    );
    assert!(
        read_standing_rules(&db, &key_a).is_empty(),
        "standing rules deleted in B must not resurrect on move back to A"
    );
    let outcomes_a = read_item_outcomes(&db, &key_a);
    assert_eq!(
        outcomes_a.get(&9).map(|m| m.done_when.as_str()),
        Some("kept on move back"),
        "outcome added in B must survive move back to A"
    );
    assert_eq!(
        read_metadata(&db, &format!("heldDoneCards:{}:{}", key_a.0, key_a.1))
            .expect("held cards back")["cards"][0]["item"],
        json!(5)
    );
    assert!(
        read_metadata(&db, &format!("heldDoneCards:{}:{}", key_b.0, key_b.1))
            .expect("held cards cleared on B")
            .as_object()
            .is_none_or(|m| m.is_empty())
    );
}

#[test]
fn moving_an_existing_v1_coordinator_draft_keeps_it_v1() {
    let (temp, db) = open_test_database();
    let repository = DomainRepository::new(&db, "S1t");
    let (project_a, project_b) = make_two_projects(&repository, temp.path());
    let sid = create_claude_draft(&repository, &project_a);
    let from_key = (project_a.clone(), sid.clone());
    let to_key = (project_b.clone(), sid.clone());

    // Pre-existing v1 coordinator: a row in `coordinators` with no `coordinatorV2Rollout` entry.
    insert_coordinator(&db, &project_a, &sid, "Legacy goal", "").expect("insert v1");
    assert_eq!(coordinator_version(&db, &from_key), CoordinatorVersion::V1);

    let move_params = json!({
        "projectId": project_a,
        "sessionId": sid,
        "targetProjectId": project_b,
    });
    move_draft_session(
        &repository,
        &db,
        move_params.as_object().expect("move params"),
        &zmx_context(),
    )
    .expect("move v1 coordinator draft");

    assert!(read_coordinator(&db, &project_b, &sid)
        .expect("read moved")
        .is_some());
    assert_eq!(
        coordinator_version(&db, &to_key),
        CoordinatorVersion::V1,
        "existing v1 coordinators must stay v1 when moved"
    );
}
