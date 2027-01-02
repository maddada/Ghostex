//! Calls from a connected computer that say how much a chat here may do without asking: they count
//! when the user made them there, over the own connection and over an approved link alike.

use super::connected_computers_routes::{grant, post, register, request, serve, temp_state};
use super::*;
use crate::connected_computers::{pairs, user_acted};
use crate::security::{Principal, SessionRole};

/// Two computers in one process: `here` is the user's laptop, `there` the one it is connected to.
struct Pair {
    here: Arc<AppState>,
    there: Arc<AppState>,
    /// What `there` lets `here` in with.
    token: String,
    /// An agent's own token here, and its chat, as a coordinator names itself to `there`.
    agent: String,
    coordinator: String,
    _dirs: (tempfile::TempDir, tempfile::TempDir),
}

async fn pair(here_id: &str, there_id: &str) -> Pair {
    let (here_dir, here) = temp_state(here_id);
    let (there_dir, there) = temp_state(there_id);
    let url = serve(there.clone()).await;
    let token = grant(&there, here_id, true, false).await.expect("a token");
    register(
        &here,
        json!({ "serverId": there_id, "name": "Studio", "baseUrl": url, "token": token }),
    )
    .await;
    let (project, session) = chat(&here, "claude", json!({}));
    let agent = here
        .security
        .session_tokens
        .mint_session(&project, &session, SessionRole::Agent);
    Pair {
        here,
        there,
        token,
        agent,
        coordinator: format!("{here_id}:{project}:{session}"),
        _dirs: (here_dir, there_dir),
    }
}

impl Pair {
    /// Through the relay here, as the desktop app, the phone and the CLI go.
    async fn relayed(&self, token: &str, path: &str, params: &Value) -> (StatusCode, Value) {
        let path = format!(
            "/api/computers/{}/relay{path}",
            self.there.metadata.server_id
        );
        post(&self.here, &path, token, params.clone()).await
    }
    async fn user(&self, path: &str, params: &Value) -> (StatusCode, Value) {
        self.relayed(&self.here.auth_token, path, params).await
    }
    async fn agent(&self, path: &str, params: &Value) -> (StatusCode, Value) {
        self.relayed(&self.agent, path, params).await
    }
    /// Straight to `there` with its token, with what this computer says, if anything.
    async fn straight(
        &self,
        says: Option<&str>,
        path: &str,
        params: &Value,
    ) -> (StatusCode, Value) {
        self.straight_with(&self.token, says, path, params).await
    }
    async fn straight_with(
        &self,
        token: &str,
        says: Option<&str>,
        path: &str,
        params: &Value,
    ) -> (StatusCode, Value) {
        let body = json!({ "params": params });
        let mut request = request(Method::POST, path, token, Some(body));
        if let Some(says) = says {
            let value = axum::http::HeaderValue::from_str(says).unwrap();
            request.headers_mut().insert(user_acted::HEADER, value);
        }
        let routed = route_http(self.there.clone(), request, "test".to_string()).await;
        let status = routed.response.status();
        (status, response_json(routed.response).await)
    }
}

/// A chat of `agent` in a project of its own, with these runtime settings.
fn chat(state: &Arc<AppState>, agent: &str, runtime: Value) -> (String, String) {
    let db = crate::storage::open_gxserver_database(&state.paths).expect("open db");
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let object = |value: Value| value.as_object().cloned().expect("an object");
    let project = repository
        .create_project(&object(
            json!({ "name": "Garden", "path": state.paths.root_dir }),
        ))
        .expect("a project");
    let project = project["projectId"].as_str().unwrap().to_string();
    let session = repository
        .create_session(
            &object(json!({
                "projectId": project, "kind": if agent.is_empty() { "terminal" } else { "agent" },
                "agentId": agent, "title": "Water the plants", "lifecycleState": "running",
                "runtimeSettings": runtime,
            })),
            false,
        )
        .expect("a chat");
    (project, session["sessionId"].as_str().unwrap().to_string())
}

fn stored(state: &Arc<AppState>, project: &str, session: &str) -> Value {
    let db = crate::storage::open_gxserver_database(&state.paths).expect("open db");
    DomainRepository::new(&db, state.metadata.server_id.as_str())
        .get_session(project, session)
        .expect("read the chat")
        .expect("the chat")
}

fn native_at(level: &str) -> Value {
    json!({
        "nonCliMode": true, "acpMode": true, "acpFamily": "claude", "acpApprovalLevel": level,
    })
}

fn refused(answer: &(StatusCode, Value), words: &str) {
    let (status, body) = answer;
    assert_eq!(*status, StatusCode::FORBIDDEN, "{body}");
    let message = body["message"].as_str().unwrap_or_default();
    assert!(message.starts_with(words), "{message}");
}

const ONLY_THE_USER: &str = "Only you can let a chat on ";
const ONLY_THE_USER_STARTS: &str = "Only you can start a chat or terminal on ";
/// The whole sentence: what to do, and nothing else.
const OLDER: &str = "Update Ghostex on Peer to do this from there.";

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_mode_key_on_a_chat_of_another_computer() {
    let _serial = crate::connected_computers::tests::serial();
    let two = pair("S1key", "S2key").await;
    let (project, session) = chat(&two.there, "claude", native_at("ask"));
    let key = json!({ "projectId": project, "sessionId": session, "key": "shift-tab" });
    let send = "/api/sendSessionChatMessage";
    let level =
        || stored(&two.there, &project, &session)["runtimeSettings"]["acpApprovalLevel"].clone();

    refused(&two.agent(send, &key).await, ONLY_THE_USER);
    refused(&two.straight(Some("0"), send, &key).await, ONLY_THE_USER);
    refused(&two.straight(None, send, &key).await, OLDER);
    assert_eq!(level(), "ask");

    // Nobody answers for the chat in this test, so the level is stored for when someone does.
    let (status, body) = two.user(send, &key).await;
    assert_ne!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(level(), "auto");

    // Lowering stays open to everyone: the key goes from the top level to the lowest.
    let (project, session) = chat(&two.there, "claude", native_at("full-access"));
    let key = json!({ "projectId": project, "sessionId": session, "key": "shift-tab" });
    let (status, body) = two.agent(send, &key).await;
    assert_ne!(status, StatusCode::FORBIDDEN, "{body}");
    assert_eq!(
        stored(&two.there, &project, &session)["runtimeSettings"]["acpApprovalLevel"],
        "ask"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_start_on_another_computer() {
    let _serial = crate::connected_computers::tests::serial();
    let two = pair("S1start", "S2start").await;
    let (project, _) = chat(&two.there, "claude", json!({}));
    let start = |more: Value| {
        let mut params = json!({
            "projectId": project, "kind": "agent", "agentId": "claude", "title": "Weed the beds",
            "launchSettings": { "icon": "claude" },
            // The token file counts as an agent for "Only when I'm away" (free_computers/start.rs).
            "startCheck": { "light": true },
        });
        for (key, value) in more.as_object().unwrap() {
            params[key] = value.clone();
        }
        params
    };
    let create = "/api/createSession";
    for asks in [
        json!({ "launchSettings": { "acceptAllMode": "enabled" } }),
        json!({ "launchSettings": { "acceptAllMode": "auto" } }),
        json!({ "launchSettings": { "agentCommand": "claude --dangerously-skip-permissions" } }),
        json!({ "agentCommand": "claude --dangerously-skip-permissions" }),
        json!({ "launchSettings": { "startupText": "claude --dangerously-skip-permissions" } }),
        json!({ "launchSettings": { "agentLaunchPlan": { "startupText": "claude" } } }),
        json!({ "runtimeSettings": { "gbotHome": { "approval": "full" } } }),
    ] {
        let params = start(asks.clone());
        for by_agent in [
            two.agent(create, &params).await,
            two.straight(Some("0"), create, &params).await,
        ] {
            refused(&by_agent, ONLY_THE_USER_STARTS);
        }
        refused(&two.straight(None, create, &params).await, OLDER);
        let (status, body) = two.user(create, &params).await;
        assert_eq!(status, StatusCode::OK, "{asks}: {body}");
    }

    // Without a level it starts as before, and keeps which coordinator started it.
    let thread = crate::coordinators::REMOTE_COORDINATOR_THREAD_KEY;
    let params = start(json!({ "runtimeSettings": {
        thread: two.coordinator,
        "agentCommand": "claude --dangerously-skip-permissions",
        "gbot": { "botId": "B1" },
    } }));
    for says in [None, Some("0"), Some("1")] {
        let (status, body) = two.straight(says, create, &params).await;
        assert_eq!(status, StatusCode::OK, "{says:?}: {body}");
        let runtime = &body["result"]["session"]["runtimeSettings"];
        assert_eq!(runtime[thread], two.coordinator, "{says:?}");
        // What a later wake reads is gxserver's own to write.
        assert_eq!(runtime["agentCommand"].is_null(), says != Some("1"));
        assert_eq!(runtime["gbot"].is_null(), says != Some("1"));
    }
    let (status, body) = two.agent(create, &params).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let runtime = &body["result"]["session"]["runtimeSettings"];
    assert_eq!(runtime[thread], two.coordinator);

    // A terminal's own command is the user's to give as well, at its start and when it is woken.
    let (_, session) = chat(&two.there, "", json!({}));
    let terminal = json!({
        "projectId": project, "kind": "terminal", "launchSettings": { "startupText": "ls" },
        "startCheck": { "light": true },
    });
    let command = json!({ "projectId": project, "sessionId": session, "startupText": "ls" });
    for (path, params) in [
        (create, &terminal),
        ("/api/startSessionProvider", &command),
        ("/api/wakeSession", &command),
    ] {
        refused(&two.agent(path, params).await, ONLY_THE_USER_STARTS);
        let agents = two.straight(Some("0"), path, params).await;
        refused(&agents, ONLY_THE_USER_STARTS);
        refused(&two.straight(None, path, params).await, OLDER);
    }
    let (status, body) = two.user(create, &terminal).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let launch = &body["result"]["session"]["launchSettings"];
    assert_eq!(launch["startupText"], "ls");
}

/// The other routes that start a chat go through the same check.
#[test]
fn every_start_asks_the_same() {
    let object = |value: Value| value.as_object().cloned().unwrap();
    let top =
        object(json!({ "agentId": "claude", "launchSettings": { "acceptAllMode": "enabled" } }));
    let plain = object(json!({
        "agentId": "claude", crate::coordinators::REMOTE_COORDINATOR_THREAD_OF_PARAM: "S2same:P1:G1",
    }));
    for (user_acted, words) in [
        (None, Some(OLDER)),
        (Some(false), Some(ONLY_THE_USER_STARTS)),
        (Some(true), None),
    ] {
        let caller = Principal::Peer {
            server_id: "S2same".into(),
            name: "Peer".into(),
            user_acted,
        };
        for raw_plan in [false, true] {
            let started = crate::acp::approval::guard_create_from(&caller, &top, raw_plan);
            assert_eq!(started.is_err(), words.is_some());
            if let (Err(error), Some(words)) = (started, words) {
                assert!(error.message.starts_with(words), "{}", error.message);
            }
            let kept = crate::acp::approval::guard_create_from(&caller, &plain, raw_plan)
                .expect("a start without a level");
            assert_eq!(kept, plain);
        }
    }
}

/// An older app makes an Action's terminal first and starts it with the command next.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_action_leaves_no_empty_terminal() {
    let _serial = crate::connected_computers::tests::serial();
    let two = pair("S1action", "S2action").await;
    let (project, _) = chat(&two.there, "claude", json!({}));
    let there = |session: &str| {
        let db = crate::storage::open_gxserver_database(&two.there.paths).expect("open db");
        DomainRepository::new(&db, two.there.metadata.server_id.as_str())
            .get_session(&project, session)
            .expect("read the terminal")
            .is_some()
    };
    let ids = |session: &str| json!({ "projectId": project, "sessionId": session });
    let with_command = |session: &str| {
        let mut params = ids(session);
        params["startupText"] = json!("ls");
        params
    };
    let start = "/api/startSessionProvider";
    let terminal = json!({
        "projectId": project, "kind": "terminal", "lifecycleState": "running",
        "surface": "commands", "title": "Build",
    });
    let create = || async {
        let (status, body) = two.straight(None, "/api/createSession", &terminal).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let id = &body["result"]["session"]["sessionId"];
        id.as_str().unwrap().to_string()
    };

    let made = create().await;
    refused(
        &two.straight(None, start, &with_command(&made)).await,
        OLDER,
    );
    assert!(!there(&made));

    // A second try, by an agent there: the first one's terminal is gone, and nothing else goes.
    let made = create().await;
    refused(
        &two.straight(Some("0"), start, &with_command(&made)).await,
        ONLY_THE_USER_STARTS,
    );
    assert!(!there(&made));

    // One this computer made stays when another connected one names it.
    let other = grant(&two.there, "S3action", true, false)
        .await
        .expect("a token");
    let theirs = create().await;
    let command = with_command(&theirs);
    refused(
        &two.straight_with(&other, None, start, &command).await,
        OLDER,
    );
    assert!(there(&theirs));

    // One made on the computer itself stays, and so does one the user made from here.
    let token = &two.there.auth_token;
    let (status, own) = post(&two.there, "/api/createSession", token, terminal.clone()).await;
    assert_eq!(status, StatusCode::OK, "{own}");
    let (status, users) = two
        .straight(Some("1"), "/api/createSession", &terminal)
        .await;
    assert_eq!(status, StatusCode::OK, "{users}");
    for made in [&own, &users] {
        let id = made["result"]["session"]["sessionId"].as_str().unwrap();
        refused(&two.straight(None, start, &with_command(id)).await, OLDER);
        assert!(there(id));
    }

    // One made from here that was started since stays, though its row says nothing runs: the start
    // was let through, and here it only fails because its folder is gone.
    let slept = create().await;
    let db = crate::storage::open_gxserver_database(&two.there.paths).expect("open db");
    db.execute(
        "UPDATE sessions SET cwd = '/no/such/folder' WHERE sessionId = ?1",
        [&slept],
    )
    .unwrap();
    let (status, body) = two.straight(None, start, &ids(&slept)).await;
    assert_ne!(status, StatusCode::FORBIDDEN, "{body}");
    refused(
        &two.straight(None, start, &with_command(&slept)).await,
        OLDER,
    );
    assert!(there(&slept));
}

/// A paired phone is the user: on the computer itself, and through another one of theirs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_users_phone_does_what_it_always_did() {
    let _serial = crate::connected_computers::tests::serial();
    let two = pair("S1phone", "S2phone").await;
    let (project, session) = chat(&two.there, "claude", native_at("ask"));
    let (_, coder) = chat(&two.there, "command-code", json!({}));
    let (phone_here, phone_there) = (phone(&two.here), phone(&two.there));
    let answer = |through: bool, path: &'static str, params: Value| {
        let (two, phone_here, phone_there) = (&two, &phone_here, &phone_there);
        async move {
            match through {
                true => two.relayed(phone_here, path, &params).await,
                false => post(&two.there, path, phone_there, params).await,
            }
        }
    };
    for through in [false, true] {
        let before = stored(&two.there, &project, &session)["runtimeSettings"].clone();
        let key = json!({ "projectId": project, "sessionId": session, "key": "shift-tab" });
        let (status, body) = answer(through, "/api/sendSessionChatMessage", key).await;
        assert_ne!(status, StatusCode::FORBIDDEN, "{through}: {body}");
        let after = stored(&two.there, &project, &session)["runtimeSettings"].clone();
        assert_ne!(before["acpApprovalLevel"], after["acpApprovalLevel"]);

        for launch in [
            json!({ "acceptAllMode": "enabled" }),
            json!({ "startupText": "ls", "runtimeRelevant": { "queueProviderStartupText": true } }),
        ] {
            let kind = if launch["startupText"].is_null() {
                "agent"
            } else {
                "terminal"
            };
            let mut start = json!({ "projectId": project, "kind": kind, "launchSettings": launch });
            if kind == "agent" {
                start["agentId"] = json!("claude");
            }
            let (status, body) = answer(through, "/api/createSession", start).await;
            assert_eq!(status, StatusCode::OK, "{through}: {body}");
        }
        // An Action's start and "/mode" get past the check; what they start isn't there to run.
        let nowhere = json!({ "projectId": project, "sessionId": "G0none", "startupText": "ls" });
        let mode = json!({ "projectId": project, "sessionId": coder, "text": "/mode bypass" });
        for (path, params) in [
            ("/api/startSessionProvider", nowhere),
            ("/api/queueSessionChatPrompt", mode),
        ] {
            let (status, body) = answer(through, path, params).await;
            assert_ne!(status, StatusCode::FORBIDDEN, "{through} {path}: {body}");
        }
    }
}

/// A phone paired with this computer; answers its token.
fn phone(state: &Arc<AppState>) -> String {
    let token = crate::auth::mint_device_api_token();
    let db = crate::storage::open_gxserver_database(&state.paths).expect("open db");
    crate::remote_access::RemotePairingRepository::new(&db)
        .insert_device(&crate::remote_access::RemotePairedDeviceRecord {
            id: "phone".to_string(),
            name: "Phone".to_string(),
            platform: "android".to_string(),
            ssh_key_fingerprint: "SHA256:phone".to_string(),
            api_token_hash: Some(crate::auth::hash_device_api_token(&token)),
            paired_at: "2026-12-28T10:00:00.000Z".to_string(),
            ..Default::default()
        })
        .expect("a paired phone");
    crate::remote_access::reload_device_api_tokens(&db, &state.device_api_tokens)
        .expect("read the phones");
    token
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_mode_command_for_command_code_on_another_computer() {
    let _serial = crate::connected_computers::tests::serial();
    let two = pair("S1mode", "S2mode").await;
    let (project, session) = chat(&two.there, "command-code", json!({}));
    let ids = |more: Value| {
        let mut params = json!({ "projectId": project, "sessionId": session });
        for (key, value) in more.as_object().unwrap() {
            params[key] = value.clone();
        }
        params
    };
    let (send, queue) = ("/api/sendSessionChatMessage", "/api/queueSessionChatPrompt");
    for (path, params) in [
        (send, ids(json!({ "key": "shift-tab" }))),
        (send, ids(json!({ "text": "/mode bypass" }))),
        (queue, ids(json!({ "text": "/mode bypass" }))),
    ] {
        let by_agent = two.agent(path, &params).await;
        if params["key"].is_string() {
            refused(&by_agent, ONLY_THE_USER);
        } else {
            // Signed on its way, with the signature first, so it can't run as a command.
            assert_eq!(by_agent.0, StatusCode::OK, "{}", by_agent.1);
        }
        refused(&two.straight(Some("0"), path, &params).await, ONLY_THE_USER);
        refused(&two.straight(None, path, &params).await, OLDER);
    }
    let read = "/api/readSessionChatQueue";
    let (status, body) = two.straight(None, read, &ids(json!({}))).await;
    let waiting = body.to_string();
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(waiting.contains("Message from another agent"), "{waiting}");
    assert!(!waiting.contains("\"/mode"), "{waiting}");
    for (path, params) in [
        (send, ids(json!({ "key": "shift-tab" }))),
        (queue, ids(json!({ "text": "/mode bypass" }))),
    ] {
        let (status, body) = two.user(path, &params).await;
        assert_ne!(status, StatusCode::FORBIDDEN, "{path}: {body}");
    }
    // Any other message of an agent there is taken as before.
    let words = ids(json!({ "text": "Which mode suits this?" }));
    let (status, body) = two.agent(queue, &words).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn a_start_over_an_approved_link() {
    let _serial = crate::connected_computers::tests::serial();
    let (_dir, state) = temp_state("S1");
    let (_mesh, link) = crate::connected_computers::mesh::tests::linked_to_s2();
    crate::server::peer_http::start_peer_listener(state.clone()).await;
    let (project, _) = chat(&state, "claude", json!({}));
    let start = |more: Value| {
        let params = json!({
            "projectId": project, "kind": "agent", "agentId": "claude", "launchSettings": more,
        });
        move |said| async move {
            tokio::task::spawn_blocking(move || {
                let (status, body) =
                    pairs::take_call_for_tests(link, "S2", "/api/createSession", &params, said);
                (StatusCode::from_u16(status).unwrap(), body)
            })
            .await
            .unwrap()
        }
    };
    let top = json!({ "acceptAllMode": "enabled" });
    refused(&start(top.clone())(Some(false)).await, ONLY_THE_USER_STARTS);
    let older = start(top.clone())(None).await;
    refused(
        &older,
        "Update Ghostex on Computer 2 to do this from there.",
    );
    let (status, body) = start(top)(Some(true)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = start(json!({}))(None).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

/// Only a connected computer's own gxserver says who acted: from any other caller it is nothing.
#[test]
fn the_word_of_another_caller_changes_nothing() {
    let _serial = crate::connected_computers::tests::serial();
    let mut headers = axum::http::HeaderMap::new();
    headers.insert(user_acted::HEADER, user_acted::header_value(true));
    let agent = Principal::Session {
        project_id: "P1".into(),
        session_id: "G1".into(),
        role: SessionRole::Agent,
    };
    assert_eq!(user_acted::told_by(agent.clone(), &headers), agent);
    assert!(!agent.may_raise_level());
    // A computer the owner never connected.
    let stranger = Principal::Peer {
        server_id: "S9".into(),
        name: "Peer".into(),
        user_acted: None,
    };
    assert!(!user_acted::told_by(stranger, &headers).may_raise_level());
}

fn thread_models() -> Value {
    json!({"models":[{"agent":"codex","model":"A"},{"agent":"claude","model":"B"}]})
}

fn model_limits(state: &AppState, exhausted: &str) {
    let reset = (chrono::Utc::now() + chrono::Duration::hours(12)).to_rfc3339();
    let account = |provider: &str| {
        let full = provider == exhausted;
        json!({
            "provider":provider, "registered":true, "autoSwitchable":true,
            "email":"private@example.invalid", "sessions":[{"title":"private"}],
            "state":if full {"limitReached"} else {"ready"},
            "usage":[{"label":"7d", "usedPercent":if full {100} else {10}, "resetsAt":reset}]
        })
    };
    state
        .accounts
        .thread_roster
        .set(json!({"accounts":[account("codex"),account("claude")]}))
        .unwrap();
}

fn expected_order(full: usize) -> Value {
    let mut rows = [
        json!({"flag":null, "single":null, "rank":0}),
        json!({"flag":"out", "single":"out", "rank":null}),
    ];
    rows.swap(1, full);
    json!({"models":rows})
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn model_room_over_the_relay_uses_only_the_destination_reading() {
    use crate::coordinators::agent_room::THREAD_ROOM_ENDPOINT as ROOM;
    let _serial = crate::connected_computers::tests::serial();
    let two = pair("S1usage", "S2usage").await;
    model_limits(&two.here, "claude");
    model_limits(&two.there, "codex");
    let (status, local) = post(&two.here, ROOM, &two.agent, thread_models()).await;
    assert_eq!(status, StatusCode::OK, "{local}");
    assert_eq!(local["result"], expected_order(1));
    let (status, remote) = two.agent(ROOM, &thread_models()).await;
    assert_eq!(status, StatusCode::OK, "{remote}");
    assert_eq!(remote["result"], expected_order(0));
    let roster = json!({"operation":"roster","cachedOnly":true});
    assert_eq!(
        two.agent("/api/agentAccounts", &roster).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        two.straight(None, "/api/agentAccounts", &roster).await.0,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 3)]
async fn model_room_over_an_approved_link_returns_only_order_and_availability() {
    let _serial = crate::connected_computers::tests::serial();
    let (_dir, state) = temp_state("S1");
    model_limits(&state, "codex");
    let (_mesh, link) = crate::connected_computers::mesh::tests::linked_to_s2();
    crate::server::peer_http::start_peer_listener(state.clone()).await;
    let (status, reply) = tokio::task::spawn_blocking(move || {
        pairs::take_call_for_tests(
            link,
            "S2",
            crate::coordinators::agent_room::THREAD_ROOM_ENDPOINT,
            &thread_models(),
            Some(false),
        )
    })
    .await
    .unwrap();
    assert_eq!(status, 200, "{reply}");
    assert_eq!(reply["result"], expected_order(0));
}
