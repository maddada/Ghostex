//! Live pages published by a lead's linked worker or a v2 coordinator's thread must route answers
//! back to the session that made the page, whatever its question tags look like (including word
//! tags such as `tag="speed"` and script-only `ghostex.submit(...)` pages), while pages that ask
//! nothing stay without `replyToSessionRef`.

use super::*;

const WORD_TAG_PAGE: &str = "<!doctype html><title>Tuning</title><gx-questions>\
    <gx-question tag=\"speed\" name=\"speed\" title=\"Pick a preset\">\
    <gx-choice value=\"fast\">Fast</gx-choice>\
    <gx-choice value=\"safe\">Safe</gx-choice>\
    </gx-question></gx-questions>";

const SCRIPT_ONLY_PAGE: &str = "<!doctype html><title>Custom pick</title>\
    <button onclick=\"ghostex.submit({ pick: 'fast' })\">Fast</button>";

const STATUS_ONLY_PAGE: &str = "<!doctype html><title>Status</title><p>Everything is green.</p>";

fn create_chat(repository: &DomainRepository<'_>, project_id: &str, title: &str) -> String {
    repository
        .create_session(
            json!({
                "projectId": project_id,
                "kind": "agent",
                "agentId": "claude",
                "title": title,
                "lifecycleState": "running",
                "runtimeSettings": { "agentName": "claude" },
            })
            .as_object()
            .expect("session params"),
            false,
        )
        .expect("session")["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_string()
}

fn read_page_record(state: &AppState, page_id: &str) -> Value {
    let path = state
        .paths
        .root_dir
        .join("visual-pages")
        .join(format!("{page_id}.json"));
    let text = std::fs::read_to_string(&path).expect("read page record");
    serde_json::from_str(&text).expect("parse page record")
}

async fn publish_for(
    state: &Arc<AppState>,
    title: &str,
    html: &str,
    session_ref: &str,
    awaits_seen: bool,
) -> String {
    let mut params = json!({
        "title": title,
        "html": html,
        "sessionRef": session_ref,
    });
    if awaits_seen {
        params["awaitsSeen"] = json!(true);
    }
    let response = route_http(
        state.clone(),
        rpc_request(
            "/api/publishVisualPage",
            &state.auth_token,
            json!({ "params": params }),
        ),
        format!("publish-{title}"),
    )
    .await;
    assert_eq!(response.response.status(), StatusCode::OK);
    let body = axum::body::to_bytes(response.response.into_body(), usize::MAX)
        .await
        .expect("response body");
    let json: Value = serde_json::from_slice(&body).expect("json body");
    json["result"]["id"]
        .as_str()
        .expect("published page id")
        .to_string()
}

#[tokio::test]
async fn linked_worker_word_tag_and_script_pages_set_reply_to_session_ref() {
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let db = open_gxserver_database(&state.paths).expect("db");
    let server_id = state.metadata.server_id.clone();
    let repository = DomainRepository::new(&db, server_id.as_str());
    let project_id = repository
        .create_project(
            json!({ "name": "LeadApp", "path": temp.path() })
                .as_object()
                .expect("project"),
        )
        .expect("project")["projectId"]
        .as_str()
        .expect("projectId")
        .to_string();
    let lead_id = create_chat(&repository, &project_id, "Lead");
    let worker_id = create_chat(&repository, &project_id, "Worker");
    crate::agents::lead_links::write_lead_link(
        &db,
        &(project_id.clone(), worker_id.clone()),
        &(project_id.clone(), lead_id.clone()),
        true,
    )
    .expect("link worker to lead");

    let lead_ref = crate::ids::create_global_session_ref(&server_id, &project_id, &lead_id);
    let worker_ref = crate::ids::create_global_session_ref(&server_id, &project_id, &worker_id);

    // 1. Word-tagged question page routes back to the linked worker.
    let word_id = publish_for(&state, "Speed pick", WORD_TAG_PAGE, &worker_ref, false).await;
    let word_record = read_page_record(&state, &word_id);
    assert_eq!(word_record["sessionRef"].as_str(), Some(lead_ref.as_str()));
    assert_eq!(
        word_record["replyToSessionRef"].as_str(),
        Some(worker_ref.as_str())
    );
    let target =
        crate::visual_pages::resolve_page_target(&db, &server_id, &word_record).expect("target");
    assert_eq!(target.session_id, worker_id);
    let delivered_to =
        crate::visual_pages::thread_target_session_for_test(&state, &word_record, &lead_ref)
            .await
            .expect("thread target");
    assert_eq!(delivered_to, (project_id.clone(), worker_id.clone()));

    // 2. Script-only page (`ghostex.submit`) routes back to the linked worker.
    let script_id = publish_for(&state, "Script pick", SCRIPT_ONLY_PAGE, &worker_ref, false).await;
    let script_record = read_page_record(&state, &script_id);
    assert_eq!(
        script_record["replyToSessionRef"].as_str(),
        Some(worker_ref.as_str())
    );

    // 3. Page that asks nothing stays without `replyToSessionRef` and keeps lead as target.
    let status_id = publish_for(&state, "Status only", STATUS_ONLY_PAGE, &worker_ref, true).await;
    let status_record = read_page_record(&state, &status_id);
    assert!(
        status_record.get("replyToSessionRef").is_none(),
        "status-only page must stay without replyToSessionRef: {status_record}"
    );
    let status_target =
        crate::visual_pages::resolve_page_target(&db, &server_id, &status_record).expect("target");
    assert_eq!(
        status_target.session_id, lead_id,
        "status-only awaitsSeen page must keep owner routing instead of falling back to fromThread"
    );

    // 4. Legacy already-open page (missing `replyToSessionRef`, only `fromThread`) falls back
    // to `fromThread.globalRef`.
    let mut legacy_record = word_record.clone();
    legacy_record
        .as_object_mut()
        .expect("object")
        .remove("replyToSessionRef");
    let legacy_target = crate::visual_pages::resolve_page_target(&db, &server_id, &legacy_record)
        .expect("legacy target");
    assert_eq!(legacy_target.session_id, worker_id);
    let legacy_delivered_to =
        crate::visual_pages::thread_target_session_for_test(&state, &legacy_record, &lead_ref)
            .await
            .expect("legacy thread target");
    assert_eq!(legacy_delivered_to, (project_id.clone(), worker_id.clone()));
}

#[tokio::test]
async fn v2_coordinator_thread_word_tag_and_script_pages_route_and_classify_as_questions() {
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let db = open_gxserver_database(&state.paths).expect("db");
    let server_id = state.metadata.server_id.clone();
    let repository = DomainRepository::new(&db, server_id.as_str());
    let project_id = repository
        .create_project(
            json!({ "name": "CoordApp", "path": temp.path() })
                .as_object()
                .expect("project"),
        )
        .expect("project")["projectId"]
        .as_str()
        .expect("projectId")
        .to_string();
    let coord_id = create_chat(&repository, &project_id, "Coordinator");
    let thread_id = create_chat(&repository, &project_id, "Thread");
    let coord_key = (project_id.clone(), coord_id.clone());
    let thread_key = (project_id.clone(), thread_id.clone());
    crate::coordinators::insert_coordinator(&db, &project_id, &coord_id, "Ship", "")
        .expect("coordinator");
    crate::coordinators::mark_coordinator_v2(&db, &coord_key).expect("v2");
    crate::coordinators::link_thread(
        &db,
        &project_id,
        &thread_id,
        &project_id,
        &coord_id,
        "Investigate speed",
    )
    .expect("link thread");

    let coord_ref = crate::ids::create_global_session_ref(&server_id, &project_id, &coord_id);
    let thread_ref = crate::ids::create_global_session_ref(&server_id, &project_id, &thread_id);

    // 1. Word-tagged question page sets `replyToSessionRef` and records in `question_pages`.
    let _ = crate::coordinators::take_thread_self_actions(&thread_key);
    let word_id = publish_for(&state, "Speed pick", WORD_TAG_PAGE, &thread_ref, false).await;
    let word_record = read_page_record(&state, &word_id);
    assert_eq!(word_record["sessionRef"].as_str(), Some(coord_ref.as_str()));
    assert_eq!(
        word_record["replyToSessionRef"].as_str(),
        Some(thread_ref.as_str())
    );
    let action = crate::coordinators::take_thread_self_actions(&thread_key).expect("self action");
    assert_eq!(action.question_pages.len(), 1);
    assert!(action.status_pages.is_empty());
    assert!(action.waiting_on_direct_user_input());

    // 2. Script-only page sets `replyToSessionRef` and records in `question_pages`.
    let script_id = publish_for(&state, "Script pick", SCRIPT_ONLY_PAGE, &thread_ref, false).await;
    let script_record = read_page_record(&state, &script_id);
    assert_eq!(
        script_record["replyToSessionRef"].as_str(),
        Some(thread_ref.as_str())
    );
    let action = crate::coordinators::take_thread_self_actions(&thread_key).expect("self action");
    assert_eq!(action.question_pages.len(), 1);
    assert!(action.status_pages.is_empty());

    // 3. Status-only page stays without `replyToSessionRef` and records in `status_pages`.
    let status_id = publish_for(&state, "Status only", STATUS_ONLY_PAGE, &thread_ref, true).await;
    let status_record = read_page_record(&state, &status_id);
    assert!(
        status_record.get("replyToSessionRef").is_none(),
        "status-only page must stay without replyToSessionRef: {status_record}"
    );
    let action = crate::coordinators::take_thread_self_actions(&thread_key).expect("self action");
    assert!(action.question_pages.is_empty());
    assert_eq!(action.status_pages.len(), 1);
}
