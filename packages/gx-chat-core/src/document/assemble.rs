//! How the document is put together: one call per port family, in a fixed order.
//!
//! Family a runs first and writes the session facts every other family reads; the other five then
//! write their own keys over that. No family writes a key another one owns, so each family's keys
//! can be changed and checked on their own.
//!
//! The order below is not a dependency chain: every family reads [`crate::state::ChatState`], not
//! the half-built document. It is fixed only so two runs of the same state produce the same bytes.

use crate::document::{Document, MinimapMarker, RowDetails, TranscriptItem};
use crate::state::{ChatContext, ChatState};
use crate::{composer, extras, menus, questions, session, transcript};

/// The whole document for this state.
pub fn assemble(state: &ChatState, context: &ChatContext) -> Document {
    assemble_with(state, context, &mut AssembleCache::default())
}

/// What one core keeps between documents: each part with the inputs it was built from, reused
/// while they hold, so an event that moves something else does not build it again.
#[derive(Clone, Debug, Default)]
pub struct AssembleCache {
    forms: Option<(
        crate::questions::forms::FormsInputs,
        crate::document::SharedForms,
    )>,
    board: Option<crate::extras::coordinator_board::KeptBoard>,
    dock: Option<crate::extras::work_cards::KeptDock>,
    inbox_past: Option<crate::extras::inbox_search::KeptPast>,
    question_list: Option<crate::questions::open_questions::KeptList>,
    turns: Option<crate::extras::work_cards::KeptTurns>,
    work: Option<crate::extras::work_cards::KeptWork>,
    work_ask_tags: Option<(
        crate::questions::forms::CardTags,
        crate::document::SharedValue,
    )>,
    question_states: Option<crate::document::SharedValue>,
    reply_cards: Option<crate::extras::reply_cards::KeptReplyCards>,
    model_menu: Option<crate::menus::picker::document::KeptModelMenu>,
    quiet: Option<crate::transcript::quiet_view::KeptQuiet>,
    reply_folds: Option<crate::transcript::reply_folds::KeptFolds>,
    transcript: Option<crate::transcript::document::KeptTranscript>,
    async_questions: Option<crate::questions::async_controller::KeptAsyncQuestions>,
    /// The screen mask the kept work cards and dock were built under
    /// (`transcript::screen_mask::mask_key`).
    screen_mask: Option<u64>,
    /// The masked copies of the shared parts (`transcript::screen_mask::mask_document`).
    masked: crate::transcript::screen_mask::MaskedParts,
}

/// [`assemble`], reusing what `cache` kept: the same document, built once per change of inputs.
pub fn assemble_with(
    state: &ChatState,
    context: &ChatContext,
    cache: &mut AssembleCache,
) -> Document {
    if composer::page_box::is_page_box(state) {
        return composer::page_box::document(state, context);
    }
    let mut document = Document::default();
    // Broadcast mode turned on or off: the kept work cards and dock hold the other words.
    let screen_mask = crate::transcript::screen_mask::mask_key(state);
    if cache.screen_mask != screen_mask {
        cache.screen_mask = screen_mask;
        cache.work = None;
        cache.dock = None;
        cache.board = None;
        cache.masked = Default::default();
    }
    session::document(state, context, &mut document);
    transcript::document_with(state, context, &mut document, &mut cache.transcript);
    questions::document_with(state, context, &mut document, &mut cache.async_questions);
    // A failed message carries its own card, so the notice that stood for it is not drawn too
    // (CDXC:SessionChat 2026-11-13 in composer/delivery_card.rs).
    let (delivery_cards, taken_over) = crate::composer::delivery_card::project(state);
    if taken_over.is_some() && document.send_failure_card_prompt_id == taken_over {
        document.notice_visible = false;
        document.send_failure_card_prompt_id = None;
    }
    document.delivery_cards = delivery_cards;
    document.question_forms = crate::questions::forms::project_kept(state, &mut cache.forms);
    // One walk of the chat for everything built from its turns (`work_cards::turns`).
    let turns = crate::extras::work_cards::turns_for_work_kept(state, &mut cache.turns);
    let turns_slice = turns.as_deref().map_or(&[][..], Vec::as_slice);
    let (work_cards, open_asks) =
        crate::extras::work_cards::project_kept(state, context, &mut cache.work, turns_slice);
    document.work_cards = ghostex_gx_protocol::Tri::Value(work_cards);
    let work_dock =
        crate::extras::work_cards::dock_kept(state, context, &mut cache.dock, turns_slice);
    document.open_questions = crate::questions::open_questions::project_with(
        state,
        context,
        &mut cache.question_list,
        &open_asks,
        crate::questions::open_questions::inbox_asks(&work_dock),
    );
    document.work_dock = ghostex_gx_protocol::Tri::Value(work_dock.clone());
    if let Some(past) = crate::extras::inbox_search::past_kept(
        state,
        context,
        cache.question_list.as_ref().map(|(_, list, _)| list),
        &mut cache.inbox_past,
    ) {
        document.inbox_past = ghostex_gx_protocol::Tri::Value(past);
    }
    document.work_asks_settled =
        ghostex_gx_protocol::Tri::Value(crate::extras::work_cards::settled_asks(state, context));
    document.work_ask_tags = ghostex_gx_protocol::Tri::Value(work_ask_tags(state, cache));
    document.question_states = ghostex_gx_protocol::Tri::Value(question_states(state, cache));
    document.reply_cards = ghostex_gx_protocol::Tri::Value(
        crate::extras::reply_cards::project_kept(state, context, &mut cache.reply_cards),
    );
    composer::document(state, context, &mut document);
    menus::document_with(state, context, &mut document, &mut cache.model_menu);
    // The offline computer and the held messages are dock rows, once both are known.
    crate::extras::dock_stack::add(state, &mut document);
    crate::questions::usage_mark::add(state, context, &mut document);
    let board = crate::extras::coordinator_board::project_kept_with_dock(
        state,
        context,
        &mut cache.board,
        turns_slice,
        Some(&work_dock),
    );
    extras::document_with_board(state, context, &mut document, board);
    crate::read_aloud::document(state, context, &mut document);
    crate::announcements::document(state, &mut document);
    document.reply_folds = crate::transcript::reply_folds::document(
        state,
        context,
        document
            .relayed_approvals
            .value()
            .unwrap_or(&serde_json::Value::Null),
        &mut cache.reply_folds,
    );
    // After the work item lines and relayed approvals, which the quiet lines read.
    document.quiet_view = crate::transcript::quiet_view::document_kept(
        state,
        context,
        document
            .work_cards
            .value()
            .map(|cards| &**cards)
            .unwrap_or(&serde_json::Value::Null),
        document
            .relayed_approvals
            .value()
            .unwrap_or(&serde_json::Value::Null),
        document.reply_folds.as_ref().map(|folds| folds.until),
        &mut cache.quiet,
    );
    if screen_mask.is_some() {
        crate::transcript::screen_mask::mask_document(&mut document, &mut cache.masked);
    }
    document
}

/// The document's `workAskTags`, read again only when the coordinator threads moved.
fn work_ask_tags(state: &ChatState, cache: &mut AssembleCache) -> crate::document::SharedValue {
    if let Some((tags, value)) = cache.work_ask_tags.as_mut() {
        if tags.matches(state) {
            return value.clone();
        }
    }
    let tags = crate::questions::forms::CardTags::of(state);
    let value = crate::document::SharedValue::from(serde_json::json!(tags.tags()));
    cache.work_ask_tags = Some((tags, value.clone()));
    value
}

/// The document's `questionStates`, the same shared value while no question moved.
fn question_states(state: &ChatState, cache: &mut AssembleCache) -> crate::document::SharedValue {
    let states = crate::questions::answer_pills::question_states(state);
    if let Some(kept) = cache.question_states.as_ref() {
        if **kept == states {
            return kept.clone();
        }
    }
    let value = crate::document::SharedValue::from(states);
    cache.question_states = Some(value.clone());
    value
}

/// The parts of a frame that do not ride inside the document.
///
/// They are produced whole here; turning them into splices against what the host last saw is
/// family a's, in [`crate::ChatCore`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrameParts {
    /// The main transcript list. Family b. The projection's own list, shared rather than copied.
    pub items: std::sync::Arc<crate::transcript::items::TranscriptItems>,
    /// The open subagent's transcript. Family f.
    pub subagent_items: Vec<TranscriptItem>,
    /// The minimap rail. Family f.
    pub minimap: Vec<MinimapMarker>,
    /// Details for the rows the renderer draws open. Family b.
    pub row_details: RowDetails,
    /// One identity per entry of `items`, compared beside the value when the splice is cut.
    ///
    /// `take` compares items by object identity, and a completed turn's item is a new object
    /// whenever its `deferred` is a new object with the same value
    /// ([`crate::state::MessagesState::deferred_objects`]); every other field is reused by value.
    /// Zero for an item with no such reference.
    pub item_identities: Vec<u64>,
}

/// The object identity of one transcript item, beside its value.
///
/// `reuseItems` keeps an item only when every field is the same object. Two fields can be a new
/// object with the same value: a completed turn's `deferred` (the user message's own
/// `deferredWork`) and a PLACEHOLDER row, which is cached per message object until its backfill
/// batch runs. A fully projected row keeps its object across arrivals (the projection cache
/// compares by value), so it contributes nothing.
fn item_identity(state: &ChatState, item: &TranscriptItem) -> u64 {
    let placeholder = |message: &crate::document::ProjectedMessage| -> u64 {
        if message.get("pending").and_then(serde_json::Value::as_bool) != Some(true) {
            return 0;
        }
        message
            .get("id")
            .and_then(serde_json::Value::as_str)
            .and_then(|id| state.messages.message_objects.get(id))
            .copied()
            .unwrap_or_default()
    };
    // Order-sensitive, so two items whose parts moved in opposite directions still differ.
    let mix = |seed: u64, part: u64| seed.wrapping_mul(0x0100_0000_01b3).wrapping_add(part);
    match item {
        TranscriptItem::Message { message } => placeholder(message),
        TranscriptItem::CompletedWork {
            id,
            deferred,
            work,
            artifacts,
            final_message,
            ..
        } => {
            let deferred = deferred
                .as_ref()
                .and_then(|_| state.messages.deferred_objects.get(id))
                .copied()
                .unwrap_or_default();
            work.iter()
                .chain(artifacts.iter())
                .chain(final_message.iter())
                .fold(deferred, |seed, row| mix(seed, placeholder(row)))
        }
        TranscriptItem::GroupedWork { work, turns, .. } => {
            let seed = turns
                .iter()
                .filter(|turn| turn.deferred.is_some())
                .map(|turn| {
                    state
                        .messages
                        .deferred_objects
                        .get(&turn.id)
                        .copied()
                        .unwrap_or_default()
                })
                .fold(0, mix);
            let seed = work
                .iter()
                .fold(seed, |seed, row| mix(seed, placeholder(row)));
            turns.iter().fold(seed, |seed, turn| {
                turn.artifacts
                    .iter()
                    .chain(turn.final_message.iter())
                    .fold(seed, |seed, row| mix(seed, placeholder(row)))
            })
        }
        TranscriptItem::Unknown(_) => 0,
    }
}

/// Everything a frame carries beside the document.
pub fn frame_parts(state: &ChatState, context: &ChatContext) -> FrameParts {
    frame_parts_with_items(
        state,
        context,
        transcript::rows::rows_shared(state, context),
    )
}

/// [`frame_parts`] around a transcript list the caller already holds, which is the projection's
/// current one whenever it did not rebuild since.
pub fn frame_parts_with_items(
    state: &ChatState,
    context: &ChatContext,
    items: std::sync::Arc<crate::transcript::items::TranscriptItems>,
) -> FrameParts {
    // A Live page's box draws no transcript.
    if composer::page_box::is_page_box(state) {
        return FrameParts::default();
    }
    let item_identities = items
        .iter()
        .map(|item| item_identity(state, item))
        .collect();
    FrameParts {
        items,
        item_identities,
        subagent_items: extras::subagent_rows(state, context),
        minimap: extras::markers(state, context),
        row_details: transcript::row_details(state, context),
    }
}
