//! "Enable leads for this project" (agents/lead_links/project_switch.rs): the user's click in the
//! app turns it on, and nothing else does. One test for each way an agent could try.

use super::*;
use crate::agents::lead_links::{
    handle_project_leads_endpoint, project_allows_leads, LEAD_LINKS_ENDPOINT,
    PROJECT_LEADS_ENDPOINT,
};
use crate::security::{Principal, SessionRole};

struct Rig {
    _temp: tempfile::TempDir,
    state: Arc<AppState>,
    /// The desktop app's session, as it opens it: a door session.
    app: String,
    project: String,
}

async fn rig(server_id: &str) -> Rig {
    let temp = tempfile::tempdir().expect("tempdir");
    let paths = get_gxserver_paths(Some(temp.path().join("state")));
    std::fs::create_dir_all(paths.config_file.parent().expect("config directory"))
        .expect("create config directory");
    let state = test_app_state_for(paths, server_id);
    let now = crate::security::now_ms();
    let app = state
        .security
        .session_tokens
        .mint_door("test-desktop", now + 60_000, now);
    let folder = temp.path().join("shop");
    std::fs::create_dir_all(&folder).expect("project folder");
    let token = state.auth_token.clone();
    let project = add_project(&state, &token, &folder).await;
    Rig {
        _temp: temp,
        state,
        app,
        project,
    }
}

async fn add_project(state: &Arc<AppState>, token: &str, folder: &Path) -> String {
    add_project_path_for_server_test(state.clone(), token, folder, None).await["projectId"]
        .as_str()
        .expect("projectId")
        .to_string()
}

/// One call through the whole HTTP entry, which settles who is calling. `in_session`: the session
/// the CLI names when it runs in a Ghostex pane.
async fn call(
    state: &Arc<AppState>,
    path: &str,
    token: &str,
    in_session: Option<&str>,
    params: Value,
) -> (StatusCode, Value) {
    let mut request = rpc_request(
        path,
        token,
        json!({ "protocolVersion": 1, "params": params }),
    );
    if let Some(session) = in_session {
        request.headers_mut().insert(
            crate::audit::CALLER_SESSION_HEADER,
            session.parse().expect("header value"),
        );
    }
    let response = handle_http_request(state.clone(), request)
        .await
        .expect("response");
    (response.status(), response_json(response).await)
}

fn set(project: &str, on: bool) -> Value {
    json!({ "op": "set", "projectId": project, "on": on })
}

fn allowed(state: &AppState, project: &str) -> bool {
    let db = crate::storage::open_gxserver_database(&state.paths).expect("database");
    project_allows_leads(&db, project).expect("read the switch")
}

/// Whether a chat of `project` may start leads: it asks before it creates anything.
async fn chat_may_lead(state: &Arc<AppState>, project: &str) -> bool {
    let agent = state
        .security
        .session_tokens
        .mint_session(project, "G1abc", SessionRole::Agent);
    let (_, body) = call(
        state,
        LEAD_LINKS_ENDPOINT,
        &agent,
        None,
        json!({ "op": "check", "leadProjectId": project, "leadSessionId": "G1abc" }),
    )
    .await;
    // The chat itself was never made, so past the question the answer is "not found".
    !body["message"]
        .as_str()
        .unwrap_or_default()
        .contains("Lead mode is locked")
}

#[tokio::test(flavor = "multi_thread")]
async fn the_users_click_in_the_app_lets_the_projects_chats_lead_and_takes_it_back() {
    let rig = rig("S4a").await;
    let other = rig._temp.path().join("other");
    std::fs::create_dir_all(&other).expect("folder");
    let other = add_project(&rig.state, &rig.state.auth_token.clone(), &other).await;
    assert!(!allowed(&rig.state, &rig.project), "off at first");
    assert!(!chat_may_lead(&rig.state, &rig.project).await);

    let (status, body) = call(
        &rig.state,
        PROJECT_LEADS_ENDPOINT,
        &rig.app,
        None,
        set(&rig.project, true),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["result"]["projectIds"], json!([rig.project]));
    assert!(chat_may_lead(&rig.state, &rig.project).await);
    assert!(
        !chat_may_lead(&rig.state, &other).await,
        "another project stays as it was"
    );

    let (status, body) = call(
        &rig.state,
        PROJECT_LEADS_ENDPOINT,
        &rig.app,
        None,
        set(&rig.project, false),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(!chat_may_lead(&rig.state, &rig.project).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn no_agent_and_no_command_line_turns_it_on() {
    let rig = rig("S4b").await;
    let tokens = &rig.state.security.session_tokens;
    let agent = tokens.mint_session(&rig.project, "G1abc", SessionRole::Agent);
    let coordinator = tokens.mint_session(&rig.project, "G2abc", SessionRole::Coordinator);
    let thread = tokens.mint_session(&rig.project, "G3abc", SessionRole::Thread);
    let token_file = rig.state.auth_token.clone();
    let pane = format!("S4b:{}:G1abc", rig.project);
    for (who, token, in_session) in [
        ("an agent", agent.as_str(), None),
        ("a coordinator", coordinator.as_str(), None),
        ("a coordinator's thread", thread.as_str(), None),
        (
            "the command line in a Ghostex pane",
            token_file.as_str(),
            Some(pane.as_str()),
        ),
        // Any program of the user's can read the token file, also while no app has signed in yet.
        (
            "the command line, or a call with the token file",
            token_file.as_str(),
            None,
        ),
    ] {
        let (status, body) = call(
            &rig.state,
            PROJECT_LEADS_ENDPOINT,
            token,
            in_session,
            set(&rig.project, true),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{who}: {body}");
        assert!(!allowed(&rig.state, &rig.project), "{who}");
    }
}

/// A page, an extension, a Collab guest, a phone, another computer: each kind of caller there is.
#[test]
fn only_the_apps_own_session_is_the_user_here() {
    let temp = tempfile::tempdir().expect("tempdir");
    let state = test_app_state_for(get_gxserver_paths(Some(temp.path().to_path_buf())), "S4c");
    let db = crate::storage::open_gxserver_database(&state.paths).expect("database");
    let params = set("P1abc", true).as_object().cloned().expect("params");
    for caller in [
        Principal::Device {
            device_id: "phone".into(),
        },
        Principal::Session {
            project_id: "P1abc".into(),
            session_id: "G1abc".into(),
            role: SessionRole::Head,
        },
        Principal::LocalAgent,
        Principal::Peer {
            server_id: "S5x".into(),
            name: "Laptop".into(),
            user_acted: None,
        },
        Principal::Peer {
            server_id: "S5x".into(),
            name: "Laptop".into(),
            user_acted: Some(true),
        },
        Principal::Guest {
            share_id: "share".into(),
        },
        Principal::Extension {
            extension_id: "extension".into(),
        },
        Principal::Anonymous,
    ] {
        let refused = handle_project_leads_endpoint(&caller, &db, &params).unwrap_err();
        assert_eq!(refused.code, "forbidden", "{}", caller.kind());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn another_computer_cannot_turn_it_on() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let rig = rig("S4d").await;
    let (status, granted) = call(
        &rig.state,
        "/api/issueComputerGrant",
        &rig.state.auth_token.clone(),
        None,
        json!({ "serverId": "S6h", "name": "Laptop", "agentAccess": true, "rotate": false }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{granted}");
    let peer = granted["result"]["peerToken"].as_str().expect("a token");
    let (status, body) = call(
        &rig.state,
        PROJECT_LEADS_ENDPOINT,
        peer,
        None,
        set(&rig.project, true),
    )
    .await;
    assert_ne!(status, StatusCode::OK, "{body}");
    assert!(!allowed(&rig.state, &rig.project));
    // Nor does a phone's connection or another computer's reach the route at all.
    let endpoint = crate::protocol::endpoint_for(PROJECT_LEADS_ENDPOINT).expect("endpoint");
    assert!(!crate::protocol::is_remote_endpoint_allowed(
        crate::protocol::ListenerKind::Remote,
        endpoint.permission
    ));
}

#[tokio::test(flavor = "multi_thread")]
async fn neither_the_projects_record_nor_a_saved_or_synced_setting_turns_it_on() {
    let rig = rig("S4e").await;
    let agent =
        rig.state
            .security
            .session_tokens
            .mint_session(&rig.project, "G1abc", SessionRole::Agent);
    let wanted = json!({
        "projectId": rig.project,
        "projectLeads": true,
        "leadEnabledProjects": { "projects": { rig.project.clone(): "2026-12-29" } },
        "launchSettings": { "projectLeads": true },
        "runtimeSettings": { "projectLeads": true },
    });
    call(&rig.state, "/api/updateProject", &agent, None, wanted).await;
    assert!(!allowed(&rig.state, &rig.project), "the project's record");

    // Settings, which sync between computers, hold no copy of it, and the API takes none.
    let patch = json!({ "projectLeads": true, "leadEnabledProjects.v1": { "projects": {} } });
    let refused = crate::settings_agent_writable::refused_keys(patch.as_object().expect("a patch"));
    assert_eq!(refused.len(), 2, "{refused:?}");
    std::fs::write(
        &rig.state.paths.config_file,
        json!({ "projectLeads": { rig.project.clone(): true } }).to_string(),
    )
    .expect("write");
    assert!(!allowed(&rig.state, &rig.project), "a setting");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_worktree_follows_its_project_only_when_git_says_it_is_one() {
    if !git_available() {
        return;
    }
    let rig = rig("S4f").await;
    let token = rig.state.auth_token.clone();
    let main = rig._temp.path().join("main");
    create_git_repository_for_server_test(&main);
    let main_id = add_project(&rig.state, &token, &main).await;
    let worktree = rig._temp.path().join("main-fix");
    run_git_for_server_test(
        &main,
        &[
            "worktree",
            "add",
            "-b",
            "fix",
            worktree.to_str().expect("path"),
        ],
    );
    let worktree_id = add_project(&rig.state, &token, &worktree).await;
    let (status, body) = call(
        &rig.state,
        PROJECT_LEADS_ENDPOINT,
        &rig.app,
        None,
        set(&main_id, true),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(allowed(&rig.state, &worktree_id));

    // A project whose record an agent rewrote to name that project as its own stays locked.
    let agent =
        rig.state
            .security
            .session_tokens
            .mint_session(&rig.project, "G1abc", SessionRole::Agent);
    let (_, body) = call(
        &rig.state,
        "/api/updateProject",
        &agent,
        None,
        json!({ "projectId": rig.project, "worktree": { "parentProjectId": main_id, "name": "x" } }),
    )
    .await;
    assert_eq!(
        body["result"]["project"]["worktree"]["parentProjectId"], main_id,
        "the record itself is an agent's to write: {body}"
    );
    assert!(!allowed(&rig.state, &rig.project));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_removed_project_takes_its_switch_along() {
    let rig = rig("S4g").await;
    call(
        &rig.state,
        PROJECT_LEADS_ENDPOINT,
        &rig.app,
        None,
        set(&rig.project, true),
    )
    .await;
    assert!(allowed(&rig.state, &rig.project));
    let db = crate::storage::open_gxserver_database(&rig.state.paths).expect("database");
    crate::domain::DomainRepository::new(&db, "S4g")
        .remove_project(&rig.project)
        .expect("remove");
    assert!(!allowed(&rig.state, &rig.project));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_pane_leads_only_itself_and_with_the_users_word() {
    let rig = rig("S4h").await;
    let token = rig.state.auth_token.clone();
    let project = rig.project.clone();
    let check =
        |lead: &str| json!({ "op": "check", "leadProjectId": project, "leadSessionId": lead });
    for pane in [
        format!("S4h:{project}:G1abc"),
        format!("S4h-{project}-G1abc"),
    ] {
        let (_, body) = call(
            &rig.state,
            LEAD_LINKS_ENDPOINT,
            &token,
            Some(&pane),
            check("G1abc"),
        )
        .await;
        let message = body["message"].as_str().unwrap_or_default();
        assert!(message.contains("Lead mode is locked"), "{pane}: {body}");
        let (_, body) = call(
            &rig.state,
            LEAD_LINKS_ENDPOINT,
            &token,
            Some(&pane),
            check("G2abc"),
        )
        .await;
        let message = body["message"].as_str().unwrap_or_default();
        assert!(message.contains("only link sessions to itself"), "{body}");
    }
    // The user's own terminal, outside Ghostex, may as before.
    let (_, body) = call(
        &rig.state,
        LEAD_LINKS_ENDPOINT,
        &token,
        None,
        check("G1abc"),
    )
    .await;
    assert_eq!(body["message"], "The lead was not found on this computer.");
}
