//! Answering a question from its card: sending, retrying and settling.

use super::*;

/// `insertBoardReference {reference, text, start, end}`: a card's reference put in the chat box at
/// the caret (`text` is the box's text, `start`..`end` its selection, in UTF-16 units), so the user
/// can comment on it.
///
/// CDXC:Coordinators 2026-11-05 DECISION:
/// User: "we need to be able to click on a card to add a reference to it in the chat so i can
/// comment on it". A card's Markdown link, `[title](board:B4)` for an item or the thread's session
/// ref, goes in the chat box, and the renderers focus the box. Since 2026-11-06 a plain click opens
/// the card instead (`toggle`); this runs on an ⌥-click, the open card's Mention button and the
/// menu's Mention in chat.
pub fn insert_reference(params: &serde_json::Map<String, Value>) -> Vec<crate::effect::Effect> {
    let reference = params
        .get("reference")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if reference.is_empty() {
        return Vec::new();
    }
    let text = params
        .get("text")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let units = text.encode_utf16().count();
    let offset = |name: &str| {
        params
            .get(name)
            .and_then(Value::as_u64)
            .map_or(units, |offset| (offset as usize).min(units))
    };
    // `insert_reference` spaces it off the words around it, as a mention is.
    let edit = crate::composer::references::insert_reference(
        text,
        reference,
        offset("start"),
        offset("end"),
    );
    vec![crate::effect::Effect::SetComposerText {
        content: edit.text,
        caret: Some(edit.caret),
        from_history: false,
    }]
}

/// `coordinatorBoardAnswer {key, item, label, text, ask?, picks?, note?}`: one of a card's answers (a board card's,
/// or a work item ask card's, which names its `ask` tag; "Done" on a task). It is recorded with
/// gxserver first (op `answer`, which refuses a second answer from any client), and only then sent
/// to the coordinator as a message ("B4: Yes"), without touching the chat box. A card already
/// answered here takes no second click. A Dismiss (op `cancel`, no `text`) is only recorded. A
/// pick-several ask's Send names its ticked answers in `picks` instead of `label` and `text`.
/// `note` is what the user wrote beside the answer: it is kept beside it and reaches the
/// coordinator on a line of its own ("W5 Q12: macOS, Windows", then "Note: Linux later").
///
/// CDXC:Coordinators 2026-11-05 WHY:
/// The coordinator received "B7: Yes" three times for one decision: three clicks a second and six
/// seconds apart, each its own send, while the busy coordinator queued them and the card showed no
/// sign the first had gone. Now the first click locks the card (the pick marked, the rest faded),
/// gxserver keeps the answer so a reload or another client cannot give a second, and the message's
/// send id is the item and answer, so the send ledger drops any repeat.
pub fn answer(
    state: &mut ChatState,
    params: &serde_json::Map<String, Value>,
    request_id: u64,
) -> Option<crate::effect::Effect> {
    let field = |name: &str| params.get(name).and_then(Value::as_str).unwrap_or_default();
    // A pick-several ask's Send (`picks`, in the order its menu shows them): one answer naming
    // every ticked one, which reaches the coordinator as "W5 Q12: macOS, Windows".
    let picks: Vec<&str> = params
        .get("picks")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|pick| !pick.trim().is_empty())
        .collect();
    let joined = picks.join(", ");
    let note = field("note").trim();
    // A gxserver from before notes would record the answers alone and could start approved work on
    // them, so it gets both as the user's own words.
    let ask = crate::extras::work_cards::open_ask(state, field("key"));
    if !note.is_empty() && !joined.is_empty() && ask.is_some_and(|ask| ask["takesNote"] != true) {
        let words = answer_in_words(&joined, note);
        let mut reply = params.clone();
        reply.retain(|name, _| name != "picks" && name != "note");
        reply.insert("op".into(), json!("reply"));
        reply.insert(
            "text".into(),
            json!(format!("{} {}: {words}", field("item"), field("ask"))),
        );
        reply.insert("label".into(), json!(words));
        let sent = answer(state, &reply, request_id)?;
        let notes = &mut state.extras.panels.board_answer_notes;
        notes.insert(field("key").to_string(), note.to_string());
        return Some(sent);
    }
    let several = format!("{} {}: {joined}", field("item"), field("ask"));
    let (key, item) = (field("key"), field("item"));
    let (label, text) = if picks.is_empty() {
        (field("label"), field("text"))
    } else {
        (joined.as_str(), several.as_str())
    };
    let text = answer_with_note(text, note);
    let text = text.as_str();
    // A Dismiss (`cancel`) is recorded and sends the agent nothing: gxserver tells it with the next
    // message it gets anyway (server/src/session_chat_dismissed.rs, where the decision lives).
    let cancel = field("op") == "cancel";
    let version = crate::extras::work_cards::item_version_for_key(state, key);
    if (text.is_empty() && !cancel)
        || item.is_empty()
        || state
            .extras
            .panels
            .board_answer_for(key, &version)
            .is_some()
    {
        return None;
    }
    let reply = field("op") == "reply";
    let retrying_unsent = state.extras.panels.board_answer_unsent.contains(key);
    let delivery_id = if retrying_unsent {
        state
            .extras
            .panels
            .board_answer_delivery_ids
            .get(key)
            .cloned()
    } else {
        None
    }
    .unwrap_or_else(|| {
        let salt = if key.starts_with("work-done:") {
            let generation = state.extras.panels.board_answer_generation.wrapping_add(1);
            state.extras.panels.board_answer_generation = generation;
            crate::extras::work_cards::done_delivery_salt(state, key, generation)
        } else {
            String::new()
        };
        let answer = answer_with_note(label, note);
        answer_send_id(&state.identity.session_id, key, &answer, &salt)
    });
    let panels = &mut state.extras.panels;
    panels.board_answer_notes.remove(key);
    panels
        .board_answers
        .insert(key.to_string(), label.to_string());
    if version.is_empty() {
        panels.board_answer_versions.remove(key);
    } else {
        panels
            .board_answer_versions
            .insert(key.to_string(), version);
    }
    panels
        .board_answer_delivery_ids
        .insert(key.to_string(), delivery_id);
    // Recorded already and only its message failed: this try sends the message alone.
    if retrying_unsent {
        return Some(answer_message(state, request_id, key, label, text, reply));
    }
    panels.board_answer_requests.insert(
        request_id,
        (key.to_string(), label.to_string(), text.to_string(), reply),
    );
    let mut body = json!({
        "projectId": state.identity.project_id,
        "sessionId": state.identity.session_id,
        // `cancel` withdraws a work ask for good (work.rs); its message goes the same way.
        // `reply` records the user's own words (the dock's Reply).
        "op": match field("op") { "cancel" => "cancel", "reply" => "reply", _ => "answer" },
        "item": item,
        "answer": label,
    });
    // A work item card's ask names its question tag (`extras::work_cards`).
    let ask = field("ask");
    if !ask.is_empty() {
        body["ask"] = json!(ask);
    }
    if !picks.is_empty() {
        body["picks"] = json!(picks);
    }
    if !note.is_empty() {
        body["note"] = json!(note);
    }
    state
        .extras
        .panels
        .board_answer_calls
        .insert(request_id, body.clone());
    Some(crate::effect::Effect::SendRpc {
        request_id,
        method: crate::wire::ChatRpcMethod::CoordinatorBoard,
        params: Box::new(body),
    })
}

/// Shows the card `key` as answered, as `answered` (the state its answer was tried on) has it, while
/// that answer waits behind its Undo. Answers whether there is anything to show.
pub(crate) fn show_answered(state: &mut ChatState, answered: &ChatState, key: &str) -> bool {
    let from = &answered.extras.panels;
    let panels = &mut state.extras.panels;
    let Some(label) = from.board_answers.get(key) else {
        return false;
    };
    if panels.board_answers.contains_key(key) {
        return false;
    }
    panels.board_answers.insert(key.to_string(), label.clone());
    match from.board_answer_versions.get(key) {
        Some(version) => {
            panels
                .board_answer_versions
                .insert(key.to_string(), version.clone());
        }
        None => {
            panels.board_answer_versions.remove(key);
        }
    }
    true
}

/// Shows the card `key` as open again.
pub(crate) fn show_open(state: &mut ChatState, key: &str) {
    state.extras.panels.board_answers.remove(key);
    state.extras.panels.board_answer_versions.remove(key);
}

/// Draws the message of every answer on its way that has no bubble yet
/// ([`begin_card_reply`](crate::session::sends::begin_card_reply)): at the press, while its record
/// is still being made.
///
/// An ask another thread asked is answered in that thread, so its answer is drawn here only if
/// gxserver did not take it there and its message goes to this chat after all.
pub fn draw_answers(state: &mut ChatState, context: &ChatContext) {
    let panels = &state.extras.panels;
    let known = |key: &str, text: &str| panels.board_answer_bubbles.get(&attempt(key, text));
    let recording = panels
        .board_answer_requests
        .values()
        .filter(|(key, _, text, _)| known(key, text).is_none())
        .map(|(key, _, text, _)| (key.clone(), text.clone(), asked_by_a_thread(state, key)));
    let sending = panels.board_answer_sends.iter().filter_map(|(id, sent)| {
        let text = panels.board_answer_calls.get(id)?["text"].as_str()?;
        let drawn = known(&sent.0, text).is_some_and(Option::is_some);
        (!drawn).then(|| (sent.0.clone(), text.to_string(), false))
    });
    let undrawn: Vec<(String, String, bool)> = recording
        .chain(sending)
        .filter(|(_, text, _)| !text.is_empty())
        .collect();
    for (key, text, elsewhere) in undrawn {
        let bubble = (!elsewhere)
            .then(|| crate::session::sends::begin_card_reply(state, context, &text))
            .flatten();
        // Kept without one too: who asked is settled at the press, not by a card that closed since.
        let bubbles = &mut state.extras.panels.board_answer_bubbles;
        bubbles.insert(attempt(&key, &text), bubble);
    }
}

/// An answer of its own: a card asked anew can be answered while its first answer is on its way.
pub(super) fn attempt(key: &str, text: &str) -> String {
    format!("{key}\n{text}")
}

fn asked_by_a_thread(state: &ChatState, key: &str) -> bool {
    crate::extras::work_cards::open_ask(state, key)
        .is_some_and(|ask| ask["fromThread"]["sessionId"].as_str().is_some())
}

/// The card's answer reached the chat, or (`Err`) no message of it will.
fn settle_bubble(state: &mut ChatState, key: &str, text: &str, answer: Result<&Value, ()>) {
    let bubbles = &mut state.extras.panels.board_answer_bubbles;
    if let Some(id) = bubbles.remove(&attempt(key, text)).flatten() {
        crate::session::sends::settle_card_reply(state, &id, answer);
    }
}

/// The message that tells the coordinator a card's answer, once gxserver has recorded it.
fn answer_message(
    state: &mut ChatState,
    request_id: u64,
    key: &str,
    label: &str,
    text: &str,
    reply: bool,
) -> crate::effect::Effect {
    let send_id = state
        .extras
        .panels
        .board_answer_delivery_ids
        .get(key)
        .cloned()
        .unwrap_or_else(|| answer_send_id(&state.identity.session_id, key, label, ""));
    let params = json!({
        "text": text,
        "sendRequestId": send_id,
    });
    let panels = &mut state.extras.panels;
    panels
        .board_answer_sends
        .insert(request_id, (key.to_string(), label.to_string(), reply));
    panels.board_answer_calls.insert(request_id, params.clone());
    crate::effect::Effect::SendRpc {
        request_id,
        method: crate::wire::ChatRpcMethod::SendSessionChatMessage,
        params: Box::new(params),
    }
}

/// The message that follows the record going out as `request_id`, as its parameters: what
/// gxserver's copy of the answer sends after it (Catch up's Undo, inbox_catch_up/held.rs). `None`
/// for a call that no message follows.
pub(crate) fn message_after(state: &ChatState, request_id: u64) -> Option<Value> {
    let panels = &state.extras.panels;
    let (key, _, text, _) = panels.board_answer_requests.get(&request_id)?;
    if text.is_empty() {
        return None;
    }
    let send_id = panels.board_answer_delivery_ids.get(key)?;
    Some(json!({ "text": text, "sendRequestId": send_id }))
}

/// Whether `request_id` is a board answer's record or message, or a reply from Recent, a status or
/// a suggestion, which [`wait_out_answer`] sends again by itself.
pub(crate) fn is_answer_call(state: &ChatState, request_id: u64) -> bool {
    let panels = &state.extras.panels;
    panels.board_answer_requests.contains_key(&request_id)
        || panels.board_answer_sends.contains_key(&request_id)
        || waits_out(panels.board_change_requests.get(&request_id))
}

fn waits_out(request: Option<&crate::state::PendingBoardChange>) -> bool {
    use crate::state::PendingBoardChange::{AnswerSuggestion, RecentReply};
    matches!(request, Some(RecentReply { .. } | AnswerSuggestion { .. }))
}

/// The record going out as `request_id` took over from gxserver's copy: a retry repeats `params`,
/// and its message keeps the id the copy's has.
pub(crate) fn take_over_copy(
    state: &mut ChatState,
    request_id: u64,
    params: &Value,
    message_id: Option<String>,
) {
    let panels = &mut state.extras.panels;
    if let Some(call) = panels.board_answer_calls.get_mut(&request_id) {
        *call = params.clone();
    }
    let key = panels.board_answer_requests.get(&request_id);
    if let Some((id, (key, ..))) = message_id.zip(key.cloned()) {
        panels.board_answer_delivery_ids.insert(key, id);
    }
}

/// Fires when the board answers gxserver never answered go again.
pub const BOARD_ANSWER_RETRY_TIMER: &str = "extras.boardAnswerRetry";

/// A board answer's call (its record or its message) got no answer from Ghostex's service, or
/// met it starting: the answer stays given, its card stays locked, and the same call goes again
/// every two seconds until the service answers. `None` when `request_id` is not such a call or
/// the outcome is an answer of gxserver's own, which [`settle_answer`] takes.
///
/// CDXC:SessionChat 2026-11-11 DECISION:
/// User: "you should self heal, don't show me this message, why do i need to press enter again
/// when you can press it for me". An answer given in the dock or the Work panel (a pick, Done, a
/// Reply) that met a restarting gxserver unlocked its card with an error toast, and a Reply
/// opened its box again for the user to send a second time. Time fixes that, so the app waits it
/// out, as a message from the chat box does (`composer/delivery.rs`). The record refuses a
/// second answer and the message carries the card's own send id, so a call that did land is not
/// applied twice.
///
/// CDXC:Inbox 2026-12-28 WHY: replies on a status or suggestion and from Recent wait too. They
/// used to say "Reply not sent" and put the words back in the chat box, while gxserver's own copy
/// (`inbox_catch_up/held.rs`) still delivered them: sending again doubled the message.
pub fn wait_out_answer(
    state: &mut ChatState,
    request_id: u64,
    outcome: &crate::wire::RpcOutcome,
    context: &ChatContext,
) -> Option<Vec<crate::effect::Effect>> {
    let crate::wire::RpcOutcome::Err { code, .. } = outcome else {
        return None;
    };
    if !matches!(
        code.as_deref(),
        None | Some("unreachable") | Some("serverStarting")
    ) {
        return None;
    }
    let panels = &mut state.extras.panels;
    if waits_out(panels.board_change_requests.get(&request_id)) {
        let reply = panels.board_change_requests.remove(&request_id)?;
        let params = panels.board_answer_calls.remove(&request_id)?;
        (panels.board_changes_waiting).push((reply, params, request_id));
        arm_retry(state, context);
        return Some(Vec::new());
    }
    let waiting = if let Some((key, label, reply)) = panels.board_answer_sends.remove(&request_id) {
        (key, label, String::new(), reply, true)
    } else {
        let (key, label, text, reply) = panels.board_answer_requests.remove(&request_id)?;
        panels.board_answer_resent.remove(&request_id);
        (key, label, text, reply, false)
    };
    let params = panels
        .board_answer_calls
        .remove(&request_id)
        .unwrap_or(Value::Null);
    let (key, label, text, reply, message) = waiting;
    panels
        .board_answer_waiting
        .push((key, label, text, reply, message, params, request_id));
    arm_retry(state, context);
    Some(Vec::new())
}

pub(super) fn arm_retry(state: &mut ChatState, context: &ChatContext) {
    state.core.timers.arm_once(
        BOARD_ANSWER_RETRY_TIMER,
        context.now_ms,
        crate::session::constants::UNREACHABLE_RETRY_DELAY_MS as f64,
    );
}

/// The retry clock fired: every waiting board answer call goes again as it was.
pub fn resend_waiting_answers(
    state: &mut ChatState,
    mut next_request_id: impl FnMut() -> u64,
) -> Vec<crate::effect::Effect> {
    let waiting = std::mem::take(&mut state.extras.panels.board_answer_waiting);
    let replies = std::mem::take(&mut state.extras.panels.board_changes_waiting);
    let panels = &mut state.extras.panels;
    let mut effects = Vec::new();
    for (reply, params, went_as) in replies {
        let request_id = next_request_id();
        panels.inbox_catch_up.follow(went_as, request_id);
        panels.board_answer_calls.insert(request_id, params.clone());
        panels.board_change_requests.insert(request_id, reply);
        effects.push(crate::effect::Effect::SendRpc {
            request_id,
            method: crate::wire::ChatRpcMethod::CoordinatorBoard,
            params: Box::new(params),
        });
    }
    let answers = waiting
        .into_iter()
        .map(|(key, label, text, reply, message, params, went_as)| {
            let request_id = next_request_id();
            panels.inbox_catch_up.follow(went_as, request_id);
            panels.board_answer_calls.insert(request_id, params.clone());
            let method = if message {
                panels
                    .board_answer_sends
                    .insert(request_id, (key, label, reply));
                crate::wire::ChatRpcMethod::SendSessionChatMessage
            } else {
                panels
                    .board_answer_requests
                    .insert(request_id, (key, label, text, reply));
                panels.board_answer_resent.insert(request_id);
                crate::wire::ChatRpcMethod::CoordinatorBoard
            };
            crate::effect::Effect::SendRpc {
                request_id,
                method,
                params: Box::new(params),
            }
        });
    effects.extend(answers);
    effects
}

/// The message's send id: the card and its answer, so the send ledger drops a repeat of the same
/// answer. gxserver takes 1 to 128 characters, and a Reply's answer is the user's own words, so a
/// longer one is the card and words hashed instead.
///
/// CDXC:Coordinators 2026-11-10 WHY:
/// The user's typed Reply on a Work panel item failed with "sendRequestId must be a string of 1
/// to 128 characters." and his text was gone: the id held the whole reply.
fn answer_send_id(session: &str, key: &str, label: &str, salt: &str) -> String {
    let plain = if salt.is_empty() {
        format!("board-answer-{session}-{key}-{label}")
    } else {
        format!("board-answer-{session}-{key}-{salt}-{label}")
    };
    if plain.chars().count() <= 128 {
        return plain;
    }
    // FNV-1a, so the same answer has the same id on every client and run.
    let hash = plain.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    let short: String = session.chars().take(40).collect();
    format!("board-answer-{short}-{hash:016x}")
}

/// Whether gxserver's "already answered" refusal quotes `label`, the answer this chat gave.
///
/// CDXC:Coordinators 2026-12-24 WHY: gxserver recorded an answer and its response was lost (gxserver restarting, a phone's link dropping). The app sent the record again by itself, was told "already answered", and stopped there: the card looked answered on every device and the coordinator was never told. The message goes now. If another device gave the same answer it carries the same send id, so gxserver delivers it once.
/// SEE-ALSO: the refusals in server/src/coordinators/work.rs (`answer`, `reply`) and server/src/session_needs_you/api.rs.
fn holds_answer(refusal: &str, label: &str) -> bool {
    // work.rs keeps this much of a Reply.
    let given: String = label.trim().chars().take(2_000).collect();
    !given.is_empty()
        && (refusal.contains(&format!("already answered: {given}."))
            || refusal.contains(&format!("already answered ({given})")))
}

/// Whether `call` gave a note that did not go where gxserver sent the answer (`noteKept`): one from
/// before notes knows none, and what an answer starts by itself (a rule, a limit reset) reads none.
fn note_lost(call: Option<&Value>, recorded: &Value) -> bool {
    call.is_some_and(|call| call["note"].is_string()) && recorded["noteKept"] != true
}

/// Whether the coordinator still gets a message once gxserver `recorded` the answer `request_id`
/// gave: not when its thread has it, note and all.
pub fn message_follows(state: &ChatState, request_id: u64, recorded: &Value) -> bool {
    let call = state.extras.panels.board_answer_calls.get(&request_id);
    recorded["forwardedToThread"] != true || note_lost(call, recorded)
}

/// A Reply that did not go: the card unlocks, and the Reply box opens again with the words and
/// why (desktop `workReplyFailed`), so nothing typed is lost.
pub(in crate::extras) fn reply_failed(
    key: &str,
    label: &str,
    message: &str,
) -> crate::effect::Effect {
    crate::effect::Effect::HostAction {
        action: "workReplyFailed".to_string(),
        params: Box::new(json!({ "key": key, "text": label, "message": message })),
    }
}

/// Takes gxserver's answer to [`answer`]'s record: once recorded, the message goes; refused because
/// the card was already answered, nothing goes and the card stays locked; refused otherwise, the
/// card unlocks and says why. Words refused either way are in their Reply again. `None` when
/// `request_id` is not such a record.
pub fn settle_answer(
    state: &mut ChatState,
    request_id: u64,
    answer: Result<&Value, String>,
    next_request_id: u64,
) -> Option<Vec<crate::effect::Effect>> {
    let call = state.extras.panels.board_answer_calls.remove(&request_id);
    if let Some((key, label, reply)) = state.extras.panels.board_answer_sends.remove(&request_id) {
        let text = call.as_ref().and_then(|call| call["text"].as_str());
        let bubble = answer.as_ref().map(|value| *value).map_err(|_| ());
        settle_bubble(state, &key, text.unwrap_or_default(), bubble);
        let note = text.and_then(|text| note_beside(text, &label));
        let written = note.or(reply.then_some(label.as_str()));
        return Some(settle_answer_message(state, &key, written, answer));
    }
    let (key, label, text, reply) = state
        .extras
        .panels
        .board_answer_requests
        .remove(&request_id)?;
    // A repeat refused because the card holds this very answer: the first try was recorded and
    // only its response was lost.
    let resent = state.extras.panels.board_answer_resent.remove(&request_id);
    let recorded = json!({});
    let answer = match answer {
        Err(message) if resent && holds_answer(&message, &label) => Ok(&recorded),
        other => other,
    };
    Some(match answer {
        // A Dismiss has no message; an answer already routed directly to an open worker thread
        // does not wake the coordinator either (Coordinators v2), unless its note went nowhere.
        Ok(value)
            if text.is_empty()
                || (value["forwardedToThread"] == true && !note_lost(call.as_ref(), value)) =>
        {
            settle_bubble(state, &key, &text, Err(()));
            state.extras.panels.board_answer_delivery_ids.remove(&key);
            Vec::new()
        }
        Ok(_) => {
            let went = &mut state.extras.panels.inbox_catch_up;
            went.follow(request_id, next_request_id);
            vec![answer_message(
                state,
                next_request_id,
                &key,
                &label,
                &text,
                reply,
            )]
        }
        Err(message)
            if message.contains("already answered")
                && !reply
                && !(call.as_ref()).is_some_and(|call| call["note"].is_string()) =>
        {
            settle_bubble(state, &key, &text, Err(()));
            state.extras.panels.board_answer_delivery_ids.remove(&key);
            Vec::new()
        }
        Err(message) => {
            settle_bubble(state, &key, &text, Err(()));
            let message =
                crate::session::error_card::failure_toast_message("Answer not sent", &message);
            if !message.contains("already answered") {
                state.extras.panels.board_answers.remove(&key);
                state.extras.panels.board_answer_versions.remove(&key);
                state.extras.panels.board_answer_delivery_ids.remove(&key);
            }
            let mut effects = vec![crate::effect::Effect::Toast {
                level: "error".to_string(),
                message: message.clone(),
            }];
            let note = call.as_ref().and_then(|call| call["note"].as_str());
            // The picks are still ticked on the card.
            let joined = state.extras.panels.board_answer_notes.get(&key);
            let note = note.or(joined.map(String::as_str));
            if let Some(words) = note.or(reply.then_some(label.as_str())) {
                effects.push(reply_failed(&key, words, &message));
            }
            effects
        }
    })
}

/// Takes the answer to an answer's message: sent, nothing more; failed, the card unlocks and a try
/// again sends the message alone (it is recorded), and what was `written` is in its Reply again.
fn settle_answer_message(
    state: &mut ChatState,
    key: &str,
    written: Option<&str>,
    answer: Result<&Value, String>,
) -> Vec<crate::effect::Effect> {
    let panels = &mut state.extras.panels;
    match answer {
        Ok(_) => {
            panels.board_answer_unsent.remove(key);
            panels.board_answer_delivery_ids.remove(key);
            panels.board_answer_notes.remove(key);
            Vec::new()
        }
        Err(message) => {
            panels.board_answers.remove(key);
            panels.board_answer_versions.remove(key);
            panels.board_answer_unsent.insert(key.to_string());
            let message =
                crate::session::error_card::failure_toast_message("Answer not sent", &message);
            let mut effects = vec![crate::effect::Effect::Toast {
                level: "error".to_string(),
                message: message.clone(),
            }];
            let joined = panels.board_answer_notes.get(key).map(String::as_str);
            if let Some(words) = joined.or(written) {
                effects.push(reply_failed(key, words, &message));
            }
            effects
        }
    }
}

/// `toggleCoordinatorBoardGroup {group}`: folds or unfolds a group; `coordinatorBoardMore
/// {group}`: shows all of a group's rows, or back to the first few.
///
/// A `card:<key>` entry opens that card and closes any other: one card is open at a time.
///
/// CDXC:Coordinators 2026-11-06 DECISION:
/// User, on the card-actions page (Q1450 "B", the card opens in place): "clicking on another one
/// should open that one instead ok?" A plain click opens the card in place (its whole line, its
/// links, its tags and its Open / Mention buttons), a click on another card opens that one and
/// closes the first, and a click on the open card closes it. Supersedes the 2026-11-05 decision
/// that a click puts the card in the chat box (10.47.0): mentioning is now an ⌥-click, the open
/// card's Mention button, or Mention in chat in its menu (Q1451, all three).
pub fn toggle(set: &mut std::collections::BTreeSet<String>, group: &str) {
    if group.is_empty() {
        return;
    }
    if set.remove(group) {
        return;
    }
    if group.starts_with(CARD_KEY_PREFIX) {
        set.retain(|entry| !entry.starts_with(CARD_KEY_PREFIX));
    }
    set.insert(group.to_string());
}
