//! The Mode menu's "Claude in Chrome" switch: the last row of a Claude Code chat's Mode menu, and
//! the action that moves it.
//!
//! CDXC:SessionChat 2026-11-28 DECISION:
//! GitHub #790, the user's picks on the Chrome switch page: at the bottom of the Mode pill menu
//! under the approval levels (Q5313 B), labelled "Claude in Chrome" with "Browser tools for this
//! chat" under it (Q5314 B), restarting Claude when idle (Q5315 A), on the desktop, the browser
//! build and the phone alike. gxserver owns the restart and says whether the chat has the switch
//! (`ClaudeChromeSwitch`), so the renderers only draw the
//! row: the desktop and the browser build draw `toggle` rows as the app's switch
//! (apps/desktop/src/app/native_chat/option_menu/render.rs), the phone's Mode page as a Switch
//! (apps/mobile/app/src/chat/native/composer/ModelMenuSheet.tsx).
//! SEE-ALSO: menus/mode_restart.rs (the Full permissions switch it follows).
//!
//! CDXC:AgentProviders 2026-12-22 WHY: the switch is retired (Settings > Agents > Claude Code >
//! Claude in Chrome decides for every chat, server/src/acp/claude_chrome.rs, where the user's
//! decision is), and a current gxserver always sends it not offered, so this row draws nothing
//! there. It stays for a chat on a connected computer whose older gxserver still offers it, where
//! it is the only way to turn Chrome on.

use ghostex_gx_protocol::ClaudeChromeSwitch;
use serde_json::{json, Map, Value};

use crate::action::UserAction;
use crate::effect::Effect;
use crate::menus::option_menus::NativeChatMenuItem;
use crate::state::ChatState;
use crate::wire::{ChatRpcMethod, RpcOutcome};

/// The switch row's label.
pub const LABEL: &str = "Claude in Chrome";
/// The switch row's line while nothing waits.
pub const LINE: &str = "Browser tools for this chat";
/// The row's icon (the desktop's and the browser build's).
const ICON: &str = "titlebar/world.svg";

/// The rows the Mode menu ends with when the chat has the switch: a separator, the switch, and
/// Restart now while background tasks hold its restart (menus/mode_restart.rs).
pub fn rows(switch: &ClaudeChromeSwitch) -> Vec<NativeChatMenuItem> {
    if !switch.offered {
        return Vec::new();
    }
    let mut separator = NativeChatMenuItem::new("mode:chrome:separator");
    separator.separator = Some(true);
    let mut command = Map::new();
    command.insert("type".to_string(), json!("setClaudeChrome"));
    command.insert("on".to_string(), json!(!switch.on));
    let row = NativeChatMenuItem {
        id: "mode:chrome".to_string(),
        toggle: Some(true),
        label: Some(LABEL.to_string()),
        description: Some(line(switch)),
        icon_path: Some(ICON.to_string()),
        checked: Some(switch.on),
        disabled: Some(false),
        command: Some(command),
        ..NativeChatMenuItem::default()
    };
    let mut rows = vec![separator, row];
    if switch.pending && switch.background_tasks.is_some() {
        rows.push(crate::menus::mode_restart::restart_now_row(
            "mode:chrome",
            "chrome",
            Some(crate::menus::mode_restart::RESTART_NOW_ICON),
        ));
    }
    rows
}

fn line(switch: &ClaudeChromeSwitch) -> String {
    match (&switch.failed, switch.pending) {
        (_, true) => crate::menus::mode_restart::waiting_line(
            switch.background_tasks,
            "Turn back to cancel.",
        ),
        (Some(why), false) => format!("Didn't restart: {}.", why.trim_end_matches('.')),
        (None, false) => LINE.to_string(),
    }
}

/// What the mode pill adds while a Chrome restart waits, as the Full permissions switch's does
/// (menus/mode_restart.rs `pill_note`): "Chrome on when idle", and what holds it.
pub fn pill_suffix(state: &ChatState) -> Option<String> {
    let switch = &state.session.claude_chrome;
    (switch.offered && switch.pending).then(|| {
        crate::menus::mode_restart::pill_note(
            if switch.on {
                "Chrome on when idle"
            } else {
                "Chrome off when idle"
            },
            switch.background_tasks,
        )
    })
}

/// `setClaudeChrome`: moves the switch. The row moves at once; gxserver's next frame says where it
/// really stands (back to what the chat runs with cancels a waiting restart).
pub fn toggle(state: &mut ChatState, action: &UserAction) -> Vec<Effect> {
    let switch = &mut state.session.claude_chrome;
    if !switch.offered {
        return Vec::new();
    }
    let on = action.param("on").and_then(Value::as_bool) == Some(true);
    let before = switch.clone();
    // Moving it back while a restart waits lands on what the chat already runs with.
    switch.pending = !switch.pending;
    switch.on = on;
    switch.failed = None;
    switch.background_tasks = None;
    state.core.request_publish();
    let request_id = state.core.allocate_request_id();
    state.menus.chrome_switch_request = Some((request_id, before));
    vec![Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::SetSessionClaudeChrome,
        params: Box::new(json!({
            "projectId": state.identity.project_id,
            "sessionId": state.identity.session_id,
            "on": on,
        })),
    }]
}

/// gxserver answered the switch's move: the row takes the switch as gxserver now holds it
/// (`claudeChrome`), so it never shows "Waiting for Claude to be idle" while nothing waits. An
/// older gxserver answers only `pending` and `on`; a refusal puts the row back as it was, saying
/// why (CDXC:SessionChat 2026-12-11 in server/src/session_chat_mode_restart.rs `answer`).
pub fn settled(state: &mut ChatState, request_id: u64, outcome: &RpcOutcome) {
    let Some((asked, before)) = state.menus.chrome_switch_request.take() else {
        return;
    };
    if asked != request_id {
        state.menus.chrome_switch_request = Some((asked, before));
        return;
    }
    let switch = &mut state.session.claude_chrome;
    match outcome {
        RpcOutcome::Ok { result } => {
            if let Some(held) = result
                .get("claudeChrome")
                .and_then(|value| serde_json::from_value::<ClaudeChromeSwitch>(value.clone()).ok())
                .filter(|held| held.offered)
            {
                *switch = held;
            } else if result.get("pending").and_then(Value::as_bool) == Some(false) {
                switch.pending = false;
                if let Some(on) = result.get("on").and_then(Value::as_bool) {
                    switch.on = on;
                }
            } else {
                return;
            }
        }
        RpcOutcome::Err { message, .. } => {
            *switch = ClaudeChromeSwitch {
                failed: Some(message.clone()).filter(|why| !why.trim().is_empty()),
                ..before
            };
        }
    }
    state.core.request_publish();
}
