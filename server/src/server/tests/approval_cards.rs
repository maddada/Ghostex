//! An approval card leaves every place once its approval is over, however the report of it got
//! lost, and a press on it says how it ended. The agent's host here never reports anything by
//! itself: that is the lost report of 24 December 2026, when Autopilot had answered, the card
//! stayed, and every Allow was refused without a word.

use super::limit_carry_on::Chat;
use super::remote_thread_stall::{pass, remote_thread, Remote};
use super::*;
use crate::server::coordinator_remote_runtime::{
    recheck_cards, threads_with_changed_cards, RemoteSupervisorMemory,
};
use std::time::Duration;

const CHANGED: &str = "The prompt changed before your answer arrived. Answer the one showing now.";

fn approval(id: &str, command: &str) -> Value {
    json!({ "kind": "approval", "tool": "Bash", "summary": command, "toolUseId": id })
}

/// The chat's Native host: it waits on the first of `waiting`, and an answer takes that one off.
struct Host {
    approvals: Arc<Mutex<Vec<Value>>>,
    waiting: Arc<Mutex<Vec<Value>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Host {
    async fn open(chat: &Chat, waiting: Vec<Value>) -> Self {
        let approvals = Arc::new(Mutex::new(Vec::new()));
        let sent = approvals.clone();
        let waiting = Arc::new(Mutex::new(waiting));
        let (state, requests) = (chat.state.clone(), waiting.clone());
        let reference = json!(format!(
            "{}:{}:{}",
            state.metadata.server_id, chat.project, chat.session
        ));
        let conversation = chat.runtime("/agentSessionId");
        let task = tokio::spawn(async move {
            loop {
                let poll = json!({
                    "action": "poll", "sessionRef": reference, "agent": "acp:claude",
                    "pid": 1, "instance": "i1", "version": 1,
                    "capabilities": ["state", "approve", "send"], "holdMs": 500,
                });
                let answer = crate::pi_chat_channel::dispatch(&state, poll.as_object().unwrap())
                    .await
                    .unwrap();
                for command in answer["commands"].as_array().cloned().unwrap_or_default() {
                    let result = {
                        let mut requests = requests.lock().unwrap();
                        if command["kind"] == "approve" {
                            sent.lock().unwrap().push(command["params"].clone());
                            requests
                                .retain(|one| one["toolUseId"] != command["params"]["toolUseId"]);
                        }
                        json!({
                            "family": "claude", "working": true, "childExited": false,
                            "nativeSessionId": conversation, "accepted": true,
                            "pendingPermission": requests.first(),
                            "pendingPermissionCount": requests.len(),
                        })
                    };
                    let ack = json!({ "action": "ack", "sessionRef": reference,
                        "id": command["id"], "ok": true, "result": result });
                    let _ =
                        crate::pi_chat_channel::dispatch(&state, ack.as_object().unwrap()).await;
                }
            }
        });
        let host = Self {
            waiting,
            approvals,
            task,
        };
        chat.until("the host is connected", |chat| {
            crate::pi_chat_channel::live(&chat.project, &chat.session).is_some()
        })
        .await;
        // Past the look a connecting host gets, so each test sees only its own step.
        tokio::time::sleep(Duration::from_millis(600)).await;
        host
    }

    fn waits_on(&self, waiting: Vec<Value>) {
        *self.waiting.lock().unwrap() = waiting;
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn store_card(state: &AppState, project: &str, session: &str, card: &Value) {
    let routed = crate::server::dispatch_agent_http_blocking(
        state,
        "/api/ingestAgentHookEvent".to_string(),
        "store".to_string(),
        json!({
            "projectId": project, "sessionId": session, "agentName": "claude",
            "eventName": "PermissionRequest", "status": "attention", "toolName": card["tool"],
            "toolInput": { "command": card["summary"] }, "toolUseId": card["toolUseId"],
        })
        .as_object()
        .unwrap()
        .clone(),
    );
    assert_eq!(routed.response.status(), StatusCode::OK);
}

fn shown_command(chat: &Chat) -> Option<String> {
    let stored = crate::agents::session_chat_prompt_setting(&chat.stored())?;
    let card: Value = serde_json::from_str(&stored).unwrap();
    Some(card["summary"].as_str().unwrap().to_string())
}

fn press(card: &Value, allow: bool) -> Value {
    json!({
        "kind": "approval", "approvalSend": if allow { "1" } else { "" },
        "promptTool": card["tool"], "promptSummary": card["summary"],
        "toolUseId": card["toolUseId"],
    })
}

/// The user's press on a card: gxserver's refusal, or `None` when it was taken.
async fn user_presses(
    state: &AppState,
    project: &str,
    session: &str,
    press: Value,
) -> Option<String> {
    let mut params = press;
    params["projectId"] = json!(project);
    params["sessionId"] = json!(session);
    let user = crate::security::Principal::Owner {
        device_id: "desk".to_string(),
    };
    let routed = crate::session_chat_send::handle_answer_session_chat_prompt_http(
        state,
        Some(&user),
        "/api/answerSessionChatPrompt".to_string(),
        uuid::Uuid::new_v4().to_string(),
        &json!({ "params": params }),
    )
    .await;
    if routed.response.status().is_success() {
        return None;
    }
    let envelope = response_json(routed.response).await;
    assert_eq!(
        envelope["error"], "invalidState",
        "older phones know this one"
    );
    Some(envelope["message"].as_str().unwrap().to_string())
}

async fn autopilot_allows(chat: &Chat, card: &Value) {
    crate::server::autopilot_runtime::answer(
        &chat.state,
        &(chat.project.clone(), chat.session.clone()),
        &json!({ "kind": "approval", "decision": "allow", "toolUseId": card["toolUseId"] }),
    )
    .await
    .expect("Autopilot's answer is taken");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_card_goes_after_its_answer_even_when_the_agent_never_reports_it() {
    let chat = Chat::new("claude", json!({}));
    let card = approval("t1", "git push");
    let host = Host::open(&chat, vec![card.clone()]).await;
    store_card(&chat.state, &chat.project, &chat.session, &card);
    assert_eq!(shown_command(&chat).as_deref(), Some("git push"));

    autopilot_allows(&chat, &card).await;
    // Two looks follow an answer, at 0.4 s and 3 s after that; either may take the card away.
    for _ in 0..60 {
        if shown_command(&chat).is_none() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(shown_command(&chat), None);
    assert_eq!(chat.runtime("/agentActivity/activity"), "working");
    drop(host);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_late_press_says_who_answered_and_takes_the_dead_card_away() {
    for (by_autopilot, allow, words) in [
        (true, true, "Already allowed by Autopilot."),
        (false, true, "Already allowed."),
        (false, false, "Already denied."),
    ] {
        let chat = Chat::new("claude", json!({}));
        let card = approval("t1", "git push");
        let host = Host::open(&chat, vec![card.clone()]).await;
        store_card(&chat.state, &chat.project, &chat.session, &card);
        if by_autopilot {
            autopilot_allows(&chat, &card).await;
        } else {
            let answered = user_presses(
                &chat.state,
                &chat.project,
                &chat.session,
                press(&card, allow),
            )
            .await;
            assert_eq!(answered, None);
        }
        // The dead card, back as the lost report left it.
        tokio::time::sleep(Duration::from_millis(4000)).await;
        store_card(&chat.state, &chat.project, &chat.session, &card);

        let refusal = user_presses(
            &chat.state,
            &chat.project,
            &chat.session,
            press(&card, true),
        )
        .await;
        assert_eq!(refusal.as_deref(), Some(words));
        assert_eq!(shown_command(&chat), None, "gone by the time it is said");
        drop(host);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_press_on_an_approval_nobody_answered_here_says_it_is_over() {
    let chat = Chat::new("claude", json!({}));
    let card = approval("t1", "git push");
    let host = Host::open(&chat, Vec::new()).await;
    store_card(&chat.state, &chat.project, &chat.session, &card);
    let refusal = user_presses(
        &chat.state,
        &chat.project,
        &chat.session,
        press(&card, true),
    )
    .await;
    assert_eq!(
        refusal.as_deref(),
        Some("This approval is already over. There is nothing left to do.")
    );
    assert_eq!(shown_command(&chat), None);
    drop(host);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_newer_approval_takes_the_cards_place_and_is_never_answered_by_the_old_press() {
    let chat = Chat::new("claude", json!({}));
    let (old, newer) = (approval("t1", "git push"), approval("t2", "rm -rf build"));
    let host = Host::open(&chat, vec![old.clone()]).await;
    store_card(&chat.state, &chat.project, &chat.session, &old);
    host.waits_on(vec![newer.clone()]);

    for allow in [true, false] {
        let refusal = user_presses(
            &chat.state,
            &chat.project,
            &chat.session,
            press(&old, allow),
        )
        .await;
        assert_eq!(refusal.as_deref(), Some(CHANGED));
        assert_eq!(shown_command(&chat).as_deref(), Some("rm -rf build"));
        assert_eq!(
            *host.waiting.lock().unwrap(),
            vec![newer.clone()],
            "still asked"
        );
    }
    let taken = user_presses(
        &chat.state,
        &chat.project,
        &chat.session,
        press(&newer, true),
    )
    .await;
    assert_eq!(
        taken, None,
        "the card it shows now is the one its press answers"
    );
    assert!(host.waiting.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_that_connects_again_while_working_clears_its_dead_card() {
    let chat = Chat::new("claude", json!({}));
    store_card(
        &chat.state,
        &chat.project,
        &chat.session,
        &approval("t1", "git push"),
    );
    let host = Host::open(&chat, Vec::new()).await;
    chat.until("the dead card is gone", |chat| {
        shown_command(chat).is_none()
    })
    .await;
    assert_eq!(chat.runtime("/agentActivity/activity"), "working");
    drop(host);
}

/// The open cards the coordinator on this computer shows, after its panel is built again.
fn relayed_cards(remote: &Remote) -> Vec<Value> {
    let db = open_gxserver_database(&remote.local.paths).unwrap();
    let repo = DomainRepository::new(&db, "S6l");
    crate::coordinators::refresh_coordinator_panels(&db, &repo);
    let mut frame = serde_json::Map::new();
    let (project, session) = &remote.coordinator;
    crate::coordinators::insert_coordinator_threads(&mut frame, project, session);
    frame["coordinatorThreads"]["approvals"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|card| card["status"] == "open")
        .collect()
}

async fn recheck(remote: &Remote, memory: &Arc<Mutex<RemoteSupervisorMemory>>) {
    let (state, memory) = (remote.local.clone(), memory.clone());
    tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&state.paths).unwrap();
        let shown = crate::coordinators::remote_threads_with_cards();
        let threads = crate::coordinators::list_remote_threads(&db)
            .unwrap()
            .into_iter()
            .filter(|thread| shown.contains(&thread.key()))
            .collect();
        recheck_cards(&state, &memory, &Default::default(), "S5r", threads);
        memory.lock().unwrap().in_flight.clear();
    })
    .await
    .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_card_answered_on_the_agents_computer_leaves_the_coordinators_one_at_once() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let remote = remote_thread("").await;
    let memory = Arc::new(Mutex::new(RemoteSupervisorMemory::default()));
    let (project, session) = remote.thread.clone();
    let first = approval("r1", "git push");
    store_card(&remote.remote, &project, &session, &first);
    pass(&remote, &memory, 60_000_000).await;
    let cards = relayed_cards(&remote);
    assert_eq!(cards.len(), 1, "{cards:?}");
    assert_eq!(cards[0]["prompt"]["summary"], "git push");
    let mut old_press = press(&first, true);
    old_press["relayedFrom"] = json!({
        "projectId": remote.coordinator.0, "sessionId": remote.coordinator.1,
        "thread": { "projectId": project, "sessionId": session },
        "key": cards[0]["key"], "label": "Allow",
    });

    // Autopilot allows it there, and the user presses Allow here before this computer looked.
    let answered: crate::session_chat::SessionChatInteractivePrompt =
        serde_json::from_value(first.clone()).unwrap();
    let there = crate::session_chat_send::over_approvals::note_answered_approval;
    there(&project, &session, Some(&answered), None, true);
    crate::session_chat_send::over_approvals::note_autopilot_answered(
        &project,
        &session,
        press(&first, true).as_object().unwrap(),
    );
    crate::session_chat_interactive::retire_denied_session_chat_approval(
        &remote.remote,
        &project,
        &session,
        &answered,
    );
    let (at_project, at_session) = remote.coordinator.clone();
    let refusal = user_presses(&remote.local, &at_project, &at_session, old_press.clone()).await;
    assert_eq!(refusal.as_deref(), Some("Already allowed by Autopilot."));

    // The quick look at open cards takes it away here, without waiting for the full pass.
    recheck(&remote, &memory).await;
    assert!(relayed_cards(&remote).is_empty());
    let refusal = user_presses(&remote.local, &at_project, &at_session, old_press.clone()).await;
    assert!(
        ghostex_gx_protocol::over_approval::is_over(refusal.as_deref().unwrap_or_default()),
        "{refusal:?}"
    );

    // A newer one arrives with its own command, and the old press never answers it.
    let newer = approval("r2", "rm -rf build");
    store_card(&remote.remote, &project, &session, &newer);
    pass(&remote, &memory, 60_010_000).await;
    let cards = relayed_cards(&remote);
    assert_eq!(cards.len(), 1);
    assert_eq!(cards[0]["prompt"]["summary"], "rm -rf build");
    let refusal = user_presses(&remote.local, &at_project, &at_session, old_press).await;
    assert_eq!(
        refusal.as_deref(),
        Some("That card changed before your answer arrived. Look at it again.")
    );
    crate::connected_computers::tests::reset();
}

/// How many threads the quick look would give a whole pass now.
async fn changed_cards(remote: &Remote) -> usize {
    let state = remote.local.clone();
    tokio::task::spawn_blocking(move || {
        let db = open_gxserver_database(&state.paths).unwrap();
        let threads = crate::coordinators::list_remote_threads(&db).unwrap();
        let computer = crate::connected_computers::find("S5r").unwrap();
        threads_with_changed_cards(&computer, threads).len()
    })
    .await
    .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_unchanged_card_of_another_computer_starts_no_pass() {
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let remote = remote_thread("").await;
    let memory = Arc::new(Mutex::new(RemoteSupervisorMemory::default()));
    let (project, session) = remote.thread.clone();
    store_card(
        &remote.remote,
        &project,
        &session,
        &approval("r1", "git push"),
    );
    assert_eq!(changed_cards(&remote).await, 1, "not shown here yet");
    pass(&remote, &memory, 60_000_000).await;
    for _ in 0..2 {
        assert_eq!(changed_cards(&remote).await, 0);
    }
    store_card(
        &remote.remote,
        &project,
        &session,
        &approval("r2", "git push"),
    );
    assert_eq!(changed_cards(&remote).await, 1);
    crate::connected_computers::tests::reset();
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_card_wakes_the_coordinator_lists() {
    let chat = Chat::new("claude", json!({}));
    let card = approval("t1", "git push");
    store_card(&chat.state, &chat.project, &chat.session, &card);
    let woken = || {
        tokio::time::timeout(
            Duration::from_secs(5),
            crate::coordinators::thread_card_change(),
        )
    };
    woken().await.expect("a stored card wakes them");
    crate::session_chat_interactive::retire_denied_session_chat_approval(
        &chat.state,
        &chat.project,
        &chat.session,
        &serde_json::from_value(card).unwrap(),
    );
    woken().await.expect("a cleared card wakes them");
}

/// The next card is listed before the pass has run, and says why it came as the pass would have it.
#[tokio::test(flavor = "multi_thread")]
async fn a_card_that_is_listed_at_once_has_its_reason_and_button() {
    let chat = Chat::new("claude", json!({ "acpApprovalLevel": "ask" }));
    let list = |relay: Option<Value>, read_from: i64| {
        let mut row = json!({ "projectId": chat.project, "sessionId": chat.session });
        if let Some(card) = relay {
            row["relay"] = card;
        }
        crate::coordinators::track_approvals(&mut [row], read_from)
    };
    store_card(
        &chat.state,
        &chat.project,
        &chat.session,
        &approval("t1", "git push"),
    );
    let first = crate::coordinators::relay_card(&chat.stored());
    let listed = list(first, chrono::Utc::now().timestamp_millis());
    assert_eq!(listed[0]["prompt"]["summary"], "git push");

    store_card(
        &chat.state,
        &chat.project,
        &chat.session,
        &approval("t2", "npm test"),
    );
    // A pass that began before the second one was stored.
    let next = list(None, 0)[0].clone();
    assert_eq!(next["prompt"]["summary"], "npm test");
    assert_eq!(next["prompt"]["why"]["level"], "ask");
    assert_eq!(next["prompt"]["why"]["canStop"], true);
}

/// Whoever pressed it on the coordinator's computer: a computer can't tell the user's click there
/// from an agent's, so the coordinator's chat opens the right place there instead
/// (`open_on_its_computer` in gx-chat-core extras/relayed_approvals.rs).
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_button_only_the_user_may_press_is_refused_from_another_computer() {
    use crate::{session_chat_agent_sign_in as sign_in, session_chat_notice as notice};
    let _serial = crate::connected_computers::tests::serial();
    crate::connected_computers::tests::reset();
    let remote = remote_thread("").await;
    let memory = Arc::new(Mutex::new(RemoteSupervisorMemory::default()));
    let (project, session) = remote.thread.clone();
    store_card(
        &remote.remote,
        &project,
        &session,
        &approval("r1", "git push"),
    );
    pass(&remote, &memory, 60_000_000).await;
    let cards = relayed_cards(&remote);
    assert_eq!(cards.len(), 1, "{cards:?}");
    let (at_project, at_session) = remote.coordinator.clone();
    for action in [
        notice::SESSION_CHAT_NOTICE_ACTION_RECONNECT,
        notice::SESSION_CHAT_NOTICE_ACTION_SIGN_IN,
        notice::SESSION_CHAT_NOTICE_ACTION_SIGN_IN_TERMINAL,
        sign_in::ACTION_SIGN_IN,
        sign_in::ACTION_CANCEL,
        sign_in::ACTION_OTHER_WAY,
        sign_in::ACTION_RETRY,
        sign_in::ACTION_OPEN_TERMINAL,
        crate::session_chat_antigravity_turn_error::ACTION_CONTINUE,
        crate::no_project::ACTION_MOVE,
        crate::no_project::ACTION_STAY,
    ] {
        let press = json!({
            "kind": "restartAgent", "actionId": action,
            "relayedFrom": {
                "projectId": at_project, "sessionId": at_session,
                "thread": { "projectId": project, "sessionId": session },
                "key": cards[0]["key"], "label": "Sign in again",
            },
        });
        let refusal = user_presses(&remote.local, &at_project, &at_session, press).await;
        assert_eq!(
            refusal.as_deref(),
            Some("Only you can press this, on one of your own devices."),
            "{action}"
        );
    }
    crate::connected_computers::tests::reset();
}

/// Opening a chat sends its card more than once: a look at the screen restates it, and every
/// message has to say why the card came, since each replaces the one before.
#[tokio::test(flavor = "multi_thread")]
async fn a_chat_opened_on_a_waiting_card_keeps_the_cards_reason() {
    let chat = Chat::new("claude", json!({ "acpApprovalLevel": "ask" }));
    store_card(
        &chat.state,
        &chat.project,
        &chat.session,
        &approval("t1", "git push"),
    );
    let mut events = chat.state.event_hub.subscribe();
    crate::session_chat_follower::subscribe_session_chat_follower(
        &chat.state,
        &chat.project,
        &chat.session,
        crate::session_chat::SESSION_CHAT_INITIAL_LIMIT,
        true,
    );
    crate::session_chat_options::emit_session_chat_options_state_frame(
        &chat.state.session_chat_followers,
        &chat.state.event_hub,
        &chat.state.paths,
        chat.state.metadata.server_id.as_str(),
        &chat.project,
        &chat.session,
        None,
        Default::default(),
    );
    let mut kinds = Vec::new();
    let until = std::time::Instant::now() + Duration::from_secs(10);
    while let Ok(Ok(event)) = tokio::time::timeout(Duration::from_secs(2), events.recv()).await {
        if std::time::Instant::now() > until {
            break;
        }
        let kind = event["type"].as_str().unwrap_or_default().to_string();
        if event["sessionId"] != chat.session.as_str() || !kind.starts_with("sessionChat") {
            continue;
        }
        if event["prompt"].is_object() {
            assert_eq!(event["prompt"]["why"]["level"], "ask", "{kind}");
            assert_eq!(event["prompt"]["why"]["canStop"], true, "{kind}");
            kinds.push(kind);
        }
    }
    assert!(
        kinds.iter().any(|kind| kind == "sessionChatState"),
        "{kinds:?}"
    );
}

/// A pick on a thread's card in its coordinator's chat: Switch to Codex, pressed after the
/// thread's account was set to keep its chats apart. Nothing is stopped and the card stays.
#[tokio::test(flavor = "multi_thread")]
async fn a_thread_kept_apart_is_not_switched_from_its_coordinators_card() {
    let account = json!({
        "acpMode": false, "nonCliMode": false,
        "accountId": "claude-2", "accountProvider": "claude",
    });
    let chat = Chat::new("claude", account);
    let db = open_gxserver_database(&chat.state.paths).unwrap();
    let repo = DomainRepository::new(&db, chat.state.metadata.server_id.as_str());
    let lead = json!({ "projectId": chat.project, "kind": "agent", "agentId": "claude" });
    let lead = repo
        .create_session(lead.as_object().unwrap(), false)
        .unwrap()["sessionId"]
        .as_str()
        .unwrap()
        .to_string();
    crate::coordinators::insert_coordinator(&db, &chat.project, &lead, "Goal", "").unwrap();
    let (project, thread) = (&chat.project, &chat.session);
    crate::coordinators::link_thread(&db, project, thread, project, &lead, "Task").unwrap();
    store_card(&chat.state, project, thread, &approval("k1", "git push"));
    let open_cards = || -> Vec<Value> {
        crate::coordinators::refresh_coordinator_panels(&db, &repo);
        let mut frame = Map::new();
        crate::coordinators::insert_coordinator_threads(&mut frame, project, &lead);
        let cards = frame["coordinatorThreads"]["approvals"].as_array();
        let open = cards.into_iter().flatten();
        open.filter(|card| card["status"] == "open")
            .cloned()
            .collect()
    };
    let cards = open_cards();
    assert_eq!(cards.len(), 1, "{cards:?}");
    crate::accounts::apart::save(&db, "claude-2", true).unwrap();
    let before = chat.stored();

    let params = json!({
        "projectId": project, "sessionId": lead, "kind": "switchAgent", "agentId": "codex",
        "relayedFrom": {
            "projectId": project, "sessionId": lead,
            "thread": { "projectId": project, "sessionId": thread },
            "key": cards[0]["key"], "label": "Switch to Codex",
        },
    });
    let user = crate::security::Principal::Owner {
        device_id: "desk".to_string(),
    };
    let routed = crate::session_chat_send::handle_answer_session_chat_prompt_http(
        &chat.state,
        Some(&user),
        "/api/answerSessionChatPrompt".to_string(),
        "pick".to_string(),
        &json!({ "params": params }),
    )
    .await;
    assert!(!routed.response.status().is_success());
    let said = response_json(routed.response).await["message"].to_string();
    assert!(said.contains("keeps its chats apart"), "{said}");
    assert_eq!(chat.stored(), before);
    assert_eq!(open_cards().len(), 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn plan_exit_only_the_owners_answer_can_restore_skip_through_the_route() {
    use crate::security::{Principal, SessionRole};
    for owner in [false, true] {
        let chat = Chat::new(
            "claude",
            json!({
                "readOnlyThread":true,"coordinatorThread":true,"acpApprovalLevel":"ask"
            }),
        );
        std::fs::create_dir_all(&chat.state.paths.app_config_dir).unwrap();
        std::fs::write(
            crate::shared_settings_file::shared_settings_path(&chat.state.paths),
            json!({"agentPermissionLevel":"skip-permissions",
                "agentPermissionLevelConfirmedAt":"2027-01-02T00:00:00Z"})
            .to_string(),
        )
        .unwrap();
        let plan = json!({"kind":"approval","tool":"ExitPlanMode",
            "summary":"Approve plan and start implementing","toolUseId":"plan1"});
        let host = Host::open(&chat, vec![plan.clone()]).await;
        store_card(&chat.state, &chat.project, &chat.session, &plan);
        let caller = if owner {
            Principal::Owner {
                device_id: "desktop".into(),
            }
        } else {
            Principal::Session {
                project_id: chat.project.clone(),
                session_id: "another".into(),
                role: SessionRole::Agent,
            }
        };
        let routed = crate::session_chat_send::handle_answer_session_chat_prompt_http(
            &chat.state,
            Some(&caller),
            "/api/answerSessionChatPrompt".to_string(),
            uuid::Uuid::new_v4().to_string(),
            &json!({"params":{"projectId":chat.project, "sessionId":chat.session,
                "kind":"approval","approvalSend":"1","toolUseId":"plan1",
                "restoreSkipAfterPlan": !owner}}),
        )
        .await;
        assert!(
            routed.response.status().is_success(),
            "{:?}",
            response_json(routed.response).await
        );
        assert_eq!(
            host.approvals.lock().unwrap()[0]["restoreSkipAfterPlan"],
            owner
        );
        assert_eq!(chat.runtime("/acpApprovalLevel"), "ask");
    }
}
