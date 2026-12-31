//! Chats whose saved Claude or Codex account was removed from Ghostex (Q3646, issue #3251 part 4):
//! - Nothing changes before an explicit user click or CLI command.
//! - Waiting messages stay queued under "Account removed" instead of failing or burning wakes.
//! - Clicking "Use this computer's login" requires the user's own caller, unbinds the session,
//!   links any private cswap/xswap conversation into the default home, and delivers waiting messages.
//! - `ghostex agents switch-account --computer-login` (`switchSession` with `useOwnLogin`) works
//!   with 0 saved accounts, requires `--user-named` for agent callers, refuses Claude Cloud, and
//!   keeps command flags intact.

use super::connected_computers_routes::{post, temp_state};
use super::limit_carry_on::{Chat, Host};
use super::limit_hold::all_taken;
use super::*;
use crate::accounts::{endpoint, model::*, removed_account, store};
use crate::session_chat_queue_runtime as queue;
use axum::http::StatusCode;
use serde_json::{json, Map, Value};
use std::fs;
use std::path::PathBuf;
use std::time::Duration;

fn saved_account(id: &str, provider: Provider, selector: &str, name: &str) -> SavedAccount {
    SavedAccount {
        id: id.to_string(),
        provider,
        selector: selector.to_string(),
        identity: format!("user-{selector}@example.com:org-{selector}"),
        name: name.to_string(),
        color: String::new(),
        indicator: String::new(),
        show_in_titlebar: false,
        eligible: true,
        shared_history: true,
        disabled: None,
        user_disabled: false,
        rigid: false,
        login_expired_at: None,
        login_confirmed_at: None,
        signed_in_at: None,
        synced: None,
        sign_in_ignored: false,
        keep_apart: false,
    }
}

fn write_registry(state: &AppState, accounts: Vec<SavedAccount>) {
    let db = open_gxserver_database(&state.paths).unwrap();
    let mut registry = store::read(&db).unwrap();
    registry.accounts = accounts;
    store::write(&db, &registry).unwrap();
}

/// Creates a project + session bound to a removed account and returns `(project_id, session_id, cwd)`.
fn seed_removed_session(
    state: &AppState,
    label: &str,
    provider: Provider,
    lifecycle: &str,
    agent_session_id: Option<&str>,
    extra_runtime: Value,
) -> (String, String, PathBuf) {
    let db = open_gxserver_database(&state.paths).unwrap();
    let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let cwd = state.paths.root_dir.join(format!("repo-{label}"));
    fs::create_dir_all(&cwd).unwrap();
    let agent_id = provider.id();
    let project = repo
        .create_project(
            json!({
                "name": format!("Project {label}"),
                "path": cwd.to_string_lossy(),
                "agents": [
                    { "agentId": "claude", "name": "Claude", "icon": "claude", "command": "claude" },
                    { "agentId": "codex", "name": "Codex", "icon": "codex", "command": "codex" },
                ],
            })
            .as_object()
            .unwrap(),
        )
        .unwrap();
    let project_id = project["projectId"].as_str().unwrap().to_string();
    let helper = provider.helper();
    let base_cmd = match provider {
        Provider::Claude => "claude --model opus --dangerously-skip-permissions",
        Provider::Codex => "codex --dangerously-bypass-approvals-and-sandbox",
        Provider::Grok => "grok",
    };
    let wrapped_cmd = format!("/usr/bin/{helper} run 1 --share-history -- {base_cmd}");
    let mut runtime = json!({
        "accountId": format!("{agent_id}:removed-work"),
        "accountName": "Work",
        "accountProvider": agent_id,
        "accountSlot": "1",
        "accountBaseCommand": base_cmd,
        "accountCommand": wrapped_cmd,
        "agentCommand": wrapped_cmd,
        "nonCliMode": true,
        "acpMode": true,
        "acpFamily": agent_id,
    });
    if let Some(conv_id) = agent_session_id {
        runtime["agentSessionId"] = json!(conv_id);
        runtime["hasConversation"] = json!(true);
        runtime["firstUserMessage"] = json!("hi");
    }
    if let Some(extra) = extra_runtime.as_object() {
        for (k, v) in extra {
            runtime[k] = v.clone();
        }
    }
    let session = repo
        .create_session(
            json!({
                "projectId": project_id,
                "kind": "agent",
                "agentId": agent_id,
                "title": "Removed account chat",
                "cwd": cwd.to_string_lossy(),
                "lifecycleState": lifecycle,
                "runtimeSettings": runtime,
                "launchSettings": {},
            })
            .as_object()
            .unwrap(),
            false,
        )
        .unwrap();
    let session_id = session["sessionId"].as_str().unwrap().to_string();
    (project_id, session_id, cwd)
}

fn read_runtime(state: &AppState, project_id: &str, session_id: &str) -> Value {
    let db = open_gxserver_database(&state.paths).unwrap();
    DomainRepository::new(&db, state.metadata.server_id.as_str())
        .get_session(project_id, session_id)
        .unwrap()
        .unwrap()["runtimeSettings"]
        .clone()
}

fn waiting_rows(
    state: &AppState,
    project_id: &str,
    session_id: &str,
) -> Vec<crate::session_chat_queue::SessionChatQueuedPrompt> {
    let db = open_gxserver_database(&state.paths).unwrap();
    crate::session_chat_queue::read_session_chat_queue_snapshot_with(&db, project_id, session_id)
        .queue
}

fn start_queue_for(state: &Arc<AppState>) -> tokio::sync::broadcast::Sender<()> {
    let (stop, stopped) = tokio::sync::broadcast::channel(1);
    queue::SessionChatQueueRuntime::new(
        state.paths.clone(),
        state.metadata.server_id.clone(),
        queue::session_chat_queue_sender_factory(state),
        crate::session_chat_model_selection::sender(state),
        queue::session_chat_queue_publisher_factory(state),
        queue::session_chat_queue_notice_reader(state),
        queue::session_chat_queue_limit_reader(state),
        queue::session_chat_queue_composer_reader(state),
        queue::session_chat_queue_compacting_refresher(state),
        queue::session_chat_queue_waker(state),
        queue::session_chat_queue_stuck_notifier(state),
        queue::session_chat_queue_input_box_reloader(state),
    )
    .start(stopped);
    stop
}

#[tokio::test(flavor = "multi_thread")]
async fn removed_account_holds_messages_and_shows_card_without_auto_switching() {
    let (_dir, state) = temp_state("Srem1");
    write_registry(&state, Vec::new());
    let (project_id, session_id, _) = seed_removed_session(
        &state,
        "rem1",
        Provider::Claude,
        "sleeping",
        Some("conv-removed-1"),
        json!({}),
    );

    removed_account::restore(&state);
    let _queue = start_queue_for(&state);

    // The card is surfaced on sleeping chat reads with the primary "Use this computer's login" button.
    let card = removed_account::card(&project_id, &session_id).expect("removed-account card");
    let card_json = card.to_value();
    assert_eq!(card_json["kind"], "loginExpired");
    assert_eq!(card_json["actions"][0]["id"], "useOwnLogin");
    assert_eq!(
        card_json["actions"][0]["label"],
        "Use this computer's login"
    );
    assert_eq!(card_json["actions"][0]["kind"], "restartAgent");
    assert_eq!(card_json["actions"][0]["primary"], true);

    // Session accounts state reports `accountRemoved: true` and remembers the removed name.
    let mut sess_req = Map::new();
    sess_req.insert("operation".into(), json!("session"));
    sess_req.insert("projectId".into(), json!(project_id));
    sess_req.insert("sessionId".into(), json!(session_id));
    let accounts_state = endpoint::dispatch(&state, &sess_req).unwrap();
    assert_eq!(accounts_state["session"]["accountRemoved"], true);
    assert_eq!(accounts_state["session"]["removedAccountName"], "Work");

    // Direct send holds the message in the queue instead of failing with `accountUnavailable`.
    let body = json!({
        "params": {
            "projectId": project_id,
            "sessionId": session_id,
            "text": "Please stay queued until I pick a login",
            "interrupt": false,
        }
    });
    let routed = crate::session_chat_send::handle_send_session_chat_message_http(
        &state,
        "/api/sendSessionChatMessage".to_string(),
        "r-hold".to_string(),
        &body,
    )
    .await;
    let res = response_json(routed.response).await;
    assert_eq!(res["ok"], true, "{res}");
    assert_eq!(res["result"]["queued"], true, "{res}");
    queue::kick_session_chat_queue();

    let mut held_label = false;
    for _ in 0..100 {
        let rows = waiting_rows(&state, &project_id, &session_id);
        if rows.len() == 1
            && rows[0].state == "queued"
            && rows[0].wait_label.as_deref() == Some("Account removed")
            && rows[0]
                .wait_reason
                .as_deref()
                .unwrap_or_default()
                .contains("Use this computer")
        {
            held_label = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        held_label,
        "expected waiting row held with Account removed; rows={:?}",
        waiting_rows(&state, &project_id, &session_id)
    );

    // Nothing changed on the session before a user click.
    let runtime = read_runtime(&state, &project_id, &session_id);
    assert_eq!(runtime["accountId"], "claude:removed-work");
}

#[tokio::test]
async fn card_click_requires_users_own_caller_and_unbinds_to_own_login_and_links_transcript() {
    let (_dir, state) = temp_state("Srem2");
    write_registry(&state, Vec::new());
    let conv_id = "11111111-2222-3333-4444-555555555555";
    let (project_id, session_id, cwd) = seed_removed_session(
        &state,
        "rem2",
        Provider::Claude,
        "sleeping",
        Some(conv_id),
        json!({
            "accountRecovery": {
                "status": "needsAttention",
                "trigger": "loginExpired",
                "attempt": 0,
                "reason": "Account removed",
                "updatedAt": "2026-12-30T10:00:00.000Z"
            }
        }),
    );
    removed_account::restore(&state);

    // Put a private cswap conversation transcript under `<home>/.local/share/claude-swap/sessions/...`
    // so we prove clicking "Use this computer's login" hard-links it into `~/.claude/projects/...`.
    let encoded = cwd
        .to_string_lossy()
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
        .collect::<String>();
    let cswap_file = state
        .paths
        .home_dir
        .join(".local/share/claude-swap/sessions/1/projects")
        .join(&encoded)
        .join(format!("{conv_id}.jsonl"));
    fs::create_dir_all(cswap_file.parent().unwrap()).unwrap();
    fs::write(&cswap_file, "{\"type\":\"user\",\"message\":\"hello\"}\n").unwrap();

    // Mark an owner device so agent/token-file callers are distinguished from the user's own app.
    state.security.note_owner_device(crate::security::now_ms());
    let agent = state.security.session_tokens.mint_session(
        &project_id,
        &session_id,
        crate::security::SessionRole::Agent,
    );

    let click_params = json!({
        "projectId": project_id,
        "sessionId": session_id,
        "kind": "restartAgent",
        "actionId": "useOwnLogin",
    });

    // An agent caller cannot click "Use this computer's login".
    let (status, body) = post(
        &state,
        "/api/answerSessionChatPrompt",
        &agent,
        click_params.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(
        read_runtime(&state, &project_id, &session_id)["accountId"],
        "claude:removed-work"
    );

    // The user's own app clicks the card button (its door session opens other routes only):
    // unbinds, preserves flags, links history.
    let (status, body) = post(
        &state,
        "/api/answerSessionChatPrompt",
        &state.auth_token,
        click_params,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["ok"], true, "{body}");

    let runtime = read_runtime(&state, &project_id, &session_id);
    assert!(
        runtime["accountId"].is_null(),
        "accountId must be null to preserve explicit own-login across rebuilds: {runtime}"
    );
    assert!(runtime.get("accountSlot").is_none());
    assert!(runtime.get("accountName").is_none());
    assert!(runtime.get("accountRecovery").is_none());
    assert_eq!(
        runtime["accountCommand"],
        "claude --model opus --dangerously-skip-permissions"
    );
    assert_eq!(runtime["accountSwitch"]["toOwnLogin"], true);
    assert_eq!(runtime["accountSwitch"]["fromAccountName"], "Work");
    assert!(
        removed_account::card(&project_id, &session_id).is_none(),
        "card clears once unbound"
    );

    // The transcript was linked into the computer's default Claude home.
    let default_file = ghostex_paths::agent_homes::claude_default_home(&state.paths.home_dir)
        .join("projects")
        .join(&encoded)
        .join(format!("{conv_id}.jsonl"));
    assert!(
        default_file.is_file(),
        "expected linked transcript at {}",
        default_file.display()
    );
}

#[tokio::test]
async fn cli_switch_session_computer_login_gate_and_claude_cloud_refusal() {
    let (_dir, state) = temp_state("Srem3");
    write_registry(&state, Vec::new());
    let (project_id, session_id, _) = seed_removed_session(
        &state,
        "rem3",
        Provider::Codex,
        "sleeping",
        Some("codex-conv-3"),
        json!({}),
    );

    // The conversation lies in the account's own Codex Swap folder.
    let xswap_file = crate::accounts::launch::xswap_root(&state.paths.home_dir)
        .join("accounts/1/sessions/2026/12/30/rollout-2026-12-30-codex-conv-3.jsonl");
    fs::create_dir_all(xswap_file.parent().unwrap()).unwrap();
    fs::write(&xswap_file, "{\"type\":\"session_meta\"}\n").unwrap();

    // Passing both account and useOwnLogin is refused.
    let mut both = Map::new();
    both.insert("operation".into(), json!("switchSession"));
    both.insert("projectId".into(), json!(project_id));
    both.insert("sessionId".into(), json!(session_id));
    both.insert("account".into(), json!("1"));
    both.insert("useOwnLogin".into(), json!(true));
    both.insert(crate::accounts::usage_only::USER_ASKED.into(), json!(true));
    assert!(endpoint::dispatch(&state, &both).is_err());

    // Agent caller without --user-named is refused.
    let mut agent_no_word = Map::new();
    agent_no_word.insert("operation".into(), json!("switchSession"));
    agent_no_word.insert("projectId".into(), json!(project_id));
    agent_no_word.insert("sessionId".into(), json!(session_id));
    agent_no_word.insert("useOwnLogin".into(), json!(true));
    let err = endpoint::dispatch(&state, &agent_no_word).unwrap_err();
    assert!(
        err.message.contains("--user-named"),
        "expected --user-named guidance, got: {}",
        err.message
    );

    // Nor does a direct `select` marked as an agent's, whatever else it says about the user.
    let mut agent_select = agent_no_word.clone();
    agent_select.insert("operation".into(), json!("select"));
    agent_select.insert("userNamed".into(), json!(true));
    agent_select.insert(crate::accounts::usage_only::USER_ASKED.into(), json!(true));
    agent_select.insert(crate::accounts::named_by::BY_AGENT.into(), json!(true));
    let err = endpoint::dispatch(&state, &agent_select).unwrap_err();
    assert!(err.message.contains("--user-named"), "{}", err.message);

    // Agent caller WITH --user-named succeeds even with 0 saved accounts and keeps command flags.
    let mut agent_with_word = agent_no_word.clone();
    agent_with_word.insert("userNamed".into(), json!(true));
    agent_with_word.insert(crate::accounts::named_by::BY_AGENT.into(), json!(true));
    let out = endpoint::dispatch(&state, &agent_with_word).unwrap();
    assert_eq!(out["account"]["useOwnLogin"], true);
    assert_eq!(out["account"]["name"], "This computer's login");
    let runtime = read_runtime(&state, &project_id, &session_id);
    assert!(runtime["accountId"].is_null(), "{runtime}");
    assert_eq!(
        runtime["accountCommand"],
        "codex --dangerously-bypass-approvals-and-sandbox"
    );

    // Codex rollout file was linked into default ~/.codex/sessions/...
    let default_codex = ghostex_paths::agent_homes::codex_default_home(&state.paths.home_dir)
        .join("sessions/2026/12/30/rollout-2026-12-30-codex-conv-3.jsonl");
    assert!(
        default_codex.is_file(),
        "expected linked Codex transcript at {}",
        default_codex.display()
    );

    // User's own caller (`USER_ASKED: true`) works without `userNamed`.
    let user_conv_id = "22222222-3333-4444-5555-666666666666";
    let (p_user, s_user, user_cwd) = seed_removed_session(
        &state,
        "rem3u",
        Provider::Claude,
        "sleeping",
        Some(user_conv_id),
        json!({}),
    );
    let user_encoded = user_cwd
        .to_string_lossy()
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
        .collect::<String>();
    let user_transcript = ghostex_paths::agent_homes::claude_default_home(&state.paths.home_dir)
        .join("projects")
        .join(&user_encoded)
        .join(format!("{user_conv_id}.jsonl"));
    fs::create_dir_all(user_transcript.parent().unwrap()).unwrap();
    fs::write(&user_transcript, "{\"type\":\"user\",\"message\":\"hi\"}\n").unwrap();
    let mut user_req = Map::new();
    user_req.insert("operation".into(), json!("switchSession"));
    user_req.insert("projectId".into(), json!(p_user));
    user_req.insert("sessionId".into(), json!(s_user));
    user_req.insert("useOwnLogin".into(), json!(true));
    user_req.insert(crate::accounts::usage_only::USER_ASKED.into(), json!(true));
    let out = endpoint::dispatch(&state, &user_req).unwrap();
    assert_eq!(out["account"]["useOwnLogin"], true);
    assert!(read_runtime(&state, &p_user, &s_user)["accountId"].is_null());

    // Claude Cloud sessions are always refused.
    let (p_cloud, s_cloud, _) = seed_removed_session(
        &state,
        "rem3c",
        Provider::Claude,
        "sleeping",
        Some("cloud-conv-3c"),
        json!({ "claudeCloud": { "sessionId": "session_abc" } }),
    );
    let mut cloud_req = Map::new();
    cloud_req.insert("operation".into(), json!("switchSession"));
    cloud_req.insert("projectId".into(), json!(p_cloud));
    cloud_req.insert("sessionId".into(), json!(s_cloud));
    cloud_req.insert("useOwnLogin".into(), json!(true));
    cloud_req.insert(crate::accounts::usage_only::USER_ASKED.into(), json!(true));
    let err = endpoint::dispatch(&state, &cloud_req).unwrap_err();
    assert!(
        err.message.contains("Claude Cloud"),
        "expected Claude Cloud refusal, got: {}",
        err.message
    );
}

#[tokio::test]
async fn no_conversation_chat_switching_to_own_login_stays_unbound_even_with_saved_accounts() {
    let (_dir, state) = temp_state("Srem4");
    // Another saved Claude account exists in the registry; rebuilding a no-conversation chat's
    // launch for `useOwnLogin: true` must NOT silently bind it to that other saved account.
    write_registry(
        &state,
        vec![saved_account(
            "claude:other",
            Provider::Claude,
            "2",
            "Personal",
        )],
    );
    let (project_id, session_id, _) = seed_removed_session(
        &state,
        "rem4",
        Provider::Claude,
        "sleeping",
        None, // no conversation yet -> takes `drafts::rebuild_launch_with(..., true)`
        json!({}),
    );

    let mut req = Map::new();
    req.insert("operation".into(), json!("select"));
    req.insert("projectId".into(), json!(project_id));
    req.insert("sessionId".into(), json!(session_id));
    req.insert("useOwnLogin".into(), json!(true));
    req.insert(crate::accounts::usage_only::USER_ASKED.into(), json!(true));
    endpoint::dispatch(&state, &req).unwrap();

    let runtime = read_runtime(&state, &project_id, &session_id);
    assert!(
        runtime["accountId"].is_null(),
        "draft/no-conversation switch to own login must keep accountId null: {runtime}"
    );
    assert!(
        !runtime["accountCommand"]
            .as_str()
            .unwrap_or_default()
            .contains("cswap"),
        "command must run bare claude: {runtime}"
    );

    // A later ordinary rebuild (`drafts::rebuild_launch`, without any special flag) must still
    // respect `"accountId": null` and keep the chat on this computer's own login.
    let db = open_gxserver_database(&state.paths).unwrap();
    let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let project = repo.get_project(&project_id).unwrap().unwrap();
    let session = repo.get_session(&project_id, &session_id).unwrap().unwrap();
    let mut rebuilt_rt = session["runtimeSettings"].as_object().cloned().unwrap();
    let mut rebuilt_launch = session["launchSettings"].as_object().cloned().unwrap();
    crate::accounts::drafts::rebuild_launch(
        &repo,
        &project,
        &session,
        &mut rebuilt_rt,
        &mut rebuilt_launch,
    )
    .unwrap();
    assert!(
        rebuilt_rt.get("accountId").is_some_and(Value::is_null),
        "later rebuild must keep accountId null: {:?}",
        rebuilt_rt
    );
    assert!(
        !rebuilt_rt
            .get("accountCommand")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .contains("cswap"),
        "later rebuild must not re-wrap with cswap: {:?}",
        rebuilt_rt
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn removing_account_keeps_healthy_running_chat_delivering_and_holds_once_login_expires() {
    let chat = Chat::new(
        "claude",
        json!({
            "accountId": "claude:acc-live",
            "accountName": "LiveWork",
            "accountProvider": "claude",
            "accountSlot": "1",
            "accountBaseCommand": "claude",
            "accountCommand": "/usr/bin/cswap run 1 --share-history -- claude",
            "agentCommand": "/usr/bin/cswap run 1 --share-history -- claude",
        }),
    );
    write_registry(
        &chat.state,
        vec![saved_account(
            "claude:acc-live",
            Provider::Claude,
            "1",
            "LiveWork",
        )],
    );

    // Remove the account through the real `remove` endpoint.
    let mut rm = Map::new();
    rm.insert("operation".into(), json!("remove"));
    rm.insert("id".into(), json!("claude:acc-live"));
    endpoint::dispatch(&chat.state, &rm).unwrap();

    // The passive card shows with the primary button, but does NOT block a healthy running chat.
    let card = removed_account::card(&chat.project, &chat.session)
        .expect("removing account must publish removed-account card");
    assert_eq!(card.to_value()["actions"][0]["id"], "useOwnLogin");
    assert!(card.passive_account_removed);
    assert!(!card.account_removed_blocking());
    assert!(!card.blocks_queued_delivery());

    // Start the queue scheduler with a live Native host; a message queued while the running agent
    // is still healthy must deliver right away instead of stopping a working chat.
    let host = Host::open(&chat, None);
    let _queue = chat.runs_queue();

    {
        let mut params = Map::new();
        params.insert("projectId".into(), json!(chat.project));
        params.insert("sessionId".into(), json!(chat.session));
        params.insert("text".into(), json!("healthy running message"));
        crate::session_chat_queue::handle_session_chat_queue_endpoint(
            &chat.state.paths,
            chat.state.metadata.server_id.as_str(),
            "/api/queueSessionChatPrompt",
            &params,
        )
        .unwrap();
    }
    queue::kick_session_chat_queue();
    all_taken(&host, &["healthy running message"]).await;

    // Once the agent actually hits a login error, decorating that notice produces a blocking
    // removed-account card that holds queued messages until the user switches logins.
    {
        let db = open_gxserver_database(&chat.state.paths).unwrap();
        let repo = DomainRepository::new(&db, chat.state.metadata.server_id.as_str());
        let mut notice = crate::session_chat_notice::SessionChatTerminalNotice::new(
            crate::session_chat_notice::SESSION_CHAT_NOTICE_LOGIN_EXPIRED,
            crate::session_chat_notice::SessionChatTerminalNoticeSeverity::Error,
            crate::session_chat_notice::SessionChatTerminalNoticeSource::Screen,
            "Login expired",
        )
        .with_input_blocking(false);
        assert!(removed_account::decorate_notice_in(
            &repo,
            &chat.project,
            &chat.session,
            &mut notice,
        ));
        assert!(notice.account_removed_blocking());
        assert!(notice.blocks_queued_delivery());
        // The chat keeps the error itself, as when its transcript says so. A notice of the send
        // watchdog would go away once the message before it is through.
        let session = repo
            .get_session(&chat.project, &chat.session)
            .unwrap()
            .unwrap();
        let mut runtime = session["runtimeSettings"].as_object().cloned().unwrap();
        runtime.insert(
            "accountRecovery".into(),
            json!({
                "status": "needsAttention",
                "trigger": "loginExpired",
                "attempt": 0,
                "reason": "Login expired",
                "updatedAt": "2026-12-30T10:00:00.000Z",
            }),
        );
        endpoint::update_session(&repo, &session, runtime).unwrap();
    }

    for text in ["first waiting message", "second waiting message"] {
        let mut params = Map::new();
        params.insert("projectId".into(), json!(chat.project));
        params.insert("sessionId".into(), json!(chat.session));
        params.insert("text".into(), json!(text));
        crate::session_chat_queue::handle_session_chat_queue_endpoint(
            &chat.state.paths,
            chat.state.metadata.server_id.as_str(),
            "/api/queueSessionChatPrompt",
            &params,
        )
        .unwrap();
    }
    queue::kick_session_chat_queue();

    let mut held = false;
    for _ in 0..100 {
        let rows = waiting_rows(&chat.state, &chat.project, &chat.session);
        if rows.len() == 2
            && rows[0].wait_label.as_deref() == Some("Account removed")
            && host.taken().len() == 1
        {
            held = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        held,
        "expected both rows held on Account removed after login error; rows={:?}, taken={:?}",
        waiting_rows(&chat.state, &chat.project, &chat.session),
        host.taken()
    );

    // Once the chat is unbound onto the computer's own login (as the completed switch does),
    // the card clears and both messages drain once each in order.
    {
        let db = open_gxserver_database(&chat.state.paths).unwrap();
        let repo = DomainRepository::new(&db, chat.state.metadata.server_id.as_str());
        let session = repo
            .get_session(&chat.project, &chat.session)
            .unwrap()
            .unwrap();
        let mut rt = session["runtimeSettings"].as_object().cloned().unwrap();
        for k in [
            "accountName",
            "accountProvider",
            "accountSlot",
            "accountRecovery",
        ] {
            rt.remove(k);
        }
        rt.insert("accountId".into(), Value::Null);
        rt.insert("accountCommand".into(), json!("claude"));
        endpoint::update_session(&repo, &session, rt).unwrap();
        crate::session_chat_notice::clear_session_chat_watchdog_notice(
            &chat.project,
            &chat.session,
        );
        removed_account::sync_session_from_db(&repo, &chat.project, &chat.session);
    }
    assert!(removed_account::card(&chat.project, &chat.session).is_none());
    queue::kick_session_chat_queue();

    all_taken(
        &host,
        &[
            "healthy running message",
            "first waiting message",
            "second waiting message",
        ],
    )
    .await;
    assert!(waiting_rows(&chat.state, &chat.project, &chat.session).is_empty());
}

#[tokio::test]
async fn missing_conversation_history_refuses_switch_to_own_login_for_claude_and_codex() {
    let (_dir, state) = temp_state("Srem5");
    write_registry(&state, Vec::new());

    // Claude chat with a UUID conversation id but no transcript file on disk.
    let (p_cl, s_cl, _) = seed_removed_session(
        &state,
        "rem5-cl",
        Provider::Claude,
        "sleeping",
        Some("aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee"),
        json!({}),
    );
    let mut cl_req = Map::new();
    cl_req.insert("operation".into(), json!("select"));
    cl_req.insert("projectId".into(), json!(p_cl));
    cl_req.insert("sessionId".into(), json!(s_cl));
    cl_req.insert("useOwnLogin".into(), json!(true));
    cl_req.insert(crate::accounts::usage_only::USER_ASKED.into(), json!(true));
    assert!(
        endpoint::dispatch(&state, &cl_req).is_err(),
        "Claude switch must refuse when conversation transcript is missing"
    );
    assert_eq!(
        read_runtime(&state, &p_cl, &s_cl)["accountId"],
        "claude:removed-work"
    );

    // Codex chat with a conversation id and missing rollout path.
    let (p_cx, s_cx, _) = seed_removed_session(
        &state,
        "rem5-cx",
        Provider::Codex,
        "sleeping",
        Some("019a0000-0000-7000-8000-000000000001"),
        json!({ "agentSessionPath": "/nonexistent/rollout.jsonl" }),
    );
    let mut cx_req = Map::new();
    cx_req.insert("operation".into(), json!("select"));
    cx_req.insert("projectId".into(), json!(p_cx));
    cx_req.insert("sessionId".into(), json!(s_cx));
    cx_req.insert("useOwnLogin".into(), json!(true));
    cx_req.insert(crate::accounts::usage_only::USER_ASKED.into(), json!(true));
    assert!(
        endpoint::dispatch(&state, &cx_req).is_err(),
        "Codex switch must refuse when conversation rollout is missing"
    );
    assert_eq!(
        read_runtime(&state, &p_cx, &s_cx)["accountId"],
        "codex:removed-work"
    );
}

#[test]
fn custom_config_dir_honored_by_own_login_verification_and_conversation_link() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let custom_claude = home.join("custom-claude");
    let custom_codex = home.join("custom-codex");
    fs::create_dir_all(&custom_claude).unwrap();
    fs::create_dir_all(&custom_codex).unwrap();

    // Verification honors shell-configured custom homes and rejects cswap/xswap profiles.
    let default_claude = ghostex_paths::agent_homes::claude_default_home(home);
    assert!(crate::accounts::env_matches_own_login_home(
        &custom_claude,
        &default_claude,
        Some(custom_claude.to_str().unwrap()),
    ));
    assert!(!crate::accounts::env_matches_own_login_home(
        &custom_claude,
        &default_claude,
        Some(
            home.join(".local/share/claude-swap/sessions/1")
                .to_str()
                .unwrap()
        ),
    ));
    assert!(!crate::accounts::env_matches_own_login_home(
        &custom_claude,
        &default_claude,
        None,
    ));
    assert!(crate::accounts::env_matches_own_login_home(
        &default_claude,
        &default_claude,
        None,
    ));

    // Conversation linking links into custom CLAUDE_CONFIG_DIR / CODEX_HOME, not ~/.claude / ~/.codex.
    let none_apart = crate::accounts::apart::own_files::OwnFiles::default();
    let conv_id = "33333333-4444-5555-6666-777777777777";
    let cswap_src = home
        .join(".local/share/claude-swap/sessions/1/projects/-tmp-proj")
        .join(format!("{conv_id}.jsonl"));
    fs::create_dir_all(cswap_src.parent().unwrap()).unwrap();
    fs::write(&cswap_src, "{\"type\":\"user\"}\n").unwrap();
    let claude_session = json!({ "runtimeSettings": { "agentSessionId": conv_id } });
    crate::accounts::bring_claude_conversation_to_home(
        home,
        &custom_claude,
        &none_apart,
        &claude_session,
    )
    .unwrap();
    assert!(custom_claude
        .join("projects/-tmp-proj")
        .join(format!("{conv_id}.jsonl"))
        .is_file());
    assert!(!default_claude
        .join("projects/-tmp-proj")
        .join(format!("{conv_id}.jsonl"))
        .exists());

    let codex_id = "019a0000-0000-7000-8000-000000000002";
    let xswap_src = home
        .join(".local/share/codex-swap/profiles/1/sessions/2026/12/30")
        .join(format!("rollout-2026-12-30-{codex_id}.jsonl"));
    fs::create_dir_all(xswap_src.parent().unwrap()).unwrap();
    fs::write(&xswap_src, "{\"type\":\"session_meta\"}\n").unwrap();
    let codex_session = json!({ "runtimeSettings": { "agentSessionId": codex_id } });
    crate::accounts::bring_codex_conversation_to_home(
        home,
        &custom_codex,
        &none_apart,
        &codex_session,
    )
    .unwrap();
    assert!(custom_codex
        .join("sessions/2026/12/30")
        .join(format!("rollout-2026-12-30-{codex_id}.jsonl"))
        .is_file());
    assert!(!ghostex_paths::agent_homes::codex_default_home(home)
        .join("sessions/2026/12/30")
        .join(format!("rollout-2026-12-30-{codex_id}.jsonl"))
        .exists());

    // Week-old compressed Codex rollouts (`.jsonl.zst`) are linked cleanly even when the stored
    // `agentSessionPath` still points at the uncompressed `.jsonl` path.
    let zst_id = "019a0000-0000-7000-8000-000000000003";
    let xswap_plain = home
        .join(".local/share/codex-swap/profiles/1/sessions/2026/12/20")
        .join(format!("rollout-2026-12-20-{zst_id}.jsonl"));
    let xswap_zst = home
        .join(".local/share/codex-swap/profiles/1/sessions/2026/12/20")
        .join(format!("rollout-2026-12-20-{zst_id}.jsonl.zst"));
    fs::create_dir_all(xswap_zst.parent().unwrap()).unwrap();
    fs::write(&xswap_zst, b"fake-zst-payload").unwrap();
    let zst_session = json!({
        "runtimeSettings": {
            "agentSessionId": zst_id,
            "agentSessionPath": xswap_plain.to_string_lossy(),
        }
    });
    crate::accounts::bring_codex_conversation_to_home(
        home,
        &custom_codex,
        &none_apart,
        &zst_session,
    )
    .unwrap();
    assert!(custom_codex
        .join("sessions/2026/12/20")
        .join(format!("rollout-2026-12-20-{zst_id}.jsonl.zst"))
        .is_file());
}

#[test]
fn resend_after_account_switch_only_matches_removed_account_failures() {
    use crate::session_chat_send_failure::{
        should_resend_after_account_switch, SendFailure, SendFailureNext,
    };
    let start_again = SendFailure {
        prompt_id: "p1".into(),
        reason: "The agent stopped before answering.".into(),
        at: "2026-12-30T00:00:00.000Z".into(),
        next: SendFailureNext::StartAgain,
    };
    let removed_reason = SendFailure {
        prompt_id: "p2".into(),
        reason: "This chat is on Claude account Work, which was removed from Ghostex.".into(),
        at: "2026-12-30T00:00:00.000Z".into(),
        next: SendFailureNext::Fix,
    };
    let unrelated = SendFailure {
        prompt_id: "p3".into(),
        reason: "The agent stayed busy for five minutes.".into(),
        at: "2026-12-30T00:00:00.000Z".into(),
        next: SendFailureNext::RetryOrFix,
    };
    // Switching off a non-removed account never resends an old StartAgain or unrelated failure.
    assert!(!should_resend_after_account_switch(&start_again, false));
    assert!(!should_resend_after_account_switch(&unrelated, false));
    assert!(should_resend_after_account_switch(&removed_reason, false));
    // Switching off a removed account resends its removed/startup failure, still never unrelated ones.
    assert!(should_resend_after_account_switch(&start_again, true));
    assert!(should_resend_after_account_switch(&removed_reason, true));
    assert!(!should_resend_after_account_switch(&unrelated, true));
}

/// A chat whose removed account kept its chats apart isn't offered this computer's login, whose
/// chats every account shares, and is refused it too.
#[tokio::test(flavor = "multi_thread")]
async fn a_removed_account_that_kept_its_chats_apart_keeps_this_one() {
    let (_dir, state) = temp_state("Srem-apart");
    write_registry(&state, Vec::new());
    let (project_id, session_id, _) = seed_removed_session(
        &state,
        "rem-apart",
        Provider::Claude,
        "sleeping",
        Some("0b9c2f3e-3a63-4d53-9b0c-6f5f3f1f8a11"),
        json!({}),
    );
    let db = open_gxserver_database(&state.paths).unwrap();
    db.execute(
        "INSERT INTO metadata (key,value,updatedAt) VALUES ('agents.accounts.apart.v1','[\"claude:removed-work\"]','2026-12-30T00:00:00Z')",
        [],
    )
    .unwrap();
    removed_account::restore(&state);

    let card = removed_account::card(&project_id, &session_id).expect("removed-account card");
    assert!(card.account_removed());
    let shown = card.to_value();
    assert!(shown.get("actions").is_none(), "{shown}");
    assert!(shown["detail"]
        .as_str()
        .unwrap()
        .contains("Add the account again"));

    // Terminal chat on the same removed kept-apart account still keeps Open terminal.
    let (term_pid, term_sid, _) = seed_removed_session(
        &state,
        "rem-apart-term",
        Provider::Claude,
        "sleeping",
        Some("0b9c2f3e-3a63-4d53-9b0c-6f5f3f1f8a22"),
        json!({ "acpMode": false, "nonCliMode": false }),
    );
    removed_account::restore(&state);
    let term_card = removed_account::card(&term_pid, &term_sid).expect("terminal card");
    assert!(term_card.account_removed());
    let term_shown = term_card.to_value();
    assert_eq!(term_shown["actions"].as_array().unwrap().len(), 1);
    assert_eq!(term_shown["actions"][0]["kind"], "switchToTerminal");

    let ask = |params: Value| endpoint::dispatch(&state, params.as_object().unwrap());
    let seen =
        ask(json!({"operation": "session", "projectId": project_id, "sessionId": session_id}));
    assert!(seen.unwrap()["session"]["accountRemoved"].is_null());
    let refused = ask(json!({
        "operation": "select", "projectId": project_id, "sessionId": session_id,
        "useOwnLogin": true, "userNamed": true,
    }));
    assert!(refused
        .unwrap_err()
        .message
        .contains("keeps its chats apart"));
    let runtime = read_runtime(&state, &project_id, &session_id);
    assert_eq!(runtime["accountId"], "claude:removed-work");
}

/// The files below a folder, links followed.
fn files_below(folder: &std::path::Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(files_below(&path));
        } else {
            found.push(path);
        }
    }
    found.sort();
    found
}

/// A chat saved with a removed account that shared its chats, whose conversation lies elsewhere:
/// its file says whose it is, and the card, the menu and the switch agree.
#[tokio::test(flavor = "multi_thread")]
async fn a_conversation_in_an_own_history_is_never_offered_this_computers_login() {
    const CHAT: &str = "019a0000-0000-7000-8000-00000000000a";
    enum Has {
        /// Only the own history of an account still in Ghostex.
        One,
        /// The same, and the path the chat knows leads nowhere, so it looks empty.
        OneMoved,
        /// The own histories of two.
        Two,
        /// Only the own history of a removed account.
        Removed,
        /// The same, and the chat knows where the file is.
        RemovedAt,
        /// The shared history as well.
        Shared,
    }
    for provider in [Provider::Claude, Provider::Codex] {
        for (n, has) in [
            Has::One,
            Has::OneMoved,
            Has::Two,
            Has::Removed,
            Has::RemovedAt,
            Has::Shared,
        ]
        .into_iter()
        .enumerate()
        {
            let agent = provider.id();
            let label = format!("own-{agent}-{n}");
            let (_dir, state) = temp_state(&label);
            let home = state.paths.home_dir.clone();
            crate::accounts::apart::use_places_for_test(&state.paths);
            let codex_swap = crate::accounts::launch::xswap_root(&home);
            let id = |name: &str| format!("{agent}-{name}");
            // Work and Lab are in Ghostex, Gone was removed and is in no list.
            let own = |name: &str| match provider {
                Provider::Claude => {
                    let data = &state.paths.app_data_dir;
                    crate::accounts::apart::files::store(data, &id(name)).join("projects/p")
                }
                _ => codex_swap.join(format!("accounts/{name}/sessions/2026/12/30")),
            };
            fs::create_dir_all(&codex_swap).unwrap();
            let list = json!({ "accounts": [
                { "number": 2, "home": codex_swap.join("accounts/work"),
                  "identity": { "accountId": "user-2@example.com:org-2" } },
                { "number": 3, "home": codex_swap.join("accounts/lab") },
            ]});
            fs::write(codex_swap.join("accounts.json"), list.to_string()).unwrap();
            for name in ["work", "lab"] {
                fs::create_dir_all(own(name)).unwrap();
            }
            write_registry(
                &state,
                vec![
                    saved_account(&id("work"), provider, "2", "Work"),
                    saved_account(&id("lab"), provider, "3", "Lab"),
                ],
            );
            let db = open_gxserver_database(&state.paths).unwrap();
            db.execute(
                "INSERT INTO metadata (key,value,updatedAt) VALUES ('agents.accounts.apart.v1',?1,'2026-12-30T00:00:00Z')",
                [json!([id("work"), id("lab"), id("gone")]).to_string()],
            )
            .unwrap();

            let shared = match provider {
                Provider::Claude => {
                    ghostex_paths::agent_homes::claude_default_home(&home).join("projects")
                }
                _ => ghostex_paths::agent_homes::codex_default_home(&home).join("sessions"),
            };
            let write = |folder: PathBuf| {
                let name = match provider {
                    Provider::Claude => format!("{CHAT}.jsonl"),
                    _ => format!("rollout-2026-12-30T09-00-00-{CHAT}.jsonl"),
                };
                fs::create_dir_all(&folder).unwrap();
                let head = json!({ "type": "session_meta", "payload": { "id": CHAT } });
                fs::write(folder.join(&name), format!("{head}\n")).unwrap();
                folder.join(name)
            };
            let offered = matches!(has, Has::Shared);
            // An account that can be named is a way out; adding the removed one again isn't.
            let words = match has {
                Has::One | Has::OneMoved => {
                    "belongs to Work, which keeps its chats apart. Switch to it to go on"
                }
                _ => "belongs to an account that keeps its chats apart",
            };
            let mut extra = json!({});
            match has {
                Has::One => {
                    write(own("work"));
                }
                Has::OneMoved => {
                    write(own("work"));
                    let gone = shared.join(format!("gone/{CHAT}.jsonl"));
                    extra = json!({
                        "agentSessionPath": gone,
                        "firstUserMessage": null,
                        "hasConversation": null,
                    });
                }
                Has::Two => {
                    write(own("work"));
                    write(own("lab"));
                }
                Has::Removed => {
                    write(own("gone"));
                }
                Has::RemovedAt => {
                    extra["agentSessionPath"] = json!(write(own("gone")));
                }
                Has::Shared => {
                    write(own("gone"));
                    write(match provider {
                        Provider::Claude => shared.join("p"),
                        _ => shared.join("2026/12/30"),
                    });
                }
            }
            let before = files_below(&shared);
            let (project_id, session_id, _) =
                seed_removed_session(&state, &label, provider, "sleeping", Some(CHAT), extra);

            removed_account::restore(&state);
            let card = removed_account::card(&project_id, &session_id).expect("card");
            assert!(card.account_removed(), "{label}");
            let shown = card.to_value();
            // A card without buttons has no `actions`.
            let buttons = shown["actions"].as_array().into_iter().flatten();
            assert_eq!(
                buttons
                    .into_iter()
                    .any(|button| button["id"] == "useOwnLogin"),
                offered,
                "{label}: {shown}"
            );

            let ask = |params: Value| endpoint::dispatch(&state, params.as_object().unwrap());
            let seen = ask(
                json!({"operation": "session", "projectId": project_id, "sessionId": session_id}),
            )
            .unwrap();
            assert_eq!(
                seen["session"]["accountRemoved"] == json!(true),
                offered,
                "{label}"
            );
            if offered {
                continue;
            }

            let refused = ask(json!({
                "operation": "select", "projectId": project_id, "sessionId": session_id,
                "useOwnLogin": true, "userNamed": true,
            }))
            .unwrap_err();
            assert!(
                refused.message.contains("keeps its chats apart"),
                "{label}: {}",
                refused.message
            );
            // The step that links the file refuses on its own too.
            let registry = store::read(&db).unwrap();
            let own_files = crate::accounts::apart::own_files::OwnFiles::read(
                &home,
                &state.paths.app_data_dir,
                &registry,
            );
            let session =
                json!({ "runtimeSettings": read_runtime(&state, &project_id, &session_id) });
            let target = shared.parent().unwrap();
            let bring = match provider {
                Provider::Claude => crate::accounts::bring_claude_conversation_to_home,
                _ => crate::accounts::bring_codex_conversation_to_home,
            };
            assert!(
                bring(&home, target, &own_files, &session).is_err(),
                "{label}"
            );
            assert_eq!(files_below(&shared), before, "{label}");
            assert_eq!(
                session["runtimeSettings"]["accountId"],
                format!("{agent}:removed-work")
            );
            // Nor do the words of a refused start name it.
            let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
            let row = repository
                .get_session(&project_id, &session_id)
                .unwrap()
                .unwrap();
            let start = crate::accounts::launch::validate_session(&repository, &row).unwrap_err();
            assert!(!start.message.contains("this computer's login"), "{label}");
            for text in [start.message.as_str(), shown["detail"].as_str().unwrap()] {
                assert!(text.contains(words), "{label}: {text}");
                assert!(!text.contains("Add the account again"), "{label}: {text}");
            }

            // Switched to the account that has it, the chat goes on with its conversation, though
            // the path it saved leads nowhere.
            #[cfg(unix)]
            if matches!(has, Has::OneMoved) && provider == Provider::Codex {
                use std::os::unix::fs::PermissionsExt;
                let helper = home.join(".local/bin").join(provider.helper());
                fs::create_dir_all(helper.parent().unwrap()).unwrap();
                fs::write(&helper, "#!/bin/sh\nexit 1\n").unwrap();
                fs::set_permissions(&helper, fs::Permissions::from_mode(0o755)).unwrap();
                let work = saved_account(&id("work"), provider, "2", "Work");
                let snapshot = Snapshot {
                    accounts: vec![DiscoveredAccount {
                        provider,
                        selector: work.selector.clone(),
                        identity: work.identity.clone(),
                        name: work.name.clone(),
                        email: String::new(),
                        status: "ready".into(),
                        shared_history: true,
                        usage: Vec::new(),
                        reset_credits: None,
                        reset_credit_details: None,
                        reset_credits_error: None,
                        usage_updated_at: None,
                        usage_error: None,
                        usage_stale: false,
                        plan: None,
                        login_ends_at: None,
                        long_token: false,
                    }],
                    ..Snapshot::default()
                };
                let project = repository.get_project(&project_id).unwrap().unwrap();
                endpoint::select(
                    &state,
                    &repository,
                    &registry,
                    &snapshot,
                    &project,
                    &row,
                    Some(&work.id),
                    crate::accounts::continuation::SwitchSource::Manual,
                )
                .unwrap();
                let moved = repository
                    .get_session(&project_id, &session_id)
                    .unwrap()
                    .unwrap();
                assert_eq!(moved["runtimeSettings"]["accountId"], json!(work.id));
                assert_eq!(moved["runtimeSettings"]["agentSessionId"], CHAT);
                let settings = crate::agents::read_agent_settings(&db).unwrap();
                let plan =
                    crate::agents::build_agent_resume_plan(&project, &moved, &settings).to_string();
                assert!(plan.contains(CHAT), "{plan}");
                assert_eq!(files_below(&shared), before, "{label}");
            }
        }
    }
}

#[test]
fn switch_progress_fail_clears_attempt_and_moves_retrying_recovery_to_needs_attention() {
    let (_dir, state) = temp_state("Srem-swfail");
    write_registry(&state, Vec::new());
    let (project_id, session_id, _) = seed_removed_session(
        &state,
        "rem-swfail",
        Provider::Codex,
        "running",
        Some("codex-thread-swfail"),
        json!({
            "accountSwitch": { "id": "attempt-1", "phase": "switching" },
            "accountSwitchAttempt": "attempt-1",
            "accountRecovery": {
                "status": "retrying",
                "trigger": "accountSwitch",
                "attempt": 0,
                "reason": "Restarting the agent on the selected account."
            }
        }),
    );
    let db = open_gxserver_database(&state.paths).unwrap();
    let repo = DomainRepository::new(&db, &state.metadata.server_id);
    let row = repo
        .get_session(&project_id, &session_id)
        .unwrap()
        .expect("session row");

    crate::accounts::switch_progress::fail(&state, &repo, &row, "Start failed");

    let runtime = read_runtime(&state, &project_id, &session_id);
    assert!(runtime.get("accountSwitchAttempt").is_none());
    assert_eq!(runtime["accountSwitch"]["phase"], "failed");
    assert_eq!(runtime["accountRecovery"]["status"], "needsAttention");
    assert_eq!(runtime["accountRecovery"]["reason"], "Start failed");
}

/// The next `kind` frame of chats, skipping every other event.
async fn next_chat_frame(
    events: &mut tokio::sync::broadcast::Receiver<crate::events::EventPayload>,
    kind: &str,
) -> Value {
    let wait = async {
        loop {
            let event = events.recv().await.expect("event");
            if event["type"] == kind {
                return (*event).clone();
            }
        }
    };
    tokio::time::timeout(Duration::from_secs(10), wait)
        .await
        .unwrap_or_else(|_| panic!("no {kind}"))
}

/// Opened while it sleeps, a chat gets one snapshot, which clears a card it leaves out.
#[tokio::test(flavor = "multi_thread")]
async fn the_snapshot_of_a_sleeping_chat_has_the_removed_accounts_card() {
    let (_dir, state) = temp_state("Srem-snap");
    write_registry(&state, Vec::new());
    let (project_id, session_id, _) = seed_removed_session(
        &state,
        "snap",
        Provider::Codex,
        "sleeping",
        Some("codex-conv-snap"),
        json!({}),
    );
    removed_account::restore(&state);
    let card = removed_account::card(&project_id, &session_id).expect("card");
    let mut events = state.event_hub.subscribe();
    crate::session_chat_follower::subscribe_session_chat_follower(
        &state,
        &project_id,
        &session_id,
        300,
        true,
    );
    let snapshot = next_chat_frame(&mut events, "sessionChatSnapshot").await;
    assert_eq!(snapshot["sessionId"], json!(session_id));
    assert_eq!(
        snapshot["terminalNotice"]["title"],
        card.to_value()["title"],
        "{snapshot}"
    );
    // Nor does a later state frame take it away.
    crate::session_chat_queue_runtime::broadcast_session_chat_queue_state(
        &state,
        &project_id,
        &session_id,
    );
    let frame = next_chat_frame(&mut events, "sessionChatState").await;
    assert_eq!(
        frame["terminalNotice"]["title"],
        card.to_value()["title"],
        "{frame}"
    );
}

/// A sleeping chat has no follower, so its open views are told to read it again; one nobody has
/// open is left alone.
#[tokio::test(flavor = "multi_thread")]
async fn an_open_sleeping_chat_is_read_again_when_its_account_is_removed() {
    let (_dir, state) = temp_state("Srem-open");
    write_registry(
        &state,
        vec![saved_account(
            "codex:removed-work",
            Provider::Codex,
            "1",
            "Work",
        )],
    );
    let seed = |label: &str| {
        seed_removed_session(
            &state,
            label,
            Provider::Codex,
            "sleeping",
            Some("codex-conv-open"),
            json!({}),
        )
    };
    let (project_id, open, _) = seed("open");
    let (_, unopened, _) = seed("unopened");
    assert_ne!(open, unopened);
    let mut events = state.event_hub.subscribe();
    crate::session_chat_follower::subscribe_session_chat_follower(
        &state,
        &project_id,
        &open,
        300,
        true,
    );
    // Opening it sends a snapshot, which starts a generation as well.
    let snapshot = next_chat_frame(&mut events, "sessionChatSnapshot").await;
    assert!(snapshot.get("terminalNotice").is_none(), "{snapshot}");
    let before = snapshot["epoch"].as_i64().unwrap();

    let remove = json!({ "operation": "remove", "id": "codex:removed-work" });
    endpoint::dispatch(&state, remove.as_object().unwrap()).unwrap();

    // Another generation is one no client can fold, so it reads the chat, which has the card.
    loop {
        let frame = next_chat_frame(&mut events, "sessionChatState").await;
        assert_eq!(frame["sessionId"], json!(open), "{frame}");
        if frame["epoch"].as_i64().unwrap() > before {
            break;
        }
    }
    assert!(removed_account::card(&project_id, &open).is_some());
}
