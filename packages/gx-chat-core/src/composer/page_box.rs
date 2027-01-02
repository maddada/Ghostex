//! The chat box as a Live page's "Ask for changes" box.
//!
//! The app shows its real chat box for the chat that made the page, outside the page, in place of
//! the page's own text box. It runs a chat of its own beside the one on screen
//! (`StartConfig::page_box` names the page): the lists, the pills and the uploads are that chat's,
//! while the text is a draft of its own that no other device is offered, and Send hands the
//! finished text to the app ([`HANDED_OVER`]) instead of to the agent. The app sends it as the
//! page's change request (server/src/visual_pages/user_actions.rs), which reaches the agent through
//! the same send as a chat message, so gxserver expands Boosts, quotes and skills there as ever.
//!
//! CDXC:LivePages 2026-12-24 DECISION:
//! User: "in the ask for changes box for live pages please allow me to use all the tags and paste images/files like we can in the actual chat box".
//!
//! CDXC:LivePages 2026-12-24 WHY:
//! The page's HTML is written by an agent and is not trusted, so the box, its lists, its draft and its files stay in the app and the page is never given any of them. A page can ask for the box to open and nothing more. A slash command runs only as a whole message of its own, and a change request is a message about a page, so commands, the secret card and Side Chat are not offered here.

use serde_json::json;

use crate::action::UserAction;
use crate::composer::attaching;
use crate::composer::queue::DraftVersion;
use crate::composer::send::{start_or_wait, SendPhase};
use crate::composer::submission::SubmissionMode;
use crate::document::Document;
use crate::effect::Effect;
use crate::state::{ChatContext, ChatState, Submission};

/// The host action that carries the finished text: `{pageId, text, changeId}`.
pub const HANDED_OVER: &str = "pageChangeReady";

/// The app adds which chat it goes to.
pub const PLACEHOLDER: &str = "What should change?";

/// The page this chat box asks changes of; `None` for a chat's own box.
pub fn page_id(state: &ChatState) -> Option<&str> {
    state
        .session
        .boot_config
        .as_ref()
        .and_then(|config| config.page_box.as_deref())
        .filter(|id| !id.is_empty())
}

pub fn is_page_box(state: &ChatState) -> bool {
    page_id(state).is_some()
}

/// What a page box shows: the chat box's own fields, and nothing else of the chat (its cards, its
/// approvals, its dock, its working line). A field not named here is as in an empty document.
pub fn document(state: &ChatState, context: &ChatContext) -> Document {
    let mut whole = Document::default();
    crate::session::document(state, context, &mut whole);
    crate::composer::document(state, context, &mut whole);
    whole.composer_actions.summary = false;
    whole.composer_actions.note = false;
    whole.composer_actions.stash = false;
    whole.composer_actions.terminal = false;
    whole.composer_actions.files = false;
    Document {
        view: whole.view,
        status: whole.status,
        quote_pills: whole.quote_pills,
        issue_link_base: whole.issue_link_base,
        agent: whole.agent,
        agent_session_id: whole.agent_session_id,
        session_agent_id: whole.session_agent_id,
        attaching_messages: whole.attaching_messages,
        composer_placeholder: PLACEHOLDER.to_string(),
        submissions_received: whole.submissions_received,
        sends_taken: whole.sends_taken,
        composer_actions: whole.composer_actions,
        composer_row: whole.composer_row,
        suggestions: whole.suggestions,
        history_active: whole.history_active,
        pending_attachments: whole.pending_attachments,
        interaction: whole.interaction,
        ..Document::default()
    }
}

/// Send in a page box. What the chat on screen is doing (an approval, a queue, a sleeping agent)
/// never holds it: gxserver delivers a change request when the agent can take it.
pub fn submit(
    state: &mut ChatState,
    context: &ChatContext,
    action: &UserAction,
    version: Option<DraftVersion>,
    named: Option<String>,
) -> Vec<Effect> {
    let typed = action
        .param("text")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default();
    let (text, stand_in) = crate::composer::upload_tokens::strip_upload_tokens(typed);
    let caret = stand_in.or_else(|| {
        action
            .param("caret")
            .and_then(serde_json::Value::as_u64)
            .map(|caret| caret as usize)
    });
    let text = crate::composer::skill_invocation::pill_typed_skills(
        &text,
        state.composer.sources.skills.as_deref().unwrap_or_default(),
        state.session.agent.as_deref(),
    )
    .unwrap_or(text);
    let attaching = attaching::claim(state, context, &text, caret);
    if text.trim().is_empty() && attaching.is_none() {
        return Vec::new();
    }
    state.composer.draft_attachment_count = 0;
    let mut phases = vec![
        SendPhase::WriteDraft,
        SendPhase::FlushDraft,
        SendPhase::HandOver,
        SendPhase::MarkSubmitted,
    ];
    if attaching.is_some() {
        phases.insert(0, SendPhase::AwaitAttachments);
    }
    let pairing = crate::session::computer::pairing(state);
    start_or_wait(
        state,
        context,
        Submission {
            text,
            version,
            mode: SubmissionMode::Send,
            cancelled: false,
            image_paths: Vec::new(),
            phases,
            request: None,
            storage: None,
            pending_id: None,
            marker: None,
            refresh_after_send: false,
            handoff: false,
            awaiting_gate: false,
            // Nothing is drawn: this chat's transcript is not shown.
            drawn: true,
            send_request_id: named
                .or_else(|| (context.random_ids[0] != 0).then(|| context.random_id(0))),
            interrupt: false,
            draft_unsaved: true,
            typed: None,
            auto_compact: false,
            attaching,
            retry: None,
            slow: false,
            unanswered_since: None,
            sent_at_ms: context.now_millis(),
            tried: false,
            past_held: false,
            resend: false,
            unsend: None,
            start_paused: false,
            pairing,
        },
    )
}

/// The app takes the text from here (`SendPhase::HandOver`).
pub fn hand_over(state: &ChatState, submission: &Submission) -> Effect {
    Effect::HostAction {
        action: HANDED_OVER.to_string(),
        params: Box::new(json!({
            "pageId": page_id(state),
            "text": submission.text,
            "changeId": submission.send_request_id,
        })),
    }
}
