//! Whether the composer may send, what it says when it may not, and the toast a blocked Send
//! raises.
//!
//! Port of `packages/shared/session-chat-controller/composer-policy.ts` and
//! `packages/shared/session-chat-presentation/send-blocked.ts`.

use serde::{Deserialize, Serialize};

use crate::composer::json::OrderedMap;

/// The 2 s hold on the Stop button after an interrupt, shipped so neither renderer hard-codes it.
pub const STOP_BUTTON_COOLDOWN_MS: u64 = 2_000;

/// How long a first Escape waits for the second one that confirms the interrupt.
pub const INTERRUPT_CONFIRM_WINDOW_MS: u64 = 2_000;

/// The toast a first Escape raises while it waits for the confirming one.
pub const INTERRUPT_CONFIRM_TEXT: &str = "Press Escape again to interrupt";

/// How long the red toast an interrupt raises stays up.
pub const INTERRUPTED_TOAST_MS: u64 = 2_000;

/// The red toast an interrupt that stopped a working agent raises.
pub const INTERRUPTED_TOAST_TEXT: &str = "Agent was interrupted";

/// CDXC:SessionChat 2026-11-24 DECISION:
/// User: one-line desktop chat box placeholder replacing the old two-line hint:
/// `Tab to Queue, @ files, / commands, $ skills, * boosts`; on 2026-12-16 the user asked it to also say ", + mentions agents".
pub const DESKTOP_COMPOSER_PLACEHOLDER: &str =
    "Tab to Queue, @ files, / commands, $ skills, * boosts, + mentions agents";

/// The desktop placeholder while Settings > Chat > Tab to queue (`chatTabQueues`) is off, when Tab
/// no longer queues (apps/desktop/src/app/native_chat/keyboard.rs, `tab_queues`).
pub const DESKTOP_COMPOSER_PLACEHOLDER_WITHOUT_TAB: &str =
    "@ files, / commands, $ skills, * boosts, + mentions agents";

/// The desktop chat box's placeholder: the core's own text, with "Tab to Queue" left out while Tab
/// does not queue.
pub fn desktop_composer_placeholder(placeholder: &str, tab_queues: bool) -> &str {
    if !tab_queues && placeholder == DESKTOP_COMPOSER_PLACEHOLDER {
        DESKTOP_COMPOSER_PLACEHOLDER_WITHOUT_TAB
    } else {
        placeholder
    }
}

/// What a touch composer (the phone, `StartConfig::touch_composer`) says when nothing is blocking
/// it, the text of the React chat's `MOBILE_SESSION_CHAT_PLACEHOLDER`
/// (`session-chat-composer.tsx`).
pub const TOUCH_COMPOSER_PLACEHOLDER: &str =
    "Tap \u{2191} to send or hold it to queue; use / for skills, @ for files and + for agents.";

/// The title of the toast a blocked Send raises.
pub const SEND_BLOCKED_TITLE: &str = "Not sent";

/// Everything that can stop a send, read off the session state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendGate {
    pub can_send: bool,
    pub account_switch_busy: bool,
    pub conversation_locked: bool,
    pub terminal_choice_pending: bool,
    pub notice_card_visible: bool,
    pub session_option_switching: bool,
}

/// Why sending is blocked, or `None` when it is not.
pub fn send_blocked_reason(state: &SendGate) -> Option<&'static str> {
    if !state.can_send {
        return Some("Another device is typing in this chat. Finish there, or wait.");
    }
    if state.account_switch_busy {
        return Some("Wait for the account switch to complete.");
    }
    if state.conversation_locked {
        return Some(
            "This chat is open in another app. Choose Continue here, or close it there and send again.",
        );
    }
    if state.terminal_choice_pending {
        return Some(if state.notice_card_visible {
            "Answer the question above first."
        } else {
            "Your answer is still being applied. Try again in a moment."
        });
    }
    if state.session_option_switching {
        return Some("Claude is still switching mode. Try again in a moment.");
    }
    None
}

/// What a message held by the gate says while it waits, or `None` when nothing holds a send: every
/// block that [`send_blocked_reason`] names and [`send_refused_reason`] does not.
///
/// CDXC:SessionChat 2026-11-11 DECISION:
/// User, after a message he sent while the coordinator worked cleared from the chat box, showed
/// nothing, and reached the agent about two minutes later: "my messages to you weren't being sent
/// from chat view!!!". A send the gate holds (here, a dialog read off the agent's terminal whose
/// card was not on screen, which kept it until the turn ended) said nothing: its reason only ever
/// existed as a refusal toast. The message now shows at once as waiting, with these words under
/// it, and still goes by itself the moment the block clears. A send refused outright keeps its
/// toast and stays in the box.
pub fn hold_words(state: &SendGate) -> Option<&'static str> {
    if send_refused_reason(state).is_some() {
        return None;
    }
    if state.account_switch_busy {
        return Some("Waiting for the account switch to finish. It sends by itself then.");
    }
    if state.terminal_choice_pending {
        return Some(
            "Waiting for the agent's terminal to close the dialog it shows. It sends by itself then.",
        );
    }
    if state.session_option_switching {
        return Some("Waiting for the agent to finish switching mode. It sends by itself then.");
    }
    send_blocked_reason(state).map(|_| "Waiting for the agent to take messages again.")
}

/// Why a send is refused outright, or `None` when it may go (at once or once the gate clears).
///
/// CDXC:SessionChat 2026-09-24 SEE-ALSO:
/// Port of `sessionChatSendRefusedReason` in `composer-policy.ts`, which holds the user's decision
/// that a block which clears on its own (an answer still being applied, a mode or model switch, an
/// account switch) holds the send instead of refusing it. Only these blocks need the user.
pub fn send_refused_reason(state: &SendGate) -> Option<&'static str> {
    if !state.can_send {
        return Some("Another device is typing in this chat. Finish there, or wait.");
    }
    if state.conversation_locked {
        return Some(
            "This chat is open in another app. Choose Continue here, or close it there and send again.",
        );
    }
    if state.terminal_choice_pending && state.notice_card_visible {
        return Some("Answer the question above first.");
    }
    None
}

/// What the composer shows instead of its own placeholder, or `None` to keep it.
pub fn composer_placeholder(
    can_send: bool,
    terminal_choice_pending: bool,
    controls_only: bool,
    notice_card_visible: bool,
    session_option_switching: bool,
) -> Option<&'static str> {
    if !can_send {
        return Some("Another device is typing in this chat. Finish there, or wait.");
    }
    if terminal_choice_pending {
        if controls_only {
            return Some("Use the controls above to continue.");
        }
        return Some(if notice_card_visible {
            "Answer the question above to continue."
        } else {
            "Applying your answer\u{2026}"
        });
    }
    if session_option_switching {
        return Some("Switching Claude mode\u{2026}");
    }
    None
}

/// CDXC:SessionChat 2026-09-18 SEE-ALSO:
/// The 2026-09-03 decision, first recorded in
/// `packages/core-ui/chat/session-chat-send-blocked-toast.tsx`, is that a blocked Send raises a red
/// toast naming the reason instead of disabling the composer. GPUI chat emits this request to its
/// native toast host.
pub fn send_blocked_toast_request(reason: &str) -> OrderedMap {
    let description = reason.trim();
    app_toast_request("error", SEND_BLOCKED_TITLE, description)
}

/// `createAppToastRequest` from `packages/shared/app-toast-contract.ts` (deleted 2026-10-01), with no options.
///
/// The key order is the object literal's: the optional description, then `level`, `title`, `type`.
fn app_toast_request(level: &str, title: &str, description: &str) -> OrderedMap {
    let mut request = OrderedMap::new();
    if let Some(description) = normalize_toast_description(title, description) {
        request.insert("description", description);
    }
    request.insert("level", level);
    request.insert("title", title.trim());
    request.insert("type", "toast");
    request
}

/// A description that only repeats the title is dropped.
fn normalize_toast_description(title: &str, description: &str) -> Option<String> {
    let normalized = description.trim();
    if normalized.is_empty() {
        return None;
    }
    if comparable_toast_text(title) == comparable_toast_text(normalized) {
        return None;
    }
    Some(normalized.to_string())
}

/// `trim`, collapse whitespace runs, drop trailing `.`, `!` and `?`, trim, lowercase.
fn comparable_toast_text(value: &str) -> String {
    let collapsed = value.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed
        .trim_end_matches(['.', '!', '?'])
        .trim()
        .to_lowercase()
}
