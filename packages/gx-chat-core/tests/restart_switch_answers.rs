//! The Mode menu's restart-when-idle switches settle on gxserver's answer
//! (CDXC:SessionChat 2026-12-11 in server/src/session_chat_mode_restart.rs `answer`): the row
//! never says "Waiting for Claude to be idle" while gxserver holds nothing waiting.

use ghostex_gx_chat_core::menus::{chrome_switch, mode_restart, settle::settle};
use ghostex_gx_chat_core::state::ChatState;
use ghostex_gx_chat_core::{
    ActionKind, ChatContext, ChatRpcMethod, Effect, Event, RpcOutcome, UserAction,
};
use ghostex_gx_protocol::{ClaudeChromeSwitch, ModeRestart, UnavailableMode};
use serde_json::json;

fn context() -> ChatContext {
    ChatContext {
        now_ms: 1_796_000_000_000.0,
        ..Default::default()
    }
}

fn chrome_off_chat() -> ChatState {
    let mut state = ChatState::default();
    state.session.agent = Some("claude".into());
    state.session.claude_chrome = ClaudeChromeSwitch {
        offered: true,
        ..Default::default()
    };
    state
}

/// gxserver's answer, routed as the core routes every answer: through family e's settle hook.
fn answer(state: &mut ChatState, request_id: u64, outcome: RpcOutcome) {
    settle(
        state,
        &Event::RpcSettled {
            request_id,
            outcome: Box::new(outcome),
        },
        &context(),
    );
}

/// Moves the Chrome switch on and returns the call it sent.
fn turn_chrome_on(state: &mut ChatState) -> u64 {
    let mut action = UserAction::new(ActionKind::SetClaudeChrome);
    action.params.insert("on".into(), json!(true));
    let effects = chrome_switch::toggle(state, &action);
    assert!(state.session.claude_chrome.pending, "the row moves at once");
    effects
        .into_iter()
        .find_map(|effect| match effect {
            Effect::SendRpc {
                request_id, method, ..
            } if method == ChatRpcMethod::SetSessionClaudeChrome => Some(request_id),
            _ => None,
        })
        .expect("the switch calls gxserver")
}

#[test]
fn a_sleeping_chat_settles_on_the_answer_instead_of_waiting() {
    let mut core = chrome_off_chat();
    let request_id = turn_chrome_on(&mut core);
    let held = ClaudeChromeSwitch {
        offered: true,
        on: true,
        ..Default::default()
    };
    answer(
        &mut core,
        request_id,
        RpcOutcome::Ok {
            result: json!({ "pending": false, "on": true, "claudeChrome": held }),
        },
    );
    assert_eq!(core.session.claude_chrome, held);
}

#[test]
fn an_older_gxserver_answer_without_the_switch_still_ends_the_wait() {
    let mut core = chrome_off_chat();
    let request_id = turn_chrome_on(&mut core);
    answer(
        &mut core,
        request_id,
        RpcOutcome::Ok {
            result: json!({ "pending": false, "on": true }),
        },
    );
    let switch = &core.session.claude_chrome;
    assert!(switch.on && !switch.pending);
}

#[test]
fn a_waiting_answer_keeps_the_wait() {
    let mut core = chrome_off_chat();
    let request_id = turn_chrome_on(&mut core);
    answer(
        &mut core,
        request_id,
        RpcOutcome::Ok {
            result: json!({ "pending": true, "on": true }),
        },
    );
    assert!(core.session.claude_chrome.pending);
}

#[test]
fn a_refusal_puts_the_switch_back_and_says_why() {
    let mut core = chrome_off_chat();
    let request_id = turn_chrome_on(&mut core);
    answer(
        &mut core,
        request_id,
        RpcOutcome::Err {
            code: Some("badRequest".into()),
            message: "Only you can connect Chrome to a chat, from its Mode menu.".into(),
            endpoint: Some("/api/setSessionClaudeChrome".into()),
        },
    );
    let switch = &core.session.claude_chrome;
    assert!(!switch.on && !switch.pending);
    assert_eq!(
        switch.failed.as_deref(),
        Some("Only you can connect Chrome to a chat, from its Mode menu.")
    );
}

#[test]
fn the_full_permissions_switch_settles_on_its_answer_too() {
    let mut core = ChatState::default();
    core.session.agent = Some("claude".into());
    core.session.unavailable_modes = vec![UnavailableMode {
        value: "bypassPermissions".into(),
        why: "not started with the flag".into(),
        restart: Some(ModeRestart::default()),
    }];
    let mut action = UserAction::new(ActionKind::RestartInMode);
    action
        .params
        .insert("mode".into(), json!("bypassPermissions"));
    action.params.insert("enabled".into(), json!(true));
    let request_id = mode_restart::toggle(&mut core, &action)
        .into_iter()
        .find_map(|effect| match effect {
            Effect::SendRpc {
                request_id, method, ..
            } if method == ChatRpcMethod::RestartSessionInMode => Some(request_id),
            _ => None,
        })
        .expect("the switch calls gxserver");
    answer(
        &mut core,
        request_id,
        RpcOutcome::Ok {
            result: json!({ "pending": false, "restart": { "pending": false } }),
        },
    );
    assert_eq!(
        core.session.unavailable_modes[0].restart,
        Some(ModeRestart::default())
    );
}
