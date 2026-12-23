//! A chat Ghostex moved to another account after a usage limit carries on by itself, once, and
//! never after Stop.
use super::*;
use crate::accounts::carry_on;
use crate::accounts::continuation::{self, SwitchSource};
use crate::accounts::recovery;
use crate::session_chat_notice::{
    SessionChatTerminalNotice, SessionChatTerminalNoticeSeverity, SessionChatTerminalNoticeSource,
};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The words of a limit that ends in three days, whenever the tests run.
pub(super) static LIMIT: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    let reset = chrono::Utc::now() + chrono::Duration::days(3);
    format!(
        "You've hit your weekly limit · resets {} at 7am (UTC)",
        reset.format("%b %-d")
    )
});

pub(super) struct Chat {
    pub(super) state: Arc<AppState>,
    pub(super) project: String,
    pub(super) session: String,
    pub(super) agent: &'static str,
    transcript: std::path::PathBuf,
    _temp: tempfile::TempDir,
}

impl Chat {
    /// A Native chat with a conversation, whose `runtimeSettings` also hold `extra`.
    pub(super) fn new(agent: &'static str, extra: Value) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let state = test_app_state(get_gxserver_paths(Some(temp.path().to_path_buf())));
        let db = open_gxserver_database(&state.paths).unwrap();
        let repo = DomainRepository::new(&db, state.metadata.server_id.as_str());
        let project = repo
            .create_project(
                json!({ "name": "Carry on", "path": temp.path() })
                    .as_object()
                    .unwrap(),
            )
            .unwrap()["projectId"]
            .as_str()
            .unwrap()
            .to_string();
        let conversation = uuid::Uuid::new_v4().to_string();
        let transcript = temp.path().join(format!("{conversation}.jsonl"));
        let mut runtime = json!({
            "agentName": agent, "agentActivity": { "activity": "idle" },
            "nonCliMode": true, "acpMode": true, "acpFamily": agent,
            "agentSessionId": conversation, "agentSessionPath": transcript,
            "firstPrompt": "hi", "hasConversation": true, "firstUserMessage": "hi",
        });
        for (key, value) in extra.as_object().unwrap() {
            runtime[key] = value.clone();
        }
        let session = repo
            .create_session(
                json!({
                    "projectId": project, "kind": "agent", "agentId": agent, "title": "Carry on",
                    "lifecycleState": "running", "runtimeSettings": runtime,
                })
                .as_object()
                .unwrap(),
                false,
            )
            .unwrap()["sessionId"]
            .as_str()
            .unwrap()
            .to_string();
        let chat = Self {
            state,
            project,
            session,
            agent,
            transcript,
            _temp: temp,
        };
        chat.write_row(json!({ "type": "user", "message": { "role": "user", "content": "hi" } }));
        chat
    }

    /// One that an automatic switch just brought to its new account.
    pub(super) fn moved() -> Self {
        Self::new(
            "claude",
            json!({
                "accountPolicyOverride": { "enabled": true, "atLimit": "switch",
                    "priority": "soonestReset", "retryErrors": true },
                "accountSwitch": {
                    "id": "s1", "provider": "claude", "source": "automatic", "carriesOn": true,
                    "phase": "resuming", "accountReady": true, "toAccountId": "work",
                },
            }),
        )
    }

    pub(super) fn stored(&self) -> Value {
        let db = open_gxserver_database(&self.state.paths).unwrap();
        DomainRepository::new(&db, self.state.metadata.server_id.as_str())
            .get_session(&self.project, &self.session)
            .unwrap()
            .unwrap()
    }

    pub(super) fn runtime(&self, pointer: &str) -> Value {
        self.stored()["runtimeSettings"]
            .pointer(pointer)
            .cloned()
            .unwrap_or(Value::Null)
    }

    pub(super) fn write_row(&self, mut row: Value) {
        use std::io::Write;
        // The conversation's order is its timestamps', which count milliseconds.
        std::thread::sleep(Duration::from_millis(5));
        row["timestamp"] = json!(chrono::Utc::now().to_rfc3339());
        row["uuid"] = json!(uuid::Uuid::new_v4().to_string());
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.transcript)
            .unwrap();
        writeln!(file, "{row}").unwrap();
    }

    /// The agent wrote something of its own.
    pub(super) fn answers(&self) {
        self.write_row(json!({ "type": "assistant", "message": {
            "role": "assistant", "model": "claude-opus-5-6",
            "content": [{ "type": "text", "text": "Back at it." }],
        } }));
    }

    pub(super) fn limit(&self, detected_at: &str) {
        let mut notice = SessionChatTerminalNotice::new(
            "usageLimit",
            SessionChatTerminalNoticeSeverity::Error,
            SessionChatTerminalNoticeSource::Watchdog,
            "The agent hit a usage limit",
        )
        .with_details(Some(LIMIT.to_string()))
        .with_input_blocking(false);
        notice.detected_at = detected_at.to_string();
        self.state.session_chat_option_cache.lock().unwrap().insert(
            crate::server::session_observer_key(&self.project, &self.session),
            crate::session_chat_options::SessionChatOptionCacheEntry {
                fetched_at: Instant::now(),
                projected_compacting: None,
                projected_fleet: None,
                projected_monitor: None,
                projected_screen_approval: None,
                unpublished_screen_approval: None,
                model_grace_started: None,
                retired_notice: None,
                value: crate::session_chat_options::SessionChatTerminalDetection {
                    notice: Some(notice),
                    captured: true,
                    attempted: true,
                    ..Default::default()
                },
            },
        );
    }

    fn sees_limit(&self) -> bool {
        crate::session_chat_options::cached_session_chat_terminal_notice(
            &self.state,
            &self.project,
            &self.session,
        )
        .is_some_and(|notice| notice.kind == "usageLimit")
    }

    pub(super) fn carry_on(&self) {
        let db = open_gxserver_database(&self.state.paths).unwrap();
        let repo = DomainRepository::new(&db, self.state.metadata.server_id.as_str());
        continuation::start(&self.state, &repo, &self.stored(), SwitchSource::Automatic).unwrap();
    }

    pub(super) fn user_action(&self, stop: bool) {
        recovery::user_action(&self.state, &self.project, &self.session, stop).unwrap();
    }

    pub(super) async fn until(&self, what: &str, done: impl Fn(&Self) -> bool) {
        for _ in 0..300 {
            if done(self) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("never: {what}; {}", self.stored()["runtimeSettings"]);
    }
}

/// A stand-in for the agent's Native host. It never runs an agent and never reaches a network.
pub(super) struct Host {
    pub(super) taken: Arc<Mutex<Vec<String>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Host {
    /// `pause` makes it stop listening for that long after its first answer about its state, the
    /// way a host that is busy starting its agent does.
    pub(super) fn open(chat: &Chat, pause: Option<Duration>) -> Self {
        let taken = Arc::new(Mutex::new(Vec::new()));
        let (state, log, agent) = (chat.state.clone(), taken.clone(), chat.agent);
        let reference = json!(format!(
            "{}:{}:{}",
            state.metadata.server_id, chat.project, chat.session
        ));
        let mut pause = pause;
        let task = tokio::spawn(async move {
            loop {
                let poll = json!({
                    "action": "poll", "sessionRef": reference, "agent": format!("acp:{agent}"),
                    "pid": 1, "instance": "i1", "version": 1,
                    "capabilities": ["state", "send"], "holdMs": 500,
                });
                let answer = crate::pi_chat_channel::dispatch(&state, poll.as_object().unwrap())
                    .await
                    .unwrap();
                let mut asked = false;
                for command in answer["commands"].as_array().cloned().unwrap_or_default() {
                    let result = if command["kind"] == "state" {
                        asked = true;
                        json!({ "family": agent, "working": false, "childExited": false,
                            "nativeSessionId": "x" })
                    } else {
                        if command["kind"] == "send" {
                            let text = command["params"]["text"].as_str().unwrap_or_default();
                            log.lock().unwrap().push(text.to_string());
                        }
                        json!({ "accepted": true })
                    };
                    let ack = json!({ "action": "ack", "sessionRef": reference,
                        "id": command["id"], "ok": true, "result": result });
                    let _ =
                        crate::pi_chat_channel::dispatch(&state, ack.as_object().unwrap()).await;
                }
                if asked {
                    if let Some(pause) = pause.take() {
                        tokio::time::sleep(pause).await;
                    }
                }
            }
        });
        Self { taken, task }
    }

    pub(super) fn taken(&self) -> Vec<String> {
        self.taken.lock().unwrap().clone()
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.task.abort();
    }
}

#[tokio::test]
async fn a_message_never_hides_the_next_claude_or_codex_limit() {
    for agent in ["claude", "codex"] {
        let chat = Chat::new(agent, json!({}));
        chat.limit("2026-12-22T20:30:40.000Z");
        assert!(chat.sees_limit(), "{agent}");
        chat.user_action(false);
        // The message ran into the same limit, in the same words.
        chat.limit("2026-12-22T20:30:52.000Z");
        assert!(chat.sees_limit(), "{agent}");
        assert!(chat.runtime("/quotaLimit").is_null(), "{agent}");
    }
}

#[tokio::test]
async fn an_old_hidden_limit_shows_again_and_antigravity_keeps_hiding_its_own() {
    let hidden = json!({ "quotaLimit": { "status": "suppressed", "evidence": LIMIT.as_str() } });
    for (agent, shows) in [("claude", true), ("codex", true), ("antigravity", false)] {
        let chat = Chat::new(agent, hidden.clone());
        let db = open_gxserver_database(&chat.state.paths).unwrap();
        let repo = DomainRepository::new(&db, chat.state.metadata.server_id.as_str());
        crate::accounts::quota_wait::restore(&chat.state, &repo, &chat.stored());
        chat.limit("2026-12-22T20:30:40.000Z");
        assert_eq!(chat.sees_limit(), shows, "{agent}");
        assert_eq!(chat.runtime("/quotaLimit").is_null(), shows, "{agent}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_carry_on_the_agent_missed_is_sent_once_it_listens() {
    let chat = Chat::moved();
    let host = Host::open(&chat, Some(Duration::from_millis(7500)));
    tokio::time::sleep(Duration::from_millis(300)).await;
    chat.carry_on();
    chat.until("the chat was told to carry on", |chat| {
        chat.runtime("/accountRecovery/status") != "retrying"
    })
    .await;
    assert_eq!(chat.runtime("/accountRecovery/status"), "resumed");
    assert_eq!(chat.runtime("/accountSwitch/phase"), "success");
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(host.taken(), ["."]);
}

#[tokio::test(flavor = "multi_thread")]
async fn stop_wins_over_a_carry_on_that_waits_for_the_agent() {
    let chat = Chat::moved();
    let host = Host::open(&chat, Some(Duration::from_millis(7500)));
    tokio::time::sleep(Duration::from_millis(300)).await;
    chat.carry_on();
    // The "." waits in the channel by now, or is about to: the agent is not listening.
    tokio::time::sleep(Duration::from_millis(5500)).await;
    chat.user_action(true);
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert!(host.taken().is_empty(), "{:?}", host.taken());
    assert_eq!(chat.runtime("/accountRecoverySuppressed"), true);
}

#[test]
fn stop_takes_back_what_the_agent_has_not_picked_up() {
    use crate::pi_chat_channel::{request_while, ChannelError};
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let chat = runtime.block_on(async { Chat::moved() });
    // One poll opens the channel; nobody listens after it.
    let reference = json!(format!(
        "{}:{}:{}",
        chat.state.metadata.server_id, chat.project, chat.session
    ));
    let poll = json!({ "action": "poll", "sessionRef": reference, "agent": "acp:claude", "pid": 1,
        "instance": "i1", "version": 1, "capabilities": ["state", "send"], "holdMs": 200 });
    let listen = || {
        runtime
            .block_on(crate::pi_chat_channel::dispatch(
                &chat.state,
                poll.as_object().unwrap(),
            ))
            .unwrap()["commands"]
            .as_array()
            .into_iter()
            .flatten()
            // The server also asks how the agent is.
            .filter(|command| command["kind"] != "state")
            .cloned()
            .collect::<Vec<_>>()
    };
    listen();
    let (project, session) = (chat.project.clone(), chat.session.clone());
    let queued = std::thread::spawn(move || {
        let wanted: crate::pi_chat_channel::StillWanted = Arc::new(|| true);
        let params = json!({ "text": "." });
        let wait = Duration::from_secs(20);
        request_while(&project, &session, "send", params, wait, Some(wanted))
    });
    std::thread::sleep(Duration::from_millis(500));
    chat.user_action(true);
    assert_eq!(listen(), Vec::<Value>::new());
    assert!(matches!(
        queued.join().unwrap(),
        Err(ChannelError::Unavailable(_))
    ));
    // And after Stop nothing gets in at all.
    let refused = request_while(
        &chat.project,
        &chat.session,
        "send",
        json!({ "text": "." }),
        Duration::from_secs(20),
        Some(Arc::new(|| false)),
    );
    assert!(matches!(refused, Err(ChannelError::Unavailable(_))));
    assert!(listen().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_moved_chat_holds_a_connector_restart_until_it_answers() {
    let chat = Chat::moved();
    assert!(carry_on::unanswered(&chat.stored()).await);
    let host = Host::open(&chat, None);
    tokio::time::sleep(Duration::from_millis(300)).await;
    chat.carry_on();
    assert!(carry_on::unanswered(&chat.stored()).await);
    chat.until("the chat was told to carry on", |chat| {
        chat.runtime("/accountRecovery/status") == "resumed"
    })
    .await;
    assert_eq!(host.taken(), ["."]);
    assert!(carry_on::unanswered(&chat.stored()).await);
    chat.answers();
    assert!(!carry_on::unanswered(&chat.stored()).await);
}

#[test]
fn retry_carries_on_exactly_when_the_failed_switch_would_have() {
    let failed = |switch: Value| json!({ "runtimeSettings": { "accountSwitch": switch } });
    let owed = |switch: Value| continuation::retries_owed_carry_on(&failed(switch), "work");
    assert!(owed(
        json!({ "phase": "failed", "toAccountId": "work", "source": "manual", "carriesOn": true })
    ));
    assert!(owed(
        json!({ "phase": "failed", "toAccountId": "work", "source": "automatic" })
    ));
    for switch in [
        json!({ "phase": "failed", "toAccountId": "work", "source": "manual" }),
        json!({ "phase": "failed", "toAccountId": "home", "source": "automatic" }),
        json!({ "phase": "success", "toAccountId": "work", "source": "automatic" }),
        json!({ "phase": "failed", "toAccountId": "work", "source": "manual", "carriesOn": false }),
    ] {
        assert!(!owed(switch.clone()), "{switch}");
    }
}
