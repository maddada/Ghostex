//! The pill a chat shows over the end of its transcript while it is drawn from its saved copy and Ghostex has
//! not answered yet.
//!
//! CDXC:SessionChat 2026-12-05 DECISION: the user picked "Saved copy first" (Q569) for a chat that
//! is slow to load: it opens on its saved copy at once, with the model and chips it had, and a small
//! muted line above the chat box says "Updating" until Ghostex answers. After 10 seconds without an
//! answer the line says "Ghostex is busy, so this may be out of date." with a Try now button. A chat
//! with no saved copy keeps the loading hold (`extras/welcome.rs`, `transcriptSkeleton`). Since
//! 2026-12-30 it is no line above the chat box but a pill floating over the transcript's end; the
//! user's words are on the desktop file.
//! Since the same day the first text is "Loading". User (Q3817), saying yes to the pill: "it's not updating though,
//! should say "Loading" instead".
//! SEE-ALSO: apps/desktop/src/app/native_chat/saved_copy_line.rs,
//! apps/mobile/app/src/chat/native/composer/SavedCopyLine.tsx.

//!
//! CDXC:SessionChat 2026-12-24 DECISION:
//! User: "I really don't like seeing wrong pills appear in the loading state. This is on the pills
//! bar above the chat box", "Please don't show me the pills at the bottom except the ones that are
//! true". While a chat is drawn from its saved copy, the strip leaves out every pill that says what
//! is going on now (counts, running work, waiting questions, switches): it was true when the copy
//! was saved, and may not be any more. They come with Ghostex's first answer. What can't have
//! changed since stays ([`true_from_a_copy`]), and so do the model, effort and account (2026-09-14
//! in session/presentation.rs). Supersedes the "and chips it had" part of the decision above.

use crate::document::SavedCopyNotice;
use crate::state::{ChatContext, ChatState};

/// How long a saved copy is shown before the line says it is loading: a chat that answers in that
/// time (most do, in a fraction of a second) never shows the line at all.
pub const SAVED_COPY_UPDATING_DELAY_MS: f64 = 1_000.0;
/// How long the chat waits for Ghostex before the line says the copy may be out of date.
pub const SAVED_COPY_BUSY_DELAY_MS: f64 = 10_000.0;

pub const SAVED_COPY_STAGE_UPDATING: &str = "updating";
pub const SAVED_COPY_STAGE_BUSY: &str = "busy";

/// The line for this moment, or `None` while the chat is live or the copy has only just painted.
pub fn notice(state: &ChatState, context: &ChatContext) -> Option<SavedCopyNotice> {
    let since = state.messages.saved_copy_since_ms?;
    let elapsed = context.now_ms - since;
    if elapsed >= SAVED_COPY_BUSY_DELAY_MS {
        return Some(SavedCopyNotice {
            stage: SAVED_COPY_STAGE_BUSY.to_string(),
            title: "Ghostex is busy, so this may be out of date.".to_string(),
            action: "Try now".to_string(),
        });
    }
    (elapsed >= SAVED_COPY_UPDATING_DELAY_MS).then(|| SavedCopyNotice {
        stage: SAVED_COPY_STAGE_UPDATING.to_string(),
        title: "Loading".to_string(),
        action: String::new(),
    })
}

/// When the line next changes, for the timer that republishes it; `None` once it shows its last
/// stage or the chat is live.
pub fn next_change_ms(state: &ChatState, now_ms: f64) -> Option<f64> {
    let since = state.messages.saved_copy_since_ms?;
    [SAVED_COPY_UPDATING_DELAY_MS, SAVED_COPY_BUSY_DELAY_MS]
        .into_iter()
        .map(|delay| since + delay)
        .find(|at| *at > now_ms)
}

/// The chat now shows a copy it kept, not what Ghostex says.
pub fn painted(state: &mut ChatState, now_ms: f64) {
    state.messages.saved_copy_since_ms = Some(now_ms);
}

/// Whether what the chat shows is still its saved copy: true once, possibly not any more.
pub fn unconfirmed(state: &ChatState) -> bool {
    state.messages.saved_copy_since_ms.is_some()
}

/// Whether the strip shows this pill of the core's while the chat is [`unconfirmed`]: only pills
/// read from this device's own state rather than from the saved copy, so a new pill stays out until
/// someone decides it belongs here.
pub fn true_from_a_copy(pill_id: &str) -> bool {
    matches!(
        pill_id,
        crate::extras::chat_pills::STASHED_PILL | crate::extras::chat_extensions::EXTENSIONS_PILL
    )
}

/// The same for a document a renderer kept and shows again before the chat has one of its own (the
/// desktop's `native_chat/last_picture.rs`): it is a copy too.
pub fn leave_out_what_may_be_over(document: &mut serde_json::Value) {
    if let Some(pills) = document["chatPills"].as_array_mut() {
        pills.retain(|pill| pill["id"].as_str().is_some_and(true_from_a_copy));
    }
    if let Some(count) = document["openQuestions"].get_mut("pillCount") {
        *count = 0.into();
    }
}

/// Ghostex answered with the chat as it is now.
pub fn confirmed(state: &mut ChatState) {
    if state.messages.saved_copy_since_ms.take().is_some() {
        state.core.request_publish();
    }
}

/// Try now asked Ghostex again: the line says it is loading again, and waits its full time before
/// saying the copy may be out of date.
pub fn retried(state: &mut ChatState, now_ms: f64) {
    if state.messages.saved_copy_since_ms.is_some() {
        state.messages.saved_copy_since_ms = Some(now_ms - SAVED_COPY_UPDATING_DELAY_MS);
    }
}
