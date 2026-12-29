use super::*;
use crate::coordinators::{
    add_standing_rule, coordinator_release, coordinator_version, guide_read_state,
    insert_coordinator, is_coordinator_v2, latest_release, promote_session_to_coordinator,
    read_coordinator, read_item_outcomes, read_standing_rules, upsert_item_outcome,
    CoordinatorVersion, RuleTrigger,
};
use crate::zmx::ZmxServerContext;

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
fn moving_a_v2_coordinator_draft_keeps_v2_and_coordinator_records() {
    let (temp, db) = open_test_database();
    let repository = DomainRepository::new(&db, "S1t");
    let (project_a, project_b) = make_two_projects(&repository, temp.path());
    let sid = create_claude_draft(&repository, &project_a);
    let from_key = (project_a.clone(), sid.clone());
    let to_key = (project_b.clone(), sid.clone());

    let promote = json!({
        "projectId": project_a,
        "sessionId": sid,
        "goal": "Ship 15.1",
        "forDraft": true,
        "control": {
            "goal": "Ship 15.1",
            "config": { "workItems": false }
        }
    });
    promote_session_to_coordinator(&db, "S1t", promote.as_object().expect("promote params"))
        .expect("promote draft to v2 coordinator");
    upsert_item_outcome(
        &db,
        &from_key,
        7,
        Some("2026-12-29T10:00:00Z"),
        Some("ship"),
        Some("tests pass"),
    );
    add_standing_rule(
        &db,
        &from_key,
        RuleTrigger::Always,
        "Keep database moves atomic",
        true,
    )
    .expect("standing rule");

    assert!(is_coordinator_v2(&db, &from_key));
    assert_eq!(
        coordinator_release(&db, &from_key),
        latest_release(CoordinatorVersion::V2)
    );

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
    .expect("move coordinator draft");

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
        is_coordinator_v2(&db, &to_key),
        "moved v2 coordinator draft must stay v2"
    );
    assert_eq!(
        coordinator_release(&db, &to_key),
        latest_release(CoordinatorVersion::V2),
        "moved v2 coordinator draft must keep its v2 release"
    );
    assert!(
        !is_coordinator_v2(&db, &from_key),
        "old project key must not retain stale v2 rollout state"
    );
    assert_eq!(
        guide_read_state(&db, &repository, &to_key).expect("guide state")["state"],
        json!("unread"),
        "new-coordinator guide marker must follow the moved draft"
    );
    assert_eq!(
        crate::coordinators::control::config(&db, &to_key)
            .expect("control config")
            .work_items,
        Some(false),
        "coordinator control settings must follow the moved draft"
    );
    let outcomes = read_item_outcomes(&db, &to_key);
    assert_eq!(
        outcomes.get(&7).map(|m| m.done_when.as_str()),
        Some("tests pass"),
        "item outcome metadata must follow the moved draft"
    );
    let rules = read_standing_rules(&db, &to_key);
    assert_eq!(rules.len(), 1);
    assert_eq!(rules[0].text, "Keep database moves atomic");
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
