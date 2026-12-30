//! The user's Delete of a chat: what is gone at once, what its Undo gives back, and what a restart
//! in between leaves (crate::session_delete).
use super::*;
use crate::server::session_delete_http::{remove, resume, Step};
use crate::session_delete::{self, UNDO_FOR_MS};
use rusqlite::params;

struct Home {
    _temp: tempfile::TempDir,
    state: Arc<AppState>,
    project: String,
}

impl Home {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
        let project = {
            let db = open_gxserver_database(&state.paths).unwrap();
            let params = json!({ "name": "Garden", "path": temp.path() });
            DomainRepository::new(&db, &state.metadata.server_id)
                .create_project(params.as_object().unwrap())
                .unwrap()["projectId"]
                .as_str()
                .unwrap()
                .to_string()
        };
        Self {
            _temp: temp,
            state,
            project,
        }
    }

    fn db(&self) -> crate::storage::GxserverDatabase {
        open_gxserver_database(&self.state.paths).unwrap()
    }

    /// A chat whose agent has ended, so nothing here starts or stops a process.
    fn chat(&self, title: &str, more: Value) -> String {
        let db = self.db();
        let mut params = json!({ "agentId": "claude", "kind": "agent", "projectId": self.project,
            "title": title });
        params
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let id = DomainRepository::new(&db, &self.state.metadata.server_id)
            .create_session(params.as_object().unwrap(), true)
            .unwrap()["sessionId"]
            .as_str()
            .unwrap()
            .to_string();
        db.execute(
            "UPDATE sessions SET lifecycleState = 'stopped', isPinned = 1, sidebarOrder = 7, lastActiveAt = '2026-12-01T10:00:00.000Z' WHERE sessionId = ?1",
            [&id],
        )
        .unwrap();
        crate::domain::note_sessions_written();
        id
    }

    async fn call(&self, token: &str, path: &str, chat: &str) -> (StatusCode, Value) {
        let params = json!({ "params": { "projectId": self.project, "sessionId": chat } });
        let response = route_http(
            self.state.clone(),
            rpc_request(path, token, params),
            uuid::Uuid::new_v4().to_string(),
        )
        .await
        .response;
        (response.status(), response_json(response).await)
    }

    /// Delete as the app does it: it says that the Undo is on the screen.
    async fn delete(&self, chat: &str) -> StatusCode {
        let (status, until) = self.delete_without_a_word(chat).await;
        if status == StatusCode::OK {
            let shown = json!({ "projectId": self.project, "sessionId": chat, "undoShown": until });
            let (said, _) = self.post(session_delete::DELETE_ENDPOINT, shown).await;
            assert_eq!(said, StatusCode::OK);
        }
        status
    }

    async fn delete_without_a_word(&self, chat: &str) -> (StatusCode, Value) {
        let token = self.state.auth_token.clone();
        let (status, answer) = self
            .call(&token, session_delete::DELETE_ENDPOINT, chat)
            .await;
        (status, answer["result"]["undoUntil"].clone())
    }

    async fn undo(&self, chat: &str) -> StatusCode {
        let token = self.state.auth_token.clone();
        self.call(&token, session_delete::UNDO_ENDPOINT, chat)
            .await
            .0
    }

    fn key(&self, chat: &str) -> session_delete::Key {
        (self.project.clone(), chat.to_string())
    }

    /// The removal as it runs `after` the delete.
    fn removal(&self, chat: &str, after: i64) -> Step {
        let now = chrono::Utc::now().timestamp_millis() + after;
        remove(&self.state, &self.key(chat), now, 1)
    }

    /// Every row of the database that names the chat, but the mark.
    fn rows(&self, chat: &str) -> Vec<String> {
        let db = self.db();
        let mut tables: Vec<String> = db
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        // Counted up for the clients at every change, whatever it is about.
        tables.retain(|table| !table.starts_with("presentation"));
        let mut found = Vec::new();
        for table in tables {
            let Ok(mut statement) = db.prepare(&format!("SELECT * FROM \"{table}\"")) else {
                continue;
            };
            let columns = statement.column_count();
            let mut rows = statement.query([]).unwrap();
            while let Some(row) = rows.next().unwrap() {
                let text = (0..columns)
                    .map(|at| format!("{:?}", row.get_ref(at).unwrap()))
                    .map(|value| readable(&value))
                    .collect::<Vec<_>>()
                    .join("|");
                if text.contains(chat) && !text.contains("sessionDelete:") {
                    found.push(format!("{table}: {text}"));
                }
            }
        }
        found
    }

    /// What a removed chat leaves, but for two numbers that stay on purpose, as after every other
    /// removal of a session. Neither holds anything the user wrote.
    /// - `id_allocations`: an id is never given out twice, so nothing old can point at a new chat.
    /// - `session_chat_queue_versions`: it only counts up. A window that still shows the chat takes
    ///   a smaller number for an old answer and would go on showing its waiting messages.
    fn left_of(&self, chat: &str) -> Vec<String> {
        let mut rows = self.rows(chat);
        rows.retain(|row| {
            !["id_allocations: ", "session_chat_queue_versions: "]
                .iter()
                .any(|stays| row.starts_with(stays))
        });
        rows
    }

    fn listed(&self, chat: &str) -> bool {
        let db = self.db();
        let server_id = &self.state.metadata.server_id;
        let sessions = DomainRepository::new(&db, server_id)
            .list_presentation_sessions()
            .unwrap();
        let list = crate::presentation::read_presentation_snapshot(
            &db, server_id, None, false, false, sessions,
        )
        .unwrap();
        list["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|session| session["sessionId"] == chat)
    }

    fn among_closed_chats(&self, chat: &str) -> bool {
        crate::presentation::closed_chat_names(&self.db(), &self.state.metadata.server_id, true)
            .unwrap()
            .iter()
            .any(|row| row[1] == chat)
    }

    /// Everything of a chat that isn't in its own row.
    fn fill(&self, chat: &str) {
        let db = self.db();
        let key = (&self.project, chat);
        db.execute(
            "INSERT INTO session_chat_queued_prompts (promptId, projectId, sessionId, position, text, state, createdAt, updatedAt, startupSend, version, paused) VALUES ('waits-' || ?2, ?1, ?2, 0, 'Water the plants', 'queued', '2026-12-01', '2026-12-01', 0, 1, 0)",
            params![key.0, key.1],
        )
        .unwrap();
        db.execute(
            "INSERT INTO chat_message_numbers (projectId, sessionId, number, messageId, sentAt, textHash, quote, lineCount, charCount, createdAt) VALUES (?1, ?2, 1, 'm1', 1, 'h', 'hi', 1, 2, '2026-12-01')",
            params![key.0, key.1],
        )
        .unwrap();
        crate::agents::standing_role::write_standing_role(&db, &self.key(chat), "Gardener", None)
            .unwrap();
        // What the user typed and never sent, and what they sent.
        for row in [
            "session_chat_drafts (projectId, sessionId, content, originClientId, updatedAt, draftId, revision) VALUES (?1, ?2, 'Also the red ones', 'c', '1', 'd', 2)",
            "session_chat_draft_versions (projectId, sessionId, draftId, revision, content, originClientId, updatedAt) VALUES (?1, ?2, 'd', 2, 'Also the red ones', 'c', '1')",
            "session_chat_draft_recovery (projectId, sessionId, draftId, revision, content, updatedAt) VALUES (?1, ?2, 'd', 1, 'Also the', '1')",
            "session_chat_draft_handoffs (id, projectId, sessionId, content, draftId, revision, direction, updatedAt) VALUES ('h-' || ?2, ?1, ?2, 'Also', 'd', 1, 'chat', '1')",
            "session_chat_delivered_drafts (id, projectId, sessionId, content, deliveredAt) VALUES ('s-' || ?2, ?1, ?2, 'Later', '1')",
            "session_chat_first_messages (projectId, sessionId, text, state, createdAt, updatedAt) VALUES (?1, ?2, 'Plant roses', 'waiting', '1', '1')",
            "session_chat_resources (projectId, sessionId, entriesJson, pagesJson, entryCount, updatedAt) VALUES (?1, ?2, '[]', '[]', 0, '1')",
        ] {
            db.execute(&format!("INSERT INTO {row}"), params![key.0, key.1])
                .unwrap();
        }
        crate::session_chat_send::sender_mark::note_user_send(
            &self.state.paths,
            &self.project,
            chat,
            "Plant roses",
        );
    }
}

/// `Text([72, 105])` as the words it holds.
fn readable(value: &str) -> String {
    let Some(bytes) = value
        .strip_prefix("Text([")
        .and_then(|rest| rest.strip_suffix("])"))
    else {
        return value.to_string();
    };
    let bytes: Vec<u8> = bytes
        .split(", ")
        .filter_map(|byte| byte.parse().ok())
        .collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

#[tokio::test]
async fn an_undone_delete_changes_nothing_of_the_chat() {
    let home = Home::new();
    let chat = home.chat("Roses", json!({}));
    home.fill(&chat);
    let before = home.rows(&chat);
    assert!(home.listed(&chat) && home.among_closed_chats(&chat));

    assert_eq!(home.delete(&chat).await, StatusCode::OK);
    assert!(!home.listed(&chat) && !home.among_closed_chats(&chat));
    // Nothing is taken away while Undo runs.
    assert_eq!(home.rows(&chat), before);
    assert!(matches!(home.removal(&chat, 0), Step::Again(_)));

    assert_eq!(home.undo(&chat).await, StatusCode::OK);
    assert!(home.listed(&chat) && home.among_closed_chats(&chat));
    assert_eq!(home.rows(&chat), before);
    // The removal that was on its way finds nothing to do.
    assert_eq!(home.removal(&chat, UNDO_FOR_MS + 1), Step::Over);
    assert_eq!(home.rows(&chat), before);
}

#[tokio::test]
async fn once_undo_is_over_the_chat_is_gone_with_all_that_hangs_off_it() {
    let home = Home::new();
    let chat = home.chat("Roses", json!({}));
    let other = home.chat("Tulips", json!({}));
    home.fill(&chat);
    assert_eq!(home.delete(&chat).await, StatusCode::OK);

    assert_eq!(home.removal(&chat, UNDO_FOR_MS + 1), Step::Over);
    assert_eq!(home.left_of(&chat), Vec::<String>::new());
    assert!(!session_delete::is_deleted(&home.project, &chat));
    assert_eq!(home.undo(&chat).await, StatusCode::NOT_FOUND);
    assert!(home.listed(&other));
}

#[tokio::test]
async fn a_restart_leaves_the_chat_there_or_deleted_never_half() {
    let home = Home::new();
    let [back, gone, half, used] = ["Back", "Gone", "Half", "Used"].map(|title| {
        let chat = home.chat(title, json!({}));
        home.fill(&chat);
        chat
    });
    let before = home.rows(&back);
    for chat in [&back, &gone, &half, &used] {
        assert_eq!(home.delete(chat).await, StatusCode::OK);
    }
    // The server stops in the middle of one removal, and an older Ghostex goes on with another.
    let late = chrono::Utc::now().timestamp_millis() + UNDO_FOR_MS + 1;
    assert!(session_delete::begin_removal(&home.db(), &home.key(&half), late).unwrap());
    home.db()
        .execute(
            "UPDATE sessions SET lastActiveAt = '2099-01-01T00:00:00.000Z' WHERE sessionId = ?1",
            [&used],
        )
        .unwrap();
    for chat in [&back, &gone, &half, &used] {
        session_delete::server_stopped(&home.key(chat));
    }

    resume(&home.state);
    for chat in [&back, &gone, &half] {
        assert!(!home.listed(chat));
    }
    assert!(home.listed(&used));

    assert_eq!(home.undo(&back).await, StatusCode::OK);
    assert_eq!(home.rows(&back), before);
    // Its removal had begun: it is finished, and no Undo stops it.
    assert_eq!(home.undo(&half).await, StatusCode::NOT_FOUND);
    assert_eq!(home.removal(&half, 0), Step::Over);
    assert_eq!(home.removal(&gone, UNDO_FOR_MS + 1), Step::Over);
    assert_eq!(home.removal(&used, UNDO_FOR_MS + 1), Step::Over);
    for chat in [&half, &gone] {
        assert_eq!(home.left_of(chat), Vec::<String>::new());
    }
    assert!(home.listed(&back) && home.listed(&used));
}

#[tokio::test]
async fn an_agent_can_neither_delete_a_chat_nor_undo_it() {
    let home = Home::new();
    let chat = home.chat("Roses", json!({}));
    for role in [
        crate::security::SessionRole::Agent,
        crate::security::SessionRole::Coordinator,
    ] {
        let token = home
            .state
            .security
            .issue_session_token(&home.project, &chat, role, false)
            .unwrap();
        for path in [
            session_delete::DELETE_ENDPOINT,
            session_delete::UNDO_ENDPOINT,
        ] {
            let (status, _) = home.call(&token, path, &chat).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
        }
    }
    // The `ghostex` command in a chat's own terminal, which says the chat it runs in.
    let command = crate::audit::Caller::SharedToken {
        claimed_session: Some(chat.clone()),
    };
    for path in [
        session_delete::DELETE_ENDPOINT,
        session_delete::UNDO_ENDPOINT,
    ] {
        let token = home.state.auth_token.clone();
        let asked = home.call(&token, path, &chat);
        let (status, _) = crate::audit::with_caller(command.clone(), asked).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{path}");
    }
    assert!(home.listed(&chat));
}

#[tokio::test]
async fn a_deleted_coordinator_leaves_its_threads_and_the_main_one_stays() {
    let home = Home::new();
    let [main, coordinator, thread] =
        ["Main", "Second", "Its thread"].map(|title| home.chat(title, json!({})));
    let db = home.db();
    for chat in [&main, &coordinator] {
        crate::coordinators::insert_coordinator(&db, &home.project, chat, "", "").unwrap();
    }
    crate::coordinators::link_thread(
        &db,
        &home.project,
        &thread,
        &home.project,
        &coordinator,
        "Dig",
    )
    .unwrap();
    db.execute(
        "UPDATE sessions SET lifecycleState = 'sleeping' WHERE sessionId IN (?1, ?2)",
        [&main, &thread],
    )
    .unwrap();
    crate::domain::note_sessions_written();
    let repository = DomainRepository::new(&db, &home.state.metadata.server_id);
    let mains = crate::coordinators::main_coordinators(&db, &repository);
    assert_eq!(mains.get(&home.project), Some(&main));

    assert_eq!(home.delete(&main).await, StatusCode::CONFLICT);
    assert_eq!(home.delete(&coordinator).await, StatusCode::OK);
    assert_eq!(home.removal(&coordinator, UNDO_FOR_MS + 1), Step::Over);
    assert!(home.listed(&main) && home.listed(&thread));
    let kept = repository.get_session(&home.project, &thread).unwrap();
    assert_eq!(kept.unwrap()["lifecycleState"], "sleeping");
}

#[tokio::test]
async fn nothing_is_done_with_a_deleted_chat_until_undo() {
    let home = Home::new();
    let chat = home.chat("Roses", json!({}));
    assert_eq!(home.delete(&chat).await, StatusCode::OK);
    let token = home.state.auth_token.clone();
    for path in [
        "/api/wakeSession",
        "/api/restorePreviousSession",
        "/api/removeSession",
    ] {
        let (status, body) = home.call(&token, path, &chat).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path}");
        assert_eq!(body["message"], "This chat was deleted.", "{path}: {body}");
    }
    assert_eq!(home.undo(&chat).await, StatusCode::OK);
    assert!(home.listed(&chat));
}

#[tokio::test]
async fn a_deleted_chat_is_not_woken_from_inside_either() {
    let home = Home::new();
    let chat = home.chat("Roses", json!({}));
    assert_eq!(home.delete(&chat).await, StatusCode::OK);
    for path in ["/api/wakeSession", "/api/startSessionProvider"] {
        let params = json!({ "projectId": home.project, "sessionId": chat });
        let answer = dispatch_zmx_lifecycle_http_blocking(
            &home.state,
            path.to_string(),
            uuid::Uuid::new_v4().to_string(),
            params.as_object().unwrap().clone(),
        );
        assert_eq!(answer.response.status(), StatusCode::NOT_FOUND, "{path}");
    }
}

#[tokio::test]
async fn a_mark_the_database_does_not_have_ends_with_the_chat_listed() {
    let home = Home::new();
    let chat = home.chat("Roses", json!({}));
    session_delete::mark_in_memory_only(&home.key(&chat));
    assert!(!home.listed(&chat));
    assert_eq!(home.removal(&chat, UNDO_FOR_MS + 1), Step::Over);
    assert!(home.listed(&chat));
}

#[tokio::test]
async fn a_restart_right_after_the_row_went_finishes_the_rest() {
    let home = Home::new();
    let chat = home.chat("Roses", json!({}));
    let key = home.key(&chat);
    assert_eq!(home.delete(&chat).await, StatusCode::OK);
    let late = chrono::Utc::now().timestamp_millis() + UNDO_FOR_MS + 1;
    assert!(session_delete::begin_removal(&home.db(), &key, late).unwrap());
    home.db()
        .execute("DELETE FROM sessions WHERE sessionId = ?1", [&chat])
        .unwrap();
    session_delete::server_stopped(&key);

    let left = session_delete::load(&home.db()).unwrap();
    assert!(left.iter().any(|(other, _)| *other == key));
    assert_eq!(home.removal(&chat, 0), Step::Over);
    assert!(session_delete::load(&home.db()).unwrap().is_empty());
}

#[tokio::test]
async fn the_lists_agents_read_leave_a_deleted_chat_out() {
    let home = Home::new();
    let chat = home.chat("Roses", json!({}));
    assert_eq!(home.delete(&chat).await, StatusCode::OK);
    let token = home.state.auth_token.clone();
    for (path, params) in [
        ("/api/listSessions", json!({})),
        ("/api/findSessions", json!({ "selector": chat })),
    ] {
        let request = rpc_request(path, &token, json!({ "params": params }));
        let id = uuid::Uuid::new_v4().to_string();
        let answer = route_http(home.state.clone(), request, id).await.response;
        let answer = response_json(answer).await;
        assert_eq!(answer["result"]["sessions"], json!([]), "{path}");
    }
}

impl Home {
    /// Open chats, which a stand-in `zmx` closes.
    fn open_chats<const COUNT: usize>(&self, titles: [&str; COUNT]) -> [String; COUNT] {
        crate::zmx::provider::close_test_zmx::install(self._temp.path());
        let chats = titles.map(|title| self.chat(title, json!({})));
        for chat in &chats {
            self.db()
                .execute(
                    "UPDATE sessions SET lifecycleState = 'running' WHERE sessionId = ?1",
                    [chat],
                )
                .unwrap();
        }
        crate::domain::note_sessions_written();
        chats
    }

    fn leads(&self, coordinator: &str, threads: &[&String]) {
        let (db, project) = (self.db(), &self.project);
        crate::coordinators::insert_coordinator(&db, project, coordinator, "", "").unwrap();
        for thread in threads {
            crate::coordinators::link_thread(&db, project, thread, project, coordinator, "Dig")
                .unwrap();
        }
    }

    fn state_of(&self, chat: &str) -> Value {
        let db = self.db();
        let repository = DomainRepository::new(&db, &self.state.metadata.server_id);
        let session = repository.get_session(&self.project, chat).unwrap();
        session.map_or(Value::Null, |session| session["lifecycleState"].clone())
    }

    /// The removal as the server runs it, away from the async threads.
    async fn removal_of_an_open_chat(&self, chat: &str) -> Step {
        let (state, key) = (self.state.clone(), self.key(chat));
        let late = chrono::Utc::now().timestamp_millis() + UNDO_FOR_MS + 1;
        tokio::task::spawn_blocking(move || remove(&state, &key, late, 1))
            .await
            .unwrap()
    }

    async fn post(&self, path: &str, params: Value) -> (StatusCode, Value) {
        let request = rpc_request(path, &self.state.auth_token, json!({ "params": params }));
        let id = uuid::Uuid::new_v4().to_string();
        let response = route_http(self.state.clone(), request, id).await.response;
        (response.status(), response_json(response).await)
    }
}

#[tokio::test]
async fn deleting_an_open_coordinator_closes_none_of_its_threads() {
    let home = Home::new();
    let [main, coordinator, thread, below, helper] =
        home.open_chats(["Main", "Second", "Its thread", "Its lead", "Its helper"]);
    home.leads(&main, &[]);
    home.leads(&coordinator, &[&thread, &below]);
    home.leads(&below, &[]);
    crate::agents::subworker_links::add_subworker_link(
        &home.db(),
        "",
        &home.key(&helper),
        &home.key(&coordinator),
        "Helper",
    )
    .unwrap();

    assert_eq!(home.delete(&coordinator).await, StatusCode::OK);
    assert_eq!(home.removal_of_an_open_chat(&coordinator).await, Step::Over);
    assert_eq!(home.state_of(&coordinator), Value::Null);
    for chat in [&main, &thread, &below, &helper] {
        assert_eq!(home.state_of(chat), "running", "{chat}");
    }
    let thread = crate::coordinators::read_thread(&home.db(), &home.project, &thread).unwrap();
    assert!(thread.is_none_or(|thread| thread.closed_with_coordinator_at.is_none()));
}

#[tokio::test]
async fn closing_others_leaves_a_deleted_chat_to_its_undo() {
    let home = Home::new();
    let [coordinator, deleted, thread, other] =
        home.open_chats(["Lead", "Deleted", "Its thread", "Other"]);
    home.leads(&coordinator, &[&deleted, &thread]);
    assert_eq!(home.delete(&deleted).await, StatusCode::OK);
    let named = |chat: &str| json!({ "projectId": home.project, "sessionId": chat });

    let only = json!({ "sessions": [named(&deleted)] });
    let (status, _) = home.post("/api/closeSessions", only).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let both = json!({ "sessions": [named(&deleted), named(&other)] });
    let (status, answer) = home.post("/api/closeSessions", both).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(answer["result"]["closedSessions"], json!([named(&other)]));
    assert_eq!(
        answer["result"]["failedSessions"][0]["sessionId"],
        json!(deleted)
    );

    // Its coordinator's close takes the other thread along.
    let mut close = named(&coordinator);
    close["action"] = json!("close");
    let (status, _) = home.post("/api/transitionSession", close).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(home.state_of(&thread), "stopped");
    assert_eq!(home.state_of(&deleted), "running");
    assert_eq!(home.undo(&deleted).await, StatusCode::OK);
    assert!(home.listed(&deleted));
}

#[tokio::test]
async fn a_deleted_coordinator_is_not_the_next_main_one() {
    let home = Home::new();
    let [main, deleted, next] = home.open_chats(["Main", "Deleted", "Next"]);
    for chat in [&main, &deleted, &next] {
        home.leads(chat, &[]);
    }
    let main_now = || {
        let db = home.db();
        let repository = DomainRepository::new(&db, &home.state.metadata.server_id);
        crate::coordinators::main_coordinators(&db, &repository).remove(&home.project)
    };
    assert_eq!(main_now(), Some(main.clone()));
    assert_eq!(home.delete(&deleted).await, StatusCode::OK);
    let close = json!({ "projectId": home.project, "sessionId": main, "action": "close" });
    let (status, _) = home.post("/api/transitionSession", close).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(main_now(), Some(next));
}

#[tokio::test]
async fn a_delete_that_comes_after_the_app_took_it_back_deletes_nothing() {
    let home = Home::new();
    let chat = home.chat("Roses", json!({}));
    home.fill(&chat);
    let before = home.rows(&chat);
    // The app gave up on its Delete and sent the Undo, which overtook it.
    assert_eq!(home.undo(&chat).await, StatusCode::OK);
    let (status, _) = home.delete_without_a_word(&chat).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!home.listed(&chat));

    assert_eq!(home.removal(&chat, UNDO_FOR_MS + 1), Step::Over);
    assert!(home.listed(&chat));
    assert_eq!(home.rows(&chat), before);
}

#[tokio::test]
async fn the_word_for_one_delete_does_not_count_for_a_later_one() {
    let home = Home::new();
    let chat = home.chat("Roses", json!({}));
    let (_, first) = home.delete_without_a_word(&chat).await;
    assert_eq!(home.undo(&chat).await, StatusCode::OK);
    let shown = json!({ "projectId": home.project, "sessionId": chat, "undoShown": first });
    // On its way since then, it marks nothing.
    home.post(session_delete::DELETE_ENDPOINT, shown.clone())
        .await;
    assert!(home.listed(&chat));

    tokio::time::sleep(Duration::from_millis(5)).await;
    home.delete_without_a_word(&chat).await;
    home.post(session_delete::DELETE_ENDPOINT, shown).await;
    // A restart keeps that it wasn't offered.
    session_delete::server_stopped(&home.key(&chat));
    session_delete::load(&home.db()).unwrap();
    assert_eq!(home.removal(&chat, UNDO_FOR_MS + 1), Step::Over);
    assert!(home.listed(&chat));
}

#[tokio::test]
async fn threads_of_a_deleted_coordinator_stand_under_the_main_one_until_undo() {
    let home = Home::new();
    let [main, coordinator, thread] = home.open_chats(["Main", "Second", "Its thread"]);
    home.leads(&main, &[]);
    home.leads(&coordinator, &[&thread]);
    let db = home.db();
    let repository = DomainRepository::new(&db, &home.state.metadata.server_id);
    crate::coordinators::main_coordinators(&db, &repository);
    crate::server::left_workers_refresh::remember_places(&home.state, &repository);
    let mut events = home.state.event_hub.subscribe();
    let mut sent_under = || {
        let mut last = Value::Null;
        while let Ok(event) = events.try_recv() {
            let session = &event["delta"]["session"];
            if session["sessionId"] == thread {
                last = session["coordinatorSessionId"].clone();
            }
        }
        last
    };

    assert_eq!(home.delete(&coordinator).await, StatusCode::OK);
    assert_eq!(sent_under(), json!(main));
    assert_eq!(home.undo(&coordinator).await, StatusCode::OK);
    assert_eq!(sent_under(), json!(coordinator));
}

#[tokio::test]
async fn a_word_without_its_time_is_no_new_delete() {
    let home = Home::new();
    let chat = home.chat("Roses", json!({}));
    for shown in [json!("soon"), json!(1.5), json!(true)] {
        let word = json!({ "projectId": home.project, "sessionId": chat, "undoShown": shown });
        let (status, _) = home.post(session_delete::DELETE_ENDPOINT, word).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    assert!(home.listed(&chat));
}
