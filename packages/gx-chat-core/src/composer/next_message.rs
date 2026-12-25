//! The suggested next message: the agent's guess at what the user types next, shown as faint text
//! in the empty chat box after a reply.
//!
//! CDXC:SessionChat 2026-12-03 DECISION:
//! User (build page Q5820 "faint": "Faint text in the empty box. Like Claude's own terminal. Tab puts it in the box to edit or send."; plan: "typing anything hides it, Esc dismisses it"; Q5821 ["claude"]; note: "Keep in mind all care about is native chat no need support this for terminal based"). The guess shows only while the chat box is empty, the agent is idle and the box shows its usual hint (never over a question, a held box or a guest's box). Tab puts it in the box to edit or send; Esc hides that guess until the agent makes another. Only Native Claude chats send one (`promptSuggestion` in the detected options, CDXC:SessionChat 2026-12-03 in server/src/acp/driver_claude/launch.rs).
//! SEE-ALSO: apps/desktop/src/app/native_chat/ (the faint text and its Tab hint, Tab and Esc).

use crate::effect::Effect;
use crate::state::ChatState;

/// A guess shorter than this many words ("ok", "go ahead") is not shown.
///
/// CDXC:SessionChat 2026-12-07 DECISION:
/// User, on a faint "ok" in the chat box: "don't show such very short replies here". A guess of one or two words saves no typing, so the chat box keeps its usual hint instead, on every client.
const MIN_WORDS: usize = 3;

/// The guess the empty chat box shows now, if any.
pub fn suggestion(state: &ChatState) -> Option<String> {
    let text = state
        .session
        .selected_options
        .as_ref()?
        .get("promptSuggestion")?
        .as_str()?
        .trim();
    if text.split_whitespace().count() < MIN_WORDS
        || !state.composer.text.trim().is_empty()
        || state.composer.next_message_dismissed.as_deref() == Some(text)
        || state.composer.history.is_active()
        || state.session.prompt.is_some()
        || crate::session::working::is_working(state)
    {
        return None;
    }
    Some(text.to_string())
}

/// Tab: the guess goes into the chat box, the caret after it.
pub fn accept(state: &ChatState) -> Vec<Effect> {
    let Some(content) = suggestion(state) else {
        return Vec::new();
    };
    let caret = content.encode_utf16().count();
    vec![Effect::SetComposerText {
        content,
        caret: Some(caret),
        from_history: false,
    }]
}

/// Esc: this guess stays hidden; the next one the agent makes shows again.
pub fn dismiss(state: &mut ChatState) -> Vec<Effect> {
    if let Some(text) = suggestion(state) {
        state.composer.next_message_dismissed = Some(text);
    }
    Vec::new()
}
