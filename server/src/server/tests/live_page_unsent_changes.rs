//! Issue #3505: unsent "Ask for changes" words recovered from an Undo (including from an earlier
//! version onto its replacement, or merged from both versions) must stay until the reader sends
//! or explicitly discards them, even when another already-open tab or device tries to send
//! regular answers, and a shared page visitor's answers stay isolated.

use super::*;

fn page(title: &str) -> String {
    format!(
        "<!doctype html><html><head><meta name=\"ghostex-page\" content=\"v2\"><title>{title}</title></head>\
        <body><gx-questions><gx-question tag=\"auto\" name=\"pick\" title=\"Which one?\">\
        <gx-choice value=\"a\">A</gx-choice><gx-choice value=\"b\">B</gx-choice>\
        </gx-question></gx-questions></body></html>"
    )
}

fn post_page(path: &str, body: Value) -> Request<Body> {
    Request::builder()
        .method(Method::POST)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(body.to_string()))
        .expect("page post request")
}

fn get_page(path: &str) -> Request<Body> {
    Request::builder()
        .method(Method::GET)
        .uri(path)
        .body(Body::empty())
        .expect("page get request")
}

async fn publish_page(
    state: &Arc<AppState>,
    session_ref: &str,
    title: &str,
    replaces: Option<&str>,
) -> String {
    let mut params = json!({
        "title": title,
        "html": page(title),
        "sessionRef": session_ref,
    });
    if let Some(old) = replaces {
        params["replaces"] = json!([old]);
    }
    let published = route_http(
        state.clone(),
        rpc_request(
            "/api/publishVisualPage",
            &state.auth_token,
            json!({ "params": params }),
        ),
        format!("publish-{title}"),
    )
    .await;
    assert_eq!(published.response.status(), StatusCode::OK);
    response_json(published.response).await["result"]["id"]
        .as_str()
        .expect("published page id")
        .to_string()
}

#[tokio::test]
async fn undone_change_words_survive_stale_tab_answer_keep_both_versions_and_isolate_visitors() {
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().join("home"))));
    let (project_id, session_id) = {
        let db = open_gxserver_database(&state.paths).expect("db");
        let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let project = repository
            .create_project(
                json!({ "name": "Pages", "path": temp.path() })
                    .as_object()
                    .expect("project params"),
            )
            .expect("project");
        let session = repository
            .create_session(
                json!({
                    "projectId": project["projectId"],
                    "kind": "agent",
                    "agentId": "claude",
                    "title": "Pages",
                    "lifecycleState": "running",
                    "runtimeSettings": { "agentName": "claude" },
                })
                .as_object()
                .expect("session params"),
                false,
            )
            .expect("session");
        (
            session["projectId"]
                .as_str()
                .expect("projectId")
                .to_string(),
            session["sessionId"]
                .as_str()
                .expect("sessionId")
                .to_string(),
        )
    };
    let session_ref = crate::ids::create_global_session_ref(
        state.metadata.server_id.as_str(),
        &project_id,
        &session_id,
    );

    // 1. Publish an initial page and its replacement (both open in separate tabs).
    let old_id = publish_page(&state, &session_ref, "Plan v1", None).await;
    let new_id = publish_page(&state, &session_ref, "Plan v2", Some(&old_id)).await;

    // 2. Hold and Undo (cancel) an "Ask for changes" request on the old page.
    let old_note = "Keep the shorter table from v1";
    let hold_old = handle_http_request(
        state.clone(),
        post_page(
            &format!("/visual/{old_id}/hold"),
            json!({
                "op": "hold",
                "holdId": "hold-old-change",
                "forMs": 5000,
                "route": "request-changes",
                "body": json!({"note": old_note}).to_string(),
            }),
        ),
    )
    .await
    .expect("hold old");
    assert_eq!(hold_old.status(), StatusCode::OK);

    let cancel_old = handle_http_request(
        state.clone(),
        post_page(
            &format!("/visual/{old_id}/hold"),
            json!({
                "op": "cancel",
                "holdId": "hold-old-change",
                "note": old_note,
            }),
        ),
    )
    .await
    .expect("cancel old");
    assert_eq!(cancel_old.status(), StatusCode::OK);
    assert_eq!(response_json(cancel_old).await["sent"], json!(false));

    let draft_after_old =
        handle_http_request(state.clone(), get_page(&format!("/visual/{new_id}/draft")))
            .await
            .expect("draft after old undo");
    let draft_after_old = response_json(draft_after_old).await;
    assert_eq!(draft_after_old["changeUnsent"]["note"], json!(old_note));
    let first_at = draft_after_old["changeUnsent"]["at"]
        .as_i64()
        .expect("first changeUnsent timestamp");

    // 3. A second Undo on the new page itself merges both sets of words without dropping the old one.
    let new_note = "Rename the second tab in v2";
    let hold_new = handle_http_request(
        state.clone(),
        post_page(
            &format!("/visual/{new_id}/hold"),
            json!({
                "op": "hold",
                "holdId": "hold-new-change",
                "forMs": 5000,
                "route": "request-changes",
                "body": json!({"note": new_note}).to_string(),
            }),
        ),
    )
    .await
    .expect("hold new");
    assert_eq!(hold_new.status(), StatusCode::OK);

    let cancel_new = handle_http_request(
        state.clone(),
        post_page(
            &format!("/visual/{new_id}/hold"),
            json!({
                "op": "cancel",
                "holdId": "hold-new-change",
                "note": new_note,
            }),
        ),
    )
    .await
    .expect("cancel new");
    assert_eq!(cancel_new.status(), StatusCode::OK);

    let draft_merged =
        handle_http_request(state.clone(), get_page(&format!("/visual/{new_id}/draft")))
            .await
            .expect("draft after merge");
    let draft_merged = response_json(draft_merged).await;
    let merged_note = draft_merged["changeUnsent"]["note"]
        .as_str()
        .expect("merged note");
    assert!(
        merged_note.contains(old_note),
        "missing old note: {merged_note}"
    );
    assert!(
        merged_note.contains(new_note),
        "missing new note: {merged_note}"
    );
    assert_eq!(draft_merged["changeUnsent"]["from"], json!([old_id]));
    let second_at = draft_merged["changeUnsent"]["at"]
        .as_i64()
        .expect("second changeUnsent timestamp");
    assert!(second_at > first_at, "timestamp must advance on merge");

    // 4. Sending regular answers from an already-open tab of `new` is refused with 422 and keeps
    // both unsent notes intact.
    let refused = handle_http_request(
        state.clone(),
        post_page(
            &format!("/visual/{new_id}/answers"),
            json!({"answers": {"pick": "a"}}),
        ),
    )
    .await
    .expect("stale tab submit");
    assert_eq!(refused.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let refused_body = response_json(refused).await;
    assert_eq!(refused_body["ok"], json!(false));
    assert_eq!(refused_body["unsentChange"], json!(true));

    // Reopening `new` still shows both unsent notes and the page remains unanswered.
    let reopened = handle_http_request(state.clone(), get_page(&format!("/visual/{new_id}/draft")))
        .await
        .expect("reopen draft");
    let reopened = response_json(reopened).await;
    assert!(reopened.get("answered").is_none());
    let still_kept = reopened["changeUnsent"]["note"]
        .as_str()
        .expect("changeUnsent still present");
    assert!(still_kept.contains(old_note), "{still_kept}");
    assert!(still_kept.contains(new_note), "{still_kept}");

    // 5. A stale tab trying to discard only `first_at` does not erase the newer merged words.
    let stale_discard = handle_http_request(
        state.clone(),
        post_page(
            &format!("/visual/{new_id}/request-changes"),
            json!({"discard": true, "at": first_at}),
        ),
    )
    .await
    .expect("stale discard");
    assert_eq!(stale_discard.status(), StatusCode::OK);
    let after_stale_discard = response_json(
        handle_http_request(state.clone(), get_page(&format!("/visual/{new_id}/draft")))
            .await
            .expect("draft after stale discard"),
    )
    .await;
    assert_eq!(
        after_stale_discard["changeUnsent"]["note"].as_str(),
        Some(merged_note)
    );

    // 6. Shared page: a visitor's submission stays isolated and never sees or touches `changeUnsent`.
    let shared = crate::visual_pages::shared_page(&state.paths.root_dir, &new_id)
        .expect("shared page snapshot");
    assert!(!shared.html.contains(old_note));
    assert!(!shared.html.contains(new_note));
    let visitor = crate::visual_pages::submit_outside_answers(
        state.clone(),
        &new_id,
        "Alex",
        json!({"pick": "b"}),
        None,
    )
    .await
    .expect("visitor submit succeeds");
    assert_eq!(visitor["by"], json!("Alex"));
    let after_visitor = response_json(
        handle_http_request(state.clone(), get_page(&format!("/visual/{new_id}/draft")))
            .await
            .expect("draft after visitor"),
    )
    .await;
    assert_eq!(
        after_visitor["changeUnsent"]["note"].as_str(),
        Some(merged_note)
    );

    // 7. A held `/answers` backup refused with 422 is dropped and never fires by itself after
    // `changeUnsent` is discarded; only an explicit Send afterward answers the page (once).
    let hold_answer = handle_http_request(
        state.clone(),
        post_page(
            &format!("/visual/{new_id}/hold"),
            json!({
                "op": "hold",
                "holdId": "hold-stale-answer",
                "forMs": 150,
                "route": "answers",
                "body": json!({"answers": {"pick": "a"}}).to_string(),
            }),
        ),
    )
    .await
    .expect("hold stale answer");
    assert_eq!(hold_answer.status(), StatusCode::OK);

    let refused_with_hold = handle_http_request(
        state.clone(),
        post_page(
            &format!("/visual/{new_id}/answers"),
            json!({"answers": {"pick": "a"}}),
        ),
    )
    .await
    .expect("refused submit with hold");
    assert_eq!(refused_with_hold.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let discard = handle_http_request(
        state.clone(),
        post_page(
            &format!("/visual/{new_id}/request-changes"),
            json!({"discard": true, "at": second_at}),
        ),
    )
    .await
    .expect("explicit discard");
    assert_eq!(discard.status(), StatusCode::OK);

    // Wait past the 150 ms hold timer and prove the dropped backup did not answer the page.
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let after_hold_elapsed = response_json(
        handle_http_request(state.clone(), get_page(&format!("/visual/{new_id}/draft")))
            .await
            .expect("draft after hold window"),
    )
    .await;
    assert!(
        after_hold_elapsed.get("answered").is_none(),
        "dropped held /answers backup must not fire after discard: {after_hold_elapsed}"
    );
    assert!(after_hold_elapsed.get("changeUnsent").is_none());

    let accepted = handle_http_request(
        state.clone(),
        post_page(
            &format!("/visual/{new_id}/answers"),
            json!({"answers": {"pick": "a"}}),
        ),
    )
    .await
    .expect("submit after discard");
    assert_eq!(accepted.status(), StatusCode::OK);

    let duplicate = handle_http_request(
        state.clone(),
        post_page(
            &format!("/visual/{new_id}/answers"),
            json!({"answers": {"pick": "a"}}),
        ),
    )
    .await
    .expect("duplicate submit");
    assert_eq!(duplicate.status(), StatusCode::CONFLICT);
}
