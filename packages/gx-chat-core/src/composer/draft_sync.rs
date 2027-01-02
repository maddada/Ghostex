//! Drafts across devices: the draft another client saved, offered to this composer, and this
//! composer's own draft pushed to gxserver while the user types.
//!
//! CDXC:Drafts 2026-09-25 DECISION:
//! User: "if have start on my pc then on this android app i don't see the draft text or Can press a
//! button to see it". A composer draft saved on one device is offered on every other device that
//! shows the same chat, through the "Another saved draft is available" bar with Use and Dismiss,
//! and every composer pushes its draft to gxserver once typing pauses instead of only when the
//! field loses focus. The offer was the React composer's `shouldOfferSessionChatDraft` effect
//! (`packages/core-ui/chat/session-chat-composer.tsx`), which neither the TypeScript native host
//! nor this core had ported: gxserver delivered the draft on every read and frame, the core folded
//! it into `draft.synced`, and no rule ever turned it into an offer, so no native chat (desktop,
//! web or phone) could show a draft typed elsewhere.

use serde_json::{json, Value};

use crate::composer::queue::{is_newer_draft_stamp, should_offer_draft, DraftVersion, SyncedDraft};
use crate::document::IncomingDraft;
use crate::effect::Effect;
use crate::jsnum::js_number_of;
use crate::state::{ChatContext, ChatState};
use crate::wire::ChatRpcMethod;

/// The timer that pushes the draft once typing pauses.
pub const DRAFT_PUSH_TIMER: &str = "composer.draftPush";

/// How long typing must pause before the draft is pushed.
///
/// CDXC:Drafts 2026-09-25 WHY:
/// React pushed after every rendered edit. The phone reaches gxserver through one SSH exec per
/// call, so a short pause stands in for "every edit" without an exec per keystroke; a blur still
/// pushes at once.
///
/// CDXC:SessionSleep 2026-12-28 WHY:
/// The first character of a message is pushed without the pause: gxserver starts a sleeping chat's agent when its draft is saved (server/src/session_draft_start.rs), and someone who types a short message without pausing would otherwise send it before that start had begun.
pub const DRAFT_PUSH_IDLE_MS: f64 = 1_000.0;

/// What the cross-device draft rules remember between events.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DraftSyncState {
    /// The `session.synced_draft_revision` the offer rule last ran for, so it runs once per new
    /// synced draft, which is when the React effect on `[syncedDraft]` re-ran.
    pub seen_revision: u64,
    /// `lastHandledDraftAtRef`: the newest synced stamp this composer offered and had answered, or
    /// ignored because there was nothing to offer. An older or equal stamp is never offered again.
    pub last_handled_at: Option<String>,
    /// The stamp of the synced draft `incoming_draft` is offering, or `None` when the bar shows a
    /// terminal handoff's conflict (or nothing), which this rule neither withdraws nor answers.
    pub offered_at: Option<String>,
    /// The last edit, waiting for the pause, with the draft version it was typed under.
    pub pending_push: Option<(String, Value)>,
    /// The synced draft's content the rule last ran for, so a voice draft that replaces it can tell
    /// that the composer holds nothing gxserver does not already keep in Recovered.
    pub last_synced_content: Option<String>,
}

/// The `originClientId` gxserver's voice agent saves its drafts under
/// (`server/src/voice_agent/tools.rs`, `VOICE_DRAFT_CLIENT_ID`).
pub const VOICE_DRAFT_CLIENT_ID: &str = "gxserver-voice-agent";

/// The `originClientId` of the unsent text of a chat that moved to another project or computer
/// (`server/src/session_chat_draft_versions.rs`, `MOVED_DRAFT_CLIENT_ID`): it was in this chat's
/// box before, so an empty box takes it.
pub const MOVED_DRAFT_CLIENT_ID: &str = "gxserver-chat-move";

/// The `originClientId` of the unsent text gxserver brings along when a closed chat is opened
/// again (`server/src/session_chat_draft_versions.rs`, `RESTORED_DRAFT_CLIENT_ID`).
pub const RESTORED_DRAFT_CLIENT_ID: &str = "gxserver-restore";

/// The `originClientId` of a prompt Ghostex prepares for the user to change and send
/// (`server/src/accounts/reset_asks/plan.rs`, `PREPARED_DRAFT_CLIENT_ID`).
pub const PREPARED_DRAFT_CLIENT_ID: &str = "gxserver-prepared";

/// `editDraft`: the edit's identity becomes the local version the offer compares against, and the
/// push waits for typing to pause.
pub fn edited(state: &mut ChatState, text: &str, version: Option<&Value>, context: &ChatContext) {
    let Some(version) = version.filter(|version| version.is_object()) else {
        return;
    };
    if let Ok(parsed) = serde_json::from_value::<DraftVersion>(version.clone()) {
        state.composer.version = Some(parsed);
    }
    if !state.composer.boot_read
        || !state.composer.transport.set_draft
        || crate::composer::page_box::is_page_box(state)
    {
        return;
    }
    // Text that looks like a key is never saved as a draft (`keeps_out_of_drafts`).
    if keeps_out_of_drafts(text) || crate::composer::kept_pictures::local_draft(state, text) {
        cancel_pending_push(state);
        return;
    }
    // The first character goes at once: gxserver starts a sleeping chat on it. Not while a send is
    // on its way, whose own save would swallow it (`push_after_pause`).
    let begins = state.composer.text.trim().is_empty()
        && !text.trim().is_empty()
        && state.composer.submitting.is_none();
    state.composer.draft_sync.pending_push = Some((text.to_string(), version.clone()));
    state.core.timers.arm(
        DRAFT_PUSH_TIMER,
        context.now_ms,
        if begins { 0.0 } else { DRAFT_PUSH_IDLE_MS },
    );
}

/// Whether `text` stays out of the draft gxserver keeps (for other devices and its Recovered list,
/// and the desktop's recovery checkpoint and save outbox row, which it writes only for that save,
/// `gx_chat/saves.rs`): while it holds a key or what is left of one (`has_key_fragment`). This
/// client's own stored draft keeps the text with those parts masked instead (`edit_draft`).
///
/// CDXC:Secrets 2026-11-19 WHY:
/// A key pasted into the chat box by mistake was saved as the session's draft a second after typing paused, before the warning at Send (`secret_like.rs`) could stop it, so it reached gxserver, every other device's draft offer and the local recovery records. While the text holds a key, or a piece of one left while it is deleted, it is not saved to gxserver; a masked copy is not saved there either, because gxserver keeps each draft revision's text and refuses a send (and files a conflict in Recovered with the new text) when that revision is saved again with different text. A Send the user confirms carries the text itself.
pub fn keeps_out_of_drafts(text: &str) -> bool {
    crate::composer::secret_like::has_key_fragment(text)
}

/// The chat's computer takes drafts again after a time over a link that doesn't carry them: what
/// was typed meanwhile is pushed after the usual pause. `true` when there is something to push.
pub fn carried_again(state: &mut ChatState, now_ms: f64) -> bool {
    let text = state.composer.text.clone();
    let version = state.composer.version.as_ref();
    let Some(version) = version.and_then(|version| serde_json::to_value(version).ok()) else {
        return false;
    };
    if text.trim().is_empty()
        || !state.composer.boot_read
        || crate::composer::page_box::is_page_box(state)
        || keeps_out_of_drafts(&text)
        || crate::composer::kept_pictures::local_draft(state, &text)
        || already_synced(state, &version)
    {
        return false;
    }
    state.composer.draft_sync.pending_push = Some((text, version));
    state
        .core
        .timers
        .arm(DRAFT_PUSH_TIMER, now_ms, DRAFT_PUSH_IDLE_MS);
    true
}

/// Drops the push waiting for the pause: a blur save, a send or a handoff carries the text itself.
pub fn cancel_pending_push(state: &mut ChatState) {
    state.composer.draft_sync.pending_push = None;
    state.core.timers.cancel(DRAFT_PUSH_TIMER);
}

/// `pushDraft`: one `setSessionChatDraft`, whose answer `settle_draft_push` folds back onto the
/// synced draft. Any push supersedes the one waiting for the pause.
pub fn push(state: &mut ChatState, content: &str, version: Value) -> Effect {
    cancel_pending_push(state);
    let request_id = state.core.allocate_request_id();
    state.composer.draft_pushes.push(request_id);
    Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::SetSessionChatDraft,
        params: Box::new(json!({
            "clientId": state.identity.client_id,
            "content": content,
            "draftVersion": version,
        })),
    }
}

/// Use or Dismiss on the bar: the offered stamp is handled, so only a newer save offers again.
pub fn answered(state: &mut ChatState) {
    if let Some(at) = state.composer.draft_sync.offered_at.take() {
        state.composer.draft_sync.last_handled_at = Some(at);
    }
}

/// Family d's settle for the two rules: the push after a pause, and the offer of a new synced
/// draft.
pub fn settle(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    let mut effects = push_after_pause(state);
    effects.extend(offer_synced_draft(state, context));
    effects
}

/// The pause timer fired: push the last edit unless something newer already carried it.
fn push_after_pause(state: &mut ChatState) -> Vec<Effect> {
    if !state.core.timer_fired(DRAFT_PUSH_TIMER) {
        return Vec::new();
    }
    let Some((text, version)) = state.composer.draft_sync.pending_push.take() else {
        return Vec::new();
    };
    // A send in flight pushes its own final revision before it delivers.
    if state.composer.submitting.is_some() || already_synced(state, &version) {
        return Vec::new();
    }
    vec![push(state, &text, version)]
}

/// gxserver already holds this identity at this revision or a later one.
fn already_synced(state: &ChatState, version: &Value) -> bool {
    let Some(synced) = state
        .session
        .synced_draft
        .as_ref()
        .and_then(|draft| draft.get("version"))
    else {
        return false;
    };
    let same_identity = synced.get("draftId").and_then(Value::as_str).is_some()
        && synced.get("draftId") == version.get("draftId");
    same_identity
        && js_number_of(synced.get("revision")).unwrap_or(0.0)
            >= js_number_of(version.get("revision")).unwrap_or(f64::INFINITY)
}

/// The React composer's effect on `[draftClientId, syncedDraft]`, from the boot read on: another
/// client's newer, non-empty draft that differs from what is typed here is offered, never written
/// over the field; anything else withdraws this rule's offer and counts as handled. Two rules run
/// first: this composer's draft sent from elsewhere clears it, and a voice draft or a restored
/// chat's own text that loses nothing typed here goes straight into the field.
fn offer_synced_draft(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    // Before the boot read the client id and the local draft identity are unknown, so every draft
    // would look foreign. The revision is left unseen, so the rule runs once the read lands.
    // The chat's own saved draft is not a page box's.
    if !state.composer.boot_read || crate::composer::page_box::is_page_box(state) {
        return Vec::new();
    }
    let revision = state.session.synced_draft_revision;
    if state.composer.draft_sync.seen_revision == revision {
        return Vec::new();
    }
    state.composer.draft_sync.seen_revision = revision;
    let Some(incoming) = state
        .session
        .synced_draft
        .as_ref()
        .and_then(|draft| serde_json::from_value::<SyncedDraft>((**draft).clone()).ok())
    else {
        return Vec::new();
    };
    // `if (pendingDraftTransfersRef.current > 0) return;`: a send or handoff is moving this
    // composer's text right now, so the field is not what the comparison below should read.
    if state.composer.submitting.is_some() {
        return Vec::new();
    }
    let previous_content = state
        .composer
        .draft_sync
        .last_synced_content
        .replace(incoming.content.clone());
    if let Some(effects) = clear_sent_elsewhere(state, context, &incoming) {
        return effects;
    }
    if let Some(effects) = adopt_gxserver_draft(state, context, &incoming, previous_content) {
        return effects;
    }
    let offer = should_offer_draft(
        Some(&incoming),
        &state.identity.client_id,
        state.composer.draft_sync.last_handled_at.as_deref(),
        &state.composer.text,
        state.composer.version.as_ref(),
    );
    if offer {
        state.composer.incoming_draft = Some(IncomingDraft {
            content: incoming.content,
            version: match incoming.version.map(serde_json::to_value) {
                Some(Ok(version)) => ghostex_gx_protocol::Tri::Value(version),
                _ => ghostex_gx_protocol::Tri::Absent,
            },
            extra: Default::default(),
        });
        state.composer.draft_sync.offered_at = Some(incoming.updated_at);
        return Vec::new();
    }
    withdraw_and_handle(state, &incoming);
    Vec::new()
}

/// Withdraws this rule's offer and counts `incoming` as handled.
fn withdraw_and_handle(state: &mut ChatState, incoming: &SyncedDraft) {
    if state.composer.draft_sync.offered_at.take().is_some() {
        state.composer.incoming_draft = None;
    }
    if is_newer_draft_stamp(
        &incoming.updated_at,
        state.composer.draft_sync.last_handled_at.as_deref(),
    ) {
        state.composer.draft_sync.last_handled_at = Some(incoming.updated_at.clone());
    }
}

/// The revision this composer shows was sent by another client (the voice agent's "send it", or
/// a phone sending a draft typed here): gxserver's receipt covers it, so the field is cleared the
/// way a handoff that took this exact revision clears it. A later revision typed here stays.
///
/// CDXC:VoiceMode 2026-10-20 WHY:
/// No rule cleared a composer whose draft another client sent, so after the voice agent sent a draft the composer kept showing it, and Enter would have sent it a second time under a fresh identity (`unconsumed_version`).
fn clear_sent_elsewhere(
    state: &mut ChatState,
    context: &ChatContext,
    incoming: &SyncedDraft,
) -> Option<Vec<Effect>> {
    let local = state.composer.version.clone()?;
    let sent =
        incoming.consumed_drafts.iter().flatten().any(|receipt| {
            receipt.draft_id == local.draft_id && receipt.revision >= local.revision
        });
    if !sent || state.composer.text.trim().is_empty() {
        return None;
    }
    withdraw_and_handle(state, incoming);
    Some(empty_box(state, context, local))
}

/// The draft in the chat box, under the revision `local`, was sent: the field is cleared.
fn empty_box(state: &mut ChatState, context: &ChatContext, local: DraftVersion) -> Vec<Effect> {
    let record = crate::composer::storage::StoredDraftRecord {
        text: state.composer.text.clone(),
        updated_at: Some(context.now_millis() as f64),
        version: Some(local.clone()),
        submitted: true,
        parked: false,
    };
    state.composer.text = String::new();
    state.composer.stored_draft = Some(record.clone());
    vec![
        Effect::WriteStorage {
            key: crate::composer::storage::draft_key(&state.identity.session_key),
            value: Some(crate::composer::storage::encode_stored_draft(&record)),
            durable: false,
        },
        Effect::HostAction {
            action: "draftSubmitted".to_string(),
            params: Box::new(json!({"method": "handoff", "version": local})),
        },
    ]
}

/// A message on this device's record left the chat box under `sent`, and the app closed before its
/// draft was marked as sent (`composer/unsend.rs`, `record_first`): it is not in the box as well.
pub(crate) fn sent_before_closing(
    state: &mut ChatState,
    context: &ChatContext,
    sent: &DraftVersion,
) -> Vec<Effect> {
    let Some(local) = state.composer.version.clone() else {
        return Vec::new();
    };
    let same = local.draft_id == sent.draft_id && local.revision <= sent.revision;
    if !same || state.composer.text.trim().is_empty() {
        return Vec::new();
    }
    empty_box(state, context, local)
}

/// A draft the voice agent wrote, a prompt Ghostex prepared, one that moved here with its chat, or the text a restored chat was closed with, goes into the field, under its identity, when that loses nothing
/// typed here: the field is empty, the draft starts with what it holds (the agent added to it), or
/// it holds exactly the draft gxserver had before (the user told the agent to replace it, and
/// gxserver keeps the old text in Recovered). Anything else falls through to the offer bar.
///
/// CDXC:VoiceMode 2026-10-20 WHY:
/// The user asked for voice drafts that "sit there unsent so the user can review it" (the DECISION on `draft_prompt` in server/src/voice_agent/tools.rs). Behind "Another saved draft is available" the draft would not be sitting in the chat box, so a voice draft goes into every composer that shows the chat whenever no typed text is lost.
/// SEE-ALSO: server/src/voice_agent/tools.rs (`draft_prompt`, `send_draft`); the hosts' `draftReceived` arms (apps/desktop/src/app/native_chat/state.rs, apps/mobile/app/src/chat/rust/composer.ts).
fn adopt_gxserver_draft(
    state: &mut ChatState,
    context: &ChatContext,
    incoming: &SyncedDraft,
    previous_content: Option<String>,
) -> Option<Vec<Effect>> {
    let moved = incoming.origin_client_id == MOVED_DRAFT_CLIENT_ID;
    let by_gxserver = [
        VOICE_DRAFT_CLIENT_ID,
        MOVED_DRAFT_CLIENT_ID,
        RESTORED_DRAFT_CLIENT_ID,
        PREPARED_DRAFT_CLIENT_ID,
    ]
    .contains(&incoming.origin_client_id.as_str());
    if !by_gxserver || incoming.parked == Some(true) {
        return None;
    }
    let version = incoming.version.clone()?;
    let consumed = incoming.consumed_drafts.iter().flatten().any(|receipt| {
        receipt.draft_id == version.draft_id && receipt.revision >= version.revision
    });
    let current = state.composer.text.clone();
    if consumed
        || incoming.content.trim().is_empty()
        || incoming.content == current
        || !is_newer_draft_stamp(
            &incoming.updated_at,
            state.composer.draft_sync.last_handled_at.as_deref(),
        )
    {
        return None;
    }
    let loses_nothing = current.trim().is_empty()
        || !moved
            && (incoming.content.starts_with(&current)
                || previous_content.as_deref() == Some(current.as_str()));
    if !loses_nothing {
        return None;
    }
    withdraw_and_handle(state, incoming);
    let record = crate::composer::storage::StoredDraftRecord {
        text: incoming.content.clone(),
        updated_at: Some(context.now_millis() as f64),
        version: Some(version.clone()),
        submitted: false,
        parked: false,
    };
    state.composer.text = incoming.content.clone();
    state.composer.version = Some(version.clone());
    state.composer.stored_draft = Some(record.clone());
    Some(vec![
        Effect::WriteStorage {
            key: crate::composer::storage::draft_key(&state.identity.session_key),
            value: Some(crate::composer::storage::encode_stored_draft(&record)),
            durable: false,
        },
        Effect::HostAction {
            action: "draftReceived".to_string(),
            params: Box::new(json!({
                "content": incoming.content,
                "version": version,
                "previous": current,
            })),
        },
    ])
}
