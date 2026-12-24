//! The Inbox of every project right after gxserver starts: a coordinator's stored questions are in
//! the first list a client reads.

use super::*;

const TEST: &str =
    "server::tests::inbox_after_start::the_first_list_after_a_start_has_every_open_work_question";
const CHILD: &str = "GX_TEST_INBOX_AFTER_START_CHILD";

/// A coordinator with one work item asking `question`, stored as an earlier run left it.
fn coordinator_asking(
    db: &rusqlite::Connection,
    repository: &DomainRepository<'_>,
    project_id: &Value,
    lifecycle: &str,
    status: &str,
    question: &str,
) -> String {
    let session = repository
        .create_session(
            json!({
                "projectId": project_id, "kind": "agent", "agentId": "claude", "title": "PM",
                "lifecycleState": lifecycle, "runtimeSettings": { "agentName": "claude" },
            })
            .as_object()
            .expect("session params"),
            false,
        )
        .expect("session");
    let session_id = session["sessionId"].as_str().expect("id").to_string();
    let project_id = project_id.as_str().expect("project id");
    crate::coordinators::insert_coordinator(db, project_id, &session_id, "", "")
        .expect("coordinator");
    let asks = json!([{ "tag": "Q1", "text": question, "answers": "Yes*,No",
        "askedAt": "2026-12-24T07:14:55.779Z", "chatQuestion": false }]);
    db.execute(
        "INSERT INTO coordinator_work_items (coordinatorProjectId, coordinatorSessionId, \
         itemNumber, title, status, asksJson, createdAt, updatedAt) \
         VALUES (?1, ?2, 1, 'Some work', ?3, ?4, '2026-12-24T07:14:39.404Z', \
         '2026-12-24T07:14:55.779Z')",
        rusqlite::params![project_id, session_id, status, asks.to_string()],
    )
    .expect("work item");
    session_id
}

#[test]
fn the_first_list_after_a_start_has_every_open_work_question() {
    // In a process of its own: what a start has not built yet is held per process, and any other
    // test would have built it.
    if std::env::var_os(CHILD).is_none() {
        let out = std::process::Command::new(std::env::current_exe().expect("this test"))
            .env(CHILD, "1")
            .args(["--exact", TEST, "--nocapture"])
            .output()
            .expect("run it");
        let (said, wrong) = (
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr),
        );
        assert!(
            out.status.success() && said.contains("1 passed"),
            "{said}\n{wrong}"
        );
        return;
    }
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("runtime")
        .block_on(async {
            let temp = tempfile::tempdir().expect("tempdir");
            let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
            let db = open_gxserver_database(&state.paths).expect("db");
            let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
            let project = repository
                .create_project(
                    json!({ "name": "App", "path": temp.path() })
                        .as_object()
                        .expect("project params"),
                )
                .expect("project");
            let project_id = &project["projectId"];
            let asking = |lifecycle, status, question| {
                coordinator_asking(&db, &repository, project_id, lifecycle, status, question)
            };
            // One the coordinator still waits on, and one an asleep coordinator left open on work
            // it had finished.
            let running = asking("running", "later", "Update the form?");
            let asleep = asking("sleeping", "finished", "Merge the fixes?");

            let answer = route_http(
                state.clone(),
                rpc_request("/api/readInbox", &state.auth_token, json!({ "params": {} })),
                "request-inbox".to_string(),
            )
            .await;
            assert_eq!(answer.response.status(), StatusCode::OK);
            let list = response_json(answer.response).await["result"].clone();
            let listed: std::collections::BTreeSet<(String, String)> = list["projects"]
                .as_array()
                .into_iter()
                .flatten()
                .flat_map(|project| project["pings"].as_array().cloned().unwrap_or_default())
                .map(|row| {
                    let text = |key: &str| row[key].as_str().unwrap_or_default().to_string();
                    (text("sessionId"), text("title"))
                })
                .collect();
            assert_eq!(
                listed,
                [
                    (running, "Update the form?".to_string()),
                    (asleep, "Merge the fixes?".to_string()),
                ]
                .into(),
                "{list}"
            );
        });
}
