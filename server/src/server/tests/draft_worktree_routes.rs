use super::*;
use crate::session_chat_send::test_terminal::{self, TestTerminal};
use std::fs;

// A new chat's worktree tray (`/api/draftWorktree`, worktree_ops/draft_worktree.rs). Starting the
// moved agent needs a live zmx, so these cover what comes before it: the worktree project the
// draft moves into, and the rollback a failure runs.
// -----------------------------------------------------------------------

async fn parent_project(
    state: Arc<AppState>,
    token: &str,
    paths: &crate::paths::GxserverPaths,
    name: &str,
) -> (std::path::PathBuf, String) {
    let parent = paths.root_dir.join(name);
    create_git_repository_for_server_test(&parent);
    let project = add_project_path_for_server_test(state, token, &parent, Some("Parent")).await;
    (
        parent,
        project["projectId"]
            .as_str()
            .expect("projectId")
            .to_string(),
    )
}

fn context_for(state: &AppState, project_id: &str) -> ProjectWorktreeOperationContext {
    let mut params = Map::new();
    params.insert("projectId".to_string(), json!(project_id));
    match resolve_project_worktree_operation_context(state, &params) {
        Ok(context) => context,
        Err(_) => panic!("worktree operation context"),
    }
}

fn move_request(project_id: &str, mode: DraftWorktreeMode, text: &str) -> DraftMoveRequest {
    DraftMoveRequest {
        project_id: project_id.to_string(),
        session_id: "S-draft".to_string(),
        mode,
        base_branch: None,
        worktree_key: None,
        text: text.to_string(),
        image_paths: Vec::new(),
        repos: None,
        holds_first: false,
        draft_version: None,
        first_row: None,
    }
}

async fn project_count(state: Arc<AppState>, token: &str) -> usize {
    let projects = route_http(
        state,
        rpc_request("/api/listProjects", token, json!({ "params": {} })),
        "request-list-projects".to_string(),
    )
    .await;
    response_json(projects.response).await["result"]["projects"]
        .as_array()
        .map(Vec::len)
        .unwrap_or_default()
}

fn branch_exists(repository: &Path, branch: &str) -> bool {
    run_git_status_for_server_test(
        repository,
        &["rev-parse", "--verify", &format!("refs/heads/{branch}")],
    )
    .status
    .success()
}

#[tokio::test]
async fn a_new_worktree_is_a_project_named_from_the_message_and_a_taken_name_gets_a_number() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let state = test_app_state(paths.clone());
    let token = state.auth_token.clone();
    let (parent, project_id) = parent_project(state.clone(), &token, &paths, "draft-parent").await;
    let context = context_for(&state, &project_id);
    let request = move_request(
        &project_id,
        DraftWorktreeMode::NewWorktree,
        "SPX-123 fix copy link",
    );

    let mut made = MadeForMove::default();
    let project = match prepare_worktree_for_move(&state, &context, &request, &mut made).await {
        Ok(project) => project,
        Err(error) => panic!("new worktree for the draft: {}", user_message(error)),
    };
    let path = project["path"].as_str().expect("path").to_string();
    assert!(
        path.ends_with("draft-parent-spx-123-fix-copy-link"),
        "{path}"
    );
    assert_eq!(project["name"], "Parent-spx-123-fix-copy-link");
    assert_eq!(project["worktree"]["parentProjectId"], json!(project_id));
    assert!(branch_exists(&parent, "spx-123-fix-copy-link"));
    assert_eq!(
        run_git_for_server_test(Path::new(&path), &["branch", "--show-current"]).trim(),
        "spx-123-fix-copy-link"
    );
    assert_eq!(
        made.registered_project_id.as_deref(),
        project["projectId"].as_str()
    );

    // The same message again: the name is taken, so Add Worktree's `-2` follows.
    let mut again = MadeForMove::default();
    let second = match prepare_worktree_for_move(&state, &context, &request, &mut again).await {
        Ok(project) => project,
        Err(_) => panic!("second worktree"),
    };
    assert!(
        second["path"]
            .as_str()
            .is_some_and(|path| path.ends_with("draft-parent-spx-123-fix-copy-link-2")),
        "{}",
        second["path"]
    );
    assert!(branch_exists(&parent, "spx-123-fix-copy-link-2"));
    assert_eq!(project_count(state.clone(), &token).await, 3);
}

#[tokio::test]
async fn a_failed_setup_command_takes_back_the_branch_the_folder_and_the_project() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let state = test_app_state(paths.clone());
    let token = state.auth_token.clone();
    let (parent, project_id) =
        parent_project(state.clone(), &token, &paths, "rollback-parent").await;
    let response = route_http(
        state.clone(),
        rpc_request(
            "/api/updateProject",
            &token,
            json!({ "params": { "projectId": project_id, "gitConfig": { "worktreeCommand": "exit 3" } } }),
        ),
        "request-set-failing-setup".to_string(),
    )
    .await;
    assert_eq!(response.response.status(), StatusCode::OK);
    let context = context_for(&state, &project_id);
    let request = move_request(
        &project_id,
        DraftWorktreeMode::NewWorktree,
        "Fix the login loop",
    );

    let mut made = MadeForMove::default();
    let failed = prepare_worktree_for_move(&state, &context, &request, &mut made).await;
    assert!(failed.is_err(), "the setup command fails the move");
    let checkout = made.checkout.clone().expect("the move made a checkout");
    assert!(Path::new(&checkout.path).is_dir());
    assert!(made.registered_project_id.is_some());
    assert_eq!(project_count(state.clone(), &token).await, 2);

    rollback_draft_move(&state, &context, made).await;
    assert!(!Path::new(&checkout.path).exists(), "the folder is removed");
    assert!(
        !branch_exists(&parent, "fix-the-login-loop"),
        "the branch is deleted"
    );
    assert_eq!(
        project_count(state.clone(), &token).await,
        1,
        "the project is unregistered"
    );
    let worktrees = run_git_for_server_test(&parent, &["worktree", "list", "--porcelain"]);
    assert_eq!(worktrees.matches("worktree ").count(), 1, "{worktrees}");
}

#[tokio::test]
async fn an_existing_worktree_is_opened_as_its_project_with_no_new_branch() {
    if !git_available() {
        return;
    }
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().to_path_buf()));
    let state = test_app_state(paths.clone());
    let token = state.auth_token.clone();
    let (parent, project_id) =
        parent_project(state.clone(), &token, &paths, "existing-parent").await;
    let existing = paths.root_dir.join("existing-parent-feature");
    run_git_for_server_test(
        &parent,
        &[
            "worktree",
            "add",
            "-b",
            "feature-x",
            existing.to_str().expect("path"),
        ],
    );
    fs::write(existing.join("marker.txt"), "x\n").expect("marker");
    let branches_before = run_git_for_server_test(&parent, &["branch", "--list"]);
    let context = context_for(&state, &project_id);
    let key = project_worktree_options(&context)
        .await
        .ok()
        .into_iter()
        .flatten()
        .map(project_worktree_option_json)
        .find(|option| option["branch"] == "feature-x")
        .and_then(|option| option["worktreeKey"].as_str().map(str::to_string))
        .expect("the existing worktree is listed");
    let mut request = move_request(&project_id, DraftWorktreeMode::ExistingWorktree, "carry on");
    request.worktree_key = Some(key);

    let mut made = MadeForMove::default();
    let project = match prepare_worktree_for_move(&state, &context, &request, &mut made).await {
        Ok(project) => project,
        Err(_) => panic!("open the existing worktree"),
    };
    assert!(made.checkout.is_none(), "no checkout or branch is made");
    assert!(
        made.registered_project_id.is_some(),
        "it was not a project before"
    );
    assert_eq!(project["worktree"]["parentProjectId"], json!(project_id));
    assert!(project["path"]
        .as_str()
        .is_some_and(|path| path.ends_with("existing-parent-feature")));
    assert_eq!(
        run_git_for_server_test(&parent, &["branch", "--list"]),
        branches_before
    );

    // A failure after opening unregisters the project it registered, and leaves the checkout.
    rollback_draft_move(&state, &context, made).await;
    assert!(existing.join("marker.txt").is_file());
    assert!(branch_exists(&parent, "feature-x"));
    assert_eq!(project_count(state.clone(), &token).await, 1);

    // A worktree that was already a project stays one when a move into it fails.
    let mut opened_before = MadeForMove::default();
    let _ = prepare_worktree_for_move(&state, &context, &request, &mut opened_before).await;
    let mut reopened = MadeForMove::default();
    let context = context_for(&state, &project_id);
    if prepare_worktree_for_move(&state, &context, &request, &mut reopened)
        .await
        .is_err()
    {
        panic!("reopen the existing worktree");
    }
    assert!(reopened.registered_project_id.is_none());
    rollback_draft_move(&state, &context, reopened).await;
    assert_eq!(project_count(state.clone(), &token).await, 2);
}

/// The project of [`new_chat`].
const NEW: &str = "P1new";
/// The window that leaves the chat: its keep-awake ids now and before its restart.
const OWN: [&str; 2] = ["desktop-now", "desktop-before"];

/// The screen of a Claude whose input box holds this.
fn terminal(input: &str) -> TestTerminal {
    TestTerminal {
        claude: true,
        input: input.to_string(),
        ..TestTerminal::default()
    }
}

/// A new chat of Claude's that nobody used, with nothing in its terminal.
fn new_chat(state: &AppState) -> Value {
    let db = open_gxserver_database(&state.paths).expect("open db");
    // Any folder that is there.
    let folder = state.paths.state_db_file.parent().expect("folder");
    db.execute(
        "INSERT OR IGNORE INTO projects (projectId, name, path, createdAt, updatedAt) \
         VALUES (?1, 'Alpha', ?2, '2026-12-29T00:00:00.000Z', '2026-12-29T00:00:00.000Z')",
        [NEW, folder.to_str().expect("folder")],
    )
    .expect("insert project");
    let chat = json!({
        "projectId": NEW, "kind": "agent", "agentId": "claude", "title": "Claude Session",
        "lifecycleState": "running",
        "runtimeSettings": { "draftStatus": "draft", "titleSource": "placeholder" },
    });
    let chat = DomainRepository::new(&db, state.metadata.server_id.as_str())
        .create_session(chat.as_object().expect("chat"), false)
        .expect("create chat");
    test_terminal::open(chat["zmxName"].as_str().expect("zmxName"), terminal(""));
    chat
}

fn id_of(chat: &Value) -> &str {
    chat["sessionId"].as_str().expect("sessionId")
}

/// Runs `sql` for the chat, which is its `?1`.
fn change(state: &AppState, chat: &Value, sql: &str) {
    let db = open_gxserver_database(&state.paths).expect("open db");
    assert_eq!(db.execute(sql, [id_of(chat)]).expect(sql), 1, "{sql}");
}

async fn call(state: &Arc<AppState>, path: &str, params: Value) -> Value {
    let request = rpc_request(path, &state.auth_token, json!({ "params": params }));
    let answer = route_http(state.clone(), request, "request-new-chat".to_string()).await;
    response_json(answer.response).await["result"].clone()
}

/// A client with this keep-awake id shows the chat, or lets go of it.
async fn holds(state: &Arc<AppState>, chat: &Value, holder: &str, release: bool) {
    let sessions = json!([{ "projectId": NEW, "sessionId": id_of(chat) }]);
    let params = json!({ "holderId": holder, "release": release, "sessions": sessions });
    let held = call(state, "/api/holdSessionsAwake", params).await;
    assert_eq!(held["unknownSessions"], json!([]));
}

/// Whether `/api/draftWorktree` would close the chat for a client with the ids `shown_by` that
/// leaves it as unused. Not asked through the route: closing needs zmx, which a test runner doesn't
/// have, so its answer is "not closed" there for every chat.
async fn closes(state: &AppState, chat: &Value, came_back: bool, shown_by: &[&str]) -> bool {
    let params = json!({ "unused": true, "cameBack": came_back, "shownBy": shown_by });
    let params = params.as_object().expect("params");
    left_draft_is_unused(state, params, NEW, id_of(chat))
        .await
        .expect("a decision")
}

// Each chat that has to stay would close just before what keeps it, or right after it.

#[tokio::test]
async fn a_new_chat_left_as_unused_stays_when_something_is_in_it() {
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    for what in [
        "INSERT INTO session_chat_drafts (projectId, sessionId, content, originClientId, updatedAt) \
         VALUES ('P1new', ?1, 'typed on the phone', 'phone', '2026-12-29T00:01:00.000Z')",
        "UPDATE sessions SET runtimeSettingsJson = \
         json_set(runtimeSettingsJson, '$.firstUserMessage', 'typed in the terminal') \
         WHERE sessionId = ?1",
        "UPDATE sessions SET runtimeSettingsJson = \
         json_set(runtimeSettingsJson, '$.titleSource', 'user') WHERE sessionId = ?1",
    ] {
        let chat = new_chat(&state);
        assert!(closes(&state, &chat, false, &OWN).await, "before {what}");
        change(&state, &chat, what);
        assert!(!closes(&state, &chat, false, &OWN).await, "after {what}");
    }
}

#[tokio::test]
async fn a_new_chat_with_something_that_cannot_be_read_stays() {
    for table in [
        "session_chat_queued_prompts",
        "session_chat_first_messages",
        "coordinators",
        "coordinator_threads",
        "stashed_prompts",
        "session_agent_notes",
    ] {
        let temp = tempfile::tempdir().expect("tempdir");
        let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
        let chat = new_chat(&state);
        let started = "UPDATE sessions SET runtimeSettingsJson = \
             json_set(runtimeSettingsJson, '$.agentSessionId', 'started') WHERE sessionId = ?1";
        change(&state, &chat, started);
        // First without the table: what was read once may be kept in memory.
        let db = open_gxserver_database(&state.paths).expect("open db");
        let rename = |from: &str, to: &str| {
            db.execute_batch(&format!("ALTER TABLE {from} RENAME TO {to}"))
                .expect(table);
        };
        rename(table, "out_of_reach");
        assert!(!closes(&state, &chat, false, &OWN).await, "{table}");
        rename("out_of_reach", table);
        assert!(closes(&state, &chat, false, &OWN).await, "{table}");
    }
}

#[tokio::test]
async fn a_new_chat_with_an_opener_that_could_not_be_written_stays() {
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let chat = new_chat(&state);
    holds(&state, &chat, "desktop-now", false).await;
    assert!(closes(&state, &chat, false, &OWN).await);
    let db = open_gxserver_database(&state.paths).expect("open db");
    db.execute_batch(
        "CREATE TRIGGER full BEFORE INSERT ON new_chat_openers \
         BEGIN SELECT RAISE(ABORT, 'no room'); END",
    )
    .expect("no more openers");
    holds(&state, &chat, "gxphone-1", false).await;
    db.execute_batch("DROP TRIGGER full").expect("room again");
    assert!(!closes(&state, &chat, false, &OWN).await);
    // The next report of anyone writes it.
    holds(&state, &chat, "desktop-now", false).await;
    let phone = "UPDATE new_chat_openers SET openedBy = 'desktop-before' \
         WHERE openedBy = 'gxphone-1' AND sessionId = ?1";
    assert!(!closes(&state, &chat, false, &OWN).await);
    change(&state, &chat, phone);
    assert!(closes(&state, &chat, false, &OWN).await);
}

#[tokio::test]
async fn a_new_chat_that_anyone_else_ever_opened_stays() {
    use crate::new_chat_openers::{note_in, TERMINAL};

    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let server = &state.metadata.server_id;

    // The window's own reports are no reason, also those from before its restart. One that came
    // back must have them: without any, nobody's reports may have arrived.
    let chat = new_chat(&state);
    assert!(closes(&state, &chat, false, &OWN).await);
    assert!(!closes(&state, &chat, true, &OWN).await);
    holds(&state, &chat, "desktop-before", false).await;
    holds(&state, &chat, "desktop-now", false).await;
    for came_back in [false, true] {
        assert!(closes(&state, &chat, came_back, &OWN).await, "{came_back}");
    }
    // A phone that opened it and was put away.
    holds(&state, &chat, "gxphone-1", false).await;
    holds(&state, &chat, "gxphone-1", true).await;
    for came_back in [false, true] {
        assert!(!closes(&state, &chat, came_back, &OWN).await, "{came_back}");
    }

    // The window read it over this computer's link, where it goes by its own computer's id.
    let chat = new_chat(&state);
    note_in(&state.paths, server, NEW, id_of(&chat), "S9here");
    assert!(closes(&state, &chat, false, &[OWN[0], "S9here"]).await);
    assert!(!closes(&state, &chat, false, &OWN).await);

    // Someone looked at its terminal.
    let chat = new_chat(&state);
    assert!(closes(&state, &chat, false, &OWN).await);
    note_in(&state.paths, server, NEW, id_of(&chat), TERMINAL);
    assert!(!closes(&state, &chat, false, &OWN).await);

    // An older gxserver made it: who opened it is not known.
    let chat = new_chat(&state);
    holds(&state, &chat, "desktop-now", false).await;
    for came_back in [false, true] {
        assert!(closes(&state, &chat, came_back, &OWN).await, "{came_back}");
    }
    let made_here = "DELETE FROM new_chat_openers WHERE openedBy = '' AND sessionId = ?1";
    change(&state, &chat, made_here);
    for came_back in [false, true] {
        assert!(!closes(&state, &chat, came_back, &OWN).await, "{came_back}");
    }

    // The record goes with the chat.
    change(&state, &chat, "DELETE FROM sessions WHERE sessionId = ?1");
    let db = open_gxserver_database(&state.paths).expect("open db");
    let left: i64 = db
        .query_row(
            "SELECT COUNT(*) FROM new_chat_openers WHERE sessionId = ?1",
            [id_of(&chat)],
            |row| row.get(0),
        )
        .expect("count");
    assert_eq!(left, 0);
}

#[tokio::test]
async fn words_in_the_terminal_keep_a_new_chat_that_came_back() {
    use crate::server::empty_session_cleanup_runtime::agent_input_is_empty;

    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
    let unreadable = TestTerminal {
        screen: Some(None),
        ..TestTerminal::default()
    };
    let gone = TestTerminal {
        gone: true,
        ..unreadable.clone()
    };
    // The last one: once its row says it sleeps. The row may be wrong about that, so only a terminal
    // that is gone counts as empty then.
    for (what, screen, empty, asleep) in [
        ("empty", terminal(""), true, true),
        ("words", terminal("half a thought"), false, false),
        ("unreadable", unreadable, false, false),
        ("gone", gone, false, true),
    ] {
        let mut chat = new_chat(&state);
        let zmx_name = chat["zmxName"].as_str().expect("zmxName").to_string();
        holds(&state, &chat, "desktop-before", false).await;
        assert!(closes(&state, &chat, true, &OWN).await, "before {what}");
        test_terminal::open(&zmx_name, screen);
        assert_eq!(agent_input_is_empty(&chat).await, empty, "{what}");
        assert_eq!(closes(&state, &chat, true, &OWN).await, empty, "{what}");
        chat["lifecycleState"] = json!("sleeping");
        assert_eq!(agent_input_is_empty(&chat).await, asleep, "{what}, asleep");
    }
}
