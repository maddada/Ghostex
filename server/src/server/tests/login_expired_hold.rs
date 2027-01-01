//! A chat whose Claude or Codex sign-in expired holds waiting messages with "Sign in to send
//! this.", frees the hold once a working sign-in lands (via Reconnect or the recovery pass), and
//! delivers waiting messages once each in order across restarts.
use super::limit_carry_on::{Chat, Host};
use super::limit_hold::{all_taken, nothing_taken};
use super::*;
use crate::accounts::{login_expired, model::*, recovery, store};
use crate::session_chat_queue_runtime as queue;
use chrono::{Duration as ChronoDuration, Utc};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Mutex as StdMutex;
use std::time::Duration;

static OWN_LOGIN_TEST_LOCK: std::sync::OnceLock<tokio::sync::Mutex<()>> =
    std::sync::OnceLock::new();

fn own_login_test_lock() -> &'static tokio::sync::Mutex<()> {
    OWN_LOGIN_TEST_LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
}

fn saved_claude_account(
    id: &str,
    selector: &str,
    login_expired_at: Option<String>,
    login_confirmed_at: Option<String>,
) -> SavedAccount {
    SavedAccount {
        id: id.to_string(),
        provider: Provider::Claude,
        selector: selector.to_string(),
        identity: format!("user-{selector}@example.com:org-{selector}"),
        name: format!("Account {selector}"),
        color: String::new(),
        indicator: String::new(),
        show_in_titlebar: false,
        eligible: true,
        shared_history: true,
        disabled: None,
        user_disabled: false,
        rigid: false,
        login_expired_at,
        login_confirmed_at,
        signed_in_at: None,
        synced: None,
        sign_in_ignored: false,
        keep_apart: false,
    }
}

fn write_registry(state: &AppState, accounts: Vec<SavedAccount>, enabled: bool) {
    let db = open_gxserver_database(&state.paths).unwrap();
    let mut registry = store::read(&db).unwrap();
    registry.accounts = accounts;
    let mut policy = Policy::default();
    policy.enabled = enabled;
    registry.defaults.insert(Provider::Claude, policy.clone());
    registry.defaults.insert(Provider::Codex, policy);
    store::write(&db, &registry).unwrap();
}

fn login_expired_hold(updated_at: chrono::DateTime<Utc>) -> Value {
    json!({
        "status": "needsAttention",
        "trigger": "loginExpired",
        "attempt": 0,
        "reason": "Claude is signed out, and no other automatic Claude account is ready.",
        "updatedAt": updated_at.to_rfc3339(),
    })
}

async fn write_for(state: &Arc<AppState>, project: &str, session: &str, text: &str) -> Value {
    crate::session_chat_send::sender_mark::note_user_send(&state.paths, project, session, text);
    let body = json!({
        "params": {
            "projectId": project,
            "sessionId": session,
            "text": text,
            "interrupt": false,
        }
    });
    let routed = crate::session_chat_send::handle_send_session_chat_message_http(
        state,
        "/api/sendSessionChatMessage".to_string(),
        "r1".to_string(),
        &body,
    )
    .await;
    response_json(routed.response).await["result"].clone()
}

fn waiting_for(
    state: &Arc<AppState>,
    project: &str,
    session: &str,
) -> Vec<crate::session_chat_queue::SessionChatQueuedPrompt> {
    let db = open_gxserver_database(&state.paths).unwrap();
    crate::session_chat_queue::read_session_chat_queue_snapshot_with(&db, project, session).queue
}

fn runtime_for(state: &Arc<AppState>, project: &str, session: &str, pointer: &str) -> Value {
    let db = open_gxserver_database(&state.paths).unwrap();
    DomainRepository::new(&db, state.metadata.server_id.as_str())
        .get_session(project, session)
        .unwrap()
        .unwrap()["runtimeSettings"]
        .pointer(pointer)
        .cloned()
        .unwrap_or(Value::Null)
}

async fn first_waits_for_sign_in_on(state: &Arc<AppState>, project: &str, session: &str) {
    for _ in 0..300 {
        if waiting_for(state, project, session)
            .first()
            .is_some_and(|row| {
                row.wait_label.as_deref() == Some("Not signed in")
                    && row.wait_reason.as_deref() == Some("Sign in to send this.")
            })
        {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!(
        "never waited for sign-in on {project}:{session}; {:?}",
        waiting_for(state, project, session)
    );
}

async fn first_waits_for_sign_in(chat: &Chat) {
    first_waits_for_sign_in_on(&chat.state, &chat.project, &chat.session).await;
}

/// Stand-in lifecycle for one running chat: `sleepSession` stops the old ACP host (so nothing
/// can be delivered to the old process afterwards) and `wakeSession` opens a fresh ACP host.
struct RestartableHost {
    project: String,
    session: String,
    old_taken: Arc<StdMutex<Vec<String>>>,
    new_taken: Arc<StdMutex<Vec<String>>>,
    sleeps: Arc<AtomicUsize>,
    wakes: Arc<AtomicUsize>,
    holder: Arc<StdMutex<Option<tokio::task::JoinHandle<()>>>>,
}

impl RestartableHost {
    fn open(state: Arc<AppState>, project: &str, session: &str) -> Self {
        Self::open_configured(state, project, session, None, false)
    }

    fn open_busy(state: Arc<AppState>, project: &str, session: &str) -> Self {
        Self::open_configured(state, project, session, None, true)
    }

    fn open_with_events(
        state: Arc<AppState>,
        project: &str,
        session: &str,
        events: Option<(String, Arc<StdMutex<Vec<String>>>)>,
    ) -> Self {
        Self::open_configured(state, project, session, events, false)
    }

    fn open_configured(
        state: Arc<AppState>,
        project: &str,
        session: &str,
        events: Option<(String, Arc<StdMutex<Vec<String>>>)>,
        working: bool,
    ) -> Self {
        let old_taken = Arc::new(StdMutex::new(Vec::new()));
        let new_taken = Arc::new(StdMutex::new(Vec::new()));
        let sleeps = Arc::new(AtomicUsize::new(0));
        let wakes = Arc::new(AtomicUsize::new(0));
        let old_host = Self::spawn_host(
            state.clone(),
            project,
            session,
            "i-old",
            old_taken.clone(),
            working,
        );
        let holder = Arc::new(StdMutex::new(Some(old_host)));
        let hook_holder = holder.clone();
        let hook_sleeps = sleeps.clone();
        let hook_wakes = wakes.clone();
        let hook_new_taken = new_taken.clone();
        let hook_state = state.clone();
        let pid = project.to_string();
        let sid = session.to_string();
        login_expired::test_lifecycle::set(project, session, move |path| {
            if path == "/api/sleepSession" {
                if let Some((label, log)) = &events {
                    log.lock().unwrap().push(format!("sleep:{label}"));
                }
                hook_sleeps.fetch_add(1, Ordering::SeqCst);
                if let Some(task) = hook_holder.lock().unwrap().take() {
                    task.abort();
                }
                true
            } else if path == "/api/wakeSession" {
                if let Some((label, log)) = &events {
                    log.lock().unwrap().push(format!("wake:{label}"));
                }
                if let Ok(db) = open_gxserver_database(&hook_state.paths) {
                    let repo = DomainRepository::new(&db, hook_state.metadata.server_id.as_str());
                    if let Ok(Some(row)) = repo.get_session(&pid, &sid) {
                        let mut runtime = row["runtimeSettings"]
                            .as_object()
                            .cloned()
                            .unwrap_or_default();
                        runtime.insert("agentActivity".into(), json!({ "activity": "idle" }));
                        let _ = repo.update_session(
                            json!({
                                "projectId": pid,
                                "sessionId": sid,
                                "runtimeSettings": runtime,
                            })
                            .as_object()
                            .unwrap(),
                        );
                    }
                }
                let n = hook_wakes.fetch_add(1, Ordering::SeqCst) + 1;
                let fresh = Self::spawn_host(
                    hook_state.clone(),
                    &pid,
                    &sid,
                    &format!("i-new-{n}"),
                    hook_new_taken.clone(),
                    false,
                );
                if let Some(prev) = hook_holder.lock().unwrap().replace(fresh) {
                    prev.abort();
                }
                true
            } else {
                true
            }
        });
        Self {
            project: project.to_string(),
            session: session.to_string(),
            old_taken,
            new_taken,
            sleeps,
            wakes,
            holder,
        }
    }

    fn spawn_host(
        state: Arc<AppState>,
        project: &str,
        session: &str,
        instance: &str,
        taken: Arc<StdMutex<Vec<String>>>,
        working: bool,
    ) -> tokio::task::JoinHandle<()> {
        let reference = json!(format!(
            "{}:{}:{}",
            state.metadata.server_id, project, session
        ));
        let instance = instance.to_string();
        tokio::spawn(async move {
            loop {
                let poll = json!({
                    "action": "poll",
                    "sessionRef": reference,
                    "agent": "acp:claude",
                    "pid": 1,
                    "instance": instance,
                    "version": 1,
                    "capabilities": ["state", "send"],
                    "holdMs": 300,
                });
                let Ok(answer) =
                    crate::pi_chat_channel::dispatch(&state, poll.as_object().unwrap()).await
                else {
                    break;
                };
                for command in answer["commands"].as_array().cloned().unwrap_or_default() {
                    let result = if command["kind"] == "state" {
                        json!({
                            "family": "claude",
                            "working": working,
                            "childExited": false,
                            "nativeSessionId": "x",
                        })
                    } else {
                        if command["kind"] == "send" {
                            let text = command["params"]["text"].as_str().unwrap_or_default();
                            taken.lock().unwrap().push(text.to_string());
                        }
                        json!({ "accepted": true })
                    };
                    let ack = json!({
                        "action": "ack",
                        "sessionRef": reference,
                        "id": command["id"],
                        "ok": true,
                        "result": result,
                    });
                    let _ =
                        crate::pi_chat_channel::dispatch(&state, ack.as_object().unwrap()).await;
                }
            }
        })
    }
}

impl Drop for RestartableHost {
    fn drop(&mut self) {
        login_expired::test_lifecycle::clear(&self.project, &self.session);
        if let Some(task) = self.holder.lock().unwrap().take() {
            task.abort();
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn hold_and_reconnect_sends_waiting_messages_once_in_order_across_restart() {
    let hold_at = Utc::now() - ChronoDuration::minutes(5);
    let chat = Chat::new(
        "claude",
        json!({
            "accountId": "claude:hold-1",
            "accountSlot": "1",
            "accountRecovery": login_expired_hold(hold_at),
        }),
    );
    write_registry(
        &chat.state,
        vec![saved_claude_account(
            "claude:hold-1",
            "1",
            Some(hold_at.to_rfc3339()),
            None,
        )],
        true,
    );
    let host = Host::open(&chat, None);
    let queue_stop = chat.runs_queue();

    for text in ["first", "second"] {
        let answer = chat.write(text).await;
        assert_eq!(answer["queuedReason"], "accountRecovery", "{answer}");
    }
    nothing_taken(&host).await;
    assert_eq!(chat.waiting().len(), 2);
    first_waits_for_sign_in(&chat).await;

    // Simulate a server restart in between: queued rows and the hold survive, nothing sends.
    let _ = queue_stop.send(());
    tokio::time::sleep(Duration::from_millis(1200)).await;
    chat.state.session_chat_option_cache.lock().unwrap().clear();
    crate::session_chat_queue::recover_session_chat_queue_after_restart(&chat.state.paths).unwrap();
    let _queue = chat.runs_queue();
    nothing_taken(&host).await;
    assert_eq!(chat.waiting().len(), 2);
    first_waits_for_sign_in(&chat).await;

    // Reconnect clears the hold right before waking the session.
    // A busy computer can keep the database locked for longer than a write waits. The recovery pass
    // tries again then, and so does this.
    let mut cleared = login_expired::clear_hold(&chat.state, &chat.project, &chat.session);
    for _ in 0..5 {
        if !matches!(&cleared, Err(error) if error.message.contains("database is locked")) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
        cleared = login_expired::clear_hold(&chat.state, &chat.project, &chat.session);
    }
    assert!(cleared.unwrap());
    queue::kick_session_chat_queue();
    assert!(chat.runtime("/accountRecovery").is_null());
    assert!(chat.runtime("/accountSuppressedUsageNoticeAt").is_string());

    all_taken(&host, &["first", "second"]).await;
    assert!(chat.waiting().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn recovery_pass_restarts_running_chats_together_and_frees_sleeping_chat() {
    let hold_at = Utc::now() - ChronoDuration::minutes(10);
    let chat = Chat::new(
        "claude",
        json!({
            "accountId": "claude:rec-1",
            "accountSlot": "1",
            "accountRecovery": login_expired_hold(hold_at),
        }),
    );
    // Add a second running held chat and a sleeping held chat on the same account.
    let (sid_b, sleeping_id) = {
        let db = open_gxserver_database(&chat.state.paths).unwrap();
        let repo = DomainRepository::new(&db, chat.state.metadata.server_id.as_str());
        let running_b = repo
            .create_session(
                json!({
                    "projectId": chat.project,
                    "kind": "agent",
                    "agentId": "claude",
                    "title": "Second running stuck chat",
                    "lifecycleState": "running",
                    "runtimeSettings": {
                        "agentName": "claude",
                        "agentActivity": { "activity": "idle" },
                        "nonCliMode": true,
                        "acpMode": true,
                        "acpFamily": "claude",
                        "accountId": "claude:rec-1",
                        "accountSlot": "1",
                        "accountRecovery": login_expired_hold(hold_at),
                    },
                })
                .as_object()
                .unwrap(),
                false,
            )
            .unwrap()["sessionId"]
            .as_str()
            .unwrap()
            .to_string();
        let sleeping = repo
            .create_session(
                json!({
                    "projectId": chat.project,
                    "kind": "agent",
                    "agentId": "claude",
                    "title": "Sleeping stuck chat",
                    "lifecycleState": "sleeping",
                    "runtimeSettings": {
                        "agentName": "claude",
                        "accountId": "claude:rec-1",
                        "accountSlot": "1",
                        "accountRecovery": login_expired_hold(hold_at),
                    },
                })
                .as_object()
                .unwrap(),
                false,
            )
            .unwrap()["sessionId"]
            .as_str()
            .unwrap()
            .to_string();
        (running_b, sleeping)
    };
    write_registry(
        &chat.state,
        vec![saved_claude_account(
            "claude:rec-1",
            "1",
            Some(hold_at.to_rfc3339()),
            None,
        )],
        true,
    );
    let events = Arc::new(StdMutex::new(Vec::<String>::new()));
    let host_a = RestartableHost::open_with_events(
        chat.state.clone(),
        &chat.project,
        &chat.session,
        Some(("A".to_string(), events.clone())),
    );
    let host_b = RestartableHost::open_with_events(
        chat.state.clone(),
        &chat.project,
        &sid_b,
        Some(("B".to_string(), events.clone())),
    );
    chat.until("old hosts live", |chat| {
        crate::acp::channel::live(&chat.project, &chat.session, "send").is_some()
            && crate::acp::channel::live(&chat.project, &sid_b, "send").is_some()
    })
    .await;
    let _queue = chat.runs_queue();
    for text in ["one", "two"] {
        let answer = chat.write(text).await;
        assert_eq!(answer["queuedReason"], "accountRecovery", "{answer}");
    }
    assert_eq!(
        write_for(&chat.state, &chat.project, &sid_b, "b-one").await["queuedReason"],
        "accountRecovery"
    );
    first_waits_for_sign_in(&chat).await;
    first_waits_for_sign_in_on(&chat.state, &chat.project, &sid_b).await;

    // While the account is still marked expired, the pass keeps every hold.
    recovery::collect(&chat.state, false, None).unwrap();
    assert_eq!(chat.runtime("/accountRecovery/status"), "needsAttention");
    assert_eq!(host_a.sleeps.load(Ordering::SeqCst), 0);
    assert_eq!(host_b.sleeps.load(Ordering::SeqCst), 0);
    assert!(host_a.old_taken.lock().unwrap().is_empty());
    assert!(host_b.old_taken.lock().unwrap().is_empty());

    // Sign in succeeds while a card/Settings restart is in flight: the recovery pass leaves BOTH
    // running AND sleeping chats on the account alone until that sign-in finishes.
    {
        let db = open_gxserver_database(&chat.state.paths).unwrap();
        login_expired::signed_in(&chat.state, &db, Provider::Claude, "1").unwrap();
    }
    {
        let _in_flight = crate::session_chat_account_sign_in::hold_sign_in_for_test("claude:rec-1");
        recovery::collect(&chat.state, false, None).unwrap();
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(chat.runtime("/accountRecovery/status"), "needsAttention");
        assert_eq!(
            runtime_for(
                &chat.state,
                &chat.project,
                &sid_b,
                "/accountRecovery/status"
            ),
            "needsAttention"
        );
        assert_eq!(
            runtime_for(
                &chat.state,
                &chat.project,
                &sleeping_id,
                "/accountRecovery/status",
            ),
            "needsAttention"
        );
        assert_eq!(host_a.sleeps.load(Ordering::SeqCst), 0);
        assert_eq!(host_b.sleeps.load(Ordering::SeqCst), 0);
    }

    // Once no sign-in is in flight, recovery restarts BOTH running chats together (every chat
    // sleeps before any wakes so claude-swap sees a quiescent profile), clears the sleeping chat's
    // hold, sends nothing to old processes, and delivers all waiting rows once each in order.
    recovery::collect(&chat.state, false, None).unwrap();

    chat.until("both running chats restarted and holds cleared", |chat| {
        chat.runtime("/accountRecovery").is_null()
            && runtime_for(&chat.state, &chat.project, &sid_b, "/accountRecovery").is_null()
            && host_a.sleeps.load(Ordering::SeqCst) == 1
            && host_b.sleeps.load(Ordering::SeqCst) == 1
            && host_a.wakes.load(Ordering::SeqCst) == 1
            && host_b.wakes.load(Ordering::SeqCst) == 1
    })
    .await;
    chat.until(
        "new hosts received all waiting messages once in order",
        |_| {
            host_a.new_taken.lock().unwrap().len() == 2
                && host_b.new_taken.lock().unwrap().len() == 1
        },
    )
    .await;
    tokio::time::sleep(Duration::from_millis(600)).await;

    let log = events.lock().unwrap().clone();
    assert_eq!(log.len(), 4, "expected 2 sleeps then 2 wakes: {log:?}");
    let last_sleep = log.iter().rposition(|e| e.starts_with("sleep:")).unwrap();
    let first_wake = log.iter().position(|e| e.starts_with("wake:")).unwrap();
    assert!(
        last_sleep < first_wake,
        "every held chat on the account must sleep before any wakes: {log:?}"
    );
    assert!(
        host_a.old_taken.lock().unwrap().is_empty(),
        "old process A must receive nothing: {:?}",
        host_a.old_taken.lock().unwrap()
    );
    assert!(
        host_b.old_taken.lock().unwrap().is_empty(),
        "old process B must receive nothing: {:?}",
        host_b.old_taken.lock().unwrap()
    );
    assert_eq!(
        *host_a.new_taken.lock().unwrap(),
        vec!["one".to_string(), "two".to_string()]
    );
    assert_eq!(*host_b.new_taken.lock().unwrap(), vec!["b-one".to_string()]);
    assert!(chat.waiting().is_empty());
    assert!(waiting_for(&chat.state, &chat.project, &sid_b).is_empty());

    assert!(runtime_for(&chat.state, &chat.project, &sleeping_id, "/accountRecovery").is_null());
}

#[tokio::test(flavor = "multi_thread")]
async fn card_sign_in_with_two_held_chats_restarts_both_and_skips_busy_chat() {
    let hold_at = Utc::now() - ChronoDuration::minutes(10);
    let chat1 = Chat::new(
        "claude",
        json!({
            "accountId": "claude:card-1",
            "accountSlot": "1",
            "accountRecovery": login_expired_hold(hold_at),
        }),
    );
    let db = open_gxserver_database(&chat1.state.paths).unwrap();
    let repo = DomainRepository::new(&db, chat1.state.metadata.server_id.as_str());
    let create_sibling = |title: &str, activity: Value| {
        repo.create_session(
            json!({
                "projectId": chat1.project,
                "kind": "agent",
                "agentId": "claude",
                "title": title,
                "lifecycleState": "running",
                "runtimeSettings": {
                    "agentName": "claude",
                    "agentActivity": activity,
                    "nonCliMode": true,
                    "acpMode": true,
                    "acpFamily": "claude",
                    "accountId": "claude:card-1",
                    "accountSlot": "1",
                    "accountRecovery": login_expired_hold(hold_at),
                },
            })
            .as_object()
            .unwrap(),
            false,
        )
        .unwrap()["sessionId"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let now_iso = Utc::now().to_rfc3339();
    // Second held chat finished its turn with only background work (`backgroundOnlySince`): a
    // sign-in still restarts it, unlike `sid3` which is genuinely mid-turn (`workingSource: explicit`).
    let sid2 = create_sibling(
        "Second held chat with background work",
        json!({
            "activity": "working",
            "workingSource": "explicit",
            "backgroundOnlySince": now_iso,
            "lastChangedAt": now_iso,
        }),
    );
    let sid3 = create_sibling(
        "Third held busy chat",
        json!({
            "activity": "working",
            "workingSource": "explicit",
            "lastChangedAt": now_iso,
        }),
    );
    drop(db);

    let account = saved_claude_account("claude:card-1", "1", None, Some(Utc::now().to_rfc3339()));
    write_registry(&chat1.state, vec![account.clone()], true);

    let host1 = RestartableHost::open(chat1.state.clone(), &chat1.project, &chat1.session);
    let host2 = RestartableHost::open(chat1.state.clone(), &chat1.project, &sid2);
    let host3 = RestartableHost::open_busy(chat1.state.clone(), &chat1.project, &sid3);
    chat1
        .until("hosts live", |_| {
            crate::acp::channel::live(&chat1.project, &chat1.session, "send").is_some()
                && crate::acp::channel::live(&chat1.project, &sid2, "send").is_some()
                && crate::acp::channel::live(&chat1.project, &sid3, "send").is_some()
        })
        .await;
    let _queue = chat1.runs_queue();

    assert_eq!(chat1.write("c1-a").await["queuedReason"], "accountRecovery");
    assert_eq!(chat1.write("c1-b").await["queuedReason"], "accountRecovery");
    assert_eq!(
        write_for(&chat1.state, &chat1.project, &sid2, "c2-a").await["queuedReason"],
        "accountRecovery"
    );
    first_waits_for_sign_in(&chat1).await;
    first_waits_for_sign_in_on(&chat1.state, &chat1.project, &sid2).await;

    crate::session_chat_account_sign_in::restart_for_test(
        &chat1.state,
        Some((chat1.project.clone(), chat1.session.clone())),
        &account,
    )
    .await;

    chat1
        .until("both idle chats delivered once in order", |_| {
            host1.new_taken.lock().unwrap().len() == 2 && host2.new_taken.lock().unwrap().len() == 1
        })
        .await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(host1.sleeps.load(Ordering::SeqCst), 1);
    assert_eq!(host2.sleeps.load(Ordering::SeqCst), 1);
    assert_eq!(
        host3.sleeps.load(Ordering::SeqCst),
        0,
        "busy chat must not be put to sleep mid-turn"
    );
    assert!(host1.old_taken.lock().unwrap().is_empty());
    assert!(host2.old_taken.lock().unwrap().is_empty());
    assert_eq!(
        *host1.new_taken.lock().unwrap(),
        vec!["c1-a".to_string(), "c1-b".to_string()]
    );
    assert_eq!(*host2.new_taken.lock().unwrap(), vec!["c2-a".to_string()]);
    assert!(chat1.runtime("/accountRecovery").is_null());
    assert!(runtime_for(&chat1.state, &chat1.project, &sid2, "/accountRecovery").is_null());
    assert_eq!(
        runtime_for(
            &chat1.state,
            &chat1.project,
            &sid3,
            "/accountRecovery/status"
        ),
        "needsAttention"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn dead_login_or_older_confirmation_keeps_the_hold() {
    let hold_at = Utc::now() - ChronoDuration::minutes(5);
    let older = (hold_at - ChronoDuration::minutes(10)).to_rfc3339();
    let newer = (hold_at + ChronoDuration::minutes(1)).to_rfc3339();

    // Confirmed BEFORE the hold: login is not proven since the hold.
    let chat = Chat::new(
        "claude",
        json!({
            "accountId": "claude:dead-1",
            "accountSlot": "1",
            "accountRecovery": login_expired_hold(hold_at),
        }),
    );
    write_registry(
        &chat.state,
        vec![saved_claude_account(
            "claude:dead-1",
            "1",
            None,
            Some(older.clone()),
        )],
        true,
    );
    recovery::collect(&chat.state, false, None).unwrap();
    assert_eq!(chat.runtime("/accountRecovery/status"), "needsAttention");

    // Still marked login_expired_at AFTER its last confirmation: hold stays.
    write_registry(
        &chat.state,
        vec![saved_claude_account(
            "claude:dead-1",
            "1",
            Some(newer.clone()),
            Some(older),
        )],
        true,
    );
    recovery::collect(&chat.state, false, None).unwrap();
    assert_eq!(chat.runtime("/accountRecovery/status"), "needsAttention");

    // Disabled account must not be freed by a confirmation timestamp.
    let mut disabled = saved_claude_account("claude:dead-1", "1", None, Some(newer));
    disabled.disabled = Some(DisabledAccount {
        reason: "Disabled".into(),
        at: hold_at.to_rfc3339(),
        was_eligible: Some(true),
    });
    write_registry(&chat.state, vec![disabled], true);
    recovery::collect(&chat.state, false, None).unwrap();
    assert_eq!(chat.runtime("/accountRecovery/status"), "needsAttention");
}

#[tokio::test(flavor = "multi_thread")]
async fn own_login_stuck_hold_is_freed_only_when_claude_signed_in_since_hold() {
    let _lock = own_login_test_lock().lock().await;
    let hold_at = Utc::now() - ChronoDuration::minutes(5);
    let chat = Chat::new(
        "claude",
        json!({
            "accountRecovery": login_expired_hold(hold_at),
        }),
    );
    // No saved accounts and Continue automatically turned off: stuck holds must still be freed.
    write_registry(&chat.state, vec![], false);
    let host = RestartableHost::open(chat.state.clone(), &chat.project, &chat.session);
    chat.until("old host live", |chat| {
        crate::acp::channel::live(&chat.project, &chat.session, "send").is_some()
    })
    .await;
    let _queue = chat.runs_queue();
    let answer = chat.write("after own login").await;
    assert_eq!(answer["queuedReason"], "accountRecovery", "{answer}");
    first_waits_for_sign_in(&chat).await;

    // Signed out: hold stays.
    crate::session_chat_own_login::set_claude_signed_in_for_test(None);
    recovery::collect(&chat.state, false, None).unwrap();
    assert_eq!(chat.runtime("/accountRecovery/status"), "needsAttention");

    // Signed in before the hold: hold stays.
    crate::session_chat_own_login::set_claude_signed_in_for_test(Some(
        (hold_at - ChronoDuration::seconds(30)).timestamp_millis(),
    ));
    recovery::collect(&chat.state, false, None).unwrap();
    assert_eq!(chat.runtime("/accountRecovery/status"), "needsAttention");
    assert!(host.old_taken.lock().unwrap().is_empty());

    // Signed in after the hold: running chat restarts, old process gets nothing, new process gets message once.
    crate::session_chat_own_login::set_claude_signed_in_for_test(Some(
        (hold_at + ChronoDuration::seconds(30)).timestamp_millis(),
    ));
    recovery::collect(&chat.state, false, None).unwrap();
    chat.until("own-login chat restarted and delivered", |chat| {
        chat.runtime("/accountRecovery").is_null() && host.new_taken.lock().unwrap().len() == 1
    })
    .await;
    assert!(host.old_taken.lock().unwrap().is_empty());
    assert_eq!(
        *host.new_taken.lock().unwrap(),
        vec!["after own login".to_string()]
    );

    crate::session_chat_own_login::set_claude_signed_in_for_test(None);
}

#[tokio::test(flavor = "multi_thread")]
async fn other_triggers_stop_active_switch_and_removed_account_are_not_cleared() {
    let _lock = own_login_test_lock().lock().await;
    let hold_at = Utc::now() - ChronoDuration::minutes(5);
    let newer = (hold_at + ChronoDuration::minutes(1)).to_rfc3339();
    crate::session_chat_own_login::set_claude_signed_in_for_test(Some(
        (hold_at + ChronoDuration::minutes(1)).timestamp_millis(),
    ));

    // Other triggers: usageLimit, accountDisabled, nightCover.
    for trigger in ["usageLimit", "accountDisabled", "nightCover"] {
        let chat = Chat::new(
            "claude",
            json!({
                "accountId": "claude:other-1",
                "accountRecovery": {
                    "status": "needsAttention",
                    "trigger": trigger,
                    "updatedAt": hold_at.to_rfc3339(),
                },
            }),
        );
        write_registry(
            &chat.state,
            vec![saved_claude_account(
                "claude:other-1",
                "1",
                None,
                Some(newer.clone()),
            )],
            true,
        );
        assert!(
            !login_expired::clear_hold(&chat.state, &chat.project, &chat.session).unwrap(),
            "{trigger}"
        );
        recovery::collect(&chat.state, false, None).unwrap();
        assert_eq!(
            chat.runtime("/accountRecovery/trigger"),
            trigger,
            "{trigger}"
        );
    }

    // Stop wins (`accountRecoverySuppressed: true`).
    let stopped = Chat::new(
        "claude",
        json!({
            "accountId": "claude:other-1",
            "accountRecoverySuppressed": true,
            "accountRecovery": login_expired_hold(hold_at),
        }),
    );
    write_registry(
        &stopped.state,
        vec![saved_claude_account(
            "claude:other-1",
            "1",
            None,
            Some(newer.clone()),
        )],
        true,
    );
    assert!(
        !login_expired::clear_hold(&stopped.state, &stopped.project, &stopped.session).unwrap()
    );
    recovery::collect(&stopped.state, false, None).unwrap();
    assert_eq!(stopped.runtime("/accountRecovery/status"), "needsAttention");

    // Active account switch must not be cleared.
    let switching = Chat::new(
        "claude",
        json!({
            "accountId": "claude:other-1",
            "accountSwitch": { "phase": "switching" },
            "accountRecovery": login_expired_hold(hold_at),
        }),
    );
    write_registry(
        &switching.state,
        vec![saved_claude_account(
            "claude:other-1",
            "1",
            None,
            Some(newer.clone()),
        )],
        true,
    );
    assert!(
        !login_expired::clear_hold(&switching.state, &switching.project, &switching.session)
            .unwrap()
    );
    recovery::collect(&switching.state, false, None).unwrap();
    assert_eq!(
        switching.runtime("/accountRecovery/status"),
        "needsAttention"
    );

    // Removed saved account must NOT fall back to the computer's own login.
    let removed = Chat::new(
        "claude",
        json!({
            "accountId": "claude:removed",
            "accountRecovery": login_expired_hold(hold_at),
        }),
    );
    write_registry(&removed.state, vec![], true);
    recovery::collect(&removed.state, false, None).unwrap();
    assert_eq!(removed.runtime("/accountRecovery/status"), "needsAttention");

    crate::session_chat_own_login::set_claude_signed_in_for_test(None);
}

#[tokio::test(flavor = "multi_thread")]
async fn unbound_default_claude_chat_gets_own_login_card_and_never_marks_saved_account() {
    use crate::session_chat_notice::{
        SessionChatTerminalNotice, SessionChatTerminalNoticeSeverity,
        SessionChatTerminalNoticeSource, SESSION_CHAT_NOTICE_ACTION_RECONNECT,
        SESSION_CHAT_NOTICE_LOGIN_EXPIRED,
    };

    let _lock = own_login_test_lock().lock().await;
    crate::session_chat_own_login::set_claude_signed_in_for_test(None);
    let chat = Chat::new("claude", json!({}));
    let home = chat.state.paths.home_dir.clone();
    std::fs::write(
        home.join(".claude.json"),
        r#"{"oauthAccount":{"emailAddress":"user-1@example.com","organizationUuid":"org-1"}}"#,
    )
    .unwrap();
    let default_transcript = home.join(".claude/projects/demo/own-login.jsonl");
    std::fs::create_dir_all(default_transcript.parent().unwrap()).unwrap();
    let expired_row = json!({
        "type": "assistant",
        "timestamp": Utc::now().to_rfc3339(),
        "isApiErrorMessage": true,
        "error": "authentication_failed",
        "message": {
            "model": "<synthetic>",
            "role": "assistant",
            "content": [{"type": "text", "text": "Login expired · Please run /login"}],
        }
    });
    std::fs::write(&default_transcript, format!("{expired_row}\n")).unwrap();
    chat.set(
        "agentSessionPath",
        json!(default_transcript.to_string_lossy()),
    );
    write_registry(
        &chat.state,
        vec![saved_claude_account("claude:unbound-1", "1", None, None)],
        true,
    );

    let db = open_gxserver_database(&chat.state.paths).unwrap();
    let repo = DomainRepository::new(&db, chat.state.metadata.server_id.as_str());
    let registry = store::read(&db).unwrap();
    let stored = chat.stored();

    // Usage display still associates with account 1; execution identity treats ~/.claude as own login.
    assert_eq!(
        crate::accounts::session_identity::display_account_id(
            &registry,
            Provider::Claude,
            &stored,
            &home,
        ),
        Some("claude:unbound-1")
    );
    assert_eq!(
        crate::accounts::session_identity::running_account_id(
            &registry,
            Provider::Claude,
            &stored,
            &home,
        ),
        None
    );

    // Enriching a loginExpired notice on this chat produces the own-login Sign in card.
    let mut notice = SessionChatTerminalNotice::new(
        SESSION_CHAT_NOTICE_LOGIN_EXPIRED,
        SessionChatTerminalNoticeSeverity::Error,
        SessionChatTerminalNoticeSource::Watchdog,
        "Claude Code is signed out",
    )
    .with_input_blocking(false);
    crate::session_chat_account_sign_in::enrich_notice_in(
        &repo,
        &home,
        &chat.project,
        &chat.session,
        &mut notice,
    );
    assert!(notice.sign_in.is_some(), "{notice:?}");
    assert_eq!(
        notice.actions.first().map(|action| action.id.as_str()),
        Some(crate::session_chat_agent_sign_in::ACTION_SIGN_IN)
    );

    // Caching the notice and running recovery must neither mark account 1 nor set an account hold.
    chat.state.session_chat_option_cache.lock().unwrap().insert(
        crate::server::session_observer_key(&chat.project, &chat.session),
        crate::session_chat_options::SessionChatOptionCacheEntry {
            fetched_at: std::time::Instant::now(),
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
    drop(db);
    recovery::collect(&chat.state, false, None).unwrap();
    let db = open_gxserver_database(&chat.state.paths).unwrap();
    let registry_after = store::read(&db).unwrap();
    assert!(
        registry_after.accounts[0].login_expired_at.is_none(),
        "saved account 1 must not be marked expired by an own-login chat"
    );
    assert!(
        chat.runtime("/accountRecovery").is_null(),
        "own-login chat must not get a saved-account hold"
    );

    // By contrast, a chat bound to accountId "claude:unbound-1" gets account 1's Reconnect card.
    chat.set("accountId", json!("claude:unbound-1"));
    let repo = DomainRepository::new(&db, chat.state.metadata.server_id.as_str());
    let mut bound_notice = SessionChatTerminalNotice::new(
        SESSION_CHAT_NOTICE_LOGIN_EXPIRED,
        SessionChatTerminalNoticeSeverity::Error,
        SessionChatTerminalNoticeSource::Watchdog,
        "Claude Code is signed out",
    )
    .with_input_blocking(false);
    crate::session_chat_account_sign_in::enrich_notice_in(
        &repo,
        &home,
        &chat.project,
        &chat.session,
        &mut bound_notice,
    );
    assert!(bound_notice.sign_in.is_none(), "{bound_notice:?}");
    assert_eq!(
        bound_notice
            .actions
            .first()
            .map(|action| action.id.as_str()),
        Some(SESSION_CHAT_NOTICE_ACTION_RECONNECT)
    );
}

/// What each kind of caller reads on the sign-in card of a chat on a saved account: a Collab guest
/// no account and no computer; the user's agents and connected computers the card as it is.
#[tokio::test(flavor = "multi_thread")]
async fn only_a_guest_reads_a_sign_in_card_without_its_account() {
    use crate::security::{Principal, SessionRole};
    use crate::session_chat_notice::{
        SessionChatTerminalNotice, SessionChatTerminalNoticeSeverity,
        SessionChatTerminalNoticeSource, SESSION_CHAT_NOTICE_LOGIN_EXPIRED,
    };
    let chat = Chat::new("claude", json!({}));
    let card = || {
        let mut notice = SessionChatTerminalNotice::new(
            SESSION_CHAT_NOTICE_LOGIN_EXPIRED,
            SessionChatTerminalNoticeSeverity::Error,
            SessionChatTerminalNoticeSource::Watchdog,
            "Work is signed out",
        )
        .with_input_blocking(false);
        notice.detail = Some("Login for account 3 (work@example.com) on studio expired.".into());
        notice.details = Some("work@example.com: login expired".into());
        notice
    };
    let read = |caller: Principal| {
        // A fresh reading each time, so none is taken from the made-up screen.
        chat.state.session_chat_option_cache.lock().unwrap().insert(
            crate::server::session_observer_key(&chat.project, &chat.session),
            crate::session_chat_options::SessionChatOptionCacheEntry {
                fetched_at: std::time::Instant::now(),
                projected_compacting: None,
                projected_fleet: None,
                projected_monitor: None,
                projected_screen_approval: None,
                unpublished_screen_approval: None,
                model_grace_started: None,
                retired_notice: None,
                value: crate::session_chat_options::SessionChatTerminalDetection {
                    notice: Some(card()),
                    captured: true,
                    attempted: true,
                    ..Default::default()
                },
            },
        );
        let body = json!({ "params": {
            "projectId": chat.project, "sessionId": chat.session,
        } });
        let state = chat.state.clone();
        async move {
            let routed = crate::server::route_http::chat_answer_for_test(
                &state,
                caller,
                "/api/readSessionChat",
                body,
            )
            .await;
            let bytes = axum::body::to_bytes(routed.response.into_body(), usize::MAX)
                .await
                .unwrap();
            let answer: Value = serde_json::from_slice(&bytes).unwrap();
            let notice = answer["result"]["terminalNotice"].clone();
            assert!(notice.is_object(), "{answer}");
            notice
        }
    };

    let guest = read(Principal::Guest {
        share_id: "share".into(),
    })
    .await;
    assert_eq!(guest["title"], "The agent is signed out");
    assert_eq!(
        guest["detail"],
        "The owner of this chat has to sign in again."
    );
    let text = guest.to_string();
    for secret in ["Work", "@", "account 3", "studio"] {
        assert!(!text.contains(secret), "{secret} in {text}");
    }

    for caller in [
        Principal::Session {
            project_id: chat.project.clone(),
            session_id: chat.session.clone(),
            role: SessionRole::Coordinator,
        },
        Principal::Peer {
            server_id: "S5x".into(),
            name: "Laptop".into(),
            user_acted: None,
        },
    ] {
        let kind = caller.kind();
        let notice = read(caller).await;
        assert_eq!(notice["title"], "Work is signed out", "{kind}");
        assert_eq!(
            notice["detail"], "Login for account 3 (work@example.com) on studio expired.",
            "{kind}"
        );
        assert_eq!(
            notice["details"], "work@example.com: login expired",
            "{kind}"
        );
    }
}

/// A stand-in Native host on the computer's own login. It takes every message, signed in or not.
struct OwnLoginHost {
    /// The sign-in error it reports with its state, `None` once the sign-in works.
    signed_out: Arc<StdMutex<Option<String>>>,
    /// While set, questions about its state get no answer.
    silent: Arc<AtomicBool>,
    asked: Arc<AtomicUsize>,
    taken: Arc<StdMutex<Vec<String>>>,
    task: tokio::task::JoinHandle<()>,
}

impl OwnLoginHost {
    /// One that is signed out and connected, as right after a gxserver restart: nothing about the
    /// chat is cached yet.
    async fn open(chat: &Chat, silent: bool) -> Self {
        let signed_out = Arc::new(StdMutex::new(Some(
            "Login expired · Please run /login".to_string(),
        )));
        let silent = Arc::new(AtomicBool::new(silent));
        let asked = Arc::new(AtomicUsize::new(0));
        let taken = Arc::new(StdMutex::new(Vec::<String>::new()));
        let (error, quiet, questions, log) = (
            signed_out.clone(),
            silent.clone(),
            asked.clone(),
            taken.clone(),
        );
        let state = chat.state.clone();
        let reference = json!(format!(
            "{}:{}:{}",
            state.metadata.server_id, chat.project, chat.session
        ));
        let task = tokio::spawn(async move {
            loop {
                let poll = json!({
                    "action": "poll",
                    "sessionRef": reference,
                    "agent": "acp:claude",
                    "pid": 1,
                    "instance": "i1",
                    "version": 1,
                    "capabilities": ["state", "send"],
                    "holdMs": 300,
                });
                let answer = crate::pi_chat_channel::dispatch(&state, poll.as_object().unwrap())
                    .await
                    .unwrap();
                for command in answer["commands"].as_array().cloned().unwrap_or_default() {
                    let result = if command["kind"] == "state" {
                        questions.fetch_add(1, Ordering::SeqCst);
                        if quiet.load(Ordering::SeqCst) {
                            continue;
                        }
                        json!({
                            "family": "claude",
                            "working": false,
                            "childExited": false,
                            "nativeSessionId": "x",
                            "authError": error.lock().unwrap().clone(),
                        })
                    } else {
                        if command["kind"] == "send" {
                            let text = command["params"]["text"].as_str().unwrap_or_default();
                            log.lock().unwrap().push(text.to_string());
                        }
                        json!({ "accepted": true })
                    };
                    let ack = json!({
                        "action": "ack",
                        "sessionRef": reference,
                        "id": command["id"],
                        "ok": true,
                        "result": result,
                    });
                    let _ =
                        crate::pi_chat_channel::dispatch(&state, ack.as_object().unwrap()).await;
                }
            }
        });
        chat.until("acp host channel live", |chat| {
            crate::acp::channel::live(&chat.project, &chat.session, "send").is_some()
        })
        .await;
        chat.state.session_chat_option_cache.lock().unwrap().clear();
        Self {
            signed_out,
            silent,
            asked,
            taken,
            task,
        }
    }

    fn taken(&self) -> Vec<String> {
        self.taken.lock().unwrap().clone()
    }

    /// Once the sign-in works, both waiting messages go out once each, in order.
    async fn signs_in_and_takes_both(&self, chat: &Chat) {
        *self.signed_out.lock().unwrap() = None;
        crate::session_chat_options::forget_session_chat_options(
            &chat.state,
            &chat.project,
            &chat.session,
        );
        queue::kick_session_chat_queue();
        chat.until("both waiting rows delivered once in order", |_| {
            self.taken().len() == 2
        })
        .await;
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert_eq!(self.taken(), ["after restart 1", "after restart 2"]);
        assert!(chat.waiting().is_empty());
    }
}

impl Drop for OwnLoginHost {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// Two waiting startup sends, as they survive in SQLite across a gxserver restart.
fn two_wait_since_before_the_restart(chat: &Chat) {
    let db = open_gxserver_database(&chat.state.paths).unwrap();
    for text in ["after restart 1", "after restart 2"] {
        crate::session_chat_queue::enqueue_session_chat_prompt(
            &db,
            &chat.project,
            &chat.session,
            text,
            true,
        )
        .unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn native_own_login_chat_with_auth_error_holds_waiting_messages_after_restart() {
    let _lock = own_login_test_lock().lock().await;
    crate::session_chat_own_login::set_claude_signed_in_for_test(None);
    let chat = Chat::new("claude", json!({}));
    write_registry(&chat.state, vec![], true);
    let host = OwnLoginHost::open(&chat, false).await;
    two_wait_since_before_the_restart(&chat);

    let _queue = chat.runs_queue();
    first_waits_for_sign_in(&chat).await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(
        host.taken().is_empty(),
        "must not send waiting rows into a signed-out ACP host after restart: {:?}",
        host.taken()
    );
    assert_eq!(chat.waiting().len(), 2);
    let cached = crate::session_chat_options::cached_session_chat_terminal_notice(
        &chat.state,
        &chat.project,
        &chat.session,
    )
    .expect("option cache should be populated with own-login sign-in card");
    assert!(cached.sign_in.is_some(), "{cached:?}");

    host.signs_in_and_takes_both(&chat).await;
}

/// A host that reconnects gets its cached reading dropped at any moment, also right after the send
/// path had it read.
#[tokio::test(flavor = "multi_thread")]
async fn a_reading_dropped_on_reconnect_lets_no_message_into_a_signed_out_agent() {
    let _lock = own_login_test_lock().lock().await;
    crate::session_chat_own_login::set_claude_signed_in_for_test(None);
    let chat = Chat::new("claude", json!({}));
    write_registry(&chat.state, vec![], true);
    let host = OwnLoginHost::open(&chat, false).await;

    // Forces the bad moment: every reading is gone as soon as it is stored.
    let dropping = Arc::new(AtomicBool::new(true));
    let dropped = Arc::new(AtomicUsize::new(0));
    let dropper = std::thread::spawn({
        let (dropping, dropped) = (dropping.clone(), dropped.clone());
        let cache = chat.state.session_chat_option_cache.clone();
        let key = crate::server::session_observer_key(&chat.project, &chat.session);
        let end = std::time::Instant::now() + Duration::from_secs(60);
        move || {
            while dropping.load(Ordering::SeqCst) && std::time::Instant::now() < end {
                if cache.lock().unwrap().remove(&key).is_some() {
                    dropped.fetch_add(1, Ordering::SeqCst);
                }
                std::thread::yield_now();
            }
        }
    });
    two_wait_since_before_the_restart(&chat);
    let _queue = chat.runs_queue();
    chat.until("four readings stored and dropped", |_| {
        dropped.load(Ordering::SeqCst) >= 4 || !host.taken().is_empty()
    })
    .await;
    dropping.store(false, Ordering::SeqCst);
    dropper.join().unwrap();
    assert!(host.taken().is_empty(), "{:?}", host.taken());

    first_waits_for_sign_in(&chat).await;
    assert_eq!(chat.waiting().len(), 2);
    host.signs_in_and_takes_both(&chat).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_native_host_that_gives_no_answer_gets_no_message_until_it_does() {
    let _lock = own_login_test_lock().lock().await;
    crate::session_chat_own_login::set_claude_signed_in_for_test(None);
    let chat = Chat::new("claude", json!({}));
    write_registry(&chat.state, vec![], true);
    let host = OwnLoginHost::open(&chat, true).await;
    two_wait_since_before_the_restart(&chat);

    // The first may be the look a reconnect takes at the host; the send path asks the others.
    let _queue = chat.runs_queue();
    // Each can take 3 seconds or more until it is given up on, so each has its own time limit.
    for question in 1..=3 {
        chat.until("another question without an answer", |_| {
            host.asked.load(Ordering::SeqCst) >= question || !host.taken().is_empty()
        })
        .await;
    }
    assert!(host.taken().is_empty(), "{:?}", host.taken());
    assert_eq!(chat.waiting().len(), 2);

    // It answers again, and says it is signed out.
    host.silent.store(false, Ordering::SeqCst);
    first_waits_for_sign_in(&chat).await;
    assert!(host.taken().is_empty(), "{:?}", host.taken());
    host.signs_in_and_takes_both(&chat).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn unbound_default_claude_chat_moves_to_another_ready_account_without_marking_saved_account()
{
    use crate::session_chat_notice::{
        SessionChatTerminalNotice, SessionChatTerminalNoticeSeverity,
        SessionChatTerminalNoticeSource, SESSION_CHAT_NOTICE_LOGIN_EXPIRED,
    };

    let _lock = own_login_test_lock().lock().await;
    crate::session_chat_own_login::set_claude_signed_in_for_test(None);
    let chat = Chat::new("claude", json!({}));
    let home = chat.state.paths.home_dir.clone();
    std::fs::write(
        home.join(".claude.json"),
        r#"{"oauthAccount":{"emailAddress":"user-1@example.com","organizationUuid":"org-1"}}"#,
    )
    .unwrap();
    let default_transcript = home.join(".claude/projects/demo/own-login-move.jsonl");
    std::fs::create_dir_all(default_transcript.parent().unwrap()).unwrap();
    let expired_row = json!({
        "type": "assistant",
        "timestamp": Utc::now().to_rfc3339(),
        "isApiErrorMessage": true,
        "error": "authentication_failed",
        "message": {
            "model": "<synthetic>",
            "role": "assistant",
            "content": [{"type": "text", "text": "Login expired · Please run /login"}],
        }
    });
    std::fs::write(&default_transcript, format!("{expired_row}\n")).unwrap();
    chat.set(
        "agentSessionPath",
        json!(default_transcript.to_string_lossy()),
    );
    let now = Utc::now().to_rfc3339();
    let ready_row = |selector: &str| DiscoveredAccount {
        provider: Provider::Claude,
        selector: selector.to_string(),
        identity: format!("user-{selector}@example.com:org-{selector}"),
        name: format!("Account {selector}"),
        email: format!("user-{selector}@example.com"),
        status: "ready".to_string(),
        shared_history: true,
        usage: vec![UsageWindow {
            id: "fiveHour".to_string(),
            label: "5h".to_string(),
            used_percent: 10.0,
            limit_window_seconds: Some(5 * 3600),
            resets_at: Some((Utc::now() + ChronoDuration::hours(3)).to_rfc3339()),
            model: None,
        }],
        reset_credits: None,
        reset_credit_details: None,
        reset_credits_error: None,
        usage_updated_at: Some(now.clone()),
        usage_error: None,
        usage_stale: false,
        plan: None,
        login_ends_at: None,
        long_token: false,
    };
    let row1 = ready_row("1");
    let row2 = ready_row("2");
    let id1 = crate::accounts::endpoint::account_id(&row1);
    let id2 = crate::accounts::endpoint::account_id(&row2);
    write_registry(
        &chat.state,
        vec![
            saved_claude_account(&id1, "1", None, None),
            saved_claude_account(&id2, "2", None, None),
        ],
        true,
    );

    let notice = SessionChatTerminalNotice::new(
        SESSION_CHAT_NOTICE_LOGIN_EXPIRED,
        SessionChatTerminalNoticeSeverity::Error,
        SessionChatTerminalNoticeSource::Watchdog,
        "Claude Code is signed out",
    )
    .with_input_blocking(false);
    chat.state.session_chat_option_cache.lock().unwrap().insert(
        crate::server::session_observer_key(&chat.project, &chat.session),
        crate::session_chat_options::SessionChatOptionCacheEntry {
            fetched_at: std::time::Instant::now(),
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

    let snapshot_with_two = Snapshot {
        accounts: vec![row1.clone(), row2],
        ..Default::default()
    };
    let snapshot_only_one = Snapshot {
        accounts: vec![row1],
        ..Default::default()
    };

    let db = open_gxserver_database(&chat.state.paths).unwrap();
    let repo = DomainRepository::new(&db, chat.state.metadata.server_id.as_str());
    let project = repo.get_project(&chat.project).unwrap().unwrap();
    let registry = store::read(&db).unwrap();
    let stored = chat.stored();

    // With only account 1 (same identity as ~/.claude), no replacement is picked so the chat stays
    // on its own-login Sign in card and never marks account 1.
    assert_eq!(
        login_expired::own_login_replacement(
            &db,
            &project,
            &registry,
            &snapshot_only_one,
            Provider::Claude,
            &stored,
            &home,
        ),
        None
    );
    assert!(!login_expired::recover(
        &chat.state,
        &db,
        &repo,
        &snapshot_only_one,
        &project,
        &stored,
        Provider::Claude,
    )
    .unwrap());

    // Before the first own-login status read finishes (e.g. right after restart), recovery waits
    // instead of moving a chat whose own login may already work again.
    crate::session_chat_own_login::set_claude_unknown_for_test();
    assert!(
        !login_expired::recover(
            &chat.state,
            &db,
            &repo,
            &snapshot_with_two,
            &project,
            &stored,
            Provider::Claude,
        )
        .unwrap(),
        "must wait for the first own-login status reading before moving the chat"
    );

    // Once own-login reads signed out and account 2 is ready, replacement picks account 2
    // (skipping account 1), recover owns the chat to move it, and saved account 1 stays unmarked.
    crate::session_chat_own_login::set_claude_signed_in_for_test(None);
    assert_eq!(
        login_expired::own_login_replacement(
            &db,
            &project,
            &registry,
            &snapshot_with_two,
            Provider::Claude,
            &stored,
            &home,
        ),
        Some(id2)
    );
    let owned = login_expired::recover(
        &chat.state,
        &db,
        &repo,
        &snapshot_with_two,
        &project,
        &stored,
        Provider::Claude,
    )
    .unwrap();
    assert!(
        owned,
        "unbound chat with another ready automatic account must be handled by recovery"
    );
    let registry_after = store::read(&db).unwrap();
    assert!(
        registry_after.accounts[0].login_expired_at.is_none(),
        "saved account 1 must stay unmarked when ~/.claude expires and the chat moves to account 2"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn codex_own_login_old_hold_shows_sign_in_card_after_restart_and_frees_on_sign_in() {
    use crate::session_chat_notice::{
        SessionChatTerminalNotice, SessionChatTerminalNoticeSeverity,
        SessionChatTerminalNoticeSource, SESSION_CHAT_NOTICE_LOGIN_EXPIRED,
    };

    let _lock = own_login_test_lock().lock().await;
    crate::session_chat_own_login::set_codex_signed_in_for_test(None);
    let hold_at = Utc::now() - ChronoDuration::minutes(5);
    let chat = Chat::new(
        "codex",
        json!({
            "accountRecovery": login_expired_hold(hold_at),
        }),
    );
    // Write a real Codex rollout so `codex_lookup::from_saved_path` resolves it cleanly and
    // `session_has_running_background_work` sees an idle Codex history with no open background job.
    let codex_session_id = chat
        .runtime("/agentSessionId")
        .as_str()
        .unwrap()
        .to_string();
    let rollout_path = chat
        .state
        .paths
        .home_dir
        .join(".codex/sessions/2026/12/29")
        .join(format!(
            "rollout-2026-12-29T10-00-00-{codex_session_id}.jsonl"
        ));
    std::fs::create_dir_all(rollout_path.parent().unwrap()).unwrap();
    let meta = json!({
        "type": "session_meta",
        "timestamp": hold_at.to_rfc3339(),
        "payload": { "id": codex_session_id },
    });
    std::fs::write(&rollout_path, format!("{meta}\n")).unwrap();
    chat.set("agentSessionPath", json!(rollout_path.to_string_lossy()));
    write_registry(&chat.state, vec![], false);

    // After a restart, a Codex own-login chat with an old hold shows the own-login Sign in card.
    let db = open_gxserver_database(&chat.state.paths).unwrap();
    let repo = DomainRepository::new(&db, chat.state.metadata.server_id.as_str());
    let mut notice = SessionChatTerminalNotice::new(
        SESSION_CHAT_NOTICE_LOGIN_EXPIRED,
        SessionChatTerminalNoticeSeverity::Error,
        SessionChatTerminalNoticeSource::Watchdog,
        "Codex is signed out",
    )
    .with_input_blocking(false);
    crate::session_chat_account_sign_in::enrich_notice_in(
        &repo,
        &chat.state.paths.home_dir,
        &chat.project,
        &chat.session,
        &mut notice,
    );
    assert!(notice.sign_in.is_some(), "{notice:?}");
    assert_eq!(
        notice.actions.first().map(|action| action.id.as_str()),
        Some(crate::session_chat_agent_sign_in::ACTION_SIGN_IN)
    );
    drop(db);

    // Once Codex on the computer's own login is proven signed in since the hold, recovery frees it.
    let host = RestartableHost::open(chat.state.clone(), &chat.project, &chat.session);
    chat.until("codex host live", |chat| {
        crate::acp::channel::live(&chat.project, &chat.session, "send").is_some()
    })
    .await;
    crate::session_chat_own_login::set_codex_signed_in_for_test(Some(
        (hold_at + ChronoDuration::seconds(30)).timestamp_millis(),
    ));
    recovery::collect(&chat.state, false, None).unwrap();
    chat.until("codex own-login old hold freed", |chat| {
        chat.runtime("/accountRecovery").is_null() && host.sleeps.load(Ordering::SeqCst) == 1
    })
    .await;
    crate::session_chat_own_login::set_codex_signed_in_for_test(None);
}
