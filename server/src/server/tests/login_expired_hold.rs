//! A chat whose Claude or Codex sign-in expired holds waiting messages with "Sign in to send
//! this.", frees the hold once a working sign-in lands (via Reconnect or the recovery pass), and
//! delivers waiting messages once each in order across restarts.
use super::limit_carry_on::{Chat, Host};
use super::limit_hold::{all_taken, nothing_taken};
use super::*;
use crate::accounts::{login_expired, model::*, recovery, store};
use crate::session_chat_queue_runtime as queue;
use chrono::{Duration as ChronoDuration, Utc};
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

async fn first_waits_for_sign_in(chat: &Chat) {
    chat.until("waiting row shows Sign in to send this.", |chat| {
        chat.waiting().first().is_some_and(|row| {
            row.wait_label.as_deref() == Some("Not signed in")
                && row.wait_reason.as_deref() == Some("Sign in to send this.")
        })
    })
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn hold_and_reconnect_sends_waiting_messages_once_in_order_across_restart() {
    let hold_at = Utc::now() - ChronoDuration::minutes(5);
    let chat = Chat::new(
        "claude",
        json!({
            "accountId": "claude:1",
            "accountSlot": "1",
            "accountRecovery": login_expired_hold(hold_at),
        }),
    );
    write_registry(
        &chat.state,
        vec![saved_claude_account(
            "claude:1",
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
    assert!(login_expired::clear_hold(&chat.state, &chat.project, &chat.session).unwrap());
    queue::kick_session_chat_queue();
    assert!(chat.runtime("/accountRecovery").is_null());
    assert!(chat.runtime("/accountSuppressedUsageNoticeAt").is_string());

    all_taken(&host, &["first", "second"]).await;
    assert!(chat.waiting().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn recovery_pass_frees_stuck_login_expired_hold_when_account_works_again() {
    let hold_at = Utc::now() - ChronoDuration::minutes(10);
    let chat = Chat::new(
        "claude",
        json!({
            "accountId": "claude:1",
            "accountSlot": "1",
            "accountRecovery": login_expired_hold(hold_at),
        }),
    );
    // Add a sleeping chat on the same account with an old stuck hold too.
    let sleeping_id = {
        let db = open_gxserver_database(&chat.state.paths).unwrap();
        let repo = DomainRepository::new(&db, chat.state.metadata.server_id.as_str());
        repo.create_session(
            json!({
                "projectId": chat.project,
                "kind": "agent",
                "agentId": "claude",
                "title": "Sleeping stuck chat",
                "lifecycleState": "sleeping",
                "runtimeSettings": {
                    "agentName": "claude",
                    "accountId": "claude:1",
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
    write_registry(
        &chat.state,
        vec![saved_claude_account(
            "claude:1",
            "1",
            Some(hold_at.to_rfc3339()),
            None,
        )],
        true,
    );
    let host = Host::open(&chat, None);
    let _queue = chat.runs_queue();
    for text in ["one", "two"] {
        let answer = chat.write(text).await;
        assert_eq!(answer["queuedReason"], "accountRecovery", "{answer}");
    }
    first_waits_for_sign_in(&chat).await;

    // While the account is still marked expired, the pass keeps the hold.
    recovery::collect(&chat.state, false, None).unwrap();
    assert_eq!(chat.runtime("/accountRecovery/status"), "needsAttention");
    nothing_taken(&host).await;

    // Sign in succeeds: the recovery pass frees both the running chat and the sleeping chat.
    {
        let db = open_gxserver_database(&chat.state.paths).unwrap();
        login_expired::signed_in(&chat.state, &db, Provider::Claude, "1").unwrap();
    }
    recovery::collect(&chat.state, false, None).unwrap();
    assert!(chat.runtime("/accountRecovery").is_null());
    {
        let db = open_gxserver_database(&chat.state.paths).unwrap();
        let repo = DomainRepository::new(&db, chat.state.metadata.server_id.as_str());
        let sleeping = repo
            .get_session(&chat.project, &sleeping_id)
            .unwrap()
            .unwrap();
        assert!(sleeping["runtimeSettings"]["accountRecovery"].is_null());
    }
    all_taken(&host, &["one", "two"]).await;
    assert!(chat.waiting().is_empty());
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
            "accountId": "claude:1",
            "accountSlot": "1",
            "accountRecovery": login_expired_hold(hold_at),
        }),
    );
    write_registry(
        &chat.state,
        vec![saved_claude_account("claude:1", "1", None, Some(older))],
        true,
    );
    recovery::collect(&chat.state, false, None).unwrap();
    assert_eq!(chat.runtime("/accountRecovery/status"), "needsAttention");

    // Still marked login_expired_at even with a newer confirmation timestamp.
    write_registry(
        &chat.state,
        vec![saved_claude_account(
            "claude:1",
            "1",
            Some(hold_at.to_rfc3339()),
            Some(newer.clone()),
        )],
        true,
    );
    recovery::collect(&chat.state, false, None).unwrap();
    assert_eq!(chat.runtime("/accountRecovery/status"), "needsAttention");

    // Disabled account must not be freed by a confirmation timestamp.
    let mut disabled = saved_claude_account("claude:1", "1", None, Some(newer));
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
    let host = Host::open(&chat, None);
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
    nothing_taken(&host).await;

    // Signed in after the hold: hold clears and the message drains once.
    crate::session_chat_own_login::set_claude_signed_in_for_test(Some(
        (hold_at + ChronoDuration::seconds(30)).timestamp_millis(),
    ));
    recovery::collect(&chat.state, false, None).unwrap();
    assert!(chat.runtime("/accountRecovery").is_null());
    all_taken(&host, &["after own login"]).await;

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
                "accountId": "claude:1",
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
                "claude:1",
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
            "accountId": "claude:1",
            "accountRecoverySuppressed": true,
            "accountRecovery": login_expired_hold(hold_at),
        }),
    );
    write_registry(
        &stopped.state,
        vec![saved_claude_account(
            "claude:1",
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
            "accountId": "claude:1",
            "accountSwitch": { "phase": "switching" },
            "accountRecovery": login_expired_hold(hold_at),
        }),
    );
    write_registry(
        &switching.state,
        vec![saved_claude_account(
            "claude:1",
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
        vec![saved_claude_account("claude:1", "1", None, None)],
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
        Some("claude:1")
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

    // By contrast, a chat bound to accountId "claude:1" gets account 1's Reconnect card.
    chat.set("accountId", json!("claude:1"));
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

#[tokio::test(flavor = "multi_thread")]
async fn native_own_login_chat_with_auth_error_holds_waiting_messages_after_restart() {
    use std::sync::Mutex as StdMutex;

    let _lock = own_login_test_lock().lock().await;
    crate::session_chat_own_login::set_claude_signed_in_for_test(None);
    let chat = Chat::new("claude", json!({}));
    write_registry(&chat.state, vec![], true);

    // Stand-in ACP host whose `state` reports `authError` while `session_chat_option_cache` is
    // empty (as immediately after a gxserver restart).
    let auth_error = Arc::new(StdMutex::new(Some(
        "Login expired · Please run /login".to_string(),
    )));
    let taken = Arc::new(StdMutex::new(Vec::<String>::new()));
    let host_auth = auth_error.clone();
    let host_taken = taken.clone();
    let host_state = chat.state.clone();
    let reference = json!(format!(
        "{}:{}:{}",
        host_state.metadata.server_id, chat.project, chat.session
    ));
    let host_task = tokio::spawn(async move {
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
            let answer = crate::pi_chat_channel::dispatch(&host_state, poll.as_object().unwrap())
                .await
                .unwrap();
            for command in answer["commands"].as_array().cloned().unwrap_or_default() {
                let result = if command["kind"] == "state" {
                    let err = host_auth.lock().unwrap().clone();
                    json!({
                        "family": "claude",
                        "working": false,
                        "childExited": false,
                        "nativeSessionId": "x",
                        "authError": err,
                    })
                } else {
                    if command["kind"] == "send" {
                        let text = command["params"]["text"].as_str().unwrap_or_default();
                        host_taken.lock().unwrap().push(text.to_string());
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
                    crate::pi_chat_channel::dispatch(&host_state, ack.as_object().unwrap()).await;
            }
        }
    });

    // Wait for the host channel to register, leaving option_cache completely empty.
    chat.until("acp host channel live", |chat| {
        crate::acp::channel::live(&chat.project, &chat.session, "send").is_some()
    })
    .await;
    chat.state.session_chat_option_cache.lock().unwrap().clear();

    // Enqueue two waiting startup sends as they survive in SQLite across a gxserver restart.
    {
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

    let _queue = chat.runs_queue();
    first_waits_for_sign_in(&chat).await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert!(
        taken.lock().unwrap().is_empty(),
        "must not send waiting rows into a signed-out ACP host after restart: {:?}",
        taken.lock().unwrap()
    );
    assert_eq!(chat.waiting().len(), 2);
    let cached = crate::session_chat_options::cached_session_chat_terminal_notice(
        &chat.state,
        &chat.project,
        &chat.session,
    )
    .expect("option cache should be populated with own-login sign-in card");
    assert!(cached.sign_in.is_some(), "{cached:?}");

    // Once sign-in clears authError and the cache refreshes, both rows deliver once in order.
    *auth_error.lock().unwrap() = None;
    crate::session_chat_options::forget_session_chat_options(
        &chat.state,
        &chat.project,
        &chat.session,
    );
    queue::kick_session_chat_queue();
    chat.until("both waiting rows delivered once in order", |_| {
        taken.lock().unwrap().len() == 2
    })
    .await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(
        *taken.lock().unwrap(),
        vec!["after restart 1".to_string(), "after restart 2".to_string()]
    );
    assert!(chat.waiting().is_empty());
    host_task.abort();
}
