//! Answers given to this chat's items in the Inbox of every project: gxserver waits out their Undo
//! and sends them (server/src/server/inbox_http.rs), and this chat only shows them.
//!
//! CDXC:Inbox 2026-12-29 DECISION:
//! User, of a reply from the phone's own Inbox and from the big Inbox window, which stood in the
//! chat only when the Undo was over: "can we speed up the slow ones too?" The message stands in the
//! chat from the press and Undo keeps its full time. The app that has the Inbox tells every open
//! chat of the item (`inboxAnswer`), also one opened while the answer is still on its way. Nothing
//! is ever sent from here, so an answer can't go out twice.
//! SEE-ALSO: apps/desktop/src/app/gx_store/inbox/on_record.rs and the phone's src/inbox/onRecord.ts
//! (the apps' side), held.rs (an answer given in this chat, which it sends itself).

use serde_json::Value;

use super::{held, items, text};
use crate::action::UserAction;
use crate::session::sends;
use crate::state::{ChatContext, ChatState};

const TIMER: &str = "extras.catchUpElsewhere";
/// How long an item stays out of this chat's Inbox once gxserver sent its answer: the chat's own
/// list still has it until the agent took it (`let_go` in inbox_http.rs looks as long).
const SETTLES_MS: i64 = 10_000;

/// One such answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Elsewhere {
    /// What the app calls it.
    id: String,
    item: String,
    /// The row's command, as JSON.
    command: String,
    /// When it can no longer be undone.
    until_ms: i64,
    /// Its bubbles and whether its row leaves the Inbox; `None` until this chat has the item.
    shown: Option<(Vec<String>, bool)>,
    /// Its Undo is over: the bubbles are messages on their way.
    left: bool,
    /// When gxserver had sent it.
    landed_ms: Option<i64>,
}

/// `{op: "waits", answerId, item, command, leftMs}`: an answer was given, or still is on its way in
/// a chat just opened. `{op: "back", answerId}`: it was undone or refused. `{op: "landed",
/// answerId, message}`: gxserver sent it, as `message` when it became one (its receipt).
pub(crate) fn note(state: &mut ChatState, context: &ChatContext, action: &UserAction) {
    let field = |name: &str| action.param(name).and_then(Value::as_str);
    let id = field("answerId").unwrap_or_default();
    if id.is_empty() {
        return;
    }
    let now = context.now_millis();
    let known = &mut state.extras.panels.inbox_catch_up.elsewhere;
    let at = known.iter().position(|answer| answer.id == id);
    match (field("op"), at) {
        (Some("waits"), None) => {
            let (Some(item), Some(command)) = (field("item"), action.param("command")) else {
                return;
            };
            let left = action.param("leftMs").and_then(Value::as_i64);
            known.push(Elsewhere {
                id: id.to_string(),
                item: item.to_string(),
                command: command.to_string(),
                until_ms: now + left.unwrap_or_default().max(0),
                shown: None,
                left: false,
                landed_ms: None,
            });
        }
        (Some("back"), Some(at)) => {
            let answer = known.remove(at);
            for bubble in answer.shown.into_iter().flat_map(|(bubbles, _)| bubbles) {
                sends::drop_send(state, &bubble);
            }
        }
        (Some("landed"), Some(at)) => {
            known[at].landed_ms = Some(now);
            // It went, whatever this clock says.
            known[at].until_ms = known[at].until_ms.min(now);
            follow(state, context);
            let message = action.param("message").unwrap_or(&Value::Null);
            let known = &state.extras.panels.inbox_catch_up.elsewhere;
            let shown = known.iter().find(|answer| answer.id == id);
            let bubbles = shown.and_then(|answer| answer.shown.clone());
            if let Some((bubbles, _)) = bubbles {
                for bubble in &bubbles {
                    // Its words are one message's, so they go to the only one.
                    let receipt = if bubbles.len() == 1 {
                        message
                    } else {
                        &Value::Null
                    };
                    sends::settle_card_reply(state, bubble, Ok(receipt));
                }
            }
        }
        _ => return,
    }
    follow(state, context);
    state.core.request_publish();
}

/// Draws what this chat can show by now, lets go what can no longer be undone, and forgets what is
/// over. Runs after every event, before the document is built: a phone's clocks stand still while
/// it sleeps, and the recorded message may be there before the timer is.
pub(crate) fn follow(state: &mut ChatState, context: &ChatContext) {
    if state.extras.panels.inbox_catch_up.elsewhere.is_empty() {
        return;
    }
    let now = context.now_millis();
    // Taken out while they are gone through, so the Inbox is looked at as the chat has it.
    let mut known = std::mem::take(&mut state.extras.panels.inbox_catch_up.elsewhere);
    for answer in &mut known {
        let over = answer.until_ms <= now;
        if answer.shown.is_none() {
            answer.shown = show(state, context, answer, over);
        }
        if over && !answer.left {
            answer.left = true;
            for bubble in answer.bubbles() {
                sends::card_left(state, bubble);
            }
        }
    }
    known.retain(|answer| {
        !answer.landed_ms.is_some_and(|at| {
            now >= at + SETTLES_MS || !super::is_listed(state, context, &answer.item)
        })
    });
    let next = (known.iter())
        .map(|answer| match answer.landed_ms {
            Some(at) => at + SETTLES_MS,
            None => answer.until_ms,
        })
        .filter(|at| *at > now)
        .min();
    state.extras.panels.inbox_catch_up.elsewhere = known;
    match next {
        Some(at) => {
            let timers = &mut state.core.timers;
            timers.arm(TIMER, context.now_ms, (at - now) as f64);
        }
        None => {
            state.core.timers.cancel(TIMER);
        }
    }
}

/// The messages `answer` makes here, drawn as they will be recorded, and whether its row leaves.
/// Found by running it on a copy of the chat, as an answer given in the chat itself is
/// ([`held::hold`]). `None` while this chat does not have the item yet.
fn show(
    state: &mut ChatState,
    context: &ChatContext,
    answer: &Elsewhere,
    over: bool,
) -> Option<(Vec<String>, bool)> {
    if !super::is_listed(state, context, &answer.item) {
        return None;
    }
    let command: Value = serde_json::from_str(&answer.command).ok()?;
    let mut probe = state.clone();
    let command = match text(&command, "type") == items::REPLY {
        true => items::reply_command(&probe, context, &command)?,
        false => items::with_note(&command),
    };
    let action = serde_json::from_value::<UserAction>(command).ok()?;
    let action = crate::extras::inbox_undo::plain(&action).into_owned();
    let before: Vec<String> = (probe.pending.sends.iter())
        .map(|entry| entry.id.clone())
        .collect();
    if held::run_now(&mut probe, &action, context).is_empty() {
        return Some((Vec::new(), false));
    }
    let leaves = !super::is_listed(&probe, context, &answer.item);
    let words: Vec<String> = (held::messages_since(&probe, &before).into_iter())
        // Opened after it went out, the chat may have the message itself.
        .filter(|words| !over || !sends::chat_shows(state, words))
        .collect();
    let bubbles = (words.iter())
        .filter_map(|words| sends::hold_card(state, context, words))
        .collect();
    state.core.request_publish();
    Some((bubbles, leaves))
}

impl Elsewhere {
    fn bubbles(&self) -> impl Iterator<Item = &String> {
        self.shown.iter().flat_map(|(bubbles, _)| bubbles)
    }
}

/// The bubbles of the answers gxserver has not sent yet: the app draws them again in a chat opened
/// later, so the chat keeps no copy of its own.
pub(crate) fn bubbles(state: &ChatState) -> Vec<String> {
    let known = &state.extras.panels.inbox_catch_up.elsewhere;
    (known.iter())
        .filter(|answer| answer.landed_ms.is_none())
        .flat_map(|answer| answer.bubbles().cloned())
        .collect()
}

/// Whether an answer to `item` is on its way.
pub(super) fn is_on_its_way(state: &ChatState, item: &str) -> bool {
    let known = &state.extras.panels.inbox_catch_up.elsewhere;
    known.iter().any(|answer| answer.item == item)
}

/// Whether the row `item` is out of the Inbox meanwhile.
pub(super) fn hides(state: &ChatState, item: &str) -> bool {
    let known = &state.extras.panels.inbox_catch_up.elsewhere;
    (known.iter()).any(|answer| answer.item == item && matches!(answer.shown, Some((_, true))))
}
