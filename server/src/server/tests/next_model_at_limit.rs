//! A coordinator's thread at its limit goes on with the next model of its list, or keeps waiting
//! where the user sees it: never stopped without a card (accounts/next_model.rs).
use super::limit_carry_on::Chat;
use super::*;
use crate::accounts::{apart, next_model, recovery, store};

fn thread(models: Value) -> Chat {
    let chat = Chat::new(
        "claude",
        json!({
            "accountPolicyOverride": { "enabled": true, "atLimit": "switch",
                "priority": "soonestReset", "retryErrors": true },
            "threadModels": models,
        }),
    );
    chat.limit(&chrono::Utc::now().to_rfc3339());
    chat
}

fn claude_then_codex(carry_on: bool) -> Value {
    json!({
        "models": [{ "agent": "claude", "model": "opus[1m]" }, { "agent": "codex" }],
        "carryOn": carry_on,
        "now": { "agent": "claude", "model": "opus[1m]" },
    })
}

/// One turn of the 30-second pass.
fn pass(chat: &Chat) {
    tokio::task::block_in_place(|| {
        let key = (chat.project.clone(), chat.session.clone());
        recovery::collect(&chat.state, false, Some([key].into())).unwrap();
    });
}

fn bell_rows(chat: &Chat) -> Vec<Value> {
    let db = open_gxserver_database(&chat.state.paths).unwrap();
    let feed = crate::notification_feed::store::read_notification_feed_state(&db).unwrap();
    feed["items"].as_array().cloned().unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_asked_to_use_an_exact_model_stays_and_says_why_once() {
    let chat = thread(json!({
        "exact": "model", "now": { "agent": "claude", "model": "opus[1m]" },
    }));
    pass(&chat);
    pass(&chat);
    let runtime = chat.stored()["runtimeSettings"].clone();
    assert_eq!(chat.stored()["agentId"], "claude");
    assert!(
        runtime["accountRecovery"]["accountWait"]["exactModel"].is_string(),
        "{runtime}"
    );
    let rows = bell_rows(&chat);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(
        rows[0].to_string().contains("asked to use exactly"),
        "{rows:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn with_the_switch_off_the_card_offers_the_next_model() {
    let chat = thread(claude_then_codex(false));
    pass(&chat);
    let runtime = chat.stored()["runtimeSettings"].clone();
    assert_eq!(chat.stored()["agentId"], "claude");
    assert_eq!(
        runtime["accountRecovery"]["accountWait"]["nextModel"]["agentId"], "codex",
        "{runtime}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_thread_goes_on_with_the_next_model_or_waits_as_before() {
    let chat = thread(claude_then_codex(true));
    pass(&chat);
    chat.until("it went on or waits again", |chat| {
        let went = chat.runtime("/threadModels/now/agent") == "codex";
        let tried = chat.runtime("/threadModels/left/codex|").is_string();
        let waits = chat.runtime("/accountRecovery/status") == "waiting"
            && chat.runtime("/accountRecoverySuppressed") != true;
        went && chat.stored()["agentId"] == "codex" || tried && waits
    })
    .await;
}

/// Stop ends the wait before the switch starts, so one that is refused has to bring it back.
#[tokio::test(flavor = "multi_thread")]
async fn a_switch_to_that_fails_brings_the_wait_back() {
    let wait = json!({ "status": "waiting", "trigger": "usageLimit", "attempt": 1,
        "nextAttemptAt": (chrono::Utc::now() + chrono::Duration::hours(3)).to_rfc3339() });
    let chat = Chat::new(
        "claude",
        json!({
            "accountId": "claude-1", "accountProvider": "claude", "accountRecovery": wait,
            "threadModels": claude_then_codex(false),
        }),
    );
    let db = open_gxserver_database(&chat.state.paths).unwrap();
    let mut registry = store::read(&db).unwrap();
    registry.accounts = vec![serde_json::from_value(json!({
        "id": "claude-1", "provider": "claude", "selector": "1", "identity": "id-1",
        "name": "Work", "color": "neutral", "eligible": true, "sharedHistory": true,
    }))
    .unwrap()];
    store::write(&db, &registry).unwrap();
    // Its account keeps its chats apart, so no other agent may take it over.
    apart::save(&db, "claude-1", true).unwrap();
    let key = (chat.project.clone(), chat.session.clone());
    let waiting = next_model::waiting(&chat.state, &key);
    chat.user_action(true);
    assert_eq!(chat.runtime("/accountRecoverySuppressed"), true);
    let went = next_model::switch_from_card(&chat.state, &key, "codex", waiting).await;
    assert_eq!(went, None);
    assert_eq!(chat.runtime("/accountRecoverySuppressed"), Value::Null);
    for key in ["status", "trigger", "attempt", "nextAttemptAt"] {
        assert_eq!(chat.runtime("/accountRecovery")[key], wait[key], "{key}");
    }
    assert!(card(&chat).is_some());
}

/// What the chat shows once the agent's screen says nothing of the limit any more.
fn card(chat: &Chat) -> Option<Value> {
    chat.state.session_chat_option_cache.lock().unwrap().clear();
    let notice = crate::session_chat_options::cached_session_chat_terminal_notice(
        &chat.state,
        &chat.project,
        &chat.session,
    )?;
    assert_eq!(notice.kind, "usageLimit");
    notice.account_wait
}

/// A waiting chat falls asleep after a while, and its screen with it.
#[tokio::test(flavor = "multi_thread")]
async fn the_reason_stays_on_the_card_when_the_screen_is_gone() {
    let chat = thread(json!({
        "exact": "model", "now": { "agent": "claude", "model": "opus[1m]" },
    }));
    pass(&chat);
    let before = chat.runtime("/accountRecovery");
    assert!(card(&chat).unwrap()["exactModel"].is_string());
    let asleep = crate::session_chat_options::read_non_running_screen_state(
        &chat.stored(),
        &chat.project,
        &chat.session,
    );
    assert!(asleep.notice.unwrap().account_wait.unwrap()["exactModel"].is_string());
    // The pass doesn't take its own card for a new limit.
    pass(&chat);
    assert_eq!(chat.runtime("/accountRecovery"), before);
    assert_eq!(bell_rows(&chat).len(), 1);
    // Stop ends it.
    chat.user_action(true);
    pass(&chat);
    assert!(card(&chat).is_none());
}

/// Only a list moves a thread: with one model in Settings it keeps the one it was started on, also
/// when the user has picked another since.
#[tokio::test(flavor = "multi_thread")]
async fn one_model_in_settings_never_moves_a_thread() {
    let chat = thread(json!({
        "models": [{ "agent": "codex" }],
        "carryOn": true,
        "now": { "agent": "claude", "model": "opus[1m]" },
    }));
    pass(&chat);
    let runtime = chat.stored()["runtimeSettings"].clone();
    assert_eq!(chat.stored()["agentId"], "claude");
    assert!(runtime["threadModels"]["left"].is_null(), "{runtime}");
    assert!(
        runtime["accountRecovery"]["accountWait"]["nextModel"].is_null(),
        "{runtime}"
    );
}

/// The same for an agent without saved accounts, whose wait lives in `quotaLimit`.
#[tokio::test(flavor = "multi_thread")]
async fn an_agent_without_accounts_keeps_its_card_after_a_failed_switch() {
    let now = chrono::Utc::now().to_rfc3339();
    let chat = Chat::new(
        "antigravity",
        json!({
            "threadModels": {
                "models": [{ "agent": "antigravity" }, { "agent": "codex" }],
                "carryOn": false,
                "now": { "agent": "antigravity" },
            },
            "quotaLimit": { "status": "blocked", "detectedAt": now, "since": now,
                "evidence": "Individual quota reached." },
        }),
    );
    let key = (chat.project.clone(), chat.session.clone());
    let waiting = next_model::waiting(&chat.state, &key);
    chat.user_action(true);
    let went = next_model::switch_from_card(&chat.state, &key, "no-such-agent", waiting).await;
    assert_eq!(went, None);
    // The screen of the agent that was started again says nothing of it.
    let look = || {
        crate::accounts::quota_wait::observe(&chat.state, &key.0, &key.1, None, None);
        crate::session_chat_options::cached_session_chat_terminal_notice(
            &chat.state,
            &key.0,
            &key.1,
        )
    };
    let notice = look().unwrap();
    assert_eq!(notice.quota_wait.unwrap()["mode"], "quotaBlocked");
    assert_eq!(chat.runtime("/quotaLimit/status"), "blocked");
    // The user writes to it: the wait is over.
    chat.user_action(false);
    assert!(look().is_none());
}
