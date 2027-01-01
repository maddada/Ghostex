//! A Live page whose files Ghostex deleted: its card never waits again, in no chat, and its address
//! opens the newer version or says why it is gone. And one nobody answered, which goes on waiting.

use super::*;
use std::time::{Duration, SystemTime};

const DAY: Duration = Duration::from_secs(24 * 60 * 60);

fn page(title: &str) -> String {
    format!(
        "<!doctype html><html><head><meta name=\"ghostex-page\" content=\"v2\"><title>{title}</title></head>\
        <body><gx-questions><gx-question tag=\"auto\" name=\"pick\" title=\"Which one?\">\
        <gx-choice value=\"a\">A</gx-choice></gx-question></gx-questions></body></html>"
    )
}

/// A chat whose agent put a page's card in a message, as every client sees it.
struct Chat {
    temp: tempfile::TempDir,
    state: Arc<AppState>,
    project_id: String,
    session_id: String,
}

impl Chat {
    fn new() -> Self {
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
                        "projectId": project["projectId"], "kind": "agent", "agentId": "claude",
                        "title": "Pages", "lifecycleState": "running",
                        "runtimeSettings": {
                            "agentName": "claude", "agentSessionId": "chat",
                            "agentSessionPath": temp.path().join("chat.jsonl"),
                        },
                    })
                    .as_object()
                    .expect("session params"),
                    false,
                )
                .expect("session");
            let text = |field: &str| session[field].as_str().expect(field).to_string();
            (text("projectId"), text("sessionId"))
        };
        Self {
            temp,
            state,
            project_id,
            session_id,
        }
    }

    async fn publish(&self, title: &str, replaces: Option<&str>) -> String {
        let session_ref = crate::ids::create_global_session_ref(
            self.state.metadata.server_id.as_str(),
            &self.project_id,
            &self.session_id,
        );
        let mut params = json!({ "title": title, "html": page(title), "sessionRef": session_ref });
        if let Some(old) = replaces {
            params["replaces"] = json!([old]);
        }
        let published = route_http(
            self.state.clone(),
            rpc_request(
                "/api/publishVisualPage",
                &self.state.auth_token,
                json!({ "params": params }),
            ),
            "publish".to_string(),
        )
        .await;
        response_json(published.response).await["result"]["id"]
            .as_str()
            .expect("page id")
            .to_string()
    }

    /// The agent's message with the page's card in it.
    fn show_card(&self, id: &str, title: &str) {
        let block = format!(
            "```visual\n{{\"page\":{{\"title\":\"{title}\",\"url\":\"http://127.0.0.1:58744/visual/{id}\",\"questions\":[\"Q1\"]}}}}\n```"
        );
        let lines = [
            json!({ "type": "user", "uuid": "u1", "sessionId": "chat", "timestamp": "2026-12-08T04:00:00.000Z",
                "message": { "role": "user", "content": "Show me" } }),
            json!({ "type": "assistant", "uuid": "a1", "parentUuid": "u1", "sessionId": "chat", "timestamp": "2026-12-08T04:01:00.000Z",
                "message": { "id": "m1", "role": "assistant", "stop_reason": "end_turn", "content": [{ "type": "text", "text": block }] } }),
        ];
        std::fs::write(
            self.temp.path().join("chat.jsonl"),
            lines.map(|line| format!("{line}\n")).concat(),
        )
        .expect("transcript");
    }

    fn status(&self, id: &str) -> String {
        let (project, session) = (&self.project_id, &self.session_id);
        crate::session_chat_open_questions::refresh(&self.state, project, session, None);
        let db = open_gxserver_database(&self.state.paths).expect("db");
        crate::session_chat_resources::read_entries(&db, project, session)
            .into_iter()
            .find(|entry| entry.id == id)
            .expect("the card's entry")
            .status
    }

    async fn retire(&self, id: &str) {
        let retired = route_http(
            self.state.clone(),
            rpc_request(
                "/api/retireVisualPages",
                &self.state.auth_token,
                json!({ "params": { "pageIds": [id] } }),
            ),
            "retire".to_string(),
        )
        .await;
        let answer = response_json(retired.response).await;
        assert_eq!(answer["result"]["retired"][0]["id"], id, "{answer}");
    }

    /// The daily clean-up, `days` from now, after which gxserver starts again.
    fn clean_up_after(&self, days: u32, id: &str) {
        crate::visual_pages::prune_old_pages(
            &self.state.paths.root_dir,
            SystemTime::now() + DAY * days,
            &mut Vec::new(),
        );
        crate::visual_pages::forget_retired(id);
    }

    /// As in a chat brought in from elsewhere, or once the lists dropped their oldest pages.
    fn forget_lists(&self) {
        let db = open_gxserver_database(&self.state.paths).expect("db");
        db.execute(
            "UPDATE sessions SET runtimeSettingsJson = json_remove(runtimeSettingsJson, '$.sessionChatPagesRetired', '$.sessionChatQuestionsRemoved')",
            [],
        )
        .expect("lists");
    }

    fn file(&self, id: &str) -> std::path::PathBuf {
        self.state
            .paths
            .root_dir
            .join(format!("visual-pages/{id}.html"))
    }

    async fn open(&self, id: &str) -> (StatusCode, String) {
        let answer = route_http(
            self.state.clone(),
            Request::get(format!("/visual/{id}"))
                .body(Body::empty())
                .expect("request"),
            "get".to_string(),
        )
        .await
        .response;
        let status = answer.status();
        let body = axum::body::to_bytes(answer.into_body(), 4 * 1024 * 1024)
            .await
            .expect("body");
        (status, String::from_utf8_lossy(&body).into_owned())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_replaced_pages_card_stays_settled_and_opens_the_newer_version() {
    let chat = Chat::new();
    let old = chat.publish("Every screen", None).await;
    chat.show_card(&old, "Every screen");
    assert_eq!(chat.status(&old), "waiting");
    let newer = chat.publish("Every screen, again", Some(&old)).await;
    let newest = chat.publish("Every screen, today", Some(&newer)).await;
    chat.clean_up_after(8, &old);
    assert!(!chat.file(&old).exists() && !chat.file(&newer).exists());
    chat.forget_lists();
    assert_eq!(chat.status(&old), "withdrawn");
    let (status, body) = chat.open(&old).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        body.contains(&newest) && !body.contains("page is gone"),
        "{body}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_withdrawn_page_says_so_and_never_names_90_days() {
    let chat = Chat::new();
    let id = chat.publish("Top bar", None).await;
    chat.show_card(&id, "Top bar");
    chat.retire(&id).await;
    chat.clean_up_after(8, &id);
    chat.forget_lists();
    assert_eq!(chat.status(&id), "withdrawn");
    let (status, body) = chat.open(&id).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert!(
        body.contains("Top bar") && body.contains("replaced or withdrew it"),
        "{body}"
    );
    assert!(!body.contains("90 days"), "{body}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_is_kept_while_it_waits_and_names_90_days_only_for_its_age() {
    let chat = Chat::new();
    let id = chat.publish("Top bar", None).await;
    chat.show_card(&id, "Top bar");
    chat.clean_up_after(89, &id);
    assert!(chat.file(&id).exists());
    assert_eq!(chat.status(&id), "waiting");
    chat.clean_up_after(91, &id);
    let (_, body) = chat.open(&id).await;
    assert!(body.contains("90 days after they are sent"), "{body}");
}

/// Pages deleted by a Ghostex that left no notes: the cards that came back are settled once.
#[tokio::test(flavor = "multi_thread")]
async fn cards_of_pages_deleted_before_notes_existed_are_settled() {
    let chat = Chat::new();
    let id = chat.publish("Top bar", None).await;
    chat.show_card(&id, "Top bar");
    assert_eq!(chat.status(&id), "waiting");
    let folder = chat.state.paths.root_dir.join("visual-pages");
    for extension in ["html", "json"] {
        std::fs::remove_file(folder.join(format!("{id}.{extension}"))).expect("remove");
    }
    let db = open_gxserver_database(&chat.state.paths).expect("db");
    db.execute(
        "UPDATE sessions SET runtimeSettingsJson = json_set(runtimeSettingsJson, '$.sessionChatPagesRetired', json(?1))",
        [json!([id]).to_string()],
    )
    .expect("retired list");
    assert_eq!(chat.status(&id), "waiting", "as an older Ghostex left it");
    crate::server::storage_cleanup_sweep::settle_gone_pages(&chat.state, Vec::new());
    let stored =
        crate::session_chat_resources::read_entries(&db, &chat.project_id, &chat.session_id);
    assert_eq!(stored[0].status, "withdrawn");
    assert_eq!(chat.status(&id), "withdrawn");
}

/// A thread's report lists the page's open questions, and gxserver puts its note under the report:
/// the page waits until the user answers, and so does the version that replaces it.
#[tokio::test(flavor = "multi_thread")]
async fn a_threads_report_with_a_note_under_it_never_answers_a_page() {
    let chat = Chat::new();
    let row = |id: &str, text: String| {
        let line = json!({ "type": "user", "uuid": id, "sessionId": "chat",
            "timestamp": chrono::Utc::now().to_rfc3339(), "message": { "role": "user", "content": text } });
        let path = chat.temp.path().join("chat.jsonl");
        let before = std::fs::read_to_string(&path).unwrap_or_default();
        std::fs::write(path, format!("{before}{line}\n")).expect("transcript");
    };
    let tag = |id: &str| {
        // Reading its status is what brings the chat's entries up to date here.
        chat.status(id);
        let db = open_gxserver_database(&chat.state.paths).expect("db");
        crate::session_chat_resources::read_entries(&db, &chat.project_id, &chat.session_id)
            .into_iter()
            .find(|entry| entry.id == id)
            .expect("the page's entry")
            .tags[0]
            .clone()
    };
    let report = |tag: &str| {
        let report = format!(
            "Ghostex thread report: finished its turn. Its final message:\n\n- Two questions wait:\n  - {tag}: Which one? I recommend A.\n\n\
            Message from another agent\nAgent: Claude\nSession: Menu\nSession ID: G1abc\nAgent ID: claude\nAgent Session ID: x\nReply to: S1:P1:G1abc"
        );
        ghostex_gx_chat_core::session::appended_notes::with_system_notes(
            &report,
            &["Handled automatically since your last turn (no action needed):\n- W1 now: waits"],
        )
    };
    row("u0", "Show me".to_string());
    let old = chat.publish("Menu", None).await;
    // Past the wait for its card in a reply (`UNPASTED_IDLE_GRACE_MS`).
    tokio::time::sleep(Duration::from_millis(2_100)).await;
    assert_eq!(chat.status(&old), "waiting");
    row("u1", report(&tag(&old)));
    assert_eq!(chat.status(&old), "waiting", "nobody answered");

    let newer = chat.publish("Menu, again", Some(&old)).await;
    tokio::time::sleep(Duration::from_millis(2_100)).await;
    row("u2", report(&tag(&newer)));
    assert_eq!(chat.status(&old), "withdrawn");
    assert_eq!(chat.status(&newer), "waiting", "nobody answered");

    row("u3", format!("{}: A", tag(&newer)));
    assert_eq!(chat.status(&newer), "answered", "the user's own words");
}
