//! The reader's side of a question form (a ```questions block, `transcript/question_forms.rs`):
//! picking choices, the note or text answer, sending the answers to the agent, and the saved picks.
//!
//! A choice question's picks follow the page kit (`server/src/visual_pages/kit.rs`): its
//! recommended choices start picked (`FormQuestion::preselected`, the SessionChat 2026-11-28
//! DECISION in packages/gx-visual/src/questions.rs), clicking a pick again clears it, one of N
//! replaces the pick while many of N toggles, and typing in the box under the choices without
//! picking one sends `"Other"` with that text as its note (picking a choice plus typing sends the
//! choice with the text as its note). A question left blank when the form is sent goes to the agent
//! as `"skipped"`. The `<ghostex-page-answers>` message
//! uses the normal chat send unless the Advanced setting asks to wait for the turn to end. The form
//! reads Answered once the transcript carries the message.

use std::collections::BTreeMap;

use serde_json::{json, Map, Value};

use crate::document::QuestionDraft;
use crate::effect::Effect;
use crate::event::StorageKey;
use crate::questions::drafts::{decode_drafts, encode_drafts, form_drafts_key, AnswerDrafts};
use crate::state::{ChatContext, ChatState, FormSend, FormState, PendingSend, Stamped};
use crate::transcript::question_forms::{
    answers_message, is_other_choice, notes_key, takes_notes, QuestionForm, NOTE_SUFFIX,
    OTHER_CHOICE, SKIPPED,
};
use crate::wire::{ChatRpcMethod, RpcOutcome};

/// Every form the chat can act on: the transcript's, and the one the Resources modal read back
/// for an item older than the loaded rows (`questions/resource_modal.rs`).
fn all_forms(state: &ChatState) -> impl Iterator<Item = &QuestionForm> {
    state
        .transcript_view
        .question_forms
        .iter()
        .chain(crate::questions::resource_modal::fetched_form(state))
}

pub(crate) fn form<'a>(state: &'a ChatState, id: &str) -> Option<&'a QuestionForm> {
    all_forms(state).find(|form| form.id == id && form.error.is_empty())
}

/// The answers the transcript already carries for this form.
pub(crate) fn received_answers<'a>(state: &'a ChatState, id: &str) -> Option<&'a Value> {
    let in_transcript = state
        .transcript_view
        .page_answers
        .iter()
        .find(|answers| answers.page_id == id);
    received_answers_from(state, id, in_transcript)
}

/// [`received_answers`], given the answers the transcript carries for `id` (the first of
/// `page_answers` with its id).
fn received_answers_from<'a>(
    state: &'a ChatState,
    id: &str,
    in_transcript: Option<&'a crate::transcript::page_answers::PageAnswers>,
) -> Option<&'a Value> {
    in_transcript
        .or_else(|| crate::questions::resource_modal::fetched_answers(state, id))
        .map(|answers| &answers.answers)
        .or_else(|| crate::questions::recorded_answers::answers(state, id))
        .or_else(|| {
            let entry = state
                .questions
                .forms
                .get(id)
                .filter(|entry| entry.confirmed)?;
            entry
                .send
                .as_ref()
                .map(|send| &send.answers)
                .or(entry.sent.as_ref())
        })
}

/// Whether the session's resource index records the form answered, also when its answers are
/// outside the loaded rows or wait in the queue (`questions/open_questions/waiting.rs`, `settled_by_index`).
pub(crate) fn answered_by_index(state: &ChatState, id: &str) -> bool {
    state.session.resource_index.view().form_answered(id)
}

/// Whether the session's queue holds active answers for the form.
pub(crate) fn queued_in_queue(state: &ChatState, id: &str) -> bool {
    queued_answer(state, id).is_some()
}

/// The active queue row carrying this form's answers: the row recorded by this client when it
/// queued the send, or the newest non-failed matching row after a reload.
pub(crate) fn queued_answer<'a>(state: &'a ChatState, id: &str) -> Option<&'a Value> {
    let queue = state.session.queue_prompts.as_ref()?;
    let matches_form = |prompt: &&Value| {
        prompt.get("state").and_then(Value::as_str) != Some("failed")
            && prompt
                .get("text")
                .and_then(Value::as_str)
                .is_some_and(|text| {
                    crate::transcript::page_answers::answers_page_ids(text)
                        .iter()
                        .any(|page_id| page_id == id)
                })
    };
    if let Some(queued_id) = state
        .questions
        .forms
        .get(id)
        .and_then(|entry| entry.queued_prompt_id.as_deref())
    {
        if let Some(row) = queue.iter().find(|prompt| {
            prompt.get("id").and_then(Value::as_str) == Some(queued_id) && matches_form(prompt)
        }) {
            return Some(row);
        }
    }
    queue
        .iter()
        .enumerate()
        .filter(|(_, prompt)| matches_form(prompt))
        .max_by_key(|(index, prompt)| {
            let created = crate::session::startup_sends::parse_iso_ms(
                prompt.get("createdAt").and_then(Value::as_str),
            )
            .unwrap_or(i64::MIN);
            (created, *index)
        })
        .map(|(_, prompt)| prompt)
}

/// Whether the form's answers are still on their way: this client is sending them or they wait in
/// the queue, and no real transcript row records them yet. The pending "You answered" card already
/// carries them as a row, so the transcript's answers alone cannot tell this apart from answered.
///
/// CDXC:SessionChat 2026-11-02 WHY:
/// A form answered while the agent worked, with "Wait for turn end before sending form answers" on, read Answered in its header while the card under it said "Waiting for the agent to finish its turn…": the pending card's row counted as the transcript carrying the answers. The header reads Queued (or Sending) until a real transcript row, this client's confirmation or the session's resource index records them.
fn awaiting_delivery(state: &ChatState, id: &str) -> bool {
    if state.questions.form_answer_index.holds(id)
        || state
            .session
            .resource_index
            .view()
            .answered_in_transcript(id)
    {
        return false;
    }
    let local =
        state.questions.forms.get(id).is_some_and(|entry| {
            !entry.confirmed && (entry.send.is_some() || entry.sent.is_some())
        });
    local || queued_in_queue(state, id)
}

/// Whether the reader can still change the form. It never waits for the saved picks: the rows
/// that find a new form are rebuilt after this family's sync, so their read can leave an event
/// late, and picks the reader makes first win over it.
pub(crate) fn open(state: &ChatState, id: &str) -> bool {
    received_answers(state, id).is_none()
        && !answered_by_index(state, id)
        && !crate::questions::later::removed_ids(state).contains(id)
        && !crate::questions::resource_modal::is_withdrawn(state, id)
        && state
            .questions
            .forms
            .get(id)
            .is_some_and(|entry| entry.send.is_none() && entry.sent.is_none())
}

/// The reader took a form's answers out of the queue before they were typed, so the form is open
/// again with its saved picks.
pub fn reopen_after_removed_answers(state: &mut ChatState, queued_prompt_id: &str) {
    let pages = state
        .pending
        .sends
        .iter()
        .find(|entry| entry.queued_prompt_id.as_deref() == Some(queued_prompt_id))
        .map(|entry| crate::transcript::page_answers::answers_page_ids(&entry.text))
        .unwrap_or_default();
    let mut changed = false;
    for page in pages {
        if let Some(entry) = state.questions.forms.get_mut(&page) {
            entry.sent = None;
            entry.sent_waiting_for_idle = false;
            entry.confirmation_boundary = None;
            entry.confirmed = false;
            entry.queued_prompt_id = None;
            changed = true;
        }
    }
    if changed {
        state.core.request_publish();
    }
}

/// The picks a form opens with before the reader touches it: each question's recommended choices.
fn opening_drafts(form: &QuestionForm) -> Vec<QuestionDraft> {
    form.questions
        .iter()
        .map(|question| QuestionDraft {
            indices: question.preselected(),
            ..QuestionDraft::default()
        })
        .collect()
}

/// Whether a question's draft answers it: a pick, words, or a skip.
pub(crate) fn draft_answered(draft: &QuestionDraft) -> bool {
    draft.skipped
        || !draft.indices.is_empty()
        || draft.other_picked
        || !draft.other.trim().is_empty()
}

/// The key the form's notes are saved under in its drafts record, beside the questions' indices.
const NOTES_DRAFT: &str = "notes";

fn save(state: &ChatState, id: &str) -> Vec<Effect> {
    let Some(entry) = state.questions.forms.get(id) else {
        return Vec::new();
    };
    let mut drafts: AnswerDrafts = entry
        .drafts
        .iter()
        .enumerate()
        // A recommended pick the reader cleared is kept too, so a reload does not pick it again.
        .filter(|(index, draft)| {
            draft_answered(draft)
                || form(state, id)
                    .and_then(|form| form.questions.get(*index))
                    .is_some_and(|question| !question.preselected().is_empty())
        })
        .map(|(index, draft)| (index.to_string(), draft.clone()))
        .collect();
    if !entry.notes.trim().is_empty() {
        drafts.insert(
            NOTES_DRAFT.to_string(),
            QuestionDraft {
                other: entry.notes.clone(),
                ..QuestionDraft::default()
            },
        );
    }
    vec![Effect::WriteStorage {
        key: form_drafts_key(&state.identity.session_key, id),
        value: encode_drafts(&drafts),
        durable: false,
    }]
}

/// `formChoice {form, question, choice}`: a click on a choice.
pub fn pick(
    state: &mut ChatState,
    context: &ChatContext,
    id: &str,
    question: usize,
    choice: usize,
) -> Vec<Effect> {
    if !open(state, id) {
        return Vec::new();
    }
    let Some(asked) = form(state, id)
        .and_then(|form| form.questions.get(question))
        .cloned()
    else {
        return Vec::new();
    };
    if asked.text || choice >= asked.choices.len() {
        return Vec::new();
    }
    let Some(entry) = state.questions.forms.get_mut(id) else {
        return Vec::new();
    };
    entry.touched = true;
    let Some(draft) = entry.drafts.get_mut(question) else {
        return Vec::new();
    };
    // A pick unskips a question an earlier version saved as skipped, and clears any legacy Other pick.
    draft.skipped = false;
    draft.other_picked = false;
    let index = choice as u32;
    if asked.multiple {
        match draft.indices.iter().position(|picked| *picked == index) {
            Some(at) => {
                draft.indices.remove(at);
            }
            None => {
                draft.indices.push(index);
                draft.indices.sort_unstable();
            }
        }
    } else if draft.indices == [index] {
        draft.indices.clear();
    } else {
        draft.indices = vec![index];
    }
    let picked_choice = draft.indices == [index];
    state.core.request_publish();
    let mut effects = save(state, id);
    // CDXC:SessionChat 2026-10-16 DECISION: User: "please add a setting to enable the behavior ... but keep it disabled by default. and in case this is enabled and here's only 1 question in the card then just seelcting sends in that case", "make it an advanced setting". With Send when you pick an answer on (`chatSendOnPick`), picking a choice sends the form at once, but only for a form of exactly one single-choice question: never two or more, a multi-select, or a text question. It goes through `send`, the form's one send path. The same rule sends an agent's async question card (`async_question_option_picked` in questions/actions.rs).
    // With tapped answers going into the chat box, the card's button puts it there instead.
    if state.core.send_on_pick_enabled
        && !crate::questions::box_answers::applies(state)
        && picked_choice
        && !asked.multiple
        && form(state, id).is_some_and(|form| form.questions.len() == 1)
    {
        effects.extend(send(state, context, id));
    }
    effects
}

/// `formText {form, question, text}`: the question's custom answer / note, or a text question's
/// answer.
pub fn write(state: &mut ChatState, id: &str, question: usize, text: &str) -> Vec<Effect> {
    if !open(state, id) {
        return Vec::new();
    }
    // Typing an answer unskips a question an earlier version saved as skipped.
    let unskips = !text.trim().is_empty();
    let Some(entry) = state.questions.forms.get_mut(id) else {
        return Vec::new();
    };
    entry.touched = true;
    let Some(draft) = entry.drafts.get_mut(question) else {
        return Vec::new();
    };
    draft.other = text.to_string();
    draft.other_picked = false;
    if unskips {
        draft.skipped = false;
    }
    state.core.request_publish();
    save(state, id)
}

/// One of a form's text boxes: a question's (its note, or a text question's answer) or the form's
/// own notes box. A renderer names it `slot`: the question's index, or `"notes"`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FormBox {
    Question(usize),
    Notes,
}

impl FormBox {
    /// The notes box's `slot`.
    const NOTES: &'static str = "notes";

    pub fn of(slot: &Value) -> Option<Self> {
        match slot {
            Value::String(slot) if slot == Self::NOTES => Some(Self::Notes),
            slot => slot.as_u64().map(|index| Self::Question(index as usize)),
        }
    }

    pub fn to_json(self) -> Value {
        match self {
            Self::Question(index) => json!(index),
            Self::Notes => json!(Self::NOTES),
        }
    }

    /// The box's name in a form's `dictated`: the question's index, or `notes`.
    pub fn key(self) -> String {
        match self {
            Self::Question(index) => index.to_string(),
            Self::Notes => Self::NOTES.to_string(),
        }
    }
}

/// The text of the form's box while the reader can still write in it (`write`, `write_notes`);
/// `None` once the form was sent, answered or withdrawn, when the chat no longer has the form, or
/// when the form has no such box. The form as the chat holds it now decides: the picks of a form
/// the transcript replaced are kept (`sync` never drops them) and are not a box.
pub(crate) fn box_text<'a>(state: &'a ChatState, id: &str, slot: FormBox) -> Option<&'a str> {
    if !open(state, id) {
        return None;
    }
    let asked = form(state, id)?;
    let entry = state.questions.forms.get(id)?;
    match slot {
        FormBox::Question(question) => {
            asked.questions.get(question)?;
            entry.drafts.get(question).map(|draft| draft.other.as_str())
        }
        FormBox::Notes => takes_notes(asked).then_some(entry.notes.as_str()),
    }
}

/// `formNotes {form, text}`: the form's own notes box, under the last question.
///
/// CDXC:SessionChat 2026-10-14 DECISION: User: "please add a text area below the last question when asking questions inline in the chat view if there's more than 1 questino being asked which lets the user add more notes there if he wants (make it consisnt with the rest of the question card UI pls)". A form of two or more questions ends with an optional notes box (desktop and phone, drawn like a question's note box); its text reaches the agent last in the answers, under "Additional notes", is kept with the form's saved picks, and an empty box sends exactly what the form sent before.
pub fn write_notes(state: &mut ChatState, id: &str, text: &str) -> Vec<Effect> {
    if !open(state, id) || !form(state, id).is_some_and(takes_notes) {
        return Vec::new();
    }
    let Some(entry) = state.questions.forms.get_mut(id) else {
        return Vec::new();
    };
    entry.touched = true;
    entry.notes = text.to_string();
    state.core.request_publish();
    save(state, id)
}

/// The answers as the agent receives them, keyed like the page kit's. gxserver's voice agent
/// builds its answers with this too (server/src/voice_agent/question_forms.rs), so they match a
/// form sent from the chat.
pub fn answers(form: &QuestionForm, drafts: &[QuestionDraft], notes: &str) -> Value {
    let mut out = Map::new();
    for (asked, draft) in form.questions.iter().zip(drafts) {
        let note = draft.other.trim();
        if draft.skipped {
            out.insert(asked.key.clone(), json!(SKIPPED));
            if !asked.text && !note.is_empty() {
                out.insert(format!("{}{NOTE_SUFFIX}", asked.key), json!(note));
            }
            continue;
        }
        if asked.text {
            out.insert(
                asked.key.clone(),
                if note.is_empty() {
                    Value::Null
                } else {
                    json!(note)
                },
            );
            continue;
        }
        let mut picked: Vec<Value> = draft
            .indices
            .iter()
            .filter_map(|index| asked.choices.get(*index as usize))
            .map(|choice| json!(choice.value))
            .collect();
        if draft.other_picked || (picked.is_empty() && !note.is_empty()) {
            picked.push(json!(OTHER_CHOICE));
        }
        let value = if asked.multiple {
            if picked.is_empty() {
                Value::Null
            } else {
                Value::Array(picked)
            }
        } else {
            picked.into_iter().next().unwrap_or(Value::Null)
        };
        out.insert(asked.key.clone(), value);
        if !note.is_empty() {
            out.insert(format!("{}{NOTE_SUFFIX}", asked.key), json!(note));
        }
    }
    let notes = notes.trim();
    if takes_notes(form) && !notes.is_empty() {
        out.insert(notes_key(form), json!(notes));
    }
    Value::Object(out)
}

/// `formSend {form}`: the answers go to the agent as a chat message.
///
/// CDXC:SessionChat 2026-11-01 DECISION: User: "No we shouldn't send right away, we should just send normally, it'll send the message after tool call finishes". This supersedes the 2026-10-11 queue-until-idle rule; the Advanced toggle keeps it available.
pub fn send(state: &mut ChatState, context: &ChatContext, id: &str) -> Vec<Effect> {
    if !open(state, id) {
        return Vec::new();
    }
    let Some((form, answers)) = answers_to_send(state, id) else {
        return Vec::new();
    };
    dispatch_answers(state, context, &form, answers)
}

/// The form `id` with the answers its Send sends now.
pub(crate) fn answers_to_send(state: &ChatState, id: &str) -> Option<(QuestionForm, Value)> {
    let form = form(state, id).cloned()?;
    let (mut drafts, notes) = state
        .questions
        .forms
        .get(id)
        .map(|entry| (entry.drafts.clone(), entry.notes.clone()))
        .unwrap_or_default();
    // A question left blank is sent as `"skipped"` (the SessionChat 2026-12-24 DECISION on `SKIPPED` in packages/gx-visual/src/questions.rs), so a form may be sent with any number of questions unanswered, all of them included.
    drafts.resize(form.questions.len(), QuestionDraft::default());
    for draft in drafts.iter_mut().filter(|draft| !draft_answered(draft)) {
        draft.skipped = true;
    }
    let answers = answers(&form, &drafts, &notes);
    Some((form, answers))
}

/// Sends `answers` for `form` as the agent's `<ghostex-page-answers>` message and records the send
/// on the form's entry, whatever the form's state: `send` checks the form is open first,
/// and a one-click answer that changes a sent one sends again (`questions/inline_answers.rs`).
pub(crate) fn dispatch_answers(
    state: &mut ChatState,
    context: &ChatContext,
    form: &QuestionForm,
    answers: Value,
) -> Vec<Effect> {
    let text = answers_message(form, &answers);
    dispatch_answers_text(state, context, form, answers, text, None, false)
}

/// Sends `text` carrying `answers` for `form` (for example a single envelope, or a queued message
/// whose other envelopes and prose are preserved when one inline answer changes) and records the
/// send on `form`'s entry.
pub(crate) fn dispatch_answers_text(
    state: &mut ChatState,
    context: &ChatContext,
    form: &QuestionForm,
    answers: Value,
    text: String,
    combined_pending_id: Option<String>,
    combined_recovery: bool,
) -> Vec<Effect> {
    let id = form.id.as_str();
    let queue_until_idle = state.core.answers_wait_for_idle;
    let request_id = state.core.allocate_request_id();
    let params = json!({
        "text": text,
        "sendRequestId": format!("question-form-{id}-{}", context.now_millis()),
    });
    let effect = Effect::SendRpc {
        request_id,
        method: if queue_until_idle {
            ChatRpcMethod::QueueSessionChatPrompt
        } else {
            ChatRpcMethod::SendSessionChatMessage
        },
        params: Box::new(params.clone()),
    };
    let last_message = state.messages.list.last();
    let boundary = PendingSend {
        sent_at_ms: context.now_millis(),
        after_message_id: last_message.map(|message| message.id.clone()),
        after_message_timestamp: last_message.map_or(Some(i64::MIN), |message| message.timestamp),
        // A bounded replacement can bring an earlier confirmed answer back after the boundary
        // row has left; it must not hide an identical, genuinely new send.
        matching_occurrence: state.questions.forms.get(id).and_then(|form| {
            let used = form.confirmed_message_ids.len()
                + form
                    .confirmed_queue_answers
                    .iter()
                    .filter(|(_, value, row)| {
                        *value == answers && !form.confirmed_message_ids.contains(row)
                    })
                    .count();
            (used != 0).then(|| u32::try_from(used).unwrap_or(u32::MAX).saturating_add(1))
        }),
        ..PendingSend::default()
    };
    let combined_recovery = combined_recovery.then(|| crate::state::CombinedFormSend {
        pending_id: combined_pending_id,
        text: text.clone(),
        echo_seed: PendingSend {
            id: format!("answers-combined-{request_id}"),
            text,
            sent_at_ms: boundary.sent_at_ms,
            after_message_id: boundary.after_message_id.clone(),
            after_message_timestamp: boundary.after_message_timestamp,
            matching_occurrence: boundary.matching_occurrence,
            ..PendingSend::default()
        },
    });
    if let Some(entry) = state.questions.forms.get_mut(id) {
        entry.error = None;
        entry.confirmation_boundary = Some(boundary);
        entry.confirmed = false;
        entry.queued_prompt_id = None;
        entry.send = Some(FormSend {
            request_id,
            answers,
            params,
            queue_until_idle,
            retry: Default::default(),
            combined_recovery,
        });
    }
    state.core.request_publish();
    vec![effect]
}

/// Clears delivery state and restores user picks when a combined take-back resend fails.
fn reopen_failed_combined_form(state: &mut ChatState, id: &str, answers_override: Option<Value>) {
    let form_def = form(state, id).cloned();
    let Some(entry) = state.questions.forms.get_mut(id) else {
        return;
    };
    let taken_sent = entry.sent.take();
    if let Some(form_def) = form_def.as_ref() {
        let restore = answers_override.as_ref().or(taken_sent.as_ref());
        if let Some(answers) = restore {
            if answers_override.is_some()
                || entry.drafts.len() != form_def.questions.len()
                || (!entry.drafts.iter().any(draft_answered) && entry.notes.trim().is_empty())
            {
                entry.drafts = drafts_from_answers(form_def, answers);
                entry.notes = notes_from_answers(form_def, answers);
                entry.touched = true;
            }
        }
    }
    entry.sent_waiting_for_idle = false;
    entry.confirmation_boundary = None;
    entry.confirmed = false;
    entry.queued_prompt_id = None;
    entry.error = None;
}

/// The send's answer, or `None` when the id is not a form's.
pub fn rpc_settled(
    state: &mut ChatState,
    request_id: u64,
    outcome: &RpcOutcome,
) -> Option<Vec<Effect>> {
    let id = state
        .questions
        .forms
        .iter()
        .find(|(_, entry)| {
            entry
                .send
                .as_ref()
                .is_some_and(|send| send.request_id == request_id)
        })
        .map(|(id, _)| id.clone())?;
    let mut sent = state.questions.forms.get_mut(&id)?.send.take()?;
    state.core.request_publish();
    if crate::questions::unreachable_retry::Retry::wait_out(&mut sent.retry, outcome) {
        // gxserver never answered: the answers stay on their way and go again once it is back.
        if let Some(entry) = state.questions.forms.get_mut(&id) {
            entry.send = Some(sent);
        }
        return Some(Vec::new());
    }
    match outcome {
        // The saved picks stay until the transcript carries the answers (`sync`).
        RpcOutcome::Ok { result } => {
            // A Ghostex Collab guest's answers wait for the chat's owner (Ask me): they are not on
            // their way to the agent, so no echo stands for them and the chat is not working.
            if let Some(held_id) = result
                .pointer("/collab/heldId")
                .and_then(Value::as_str)
                .filter(|_| result.pointer("/collab/held") == Some(&Value::Bool(true)))
            {
                let echo = format!("answers:{id}");
                state.pending.sends.retain(|entry| entry.id != echo);
                state.messages.new_composition_identity();
                if let Some(entry) = state.questions.forms.get_mut(&id) {
                    entry.sent = Some(sent.answers);
                    entry.sent_waiting_for_idle = false;
                    entry.held_for_owner = Some(held_id.to_string());
                }
                return Some(Vec::new());
            }
            let queued_prompt_id = result
                .get("queuedPromptId")
                .and_then(Value::as_str)
                .or_else(|| {
                    sent.queue_until_idle
                        .then(|| result.pointer("/prompt/id").and_then(Value::as_str))
                        .flatten()
                })
                .filter(|prompt_id| !prompt_id.is_empty());
            if !sent.queue_until_idle {
                // The normal send may reach a busy agent's own input before its transcript
                // records it. Keep the optimistic answers card through that interval.
                if let Some(echo) = state
                    .pending
                    .sends
                    .iter_mut()
                    .find(|echo| echo.id == format!("answers:{id}"))
                {
                    if let Some(delivery) = echo.startup_delivery.as_mut() {
                        delivery.state = "sending".to_string();
                    }
                }
            }
            if let Some(entry) = state.questions.forms.get_mut(&id) {
                entry.sent = Some(sent.answers);
                entry.sent_waiting_for_idle = sent.queue_until_idle;
                if let Some(prompt_id) = queued_prompt_id {
                    entry.queued_prompt_id = Some(prompt_id.to_string());
                    crate::session::answer_echoes::remember_current_receipt(entry);
                }
            }
            if let Some(prompt_id) = queued_prompt_id {
                let mut detached = None;
                if let Some(echo) = state.pending.sends.iter_mut().find(|echo| {
                    echo.id == format!("answers:{id}")
                        && echo.queued_prompt_id.as_deref() != Some(prompt_id)
                }) {
                    // The queue broadcast may have paired an identical, different send first.
                    // Keep its receipt even if it has already left the queue.
                    if let Some(other_id) = echo.queued_prompt_id.as_deref() {
                        let mut other = echo.clone();
                        other.id = format!("startup:{other_id}");
                        other.matching_occurrence =
                            Some(other.matching_occurrence.unwrap_or(1).saturating_add(1));
                        detached = Some(other);
                    }
                    echo.queued_prompt_id = Some(prompt_id.to_string());
                    echo.left_queue_at_ms = None;
                    if let Some(delivery) = echo.startup_delivery.as_mut() {
                        delivery.prompt_id = prompt_id.to_string();
                        delivery.state = "sending".to_string();
                        delivery.error_message = None;
                        delivery.wait_reason = None;
                    }
                }
                if let Some(other) = detached.filter(|other| {
                    !state
                        .pending
                        .sends
                        .iter()
                        .any(|entry| entry.queued_prompt_id == other.queued_prompt_id)
                }) {
                    state.pending.sends.push(other);
                }
            }
            // The queue answers with its whole new strip, which carries the answers' row: the card
            // the send drew keeps its place instead of waiting for the queue's broadcast.
            if let Some(queue) = result.get("queue").and_then(Value::as_array) {
                let queue_version = result.get("queueVersion").and_then(Value::as_u64);
                crate::session::apply::apply_server_queue_versioned(
                    state,
                    queue,
                    queue_version,
                    true,
                );
            }
            Some(Vec::new())
        }
        RpcOutcome::Err { message, code, .. } => {
            if let Some(combined) = sent.combined_recovery {
                let echo = combined
                    .pending_id
                    .as_deref()
                    .and_then(|pending_id| {
                        let found = state
                            .pending
                            .sends
                            .iter()
                            .find(|entry| entry.id == pending_id)
                            .cloned();
                        crate::session::sends::drop_send(state, pending_id);
                        found
                    })
                    .unwrap_or(combined.echo_seed);
                let answers_echo_id = format!("answers:{id}");
                state
                    .pending
                    .sends
                    .retain(|entry| entry.id != answers_echo_id);
                reopen_failed_combined_form(state, &id, Some(sent.answers));
                for sibling_id in crate::transcript::page_answers::answers_page_ids(&combined.text)
                {
                    if sibling_id == id {
                        continue;
                    }
                    let should_reopen =
                        state.questions.forms.get(&sibling_id).is_some_and(|entry| {
                            !entry.confirmed && entry.send.is_none() && entry.sent.is_some()
                        }) && !state.questions.form_answer_index.holds(&sibling_id)
                            && !answered_by_index(state, &sibling_id)
                            && !queued_in_queue(state, &sibling_id)
                            && crate::questions::recorded_answers::answers(state, &sibling_id)
                                .is_none()
                            && crate::questions::resource_modal::fetched_answers(
                                state,
                                &sibling_id,
                            )
                            .is_none();
                    if should_reopen {
                        let sibling_queued_id = state
                            .questions
                            .forms
                            .get(&sibling_id)
                            .and_then(|entry| entry.queued_prompt_id.clone());
                        let sibling_echo_id = format!("answers:{sibling_id}");
                        let sibling_startup_id = sibling_queued_id
                            .as_deref()
                            .map(|prompt_id| format!("startup:{prompt_id}"));
                        state.pending.sends.retain(|entry| {
                            entry.id != sibling_echo_id
                                && sibling_startup_id
                                    .as_deref()
                                    .is_none_or(|startup_id| entry.id != startup_id)
                        });
                        reopen_failed_combined_form(state, &sibling_id, None);
                    }
                }
                let send_request_id = sent
                    .params
                    .get("sendRequestId")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                crate::composer::delivery::keep_failed_combined_send(
                    state,
                    echo,
                    combined.text,
                    sent.queue_until_idle,
                    send_request_id,
                    message,
                    code.as_deref(),
                );
            } else if let Some(entry) = state.questions.forms.get_mut(&id) {
                entry.error = Some(message.clone());
            }
            Some(Vec::new())
        }
    }
}

/// Adopts a form's saved picks.
pub fn storage_loaded(state: &mut ChatState, id: &str, value: Option<&str>) {
    let saved = value.map(decode_drafts).unwrap_or_default();
    if let Some(entry) = state
        .questions
        .forms
        .get_mut(id)
        .filter(|entry| !entry.touched)
    {
        for (index, draft) in entry.drafts.iter_mut().enumerate() {
            if let Some(stored) = saved.get(&index.to_string()) {
                *draft = stored.clone();
            }
        }
        if let Some(stored) = saved.get(NOTES_DRAFT) {
            entry.notes = stored.other.clone();
        }
    }
    state.core.request_publish();
}

/// Gives every open form its blank picks and asks for the saved ones, once, and forgets the saved
/// picks of a form whose answers the transcript now carries.
pub fn sync(state: &mut ChatState) -> Vec<Effect> {
    let mut effects = Vec::new();
    let session_key = state.identity.session_key.clone();
    let answered: std::collections::HashSet<&str> = state
        .transcript_view
        .page_answers
        .iter()
        .map(|answers| answers.page_id.as_str())
        .chain(
            state
                .questions
                .resource_modal
                .iter()
                .filter(|modal| modal.answers.is_some())
                .map(|modal| modal.id.as_str()),
        )
        .collect();
    let index = state.session.resource_index.view();
    // Runs on every event: the forms are only borrowed mutably for the ones that change, so their
    // stamp (`state::Stamped`) stays put otherwise.
    let cleared: Vec<String> = state
        .questions
        .forms
        .iter()
        .filter(|(id, entry)| {
            !entry.cleared && (answered.contains(id.as_str()) || index.answered_in_transcript(id))
        })
        .map(|(id, _)| id.clone())
        .collect();
    drop(answered);
    for id in cleared {
        if let Some(entry) = state.questions.forms.get_mut(&id) {
            entry.cleared = true;
        }
        effects.push(Effect::WriteStorage {
            key: form_drafts_key(&session_key, &id),
            value: None,
            durable: false,
        });
    }
    // A form that takes no more text has no copy left to be behind (`questions/dictation.rs`):
    // one whose answers the transcript carries, and one gxserver lists as removed. Any other can
    // take text again: a removal can still fail, answers that are sending or queued can come
    // back, and Withdrawn is how the Resources modal reads a form, not the form's end.
    if !state.questions.dictations.is_empty() {
        let forms = &state.questions.forms;
        let removed = &state.session.removed_question_ids;
        state.questions.dictations.retain(|id, _| {
            !removed.contains(id) && forms.get(id).is_none_or(|entry| !entry.cleared)
        });
    }
    let open_forms: Vec<(String, usize)> = all_forms(state)
        .filter(|form| {
            form.error.is_empty()
                && received_answers(state, &form.id).is_none()
                && !answered_by_index(state, &form.id)
        })
        .map(|form| (form.id.clone(), form.questions.len()))
        .collect();
    for (id, count) in open_forms {
        if state
            .questions
            .forms
            .get(&id)
            .is_some_and(|entry| entry.load_requested)
        {
            continue;
        }
        let opening = form(state, &id).map(opening_drafts).unwrap_or_default();
        let entry = state.questions.forms.entry(id.clone()).or_default();
        entry.load_requested = true;
        entry.drafts = opening;
        entry.drafts.resize(count, QuestionDraft::default());
        effects.push(Effect::ReadStorage {
            key: form_drafts_key(&session_key, &id),
        });
    }
    effects
}

/// The answers as the form shows them once sent: the picks they name.
fn drafts_from_answers(form: &QuestionForm, answers: &Value) -> Vec<QuestionDraft> {
    form.questions
        .iter()
        .map(|asked| {
            let value = answers.get(&asked.key).unwrap_or(&Value::Null);
            let note = answers
                .get(format!("{}{NOTE_SUFFIX}", asked.key))
                .and_then(Value::as_str)
                .unwrap_or_default();
            if value.as_str() == Some(SKIPPED) {
                return QuestionDraft {
                    other: if asked.text {
                        String::new()
                    } else {
                        note.to_string()
                    },
                    skipped: true,
                    ..QuestionDraft::default()
                };
            }
            if asked.text {
                return QuestionDraft {
                    other: value.as_str().unwrap_or_default().to_string(),
                    ..QuestionDraft::default()
                };
            }
            let values: Vec<&str> = match value {
                Value::Array(items) => items.iter().filter_map(Value::as_str).collect(),
                Value::String(text) => vec![text.as_str()],
                _ => Vec::new(),
            };
            QuestionDraft {
                indices: asked
                    .choices
                    .iter()
                    .enumerate()
                    .filter(|(_, choice)| values.contains(&choice.value.as_str()))
                    .map(|(index, _)| index as u32)
                    .collect(),
                other: note.to_string(),
                other_picked: values.iter().any(|value| is_other_choice(value)),
                skipped: false,
            }
        })
        .collect()
}

/// The form's notes as the answers carry them.
fn notes_from_answers(form: &QuestionForm, answers: &Value) -> String {
    answers
        .get(notes_key(form))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// Everything [`project`] reads, kept beside the map it built (`document::AssembleCache`).
///
/// CDXC:SessionChat 2026-11-09 WHY:
/// User: "ghostex app gets slower with time until it becomes super slow". Every chat event assembled the document again, and projecting the question forms (every form of the chat written out with its picks, links and state) was a third of an event on the Main Coordinator chat, and the largest part of the document, which was then compared with the last one and dropped value by value. Nothing in the projection reads the clock or the transcript rows, so the map is kept while what it reads is equal and handed to the next document as the same shared map.
/// The parts of the questions state the kept projections read (the forms, the board's question
/// rows): not the content scan, the open-questions pill's state or the prompt card's, which move
/// with every reply and every keystroke in a question card.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct QuestionsInputs {
    forms: Stamped<BTreeMap<String, FormState>>,
    form_answer_index: Stamped<crate::session::answer_echoes::AnswerIndex>,
    inline_answers: Stamped<crate::questions::inline_answers::InlineAnswersState>,
    later: Stamped<crate::questions::later::LaterState>,
    recorded_answers: Stamped<crate::questions::recorded_answers::RecordedAnswers>,
    resource_modal: Stamped<Option<crate::questions::resource_modal::ResourceModal>>,
    /// The core's name every form carries (`core`, `questions/dictation.rs`).
    core_id: String,
}

impl QuestionsInputs {
    pub(crate) fn of(questions: &crate::state::QuestionsState) -> Self {
        Self {
            forms: questions.forms.clone(),
            form_answer_index: questions.form_answer_index.clone(),
            inline_answers: questions.inline_answers.clone(),
            later: questions.later.clone(),
            recorded_answers: questions.recorded_answers.clone(),
            resource_modal: questions.resource_modal.clone(),
            core_id: questions.core_id.clone(),
        }
    }

    /// Whether `questions` holds exactly these inputs: their stamps first, the values only for a
    /// stamp that moved ([`Stamped::same_as`]).
    pub(crate) fn matches(&mut self, questions: &crate::state::QuestionsState) -> bool {
        // CDXC:SessionChat 2026-11-11 WHY: every input is named (no `..`), so one added to this
        // struct fails the build here until it is compared below too: a kept part checked on fewer
        // inputs than it was built from would serve a stale value.
        let Self {
            forms,
            form_answer_index,
            inline_answers,
            later,
            recorded_answers,
            resource_modal,
            core_id,
        } = self;
        forms.same_as(&questions.forms)
            && form_answer_index.same_as(&questions.form_answer_index)
            && inline_answers.same_as(&questions.inline_answers)
            && later.same_as(&questions.later)
            && recorded_answers.same_as(&questions.recorded_answers)
            && resource_modal.same_as(&questions.resource_modal)
            && *core_id == questions.core_id
    }
}

/// The tags work items ask (`extras::work_cards::card_tags`), with the stamp of the coordinator
/// threads they were read from, so they are read again only when those moved.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CardTags {
    threads: u64,
    /// The stamp of the session's own work (`extras::work_source`), which an ordinary session's
    /// asks come from.
    own_work: u64,
    tags: std::collections::BTreeSet<String>,
}

impl CardTags {
    pub(crate) fn of(state: &ChatState) -> Self {
        Self {
            threads: state.session.coordinator_threads.stamp(),
            own_work: state.session.session_work.stamp(),
            tags: crate::extras::work_cards::card_tags(state),
        }
    }

    pub(crate) fn matches(&mut self, state: &ChatState) -> bool {
        // CDXC:SessionChat 2026-11-11 WHY: every input is named (no `..`), so one added to this
        // struct fails the build here until it is compared below too: a kept part checked on fewer
        // inputs than it was built from would serve a stale value.
        let Self {
            threads,
            own_work,
            tags,
        } = self;
        let now = state.session.coordinator_threads.stamp();
        let own_now = state.session.session_work.stamp();
        if *threads == now && *own_work == own_now {
            return true;
        }
        if *tags != crate::extras::work_cards::card_tags(state) {
            return false;
        }
        *threads = now;
        *own_work = own_now;
        true
    }

    pub(crate) fn tags(&self) -> &std::collections::BTreeSet<String> {
        &self.tags
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FormsInputs {
    question_forms: Stamped<Vec<QuestionForm>>,
    askers: Stamped<Vec<crate::transcript::open_questions::Asker>>,
    page_answers: Stamped<Vec<crate::transcript::page_answers::PageAnswers>>,
    questions: QuestionsInputs,
    queue_prompts: Stamped<Option<Vec<Value>>>,
    resource_index_stamp: u64,
    resource_index_forms_digest: u128,
    modal_withdrawn: bool,
    later_question_ids: Stamped<Vec<String>>,
    removed_question_ids: Stamped<Vec<String>>,
    collab: Stamped<Option<Value>>,
    collab_guest: Stamped<Option<Value>>,
    /// The tags work items ask, which cover a form (`extras::work_cards::card_tags`).
    card_tags: CardTags,
    /// The questions the chat box answers (`questions/box_answers.rs`).
    in_box: Stamped<crate::questions::box_answers::InBox>,
    /// A card's answers go into the chat box instead of being sent.
    to_chat_box: bool,
    reader_rows: ReaderRows,
}

/// The first loaded row and the reader's newest one, by id: an answer sent as a pill marks its
/// choice (`inline_answers::project_copies`), also when the question was answered before it.
type ReaderRows = (Option<String>, Option<String>);

fn reader_rows(state: &ChatState) -> (Option<&str>, Option<&str>) {
    let rows = &state.messages.composed;
    let newest = rows
        .iter()
        .rev()
        .find(|row| row.role == ghostex_gx_protocol::ChatRole::User);
    (
        rows.first().map(|row| row.id.as_str()),
        newest.map(|row| row.id.as_str()),
    )
}

fn forms_digest_of(index: &crate::questions::resource_index::ResourceIndex) -> u128 {
    if index.is_empty() {
        0
    } else {
        index.view().forms_digest()
    }
}

fn modal_withdrawn_of(state: &ChatState) -> bool {
    state
        .questions
        .resource_modal
        .as_ref()
        .is_some_and(|modal| crate::questions::resource_modal::is_withdrawn(state, &modal.id))
}

impl FormsInputs {
    fn of(state: &ChatState) -> Self {
        Self {
            question_forms: state.transcript_view.question_forms.clone(),
            askers: state.transcript_view.askers.clone(),
            page_answers: state.transcript_view.page_answers.clone(),
            questions: QuestionsInputs::of(&state.questions),
            queue_prompts: state.session.queue_prompts.clone(),
            resource_index_stamp: state.session.resource_index.stamp(),
            resource_index_forms_digest: forms_digest_of(&state.session.resource_index),
            modal_withdrawn: modal_withdrawn_of(state),
            later_question_ids: state.session.later_question_ids.clone(),
            removed_question_ids: state.session.removed_question_ids.clone(),
            collab: state.session.collab.clone(),
            collab_guest: state.session.collab_guest.clone(),
            card_tags: CardTags::of(state),
            in_box: state.composer.in_box.clone(),
            to_chat_box: crate::questions::box_answers::applies(state),
            reader_rows: {
                let (first, newest) = reader_rows(state);
                (first.map(str::to_string), newest.map(str::to_string))
            },
        }
    }

    /// Whether `state` holds exactly these inputs, by stamp where it can and by value where a
    /// stamp moved, without copies.
    fn matches(&mut self, state: &ChatState) -> bool {
        // CDXC:SessionChat 2026-11-11 WHY: every input is named (no `..`), so one added to this
        // struct fails the build here until it is compared below too: a kept part checked on fewer
        // inputs than it was built from would serve a stale value.
        let Self {
            question_forms,
            askers,
            page_answers,
            questions,
            queue_prompts,
            resource_index_stamp,
            resource_index_forms_digest,
            modal_withdrawn,
            later_question_ids,
            removed_question_ids,
            collab,
            collab_guest,
            card_tags,
            in_box,
            to_chat_box,
            reader_rows: (first_row, newest_row),
        } = self;
        question_forms.same_as(&state.transcript_view.question_forms)
            && askers.same_as(&state.transcript_view.askers)
            && page_answers.same_as(&state.transcript_view.page_answers)
            && questions.matches(&state.questions)
            && queue_prompts.same_as(&state.session.queue_prompts)
            && (*resource_index_stamp == state.session.resource_index.stamp() || {
                let digest = forms_digest_of(&state.session.resource_index);
                if *resource_index_forms_digest == digest {
                    *resource_index_stamp = state.session.resource_index.stamp();
                    true
                } else {
                    false
                }
            })
            && *modal_withdrawn == modal_withdrawn_of(state)
            && later_question_ids.same_as(&state.session.later_question_ids)
            && removed_question_ids.same_as(&state.session.removed_question_ids)
            && collab.same_as(&state.session.collab)
            && collab_guest.same_as(&state.session.collab_guest)
            && card_tags.matches(state)
            && in_box.same_as(&state.composer.in_box)
            && *to_chat_box == crate::questions::box_answers::applies(state)
            && (first_row.as_deref(), newest_row.as_deref()) == reader_rows(state)
    }
}

/// [`project`], reused while its inputs are the ones `kept` was built from.
pub fn project_kept(
    state: &ChatState,
    kept: &mut Option<(FormsInputs, crate::document::SharedForms)>,
) -> crate::document::SharedForms {
    if let Some((inputs, forms)) = kept.as_mut() {
        if inputs.matches(state) {
            return forms.clone();
        }
    }
    let forms = crate::document::SharedForms::from(project(state));
    *kept = Some((FormsInputs::of(state), forms.clone()));
    forms
}

/// The document's `questionForms`: each form with what the reader picked, or what was sent.
pub fn project(state: &ChatState) -> BTreeMap<String, Value> {
    let mut projected = project_each(state);
    crate::questions::inline_answers::project_copies(state, &mut projected);
    projected
}

fn project_each(state: &ChatState) -> BTreeMap<String, Value> {
    let card_tags = crate::extras::work_cards::card_tags(state);
    let later = crate::questions::open_questions::later_waiting(state);
    let to_chat_box = crate::questions::box_answers::applies(state);
    let removed = crate::questions::later::removed_ids(state);
    let index = state.session.resource_index.view();
    let on_the_way = crate::questions::open_questions::answers_on_the_way(state);
    // The transcript's answers by form, the first for each id as `received_answers` finds them:
    // searched once rather than once per form.
    let mut in_transcript = std::collections::HashMap::new();
    for answers in &state.transcript_view.page_answers {
        in_transcript
            .entry(answers.page_id.as_str())
            .or_insert(answers);
    }
    let received_answers =
        |state, id: &str| received_answers_from(state, id, in_transcript.get(id).copied());
    all_forms(state)
        .map(|form| {
            let entry = state.questions.forms.get(&form.id);
            let fallback = FormState::default();
            let entry = entry.unwrap_or(&fallback);
            // A guest's answers the owner still holds, also after the page reloaded.
            let held = crate::extras::collab::own_held_answers(state, &form.id);
            let sent = received_answers(state, &form.id)
                .or(entry.sent.as_ref())
                .or(held.as_ref());
            let (phase, drafts, notes) = match (sent, entry.send.as_ref()) {
                (Some(answers), _)
                    if received_answers(state, &form.id).is_some()
                        && !awaiting_delivery(state, &form.id) =>
                {
                    (
                        "answered",
                        drafts_from_answers(form, answers),
                        notes_from_answers(form, answers),
                    )
                }
                (Some(answers), _) => (
                    // Recorded in the transcript where this client's confirmation missed it.
                    if index.answered_in_transcript(&form.id) {
                        "answered"
                    } else if entry.held_for_owner.is_some()
                        || (entry.sent.is_none() && held.is_some())
                    {
                        "held"
                    } else if entry.sent_waiting_for_idle || queued_in_queue(state, &form.id) {
                        "queued"
                    } else {
                        "sending"
                    },
                    drafts_from_answers(form, answers),
                    notes_from_answers(form, answers),
                ),
                (None, Some(send)) => (
                    "sending",
                    drafts_from_answers(form, &send.answers),
                    notes_from_answers(form, &send.answers),
                ),
                // Answered where this client does not see it: from another client's queue, or
                // outside the loaded rows while `recorded_answers` reads the picks back.
                (None, None) if answered_by_index(state, &form.id) => {
                    match on_the_way.iter().find(|answers| answers.page_id == form.id) {
                        Some(queued) => (
                            "queued",
                            drafts_from_answers(form, &queued.answers),
                            notes_from_answers(form, &queued.answers),
                        ),
                        None => (
                            "answered",
                            vec![QuestionDraft::default(); form.questions.len()],
                            String::new(),
                        ),
                    }
                }
                (None, None) if entry.drafts.len() == form.questions.len() => {
                    ("open", entry.drafts.clone(), entry.notes.clone())
                }
                (None, None) => ("open", opening_drafts(form), String::new()),
            };
            // A form the reader removed without answering reads Canceled: it opens to be read but
            // takes no answer (`questions/later.rs`).
            let phase = if phase == "open" && removed.contains(&form.id) {
                "canceled"
            } else if phase == "open"
                && crate::questions::resource_modal::is_withdrawn(state, &form.id)
            {
                // Only the modal's form reads Withdrawn: it opens to be read and takes no answer.
                "withdrawn"
            } else {
                phase
            };
            let takes_notes = takes_notes(form);
            let mut value = linked_form(form);
            if let Some(object) = value.as_object_mut() {
                // Its question is a work item's ask, drawn as that card: the renderers skip it
                // (`extras::work_cards::card_tags`).
                let tags: Vec<String> = form
                    .questions
                    .iter()
                    .map(|question| question.tag.clone())
                    .collect();
                if crate::extras::work_cards::covered_by_cards(&tags, &card_tags) {
                    object.insert("coveredByCard".to_string(), json!(true));
                }
                object.insert("state".to_string(), json!(phase));
                object.insert("canSend".to_string(), json!(phase == "open"));
                // CDXC:SessionChat 2026-12-10 DECISION:
                // Issue #1526 (the Inbox dock over the chat box squeezed and covered a form in the transcript): the user picked that in the chat a Ghostex form becomes a card you click to open it floating above the chat, as its Inbox row's Answer opens it (the Resources modal, `questions/resource_modal.rs`). The transcript draws a one-line card (title, how many questions, its state pill) that opens the form in that popup; the popup and the Inbox stay where it is answered. An answered form keeps its own one-line fold (the 2026-10-12 decision below), and a form that could not be shown keeps its error card.
                object.insert("asCard".to_string(), json!(phase != "answered"));
                if phase == "queued" {
                    let status = queued_answer(state, &form.id)
                        .and_then(|row| row.get("waitReason"))
                        .and_then(Value::as_str)
                        .filter(|reason| !reason.is_empty())
                        .unwrap_or("Queued: it goes to the agent after this turn ends.");
                    object.insert("queuedStatus".to_string(), json!(status));
                }
                // CDXC:SessionChat 2026-10-12 DECISION: User: "i see the answer twice fam" (the answered form showed the picks and "Sent to the agent" while the answer message below repeated them); picked option c of docs/2026-10-12/handover-colors-and-answers/index.html: once the transcript carries a form's answers it collapses to one line (a check, the title, "Answered", a chevron) that opens the full read-only form and closes it again, collapsed by default and after a reload; the "You answered" card below stays as the record.
                object.insert(
                    "collapsed".to_string(),
                    // The Resources modal shows the answers: it never starts collapsed.
                    json!(
                        phase == "answered"
                            && !entry.expanded
                            && !crate::questions::resource_modal::is_open_for(state, &form.id)
                    ),
                );
                // Put off For later while it still waits (`questions/later.rs`).
                object.insert(
                    "later".to_string(),
                    json!(phase == "open" && later.contains(&form.id)),
                );
                object.insert("drafts".to_string(), json!(drafts));
                // A one-click question's `tagWithdrawn`, `askedAgain` and `ownAnswer` are set after,
                // across its copies (`questions/inline_answers.rs`, `project_copies`).
                // Its answer waits in the chat box, not sent yet (`questions/box_answers.rs`): the
                // words after its pill, `""` for a card.
                let in_box = crate::questions::box_answers::waiting_in_box(state, form);
                // A one-click answer the reader is changing (`questions/inline_answers.rs`), also
                // while the new one waits in the chat box: the old one is not drawn as the answer.
                let change_waits =
                    form.inline && in_box.is_some() && matches!(phase, "answered" | "queued");
                object.insert(
                    "changing".to_string(),
                    json!(
                        change_waits || state.questions.inline_answers.changing.contains(&form.id)
                    ),
                );
                if let Some(words) = in_box {
                    object.insert("inBox".to_string(), json!(words));
                }
                if to_chat_box && !form.inline {
                    object.insert("toChatBox".to_string(), json!(true));
                    object.insert("submit".to_string(), json!("Put in chat box"));
                }
                object.insert("takesNotes".to_string(), json!(takes_notes));
                object.insert("notes".to_string(), json!(notes));
                // What a box's edits carry back (`questions/dictation.rs`): this core's name, and
                // how many dictations it typed into each box that took one (`rev`).
                object.insert("core".to_string(), json!(state.questions.core_id));
                if !entry.dictated.is_empty() {
                    object.insert(
                        "dictated".to_string(),
                        Value::Object(
                            entry
                                .dictated
                                .iter()
                                .map(|(slot, rev)| (slot.clone(), json!(rev)))
                                .collect(),
                        ),
                    );
                }
                object.insert(
                    "sendError".to_string(),
                    json!(entry.error.clone().unwrap_or_default()),
                );
                // A guest's held answers say who they wait for (`extras::collab`).
                if phase == "held" {
                    object.insert(
                        "heldFor".to_string(),
                        json!(crate::extras::collab::owner_name(state)),
                    );
                }
                // The answers' call has not settled yet: a Resources modal that sent them closes
                // once it has, unless it failed (`sendError`, the form open again).
                object.insert("sendInFlight".to_string(), json!(entry.send.is_some()));
                object.insert(
                    "reconnecting".to_string(),
                    json!(entry
                        .send
                        .as_ref()
                        .is_some_and(|send| send.retry.reconnecting)),
                );
            }
            (form.id.clone(), value)
        })
        .collect()
}

thread_local! {
    /// Each form as the document carries it before its state is added, with the form it was made
    /// from, by id. The worker drives every open chat on one thread.
    static LINKED_FORMS: std::cell::RefCell<std::collections::HashMap<String, (QuestionForm, Value)>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

/// How many forms `LINKED_FORMS` holds before it starts again: a few long chats' worth.
const LINKED_FORMS_KEPT: usize = 4_096;

/// The form as JSON with its Q-tag links added (`form_links::add_links`), which depends on the
/// form alone.
///
/// CDXC:SessionChat 2026-11-08 WHY:
/// Every chat event assembles the document again, and this wrote every form of the chat out to
/// JSON and scanned its text for links each time: on a coordinator chat with ~500 forms it was the
/// largest part of an idle tick. It is kept per form and reused while the form is equal.
fn linked_form(form: &QuestionForm) -> Value {
    LINKED_FORMS.with_borrow_mut(|kept| {
        if let Some((source, value)) = kept.get(&form.id) {
            if source == form {
                return value.clone();
            }
        }
        let mut value = serde_json::to_value(form).unwrap_or_default();
        crate::questions::form_links::add_links(&mut value);
        if kept.len() >= LINKED_FORMS_KEPT {
            kept.clear();
        }
        kept.insert(form.id.clone(), (form.clone(), value.clone()));
        value
    })
}

/// `formToggle {form}`: opens an answered form's full view, or collapses it again.
pub fn toggle(state: &mut ChatState, id: &str) {
    if received_answers(state, id).is_none() && !answered_by_index(state, id) {
        return;
    }
    let entry = state.questions.forms.entry(id.to_string()).or_default();
    entry.expanded = !entry.expanded;
    state.core.request_publish();
}

/// Whether a storage key is a question form's, and which.
pub fn form_of_key(key: &StorageKey) -> Option<String> {
    crate::questions::drafts::form_of_drafts_key(key)
}

/// Sends again every form whose answers gxserver never took, once the retry timer fires.
pub fn resend_unreachable(state: &mut ChatState) -> Vec<Effect> {
    let ids: Vec<String> = state
        .questions
        .forms
        .iter()
        .filter(|(_, entry)| entry.send.as_ref().is_some_and(|send| send.retry.due()))
        .map(|(id, _)| id.clone())
        .collect();
    let mut effects = Vec::new();
    for id in ids {
        let request_id = state.core.allocate_request_id();
        let Some(send) = state
            .questions
            .forms
            .get_mut(&id)
            .and_then(|entry| entry.send.as_mut())
        else {
            continue;
        };
        let went_as = std::mem::replace(&mut send.request_id, request_id);
        send.retry.in_flight = true;
        effects.push(Effect::SendRpc {
            request_id,
            method: if send.queue_until_idle {
                ChatRpcMethod::QueueSessionChatPrompt
            } else {
                ChatRpcMethod::SendSessionChatMessage
            },
            params: Box::new(send.params.clone()),
        });
        let run = &mut state.extras.panels.inbox_catch_up;
        run.follow(went_as, request_id);
    }
    effects
}

/// Whether a form's answers wait for gxserver to come back.
pub fn any_waiting_for_server(state: &ChatState) -> bool {
    state
        .questions
        .forms
        .values()
        .any(|entry| entry.send.as_ref().is_some_and(|send| send.retry.due()))
}

#[cfg(test)]
mod canceled_tests {
    use super::*;
    use crate::transcript::question_forms::parse_form;

    fn state_with_form() -> (ChatState, String) {
        let form = parse_form(
            r#"{"title": "T", "questions": [{"title": "Pick?", "choices": ["Yes", "No"]}]}"#,
        );
        let id = form.id.clone();
        let mut state = ChatState::default();
        state.transcript_view.question_forms.push(form);
        state
            .questions
            .forms
            .insert(id.clone(), FormState::default());
        (state, id)
    }

    /// A removed form reads `canceled`: it can be read but takes no pick, note or Send.
    #[test]
    fn a_canceled_form_is_read_only() {
        let (mut state, id) = state_with_form();
        assert_eq!(project(&state)[&id]["state"], "open");
        assert_eq!(project(&state)[&id]["canSend"], true);

        crate::questions::later::remove(&mut state, &id);
        let value = &project(&state)[&id];
        assert_eq!(value["state"], "canceled");
        assert_eq!(value["canSend"], false);
        assert_eq!(value["later"], false);
        assert_eq!(value["collapsed"], false, "it opens to be read");

        let context = ChatContext::default();
        assert!(pick(&mut state, &context, &id, 0, 0).is_empty());
        assert!(send(&mut state, &context, &id).is_empty());
        assert!(state.questions.forms[&id].send.is_none());
        assert!(!state.questions.forms[&id].touched, "no pick landed");
    }

    #[test]
    fn an_indexed_answer_keeps_a_reloaded_form_read_only() {
        let (mut state, id) = state_with_form();
        *state.session.resource_index = vec![json!({
            "id": id, "kind": "form", "status": "answered", "answersOffset": 300
        })]
        .into();
        assert!(state.transcript_view.page_answers.is_empty());
        assert!(state.questions.forms[&id].sent.is_none());
        let form = &project(&state)[&id];
        assert_eq!(form["state"], "answered");
        assert_eq!(form["canSend"], false);
        assert!(send(&mut state, &ChatContext::default(), &id).is_empty());
        assert!(sync(&mut state)
            .iter()
            .all(|effect| !matches!(effect, Effect::ReadStorage { .. })));
    }

    /// The pending "You answered" card puts the answers among the transcript's rows; the form still
    /// reads queued until a real row or the index records them.
    #[test]
    fn a_queued_answer_with_its_pending_card_reads_queued() {
        let (mut state, id) = state_with_form();
        let answers = json!({"Pick?": "Yes"});
        let entry = state.questions.forms.get_mut(&id).unwrap();
        entry.sent = Some(answers.clone());
        entry.sent_waiting_for_idle = true;
        state
            .transcript_view
            .page_answers
            .push(crate::transcript::page_answers::PageAnswers {
                page_id: id.clone(),
                title: String::new(),
                answers,
                tags: Vec::new(),
                by: None,
                outside: false,
                autopilot: false,
            });
        assert_eq!(project(&state)[&id]["state"], "queued");
        assert_eq!(project(&state)[&id]["canSend"], false);
        *state.session.resource_index =
            vec![json!({"id": id, "kind": "form", "status": "answered", "answersOffset": 900})]
                .into();
        assert_eq!(
            project(&state)[&id]["state"],
            "answered",
            "the transcript recorded it"
        );
    }

    /// The index counts answers waiting in the queue as answered: the form still reads queued,
    /// and its saved picks stay, until the transcript records the answers.
    #[test]
    fn an_answer_only_in_the_queue_reads_queued() {
        let (mut state, id) = state_with_form();
        *state.session.resource_index =
            vec![json!({"id": id, "kind": "form", "status": "answered"})].into();
        let form = &state.transcript_view.question_forms[0];
        let text =
            crate::transcript::question_forms::answers_message(form, &json!({"Which?": "A"}));
        *state.session.queue_prompts = Some(vec![json!({"id": "q1", "text": text})]);
        let form = &project(&state)[&id];
        assert_eq!(form["state"], "queued", "sent from another client");
        assert_eq!(form["canSend"], false);
        assert!(sync(&mut state)
            .iter()
            .all(|effect| !matches!(effect, Effect::WriteStorage { value: None, .. })));
    }

    #[test]
    fn form_answers_use_normal_send_and_keep_one_echo_until_recorded() {
        let (mut state, id) = state_with_form();
        let context = ChatContext::default();
        let effects = send(&mut state, &context, &id);
        let request_id = match &effects[..] {
            [Effect::SendRpc {
                request_id,
                method: ChatRpcMethod::SendSessionChatMessage,
                params,
            }] => {
                assert!(params["text"]
                    .as_str()
                    .unwrap()
                    .contains("ghostex-page-answers"));
                assert!(params["sendRequestId"]
                    .as_str()
                    .unwrap()
                    .starts_with("question-form-"));
                *request_id
            }
            other => panic!("expected normal send, got {other:?}"),
        };
        assert!(
            send(&mut state, &context, &id).is_empty(),
            "one answer in flight"
        );
        crate::session::answer_echoes::settle(&mut state, &context, &[]);
        assert_eq!(state.pending.sends.len(), 1);
        let answer_text = state.pending.sends[0].text.clone();
        rpc_settled(
            &mut state,
            request_id,
            &RpcOutcome::Ok { result: json!({}) },
        );
        crate::session::answer_echoes::settle(&mut state, &context, &[]);
        assert_eq!(
            state.pending.sends.len(),
            1,
            "accepted send keeps its answers card"
        );
        assert_eq!(project(&state)[&id]["state"], "sending");
        assert!(
            send(&mut state, &context, &id).is_empty(),
            "accepted answer cannot send twice"
        );
        let recorded = serde_json::from_value(json!({
            "id": "recorded", "role": "user", "source": "transcript",
            "blocks": [{"type": "text", "text": answer_text}],
        }))
        .unwrap();
        state.messages.replace_list(&[recorded]);
        crate::session::settle::before_compose(&mut state, &context);
        assert!(
            state.pending.sends.is_empty(),
            "transcript replaces the card"
        );
    }

    #[test]
    fn advanced_setting_keeps_queue_delivery_across_a_retry() {
        let (mut state, id) = state_with_form();
        state.core.answers_wait_for_idle = true;
        let context = ChatContext::default();
        let effects = send(&mut state, &context, &id);
        let request_id = match &effects[..] {
            [Effect::SendRpc {
                request_id,
                method: ChatRpcMethod::QueueSessionChatPrompt,
                ..
            }] => *request_id,
            other => panic!("expected queue send, got {other:?}"),
        };
        state.core.answers_wait_for_idle = false;
        assert!(
            state.questions.forms[&id]
                .send
                .as_ref()
                .unwrap()
                .queue_until_idle
        );
        rpc_settled(
            &mut state,
            request_id,
            &RpcOutcome::Ok { result: json!({}) },
        );
        assert_eq!(project(&state)[&id]["state"], "queued");
    }

    #[test]
    fn normal_send_reply_before_echo_still_draws_one_answers_card() {
        let (mut state, id) = state_with_form();
        let context = ChatContext::default();
        let effects = send(&mut state, &context, &id);
        let request_id = match &effects[..] {
            [Effect::SendRpc { request_id, .. }] => *request_id,
            other => panic!("expected one send, got {other:?}"),
        };
        rpc_settled(
            &mut state,
            request_id,
            &RpcOutcome::Ok { result: json!({}) },
        );
        crate::session::answer_echoes::settle(&mut state, &context, &[]);
        crate::session::answer_echoes::settle(&mut state, &context, &[]);
        assert_eq!(state.pending.sends.len(), 1);
        assert_eq!(state.pending.sends[0].id, format!("answers:{id}"));
    }

    /// A Ghostex Collab guest's answers the owner holds: no echo, so the chat is not working, and
    /// the form waits for the owner; then it follows what the owner did.
    #[test]
    fn a_guests_held_answers_wait_for_the_owner() {
        for (outcome, phase) in [
            ("sent", "sending"),
            ("declined", "open"),
            ("edited", "open"),
        ] {
            let (mut state, id) = state_with_form();
            *state.session.collab_guest = Some(json!({"viewerId": "v", "name": "Sam"}));
            *state.session.collab =
                Some(json!({"shared": true, "owner": "Mohamad", "mode": "approve", "held": []}));
            let context = ChatContext::default();
            let effects = send(&mut state, &context, &id);
            let request_id = match &effects[..] {
                [Effect::SendRpc { request_id, .. }] => *request_id,
                other => panic!("expected one send, got {other:?}"),
            };
            crate::session::answer_echoes::settle(&mut state, &context, &[]);
            rpc_settled(
                &mut state,
                request_id,
                &RpcOutcome::Ok {
                    result: json!({"collab": {"held": true, "heldId": "held_1"}}),
                },
            );
            crate::session::answer_echoes::settle(&mut state, &context, &[]);
            assert!(state.pending.sends.is_empty(), "held answers draw no echo");
            assert!(!crate::session::working::is_working(&state));
            let form = &project(&state)[&id];
            assert_eq!(form["state"], "held");
            assert_eq!(form["heldFor"], "Mohamad");
            assert_eq!(form["canSend"], false);

            *state.session.collab = Some(json!({
                "shared": true, "owner": "Mohamad", "mode": "approve", "held": [],
                "resolved": [{"id": "held_1", "outcome": outcome}],
            }));
            crate::extras::collab::settle_held_answers(&mut state);
            let form = &project(&state)[&id];
            assert_eq!(form["state"], phase, "after the owner {outcome} it");
            if phase == "open" {
                assert!(form["sendError"].as_str().unwrap().contains("Mohamad"));
                assert_eq!(form["canSend"], true);
            }
        }
    }

    /// A reloaded guest page reads its held answers from the chat's held list.
    #[test]
    fn a_reloaded_guest_page_still_waits_for_the_owner() {
        let (mut state, id) = state_with_form();
        let form = state.transcript_view.question_forms[0].clone();
        let text =
            crate::transcript::question_forms::answers_message(&form, &json!({"Pick?": "Yes"}));
        *state.session.collab_guest = Some(json!({"viewerId": "v2", "name": "Sam"}));
        *state.session.collab = Some(json!({
            "shared": true, "owner": "Mohamad", "mode": "approve",
            "held": [{"id": "held_1", "viewerId": "v1", "name": "Sam", "text": text}],
        }));
        let projected = &project(&state)[&id];
        assert_eq!(projected["state"], "held");
        assert_eq!(projected["canSend"], false);
        *state.session.collab = Some(json!({
            "shared": true, "owner": "Mohamad", "mode": "approve", "held": [],
        }));
        assert_eq!(
            project(&state)[&id]["state"],
            "open",
            "declined: the form opens again"
        );
    }

    #[test]
    fn normal_send_that_falls_back_to_queue_reads_queued() {
        let (mut state, id) = state_with_form();
        let context = ChatContext::default();
        let effects = send(&mut state, &context, &id);
        let request_id = match &effects[..] {
            [Effect::SendRpc { request_id, .. }] => *request_id,
            other => panic!("expected one send, got {other:?}"),
        };
        let answer_text = state.questions.forms[&id].send.as_ref().unwrap().params["text"].clone();
        rpc_settled(
            &mut state,
            request_id,
            &RpcOutcome::Ok {
                result: json!({"queuedPromptId": "q"}),
            },
        );
        *state.session.queue_prompts = Some(vec![
            json!({"id": "q", "text": answer_text, "state": "queued"}),
        ]);
        assert_eq!(project(&state)[&id]["state"], "queued");
    }
}
