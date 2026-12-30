//! Switching the account of a busy chat: the "A task is running" card a pick in Accounts & limits
//! opens while the agent works, and the card that stands while a switch waits for the task to
//! finish (gxserver's `accountSwitchQueued`, server/src/accounts/queued_switch.rs) or could not
//! happen. Both are composer cards (`extras/composer_cards.rs`), so the desktop, the web build and
//! the phone draw them from the same document.
//!
//! SEE-ALSO: server/src/accounts/queued_switch.rs (the wait), apps/desktop/src/app/native_chat/
//! composer_cards.rs and apps/mobile/app/src/chat/native/cards/ComposerCards.tsx (the cards, with
//! the `danger` button).

use ghostex_gx_protocol::Tri;
use serde_json::{json, Value};

use crate::effect::Effect;
use crate::menus::native_accounts::account_text;
use crate::state::ChatState;
use crate::wire::ChatRpcMethod;

/// The "A task is running" card.
pub const CONFIRM_CARD: &str = "accountBusySwitch";
/// The card of a switch that waits for the task to finish, or could not happen.
pub const QUEUED_CARD: &str = "accountSwitchQueued";

/// The account picked for a busy chat, while its card asks how to switch.
#[derive(Clone, Debug, PartialEq)]
pub struct BusySwitchPick {
    pub account_id: String,
    pub use_own_login: bool,
}

fn card_command(card: &str, step: &str) -> Value {
    json!({ "type": "composerCard", "card": card, "do": step })
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
}

/// A pick in Accounts & limits (`accounts` / `select` with no `force` or `whenIdle`) while the
/// agent works becomes the card instead of the request. `Some` when it did.
///
/// CDXC:AgentProviders 2026-12-12 DECISION:
/// User (Accounts redesign, Q9 "Busy switch: Highlight waiting"): picking another saved account for a chat whose agent is mid-task neither refuses nor restarts it. A card asks "A task is running", "Switching now will stop the task. You'll keep the chat history.", and waiting is the primary action: "Switch when finished" queues the switch, which happens on its own when the task ends ("Switches to <account> when this task finishes." with Cancel switch meanwhile); "Restart & switch now" (danger) is today's forced switch, which stops the turn, restarts on the new account and continues with "."; Cancel keeps everything as it is. A queued switch affects only that chat, and changing the default for new chats never touches an open one. A chat waiting on a usage limit (its recovery box) is not mid-task, so its "Use …" buttons switch as before.
pub fn intercept(state: &mut ChatState, request: &Value) -> Option<Vec<Effect>> {
    if text(request, "operation") != "select"
        || request.get("force").is_some_and(|force| force == true)
        || request.get("whenIdle").is_some_and(|when| when == true)
        || !crate::session::working::is_working(state)
    {
        return None;
    }
    let use_own_login = request.get("useOwnLogin") == Some(&Value::Bool(true));
    let account_id = text(request, "accountId");
    if !use_own_login && account_id.is_empty() {
        return None;
    }
    let accounts = crate::menus::options::accounts_state(state);
    let session = accounts.as_ref().and_then(|data| data.session.as_ref());
    if session.is_some_and(|session| {
        session.recovery.is_some()
            || if use_own_login {
                session.account_id.is_none()
            } else {
                session.account_id.as_deref() == Some(account_id)
            }
    }) {
        return None;
    }
    state.menus.busy_switch = Some(BusySwitchPick {
        account_id: if use_own_login {
            String::new()
        } else {
            account_id.to_string()
        },
        use_own_login,
    });
    let cards = &mut state.extras.panels.composer_cards;
    cards.errors.remove(CONFIRM_CARD);
    state.core.request_publish();
    Some(Vec::new())
}

/// gxserver's `accountSwitchQueued` reached the chat.
pub fn apply(state: &mut ChatState, incoming: &Tri<Value>) {
    if matches!(incoming, Tri::Absent) || &state.session.account_switch_queued == incoming {
        return;
    }
    state
        .extras
        .panels
        .composer_cards
        .errors
        .remove(QUEUED_CARD);
    state.session.account_switch_queued = incoming.clone();
    state.core.request_publish();
}

/// The account's name as the panel shows it, masked for Hide emails.
fn account_name(state: &ChatState, account_id: &str, given: Option<&str>) -> String {
    let accounts = crate::menus::options::accounts_state(state);
    let name = accounts
        .as_ref()
        .and_then(|data| data.account(Some(account_id)))
        .map(|account| account.name.clone())
        .filter(|name| !name.is_empty())
        .or_else(|| {
            given
                .filter(|name| !state.core.screenshot_mode && !name.is_empty())
                .map(str::to_string)
        })
        .unwrap_or_else(|| "the other account".to_string());
    account_text(state.core.hide_account_emails, &name)
}

/// The cards, for `composerCards`: the question while a pick waits for an answer, then the queued
/// switch gxserver holds (or why it could not happen).
pub fn cards(
    state: &ChatState,
    busy: impl Fn(&str) -> bool,
    error: impl Fn(&str) -> String,
) -> Vec<Value> {
    let mut out = Vec::new();
    if let Some(pick) = &state.menus.busy_switch {
        let accounts = crate::menus::options::accounts_state(state);
        let current = accounts
            .as_ref()
            .and_then(|data| {
                let session = data.session.as_ref()?;
                (!session.account_removed)
                    .then(|| data.account(session.account_id.as_deref()))
                    .flatten()
                    .map(|account| account.name.as_str())
                    .or(session.removed_account_name.as_deref())
            })
            .map(|name| account_text(state.core.hide_account_emails, name))
            .filter(|name| !name.is_empty());
        let target = if pick.use_own_login {
            "this computer's login".to_string()
        } else {
            account_name(state, &pick.account_id, None)
        };
        let change = current.map_or_else(
            || format!("to {target}"),
            |from| format!("from {from} to {target}"),
        );
        out.push(json!({
            "id": CONFIRM_CARD,
            "tone": "wait",
            "title": "A task is running",
            "body": format!("Switching {change} now will stop this task. You’ll keep the chat history and the default for new chats."),
            "error": error(CONFIRM_CARD),
            "busy": busy(CONFIRM_CARD),
            "actions": [
                { "id": "cancel", "label": "Cancel", "command": card_command(CONFIRM_CARD, "cancel") },
                { "id": "switchNow", "label": "Restart & switch now", "danger": true, "command": card_command(CONFIRM_CARD, "switchNow") },
                { "id": "whenFinished", "label": "Switch when finished", "primary": true, "command": card_command(CONFIRM_CARD, "whenFinished") },
            ],
        }));
    }
    let Tri::Value(queued) = &state.session.account_switch_queued else {
        return out;
    };
    let use_own_login = queued.get("useOwnLogin") == Some(&Value::Bool(true));
    let account_id = text(queued, "accountId");
    if !use_own_login && account_id.is_empty() {
        return out;
    }
    let name = if use_own_login {
        "this computer's login".to_string()
    } else {
        account_name(
            state,
            account_id,
            queued.get("accountName").and_then(Value::as_str),
        )
    };
    let failed = text(queued, "failed");
    if failed.is_empty() {
        out.push(json!({
            "id": QUEUED_CARD,
            "tone": "info",
            "icon": "clock",
            "title": "Switch waiting",
            "body": format!("Switches to {name} when this task finishes."),
            "error": error(QUEUED_CARD),
            "busy": busy(QUEUED_CARD),
            "actions": [
                { "id": "cancelSwitch", "label": "Cancel switch", "command": card_command(QUEUED_CARD, "cancelSwitch") },
            ],
        }));
    } else {
        out.push(json!({
            "id": QUEUED_CARD,
            "tone": "info",
            "icon": "alert-circle",
            "title": "Account not switched",
            "body": format!(
                "Couldn't switch to {name}. {}",
                account_text(state.core.hide_account_emails, failed)
            ),
            "error": error(QUEUED_CARD),
            "busy": busy(QUEUED_CARD),
            "close": { "label": "Close", "command": card_command(QUEUED_CARD, "close") },
            "actions": [],
        }));
    }
    out
}

/// A button of one of these cards. `None` when `card` is not one of them; `Some(None)` when the
/// button needs no call.
pub fn card_action(
    state: &mut ChatState,
    card: &str,
    step: &str,
    request_id: u64,
) -> Option<Option<Effect>> {
    let request = match (card, step) {
        (CONFIRM_CARD, "cancel") => {
            state.menus.busy_switch = None;
            state
                .extras
                .panels
                .composer_cards
                .errors
                .remove(CONFIRM_CARD);
            state.core.request_publish();
            return Some(None);
        }
        (CONFIRM_CARD, "whenFinished" | "switchNow") => {
            let Some(pick) = &state.menus.busy_switch else {
                return Some(None);
            };
            let mut request = if pick.use_own_login {
                json!({ "operation": "select", "useOwnLogin": true })
            } else {
                json!({ "operation": "select", "accountId": pick.account_id })
            };
            let flag = if step == "whenFinished" {
                "whenIdle"
            } else {
                "force"
            };
            request[flag] = json!(true);
            request
        }
        (QUEUED_CARD, "cancelSwitch" | "close") => {
            let Tri::Value(queued) = &state.session.account_switch_queued else {
                return Some(None);
            };
            let mut cancel = json!({ "operation": "cancelQueuedSwitch" });
            if let Some(at) = queued.get("requestedAt").and_then(Value::as_str) {
                cancel["expectedQueuedAt"] = json!(at);
            }
            cancel
        }
        (CONFIRM_CARD | QUEUED_CARD, _) => return Some(None),
        _ => return None,
    };
    let cards = &mut state.extras.panels.composer_cards;
    cards.errors.remove(card);
    cards
        .switch_before
        .insert(request_id, state.session.account_switch_queued.clone());
    cards.calls.insert(request_id, card.to_string());
    crate::menus::switch_press::begin(state, &request, request_id, true);
    state.core.request_publish();
    Some(Some(Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::AgentAccounts,
        params: Box::new(request),
    }))
}

/// gxserver took the card's call: the question is answered, and a queued switch now shows from
/// gxserver's own state.
pub fn settled(state: &mut ChatState, card: &str, result: &Value, unchanged: bool) {
    if !matches!(card, CONFIRM_CARD | QUEUED_CARD) {
        return;
    }
    // A sleeping chat may never send another frame. Close and Cancel settle the exact
    // record they started with even when an older computer omits the reply field.
    if unchanged {
        match result.pointer("/session/accountSwitchQueued") {
            Some(queued) if !queued.is_null() => apply(state, &Tri::Value(queued.clone())),
            Some(_) => apply(state, &Tri::Null),
            None if card == QUEUED_CARD => apply(state, &Tri::Null),
            None => {}
        }
    }
    if card == CONFIRM_CARD {
        state.menus.busy_switch = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn busy_switch_card_uses_removed_name_over_unregistered_slot() {
        let mut state = ChatState::default();
        state.menus.accounts = Some(json!({
            "accounts": [{
                "id": "claude:removed",
                "provider": "claude",
                "name": "work@example.com",
                "email": "work@example.com",
                "registered": false,
                "status": "ready"
            }],
            "session": {
                "provider": "claude",
                "accountId": "claude:removed",
                "accountRemoved": true,
                "removedAccountName": "Work"
            }
        }));
        state.menus.busy_switch = Some(BusySwitchPick {
            account_id: String::new(),
            use_own_login: true,
        });
        let built = cards(&state, |_| false, |_| String::new());
        assert_eq!(built.len(), 1);
        let body = built[0]["body"].as_str().unwrap();
        assert!(
            body.contains("from Work to this computer's login"),
            "expected remembered name 'Work', got: {body}"
        );
        assert!(
            !body.contains("work@example.com"),
            "must not leak unregistered slot email: {body}"
        );
    }
}
