//! The Mode menu's "Restart in Bypass when idle" switch: the row under a greyed Bypass, the mode
//! pill's words while it waits, and the action that turns it on or off.
//!
//! CDXC:SessionChat 2026-11-14 DECISION:
//! User: "we need to have a toggle right there and the user can pick 'reload with bypass permissions when agent is idle' so we apply bypass permissions". Under the greyed Bypass row the Mode menu has a switch row; while it waits, its line and the mode pill both say so, and turning it off cancels. gxserver owns the restart and says whether the switch is offered (`UnavailableMode::restart`, server/src/session_chat_mode_restart.rs), so the renderers only draw the row.
//! CDXC:SessionChat 2026-12-07 DECISION:
//! User, of a coordinator stuck on "Chrome on when idle": "this never finished even tho im on a coordinator and it already went idle many times / pls fix". A restart-when-idle switch never waits without saying why: while Claude is idle but its background shells or monitors hold the restart, the pill adds how many ("Chrome on when idle · 2 background tasks running") and a Restart now row under the switch restarts at once, ending them. The same words and row serve this switch and the Chrome switch (menus/chrome_switch.rs), on the desktop, the browser build and the phone, which draws the core's rows as they come.
//! SEE-ALSO: menus/option_menus.rs (the row's place), apps/desktop/src/app/native_chat/option_menu/render.rs (the desktop draws `toggle` rows as the app's switch), apps/mobile/app/src/chat/native/composer/ModelMenuSheet.tsx (the phone's Mode page).

use ghostex_gx_protocol::{ModeRestart, UnavailableMode};
use serde_json::{json, Map, Value};

use crate::action::UserAction;
use crate::effect::Effect;
use crate::menus::option_menus::NativeChatMenuItem;
use crate::state::ChatState;
use crate::wire::ChatRpcMethod;

/// The switch row's label.
pub const RESTART_LABEL: &str = "Restart in Full permissions when idle";
/// What the mode pill adds while the restart waits.
pub const PILL_SUFFIX: &str = "Full permissions when idle";
/// The row under a waiting switch that restarts at once.
pub const RESTART_NOW_LABEL: &str = "Restart now";
/// Its line.
pub const RESTART_NOW_LINE: &str = "Ends the background tasks and restarts Claude.";
/// Its icon under a switch that has one (the Chrome switch's globe), the desktop's and the
/// browser build's; the phone's Mode page draws no row icons.
pub const RESTART_NOW_ICON: &str = "titlebar/reload.svg";

/// What holds a waiting restart, for the pill and the row: "2 background tasks running".
pub fn background_words(count: u32) -> String {
    match count {
        0 => "background tasks running".to_string(),
        1 => "1 background task running".to_string(),
        count => format!("{count} background tasks running"),
    }
}

/// The waiting row's line: what it waits for, then how to cancel (`cancel`).
pub fn waiting_line(background_tasks: Option<u32>, cancel: &str) -> String {
    match background_tasks {
        Some(0) => format!("Waiting for background tasks to finish. {cancel}"),
        Some(1) => format!("Waiting for 1 background task to finish. {cancel}"),
        Some(count) => format!("Waiting for {count} background tasks to finish. {cancel}"),
        None => format!("Waiting for Claude to be idle. {cancel}"),
    }
}

/// The pill's note while a restart waits: `suffix`, then what holds it when background tasks do.
pub fn pill_note(suffix: &str, background_tasks: Option<u32>) -> String {
    match background_tasks {
        Some(count) => format!("{suffix} · {}", background_words(count)),
        None => suffix.to_string(),
    }
}

/// Restart now, under a waiting switch that background tasks hold (`which`: the mode's value,
/// or `chrome`). `icon` is the switch row's own icon slot: a switch drawn with an icon gets
/// [`RESTART_NOW_ICON`] so the two labels line up, one without gets none.
pub fn restart_now_row(id: &str, which: &str, icon: Option<&str>) -> NativeChatMenuItem {
    let mut command = Map::new();
    command.insert("type".to_string(), json!("restartWaitingNow"));
    command.insert("which".to_string(), json!(which));
    NativeChatMenuItem {
        id: format!("{id}:now"),
        label: Some(RESTART_NOW_LABEL.to_string()),
        description: Some(RESTART_NOW_LINE.to_string()),
        icon_path: icon.map(str::to_string),
        disabled: Some(false),
        command: Some(command),
        ..NativeChatMenuItem::default()
    }
}

/// The switch for a greyed mode, when gxserver offers one, and Restart now under it while
/// background tasks hold it.
pub fn restart_rows(mode: &UnavailableMode) -> Vec<NativeChatMenuItem> {
    let Some(row) = restart_row(mode) else {
        return Vec::new();
    };
    let waiting_on_background = mode
        .restart
        .as_ref()
        .is_some_and(|restart| restart.pending && restart.background_tasks.is_some());
    let mut rows = vec![row];
    if waiting_on_background {
        rows.push(restart_now_row(
            &format!("mode:{}:restart", mode.value),
            &mode.value,
            None,
        ));
    }
    rows
}

/// The switch for a greyed mode, when gxserver offers one.
pub fn restart_row(mode: &UnavailableMode) -> Option<NativeChatMenuItem> {
    let restart = mode.restart.as_ref()?;
    let mut command = Map::new();
    command.insert("type".to_string(), json!("restartInMode"));
    command.insert("mode".to_string(), json!(mode.value));
    command.insert("enabled".to_string(), json!(!restart.pending));
    Some(NativeChatMenuItem {
        id: format!("mode:{}:restart", mode.value),
        toggle: Some(true),
        label: Some(RESTART_LABEL.to_string()),
        description: Some(restart_line(restart)),
        checked: Some(restart.pending),
        disabled: Some(false),
        command: Some(command),
        ..NativeChatMenuItem::default()
    })
}

fn restart_line(restart: &ModeRestart) -> String {
    match (&restart.failed, restart.pending) {
        (_, true) => waiting_line(restart.background_tasks, "Turn off to cancel."),
        (Some(why), false) => format!("Didn't restart: {}.", why.trim_end_matches('.')),
        (None, false) => "Claude picks up where it left off.".to_string(),
    }
}

/// The waiting restart into another mode, for the mode pill.
fn waiting_restart(state: &ChatState) -> Option<&ModeRestart> {
    state
        .session
        .unavailable_modes
        .iter()
        .filter_map(|mode| mode.restart.as_ref())
        .find(|restart| restart.pending)
}

/// Whether a restart into another mode is waiting, for the mode pill.
pub fn restart_pending(state: &ChatState) -> bool {
    waiting_restart(state).is_some()
}

/// The pill's note while the restart waits: [`PILL_SUFFIX`], and what holds it.
pub fn restart_pill_note(state: &ChatState) -> String {
    pill_note(
        PILL_SUFFIX,
        waiting_restart(state).and_then(|restart| restart.background_tasks),
    )
}

/// The pill's words while a restart waits: the current mode, then the note.
pub fn pill_label(current: Option<&str>, note: &str) -> String {
    match current.filter(|label| !label.is_empty()) {
        Some(label) => format!("{label} · {note}"),
        None => note.to_string(),
    }
}

/// `restartInMode`: turns the switch on or off. The row moves at once; gxserver's next frame
/// says where it really stands.
pub fn toggle(state: &mut ChatState, action: &UserAction) -> Vec<Effect> {
    let mode = action
        .param("mode")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let enabled = action.param("enabled").and_then(Value::as_bool) == Some(true);
    let Some(entry) = state
        .session
        .unavailable_modes
        .iter_mut()
        .find(|entry| entry.value == mode && entry.restart.is_some())
    else {
        return Vec::new();
    };
    let before = entry.restart.clone();
    entry.restart = Some(ModeRestart {
        pending: enabled,
        ..ModeRestart::default()
    });
    state.core.request_publish();
    let request_id = state.core.allocate_request_id();
    state.menus.mode_restart_request = Some((request_id, mode.clone(), before));
    vec![Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::RestartSessionInMode,
        params: Box::new(json!({
            "projectId": state.identity.project_id,
            "sessionId": state.identity.session_id,
            "mode": mode,
            "enabled": enabled,
        })),
    }]
}

/// `restartWaitingNow`: Restart now under a waiting switch (`which`: `chrome` or the mode's
/// value). The count leaves the pill at once; gxserver restarts Claude on its next look, ending
/// its background tasks.
pub fn restart_now(state: &mut ChatState, action: &UserAction) -> Vec<Effect> {
    let which = action
        .param("which")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let (method, params) = if which == "chrome" {
        let switch = &mut state.session.claude_chrome;
        if !(switch.offered && switch.pending) {
            return Vec::new();
        }
        switch.background_tasks = None;
        (
            ChatRpcMethod::SetSessionClaudeChrome,
            json!({
                "projectId": state.identity.project_id,
                "sessionId": state.identity.session_id,
                "now": true,
            }),
        )
    } else {
        let Some(restart) = state
            .session
            .unavailable_modes
            .iter_mut()
            .find(|entry| entry.value == which)
            .and_then(|entry| entry.restart.as_mut())
            .filter(|restart| restart.pending)
        else {
            return Vec::new();
        };
        restart.background_tasks = None;
        (
            ChatRpcMethod::RestartSessionInMode,
            json!({
                "projectId": state.identity.project_id,
                "sessionId": state.identity.session_id,
                "mode": which,
                "now": true,
            }),
        )
    };
    state.core.request_publish();
    let request_id = state.core.allocate_request_id();
    vec![Effect::SendRpc {
        request_id,
        method,
        params: Box::new(params),
    }]
}

/// gxserver answered the switch's move: the row takes the restart as gxserver now holds it
/// (`restart`), and a refusal puts it back as it was, saying why (CDXC:SessionChat 2026-12-11 in
/// server/src/session_chat_chrome_switch.rs `answer`). An older gxserver answers only `pending`.
pub fn settled(state: &mut ChatState, request_id: u64, outcome: &crate::wire::RpcOutcome) {
    let Some((asked, mode, before)) = state.menus.mode_restart_request.take() else {
        return;
    };
    if asked != request_id {
        state.menus.mode_restart_request = Some((asked, mode, before));
        return;
    }
    let Some(entry) = state
        .session
        .unavailable_modes
        .iter_mut()
        .find(|entry| entry.value == mode && entry.restart.is_some())
    else {
        return;
    };
    match outcome {
        crate::wire::RpcOutcome::Ok { result } => {
            if let Some(held) = result
                .get("restart")
                .and_then(|value| serde_json::from_value::<ModeRestart>(value.clone()).ok())
            {
                entry.restart = Some(held);
            } else if result.get("pending").and_then(Value::as_bool) == Some(false) {
                if let Some(restart) = entry.restart.as_mut() {
                    restart.pending = false;
                }
            } else {
                return;
            }
        }
        crate::wire::RpcOutcome::Err { message, .. } => {
            entry.restart = Some(ModeRestart {
                failed: Some(message.clone()).filter(|why| !why.trim().is_empty()),
                ..before.unwrap_or_default()
            });
        }
    }
    state.core.request_publish();
}
