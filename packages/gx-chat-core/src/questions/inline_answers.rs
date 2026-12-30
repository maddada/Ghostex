//! The reader's side of a one-click answer (`transcript/inline_answers.rs`): a click on one of the
//! answers under a question sends it, and Change lets the reader pick another after it went.
//!
//! A one-click question is a one-question form, so a first click is that form's send
//! (`forms::dispatch_answers`): the same `<ghostex-page-answers>` message, the same queued and
//! sending states, the same answers card. A form whose answers are on their way or arrived takes no
//! second click, so an answer never goes twice; every client reads the same state from the
//! transcript and the queue.
//!
//! A change follows the SessionChat 2026-11-05 DECISION in transcript/inline_answers.rs (Q1247 B):
//!   * answers still in Ghostex's queue are rewritten there (`updateSessionChatQueuedPrompt`);
//!   * answers the agent holds in its own queue are taken back out of it
//!     (`takeBackSessionChatQueuedMessage`, the queued bubble's Unsend) and the new pick
//!     goes in their place;
//!   * answers the agent already read stay, and the new pick goes after them with a note saying
//!     what it replaces (`"Q901 (note)": "Changed from Yes"`).

use std::collections::BTreeSet;

use serde_json::{json, Map, Value};

use crate::effect::Effect;
use crate::session::constants::PENDING_ID_PREFIX;
use crate::state::{ChatContext, ChatState};
use crate::transcript::question_forms::{answers_message, QuestionForm, NOTE_SUFFIX};
use crate::wire::{ChatRpcMethod, RpcOutcome};

/// A take-back in flight for a change: the answers that go once the old ones are out.
#[derive(Clone, Debug, PartialEq)]
pub struct InlineTakeBack {
    pub request_id: u64,
    pub form: String,
    /// What a change sends when the agent took the old answers already.
    pub correction: Value,
    /// What it sends once the old answers are out of the agent's queue.
    pub replacement: Value,
    /// The queued message text taken back, so other envelopes and prose around the target form stay intact.
    pub queued_text: String,
}

/// A pending or applied sibling-form update on a queued prompt.
#[derive(Clone, Debug, PartialEq)]
pub struct InlineQueueEdit {
    pub form: String,
    pub picked: String,
    pub previous_sent: Option<Value>,
    pub replacement: Value,
}

/// An in-flight update to a queued prompt in Ghostex's queue, with any queued sibling edits
/// serialized behind it and rollback state if the server refuses or detects a stale snapshot.
#[derive(Clone, Debug, PartialEq)]
pub struct InlineQueueUpdate {
    pub request_id: u64,
    pub prompt_id: String,
    pub initial_text: String,
    pub initial_updated_at: Option<String>,
    pub initial_version: Option<u64>,
    pub server_saw_change: bool,
    pub authoritative_text: String,
    /// Exact text sent in this update's RPC, used as base if the response omits `queue`.
    pub sent_text: String,
    pub updated_text: String,
    pub applied: Vec<InlineQueueEdit>,
    pub queued: Vec<InlineQueueEdit>,
}

/// What this client is doing with one-click answers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InlineAnswersState {
    /// The forms whose sent answer the reader asked to change: their other answers take a click.
    pub changing: BTreeSet<String>,
    pub take_back: Option<InlineTakeBack>,
    pub queue_updates: Vec<InlineQueueUpdate>,
    /// Sibling queued edits displaced while a prompt left Ghostex's queue or lost an envelope.
    pub deferred_edits: Vec<(String, String)>,
}

fn queued_pending_answer<'a>(state: &'a ChatState, form_id: &str) -> Option<&'a Value> {
    state
        .questions
        .inline_answers
        .queue_updates
        .iter()
        .rev()
        .find_map(|update| {
            update
                .queued
                .iter()
                .rev()
                .chain(update.applied.iter().rev())
                .find(|edit| edit.form == form_id)
                .map(|edit| &edit.replacement)
        })
}

/// The value the form's one question was answered with: any pending queued edit, the answers in
/// the transcript, then what this client sent.
fn sent_value(state: &ChatState, form: &QuestionForm) -> Option<String> {
    let key = &form.questions.first()?.key;
    queued_pending_answer(state, &form.id)
        .or_else(|| crate::questions::forms::received_answers(state, &form.id))
        .or_else(|| {
            let entry = state.questions.forms.get(&form.id)?;
            entry
                .sent
                .as_ref()
                .or(entry.send.as_ref().map(|send| &send.answers))
        })
        .and_then(|answers| answers.get(key))
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// The answers a pick sends: the question's key and the value.
fn answers_for(form: &QuestionForm, value: &str, changed_from: Option<&str>) -> Value {
    let key = form
        .questions
        .first()
        .map(|question| question.key.clone())
        .unwrap_or_default();
    let mut out = Map::new();
    out.insert(key.clone(), json!(value));
    if let Some(previous) = changed_from {
        out.insert(
            format!("{key}{NOTE_SUFFIX}"),
            json!(format!("Changed from {previous}")),
        );
    }
    Value::Object(out)
}

/// The id and full text of Ghostex's queued prompt that holds the form's answers, when one does.
fn ghostex_queued_prompt(state: &ChatState, id: &str) -> Option<(String, String)> {
    state
        .session
        .queue_prompts
        .as_ref()?
        .iter()
        .find_map(|prompt| {
            if prompt.get("state").and_then(Value::as_str) == Some("sending") {
                return None;
            }
            let text = prompt.get("text").and_then(Value::as_str)?;
            crate::transcript::page_answers::answers_page_ids(text)
                .iter()
                .any(|page_id| page_id == id)
                .then(|| {
                    prompt
                        .get("id")
                        .and_then(Value::as_str)
                        .map(|prompt_id| (prompt_id.to_string(), text.to_string()))
                })
                .flatten()
        })
}

fn patch_queued_prompt_text(
    state: &mut ChatState,
    prompt_id: &str,
    new_text: &str,
    expected_text: Option<&str>,
) {
    let Some(mut queue) = (*state.session.queue_prompts).clone() else {
        return;
    };
    let mut changed = false;
    for prompt in &mut queue {
        if prompt.get("id").and_then(Value::as_str) != Some(prompt_id)
            || prompt.get("state").and_then(Value::as_str) == Some("sending")
        {
            continue;
        }
        if expected_text
            .is_some_and(|expected| prompt.get("text").and_then(Value::as_str) != Some(expected))
        {
            continue;
        }
        if let Some(object) = prompt.as_object_mut() {
            object.insert("text".to_string(), Value::String(new_text.to_string()));
            changed = true;
        }
    }
    if changed {
        *state.session.queue_prompts = Some(queue);
        state.messages.new_composition_identity();
    }
}

fn defer_edit(deferred: &mut Vec<(String, String)>, form: &str, picked: &str) {
    if let Some(existing) = deferred.iter_mut().find(|(id, _)| id == form) {
        existing.1 = picked.to_string();
    } else {
        deferred.push((form.to_string(), picked.to_string()));
    }
}

/// Rebuilds composed rows and transcript answers mid-turn before re-dispatching displaced edits
/// so `open` and `sent_value` read the rolled-back state instead of stale optimistic caches.
fn refresh_view(state: &mut ChatState, context: &ChatContext) {
    crate::session::before_compose(state, context);
    let working = crate::session::working::is_working(state);
    crate::session::composition::compose_cached(state, None, working);
    crate::transcript::rows::refresh(state, context);
}

pub(crate) fn has_pending_queue_updates(state: &ChatState) -> bool {
    !state.questions.inline_answers.queue_updates.is_empty()
}

pub(crate) fn authoritative_prompt_text(state: &ChatState, prompt_id: &str) -> Option<String> {
    state
        .questions
        .inline_answers
        .queue_updates
        .iter()
        .rfind(|update| update.prompt_id == prompt_id)
        .map(|update| update.authoritative_text.clone())
}

fn server_queue_slice(state: &ChatState) -> Option<&[Value]> {
    state
        .session
        .server_queue_prompts
        .as_deref()
        .or(state.session.queue_prompts.as_deref())
}

fn prompt_by_id<'a>(queue: &'a [Value], prompt_id: &str) -> Option<&'a Value> {
    queue
        .iter()
        .find(|prompt| prompt.get("id").and_then(Value::as_str) == Some(prompt_id))
}

fn server_queued_prompt_info(
    state: &ChatState,
    prompt_id: &str,
) -> Option<(String, Option<String>, Option<u64>)> {
    let prompt = prompt_by_id(server_queue_slice(state)?, prompt_id)?;
    if prompt.get("state").and_then(Value::as_str) == Some("sending") {
        return None;
    }
    let text = prompt.get("text").and_then(Value::as_str)?.to_string();
    let updated_at = prompt
        .get("updatedAt")
        .and_then(Value::as_str)
        .map(str::to_string);
    let version = prompt.get("version").and_then(Value::as_u64);
    Some((text, updated_at, version))
}

fn server_queued_prompt_text_by_id(state: &ChatState, prompt_id: &str) -> Option<String> {
    server_queued_prompt_info(state, prompt_id).map(|(text, _, _)| text)
}

fn merge_ack_prompt_into_queue(queue: &mut [Value], prompt_id: &str, ack_prompt: &Value) -> bool {
    if let Some(existing) = queue
        .iter_mut()
        .find(|row| row.get("id").and_then(Value::as_str) == Some(prompt_id))
    {
        *existing = ack_prompt.clone();
        true
    } else {
        false
    }
}

fn remove_prompt_by_id(queue: &mut Vec<Value>, prompt_id: &str) -> bool {
    let before = queue.len();
    queue.retain(|row| row.get("id").and_then(Value::as_str) != Some(prompt_id));
    queue.len() != before
}

fn ack_queue_is_fresh(
    state: &ChatState,
    update: &InlineQueueUpdate,
    ack_queue: &[Value],
    ack_queue_version: Option<u64>,
) -> bool {
    if let (Some(current_qv), Some(ack_qv)) =
        (state.session.server_queue_version, ack_queue_version)
    {
        if ack_qv < current_qv {
            return false;
        }
    }
    let Some(current) = server_queue_slice(state) else {
        return true;
    };
    let ack_prompt = prompt_by_id(ack_queue, &update.prompt_id);
    let current_prompt = prompt_by_id(current, &update.prompt_id);
    if ack_prompt
        .is_some_and(|prompt| prompt.get("state").and_then(Value::as_str) != Some("sending"))
        && current_prompt
            .is_none_or(|prompt| prompt.get("state").and_then(Value::as_str) == Some("sending"))
    {
        return false;
    }
    let ack_version = ack_prompt.and_then(|prompt| prompt.get("version").and_then(Value::as_u64));
    let current_version =
        current_prompt.and_then(|prompt| prompt.get("version").and_then(Value::as_u64));
    if let (Some(current_v), Some(ack_v)) = (current_version, ack_version) {
        return ack_v >= current_v;
    }
    if ack_prompt.is_none() {
        if let (Some(current_qv), Some(ack_qv)) =
            (state.session.server_queue_version, ack_queue_version)
        {
            if ack_qv >= current_qv {
                return true;
            }
        }
        return !update.server_saw_change;
    }
    let ack_text = ack_prompt.and_then(|prompt| prompt.get("text").and_then(Value::as_str));
    if (update.server_saw_change || update.authoritative_text != update.initial_text)
        && ack_text != Some(update.authoritative_text.as_str())
    {
        return false;
    }
    let ack_prompt_ms = ack_prompt.and_then(|prompt| {
        crate::session::startup_sends::parse_iso_ms(prompt.get("updatedAt").and_then(Value::as_str))
    });
    let current_prompt_ms = current_prompt.and_then(|prompt| {
        crate::session::startup_sends::parse_iso_ms(prompt.get("updatedAt").and_then(Value::as_str))
    });
    if let (Some(current_ms), Some(ack_ms)) = (current_prompt_ms, ack_prompt_ms) {
        if current_ms > ack_ms {
            return false;
        }
    }
    true
}

fn run_or_defer_edits(
    state: &mut ChatState,
    context: &ChatContext,
    edits: Vec<(String, String)>,
) -> Vec<Effect> {
    if edits.is_empty() {
        return Vec::new();
    }
    if state.questions.inline_answers.take_back.is_none() {
        refresh_view(state, context);
    }
    let mut effects = Vec::new();
    for (form, picked) in edits {
        if state.questions.inline_answers.take_back.is_some() {
            defer_edit(
                &mut state.questions.inline_answers.deferred_edits,
                &form,
                &picked,
            );
        } else {
            effects.extend(answer(state, context, &form, &picked, "", true));
        }
    }
    effects
}

/// Syncs in-flight queue updates when an authoritative server queue frame arrives, keeping
/// server truth separate from optimistic overlays and re-applying pending picks onto display rows.
pub(crate) fn on_server_queue_prompts(state: &mut ChatState) {
    if state.questions.inline_answers.queue_updates.is_empty() {
        return;
    }
    let mut updates = std::mem::take(&mut state.questions.inline_answers.queue_updates);
    let mut patches: Vec<(String, String)> = Vec::new();
    for update in &mut updates {
        let Some((server_text, server_updated_at, server_version)) =
            server_queued_prompt_info(state, &update.prompt_id)
        else {
            update.server_saw_change = true;
            continue;
        };
        if server_text != update.initial_text
            || server_updated_at != update.initial_updated_at
            || server_version != update.initial_version
        {
            update.server_saw_change = true;
        }
        update.authoritative_text = server_text.clone();
        // Re-apply optimistic pending edits onto `queue_prompts` (never `server_queue_prompts`):
        // include `applied` while the server row has not changed, and always layer `queued` edits.
        let apply_applied = !update.server_saw_change && server_text == update.initial_text;
        let pending_edits = if apply_applied {
            update.applied.iter().chain(update.queued.iter())
        } else {
            [].iter().chain(update.queued.iter())
        };
        let mut rebuilt = server_text;
        let mut any_overlay = false;
        for edit in pending_edits {
            let Some(form) = crate::questions::forms::form(state, &edit.form) else {
                continue;
            };
            let new_envelope = answers_message(form, &edit.replacement);
            if let Some(replaced) = crate::transcript::page_answers::replace_page_answers_envelope(
                &rebuilt,
                &edit.form,
                &new_envelope,
            ) {
                rebuilt = replaced;
                any_overlay = true;
            }
        }
        update.updated_text = rebuilt.clone();
        if any_overlay {
            patches.push((update.prompt_id.clone(), rebuilt));
        }
    }
    state.questions.inline_answers.queue_updates = updates;
    for (prompt_id, text) in patches {
        patch_queued_prompt_text(state, &prompt_id, &text, None);
    }
}

/// The text of the message the agent holds in its own queue with the form's answers, when it does.
fn agent_queued_text(state: &ChatState, id: &str) -> Option<(String, String)> {
    let takeable = crate::composer::queue_take_back::takeable_ids(state);
    state.messages.composed.iter().find_map(|message| {
        if !takeable.contains(&message.id) {
            return None;
        }
        let text = crate::transcript::prose::prose_markdown(&message.blocks);
        crate::transcript::page_answers::answers_page_ids(&text)
            .iter()
            .any(|page_id| page_id == id)
            .then(|| (message.id.clone(), text))
    })
}

/// The tag a one-click form asks, when `form` is one.
fn inline_tag(form: &QuestionForm) -> Option<&str> {
    let question = form
        .questions
        .first()
        .filter(|_| form.inline && form.questions.len() == 1)?;
    (!question.tag.is_empty()).then_some(question.tag.as_str())
}

/// The one-click forms in the transcript that ask the same tag as `id`, oldest first: the copies of
/// a question the agent asked again. Just `id` when it is no one-click question in the transcript.
///
/// CDXC:SessionChat 2026-11-05 DECISION:
/// User, of an unanswered one-click question drawn as Withdrawn after the coordinator asked the same tag again: a question is Withdrawn only once a ```questions block's `"withdraw"` names it; asking it again never withdraws it. Every copy of a tag stays live and acts as one question: a click on any copy answers the newest copy (the one the ? pill counts, so the tag is answered once and its count goes), every copy shows that copy's state and answer ("Sent · Change" on all of them once answered), and an older copy still waiting says "Asked again below". Supersedes treating a later copy as replacing the earlier one for one-click questions; ```questions forms and pages keep it.
pub(crate) fn copies(state: &ChatState, id: &str) -> Vec<String> {
    let tag = state
        .transcript_view
        .question_forms
        .iter()
        .find(|form| form.id == id && form.error.is_empty())
        .and_then(inline_tag);
    let Some(tag) = tag else {
        return vec![id.to_string()];
    };
    // A form that reuses the tag for a new question after its answer is no copy (issue #579,
    // `transcript::open_questions::asks_alike`).
    let askers = &state.transcript_view.askers;
    let asker = |id: &str| askers.iter().find(|asker| asker.id == id);
    let this = asker(id);
    let mut copies: Vec<String> = Vec::new();
    for form in &state.transcript_view.question_forms {
        let same = form.error.is_empty()
            && inline_tag(form).is_some_and(|known| known.eq_ignore_ascii_case(tag))
            && (form.id == id
                || match (this, asker(&form.id)) {
                    (Some(this), Some(other)) => {
                        crate::transcript::open_questions::asks_alike(this, other, tag)
                    }
                    _ => true,
                });
        if same && !copies.contains(&form.id) {
            copies.push(form.id.clone());
        }
    }
    copies
}

/// Whether the one-click form `id` holds an answer: in the transcript or the resource index, or on
/// its way from this client.
fn holds_answer(state: &ChatState, id: &str) -> bool {
    crate::questions::forms::received_answers(state, id).is_some()
        || crate::questions::forms::answered_by_index(state, id)
        || state
            .questions
            .forms
            .get(id)
            .is_some_and(|entry| entry.send.is_some() || entry.sent.is_some())
        || crate::questions::forms::queued_in_queue(state, id)
}

/// The copy every copy of `id`'s question acts on: the newest one that holds an answer, else the
/// newest one. A reader who answered an older copy before the agent asked it again has answered
/// the question (the SessionChat 2026-11-07 DECISION on `transcript/open_questions.rs`
/// `share_answers`), so every copy shows that answer and a new pick goes as its change.
pub(crate) fn owner(state: &ChatState, id: &str) -> String {
    let mut copies = copies(state, id);
    match copies.iter().rposition(|copy| holds_answer(state, copy)) {
        Some(at) => copies.swap_remove(at),
        None => copies.pop().unwrap_or_else(|| id.to_string()),
    }
}

/// The newest one-click form that asks `tag`.
pub(crate) fn newest_for_tag(state: &ChatState, tag: &str) -> Option<String> {
    state
        .transcript_view
        .question_forms
        .iter()
        .rev()
        .find(|form| {
            form.error.is_empty()
                && inline_tag(form).is_some_and(|known| known.eq_ignore_ascii_case(tag))
        })
        .map(|form| form.id.clone())
}

/// `inlineAnswer {form, choice, note?}`: a click on one of a question's answers, on any copy of it.
/// `note` is what the reader wrote beside it, sent as a form's note is.
pub fn pick(
    state: &mut ChatState,
    context: &ChatContext,
    id: &str,
    choice: usize,
    note: &str,
) -> Vec<Effect> {
    let Some(picked) = crate::questions::forms::form(state, id)
        .and_then(|form| form.questions.first())
        .and_then(|question| question.choices.get(choice))
        .map(|choice| choice.value.clone())
    else {
        return Vec::new();
    };
    let owner = owner(state, id);
    answer(state, context, &owner, &picked, note.trim(), false)
}

/// `inlineAnswerText {form | tag, text}`: the reader's own words as the answer (the Reply popover a
/// one-click question's ✎ or its own Q-tag opens). Sent like a pick, and as a change once the
/// question was answered.
pub fn answer_text(
    state: &mut ChatState,
    context: &ChatContext,
    id: Option<&str>,
    tag: Option<&str>,
    text: &str,
) -> Vec<Effect> {
    let text = text.trim();
    if text.is_empty() {
        return Vec::new();
    }
    let Some(id) = id
        .filter(|id| !id.is_empty())
        .map(str::to_string)
        .or_else(|| tag.and_then(|tag| newest_for_tag(state, tag)))
    else {
        return Vec::new();
    };
    let owner = owner(state, &id);
    answer(state, context, &owner, text, "", true)
}

/// Sends `picked` as the answer of the one-click form `id`: at once while it waits, as a change
/// (`changing`, or `change` for the reader's own words) once it was sent.
fn answer(
    state: &mut ChatState,
    context: &ChatContext,
    id: &str,
    picked: &str,
    note: &str,
    change: bool,
) -> Vec<Effect> {
    let Some(form) = crate::questions::forms::form(state, id).cloned() else {
        return Vec::new();
    };
    let index = form.questions.first().and_then(|question| {
        question
            .choices
            .iter()
            .position(|choice| choice.value == picked)
    });
    if crate::questions::forms::open(state, id) {
        state.questions.inline_answers.changing.remove(id);
        if let Some(entry) = state.questions.forms.get_mut(id) {
            entry.touched = true;
            if let Some(draft) = entry.drafts.first_mut() {
                draft.indices = index.map(|index| vec![index as u32]).unwrap_or_default();
            }
        }
        let mut answers = answers_for(&form, picked, None);
        if let Some(question) = form.questions.first().filter(|_| !note.is_empty()) {
            answers[format!("{}{NOTE_SUFFIX}", question.key)] = json!(note);
        }
        return crate::questions::forms::dispatch_answers(state, context, &form, answers);
    }
    // Sent already: only a change takes another pick, and only one at a time.
    if !(change || state.questions.inline_answers.changing.contains(id))
        || state.questions.inline_answers.take_back.is_some()
        || state
            .questions
            .forms
            .get(id)
            .is_some_and(|entry| entry.send.is_some())
    {
        return Vec::new();
    }
    state.questions.inline_answers.changing.remove(id);
    state.core.request_publish();
    let previous = sent_value(state, &form);
    if previous.as_deref() == Some(picked) {
        return Vec::new();
    }
    let replacement = answers_for(&form, picked, None);
    if let Some((prompt_id, existing_text)) = ghostex_queued_prompt(state, id) {
        let new_envelope = answers_message(&form, &replacement);
        if let Some(updated_text) = crate::transcript::page_answers::replace_page_answers_envelope(
            &existing_text,
            id,
            &new_envelope,
        ) {
            let previous_sent = state
                .questions
                .forms
                .get(id)
                .and_then(|entry| entry.sent.clone());
            if let Some(entry) = state.questions.forms.get_mut(id) {
                entry.sent = Some(replacement.clone());
            }
            patch_queued_prompt_text(state, &prompt_id, &updated_text, None);
            let edit = InlineQueueEdit {
                form: id.to_string(),
                picked: picked.to_string(),
                previous_sent,
                replacement,
            };
            if let Some(in_flight) = state
                .questions
                .inline_answers
                .queue_updates
                .iter_mut()
                .find(|update| update.prompt_id == prompt_id)
            {
                in_flight.updated_text = updated_text;
                if let Some(existing) = in_flight
                    .queued
                    .iter_mut()
                    .find(|pending| pending.form == edit.form)
                {
                    existing.picked = edit.picked;
                    existing.replacement = edit.replacement;
                } else {
                    let mut queued_edit = edit;
                    if let Some(first_applied) = in_flight
                        .applied
                        .iter()
                        .find(|pending| pending.form == queued_edit.form)
                    {
                        queued_edit.previous_sent = first_applied.previous_sent.clone();
                    }
                    in_flight.queued.push(queued_edit);
                }
                return Vec::new();
            }
            let (_, initial_updated_at, initial_version) =
                server_queued_prompt_info(state, &prompt_id)
                    .unwrap_or_else(|| (existing_text.clone(), None, None));
            let request_id = state.core.allocate_request_id();
            state
                .questions
                .inline_answers
                .queue_updates
                .push(InlineQueueUpdate {
                    request_id,
                    prompt_id: prompt_id.clone(),
                    initial_text: existing_text.clone(),
                    initial_updated_at,
                    initial_version,
                    server_saw_change: false,
                    authoritative_text: existing_text.clone(),
                    sent_text: updated_text.clone(),
                    updated_text: updated_text.clone(),
                    applied: vec![edit],
                    queued: Vec::new(),
                });
            return vec![Effect::SendRpc {
                request_id,
                method: ChatRpcMethod::UpdateSessionChatQueuedPrompt,
                params: Box::new(json!({
                    "promptId": prompt_id,
                    "text": updated_text,
                    "expectedText": existing_text,
                })),
            }];
        }
    }
    let correction = answers_for(&form, picked, previous.as_deref());
    if let Some((_, text)) = agent_queued_text(state, id) {
        let request_id = state.core.allocate_request_id();
        state.questions.inline_answers.take_back = Some(InlineTakeBack {
            request_id,
            form: id.to_string(),
            correction,
            replacement,
            queued_text: text.clone(),
        });
        return vec![Effect::SendRpc {
            request_id,
            method: ChatRpcMethod::TakeBackSessionChatQueuedMessage,
            params: Box::new(json!({ "text": text })),
        }];
    }
    crate::questions::forms::dispatch_answers(state, context, &form, correction)
}

/// The one-click answers a chat box message gives in the reader's own words, in its order: each
/// question's form and the answers its pill would send. `None` unless the whole message is such
/// answers, each starting a line with a one-click question's tag and `:`, `=`, `-` or an arrow
/// ("Q12: only on errors"), later lines belonging to the answer above them. An answer that names
/// one of the question's choices (its label or value, or "recommended") is that choice, as a click.
///
/// CDXC:SessionChat 2026-11-06 DECISION:
/// User, of two one-click questions answered in their own words that showed one as a "You answered" card and the other as a plain "Q1385: how u gonna fix this??" bubble, and reached the agent as an answers envelope and as plain text: every way of answering a one-click question (a click, the Reply popover's Send answer, its Add to prompt then Enter, typing "Q12: words" in the chat box, while the agent works or idle) shows the same answered card and reaches the agent as the same `<ghostex-page-answers>` envelope. A chat box message that is only such answers is sent as their envelopes (`composer::send::begin`); a message with other words in it stays the reader's message, and its "Q12: words" lines still count as answers (`transcript/open_questions.rs` `said_in`).
pub fn typed_answers(state: &ChatState, text: &str) -> Option<Vec<(QuestionForm, Value)>> {
    let mut found: Vec<(String, String)> = Vec::new();
    for line in text.trim().lines() {
        match typed_answer_line(line) {
            // A tag that is no one-click question's (a ```questions form's, say) leaves the
            // message the reader's own.
            Some((tag, answer)) => found.push((newest_for_tag(state, tag)?, answer.to_string())),
            None => {
                let (_, answer) = found.last_mut()?;
                answer.push('\n');
                answer.push_str(line);
            }
        }
    }
    let mut out = Vec::new();
    for (id, answer) in found {
        let answer = answer.trim();
        let form = crate::questions::forms::form(state, &id)?.clone();
        let question = form.questions.first()?;
        let named = question.choices.iter().find(|choice| {
            choice.label.eq_ignore_ascii_case(answer)
                || choice.value.eq_ignore_ascii_case(answer)
                || (choice.recommended && answer.eq_ignore_ascii_case("recommended"))
        });
        let value = named
            .map_or(answer, |choice| choice.value.as_str())
            .to_string();
        // An answer the agent has already: the new one says what it replaces, as a change does.
        let previous = sent_value(state, &form).filter(|previous| *previous != value);
        let answers = answers_for(&form, &value, previous.as_deref());
        out.push((form, answers));
    }
    (!out.is_empty()).then_some(out)
}

/// The tag a line starts with and the answer after its `:`, `=`, `-` or arrow.
fn typed_answer_line(line: &str) -> Option<(&str, &str)> {
    let line = line.trim_start();
    let bytes = line.as_bytes();
    let letters = bytes
        .iter()
        .take_while(|byte| byte.is_ascii_alphabetic())
        .count();
    if letters == 0 || letters > 8 {
        return None;
    }
    let mut end = letters + usize::from(bytes.get(letters) == Some(&b'-'));
    let digits = bytes[end..]
        .iter()
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if digits == 0 || digits > 6 {
        return None;
    }
    end += digits;
    let rest = line[end..].trim_start();
    ["->", "\u{2192}", ":", "=", "-"]
        .iter()
        .find_map(|separator| {
            let answer = rest.strip_prefix(separator)?.trim();
            (!answer.is_empty()).then_some((&line[..end], answer))
        })
}

/// `inlineAnswerChange {form}`: Change on a sent answer wakes its other answers, and a second
/// click (or a pick of the same answer) puts them back to sleep. Any copy changes the newest.
pub fn toggle_change(state: &mut ChatState, id: &str) {
    let id = owner(state, id);
    if crate::questions::forms::open(state, &id) {
        return;
    }
    let changing = &mut state.questions.inline_answers.changing;
    if !changing.remove(&id) {
        changing.insert(id);
    }
    state.core.request_publish();
}

/// The document's one-click forms (`questionForms`), made to agree across the copies of a question
/// asked again (the SessionChat 2026-11-05 DECISION on [`copies`]): `tagWithdrawn` only when a
/// withdraw block names the tag after it was last asked, each older copy showing the newest copy's
/// state, picks and change (`askedAgain`), and `ownAnswer` the sent answer when it is none of the
/// copy's choices.
pub(crate) fn project_copies(
    state: &ChatState,
    projected: &mut std::collections::BTreeMap<String, Value>,
) {
    use crate::transcript::open_questions::{tag_state, TagState};
    for form in &state.transcript_view.question_forms {
        let Some(tag) = inline_tag(form) else {
            continue;
        };
        let owner_id = owner(state, &form.id);
        let owner_form = crate::questions::forms::form(state, &owner_id);
        let mirrored = (owner_id != form.id)
            .then(|| projected.get(&owner_id).cloned())
            .flatten();
        // "Asked again below" names a newer copy, whichever copy holds the answer.
        let asked_again = copies(state, &form.id)
            .last()
            .is_some_and(|newest| *newest != form.id);
        let tag_now = tag_state(&state.transcript_view.askers, tag);
        let withdrawn = tag_now == Some(TagState::Withdrawn);
        // No copy holds an answer, but a ```questions form or page answered the tag: every copy
        // shows it answered, with the form's answer when the chat has it.
        let elsewhere = (matches!(tag_now, Some(TagState::Answered | TagState::Skipped))
            && !holds_answer(state, &owner_id))
        .then(|| answer_elsewhere(state, tag));
        let own_answer = owner_form
            .and_then(|owner_form| sent_value(state, owner_form))
            .or_else(|| elsewhere.clone().flatten())
            .filter(|value| {
                !form.questions.first().is_some_and(|question| {
                    question.choices.iter().any(|choice| &choice.value == value)
                })
            });
        let Some(value) = projected.get_mut(&form.id).and_then(Value::as_object_mut) else {
            continue;
        };
        value.insert("tagWithdrawn".to_string(), json!(withdrawn));
        value.insert("askedAgain".to_string(), json!(asked_again));
        value.insert(
            "ownAnswer".to_string(),
            json!(own_answer.unwrap_or_default()),
        );
        if let Some(answer) = elsewhere {
            value.insert("state".to_string(), json!("answered"));
            value.insert("canSend".to_string(), json!(false));
            value.remove("queuedStatus");
            let index = answer.and_then(|answer| {
                form.questions
                    .first()?
                    .choices
                    .iter()
                    .position(|choice| choice.value == answer)
            });
            value.insert(
                "drafts".to_string(),
                json!([{ "indices": index.map(|index| vec![index]).unwrap_or_default() }]),
            );
            continue;
        }
        let (Some(mirrored), Some(owner_form)) = (mirrored, owner_form) else {
            continue;
        };
        for key in [
            "state",
            "canSend",
            "changing",
            "sendError",
            "reconnecting",
            "queuedStatus",
        ] {
            if let Some(field) = mirrored.get(key) {
                value.insert(key.to_string(), field.clone());
            } else if key == "queuedStatus" {
                value.remove(key);
            }
        }
        // The owner copy's pick, found among this copy's answers by its value.
        let picked_value = mirrored["drafts"][0]["indices"][0]
            .as_u64()
            .and_then(|index| owner_form.questions.first()?.choices.get(index as usize))
            .map(|choice| choice.value.clone());
        let index = picked_value.and_then(|picked| {
            form.questions
                .first()?
                .choices
                .iter()
                .position(|choice| choice.value == picked)
        });
        value.insert(
            "drafts".to_string(),
            json!([{ "indices": index.map(|index| vec![index]).unwrap_or_default() }]),
        );
    }
    mark_pill_answers(state, projected);
    mark_waiting_changes(state, projected);
}

/// Whether what names `tag` means the one-click form `id`: a copy of the newest question with that
/// tag. An older question whose tag was used again after its answer (issue #579) keeps its own.
pub(super) fn tag_means(state: &ChatState, tag: &str, id: &str) -> bool {
    newest_for_tag(state, tag)
        .is_some_and(|newest| copies(state, &newest).iter().any(|copy| copy == id))
}

/// A sent answer whose change waits in the chat box (`questions/box_answers.rs`) is being changed:
/// the renderers show the waiting one, and another tap replaces it there. Decided on each form's
/// final state, which [`project_copies`] can still make answered.
fn mark_waiting_changes(
    state: &ChatState,
    projected: &mut std::collections::BTreeMap<String, Value>,
) {
    if state.composer.in_box.is_empty() {
        return;
    }
    for form in &state.transcript_view.question_forms {
        let Some(value) = projected.get_mut(&form.id).and_then(Value::as_object_mut) else {
            continue;
        };
        if !form.inline || !value.contains_key("inBox") {
            continue;
        }
        if inline_tag(form).is_some_and(|tag| !tag_means(state, tag, &form.id)) {
            value.remove("inBox");
        } else if matches!(
            value.get("state").and_then(Value::as_str),
            Some("answered" | "queued")
        ) {
            value.insert("changing".to_string(), json!(true));
        }
    }
}

/// An answered question whose newest answer went out as a pill in the reader's own message (answers
/// collected in the chat box do, `questions/box_answers.rs`) marks the choice the words after the
/// pill open with, and none when they are the reader's own.
fn mark_pill_answers(state: &ChatState, projected: &mut std::collections::BTreeMap<String, Value>) {
    let forms = &state.transcript_view.question_forms;
    if !forms.iter().any(|form| inline_tag(form).is_some()) {
        return;
    }
    let said = pill_messages(state);
    if said.is_empty() {
        return;
    }
    for form in forms {
        let (Some(tag), Some(question)) = (inline_tag(form), form.questions.first()) else {
            continue;
        };
        let Some(value) = projected.get_mut(&form.id).and_then(Value::as_object_mut) else {
            continue;
        };
        if value.get("state").and_then(Value::as_str) != Some("answered")
            || !tag_means(state, tag, &form.id)
        {
            continue;
        }
        let Some(words) = pill_words(&said, tag) else {
            continue;
        };
        let labels = question.choices.iter().map(|choice| choice.label.as_str());
        let index = crate::questions::box_answers::choice_and_rest(labels, &words);
        let indices: Vec<usize> = index.map(|(index, _)| index).into_iter().collect();
        value.insert("drafts".to_string(), json!([{ "indices": indices }]));
        value.insert("ownAnswer".to_string(), json!(""));
    }
}

/// The reader's messages from the first one with a pill on; empty in a chat that has none.
fn pill_messages(state: &ChatState) -> Vec<(&ghostex_gx_protocol::ChatMessage, String)> {
    state
        .messages
        .composed
        .iter()
        .filter(|message| message.role == ghostex_gx_protocol::ChatRole::User)
        .map(|message| {
            let text = crate::transcript::prose::prose_markdown(&message.blocks);
            (&**message, text)
        })
        .skip_while(|(_, text)| !text.contains("](answering:"))
        .collect()
}

/// The words after `tag`'s pill in the newest message that answers it; `None` when that one
/// answers it another way.
fn pill_words(said: &[(&ghostex_gx_protocol::ChatMessage, String)], tag: &str) -> Option<String> {
    let tag = tag.to_ascii_uppercase();
    let (_, text) = said.iter().rev().find(|(message, text)| {
        text.to_ascii_uppercase().contains(&tag)
            && crate::transcript::open_questions::said_in(message).contains(&tag)
    })?;
    let (_, around) = crate::transcript::page_answers::split_all_page_answers(text);
    crate::questions::answer_pills::answers_in(&around)
        .into_iter()
        .rev()
        .find(|(pill, _)| pill.settles && pill.questions().contains(&tag))
        .map(|(_, words)| words)
}

/// The answer a form that is no one-click question gave `tag`, newest first, when the chat holds
/// its answers.
fn answer_elsewhere(state: &ChatState, tag: &str) -> Option<String> {
    state
        .transcript_view
        .askers
        .iter()
        .rev()
        .filter(|asker| asker.answered)
        .find_map(|asker| {
            let (_, key) = asker
                .keys
                .iter()
                .find(|(known, _)| known.eq_ignore_ascii_case(tag))?;
            crate::questions::forms::received_answers(state, &asker.id)?
                .get(key)?
                .as_str()
                .map(str::to_string)
        })
}

/// Ends a change's queued-prompt rewrite or take-back, or answers `None` when the id is not one.
pub fn rpc_settled(
    state: &mut ChatState,
    context: &ChatContext,
    request_id: u64,
    outcome: &RpcOutcome,
) -> Option<Vec<Effect>> {
    if let Some(position) = state
        .questions
        .inline_answers
        .queue_updates
        .iter()
        .position(|update| update.request_id == request_id)
    {
        let update = state
            .questions
            .inline_answers
            .queue_updates
            .remove(position);
        state.core.request_publish();
        return Some(settle_queue_update(state, context, update, outcome));
    }
    if state
        .questions
        .inline_answers
        .take_back
        .as_ref()
        .is_none_or(|take_back| take_back.request_id != request_id)
    {
        return None;
    }
    let take_back = state.questions.inline_answers.take_back.take()?;
    state.core.request_publish();
    let form = crate::questions::forms::form(state, &take_back.form).cloned()?;
    let taken = matches!(outcome, RpcOutcome::Ok { result } if result.get("takenBack") == Some(&Value::Bool(true)));
    if !taken {
        // The agent read the old answers meanwhile: the new pick goes as a correction.
        let mut effects =
            crate::questions::forms::dispatch_answers(state, context, &form, take_back.correction);
        let deferred = std::mem::take(&mut state.questions.inline_answers.deferred_edits);
        effects.extend(run_or_defer_edits(state, context, deferred));
        return Some(effects);
    }
    // The old answers never reached the agent: forget them and send the new pick in their place,
    // preserving any other envelopes or prose carried in the same queued message.
    if let Some((message_id, _)) = agent_queued_text(state, &form.id) {
        if let Some(pending_id) = message_id.strip_prefix(PENDING_ID_PREFIX) {
            crate::session::sends::drop_send(state, pending_id);
        }
    }
    let original_text = match outcome {
        RpcOutcome::Ok { result } => result
            .get("text")
            .and_then(Value::as_str)
            .filter(|text| !text.trim().is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| take_back.queued_text.clone()),
        RpcOutcome::Err { .. } => take_back.queued_text.clone(),
    };
    let new_envelope = answers_message(&form, &take_back.replacement);
    let mut updated_text = crate::transcript::page_answers::replace_page_answers_envelope(
        &original_text,
        &form.id,
        &new_envelope,
    )
    .unwrap_or_else(|| new_envelope.clone());
    let deferred = std::mem::take(&mut state.questions.inline_answers.deferred_edits);
    let original_pages = crate::transcript::page_answers::answers_page_ids(&original_text);
    let mut merged_siblings: Vec<(String, Value)> = Vec::new();
    let mut remaining_deferred: Vec<(String, String)> = Vec::new();
    for (sibling_id, sibling_picked) in deferred {
        if sibling_id != form.id && original_pages.iter().any(|page| page == &sibling_id) {
            if let Some(sibling_form) = crate::questions::forms::form(state, &sibling_id).cloned() {
                let sibling_answers = answers_for(&sibling_form, &sibling_picked, None);
                let sibling_envelope = answers_message(&sibling_form, &sibling_answers);
                if let Some(replaced) =
                    crate::transcript::page_answers::replace_page_answers_envelope(
                        &updated_text,
                        &sibling_id,
                        &sibling_envelope,
                    )
                {
                    updated_text = replaced;
                    merged_siblings.push((sibling_id, sibling_answers));
                    continue;
                }
            }
        }
        remaining_deferred.push((sibling_id, sibling_picked));
    }
    if let Some(entry) = state.questions.forms.get_mut(&form.id) {
        entry.sent = None;
        entry.sent_waiting_for_idle = false;
        entry.confirmation_boundary = None;
        entry.confirmed = false;
        entry.queued_prompt_id = None;
    }
    let combined = updated_text != new_envelope;
    let combined_pending_id = (combined && !state.core.answers_wait_for_idle)
        .then(|| crate::session::sends::begin_send(state, context, &updated_text, &[]));
    let mut effects = crate::questions::forms::dispatch_answers_text(
        state,
        context,
        &form,
        take_back.replacement,
        updated_text,
        combined_pending_id,
        combined,
    );
    let boundary = state
        .questions
        .forms
        .get(&form.id)
        .and_then(|entry| entry.confirmation_boundary.clone());
    let wait_for_idle = state.core.answers_wait_for_idle;
    for (sibling_id, sibling_answers) in merged_siblings {
        if let Some(entry) = state.questions.forms.get_mut(&sibling_id) {
            entry.error = None;
            entry.sent = Some(sibling_answers);
            entry.sent_waiting_for_idle = wait_for_idle;
            entry.confirmation_boundary = boundary.clone();
            entry.confirmed = false;
            entry.queued_prompt_id = None;
        }
    }
    effects.extend(run_or_defer_edits(state, context, remaining_deferred));
    Some(effects)
}

fn dispatch_or_fallback_queued_edits(
    state: &mut ChatState,
    context: &ChatContext,
    prompt_id: &str,
    base_text: Option<&str>,
    queued: Vec<InlineQueueEdit>,
    refresh_previous_from_base: bool,
) -> Vec<Effect> {
    if queued.is_empty() {
        return Vec::new();
    }
    let Some(base_text) = base_text else {
        // The prompt left the queue or entered `sending` before the queued sibling edits went out:
        // restore those forms' pre-edit answers and fall through to take-back / correction.
        let mut edits = Vec::with_capacity(queued.len());
        for edit in queued {
            if let Some(entry) = state.questions.forms.get_mut(&edit.form) {
                entry.sent = edit.previous_sent;
            }
            edits.push((edit.form, edit.picked));
        }
        return run_or_defer_edits(state, context, edits);
    };
    let base_answers = refresh_previous_from_base
        .then(|| crate::transcript::page_answers::split_all_page_answers(base_text).0);
    let mut next_text = base_text.to_string();
    let mut applied = Vec::new();
    let mut fallback_edits = Vec::new();
    for mut edit in queued {
        if let Some(base_answer) = base_answers
            .as_ref()
            .and_then(|answers| answers.iter().rfind(|answer| answer.page_id == edit.form))
        {
            edit.previous_sent = Some(base_answer.answers.clone());
        }
        let Some(form) = crate::questions::forms::form(state, &edit.form).cloned() else {
            continue;
        };
        let new_envelope = answers_message(&form, &edit.replacement);
        if let Some(replaced) = crate::transcript::page_answers::replace_page_answers_envelope(
            &next_text,
            &edit.form,
            &new_envelope,
        ) {
            next_text = replaced;
            if let Some(entry) = state.questions.forms.get_mut(&edit.form) {
                entry.sent = Some(edit.replacement.clone());
            }
            applied.push(edit);
        } else {
            let keep_open = !crate::questions::forms::queued_in_queue(state, &edit.form);
            if let Some(entry) = state.questions.forms.get_mut(&edit.form) {
                if !entry.confirmed && keep_open {
                    entry.sent = None;
                    entry.queued_prompt_id = None;
                } else {
                    entry.sent = edit.previous_sent;
                }
            }
            fallback_edits.push((edit.form, edit.picked));
        }
    }
    let mut effects = Vec::new();
    if !applied.is_empty() && next_text != base_text {
        patch_queued_prompt_text(state, prompt_id, &next_text, None);
        let (_, initial_updated_at, initial_version) = server_queued_prompt_info(state, prompt_id)
            .unwrap_or_else(|| (base_text.to_string(), None, None));
        let request_id = state.core.allocate_request_id();
        state
            .questions
            .inline_answers
            .queue_updates
            .push(InlineQueueUpdate {
                request_id,
                prompt_id: prompt_id.to_string(),
                initial_text: base_text.to_string(),
                initial_updated_at,
                initial_version,
                server_saw_change: false,
                authoritative_text: base_text.to_string(),
                sent_text: next_text.clone(),
                updated_text: next_text.clone(),
                applied,
                queued: Vec::new(),
            });
        effects.push(Effect::SendRpc {
            request_id,
            method: ChatRpcMethod::UpdateSessionChatQueuedPrompt,
            params: Box::new(json!({
                "promptId": prompt_id,
                "text": next_text,
                "expectedText": base_text,
            })),
        });
    } else if !applied.is_empty() {
        patch_queued_prompt_text(state, prompt_id, base_text, None);
    }
    effects.extend(run_or_defer_edits(state, context, fallback_edits));
    effects
}

fn sync_applied_forms_from_server(
    state: &mut ChatState,
    prompt_id: &str,
    applied: &[InlineQueueEdit],
) {
    let Some(server_text) = server_queued_prompt_text_by_id(state, prompt_id) else {
        return;
    };
    let server_answers = crate::transcript::page_answers::split_all_page_answers(&server_text).0;
    for edit in applied {
        if let Some(entry) = state.questions.forms.get_mut(&edit.form) {
            entry.sent = server_answers
                .iter()
                .rfind(|answer| answer.page_id == edit.form)
                .map(|answer| answer.answers.clone());
        }
    }
}

fn settle_queue_update(
    state: &mut ChatState,
    context: &ChatContext,
    update: InlineQueueUpdate,
    outcome: &RpcOutcome,
) -> Vec<Effect> {
    match outcome {
        RpcOutcome::Ok { result } => {
            let mut ack_applied = false;
            let ack_queue_version = result.get("queueVersion").and_then(Value::as_u64);
            let ack_has_queue = result.get("queue").and_then(Value::as_array).is_some();
            if let Some(queue) = result.get("queue").and_then(Value::as_array) {
                if ack_queue_is_fresh(state, &update, queue, ack_queue_version) {
                    if ack_queue_version.is_some() {
                        crate::session::apply::apply_server_queue_versioned(
                            state,
                            queue,
                            ack_queue_version,
                            false,
                        );
                        ack_applied = true;
                    } else if let Some(ack_prompt) = prompt_by_id(queue, &update.prompt_id) {
                        if let Some(mut server_q) = state.session.server_queue_prompts.clone() {
                            if merge_ack_prompt_into_queue(
                                &mut server_q,
                                &update.prompt_id,
                                ack_prompt,
                            ) {
                                state.session.server_queue_prompts = Some(server_q);
                                state.session.queue_revision =
                                    state.session.queue_revision.saturating_add(1);
                            }
                        } else if let Some(existing_q) = (*state.session.queue_prompts).clone() {
                            let mut server_q = existing_q;
                            if merge_ack_prompt_into_queue(
                                &mut server_q,
                                &update.prompt_id,
                                ack_prompt,
                            ) {
                                state.session.server_queue_prompts = Some(server_q);
                                state.session.queue_revision =
                                    state.session.queue_revision.saturating_add(1);
                            }
                        } else {
                            state.session.server_queue_prompts = Some(queue.clone());
                            state.session.queue_revision =
                                state.session.queue_revision.saturating_add(1);
                        }
                        if let Some(mut display_q) = (*state.session.queue_prompts).clone() {
                            if merge_ack_prompt_into_queue(
                                &mut display_q,
                                &update.prompt_id,
                                ack_prompt,
                            ) {
                                *state.session.queue_prompts = Some(display_q);
                                state.messages.new_composition_identity();
                            }
                        } else {
                            *state.session.queue_prompts = Some(queue.clone());
                            state.messages.new_composition_identity();
                        }
                        on_server_queue_prompts(state);
                        ack_applied = true;
                    } else {
                        if let Some(mut server_q) = state.session.server_queue_prompts.clone() {
                            if remove_prompt_by_id(&mut server_q, &update.prompt_id) {
                                state.session.server_queue_prompts = Some(server_q);
                                state.session.queue_revision =
                                    state.session.queue_revision.saturating_add(1);
                            }
                        } else {
                            state.session.server_queue_prompts = Some(queue.clone());
                            state.session.queue_revision =
                                state.session.queue_revision.saturating_add(1);
                        }
                        if let Some(mut display_q) = (*state.session.queue_prompts).clone() {
                            if remove_prompt_by_id(&mut display_q, &update.prompt_id) {
                                *state.session.queue_prompts = Some(display_q);
                                state.messages.new_composition_identity();
                            }
                        } else {
                            *state.session.queue_prompts = Some(queue.clone());
                            state.messages.new_composition_identity();
                        }
                        on_server_queue_prompts(state);
                        ack_applied = true;
                    }
                }
            }
            if ack_has_queue && !ack_applied {
                sync_applied_forms_from_server(state, &update.prompt_id, &update.applied);
            } else if !ack_has_queue
                && !update.server_saw_change
                && update.authoritative_text == update.initial_text
            {
                if let Some(mut server_q) = state.session.server_queue_prompts.clone() {
                    if let Some(entry) = server_q
                        .iter_mut()
                        .find(|entry| {
                            entry.get("id").and_then(Value::as_str)
                                == Some(update.prompt_id.as_str())
                        })
                        .and_then(Value::as_object_mut)
                    {
                        if entry.get("text").and_then(Value::as_str)
                            == Some(update.initial_text.as_str())
                        {
                            entry.insert(
                                "text".to_string(),
                                Value::String(update.sent_text.clone()),
                            );
                            state.session.server_queue_prompts = Some(server_q);
                        }
                    }
                }
            }
            if update.queued.is_empty() {
                if !ack_applied && ack_has_queue {
                    if let Some(server_text) =
                        server_queued_prompt_text_by_id(state, &update.prompt_id)
                    {
                        patch_queued_prompt_text(state, &update.prompt_id, &server_text, None);
                    }
                }
                return Vec::new();
            }
            let base_text =
                server_queued_prompt_text_by_id(state, &update.prompt_id).map(|server_text| {
                    if ack_applied
                        || ack_has_queue
                        || update.server_saw_change
                        || update.authoritative_text != update.initial_text
                    {
                        server_text
                    } else {
                        update.sent_text.clone()
                    }
                });
            let effects = dispatch_or_fallback_queued_edits(
                state,
                context,
                &update.prompt_id,
                base_text.as_deref(),
                update.queued,
                true,
            );
            if effects.is_empty() && !ack_applied && ack_has_queue {
                if let Some(base) = base_text.as_deref() {
                    patch_queued_prompt_text(state, &update.prompt_id, base, None);
                }
            }
            effects
        }
        RpcOutcome::Err { message, code, .. } => {
            let live_server_text = server_queued_prompt_text_by_id(state, &update.prompt_id);
            let server_updated = update.server_saw_change
                || update.authoritative_text != update.initial_text
                || live_server_text
                    .as_deref()
                    .is_some_and(|text| text != update.initial_text);
            let authoritative_text = live_server_text
                .clone()
                .unwrap_or_else(|| update.authoritative_text.clone());
            let authoritative_answers = server_updated.then(|| {
                crate::transcript::page_answers::split_all_page_answers(&authoritative_text).0
            });
            for edit in update.applied.into_iter().rev() {
                if let Some(entry) = state.questions.forms.get_mut(&edit.form) {
                    if let Some(found) = authoritative_answers.as_ref() {
                        entry.sent = found
                            .iter()
                            .rfind(|answer| answer.page_id == edit.form)
                            .map(|answer| answer.answers.clone());
                    } else {
                        entry.sent = edit.previous_sent;
                    }
                }
            }
            let restore_text = live_server_text
                .clone()
                .unwrap_or(update.authoritative_text);
            patch_queued_prompt_text(
                state,
                &update.prompt_id,
                &restore_text,
                Some(&update.updated_text),
            );
            state.core.fail(message.clone(), code.clone());
            let fallback_base = if server_queue_slice(state).is_some() {
                live_server_text
            } else {
                Some(restore_text)
            };
            dispatch_or_fallback_queued_edits(
                state,
                context,
                &update.prompt_id,
                fallback_base.as_deref(),
                update.queued,
                server_updated,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::FormState;
    use crate::transcript::inline_answers::inline_questions;

    fn state_with_question() -> (ChatState, String) {
        let form = inline_questions("- Merge it? [Yes](ghostex-answer:Q9) [No](ghostex-answer:Q9)")
            [0]
        .form();
        let id = form.id.clone();
        let mut state = ChatState::default();
        state.transcript_view.question_forms.push(form);
        let entry = FormState {
            drafts: vec![Default::default()],
            ..FormState::default()
        };
        state.questions.forms.insert(id.clone(), entry);
        (state, id)
    }

    fn sent_text(effects: &[Effect]) -> String {
        match effects {
            [Effect::SendRpc { params, .. }] => params["text"].as_str().unwrap().to_string(),
            other => panic!("expected one send, got {other:?}"),
        }
    }

    #[test]
    fn a_click_sends_the_form_envelope_once() {
        let (mut state, id) = state_with_question();
        let context = ChatContext::default();
        let text = sent_text(&pick(&mut state, &context, &id, 0, ""));
        assert!(text.starts_with(&format!(
            "<ghostex-page-answers page=\"{id}\" title=\"Merge it?\">"
        )));
        assert!(text.contains("\"Q9\": \"Yes\""));
        // A second click, on any answer, sends nothing while the first is on its way.
        assert!(pick(&mut state, &context, &id, 1, "").is_empty());
        let projected = crate::questions::forms::project(&state);
        assert_eq!(projected[&id]["state"], "sending");
        assert_eq!(projected[&id]["drafts"][0]["indices"][0], 0);
    }

    #[test]
    fn a_change_after_the_agent_read_it_goes_as_a_correction() {
        let (mut state, id) = state_with_question();
        let context = ChatContext::default();
        let effects = pick(&mut state, &context, &id, 0, "");
        let Effect::SendRpc { request_id, .. } = &effects[0] else {
            unreachable!()
        };
        crate::questions::forms::rpc_settled(
            &mut state,
            *request_id,
            &RpcOutcome::Ok { result: json!({}) },
        );
        // Without Change, the other answer takes no click.
        assert!(pick(&mut state, &context, &id, 1, "").is_empty());
        toggle_change(&mut state, &id);
        assert_eq!(
            crate::questions::forms::project(&state)[&id]["changing"],
            true
        );
        let text = sent_text(&pick(&mut state, &context, &id, 1, ""));
        assert!(text.contains("\"Q9\": \"No\""));
        assert!(text.contains("\"Q9 (note)\": \"Changed from Yes\""));
        assert!(!state.questions.inline_answers.changing.contains(&id));
    }

    #[test]
    fn a_change_while_queued_in_ghostex_rewrites_the_queued_answers() {
        let (mut state, id) = state_with_question();
        let context = ChatContext::default();
        let first = sent_text(&pick(&mut state, &context, &id, 0, ""));
        *state.session.queue_prompts = Some(vec![json!({"id": "p1", "text": first})]);
        state.questions.forms.get_mut(&id).unwrap().send = None;
        state.questions.forms.get_mut(&id).unwrap().sent = Some(json!({"Q9": "Yes"}));
        toggle_change(&mut state, &id);
        let effects = pick(&mut state, &context, &id, 1, "");
        let [Effect::SendRpc { method, params, .. }] = &effects[..] else {
            panic!("expected one call, got {effects:?}")
        };
        assert_eq!(*method, ChatRpcMethod::UpdateSessionChatQueuedPrompt);
        assert_eq!(params["promptId"], "p1");
        assert!(params["text"].as_str().unwrap().contains("\"Q9\": \"No\""));
        assert!(!params["text"].as_str().unwrap().contains("Changed from"));
    }

    fn reply_message(id: &str, text: &str) -> ghostex_gx_protocol::ChatMessage {
        serde_json::from_value(json!({
            "id": id,
            "role": "assistant",
            "source": "transcript",
            "blocks": [{"type": "text", "text": text}],
        }))
        .unwrap()
    }

    fn reply(id: &str, text: &str) -> crate::state::ChatRow {
        std::sync::Arc::new(reply_message(id, text))
    }

    /// The chat after `replies`, as the transcript projection reads them: their one-click forms
    /// with open drafts, and the askers they make.
    fn state_after(replies: &[(&str, &str)]) -> ChatState {
        let messages: Vec<_> = replies.iter().map(|(id, text)| reply(id, text)).collect();
        let mut state = ChatState::default();
        for message in &messages {
            for form in crate::transcript::inline_answers::inline_forms(message) {
                if state
                    .transcript_view
                    .question_forms
                    .iter()
                    .any(|known| known.id == form.id)
                {
                    continue;
                }
                state.questions.forms.insert(
                    form.id.clone(),
                    FormState {
                        drafts: vec![Default::default()],
                        ..FormState::default()
                    },
                );
                state.transcript_view.question_forms.push(form);
            }
        }
        *state.transcript_view.askers = crate::transcript::open_questions::askers(&messages, &[]);
        state.messages.composed = messages;
        state
    }

    const FIRST: &str =
        "- Q7: Add the log line? [Add it](ghostex-answer:Q7) [Leave it](ghostex-answer:Q7)";
    const AGAIN: &str = "- Q7: Should Ghostex add the log line? [Add it](ghostex-answer:Q7) [Leave it](ghostex-answer:Q7)";

    fn ids(state: &ChatState) -> (String, String) {
        let forms = &state.transcript_view.question_forms;
        (forms[0].id.clone(), forms[1].id.clone())
    }

    #[test]
    fn asking_again_never_withdraws_and_every_copy_stays_live() {
        let state = state_after(&[("m1", FIRST), ("m2", AGAIN)]);
        let (old, new) = ids(&state);
        let projected = crate::questions::forms::project(&state);
        for id in [&old, &new] {
            assert_eq!(projected[id]["tagWithdrawn"], false, "{id}");
            assert_eq!(projected[id]["state"], "open", "{id}");
        }
        assert_eq!(projected[&old]["askedAgain"], true);
        assert_eq!(projected[&new]["askedAgain"], false);
    }

    #[test]
    fn a_withdraw_block_withdraws_every_copy() {
        let withdraw = "```questions\n{\"withdraw\": [\"Q7\"]}\n```";
        let state = state_after(&[("m1", FIRST), ("m2", AGAIN), ("m3", withdraw)]);
        let (old, new) = ids(&state);
        let projected = crate::questions::forms::project(&state);
        assert_eq!(projected[&old]["tagWithdrawn"], true);
        assert_eq!(projected[&new]["tagWithdrawn"], true);
    }

    #[test]
    fn answering_an_older_copy_answers_the_newest_once_and_every_copy_shows_it() {
        let mut state = state_after(&[("m1", FIRST), ("m2", AGAIN)]);
        let (old, new) = ids(&state);
        let context = ChatContext::default();
        let text = sent_text(&pick(&mut state, &context, &old, 1, ""));
        assert!(text.contains(&format!("page=\"{new}\"")), "{text}");
        assert!(text.contains("\"Q7\": \"Leave it\""));
        // The newest copy now has it on its way, so no copy takes a second click.
        assert!(pick(&mut state, &context, &new, 0, "").is_empty());
        assert!(pick(&mut state, &context, &old, 0, "").is_empty());
        let projected = crate::questions::forms::project(&state);
        for id in [&old, &new] {
            assert_eq!(projected[id]["state"], "sending", "{id}");
            assert_eq!(projected[id]["drafts"][0]["indices"][0], 1, "{id}");
        }
    }

    #[test]
    fn the_readers_own_words_go_as_the_answer_and_show_on_the_pill() {
        let mut state = state_after(&[("m1", FIRST), ("m2", AGAIN)]);
        let (old, new) = ids(&state);
        let context = ChatContext::default();
        let text = sent_text(&answer_text(
            &mut state,
            &context,
            None,
            Some("q7"),
            " Only on errors ",
        ));
        assert!(text.contains(&format!("page=\"{new}\"")), "{text}");
        assert!(text.contains("\"Q7\": \"Only on errors\""));
        let projected = crate::questions::forms::project(&state);
        for id in [&old, &new] {
            assert_eq!(projected[id]["ownAnswer"], "Only on errors", "{id}");
            assert!(projected[id]["drafts"][0]["indices"]
                .as_array()
                .unwrap()
                .is_empty());
        }
        assert!(answer_text(&mut state, &context, Some(&old), None, "  ").is_empty());
    }

    #[test]
    fn a_tag_jump_goes_to_the_newest_reply_that_asks_it() {
        // Asked a third time in the first words: the same form as the first copy.
        let mut state = state_after(&[("m1", FIRST), ("m2", AGAIN), ("m3", FIRST)]);
        let (old, _) = ids(&state);
        assert_eq!(
            crate::questions::open_questions::newest_one_click_ask_for_test(&state, "Q7"),
            Some(("m3".to_string(), old))
        );
        let _ = &mut state;
    }

    /// Collected in the chat box and sent, an answer is marked on its question; a newer one takes
    /// its place, whichever way either went.
    #[test]
    fn an_answer_sent_as_a_pill_is_marked_on_its_question() {
        let mut state = state_after(&[("m1", FIRST)]);
        let id = state.transcript_view.question_forms[0].id.clone();
        let mut says = |id: &str, text: &str| {
            let message: ghostex_gx_protocol::ChatMessage = serde_json::from_value(json!({
                "id": id, "role": "user", "source": "transcript",
                "blocks": [{"type": "text", "text": text}],
            }))
            .unwrap();
            state.messages.composed.push(std::sync::Arc::new(message));
            *state.transcript_view.askers =
                crate::transcript::open_questions::askers(&state.messages.composed, &[]);
            crate::questions::forms::project(&state)[&*state.transcript_view.question_forms[0].id]
                .clone()
        };
        let form = says("u1", "[Add the log line?](answering:Q7) Leave it, for now");
        assert_eq!(form["state"], "answered", "{id}");
        assert_eq!(form["drafts"][0]["indices"], json!([1]));
        let form = says("u2", "[Add the log line?](answering:Q7) Add it");
        assert_eq!(form["drafts"][0]["indices"], json!([0]));
        let form = says("u3", "[Add the log line?](answering:Q7) Ask Sam");
        assert_eq!(form["drafts"][0]["indices"], json!([]));
        assert_eq!(form["changing"], false);
        // Its change waits in the chat box: that one is shown, and another tap replaces it.
        let waiting = std::collections::BTreeMap::from([("Q7".to_string(), "Add it".to_string())]);
        state.composer.in_box = crate::state::Stamped::new(waiting);
        let form = crate::questions::forms::project(&state)[&id].clone();
        assert_eq!(form["state"], "answered");
        assert_eq!(form["inBox"], "Add it");
        assert_eq!(form["changing"], true);
    }

    #[test]
    fn answering_the_first_copy_of_q1652_shows_every_copy_answered() {
        use crate::transcript::inline_answers::tests::{Q1652_AGAIN, Q1652_FIRST};
        let mut state = state_after(&[("m1", Q1652_FIRST), ("m2", Q1652_AGAIN)]);
        let (old, new) = ids(&state);
        let old_form = state.transcript_view.question_forms[0].clone();
        assert_eq!(
            old_form.questions[0].title,
            "Include an iOS TestFlight build with 11.0.0?"
        );
        // The reader answered the first copy, and the answers are in the transcript.
        state
            .transcript_view
            .page_answers
            .push(crate::transcript::page_answers::PageAnswers {
                page_id: old.clone(),
                title: old_form.title.clone(),
                answers: json!({"Q1652": "Yes, build iOS too"}),
                tags: Vec::new(),
                by: None,
                outside: false,
                autopilot: false,
            });
        *state.transcript_view.askers =
            crate::transcript::open_questions::askers(&state.messages.composed, &[old.clone()]);
        assert_eq!(
            owner(&state, &new),
            old,
            "every copy follows the answered one"
        );
        let projected = crate::questions::forms::project(&state);
        for id in [&old, &new] {
            assert_eq!(projected[id]["state"], "answered", "{id}");
            assert_eq!(projected[id]["drafts"][0]["indices"][0], 0, "{id}");
        }
        assert_eq!(projected[&old]["askedAgain"], true);
        assert_eq!(projected[&new]["askedAgain"], false);
        // A click on the later copy sends nothing, and a change goes against the answered copy.
        let context = ChatContext::default();
        assert!(pick(&mut state, &context, &new, 1, "").is_empty());
        toggle_change(&mut state, &new);
        let text = sent_text(&pick(&mut state, &context, &new, 1, ""));
        assert!(text.contains(&format!("page=\"{old}\"")), "{text}");
        assert!(text.contains("Changed from Yes, build iOS too"), "{text}");
    }

    #[test]
    fn a_one_click_copy_of_a_tag_a_questions_form_answered_shows_that_answer() {
        let fenced = "```questions\n{\"questions\":[{\"tag\":\"Q3\",\"title\":\"Ship?\",\"choices\":[\"Yes\",\"No\"]}]}\n```";
        let mut state = state_after(&[
            ("m1", fenced),
            (
                "m2",
                "- Q3: Ship? [Yes](ghostex-answer:Q3) [No](ghostex-answer:Q3)",
            ),
        ]);
        let form = crate::transcript::question_forms::question_forms(&state.messages.composed)
            .into_iter()
            .find(|form| !form.inline)
            .unwrap();
        let key = form.questions[0].key.clone();
        state
            .transcript_view
            .page_answers
            .push(crate::transcript::page_answers::PageAnswers {
                page_id: form.id.clone(),
                title: form.title.clone(),
                answers: json!({ key: "No" }),
                tags: Vec::new(),
                by: None,
                outside: false,
                autopilot: false,
            });
        *state.transcript_view.askers =
            crate::transcript::open_questions::askers(&state.messages.composed, &[form.id.clone()]);
        let inline = state.transcript_view.question_forms[0].id.clone();
        let projected = crate::questions::forms::project(&state);
        assert_eq!(projected[&inline]["state"], "answered");
        assert_eq!(projected[&inline]["drafts"][0]["indices"][0], 1);
    }

    /// Q55 asked and answered with Yes, then used again for another question: the two forms.
    fn reused_tag() -> (ChatState, String, String) {
        let old_text = "- Q55: Ship the build? [Yes](ghostex-answer:Q55) [No](ghostex-answer:Q55)";
        let new_text =
            "- Q55: Rename the branch? [Yes](ghostex-answer:Q55) [No](ghostex-answer:Q55)";
        let mut state = state_after(&[("m1", old_text), ("m3", new_text)]);
        let (old, new) = ids(&state);
        let old_form = state.transcript_view.question_forms[0].clone();
        let answers =
            crate::transcript::question_forms::answers_message(&old_form, &json!({"Q55": "Yes"}));
        let envelope: ghostex_gx_protocol::ChatMessage = serde_json::from_value(json!({
            "id": "u1", "role": "user", "source": "transcript", "timestamp": 2,
            "blocks": [{"type": "text", "text": answers}],
        }))
        .unwrap();
        state
            .messages
            .composed
            .insert(1, std::sync::Arc::new(envelope));
        state
            .transcript_view
            .page_answers
            .push(crate::transcript::page_answers::PageAnswers {
                page_id: old.clone(),
                title: old_form.title.clone(),
                answers: json!({"Q55": "Yes"}),
                tags: Vec::new(),
                by: None,
                outside: false,
                autopilot: false,
            });
        *state.transcript_view.askers =
            crate::transcript::open_questions::askers(&state.messages.composed, &[old.clone()]);
        (state, old, new)
    }

    /// Issue #579: a one-click question that reuses a tag answered before it was asked is its own
    /// question: open, not "Sent · Change", and a click answers it rather than the old one.
    #[test]
    fn a_tag_reused_after_its_answer_is_answered_on_its_own() {
        let (mut state, old, new) = reused_tag();
        assert_eq!(copies(&state, &new), [new.clone()]);
        let projected = crate::questions::forms::project(&state);
        assert_eq!(projected[&old]["state"], "answered");
        assert_eq!(projected[&old]["askedAgain"], false);
        assert_eq!(projected[&new]["state"], "open");
        let context = ChatContext::default();
        let text = sent_text(&pick(&mut state, &context, &new, 1, ""));
        assert!(text.contains(&format!("page=\"{new}\"")), "{text}");
        assert!(!text.contains("Changed from"), "{text}");
    }

    #[test]
    fn a_pill_for_a_reused_tag_leaves_the_older_question_as_it_was() {
        let (mut state, old, new) = reused_tag();
        let pill: ghostex_gx_protocol::ChatMessage = serde_json::from_value(json!({
            "id": "u2", "role": "user", "source": "transcript", "timestamp": 4,
            "blocks": [{"type": "text", "text": "[Rename the branch?](answering:Q55) No"}],
        }))
        .unwrap();
        state.messages.composed.push(std::sync::Arc::new(pill));
        *state.transcript_view.askers =
            crate::transcript::open_questions::askers(&state.messages.composed, &[old.clone()]);
        // The change of the new one waits in the chat box.
        let waiting = std::collections::BTreeMap::from([("Q55".to_string(), "Yes".to_string())]);
        state.composer.in_box = crate::state::Stamped::new(waiting);
        let projected = crate::questions::forms::project(&state);
        assert_eq!(projected[&old]["state"], "answered");
        assert_eq!(projected[&old]["drafts"][0]["indices"], json!([0]));
        assert_eq!(projected[&old]["changing"], false);
        assert!(projected[&old].get("inBox").is_none());
        assert_eq!(projected[&new]["state"], "answered");
        assert_eq!(projected[&new]["drafts"][0]["indices"], json!([1]));
        assert_eq!(projected[&new]["changing"], true);
        assert_eq!(projected[&new]["inBox"], "Yes");
    }
}
