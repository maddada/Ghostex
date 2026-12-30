//! Answers that go into the chat box instead of being sent (Settings > Chat, Tapping an answer:
//! `chatAnswerTap` set to `chat`): a tapped answer becomes the question's pill with the answer
//! after it, a question card becomes one pill holding all its answers, each at the bottom of the
//! chat box. Nothing is sent until the reader sends the message.
//!
//! CDXC:SessionChat 2026-12-29 DECISION:
//! User, on issue #3179 (a reader who wants to collect answers and send them together): "i wanna add
//! the setting he wants, disabled by default", "will just append to bottom of the chat box (putting
//! what is there already in paused queue item)", and what was there "comes back into the chat box by
//! itself" once the answers are sent. An exception to the 2026-11-05 decision in
//! transcript/inline_answers.rs (a click sends), which stays the normal way. Never for approvals and
//! questions an agent stops for (it can't read the chat box), Live pages, or Catch up ("it goes
//! against the intention there fully. since the chat isn't opened basically"). On 2026-12-30, of the
//! setting and the card's button: "this should be just "Put in chat"", and "if we have unsend enabled
//! we show the unsend ui next to the message and that all works as usual please": collected answers
//! wait out their Unsend like any message (`composer/unsend.rs`), and what was in the box comes back
//! once they have gone.
//!
//! CDXC:SessionChat 2026-12-29 WHY:
//! What the reader was writing must never exist only in this process. So it is queued (already
//! paused, in one step on gxserver) while the chat box still holds it, and the box changes only
//! after gxserver has it; on the way back its row leaves the queue only once gxserver says that it
//! holds the chat box's draft with that text ([`let_go`]). A crash in between leaves it twice,
//! never nowhere. Text that looks like a key is never saved as a draft, so it is not queued either. The box changes only when
//! it still holds the text this read ([`Effect::SwapComposerText`]), so a key typed meanwhile is
//! never written over. Where the text can't be queued (a full queue, no answer from gxserver), it
//! stays and the answer goes under it.
//!
//! Only a gxserver that says so (`answerTapInChat` on the chat read) can queue a message already
//! paused; with an older one every tap sends, whatever the setting says.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use crate::action::{ActionKind, UserAction};
use crate::composer::draft_sync::keeps_out_of_drafts;
use crate::composer::queue::{DraftVersion, SyncedDraft};
use crate::composer::references::renumber_image_references;
use crate::composer::transcript_menu::append_draft_text;
use crate::composer::upload_tokens::find_upload_tokens;
use crate::effect::Effect;
use crate::questions::answer_pills::{self, AnswerPill};
use crate::questions::{forms, inline_answers};
use crate::state::{ChatContext, ChatState};
use crate::transcript::question_forms::QuestionForm;
use crate::wire::{ChatRpcMethod, RpcOutcome};

/// Wakes a tap that waits for pictures still being uploaded into the chat box.
const UPLOADS_TIMER: &str = "questions.boxAnswerUploads";
const UPLOADS_RETRY_MS: f64 = 500.0;
/// After this many looks the answer goes under the text, pictures on their way and all.
const UPLOADS_TRIES: u32 = 60;
/// A chat box that did not answer for this long is asked again by the next tap.
const STEP_GIVES_UP_MS: i64 = 15_000;

/// An answer on its way into the chat box.
#[derive(Clone, Debug, PartialEq)]
pub struct BoxAnswer {
    /// The pill's Markdown, with the space after it.
    pub pill: String,
    /// The words after it: the answer's label. Empty for a card, whose pill holds its answers.
    pub words: String,
    /// The question's own answers. When one of them follows the pill of an earlier tap, the new
    /// answer takes its place and the reader's words after it stay.
    pub labels: Vec<String>,
}

/// What the chat box is being changed for, while one step of it is in flight.
#[derive(Clone, Debug, PartialEq)]
enum Step {
    /// The chat box is being read.
    Reading { request_id: u64 },
    /// gxserver is queueing `text`, paused; the chat box still holds it.
    Keeping {
        request_id: u64,
        text: String,
        submissions: u64,
    },
    /// The kept row takes what was typed while it was being queued.
    Updating {
        request_id: u64,
        kept: Kept,
        text: String,
    },
    /// The host puts `answers` in the chat box.
    Placing {
        answers: Vec<BoxAnswer>,
        kept: Option<Kept>,
    },
    /// The host puts what was kept back in the chat box.
    Returning { rows: Vec<(String, String)> },
}

/// A row whose words are in the chat box again, until gxserver holds the draft they are in.
#[derive(Clone, Debug, PartialEq)]
struct Returned {
    prompt_id: String,
    text: String,
    /// The chat box's draft they came back in: any later revision is what the reader made of it.
    draft: DraftVersion,
}

/// The queue row that holds what the reader was writing.
#[derive(Clone, Debug, PartialEq)]
struct Kept {
    prompt_id: String,
    text: String,
    /// How many messages had left the chat box when it was read.
    submissions: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BoxAnswersState {
    /// Tapped, not in the chat box yet, oldest first.
    waiting: Vec<BoxAnswer>,
    step: Option<Step>,
    step_at_ms: i64,
    /// The answers were sent: what was kept goes back once no tap is waiting.
    returns_due: bool,
    /// It was a message of the reader's own that left: what was kept goes back only into an empty
    /// chat box.
    only_when_empty: bool,
    returned: Vec<Returned>,
    uploads_tries: u32,
}

/// What the chat box holds of the questions on screen, for their cards: the words after the pill
/// by question tag (`Q12`), and `""` by form id for a card's own pill.
pub type InBox = BTreeMap<String, String>;

/// Whether a tapped answer goes into the chat box. `sending` is Catch up's own answer on its way.
pub fn applies(state: &ChatState) -> bool {
    state.core.answer_tap_in_chat
        && state.core.answer_tap_supported
        && !state.extras.panels.inbox_catch_up.sending
        && !crate::extras::collab::is_guest(state)
        && !crate::composer::page_box::is_page_box(state)
}

/// Whether a button that hands over a tapped answer says Put in chat. Catch up's own say Send while
/// it is open: its answers go right away.
pub(crate) fn label_says_so(state: &ChatState) -> bool {
    applies(state) && !state.extras.panels.inbox_catch_up.open
}

/// Takes an answer tapped in the chat, or on a row of its Inbox, for the chat box. `None` for every
/// other action and when the setting is off: those run as they always did. The Inbox of every
/// project never comes here (`headless/inbox_turn.rs`): the chat a row is from isn't in view there.
pub fn take(
    state: &mut ChatState,
    action: &UserAction,
    context: &ChatContext,
) -> Option<Vec<Effect>> {
    if !applies(state) {
        return None;
    }
    // Words written beside the ticked answers come from a Reply box, whose Send sends: it has a
    // button of its own for the chat box.
    let note = action.param("note").and_then(Value::as_str);
    if note.is_some_and(|note| !note.trim().is_empty()) {
        return None;
    }
    let answer = match action.kind {
        ActionKind::InlineAnswer => tapped(state, action)?,
        ActionKind::CoordinatorBoardAnswer => work_ask(state, action)?,
        ActionKind::FormSend => card(state, action)?,
        _ => return None,
    };
    state.core.clear_error();
    state.core.request_publish();
    let questions = &mut state.questions.box_answers;
    questions.waiting.retain(|other| other.pill != answer.pill);
    questions.waiting.push(answer);
    Some(advance(state, context))
}

/// The words after the pill in the chat box that answers `form`, `""` for a card's pill; `None`
/// when none does.
pub(crate) fn waiting_in_box<'a>(state: &'a ChatState, form: &QuestionForm) -> Option<&'a String> {
    form.questions
        .iter()
        .filter(|_| form.inline)
        .find_map(|question| {
            state
                .composer
                .in_box
                .get(&question.tag.to_ascii_uppercase())
        })
        .or_else(|| state.composer.in_box.get(&form.id))
}

/// What an Inbox row says in its time's place while its answer waits in the chat box.
const NOT_SENT: &str = "Not sent yet";
/// The key of a question's or form's row, before its form id.
pub(crate) const FORM_ROW: &str = "dock-questions:";

/// Marks the rows of the Inbox whose answer waits in the chat box, or left it and waits out its
/// Unsend or waits in the queue: they stay until it is sent.
pub(crate) fn mark_rows(state: &ChatState, rows: &mut [Value]) {
    let mut waits = (*state.composer.in_box).clone();
    if state.core.answer_tap_in_chat {
        waits.extend(crate::composer::unsend::waiting_texts(state).flat_map(in_box));
        // Answers can wait for the agent to finish its turn, and then no bubble answers for them.
        let queued = state.session.queue_prompts.iter().flatten();
        waits.extend(
            queued
                .filter(|row| row["comesBack"] != true)
                .filter_map(|row| row["text"].as_str())
                .flat_map(in_box),
        );
    }
    if waits.is_empty() {
        return;
    }
    for row in rows.iter_mut().filter(|row| row["settled"] != true) {
        let field = |value: &Value, name: &str| {
            value
                .get(name)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let (tag, form) = (field(&row["reply"], "tag"), field(&row["reply"], "form"));
        let key = field(row, "key");
        let card = key.strip_prefix(FORM_ROW).unwrap_or_default();
        // An older question whose tag was used again keeps its own row as it is.
        let own = !tag.is_empty()
            && waits.contains_key(&tag.to_ascii_uppercase())
            && (form.is_empty() || inline_answers::tag_means(state, &tag, &form));
        if own || (!card.is_empty() && waits.contains_key(card)) {
            row["inBox"] = json!(true);
            row["age"] = json!(NOT_SENT);
        }
    }
}

/// One of a one-click question's answers.
fn tapped(state: &mut ChatState, action: &UserAction) -> Option<BoxAnswer> {
    let id = action.param("form")?.as_str()?;
    let choice = action.param("choice")?.as_u64()? as usize;
    let form = forms::form(state, id)?.clone();
    let question = form.questions.first()?;
    let picked = question.choices.get(choice)?;
    let owner = inline_answers::owner(state, id);
    let changing = state.questions.inline_answers.changing.contains(&owner);
    // Another tap while the change of a sent answer waits in the chat box replaces it there.
    let change_waits = waiting_in_box(state, &form).is_some();
    if !forms::open(state, &owner) && !changing && !change_waits {
        return None;
    }
    let title = crate::extras::work_cards::reply_name(&question.title);
    let answer = match answer_pills::pill(&title, &question.tag, true) {
        Some(pill) => BoxAnswer {
            pill,
            words: picked.label.clone(),
            labels: question
                .choices
                .iter()
                .map(|choice| choice.label.clone())
                .collect(),
        },
        // No tag to name the question by: the pill holds the answer, as a card's does.
        None => BoxAnswer {
            pill: answer_pills::card_pill(
                &title,
                &crate::transcript::question_forms::answers_message(
                    &form,
                    &json!({ question.key.clone(): picked.value.clone() }),
                ),
            ),
            words: String::new(),
            labels: Vec::new(),
        },
    };
    state.questions.inline_answers.changing.remove(&owner);
    Some(answer)
}

/// An answer on the card of a question a work item asks. Dismiss, Done on a to-do and the Reply
/// box's own words are no tapped answers.
fn work_ask(state: &ChatState, action: &UserAction) -> Option<BoxAnswer> {
    let field = |name: &str| {
        action
            .param(name)
            .and_then(Value::as_str)
            .unwrap_or_default()
    };
    if matches!(field("op"), "cancel" | "reply") {
        return None;
    }
    let ask = crate::extras::work_cards::open_ask(state, field("key"))?;
    // Done on a step the reader does by hand says it is done, it answers nothing.
    if ask["answers"].as_array().is_none_or(Vec::is_empty) {
        return None;
    }
    let picks: Vec<&str> = action
        .param("picks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|pick| !pick.trim().is_empty())
        .collect();
    let words = if picks.is_empty() {
        field("label").to_string()
    } else {
        picks.join(", ")
    };
    if words.trim().is_empty() {
        return None;
    }
    let title = crate::extras::work_cards::reply_name(ask["text"].as_str().unwrap_or_default());
    let pill = answer_pills::pill(&title, &format!("{} {}", field("item"), field("ask")), true)?;
    let labels = ask["answers"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|answer| answer.as_str().or_else(|| answer["label"].as_str()))
        .map(str::to_string)
        .collect();
    Some(BoxAnswer {
        pill,
        words,
        labels,
    })
}

/// Send answers on a question card: the whole card as one pill.
fn card(state: &ChatState, action: &UserAction) -> Option<BoxAnswer> {
    let id = action.param("form")?.as_str()?;
    if !forms::open(state, id) {
        return None;
    }
    let (form, answers) = forms::answers_to_send(state, id)?;
    let title = match form.title.trim() {
        "" => form
            .questions
            .first()
            .map(|question| crate::extras::work_cards::reply_name(&question.title))
            .unwrap_or_default(),
        title => crate::extras::work_cards::reply_name(title),
    };
    Some(BoxAnswer {
        pill: answer_pills::card_pill(
            &title,
            &crate::transcript::question_forms::answers_message(&form, &answers),
        ),
        words: String::new(),
        labels: Vec::new(),
    })
}

/// Whether `text` is the answers themselves: it opens with a question's pill. Anything the reader
/// wrote before the first pill makes it a message of their own.
pub fn is_answers(text: &str) -> bool {
    answer_pills::pill_spans(text)
        .first()
        .is_some_and(|span| text[..span.start].trim().is_empty())
}

/// Starts the next step when none is in flight: the chat box is read first, whatever it is for.
fn advance(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    let work = &mut state.questions.box_answers;
    // A call to gxserver always settles, a chat box that was closed never answers.
    let stuck = context.now_millis() - work.step_at_ms > STEP_GIVES_UP_MS
        && !matches!(
            work.step,
            Some(Step::Keeping { .. } | Step::Updating { .. })
        );
    if work.step.is_some() && !stuck {
        return Vec::new();
    }
    // Answers no chat box took go again: one that did take them keeps one of each (`put`).
    if let Some(Step::Placing { answers, .. }) = work.step.take() {
        work.waiting.splice(0..0, answers);
    }
    if work.waiting.is_empty() && !work.returns_due {
        return Vec::new();
    }
    let request_id = state.core.allocate_request_id();
    enter(state, context, Step::Reading { request_id });
    vec![Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::ReadNativeComposer,
        params: Box::new(json!({})),
    }]
}

fn enter(state: &mut ChatState, context: &ChatContext, step: Step) {
    state.questions.box_answers.step = Some(step);
    state.questions.box_answers.step_at_ms = context.now_millis();
}

/// The step is over; the next one starts if something waits.
fn leave(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    state.questions.box_answers.step = None;
    advance(state, context)
}

/// The chat box holds `current`: what it is changed to, or what is kept first.
fn with_box(state: &mut ChatState, context: &ChatContext, current: &str) -> Vec<Effect> {
    if state.questions.box_answers.waiting.is_empty() {
        return bring_back(state, context, current);
    }
    // A picture still on its way lands where its stand-in is, so the text stays until it has.
    if !find_upload_tokens(current).is_empty() && !is_answers(current) {
        let work = &mut state.questions.box_answers;
        if work.uploads_tries < UPLOADS_TRIES {
            work.uploads_tries += 1;
            work.step = None;
            state
                .core
                .timers
                .arm(UPLOADS_TIMER, context.now_ms, UPLOADS_RETRY_MS);
            return Vec::new();
        }
        return place(state, context, current, current, None);
    }
    state.questions.box_answers.uploads_tries = 0;
    if current.trim().is_empty() {
        return place(state, context, current, "", None);
    }
    if is_answers(current) || !can_keep(state) {
        return place(state, context, current, current, None);
    }
    if keeps_out_of_drafts(current) {
        let mut effects = place(state, context, current, current, None);
        effects.push(stays_above(
            "It looks like it holds a key, so it isn't kept in the queue.",
        ));
        return effects;
    }
    let submissions = state.composer.submissions_received;
    // The queue has it already, from a start that ended before the chat box changed.
    if let Some((prompt_id, text)) = kept_rows(state)
        .into_iter()
        .find(|(_, words)| words == current)
    {
        let kept = Kept {
            prompt_id,
            text,
            submissions,
        };
        return place(state, context, current, "", Some(kept));
    }
    let request_id = state.core.allocate_request_id();
    enter(
        state,
        context,
        Step::Keeping {
            request_id,
            text: current.to_string(),
            submissions,
        },
    );
    vec![Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::QueueSessionChatPrompt,
        params: Box::new(json!({
            "text": current,
            "paused": true,
            "comesBack": true,
            // The chat box still holds it: its draft is not this row's to clear.
            "preserveDraft": true,
        })),
    }]
}

fn stays_above(why: &str) -> Effect {
    Effect::Toast {
        level: "warning".to_string(),
        message: format!("Your message stays in the chat box, above the answer. {why}"),
    }
}

fn can_keep(state: &ChatState) -> bool {
    crate::composer::document::queue(state)
        .capabilities
        .can_queue
}

/// Puts the waiting answers at the bottom of `base`, if the chat box still holds `expected`.
fn place(
    state: &mut ChatState,
    context: &ChatContext,
    expected: &str,
    base: &str,
    kept: Option<Kept>,
) -> Vec<Effect> {
    let answers = std::mem::take(&mut state.questions.box_answers.waiting);
    let content = answers
        .iter()
        .fold(base.to_string(), |text, answer| put(&text, answer));
    enter(state, context, Step::Placing { answers, kept });
    vec![Effect::SwapComposerText {
        expected: expected.to_string(),
        content,
    }]
}

/// `text` with `answer` in it: in the place of the same question's earlier answer, else at the
/// bottom.
pub fn put(text: &str, answer: &BoxAnswer) -> String {
    let spans = answer_pills::pill_spans(text);
    let own = answer_pills::pill_spans(&answer.pill)
        .first()
        .map(|span| span.pill.clone());
    let same = own.and_then(|own| {
        let at = spans
            .iter()
            .position(|span| same_question(&span.pill, &own))?;
        Some((
            spans[at].start,
            spans[at].end,
            spans.get(at + 1).map_or(text.len(), |next| next.start),
        ))
    });
    let Some((start, end, next)) = same else {
        let added = format!("{}{}", answer.pill, answer.words);
        // Answers sit under each other; under the reader's own words an empty line parts them.
        return if is_answers(text) {
            let text = text.trim_end();
            format!("{text}\n{added}")
        } else if text.trim().is_empty() {
            added
        } else {
            append_draft_text(text.trim_end(), &added)
        };
    };
    let after = &text[end..next];
    let typed = after.trim_start_matches([' ', '\t']);
    // What an earlier tap wrote goes; what the reader added to it stays.
    let labels = answer.labels.iter().map(String::as_str);
    let kept = choice_and_rest(labels, typed).map_or_else(
        || {
            if answer.words.is_empty() || typed.trim().is_empty() {
                typed.to_string()
            } else {
                format!(" {typed}")
            }
        },
        |(_, rest)| rest.to_string(),
    );
    format!(
        "{}{}{}{kept}{}",
        &text[..start],
        answer.pill,
        answer.words,
        &text[next..]
    )
}

/// The choice `words` open with ("Left, but smaller" is Left), the longest when several do, and
/// what follows it.
pub(crate) fn choice_and_rest<'a, 'b>(
    labels: impl Iterator<Item = &'a str>,
    words: &'b str,
) -> Option<(usize, &'b str)> {
    labels
        .enumerate()
        .filter(|(_, label)| !label.is_empty())
        .filter_map(|(index, label)| {
            let rest = words.strip_prefix(label)?;
            (!rest.starts_with(char::is_alphanumeric)).then_some((label.len(), index, rest))
        })
        .max_by_key(|(length, ..)| *length)
        .map(|(_, index, rest)| (index, rest))
}

fn same_question(one: &AnswerPill, other: &AnswerPill) -> bool {
    match (&one.card, &other.card) {
        (Some(one), Some(other)) => one.page_id == other.page_id,
        (None, None) => {
            one.settles
                && other.settles
                && !one.questions().is_empty()
                && one.questions() == other.questions()
        }
        _ => false,
    }
}

/// `boxAnswersPlaced {placed, text}`: the host changed the chat box, or found other text in it
/// (`text`) than was read.
pub fn placed(state: &mut ChatState, action: &UserAction, context: &ChatContext) -> Vec<Effect> {
    let done = action.param("placed") == Some(&Value::Bool(true));
    let current = action
        .param("text")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    match state.questions.box_answers.step.take() {
        Some(Step::Placing { .. }) if done => leave(state, context),
        Some(Step::Placing { answers, kept }) => {
            // Taps made meanwhile come after these.
            state.questions.box_answers.waiting.splice(0..0, answers);
            moved_on(state, context, kept, &current)
        }
        Some(Step::Returning { rows }) => {
            if !done {
                return bring_back(state, context, &current);
            }
            // The host reported the box's new draft before this (`editDraft`). Without one nothing
            // says when it is saved, and the rows stay.
            if let Some(draft) = state.composer.version.clone() {
                let returned = &mut state.questions.box_answers.returned;
                returned.retain(|other| rows.iter().all(|(id, _)| *id != other.prompt_id));
                returned.extend(rows.into_iter().map(|(prompt_id, text)| Returned {
                    prompt_id,
                    text,
                    draft: draft.clone(),
                }));
            }
            leave(state, context)
        }
        other => {
            state.questions.box_answers.step = other;
            Vec::new()
        }
    }
}

/// The reader typed or sent while their text was being queued.
fn moved_on(
    state: &mut ChatState,
    context: &ChatContext,
    kept: Option<Kept>,
    current: &str,
) -> Vec<Effect> {
    let Some(kept) = kept else {
        return with_box(state, context, current);
    };
    if state.composer.submissions_received != kept.submissions || keeps_out_of_drafts(current) {
        // They sent it themselves: the queue's copy would be a second one. Or a key was typed
        // meanwhile, which the queue must not store: the whole text stays above the answer.
        let mut effects = crate::composer::actions::delete_waiting(state, &kept.prompt_id);
        effects.extend(with_box(state, context, current));
        return effects;
    }
    if current.trim().is_empty() {
        return place(state, context, current, "", None);
    }
    let request_id = state.core.allocate_request_id();
    let params = json!({
        "promptId": kept.prompt_id,
        "text": current,
        "expectedText": kept.text,
    });
    enter(
        state,
        context,
        Step::Updating {
            request_id,
            kept,
            text: current.to_string(),
        },
    );
    vec![Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::UpdateSessionChatQueuedPrompt,
        params: Box::new(params),
    }]
}

/// A step's call answered. `None` when the call is not one of these.
pub fn rpc_settled(
    state: &mut ChatState,
    context: &ChatContext,
    request_id: u64,
    outcome: &RpcOutcome,
) -> Option<Vec<Effect>> {
    let ours = match state.questions.box_answers.step.as_ref()? {
        Step::Reading { request_id }
        | Step::Keeping { request_id, .. }
        | Step::Updating { request_id, .. } => *request_id,
        Step::Placing { .. } | Step::Returning { .. } => return None,
    };
    if ours != request_id {
        return None;
    }
    state.core.request_publish();
    let step = state.questions.box_answers.step.take()?;
    if let (Step::Keeping { .. } | Step::Updating { .. }, RpcOutcome::Ok { result }) =
        (&step, outcome)
    {
        if let Some(queue) = result.get("queue").and_then(Value::as_array) {
            let version = result.get("queueVersion").and_then(Value::as_u64);
            crate::session::apply::apply_server_queue_versioned(state, queue, version, true);
        }
    }
    Some(match (step, outcome) {
        (Step::Reading { .. }, RpcOutcome::Ok { result }) => {
            let current = result.as_str().unwrap_or_default().to_string();
            with_box(state, context, &current)
        }
        // The chat box could not be read: the taps stay for the next one, nothing is lost.
        (Step::Reading { .. }, RpcOutcome::Err { .. }) => {
            if state.questions.box_answers.waiting.is_empty() {
                return Some(Vec::new());
            }
            vec![Effect::Toast {
                level: "warning".to_string(),
                message: "The answer isn't in the chat box yet. Tap it once more.".to_string(),
            }]
        }
        (
            Step::Keeping {
                text, submissions, ..
            },
            RpcOutcome::Ok { result },
        ) => {
            let id = result.pointer("/prompt/id").and_then(Value::as_str);
            let waits = |key: &str| result["prompt"][key] == true;
            if let (Some(id), true) = (id, waits("paused") && waits("comesBack")) {
                let kept = Kept {
                    prompt_id: id.to_string(),
                    text: text.clone(),
                    submissions,
                };
                return Some(place(state, context, &text, "", Some(kept)));
            }
            // An ordinary row would go to the agent half written: it leaves again, and the text
            // stays where it is.
            let mut effects = id
                .map(|id| crate::composer::actions::delete_waiting(state, id))
                .unwrap_or_default();
            effects.extend(place(state, context, &text, &text, None));
            effects
        }
        (Step::Updating { kept, text, .. }, RpcOutcome::Ok { .. }) => {
            let kept = Kept {
                text: text.clone(),
                ..kept
            };
            place(state, context, &text, "", Some(kept))
        }
        (
            Step::Keeping { text, .. } | Step::Updating { text, .. },
            RpcOutcome::Err { message, .. },
        ) => {
            state.core.claim_refusal();
            let mut effects = place(state, context, &text, &text, None);
            effects.push(stays_above(message));
            effects
        }
        (step @ (Step::Placing { .. } | Step::Returning { .. }), _) => {
            state.questions.box_answers.step = Some(step);
            Vec::new()
        }
    })
}

/// A message left the chat box for the agent, as the draft `version`: what the reader was writing
/// before comes back. After the answers it goes under whatever the box holds by then, after a
/// message of their own only into an empty box.
pub fn sent(
    state: &mut ChatState,
    context: &ChatContext,
    text: &str,
    version: Option<&DraftVersion>,
) -> Vec<Effect> {
    // A Live page's box and a guest's own box send here too, and the kept words are neither's:
    // the page would get them as its change, the guest would read them. The setting is not asked:
    // turned off meanwhile, the words still come back.
    if crate::composer::page_box::is_page_box(state) || crate::extras::collab::is_guest(state) {
        return Vec::new();
    }
    // What came back and went out with this message needs no row any more.
    let went = |draft: &DraftVersion| version.is_some_and(|version| reaches(version, draft));
    let mut effects = drop_returned(state, |row| went(&row.draft));
    // So does a row gxserver took although its answer never arrived: its words stayed in the box,
    // above the answers.
    let own = answer_pills::pill_spans(text)
        .first()
        .map_or(text, |span| &text[..span.start])
        .trim();
    for (id, words) in kept_rows(state) {
        if !own.is_empty() && words.trim() == own {
            effects.extend(crate::composer::actions::delete_waiting(state, &id));
        }
    }
    if kept_rows(state).is_empty() {
        return effects;
    }
    // A card's answers that went again after a failure go as the message its pill held.
    let answers = is_answers(text) || text.trim_start().starts_with("<ghostex-page-answers");
    let work = &mut state.questions.box_answers;
    work.only_when_empty = !answers && (work.only_when_empty || !work.returns_due);
    work.returns_due = true;
    effects.extend(advance(state, context));
    effects
}

/// Whether `held` is the draft `wanted` or what became of it.
fn reaches(held: &DraftVersion, wanted: &DraftVersion) -> bool {
    held.draft_id == wanted.draft_id && held.revision >= wanted.revision
}

/// Takes the rows out of the queue whose words gxserver holds in the chat box's own draft now.
/// While that draft isn't saved (no answer, a refusal, a chat whose drafts aren't saved) they stay.
fn let_go(state: &mut ChatState) -> Vec<Effect> {
    if state.questions.box_answers.returned.is_empty() {
        return Vec::new();
    }
    let Some(synced) = state
        .session
        .synced_draft
        .as_ref()
        .and_then(|draft| serde_json::from_value::<SyncedDraft>((**draft).clone()).ok())
    else {
        return Vec::new();
    };
    let own_text = state.composer.text.clone();
    drop_returned(state, |row| {
        let sent = synced.consumed_drafts.iter().flatten();
        // The same draft can go on on another device, without these words.
        let holds = synced.content.contains(row.text.trim())
            || !own_text.trim().is_empty() && synced.content == own_text;
        sent.chain(synced.version.iter().filter(|_| holds))
            .any(|held| reaches(held, &row.draft))
    })
}

fn drop_returned(state: &mut ChatState, saved: impl Fn(&Returned) -> bool) -> Vec<Effect> {
    let (gone, stay): (Vec<_>, Vec<_>) = std::mem::take(&mut state.questions.box_answers.returned)
        .into_iter()
        .partition(|row| saved(row));
    state.questions.box_answers.returned = stay;
    let rows = kept_rows(state);
    gone.into_iter()
        // One changed on another device meanwhile holds words the chat box doesn't.
        .filter(|gone| {
            rows.iter()
                .any(|(id, text)| *id == gone.prompt_id && *text == gone.text)
        })
        .flat_map(|gone| crate::composer::actions::delete_waiting(state, &gone.prompt_id))
        .collect()
}

/// What waits in the queue to come back, oldest first: each row's id and words. One the reader
/// resumed is a message of the queue now.
fn kept_rows(state: &ChatState) -> Vec<(String, String)> {
    let Some(rows) = state.session.queue_prompts.as_ref() else {
        return Vec::new();
    };
    rows.iter()
        .filter(|row| row["comesBack"] == true && row["paused"] == true)
        .filter_map(|row| {
            Some((
                row["id"].as_str()?.to_string(),
                row["text"].as_str()?.to_string(),
            ))
        })
        .collect()
}

/// Puts what was kept in the chat box, under what it holds.
fn bring_back(state: &mut ChatState, context: &ChatContext, current: &str) -> Vec<Effect> {
    // New answers are in the box already: under them the text would read as part of the last one.
    // It comes back when they are sent.
    let work = &mut state.questions.box_answers;
    work.returns_due = false;
    let only_when_empty = std::mem::take(&mut work.only_when_empty);
    if is_answers(current) || only_when_empty && !current.trim().is_empty() {
        return leave(state, context);
    }
    let rows = kept_rows(state);
    if rows.is_empty() {
        return leave(state, context);
    }
    let start = if current.trim().is_empty() {
        String::new()
    } else {
        current.to_string()
    };
    let content = rows
        .iter()
        // A start that ended before the row left the queue put it back already.
        .filter(|(_, words)| words.trim() != current.trim())
        .fold(start, |text, (_, words)| {
            append_draft_text(&text, &renumber_image_references(&text, words))
        });
    enter(state, context, Step::Returning { rows });
    vec![Effect::SwapComposerText {
        expected: current.to_string(),
        content,
    }]
}

/// Once per event: the uploads' timer, and which questions the chat box answers now.
pub fn settle(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    let mut effects = Vec::new();
    if state.core.timer_fired(UPLOADS_TIMER) {
        effects.extend(advance(state, context));
    }
    effects.extend(let_go(state));
    note_box(state);
    effects
}

fn note_box(state: &mut ChatState) {
    if !state.core.answer_tap_in_chat && state.composer.in_box.is_empty() {
        return;
    }
    if state.composer.in_box_text == state.composer.text {
        return;
    }
    let text = state.composer.text.clone();
    let now = in_box(&text);
    state.composer.in_box_text = text;
    if *state.composer.in_box != now {
        state.composer.in_box = crate::state::Stamped::new(now);
        state.core.request_publish();
    }
}

/// The questions `text` answers with its pills.
pub fn in_box(text: &str) -> InBox {
    let mut found = InBox::new();
    for (pill, words) in answer_pills::answers_in(text) {
        if let Some(card) = &pill.card {
            found.insert(card.page_id.clone(), String::new());
        } else if pill.settles {
            for tag in pill.questions() {
                found.insert(tag, words.clone());
            }
        }
    }
    found
}

/// What the reader was writing when a tapped answer took its place: a mistake here loses it, and
/// nobody would see that it was ever there.
#[cfg(test)]
mod tests {
    use super::*;

    const PILL: &str = "[Merge it?](answering:Q9) ";

    fn answer(pill: &str, words: &str) -> BoxAnswer {
        BoxAnswer {
            pill: pill.to_string(),
            words: words.to_string(),
            labels: vec!["Yes".to_string(), "No".to_string()],
        }
    }

    /// A chat whose gxserver can keep a message, with Yes tapped under a question.
    fn tapped_yes() -> (ChatState, Vec<Effect>) {
        let form = crate::transcript::inline_answers::inline_questions(
            "- Merge it? [Yes](ghostex-answer:Q9) [No](ghostex-answer:Q9)",
        )[0]
        .form();
        let id = form.id.clone();
        let mut state = ChatState::default();
        state.core.answer_tap_in_chat = true;
        state.core.answer_tap_supported = true;
        state.session.queue_prompts = Some(Vec::new()).into();
        state.transcript_view.question_forms.push(form);
        // A question is open only once the chat holds its picks.
        state.questions.forms.insert(id.clone(), Default::default());
        let effects = take(&mut state, &tap(&id), &ChatContext::default()).unwrap();
        (state, effects)
    }

    fn tap(form: &str) -> UserAction {
        action(
            ActionKind::InlineAnswer,
            json!({ "form": form, "choice": 0 }),
        )
    }

    fn action(kind: ActionKind, params: Value) -> UserAction {
        UserAction {
            kind,
            params: params.as_object().unwrap().clone(),
        }
    }

    fn call(effects: &[Effect]) -> (u64, &ChatRpcMethod, &Value) {
        match effects {
            [Effect::SendRpc {
                request_id,
                method,
                params,
            }] => (*request_id, method, params),
            other => panic!("expected one call, got {other:?}"),
        }
    }

    fn swap(effects: &[Effect]) -> (&str, &str) {
        match &effects[0] {
            Effect::SwapComposerText { expected, content } => (expected, content),
            other => panic!("expected the chat box to change, got {other:?}"),
        }
    }

    fn settled(state: &mut ChatState, effects: &[Effect], outcome: RpcOutcome) -> Vec<Effect> {
        let id = call(effects).0;
        rpc_settled(state, &ChatContext::default(), id, &outcome).unwrap()
    }

    fn ok(result: Value) -> RpcOutcome {
        RpcOutcome::Ok { result }
    }

    fn box_says(state: &mut ChatState, done: bool, text: &str) -> Vec<Effect> {
        let action = action(
            ActionKind::BoxAnswersPlaced,
            json!({ "placed": done, "text": text }),
        );
        placed(state, &action, &ChatContext::default())
    }

    fn row(text: &str) -> Value {
        json!({ "id": "p1", "text": text, "state": "queued", "paused": true, "comesBack": true })
    }

    /// The tap has read `text` in the chat box and gxserver keeps it now.
    fn kept(text: &str) -> (ChatState, Vec<Effect>) {
        let (mut state, read) = tapped_yes();
        let keep = settled(&mut state, &read, ok(json!(text)));
        let (_, method, params) = call(&keep);
        assert_eq!(*method, ChatRpcMethod::QueueSessionChatPrompt);
        assert_eq!(params["text"], text);
        // Paused in the same step, so an idle agent is never handed it; its draft stays.
        assert_eq!(params["paused"], true);
        assert_eq!(params["comesBack"], true);
        assert_eq!(params["preserveDraft"], true);
        let queued = json!({ "queue": [row(text)], "prompt": row(text) });
        let place = settled(&mut state, &keep, ok(queued));
        (state, place)
    }

    #[test]
    fn what_stood_in_the_box_is_queued_before_the_answer_takes_its_place() {
        let words = "Half a thought [Image #1](/tmp/a.png)";
        let (mut state, place) = kept(words);
        assert_eq!(swap(&place), (words, &*format!("{PILL}Yes")));
        assert!(box_says(&mut state, true, &format!("{PILL}Yes")).is_empty());
    }

    #[test]
    fn a_queue_that_takes_no_more_leaves_the_text_above_the_answer() {
        let (mut state, read) = tapped_yes();
        let keep = settled(&mut state, &read, ok(json!("Half a thought")));
        let refused = RpcOutcome::Err {
            code: None,
            message: "The queue is full.".to_string(),
            endpoint: None,
        };
        let place = settled(&mut state, &keep, refused);
        let (expected, content) = swap(&place);
        assert_eq!(expected, "Half a thought");
        assert!(content.starts_with("Half a thought"), "{content}");
        assert!(content.ends_with(&format!("{PILL}Yes")), "{content}");
        assert!(matches!(place[1], Effect::Toast { .. }));
    }

    #[test]
    fn what_is_typed_while_the_text_is_queued_is_kept_too() {
        let (mut state, _) = kept("Half");
        let update = box_says(&mut state, false, "Half a thought");
        let (_, method, params) = call(&update);
        assert_eq!(*method, ChatRpcMethod::UpdateSessionChatQueuedPrompt);
        assert_eq!(params["promptId"], "p1");
        assert_eq!(params["expectedText"], "Half");
        assert_eq!(params["text"], "Half a thought");
        let place = settled(&mut state, &update, ok(json!({})));
        assert_eq!(swap(&place), ("Half a thought", &*format!("{PILL}Yes")));
    }

    fn draft(revision: i64) -> DraftVersion {
        DraftVersion {
            draft_id: "d1".to_string(),
            revision,
        }
    }

    /// What gxserver says it holds of the chat box.
    fn saved(state: &mut ChatState, revision: i64, content: &str) -> Vec<Effect> {
        let held = json!({ "content": content, "updatedAt": "", "originClientId": "c",
            "version": { "draftId": "d1", "revision": revision } });
        state.session.synced_draft = Some(held.into());
        settle(state, &ChatContext::default())
    }

    /// The answers left the chat box and "Half a thought" stands in it again, as revision 5.
    fn came_back() -> ChatState {
        let (mut state, _) = kept("Half a thought");
        let answers = format!("{PILL}Yes");
        box_says(&mut state, true, &answers);
        let read = sent(&mut state, &ChatContext::default(), &answers, None);
        let back = settled(&mut state, &read, ok(json!("")));
        assert_eq!(swap(&back), ("", "Half a thought"));
        // Typed in between: the box is asked again.
        let again = box_says(&mut state, false, "New words");
        let (expected, content) = swap(&again);
        assert_eq!(expected, "New words");
        assert!(content.starts_with("New words") && content.ends_with("Half a thought"));
        state.composer.version = Some(draft(5));
        let content = content.to_string();
        assert!(box_says(&mut state, true, &content).is_empty());
        state
    }

    #[test]
    fn what_was_kept_leaves_the_queue_only_once_its_draft_is_saved() {
        let mut state = came_back();
        // Nothing saved, an older revision, another draft: the row stays.
        assert!(settle(&mut state, &ChatContext::default()).is_empty());
        assert!(saved(&mut state, 4, "Half a thought").is_empty());
        // Another device went on in the same draft without these words.
        assert!(saved(&mut state, 7, "Other words").is_empty());
        assert_eq!(kept_rows(&state).len(), 1);
        let gone = saved(&mut state, 5, "New words\n\nHalf a thought");
        let (_, method, params) = call(&gone);
        assert_eq!(*method, ChatRpcMethod::RemoveSessionChatQueuedPrompt);
        assert_eq!(params["promptId"], "p1");
        assert!(saved(&mut state, 6, "Half a thought").is_empty());
    }

    #[test]
    fn a_kept_text_changed_on_another_device_stays() {
        let mut state = came_back();
        state.session.queue_prompts = Some(vec![row("Half a thought, and more")]).into();
        assert!(saved(&mut state, 5, "Half a thought").is_empty());
    }

    #[test]
    fn a_message_of_the_readers_own_brings_it_back_into_an_empty_box_only() {
        for (left, comes) in [("", true), ("Next", false)] {
            let (mut state, _) = kept("Half a thought");
            box_says(&mut state, true, &format!("{PILL}Yes"));
            let read = sent(&mut state, &ChatContext::default(), "Something else", None);
            let back = settled(&mut state, &read, ok(json!(left)));
            assert_eq!(!back.is_empty(), comes, "{left}");
        }
    }

    /// A change asked of a Live page leaves through the page's own box, a guest's message through
    /// theirs: the kept words belong in neither.
    #[test]
    fn another_box_of_the_chat_never_gets_what_was_kept() {
        let page_box = crate::event::StartConfig {
            page_box: Some("page-1".to_string()),
            ..Default::default()
        };
        for page in [true, false] {
            let (mut state, _) = kept("Half a thought");
            box_says(&mut state, true, &format!("{PILL}Yes"));
            if page {
                state.session.boot_config = Some(page_box.clone());
            } else {
                state.session.collab_guest = Some(json!({ "viewerId": "v1" })).into();
            }
            let said = sent(&mut state, &ChatContext::default(), "Make it blue", None);
            assert!(said.is_empty(), "{said:?}");
            assert_eq!(kept_rows(&state).len(), 1);
            // The chat's own next message brings them back.
            state.session.boot_config = None;
            state.session.collab_guest = None.into();
            let read = sent(&mut state, &ChatContext::default(), "Something else", None);
            let back = settled(&mut state, &read, ok(json!("")));
            assert_eq!(swap(&back), ("", "Half a thought"));
        }
    }

    #[test]
    fn a_text_that_went_out_after_all_leaves_the_queue() {
        let (mut state, _) = kept("Half a thought");
        let text = format!("Half a thought\n\n{PILL}Yes");
        let gone = sent(&mut state, &ChatContext::default(), &text, None);
        assert_eq!(call(&gone).1, &ChatRpcMethod::RemoveSessionChatQueuedPrompt);
        // It came back, and was sent before its draft was saved.
        let mut state = came_back();
        let gone = sent(
            &mut state,
            &ChatContext::default(),
            "Whole thought",
            Some(&draft(6)),
        );
        assert_eq!(call(&gone).1, &ChatRpcMethod::RemoveSessionChatQueuedPrompt);
    }

    #[test]
    fn a_row_that_is_not_paused_is_taken_out_and_the_text_stays() {
        let (mut state, read) = tapped_yes();
        let keep = settled(&mut state, &read, ok(json!("Half a thought")));
        let ordinary = json!({ "id": "p1", "text": "Half a thought", "state": "queued" });
        let place = settled(
            &mut state,
            &keep,
            ok(json!({ "queue": [ordinary], "prompt": ordinary })),
        );
        assert_eq!(
            call(&place[..1]).1,
            &ChatRpcMethod::RemoveSessionChatQueuedPrompt
        );
        assert!(swap(&place[1..]).1.starts_with("Half a thought"));
    }

    #[test]
    fn a_key_in_the_box_is_never_queued() {
        let (mut state, read) = tapped_yes();
        let key = format!("Use sk-ant-api03-{}", "aB3dE5fG7hJ9kL1m".repeat(4));
        assert!(keeps_out_of_drafts(&key));
        let place = settled(&mut state, &read, ok(json!(key)));
        assert!(swap(&place).1.starts_with(&key));

        // Typed while the words before it were being queued: they leave the queue again, and the
        // whole text stays in the box.
        let (mut state, _) = kept("Half");
        let place = box_says(&mut state, false, &key);
        let (_, method, params) = call(&place[..1]);
        assert_eq!(*method, ChatRpcMethod::RemoveSessionChatQueuedPrompt);
        assert_eq!(params["promptId"], "p1");
        assert!(!format!("{place:?}").contains("UpdateSessionChatQueuedPrompt"));
        assert!(swap(&place[1..]).1.starts_with(&key));
    }

    #[test]
    fn a_text_the_queue_has_already_is_not_queued_twice_after_a_restart() {
        let (mut state, read) = tapped_yes();
        state.session.queue_prompts = Some(vec![row("Half a thought")]).into();
        let place = settled(&mut state, &read, ok(json!("Half a thought")));
        assert_eq!(swap(&place), ("Half a thought", &*format!("{PILL}Yes")));
    }

    #[test]
    fn a_button_says_put_in_chat_only_where_its_answer_goes_there() {
        let (mut state, _) = tapped_yes();
        assert!(label_says_so(&state));
        state.extras.panels.inbox_catch_up.open = true;
        assert!(!label_says_so(&state));
        state.extras.panels.inbox_catch_up.open = false;
        state.core.answer_tap_in_chat = false;
        assert!(!label_says_so(&state));
    }

    #[test]
    fn an_older_gxserver_sends_the_answer() {
        let (mut state, _) = tapped_yes();
        let id = state.transcript_view.question_forms[0].id.clone();
        state.core.answer_tap_supported = false;
        assert!(take(&mut state, &tap(&id), &ChatContext::default()).is_none());
    }

    #[test]
    fn a_row_of_the_inbox_goes_into_the_box_and_says_so() {
        let (mut state, _) = tapped_yes();
        let id = state.transcript_view.question_forms[0].id.clone();
        state.questions.box_answers = Default::default();
        let mut from_inbox = tap(&id);
        from_inbox.params.insert(
            crate::extras::inbox_undo::PARAM.to_string(),
            json!("dock-questions:1"),
        );
        // Whole dispatch: nothing holds it behind an Undo on the way.
        state.core.controller_started = true;
        let context = ChatContext {
            undo_ms: Some(5_000),
            ..Default::default()
        };
        let effects = crate::dispatch::actions::dispatch(&mut state, &from_inbox, &context);
        assert!(
            effects.iter().any(|effect| matches!(
                effect,
                Effect::SendRpc {
                    method: ChatRpcMethod::ReadNativeComposer,
                    ..
                }
            )),
            "{effects:?}"
        );
        assert!(state.extras.panels.inbox_catch_up.held.is_empty());

        state.composer.in_box = crate::state::Stamped::new(in_box(&format!("{PILL}Yes")));
        let row = |tag: &str| json!({ "key": "dock-questions:x", "age": "now", "reply": { "tag": tag, "form": id } });
        let mut rows = [row("Q9"), row("Q10")];
        mark_rows(&state, &mut rows);
        assert_eq!(
            (&rows[0]["age"], &rows[0]["inBox"]),
            (&json!(NOT_SENT), &json!(true))
        );
        assert_eq!(rows[1]["age"], "now");

        // Sent with Unsend on, the box is empty and the answer still waits.
        state.composer.in_box = Default::default();
        let send = action(
            ActionKind::Send,
            json!({
                "text": format!("{PILL}Yes"), "unsendMs": 5_000,
                "draftVersion": { "draftId": "d1", "revision": 1 },
            }),
        );
        let context = ChatContext::default().with_random_ids([1, 2]);
        assert!(crate::composer::unsend::intercept(&mut state, &context, &send, None).is_some());
        let mut rows = [row("Q9")];
        mark_rows(&state, &mut rows);
        assert_eq!(rows[0]["age"], NOT_SENT);

        // In the queue until the agent has finished its turn.
        state.composer.unsend = Default::default();
        let queued = json!({ "id": "p1", "text": format!("{PILL}Yes"), "state": "queued" });
        state.session.queue_prompts = Some(vec![queued]).into();
        let mut rows = [row("Q9"), row("Q8")];
        mark_rows(&state, &mut rows);
        assert_eq!(
            (&rows[0]["age"], &rows[1]["age"]),
            (&json!(NOT_SENT), &json!("now"))
        );
    }

    /// A chat with an open ask that takes several answers.
    fn asks_for_several() -> ChatState {
        let (mut state, _) = tapped_yes();
        state.questions.box_answers = Default::default();
        state.session.coordinator_threads = Some(
            json!({ "work": { "items": [{ "ref": "W5", "asks": [{
                "tag": "Q12", "text": "Which ones?", "open": true, "takesNote": true,
                "answers": [{ "label": "macOS" }, { "label": "Windows" }],
            }] }] } })
            .into(),
        )
        .into();
        state
    }

    fn ticked(note: &str) -> UserAction {
        action(
            ActionKind::CoordinatorBoardAnswer,
            json!({
                "key": "work-ask:W5:Q12", "item": "W5", "ask": "Q12",
                "picks": ["macOS", "Windows"], "note": note,
            }),
        )
    }

    #[test]
    fn words_written_beside_ticked_answers_are_sent_not_dropped() {
        // Ticks alone wait in the chat box, all of them.
        let mut state = asks_for_several();
        let taken = take(&mut state, &ticked(""), &ChatContext::default());
        assert!(taken.is_some());
        assert_eq!(
            state.questions.box_answers.waiting[0].words,
            "macOS, Windows"
        );
        // With words from the Reply box, both go out as that box's Send always sent them.
        let mut state = asks_for_several();
        state.core.controller_started = true;
        let words = "but Linux first";
        let context = ChatContext::default();
        assert!(take(&mut state, &ticked(words), &context).is_none());
        let effects = crate::dispatch::actions::dispatch(&mut state, &ticked(words), &context);
        let sent = effects.iter().any(|effect| {
            matches!(effect, Effect::SendRpc { params, .. }
                if params.to_string().contains(words) && params.to_string().contains("Windows"))
        });
        assert!(sent, "{effects:?}");
        assert!(state.questions.box_answers.waiting.is_empty());
    }

    #[test]
    fn another_answer_to_the_same_question_keeps_the_words_after_it() {
        let other = "[Which side?](answering:Q10) ";
        let text = put("", &answer(PILL, "Yes"));
        let text = put(&text, &answer(other, "Left"));
        assert_eq!(text, format!("{PILL}Yes\n{other}Left"));
        let text = text.replace("Yes\n", "Yes, but later\n");
        assert_eq!(
            put(&text, &answer(PILL, "No")),
            format!("{PILL}No, but later\n{other}Left")
        );
    }

    /// A card's answers left behind another question's pill would read as that question's words.
    #[test]
    fn a_cards_answers_go_first_and_keep_their_words() {
        let id = "0123456789abcdef0123456789abcdef";
        let message = format!(
            "<ghostex-page-answers page=\"{id}\" title=\"Plan (two)\">\n{{\"Q1\": \"Ünder\"}}\n</ghostex-page-answers>"
        );
        let card = answer_pills::card_pill("Plan [two]", &message);
        assert_eq!(answer_pills::expand_cards(&card).unwrap(), message);
        let other = "[Which side?](answering:Q10) ";
        let text = format!("{PILL}Yes\n{card}but soon\n{other}Left");
        assert_eq!(
            answer_pills::expand_cards(&text).unwrap(),
            format!("{message}\nbut soon\n{PILL}Yes\n{other}Left")
        );
        let found = in_box(&text);
        assert_eq!(found["Q9"], "Yes");
        assert_eq!(found["Q10"], "Left");
        assert_eq!(found[id], "");
        assert!(is_answers(&text));
    }
}
