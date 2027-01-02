//! A pick of another account, shown on the press: the switch card opens at once and stays until
//! gxserver reports the switch itself, which takes a moment while it checks the account.
//!
//! CDXC:AgentProviders 2026-12-24 DECISION:
//! User, on the page "What else can feel instant", picked "Switch account": the card says it is switching at once, and sending still waits until the new account is ready. If it fails, the old account stays and the card says why. This keeps the 2026-09-15 DECISION in account_switch.rs: the press only starts the card early, it never says the switch is done.

use serde_json::Value;

use crate::menus::accounts_presentation::SwitchProgress;
use crate::menus::controls::reported_switch;
use crate::state::ChatState;
use crate::wire::RpcOutcome;

/// A pick on its way to gxserver, or refused by it.
#[derive(Clone, Debug, PartialEq)]
pub struct SwitchPress {
    request_id: u64,
    progress: SwitchProgress,
    /// The switch gxserver reported before the press; any other one is newer than this.
    before: Option<(String, String)>,
    /// It came from a card that says itself when it was refused.
    from_card: bool,
}

/// The switch gxserver reports, by its id and when it last moved.
fn reported(state: &ChatState) -> Option<(String, String)> {
    reported_switch(state).map(|progress| (progress.id, progress.updated_at))
}

/// Shows the switch `request` asks for. Any other request, and a pick of the account the chat is
/// on, shows nothing.
pub fn begin(state: &mut ChatState, request: &Value, request_id: u64, from_card: bool) {
    let text = |key: &str| request.get(key).and_then(Value::as_str);
    if text("operation") != Some("select") || request.get("whenIdle") == Some(&Value::Bool(true)) {
        return;
    }
    let use_own_login = request.get("useOwnLogin") == Some(&Value::Bool(true));
    let target = text("accountId").filter(|id| !id.is_empty());
    if !use_own_login && target.is_none() {
        return;
    }
    let Some(accounts) = crate::menus::options::accounts_state(state) else {
        return;
    };
    // An account this chat can't be on is refused before anything starts.
    let Some(provider) = crate::menus::controls::account_providers(state).switch else {
        return;
    };
    if let Some(target) = target {
        if accounts.account(Some(target)).is_none() {
            return;
        }
    }
    let from = accounts
        .session
        .as_ref()
        .and_then(|session| session.account_id.clone());
    let from_name = accounts
        .session
        .as_ref()
        .and_then(|session| session.removed_account_name.clone());
    let failed = reported_switch(state).is_some_and(|progress| progress.phase == "failed");
    if use_own_login {
        if from.is_none() && !failed {
            return;
        }
    } else if from.as_deref() == target && !failed {
        return;
    }
    state.menus.switch_press = Some(SwitchPress {
        request_id,
        progress: SwitchProgress {
            id: format!("press-{request_id}"),
            provider,
            source: "manual".to_string(),
            phase: "switching".to_string(),
            from_account_id: from,
            from_account_name: from_name,
            to_account_id: target.map(str::to_string),
            to_own_login: use_own_login,
            ..SwitchProgress::default()
        },
        before: reported(state),
        from_card,
    });
    state.core.request_publish();
}

/// The switch the press shows, until gxserver reports one of its own.
pub fn shown(state: &ChatState) -> Option<SwitchProgress> {
    let press = state.menus.switch_press.as_ref()?;
    (press.before == reported(state)).then(|| press.progress.clone())
}

/// A new account read goes out: a pick still unanswered by then has lost its answer
/// (`ACCOUNTS_LOST_AFTER_POLLS`), so the card and the hold on sending go back to what gxserver
/// reports.
pub fn give_up(state: &mut ChatState) {
    let waiting = |press: &SwitchPress| press.progress.phase == "switching";
    if state.menus.switch_press.as_ref().is_some_and(waiting) {
        state.menus.switch_press = None;
        state.core.request_publish();
    }
}

/// gxserver answered the pick. A refusal turns the card into the failed one, with the reason.
pub fn settled(state: &mut ChatState, request_id: u64, outcome: &RpcOutcome) {
    let still_shown = shown(state).is_some();
    let Some(press) = state
        .menus
        .switch_press
        .as_mut()
        .filter(|press| press.request_id == request_id)
    else {
        return;
    };
    match outcome {
        RpcOutcome::Err { message, .. } if still_shown && !press.from_card => {
            press.progress.phase = "failed".to_string();
            press.progress.reason = Some(message.clone());
        }
        _ => state.menus.switch_press = None,
    }
    state.core.request_publish();
}
