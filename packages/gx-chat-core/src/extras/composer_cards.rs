//! The cards above the chat box the core makes itself: "Agent not responding" with Keep waiting
//! and Force stop, and "Branch changed" with Switch back. Both are drawn in the notice cards'
//! tone card shell, from the document's `composerCards`: `[{ id, tone, icon?, title, body,
//! error?, busy, close?, actions: [{ id, label, primary?, danger?, command }] }]`, each `command` a
//! `composerCard` action the renderer hands back as it is.
//!
//! CDXC:SessionChat 2026-11-28 DECISION:
//! User (Q5393 and Q5385, designs picked on the conversation page, both "Card above the chat
//! box"): when the agent is still working 10 seconds after this chat sent Stop, a warning card
//! says "Agent not responding", "Stop was sent 15 seconds ago. Force stop ends the agent; your next
//! message starts it again.", with Keep waiting and Force stop (gxserver ends the session's
//! processes, server/src/session_chat_force_stop.rs). It goes when the agent stops, when a new
//! message goes out or on Keep waiting. When the chat's folder moved off the branch it last ran on
//! (gxserver's `branchChange`, server/src/session_branch_change.rs), a card says "Branch changed",
//! "This chat last ran on X. The project is now on Y.", with Switch back and a close button in its
//! header; it waits while the agent works. One card shape for both, the notices' tone card.
//! The branch chip's card (a switch that waits or failed) is a third in the same shape, made in
//! extras/branch_picker.rs, and the account cards of a busy chat (menus/busy_switch.rs) are too.
//! SEE-ALSO: apps/desktop/src/app/native_chat/composer_cards.rs (desktop and web),
//! apps/mobile/app/src/chat/native/cards/ComposerCards.tsx (phone).

use std::collections::BTreeMap;

use serde_json::{json, Value};

use crate::action::UserAction;
use crate::effect::Effect;
use crate::state::{ChatContext, ChatState};
use crate::wire::ChatRpcMethod;

/// How long after Stop a turn that is still running gets the card.
pub const FORCE_STOP_AFTER_MS: f64 = 10_000.0;
/// How often the card's "seconds ago" moves on while it shows.
const FORCE_STOP_REFRESH_MS: f64 = 5_000.0;
/// The timer that shows the card, then keeps its seconds current.
pub const FORCE_STOP_TIMER: &str = "extras.forceStop";

pub const FORCE_STOP_CARD: &str = "forceStop";
pub const BRANCH_CHANGED_CARD: &str = "branchChanged";
pub const COORDINATOR_V1_BACKUP_CARD: &str = "coordinatorV1Backup";
pub const CONNECTORS_RELOAD_CARD: &str = "connectorsReload";

/// What the cards remember in one chat.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ComposerCardsState {
    /// When this chat sent Stop on a working turn; cleared once the turn ends, a new message goes
    /// out or the user keeps waiting.
    pub stop_sent_at_ms: Option<f64>,
    /// Since when the turn has looked idle after Stop.
    pub idle_since_ms: Option<f64>,
    /// The `branchChange` the user closed or switched back from, hidden until gxserver's next
    /// value differs.
    pub closed_branch_change: Option<Value>,
    /// The calls in flight, by RPC id, and the card each one is for.
    pub calls: BTreeMap<u64, String>,
    /// A switch reply may arrive after a different device has replaced the queue.
    pub switch_before: BTreeMap<u64, ghostex_gx_protocol::Tri<Value>>,
    /// The last refusal of each card, by card id.
    pub errors: BTreeMap<String, String>,
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or_default()
}

fn command(card: &str, step: &str) -> Value {
    json!({ "type": "composerCard", "card": card, "do": step })
}

/// Stop went out on a working turn: the card shows if the turn still runs in 10 seconds.
pub fn note_stop(state: &mut ChatState, context: &ChatContext) {
    let cards = &mut state.extras.panels.composer_cards;
    cards.stop_sent_at_ms = Some(context.now_ms);
    cards.idle_since_ms = None;
    cards.errors.remove(FORCE_STOP_CARD);
    state
        .core
        .timers
        .arm(FORCE_STOP_TIMER, context.now_ms, FORCE_STOP_AFTER_MS);
}

/// The Stop watch ends: the turn ended, a new message went out, or the user keeps waiting.
pub fn end_stop_watch(state: &mut ChatState) {
    let cards = &mut state.extras.panels.composer_cards;
    cards.idle_since_ms = None;
    if cards.stop_sent_at_ms.take().is_some() {
        cards.errors.remove(FORCE_STOP_CARD);
        state.core.timers.cancel(FORCE_STOP_TIMER);
        state.core.request_publish();
    }
}

/// A turn that stays idle this long after Stop has ended, so the watch ends with it.
///
/// CDXC:SessionChat 2026-11-28 WHY:
/// gxserver marks the agent idle the moment Stop goes out and an agent that ignores it marks
/// itself working again with its next hook, so ending the watch on the first idle frame meant the
/// card never showed for exactly the agents it is for.
const STOP_IDLE_ENDS_MS: f64 = 3_000.0;

/// Ends the watch once the turn has stayed idle for [`STOP_IDLE_ENDS_MS`].
fn watch_idle(state: &mut ChatState, now_ms: f64) {
    if state.extras.panels.composer_cards.stop_sent_at_ms.is_none() {
        return;
    }
    if crate::session::working::working_signal(state) {
        state.extras.panels.composer_cards.idle_since_ms = None;
        return;
    }
    let idle_since = *state
        .extras
        .panels
        .composer_cards
        .idle_since_ms
        .get_or_insert(now_ms);
    if now_ms - idle_since >= STOP_IDLE_ENDS_MS {
        end_stop_watch(state);
    }
}

/// After every settle: a turn that stopped ends the watch, and a closed branch card is forgotten
/// once gxserver's value moves on, so the next branch move shows it again.
pub fn settle(state: &mut ChatState, now_ms: f64) {
    watch_idle(state, now_ms);
    crate::extras::branch_picker::settle(state);
    crate::menus::chat_switch::settle(state);
    let cards = &mut state.extras.panels.composer_cards;
    let pending = cards.calls.values().any(|card| card == BRANCH_CHANGED_CARD);
    if !pending
        && cards.closed_branch_change.is_some()
        && cards.closed_branch_change != state.session.branch_change
    {
        cards.closed_branch_change = None;
    }
}

/// The timer came due: the card shows, and its seconds move on while it does.
pub fn settle_tick(state: &mut ChatState, context: &ChatContext) {
    if !state.core.timer_fired(FORCE_STOP_TIMER) {
        return;
    }
    let now = state.core.timer_now(FORCE_STOP_TIMER, context);
    watch_idle(state, now);
    if state.extras.panels.composer_cards.stop_sent_at_ms.is_some() {
        state
            .core
            .timers
            .arm(FORCE_STOP_TIMER, now, FORCE_STOP_REFRESH_MS);
        state.core.request_render();
    }
}

/// "15 seconds", "1 minute", "3 minutes": how long ago Stop went out, in steps of five seconds.
fn since(elapsed_ms: f64) -> String {
    let seconds = (elapsed_ms / 1000.0).floor().max(0.0) as u64;
    if seconds < 60 {
        format!("{} seconds", (seconds / 5 * 5).max(10))
    } else if seconds < 120 {
        "1 minute".to_string()
    } else {
        format!("{} minutes", seconds / 60)
    }
}

fn busy(state: &ChatState, card: &str) -> bool {
    state
        .extras
        .panels
        .composer_cards
        .calls
        .values()
        .any(|pending| pending == card)
}

fn force_stop_card(state: &ChatState, context: &ChatContext) -> Option<Value> {
    let cards = &state.extras.panels.composer_cards;
    let sent_at = cards.stop_sent_at_ms?;
    let elapsed = context.now_ms - sent_at;
    if elapsed < FORCE_STOP_AFTER_MS || !crate::session::working::working_signal(state) {
        return None;
    }
    Some(json!({
        "id": FORCE_STOP_CARD,
        "tone": "warning",
        "title": "Agent not responding",
        "body": format!(
            "Stop was sent {} ago. Force stop ends the agent; your next message starts it again.",
            since(elapsed)
        ),
        "error": cards.errors.get(FORCE_STOP_CARD).cloned().unwrap_or_default(),
        "busy": busy(state, FORCE_STOP_CARD),
        "actions": [
            { "id": "keepWaiting", "label": "Keep waiting", "command": command(FORCE_STOP_CARD, "keepWaiting") },
            { "id": "forceStop", "label": "Force stop", "primary": true, "command": command(FORCE_STOP_CARD, "forceStop") },
        ],
    }))
}

fn branch_changed_card(state: &ChatState) -> Option<Value> {
    // CDXC:SessionChat 2026-12-03 DECISION:
    // User, first: "i opened a worker thread on arch pm but it showed me the card about the session
    // being on another branch and that i can switch back the branch. let's please not show this
    // card for worker threads." Then, widening it: "i actually don't know why this card is shown
    // in all cases btw.. let's please make ti a power user thing in settings under chat. i dont
    // think it's needed for 99% of people". So the card shows only while Settings > Chat > Branch
    // changed card (`chatBranchChangedCard`, a Power User Flag, off by default) is on, for every
    // session, a coordinator's threads included. Supersedes the always-on card of CDXC:Git
    // 2026-11-28 (server/src/session_branch_change.rs), which keeps sending `branchChange`: the
    // branch chip still reads its `folderBranch`.
    if !state.core.branch_changed_card_enabled {
        return None;
    }
    let change = state.session.branch_change.as_ref()?;
    let (last, current) = (text(change, "lastBranch"), text(change, "currentBranch"));
    if last.is_empty() || current.is_empty() || last == current {
        return None;
    }
    let cards = &state.extras.panels.composer_cards;
    if cards.closed_branch_change.as_ref() == Some(change)
        || crate::session::working::is_working(state)
    {
        return None;
    }
    Some(json!({
        "id": BRANCH_CHANGED_CARD,
        "tone": "info",
        "icon": "git-branch",
        "title": "Branch changed",
        "body": format!("This chat last ran on {last}. The project is now on {current}."),
        "error": cards.errors.get(BRANCH_CHANGED_CARD).cloned().unwrap_or_default(),
        "busy": busy(state, BRANCH_CHANGED_CARD),
        "close": { "label": "Close", "command": command(BRANCH_CHANGED_CARD, "close") },
        "actions": [
            { "id": "switchBack", "label": "Switch back", "primary": true, "command": command(BRANCH_CHANGED_CARD, "switchBack") },
        ],
    }))
}

/// A connectors reload waits for this reply (server/src/connectors/reload/).
///
/// CDXC:Connectors 2026-12-11 DECISION:
/// User (Connectors Hub, Q1104 B): "show B (the card) only when not idle so user knows it's coming soon this change". So the card shows only while the agent works and gxserver holds a reload for the end of the reply; an idle chat reloads quietly and never shows it. No buttons: the reload happens on its own right after the reply.
fn connectors_reload_card(state: &ChatState) -> Option<Value> {
    if !state.session.connectors_reload.pending || !crate::session::working::is_working(state) {
        return None;
    }
    Some(json!({
        "id": CONNECTORS_RELOAD_CARD,
        "tone": "info",
        "icon": "refresh",
        "title": "Connectors update after this reply",
        "body": "Your connector change reaches this chat when the agent finishes its current reply. It reloads on its own right after.",
        "busy": false,
        "actions": [],
    }))
}

fn coordinator_v2_upgrade(state: &ChatState) -> Option<&Value> {
    state
        .session
        .coordinator_threads
        .as_deref()?
        .get("v2Upgrade")
        .filter(|value| value.is_object())
}

fn coordinator_v1_backup_card(state: &ChatState) -> Option<Value> {
    let upgrade = coordinator_v2_upgrade(state)?;
    if upgrade.get("silenced") != Some(&Value::Bool(true)) {
        return None;
    }
    let target = upgrade.get("convertedTo").filter(|value| value.is_object());
    let mut actions = Vec::new();
    if target.is_some_and(|t| !text(t, "projectId").is_empty() && !text(t, "sessionId").is_empty())
    {
        actions.push(json!({
            "id": "openV2",
            "label": "Open v2",
            "primary": false,
            "command": command(COORDINATOR_V1_BACKUP_CARD, "openV2"),
        }));
    }
    Some(json!({
        "id": COORDINATOR_V1_BACKUP_CARD,
        "tone": "info",
        "icon": ghostex_gx_protocol::coordinator_icon::COORDINATOR_ICON,
        "title": "v1 backup (silenced)",
        "body": "Open items left on this v1 backup stay silenced without pinging you. Send all new work to your v2 coordinator once those are done.",
        "busy": false,
        "actions": actions,
    }))
}

/// The document's `composerCards`, the not-responding card first; the branch chip's card about a
/// switch that waits or failed (`extras/branch_picker.rs`) comes last, nearest the chip.
pub fn project(state: &ChatState, context: &ChatContext) -> Value {
    let cards = &state.extras.panels.composer_cards;
    let account_cards = crate::menus::busy_switch::cards(
        state,
        |card| busy(state, card),
        |card| cards.errors.get(card).cloned().unwrap_or_default(),
    );
    Value::Array(
        [
            force_stop_card(state, context),
            coordinator_v1_backup_card(state),
            connectors_reload_card(state),
            branch_changed_card(state),
        ]
        .into_iter()
        .flatten()
        .chain(account_cards)
        .chain(crate::menus::chat_switch::cards(state))
        .chain(crate::extras::chat_move::cards(state))
        .chain(
            [
                crate::extras::branch_picker::card(state),
                crate::extras::chat_extensions::replace_card(state),
            ]
            .into_iter()
            .flatten(),
        )
        .collect(),
    )
}

/// gxserver's answer for `actionId`, sent the way the notices' restart-lane buttons are.
fn answer(state: &mut ChatState, card: &str, action_id: &str, request_id: u64) -> Effect {
    let cards = &mut state.extras.panels.composer_cards;
    cards.errors.remove(card);
    cards.calls.insert(request_id, card.to_string());
    state.core.request_publish();
    Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::AnswerSessionChatPrompt,
        params: Box::new(json!({ "kind": "restartAgent", "actionId": action_id })),
    }
}

/// A card's button (`{ card, do }`).
pub fn act(state: &mut ChatState, action: &UserAction, request_id: u64) -> Option<Effect> {
    let card = action.param("card").and_then(Value::as_str)?.to_string();
    let step = action.param("do").and_then(Value::as_str)?.to_string();
    if busy(state, &card) {
        return None;
    }
    if card == crate::extras::branch_picker::BRANCH_SWITCH_CARD {
        return crate::extras::branch_picker::card_action(state, &step, request_id);
    }
    if let Some(effect) = crate::menus::busy_switch::card_action(state, &card, &step, request_id) {
        return effect;
    }
    match (card.as_str(), step.as_str()) {
        (FORCE_STOP_CARD, "keepWaiting") => {
            end_stop_watch(state);
            None
        }
        (FORCE_STOP_CARD, "forceStop") => Some(answer(state, &card, "forceStopAgent", request_id)),
        (BRANCH_CHANGED_CARD, "close") => {
            // Closed at once; gxserver remembers it for every client.
            state.extras.panels.composer_cards.closed_branch_change =
                state.session.branch_change.clone();
            Some(answer(state, &card, "dismissBranchChange", request_id))
        }
        (BRANCH_CHANGED_CARD, "switchBack") => {
            Some(answer(state, &card, "switchBackBranch", request_id))
        }
        (COORDINATOR_V1_BACKUP_CARD, "openV2") => {
            let target = coordinator_v2_upgrade(state)?.get("convertedTo")?;
            let project_id = text(target, "projectId");
            let session_id = text(target, "sessionId");
            if project_id.is_empty() || session_id.is_empty() {
                return None;
            }
            Some(Effect::HostAction {
                action: "openAgentSession".to_string(),
                params: Box::new(json!({
                    "projectId": project_id,
                    "sessionId": session_id,
                })),
            })
        }
        _ => None,
    }
}

/// Takes the answer to [`act`]: a refusal shows on its card; Switch back's success keeps the card
/// hidden until gxserver's frame drops it, and Force stop's leaves the card to the turn's end.
/// `false` when `request_id` is not one of these calls.
pub fn settle_rpc(state: &mut ChatState, request_id: u64, answer: Result<&Value, String>) -> bool {
    let Some(card) = state.extras.panels.composer_cards.calls.remove(&request_id) else {
        return false;
    };
    let before = state
        .extras
        .panels
        .composer_cards
        .switch_before
        .remove(&request_id);
    let unchanged = before
        .as_ref()
        .is_some_and(|last| last == &state.session.account_switch_queued);
    if card == crate::menus::busy_switch::QUEUED_CARD && !unchanged {
        // A frame already cleared or replaced the card. Neither success nor failure belongs
        // to its replacement.
        state.core.request_publish();
        return true;
    }
    match answer {
        Ok(result) => {
            crate::menus::busy_switch::settled(state, &card, result, unchanged);
            if card == BRANCH_CHANGED_CARD {
                state.extras.panels.composer_cards.closed_branch_change =
                    state.session.branch_change.clone();
            }
            if card == FORCE_STOP_CARD {
                end_stop_watch(state);
            }
        }
        Err(message) => {
            let cards = &mut state.extras.panels.composer_cards;
            if card == BRANCH_CHANGED_CARD {
                cards.closed_branch_change = None;
            }
            let message = if message.trim().is_empty() {
                "That did not work. Try again.".to_string()
            } else {
                message
            };
            cards.errors.insert(card, message);
        }
    }
    state.core.request_publish();
    true
}
