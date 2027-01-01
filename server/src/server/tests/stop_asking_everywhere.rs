//! "In all chats" on an approval card: the app raised this computer, and the running chats that
//! follow it come along without a level of their own; what waited before stays the user's.

use super::limit_carry_on::Chat;
use super::*;
use std::time::Duration;

/// What one chat's Native host holds.
#[derive(Default)]
struct Held {
    family: &'static str,
    idle: bool,
    level: String,
    plan: bool,
    waiting: Vec<Value>,
    allowed: Vec<String>,
}

struct Host {
    project: String,
    session: String,
    held: Arc<Mutex<Held>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Host {
    fn drop(&mut self) {
        self.task.abort();
        crate::pi_chat_channel::forget_for_session(&self.project, &self.session);
    }
}

fn approval(id: &str, command: &str) -> Value {
    json!({ "kind": "approval", "tool": "Bash", "summary": command, "toolUseId": id })
}

async fn host(state: &Arc<AppState>, project: &str, session: &str, held: Held) -> Host {
    let held = Arc::new(Mutex::new(held));
    let (state, inner) = (state.clone(), held.clone());
    let family = held.lock().unwrap().family;
    let reference = json!(format!("{}:{project}:{session}", state.metadata.server_id));
    let task = tokio::spawn(async move {
        loop {
            let poll = json!({
                "action": "poll", "sessionRef": reference, "agent": format!("acp:{family}"),
                "pid": 1, "instance": "i1", "version": 1,
                "capabilities": ["state", "approve", "send", "mode"], "holdMs": 300,
            });
            let answer = crate::pi_chat_channel::dispatch(&state, poll.as_object().unwrap())
                .await
                .unwrap();
            for command in answer["commands"].as_array().cloned().unwrap_or_default() {
                let result = {
                    let mut held = inner.lock().unwrap();
                    if command["kind"] == "approve" {
                        let id = command["params"]["toolUseId"].clone();
                        held.waiting.retain(|one| one["toolUseId"] != id);
                        held.allowed
                            .push(id.as_str().unwrap_or_default().to_string());
                    }
                    if command["kind"] == "mode" {
                        assert_eq!(command["params"]["keepWaiting"], true);
                        held.level = command["params"]["mode"].as_str().unwrap().to_string();
                    }
                    json!({
                        "family": family, "working": !held.idle, "childExited": false,
                        "accepted": true, "approvalLevel": held.level,
                        "nativeMode": if held.plan { "plan" } else { "default" },
                        "pendingPermission": held.waiting.first(),
                        "pendingPermissionCount": held.waiting.len(),
                    })
                };
                let ack = json!({ "action": "ack", "sessionRef": reference,
                    "id": command["id"], "ok": true, "result": result });
                let _ = crate::pi_chat_channel::dispatch(&state, ack.as_object().unwrap()).await;
            }
        }
    });
    for _ in 0..100 {
        if crate::pi_chat_channel::live(project, session).is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    Host {
        project: project.to_string(),
        session: session.to_string(),
        held,
        task,
    }
}

fn computer(state: &AppState, level: &str) {
    let skip = level == "skip-permissions";
    let at = "2026-12-30T00:00:00.000Z";
    let settings = json!({
        "agentPermissionLevel": level, "agentPermissionLevelConfirmedAt": at,
        "agentAcceptAllEnabled": skip, "nativeNeverStopApprovals": skip,
        "nativeNeverStopApprovalsConfirmedAt": at, "agentCheckDeletesWithSupervisor": true,
    });
    std::fs::create_dir_all(&state.paths.app_config_dir).expect("config folder");
    let file = crate::shared_settings_file::shared_settings_path(&state.paths);
    std::fs::write(file, settings.to_string()).expect("write the settings");
}

/// Another chat of the same project.
fn another(chat: &Chat, runtime: Value) -> String {
    let mut settings = json!({
        "agentName": "claude", "agentActivity": { "activity": "working" },
        "nonCliMode": true, "acpMode": true, "acpFamily": "claude",
        "agentSessionId": uuid::Uuid::new_v4().to_string(), "acpApprovalLevel": "auto",
    });
    for (key, value) in runtime.as_object().unwrap() {
        settings[key] = value.clone();
    }
    let db = open_gxserver_database(&chat.state.paths).unwrap();
    DomainRepository::new(&db, chat.state.metadata.server_id.as_str())
        .create_session(
            json!({
                "projectId": chat.project, "kind": "agent", "agentId": "claude",
                "title": "Another", "lifecycleState": "running", "runtimeSettings": settings,
            })
            .as_object()
            .unwrap(),
            false,
        )
        .unwrap()["sessionId"]
        .as_str()
        .unwrap()
        .to_string()
}

fn stored(chat: &Chat, session: &str) -> Value {
    let db = open_gxserver_database(&chat.state.paths).unwrap();
    DomainRepository::new(&db, chat.state.metadata.server_id.as_str())
        .get_session(&chat.project, session)
        .unwrap()
        .unwrap()["runtimeSettings"]
        .clone()
}

async fn press(chat: &Chat, id: &str) -> (StatusCode, Value) {
    press_with(chat, id, false).await
}

async fn press_with(chat: &Chat, id: &str, over: bool) -> (StatusCode, Value) {
    let user = crate::security::Principal::Owner {
        device_id: "desk".to_string(),
    };
    let routed = crate::stop_asking::handle_stop_asking_in_chat_http(
        &chat.state,
        &user,
        "/api/stopAskingInChat".to_string(),
        uuid::Uuid::new_v4().to_string(),
        &json!({ "params": {
            "projectId": chat.project, "sessionId": chat.session, "toolUseId": id,
            "confirmed": true, "everyChat": true, "requestOver": over,
        } }),
    )
    .await;
    (
        routed.response.status(),
        response_json(routed.response).await,
    )
}

fn store_card(chat: &Chat, session: &str, card: &Value) {
    let routed = crate::server::dispatch_agent_http_blocking(
        &chat.state,
        "/api/ingestAgentHookEvent".to_string(),
        "store".to_string(),
        json!({
            "projectId": chat.project, "sessionId": session, "agentName": "claude",
            "eventName": "PermissionRequest", "status": "attention", "toolName": card["tool"],
            "toolInput": { "command": card["summary"] }, "toolUseId": card["toolUseId"],
        })
        .as_object()
        .unwrap()
        .clone(),
    );
    assert_eq!(routed.response.status(), StatusCode::OK);
}

fn asking(waiting: Vec<Value>) -> Held {
    Held {
        family: "claude",
        level: "auto".to_string(),
        waiting,
        ..Held::default()
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn all_chats_that_follow_the_computer_come_along_and_go_on_following() {
    let chat = Chat::new("claude", json!({ "acpApprovalLevel": "auto" }));
    let (project, state) = (chat.project.clone(), chat.state.clone());
    let follower = another(&chat, json!({}));
    let picked = another(&chat, json!({ "acpApprovalLevelPicked": true }));
    let in_plan = another(&chat, json!({}));
    let own = host(
        &state,
        &project,
        &chat.session,
        asking(vec![approval("t1", "git push"), approval("t2", "npm test")]),
    )
    .await;
    let followed = host(
        &state,
        &project,
        &follower,
        asking(vec![approval("f1", "make")]),
    )
    .await;
    let kept = host(&state, &project, &picked, asking(vec![])).await;
    let planning = host(
        &state,
        &project,
        &in_plan,
        Held {
            plan: true,
            ..asking(vec![])
        },
    )
    .await;

    // The computer still asks: nothing is allowed and nobody is raised.
    computer(&state, "ask-risky");
    // One that skips already, with a request that waits while its host isn't connected.
    let away = another(
        &chat,
        json!({ "acpApprovalLevel": "full-access", "acpApprovalLevelPicked": true }),
    );
    store_card(&chat, &away, &approval("a1", "make clean"));
    let (status, _) = press(&chat, "t1").await;
    assert!(!status.is_success());
    assert_eq!(own.held.lock().unwrap().waiting.len(), 2);
    assert_eq!(followed.held.lock().unwrap().level, "auto");

    computer(&state, "skip-permissions");
    let (status, answer) = press(&chat, "t1").await;
    assert!(status.is_success(), "{answer}");
    assert_eq!(
        answer["result"]["message"],
        "Skip permissions is on for this computer. 1 other running chat stopped asking."
    );
    for (host, session) in [(&own, &chat.session), (&followed, &follower)] {
        assert_eq!(host.held.lock().unwrap().level, "full-access");
        let runtime = stored(&chat, session);
        assert_eq!(runtime["acpApprovalLevel"], "full-access");
        assert!(runtime["acpApprovalLevelPicked"].is_null(), "no own pick");
    }
    for (host, session) in [(&kept, &picked), (&planning, &in_plan)] {
        assert_eq!(host.held.lock().unwrap().level, "auto");
        assert_eq!(stored(&chat, session)["acpApprovalLevel"], "auto");
    }

    assert!(crate::stop_asking::left_waiting(
        &state.paths,
        &project,
        &away
    ));

    // What waited before is stored again, as when its host connects again: it goes on waiting.
    store_card(&chat, &chat.session, &approval("t2", "npm test"));
    store_card(&chat, &follower, &approval("f1", "make"));
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(own.held.lock().unwrap().allowed, ["t1"]);
    assert!(followed.held.lock().unwrap().allowed.is_empty());

    // Nothing waits there anymore, so the next one is new and Skip permissions answers it.
    followed.held.lock().unwrap().waiting.clear();
    let mut marked = true;
    for _ in 0..50 {
        crate::stop_asking::activity_changed(&state, &project, &follower);
        tokio::time::sleep(Duration::from_millis(100)).await;
        marked = crate::stop_asking::left_waiting(&state.paths, &project, &follower);
        if !marked {
            break;
        }
    }
    assert!(!marked);
    followed.held.lock().unwrap().waiting = vec![approval("f2", "make test")];
    store_card(&chat, &follower, &approval("f2", "make test"));
    for _ in 0..50 {
        if !followed.held.lock().unwrap().allowed.is_empty() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(followed.held.lock().unwrap().allowed, ["f2"]);
}

/// The computer did change, so an error may not read as if nothing had happened.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_request_that_changed_meanwhile_still_brings_the_chats_along_and_says_so() {
    let chat = Chat::new("claude", json!({ "acpApprovalLevel": "auto" }));
    let state = chat.state.clone();
    let own = host(
        &state,
        &chat.project,
        &chat.session,
        asking(vec![approval("t2", "npm test")]),
    )
    .await;
    computer(&state, "skip-permissions");
    let (status, answer) = press(&chat, "t1").await;
    assert!(!status.is_success());
    assert!(answer.to_string().contains(
        "Skip permissions is on for this computer now, but this request was not allowed"
    ));
    for _ in 0..80 {
        if own.held.lock().unwrap().level == "full-access" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let held = own.held.lock().unwrap();
    assert_eq!(held.level, "full-access");
    assert!(held.allowed.is_empty());
}

/// Grok takes the level after its reply, which may be hours later: the computer counts then.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_computer_lowered_before_the_reply_ends_raises_nobody() {
    let chat = Chat::new("grok", json!({ "acpApprovalLevel": "auto" }));
    let state = chat.state.clone();
    let held = Held {
        family: "grok",
        ..asking(vec![approval("t1", "git push")])
    };
    let own = host(&state, &chat.project, &chat.session, held).await;
    computer(&state, "skip-permissions");
    let (status, answer) = press(&chat, "t1").await;
    assert!(status.is_success(), "{answer}");
    assert_eq!(own.held.lock().unwrap().allowed, ["t1"]);
    computer(&state, "ask-risky");
    own.held.lock().unwrap().idle = true;
    tokio::time::sleep(Duration::from_secs(5)).await;
    assert_eq!(own.held.lock().unwrap().level, "auto");
    assert_eq!(stored(&chat, &chat.session)["acpApprovalLevel"], "auto");
}

/// The user confirmed, then pressed Deny: the host may still wait when this call comes first.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_request_that_is_over_for_the_app_is_never_allowed() {
    let chat = Chat::new("claude", json!({ "acpApprovalLevel": "auto" }));
    let state = chat.state.clone();
    let follower = another(&chat, json!({}));
    let waiting = vec![approval("t1", "git push")];
    let own = host(&state, &chat.project, &chat.session, asking(waiting)).await;
    let followed = host(&state, &chat.project, &follower, asking(vec![])).await;
    computer(&state, "skip-permissions");
    let (status, answer) = press_with(&chat, "t1", true).await;
    assert!(status.is_success(), "{answer}");
    assert_eq!(answer["result"]["allowed"], false);
    // Also when its card is stored again: "Never stop for approvals" leaves it to the user.
    store_card(&chat, &chat.session, &approval("t1", "git push"));
    tokio::time::sleep(Duration::from_secs(2)).await;
    for host in [&own, &followed] {
        let held = host.held.lock().unwrap();
        assert_eq!(held.level, "full-access");
        assert!(held.allowed.is_empty());
    }
    assert_eq!(own.held.lock().unwrap().waiting.len(), 1);
}

/// A project added after the last edit of the agents has an empty list of its own: its chats start
/// with the agents of the global one, so an agent's own level counts there too.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_agents_own_level_counts_in_a_project_without_an_agent_list() {
    let chat = Chat::new("claude", json!({ "acpApprovalLevel": "auto" }));
    let state = chat.state.clone();
    let (project, careful, ordinary) = {
        let db = open_gxserver_database(&state.paths).unwrap();
        let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let agents = json!([
            { "agentId": "claude", "name": "Claude", "icon": "claude", "command": "claude" },
            { "agentId": "careful", "name": "Careful", "icon": "claude", "command": "claude",
              "acceptAllMode": "disabled" },
        ]);
        db.execute(
            "UPDATE projects SET customAgentsJson = ?1 WHERE projectId = ?2",
            [agents.to_string(), chat.project.clone()],
        )
        .unwrap();
        let folder = state.paths.app_config_dir.join("new-project");
        std::fs::create_dir_all(&folder).unwrap();
        let new = json!({ "name": "New", "path": folder });
        let project = repo.create_project(new.as_object().unwrap()).unwrap();
        assert!(project["customAgents"]
            .as_array()
            .is_none_or(|agents| agents.is_empty()));
        let start = |agent: &str| {
            let params = json!({
                "agentId": agent, "title": agent, "lifecycleState": "running",
                "runtimeSettings": { "nonCliMode": true },
            });
            let params = crate::agents::create_agent_session_params_for_project(
                &db,
                &project,
                params.as_object().unwrap(),
            )
            .unwrap();
            repo.create_session(&params, false).unwrap()
        };
        (
            project["projectId"].as_str().unwrap().to_string(),
            start("careful"),
            start("claude"),
        )
    };
    let id = |session: &Value| session["sessionId"].as_str().unwrap().to_string();
    assert_ne!(
        careful["runtimeSettings"]["acpApprovalLevel"],
        "full-access"
    );
    let waiting = vec![approval("t1", "git push")];
    let _own = host(&state, &chat.project, &chat.session, asking(waiting)).await;
    let asks = host(&state, &project, &id(&careful), asking(vec![])).await;
    let follows = host(&state, &project, &id(&ordinary), asking(vec![])).await;

    computer(&state, "ask-everything");
    let from = |session: &Value| {
        let card = crate::session_chat::derive_session_chat_prompt(
            Some("Bash"),
            Some(&json!({ "command": "make" })),
            Some("PermissionRequest"),
        )
        .unwrap()
        .with_tool_use_id(Some("c1".to_string()));
        crate::stop_asking::why_of(&state.paths, session, &card).map(|why| why.from)
    };
    let cards = (from(&careful), from(&ordinary));

    computer(&state, "skip-permissions");
    let (status, answer) = press(&chat, "t1").await;
    assert!(status.is_success(), "{answer}");
    assert_eq!(follows.held.lock().unwrap().level, "full-access");
    assert_eq!(
        asks.held.lock().unwrap().level,
        "auto",
        "its agent asks, so it keeps its level"
    );
    assert_eq!(cards, (Some("agent"), Some("computer")));
}
