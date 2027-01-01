//! A snoozed question form or question page ("later" in the code, its name until 2027). It stays answerable, but it
//! no longer counts as waiting: no pink dot on the session row, no count or ping on the ? pill, no
//! notification. gxserver keeps the list (`laterQuestionIds`, server/src/session_chat_open_questions/)
//! so every client agrees and it survives restarts; this side shows a change at once and keeps it
//! shown until the wire agrees.
//!
//! CDXC:Snooze 2027-01-01 DECISION:
//! User, of the For later button: "maybe we could move it to be part of snoozed indefinitely instead of having 2 different thing that do the same thing??", then picked "Your idea: only Snooze" and "Indefinite" on the page "For later and Snooze". A page card, a question form and a Resources row offer Snooze with its lengths (1 hour, 1 day, Indefinite, Custom…), and a snoozed one says "Snoozed" with the time left and is brought back with "Bring back", the one name for it everywhere. What was put off For later with no end is an Indefinite snooze (`later_until`), so it is listed under Snoozed in the Inbox too. Supersedes the For later and Not for later buttons of 2026-10-27 ("i wish i could just mark an inline html as "For later" so it isn't bothering me with pink dot or saying "unanswered" but then i can go back to it any time to answer it"), whose rule stays: a snoozed question leaves the session's question count (the sidebar's pink dot, `answer requested (n)`), the ? pill's count, ping and the turn-end notification, and can be answered any time. Answering it moves it to Answered; gxserver then forgets the mark.
//! SEE-ALSO: server/src/session_chat_open_questions/ (the stored list and the count), server/src/session_chat_send/answer_http.rs (`questionForLater`), questions/open_questions/ (the pill and its list), apps/desktop/src/app/native_chat/page_card.rs and question_form.rs, apps/mobile/app/src/chat/native/transcript/PageCard.tsx and QuestionForm.tsx.

use std::collections::{BTreeMap, BTreeSet};

use ghostex_gx_protocol::snooze::{self, SnoozeFor};
use serde_json::{json, Map, Value};

use crate::effect::Effect;
use crate::state::{ChatContext, ChatState};
use crate::wire::{ChatRpcMethod, RpcOutcome};

/// The marks set here that the wire has not confirmed yet, by form or page id: whether it is For
/// later, and the call that set it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LaterState {
    pub pending: BTreeMap<String, (bool, u64)>,
    /// Optimistic snooze end timestamps (epoch ms) for forms/pages snoozed via `snooze_at`, so
    /// snoozed rows move straight into the Inbox's Snoozed list in the same frame.
    pub pending_until: BTreeMap<String, i64>,
    /// The end gxserver's list had for it at that press, when it had one: a frame that still says
    /// so is from before the press and settles nothing ([`confirms`]).
    pub end_before: BTreeMap<String, i64>,
    /// The removals set here that the wire has not confirmed yet, by id, and the call that set them.
    pub removing: BTreeMap<String, u64>,
    /// The restores set here (Undo Seen / Recent Mark as unread) that the wire has not confirmed
    /// yet, by id, and the call that set them: prevents stale frames from re-hiding restored items
    /// and enables clean rollback on RPC error.
    pub restoring: BTreeMap<String, u64>,
    /// The stars set or taken off here that the wire has not confirmed yet, by page id: whether it
    /// is starred, and the call that set it (`star`).
    pub starring: BTreeMap<String, (bool, u64)>,
    /// The pages opened here that the wire has not confirmed yet, by page id, and the call that
    /// set them (`seen_on_open`).
    pub opening: BTreeMap<String, u64>,
    /// The pages marked unread again here (Recent's Mark as unread) that the wire still lists as
    /// opened, by lower-cased page id, and the call that set them (`unopen`).
    pub unopening: BTreeMap<String, u64>,
    /// In-flight `questionsReply` RPCs (`request_id -> (row_key, text, bubble)`) for double-send
    /// dedupe, typed-text preservation (`workReplyFailed`) on failure, and the message's bubble
    /// (its id in `pending.sends`).
    pub reply_requests: BTreeMap<u64, (String, String, Option<String>)>,
}

/// The forms and pages put off For later: gxserver's list with this client's changes on top.
pub fn later_ids(state: &ChatState) -> BTreeSet<String> {
    later_ids_at(state, 0)
}

/// [`later_ids`] read at `now_ms` (0 when the caller has no clock): any timed snooze whose end
/// (`later_question_until`) has passed is no longer put off, so a snoozed form or page returns to
/// Needs you as soon as its snooze ends even before a new server frame arrives.
pub fn later_ids_at(state: &ChatState, now_ms: i64) -> BTreeSet<String> {
    let mut ids: BTreeSet<String> = state
        .session
        .later_question_ids
        .iter()
        .filter(|id| {
            now_ms <= 0
                || state
                    .session
                    .later_question_until
                    .get(*id)
                    .is_none_or(|until| *until > now_ms)
        })
        .cloned()
        .collect();
    for (id, (later, _)) in &state.questions.later.pending {
        if *later {
            let expired = now_ms > 0
                && state
                    .questions
                    .later
                    .pending_until
                    .get(id)
                    .is_some_and(|until| *until <= now_ms);
            if !expired {
                ids.insert(id.clone());
            } else {
                ids.remove(id);
            }
        } else {
            ids.remove(id);
        }
    }
    ids
}

/// When form or page `id` comes back from its snooze (epoch ms), combining optimistic
/// `pending_until` with gxserver's `later_question_until`. One put off with no end (For later until
/// 2027, or by an older app) is snoozed indefinitely.
pub fn later_until(state: &ChatState, id: &str) -> Option<i64> {
    if let Some((later, _)) = state.questions.later.pending.get(id) {
        if !*later {
            return None;
        }
        if let Some(until) = state.questions.later.pending_until.get(id) {
            return Some(*until);
        }
    }
    let until = state.session.later_question_until.get(id).copied();
    until.or_else(|| {
        let put_off = state.questions.later.pending.contains_key(id)
            || state
                .session
                .later_question_ids
                .iter()
                .any(|known| known == id);
        put_off.then_some(snooze::INDEFINITE_MS)
    })
}

/// What each of `ids` says on its card and its Resources row: "Snoozed", with the time left when
/// it has an end ("Snoozed \u{b7} 40m").
pub fn snoozed_words(state: &ChatState, ids: &[String], now_ms: i64) -> BTreeMap<String, String> {
    ids.iter()
        .map(|id| {
            let left = later_until(state, id)
                .and_then(|until| crate::extras::work_cards::time_left(until, now_ms));
            let words = match left {
                Some(left) => format!("{SNOOZED} \u{b7} {left}"),
                None => SNOOZED.to_string(),
            };
            (id.clone(), words)
        })
        .collect()
}

/// The word for a put-off form or page.
pub const SNOOZED: &str = "Snoozed";

/// Whether any form or page is snoozed, on the wire or optimistically.
pub fn has_any_later_until(state: &ChatState) -> bool {
    !state.session.later_question_ids.is_empty()
        || !state.session.later_question_until.is_empty()
        || !state.questions.later.pending_until.is_empty()
}

/// The forms and pages the reader removed without answering: gxserver's list with this client's
/// removals on top, minus any restores currently pending. They no longer wait, count or notify,
/// and the list shows them under Earlier, dimmed, as Canceled.
///
/// CDXC:SessionChat 2026-10-30 DECISION:
/// User, of the Chat Resources list's For later rows: "when i hover on it then we should show the restore button and a new x button to remove a question without answering it". The X removes a form or page for good: it leaves the unanswered and For later counts, the ? pill's stepping and the header's "N for later", moves to Earlier, is kept across restarts in gxserver beside the For later list, and sends nothing to the agent. Then (2026-10-30, Q797): "Canceled" is the word, on the row in the list and on the question's card in the chat in place of For later or Waiting; the form still opens to be read but takes no answer (no picks, notes, Skip all or Send), and the phone's rows and form card do the same. Supersedes the row being marked like a withdrawn question.
pub fn removed_ids(state: &ChatState) -> BTreeSet<String> {
    let restoring = &state.questions.later.restoring;
    state
        .session
        .removed_question_ids
        .iter()
        .chain(state.questions.later.removing.keys())
        .filter(|id| !restoring.keys().any(|r| r.eq_ignore_ascii_case(id)))
        .cloned()
        .collect()
}

/// Every page the chat knows of (its loaded rows and its stored index): id, the file it was
/// published from, and when.
fn known_pages(state: &ChatState) -> Vec<(String, Option<String>, Option<i64>)> {
    use crate::transcript::open_questions::AskerKind;
    let mut pages: Vec<(String, Option<String>, Option<i64>)> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut add = |id: &str, source: Option<&String>, at: Option<i64>| {
        if seen.insert(id.to_string()) {
            pages.push((id.to_string(), source.cloned(), at));
        }
    };
    for asker in state.transcript_view.askers.iter() {
        if asker.kind == AskerKind::Page {
            add(&asker.id, asker.source.as_ref(), asker.at);
        }
    }
    for item in state.questions.content.items.iter() {
        if item.kind == crate::transcript::question_forms::ContentKind::Page {
            add(&item.id, item.source.as_ref(), item.at);
        }
    }
    let view = state.session.resource_index.view();
    for entry in view.records().iter() {
        if entry.kind == "page" {
            add(&entry.id, entry.source.as_ref(), entry.at_ms);
        }
    }
    pages
}

/// The pages shown starred: gxserver's list with this client's changes on top, each star moved
/// to the newest version of its page's file (a newer `ghostex show` of the same file, whose old
/// card reads Replaced). Taking a star off takes it off every version of that file.
///
/// CDXC:SessionChat 2026-11-16 DECISION:
/// BANOZZ asked on Discord ("star resources", 2026-11-13) to star pages in a chat and find them in
/// Resources; the user promised it and picked on the star-resources page (Q3540 to Q3549): pages
/// only; a Starred entry in the Resources filter (no group of its own; starred rows stay in
/// their groups), newest first; on the desktop a star in the page card's window bar, a row's hover
/// button and Star page in the page window's ⋯ menu; on the phone Star in the ⋯ menus of the
/// page card and the page sheet, and a star on starred rows; stars per session, which agents
/// cannot read; and when a newer version of the same file replaces a starred page, the star
/// follows it.
/// SEE-ALSO: server/src/session_chat_open_questions/starred_pages.rs (`set_starred`, the stored list),
/// questions/open_questions/ (the Starred filter), apps/desktop/src/app/native_chat/page_card.rs,
/// apps/desktop/src/app/window/visual_page_modal/more_menu.rs,
/// apps/mobile/app/src/chat/native/cards/CardMoreMenu.tsx.
pub fn starred_page_ids(state: &ChatState) -> BTreeSet<String> {
    let starring = &state.questions.later.starring;
    if state.session.starred_page_ids.is_empty() && starring.values().all(|(on, _)| !on) {
        return BTreeSet::new();
    }
    let pages = known_pages(state);
    let source_of = |id: &str| -> Option<&String> {
        pages
            .iter()
            .find(|(page, _, _)| page == id)
            .and_then(|(_, source, _)| source.as_ref())
    };
    // The files a star was taken off here: every version of them is off.
    let cleared: BTreeSet<&String> = starring
        .iter()
        .filter(|(_, (on, _))| !on)
        .filter_map(|(id, _)| source_of(id))
        .collect();
    let mut ids: BTreeSet<String> = state.session.starred_page_ids.iter().cloned().collect();
    for (id, (on, _)) in starring {
        if *on {
            ids.insert(id.clone());
        } else {
            ids.remove(id);
        }
    }
    let mut shown = BTreeSet::new();
    let mut files: BTreeSet<&String> = BTreeSet::new();
    for id in &ids {
        match source_of(id) {
            Some(source) if cleared.contains(source) => {}
            Some(source) => {
                files.insert(source);
            }
            None => {
                shown.insert(id.clone());
            }
        }
    }
    // Each starred file's newest version (the last one listed wins a tie, as the transcript's
    // order puts the newer one later).
    for file in files {
        let newest = pages
            .iter()
            .filter(|(_, source, _)| source.as_ref() == Some(file))
            .fold(
                None::<&(String, Option<String>, Option<i64>)>,
                |best, page| match best {
                    Some(best) if best.2 > page.2 => Some(best),
                    _ => Some(page),
                },
            );
        if let Some((id, _, _)) = newest {
            shown.insert(id.clone());
        }
    }
    shown
}

/// `pageStar {id, starred}`: stars a page in this chat, or takes its star off (every version of
/// its file). Only a page: a form or chart is not starred (Q3540).
pub fn star(state: &mut ChatState, id: &str, starred: bool) -> Vec<Effect> {
    let id = id.trim();
    if id.is_empty() || starred_page_ids(state).contains(id) == starred {
        return Vec::new();
    }
    if !known_pages(state).iter().any(|(page, _, _)| page == id) {
        return Vec::new();
    }
    let request_id = state.core.allocate_request_id();
    state
        .questions
        .later
        .starring
        .insert(id.to_string(), (starred, request_id));
    state.core.request_publish();
    vec![Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::AnswerSessionChatPrompt,
        params: Box::new(json!({
            "kind": "pageStar",
            "questionId": id,
            "starred": starred,
            "projectId": state.identity.project_id,
            "sessionId": state.identity.session_id,
        })),
    }]
}

/// `questionRemove {id}`: removes a form or page without answering it.
pub fn remove(state: &mut ChatState, id: &str) -> Vec<Effect> {
    remove_naming(state, id, None)
}

/// `questionRestore {id}`: restores a page marked Seen from the Inbox (its Undo toast). `dismissed`
/// is the name its removal recorded for the agent (`dismissal_name`): gxserver forgets it, so an
/// undone Seen is never told.
pub fn restore(state: &mut ChatState, id: &str, dismissed: Option<&str>) -> Vec<Effect> {
    restore_reopening(state, id, dismissed, false)
}

/// [`restore`]; with `reopen`, a Dismiss taken back from Recent: gxserver forgets the dismissal
/// when the agent was not told of it yet, and tells it the question is open again when it was.
fn restore_reopening(
    state: &mut ChatState,
    id: &str,
    dismissed: Option<&str>,
    reopen: bool,
) -> Vec<Effect> {
    let id = id.trim();
    if id.is_empty() {
        return Vec::new();
    }
    // Double-click / double-hotkey dedupe: ignore while a restore for this id is already pending.
    if state
        .questions
        .later
        .restoring
        .keys()
        .any(|known| known.eq_ignore_ascii_case(id))
    {
        return Vec::new();
    }
    state.questions.later.removing.remove(id);
    let lower = id.to_ascii_lowercase();
    state.extras.panels.pending_page_submits.remove(&lower);
    state.extras.panels.answered_page_ids.remove(&lower);
    let request_id = state.core.allocate_request_id();
    state
        .questions
        .later
        .restoring
        .insert(id.to_string(), request_id);
    state.core.request_publish();
    let mut params = json!({
        "kind": "questionRestore",
        "questionId": id,
        "projectId": state.identity.project_id,
        "sessionId": state.identity.session_id,
    });
    if let Some(name) = dismissed.map(str::trim).filter(|name| !name.is_empty()) {
        params["dismissed"] = json!(name);
        if reopen {
            params["reopened"] = json!(true);
        }
    }
    vec![Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::AnswerSessionChatPrompt,
        params: Box::new(params),
    }]
}

/// [`remove`], naming the question for the agent when it is the user's Dismiss (`dismissed`, as
/// the agent knows it): gxserver tells the agent with the next message it gets anyway.
fn remove_naming(state: &mut ChatState, id: &str, dismissed: Option<String>) -> Vec<Effect> {
    let id = id.trim();
    if id.is_empty() || removed_ids(state).contains(id) {
        return Vec::new();
    }
    state
        .questions
        .later
        .restoring
        .retain(|known, _| !known.eq_ignore_ascii_case(id));
    let request_id = state.core.allocate_request_id();
    state
        .questions
        .later
        .removing
        .insert(id.to_string(), request_id);
    state.core.request_publish();
    let mut params = json!({
        "kind": "questionRemove",
        "questionId": id,
        "projectId": state.identity.project_id,
        "sessionId": state.identity.session_id,
    });
    if let Some(name) = dismissed.filter(|name| !name.trim().is_empty()) {
        params["dismissed"] = json!(name);
    }
    vec![Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::AnswerSessionChatPrompt,
        params: Box::new(params),
    }]
}

/// `questionForLater {id, later}`: puts a form or page off For later, or takes that back.
pub fn set(state: &mut ChatState, id: &str, later: bool) -> Vec<Effect> {
    let id = id.trim();
    if id.is_empty() || later_ids(state).contains(id) == later {
        return Vec::new();
    }
    if later {
        return snooze_at(state, id, SnoozeFor::Indefinite, 0);
    }
    let request_id = state.core.allocate_request_id();
    state
        .questions
        .later
        .pending
        .insert(id.to_string(), (later, request_id));
    state.questions.later.pending_until.remove(id);
    state.core.request_publish();
    vec![Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::AnswerSessionChatPrompt,
        params: Box::new(json!({
            "kind": "questionForLater",
            "questionId": id,
            "later": later,
            "projectId": state.identity.project_id,
            "sessionId": state.identity.session_id,
        })),
    }]
}

/// `snoozeQuestion {id, hours | snoozeUntil | snoozeIndefinite}`: puts a form or page off For later
/// for `length`; gxserver brings it back by itself at the end
/// (server/src/session_chat_open_questions/for_later.rs `LATER_UNTIL_KEY`). A snooze again on one already put
/// off moves its end. The end shows under the Inbox's Snoozed section in the same frame as the click.
///
/// CDXC:SessionChat 2026-11-10 DECISION:
/// User: "for any ask i should be able to click 'Snooze' and snooze it for 1h 6h 24h or cancel it"
/// (the lengths since 2026-12-22 are in gx-protocol snooze.rs). Snooze is For later with an end, not
/// a second kind of putting off; Cancel is the removal (`remove`) that also tells the agent
/// (`cancel`; since 2026-11-17 only with its next message).
pub fn snooze_at(state: &mut ChatState, id: &str, length: SnoozeFor, now_ms: i64) -> Vec<Effect> {
    let id = id.trim();
    if id.is_empty() {
        return Vec::new();
    }
    let until = match length.ends_at(now_ms) {
        Ok(until) => until,
        Err(message) => return vec![crate::extras::actions::snooze_refused(message)],
    };
    let request_id = state.core.allocate_request_id();
    state
        .questions
        .later
        .pending
        .insert(id.to_string(), (true, request_id));
    let before = state.session.later_question_until.get(id).copied();
    let later = &mut *state.questions.later;
    later.pending_until.insert(id.to_string(), until);
    match before {
        Some(before) => later.end_before.insert(id.to_string(), before),
        None => later.end_before.remove(id),
    };
    state.core.request_publish();
    let mut params = Map::from_iter([
        ("kind".to_string(), json!("questionForLater")),
        ("questionId".to_string(), json!(id)),
        ("later".to_string(), json!(true)),
        ("projectId".to_string(), json!(state.identity.project_id)),
        ("sessionId".to_string(), json!(state.identity.session_id)),
    ]);
    length.write(&mut params, now_ms);
    vec![Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::AnswerSessionChatPrompt,
        params: Box::new(Value::Object(params)),
    }]
}

/// `cancelQuestion {id}`: the dock's Dismiss (Mark as read on a page that only waits to be seen).
/// Removes a form or page for good (`remove`) and sends the agent nothing: gxserver keeps its name
/// ("\"Release plan\" (Q12 to Q14)") and tells the agent with the next message it gets anyway, in
/// that message's hidden `<ghostex-system>` note, never as a bubble of the user's.
///
/// CDXC:SessionChat 2026-11-17 DECISION:
/// User, of "I dismissed your questions there: no need to ask them again." drawn as their own
/// bubble, twice for two dismissals: Dismiss is silent (Q3800 A, Q3801), on the phone too (Q3802),
/// and a row with no questions reads Mark as read. Supersedes the 2026-11-10 rule above that
/// Cancel also tells the agent. The full decision is in server/src/session_chat_dismissed.rs.
pub fn cancel(state: &mut ChatState, id: &str) -> Vec<Effect> {
    let name = dismissal_name(state, id);
    remove_naming(state, id, Some(name))
}

/// How the agent is told of a form or page the reader dismissed or marked Seen ("\"Release
/// plan\" (Q12 to Q14)", "\"Notes\" (marked read)").
pub fn dismissal_name(state: &ChatState, id: &str) -> String {
    let asker = state
        .transcript_view
        .askers
        .iter()
        .find(|asker| asker.id == id);
    let (tags, title, seen_only) = asker
        .map(|asker| (asker.waiting_tags(), asker.title.clone(), asker.seen_only))
        .or_else(|| {
            state
                .session
                .resource_index
                .view()
                .records()
                .iter()
                .find(|entry| entry.id == id)
                .map(|entry| (entry.tags.clone(), entry.title.clone(), entry.seen_only()))
        })
        .unwrap_or_default();
    dismissal_name_of(&title, &tags, seen_only)
}

/// [`dismissal_name`] of a form or page by its parts; gxserver names one with it when the page's
/// own window dismissed it (`dismissed: true`).
pub fn dismissal_name_of(title: &str, tags: &[String], seen_only: bool) -> String {
    let title = title
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace('"', "'");
    let tags = if tags.is_empty() {
        String::new()
    } else {
        crate::transcript::open_questions::tag_range(tags)
    };
    let name = match (title.is_empty(), tags.is_empty()) {
        (false, false) => format!("\"{title}\" ({tags})"),
        (false, true) => format!("\"{title}\""),
        (true, false) => tags,
        (true, true) => "an untitled form or page".to_string(),
    };
    if seen_only {
        format!("{name} (marked read)")
    } else {
        name
    }
}

/// `markQuestionAnswered {id}`: a dock row's ⋯ Mark answered on a form, page or one-click question
/// the reader already answered in their own words in the chat box. It leaves the dock as `remove`
/// takes it off, and the agent is told it was answered there, by its title with the tags it still
/// asks after it, as a Reply names it ("Settings layout (Q12): …").
///
/// CDXC:Coordinators 2026-11-16 DECISION:
/// User, on issue #627 (an ask answered in the normal chat box stays under Needs you until he
/// clicks a wrong answer to clear it): add "Mark answered" next to Dismiss in each question row's
/// ⋯ menu, on the desktop dock and the phone, which closes the ask by hand.
pub fn mark_answered(state: &mut ChatState, context: &ChatContext, id: &str) -> Vec<Effect> {
    let (tags, title) = state
        .transcript_view
        .askers
        .iter()
        .find(|asker| asker.id == id)
        .map(|asker| (asker.waiting_tags(), asker.title.clone()))
        .or_else(|| {
            state
                .session
                .resource_index
                .view()
                .records()
                .iter()
                .find(|entry| entry.id == id)
                .map(|entry| (entry.tags.clone(), entry.title.clone()))
        })
        .unwrap_or_default();
    let mut effects = remove(state, id);
    if effects.is_empty() {
        return effects;
    }
    let title = title.replace(['[', ']'], "");
    let name = match (title.trim().is_empty(), tags.is_empty()) {
        (false, false) => format!(
            "{} ({})",
            title.trim(),
            crate::transcript::open_questions::tag_range(&tags)
        ),
        (false, true) => title.trim().to_string(),
        (true, false) => crate::transcript::open_questions::tag_range(&tags),
        (true, true) => "Your questions there".to_string(),
    };
    let request_id = state.core.allocate_request_id();
    let message = format!("{name}: I answered this in the chat.");
    crate::session::sends::begin_press_message(state, context, request_id, &message);
    effects.push(Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::SendSessionChatMessage,
        params: Box::new(json!({
            "text": message,
            "sendRequestId": format!("question-answered-{}-{id}", state.identity.session_id),
        })),
    });
    effects
}

/// `markPagesSeen {ids}` and the Inbox's Seen and Clear Inbox (`MarkAllInboxRead`). Each page that
/// waits only to be looked at ("not seen yet") is removed as `cancel` does, so it leaves the dock,
/// the counts and the sidebar's dot on every client and gxserver keeps it across restarts, and the
/// agent hears of it as of a single row's Seen: by name, with the next message it gets anyway.
/// Returns the pages cleared with those names, for the Undo toast.
///
/// CDXC:Coordinators 2026-11-25 DECISION:
/// User: Clear Inbox on pages must tell the agent "like a single row does", where it used to tell
/// it nothing. Supersedes the 2026-11-16 rule that Mark all read reached the agent not at all.
///
/// CDXC:Coordinators 2026-11-16 DECISION:
/// User picked "reply and build" on issue #626 (a dock with 16 page cards "not seen yet", most of
/// them already read): the dock gets Mark all read, on the desktop and the phone. A page cleared
/// this way reads Seen on its card, as one marked seen on the page does.
///
/// Only a page still waiting to be seen is cleared: one that asks questions keeps waiting for its
/// answers.
pub fn mark_seen(state: &mut ChatState, ids: &[&str]) -> (Vec<Effect>, Vec<(String, String)>) {
    clear_pages(state, ids, true)
}

/// [`mark_seen`] for pages the user approved: the agent hears of them from the approval itself
/// (`extras::inbox_review`), so no name is recorded.
pub fn mark_approved(state: &mut ChatState, ids: &[&str]) -> (Vec<Effect>, Vec<(String, String)>) {
    clear_pages(state, ids, false)
}

fn clear_pages(
    state: &mut ChatState,
    ids: &[&str],
    tell: bool,
) -> (Vec<Effect>, Vec<(String, String)>) {
    let unseen: Vec<String> = crate::questions::open_questions::all_waiting(state)
        .into_iter()
        .filter(|asker| asker.seen_only)
        .filter(|asker| {
            ids.iter()
                .any(|id| asker.id.eq_ignore_ascii_case(id.trim()))
        })
        .map(|asker| asker.id)
        .collect();
    let mut effects = Vec::new();
    let mut cleared = Vec::new();
    for id in unseen {
        let name = if tell {
            dismissal_name(state, &id)
        } else {
            String::new()
        };
        let sent = remove_naming(state, &id, Some(name.clone()));
        if !sent.is_empty() {
            effects.extend(sent);
            cleared.push((id, name));
        }
    }
    (effects, cleared)
}

/// The pages that wait only to be looked at which the reader opened: gxserver's list with this
/// client's opens on top. Their dock rows and Work panel cards stay, but they no longer count as
/// unseen (the Work badge, the dock's header, gxserver's count behind the bell and the sidebar).
pub fn opened_page_ids(state: &ChatState) -> BTreeSet<String> {
    state
        .session
        .opened_page_ids
        .iter()
        .chain(state.questions.later.opening.keys())
        .map(|id| id.to_ascii_lowercase())
        .filter(|id| !state.questions.later.unopening.contains_key(id))
        .collect()
}

/// Recent's Mark as unread on a page that only waits to be seen: a page marked Seen (Seen, Clear
/// Inbox, Mark all read) has its removal taken back as Clear Inbox's Undo toast does ([`restore`], so the
/// agent is never told of it), and an opened one is no longer opened (`pageUnopened`, kept by
/// gxserver for every client). Either way it is back under Statuses, unread. Nothing reaches the
/// agent.
pub fn mark_unread(state: &mut ChatState, id: &str) -> Vec<Effect> {
    let id = id.trim();
    if id.is_empty() {
        return Vec::new();
    }
    let mut effects = Vec::new();
    if removed_ids(state)
        .iter()
        .any(|known| known.eq_ignore_ascii_case(id))
    {
        let name = dismissal_name(state, id);
        // A question the reader dismissed (not a page that only waited to be seen) is open again.
        let asks = state
            .transcript_view
            .askers
            .iter()
            .any(|asker| asker.id.eq_ignore_ascii_case(id) && !asker.seen_only);
        effects.extend(restore_reopening(state, id, Some(&name), asks));
    }
    let lower = id.to_ascii_lowercase();
    if opened_page_ids(state).contains(&lower) {
        state
            .questions
            .later
            .opening
            .retain(|known, _| !known.eq_ignore_ascii_case(id));
        let request_id = state.core.allocate_request_id();
        crate::extras::inbox_review::note_unopened(state, id);
        state.questions.later.unopening.insert(lower, request_id);
        state.core.request_publish();
        effects.push(Effect::SendRpc {
            request_id,
            method: ChatRpcMethod::AnswerSessionChatPrompt,
            params: Box::new(json!({
                "kind": "pageUnopened",
                "questionId": id,
                "projectId": state.identity.project_id,
                "sessionId": state.identity.session_id,
            })),
        });
    }
    effects
}

/// Whether a page that waits only to be looked at was opened ([`opened_page_ids`]).
pub fn page_opened(state: &ChatState, id: &str) -> bool {
    opened_page_ids(state).contains(&id.to_ascii_lowercase())
}

/// When the reader handled (marked seen, dismissed, opened, or answered) resource `id`, in epoch
/// ms (`CDXC:Coordinators 2026-12-09`, W172). Optimistically returns `now_ms` while a local Seen,
/// Dismiss, or Open request is still in flight so the row jumps to the top of Inbox `Recent`
/// immediately before gxserver sends the refreshed `resourceIndex`.
pub fn page_settled_at(state: &ChatState, id: &str, now_ms: i64) -> Option<i64> {
    let lower = id.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    if state
        .questions
        .later
        .removing
        .keys()
        .chain(state.questions.later.opening.keys())
        .any(|pending| pending.eq_ignore_ascii_case(&lower))
    {
        return Some(now_ms);
    }
    state
        .session
        .resource_index
        .view()
        .max_settled_at_ms_lower(&lower)
}

/// Opening a page that waits only to be looked at marks it opened (`pageOpened`, kept by gxserver
/// for every client): the dock, the Work panel, a Q-tag link, a chat link to it or its card, on the
/// desktop or the phone. Its dock row moves to Recent and its Work panel card stays until the
/// reader dismisses it or marks it seen (the page's own Mark as read, the dock's Mark all read); it
/// leaves every unseen count.
/// Nothing reaches the agent, and a call that fails is dropped without a word: the reader only
/// opened a page. `target` is the page's id or any address that names it.
///
/// CDXC:Coordinators 2026-11-19 DECISION:
/// User, of a dock row "ClickHouse demo notes: what we record and ask (not seen yet)": "i see
/// "(not seen)" here but i actually opened and went thro this, just want to keep it here. we
/// shouldn't show "(not seen)" like this". Only the page's own Mark as read (at its very end)
/// counted, so a page read but not pressed at its end kept counting as not seen on the bell and
/// badges. Opening it now counts as seen for the counts. Since 2026-12-06 its row moves to the
/// Inbox's Recent instead of staying (extras/inbox_statuses.rs, the user's Q647), which supersedes
/// "the row stays where he kept it".
pub fn seen_on_open(state: &mut ChatState, target: &str) -> Vec<Effect> {
    let target = target.trim();
    if target.is_empty() {
        return Vec::new();
    }
    let lower = target.to_ascii_lowercase();
    let opened = opened_page_ids(state);
    let ids: Vec<String> = crate::questions::open_questions::all_waiting(state)
        .into_iter()
        .filter(|asker| asker.seen_only && !asker.id.is_empty())
        .filter(|asker| lower.contains(&asker.id.to_ascii_lowercase()))
        .filter(|asker| !opened.contains(&asker.id.to_ascii_lowercase()))
        .map(|asker| asker.id)
        .collect();
    let mut effects = Vec::new();
    for id in ids {
        let request_id = state.core.allocate_request_id();
        // Opened again after Recent's Mark as unread: the open wins.
        state
            .questions
            .later
            .unopening
            .remove(&id.to_ascii_lowercase());
        state.questions.later.opening.insert(id.clone(), request_id);
        crate::extras::inbox_review::note_page_opened(state, &id);
        effects.push(Effect::SendRpc {
            request_id,
            method: ChatRpcMethod::AnswerSessionChatPrompt,
            params: Box::new(json!({
                "kind": "pageOpened",
                "questionId": id,
                "projectId": state.identity.project_id,
                "sessionId": state.identity.session_id,
            })),
        });
    }
    if !effects.is_empty() {
        state.core.request_publish();
    }
    effects
}

/// `questionsReply {id, text, reply?}`: the reader's own words on a whole form or page, from its
/// dock row's Reply, sent to the agent as a message without touching the chat box. `text` comes
/// already after its title and the questions it still asks ("Triage (Q12 to Q14): words",
/// `extras::work_cards`), as a work item ask's Reply comes as "W7 Q12: words". `raw_reply` (when
/// provided) holds the untagged words typed by the reader so a failure restores the exact typed
/// text into the Reply popover without duplicating the title/tags prefix. The form or page stays
/// open: the words answer none of its questions by themselves.
pub fn reply(
    state: &mut ChatState,
    context: &ChatContext,
    id: &str,
    text: &str,
    raw_reply: Option<&str>,
) -> Vec<Effect> {
    let text = text.trim();
    if id.is_empty() || text.is_empty() {
        return Vec::new();
    }
    let row_key = format!("dock-questions:{id}");
    let restore_text = raw_reply
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(text);
    // Double-click / double-hotkey dedupe: ignore while an identical reply is already in flight.
    if state
        .questions
        .later
        .reply_requests
        .values()
        .any(|(key, words, _)| key == &row_key && words == restore_text)
    {
        return Vec::new();
    }
    // The same words on the same form or page are one send on every client and run, so a second
    // press is dropped by the send ledger (FNV-1a, as `coordinator_board`'s answers are).
    let hash = format!("{id}\n{text}")
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        });
    let session: String = state.identity.session_id.chars().take(40).collect();
    let request_id = state.core.allocate_request_id();
    // gxserver sends the same words on the same page once, so what the chat shows already is them.
    let bubble = if crate::session::sends::chat_shows(state, text) {
        None
    } else {
        crate::session::sends::begin_card_reply(state, context, text)
    };
    state
        .questions
        .later
        .reply_requests
        .insert(request_id, (row_key, restore_text.to_string(), bubble));
    vec![Effect::SendRpc {
        request_id,
        method: ChatRpcMethod::SendSessionChatMessage,
        params: Box::new(json!({
            "text": text,
            "sendRequestId": format!("questions-reply-{session}-{hash:016x}"),
        })),
    }]
}

/// The call's answer, or `None` when it is not one of these. A refusal drops the change and says
/// why; a success keeps it shown until the wire carries it (`settle`).
pub fn rpc_settled(
    state: &mut ChatState,
    request_id: u64,
    outcome: &RpcOutcome,
) -> Option<Vec<Effect>> {
    if let Some((row_key, words, bubble)) = state.questions.later.reply_requests.remove(&request_id)
    {
        if let Some(bubble) = bubble {
            let answer = match outcome {
                RpcOutcome::Ok { result } => Ok(result),
                RpcOutcome::Err { .. } => Err(()),
            };
            crate::session::sends::settle_card_reply(state, &bubble, answer);
        }
        let RpcOutcome::Err { message, .. } = outcome else {
            return Some(Vec::new());
        };
        state.core.claim_refusal();
        let message = crate::session::error_card::failure_toast_message("Reply not sent", message);
        return Some(vec![
            Effect::Toast {
                level: "error".to_string(),
                message: message.clone(),
            },
            Effect::HostAction {
                action: "workReplyFailed".to_string(),
                params: Box::new(json!({
                    "key": row_key,
                    "text": words,
                    "message": message,
                })),
            },
        ]);
    }
    let marked = state
        .questions
        .later
        .pending
        .iter()
        .find(|(_, (_, request))| *request == request_id)
        .map(|(id, _)| id.clone());
    let removed = state
        .questions
        .later
        .removing
        .iter()
        .find(|(_, request)| **request == request_id)
        .map(|(id, _)| id.clone());
    let restored = state
        .questions
        .later
        .restoring
        .iter()
        .find(|(_, request)| **request == request_id)
        .map(|(id, _)| id.clone());
    let star = state
        .questions
        .later
        .starring
        .iter()
        .find(|(_, (_, request))| *request == request_id)
        .map(|(id, _)| id.clone());
    // A page's open is silent either way (`seen_on_open`): a refusal only drops it, so the page
    // counts as unseen again.
    let opened = state
        .questions
        .later
        .opening
        .iter()
        .find(|(_, request)| **request == request_id)
        .map(|(id, _)| id.clone());
    let unopened = state
        .questions
        .later
        .unopening
        .iter()
        .find(|(_, request)| **request == request_id)
        .map(|(id, _)| id.clone());
    if let Some(id) = unopened {
        let RpcOutcome::Err { message, .. } = outcome else {
            return Some(Vec::new());
        };
        state.core.claim_refusal();
        state.questions.later.unopening.remove(&id);
        state.core.request_publish();
        return Some(vec![Effect::Toast {
            level: "error".to_string(),
            message: crate::session::error_card::failure_toast_message(
                "Not marked unread",
                message,
            ),
        }]);
    }
    if let Some(id) = opened {
        if matches!(outcome, RpcOutcome::Err { .. }) {
            state.questions.later.opening.remove(&id);
            // Claimed, so the chat box shows no error card for it either (an older gxserver
            // refuses the kind).
            state.core.refusal_claimed = true;
            state.core.request_publish();
        }
        return Some(Vec::new());
    }
    if marked.is_none() && removed.is_none() && restored.is_none() && star.is_none() {
        return None;
    }
    let RpcOutcome::Err { message, .. } = outcome else {
        return Some(Vec::new());
    };
    state.core.claim_refusal();
    let what = if let Some(id) = star {
        state.questions.later.starring.remove(&id);
        "Star not changed"
    } else if let Some(id) = marked {
        state.questions.later.pending.remove(&id);
        state.questions.later.pending_until.remove(&id);
        state.questions.later.end_before.remove(&id);
        "Snooze not changed"
    } else if let Some(id) = restored {
        state.questions.later.restoring.remove(&id);
        "Question not restored"
    } else {
        if let Some(id) = removed {
            state.questions.later.removing.remove(&id);
        }
        "Question not removed"
    };
    state.core.request_publish();
    Some(vec![Effect::Toast {
        level: "error".to_string(),
        message: crate::session::error_card::failure_toast_message(what, message),
    }])
}

/// Forgets the stars the wire now carries: a star once its page is on gxserver's list, a star
/// taken off once neither the page nor another version of its file is.
fn settle_stars(state: &mut ChatState) {
    let starred = &state.session.starred_page_ids;
    let pages = if state.questions.later.starring.values().any(|(on, _)| !on) {
        known_pages(state)
    } else {
        Vec::new()
    };
    let source_of = |id: &str| -> Option<&String> {
        pages
            .iter()
            .find(|(page, _, _)| page == id)
            .and_then(|(_, source, _)| source.as_ref())
    };
    let settled: Vec<String> = state
        .questions
        .later
        .starring
        .iter()
        .filter(|(id, (on, _))| {
            if *on {
                return starred.contains(id);
            }
            let file = source_of(id);
            !starred
                .iter()
                .any(|known| known == *id || (file.is_some() && source_of(known) == file))
        })
        .map(|(id, _)| id.clone())
        .collect();
    if settled.is_empty() {
        return;
    }
    for id in settled {
        state.questions.later.starring.remove(&id);
    }
}

/// Forgets the changes the wire now carries.
pub fn settle(state: &mut ChatState) {
    if !state.questions.later.starring.is_empty() {
        settle_stars(state);
    }
    if !state.questions.later.unopening.is_empty() {
        let wire: BTreeSet<String> = state
            .session
            .opened_page_ids
            .iter()
            .map(|id| id.to_ascii_lowercase())
            .collect();
        if state
            .questions
            .later
            .unopening
            .keys()
            .any(|id| !wire.contains(id))
        {
            state
                .questions
                .later
                .unopening
                .retain(|id, _| wire.contains(id));
        }
    }
    if !state.questions.later.opening.is_empty() {
        let wire: BTreeSet<String> = state
            .session
            .opened_page_ids
            .iter()
            .map(|id| id.to_ascii_lowercase())
            .collect();
        if state
            .questions
            .later
            .opening
            .keys()
            .any(|id| wire.contains(&id.to_ascii_lowercase()))
        {
            state
                .questions
                .later
                .opening
                .retain(|id, _| !wire.contains(&id.to_ascii_lowercase()));
        }
    }
    let wire = &state.session.later_question_ids;
    let wire_until = &state.session.later_question_until;
    let removed = &state.session.removed_question_ids;
    // Runs on every event: the state is only borrowed mutably when a mark actually settles, so its
    // stamp (`state::Stamped`) stays put otherwise.
    let later = &state.questions.later;
    let settle_pending = later.pending.iter().any(|(id, (is_later, _))| {
        wire.contains(id) == *is_later && (!*is_later || confirms(later, wire_until, id))
    });
    let settle_removing = later.removing.keys().any(|id| removed.contains(id));
    let settle_restoring = later
        .restoring
        .keys()
        .any(|id| !removed.iter().any(|known| known.eq_ignore_ascii_case(id)));
    if !settle_pending && !settle_removing && !settle_restoring {
        return;
    }
    let later = &mut *state.questions.later;
    let settled: Vec<String> = later
        .pending
        .iter()
        .filter(|(id, (is_later, _))| {
            wire.contains(*id) == *is_later && (!*is_later || confirms(later, wire_until, id))
        })
        .map(|(id, _)| id.clone())
        .collect();
    for id in settled {
        later.pending.remove(&id);
        later.pending_until.remove(&id);
        later.end_before.remove(&id);
    }
    later.removing.retain(|id, _| !removed.contains(id));
    later
        .restoring
        .retain(|id, _| removed.iter().any(|known| known.eq_ignore_ascii_case(id)));
}

/// Whether gxserver's list shows the snooze pressed here: it has an end for `id`, and not just the
/// one it had before the press (the same end picked again is the press's own).
fn confirms(later: &LaterState, wire_until: &BTreeMap<String, i64>, id: &str) -> bool {
    let Some(pressed) = later.pending_until.get(id) else {
        return true;
    };
    wire_until
        .get(id)
        .is_some_and(|end| end == pressed || later.end_before.get(id) != Some(end))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A snooze picked while gxserver's list still has an older end for the same page shows its own
    /// end until a frame carries the new one.
    #[test]
    fn a_new_snooze_is_not_settled_by_the_end_before_it() {
        let mut state = ChatState::default();
        *state.session.later_question_ids = vec!["page".to_string()];
        state.session.later_question_until = [("page".to_string(), snooze::INDEFINITE_MS)].into();
        set(&mut state, "page", false);
        snooze_at(&mut state, "page", SnoozeFor::Hours(1), 1_000);
        settle(&mut state);
        let hour = 1_000 + snooze::HOUR_MS;
        assert_eq!(later_until(&state, "page"), Some(hour));
        // gxserver counts the hour from its own clock.
        state.session.later_question_until = [("page".to_string(), hour + 70)].into();
        settle(&mut state);
        assert!(state.questions.later.pending.is_empty());
        assert_eq!(later_until(&state, "page"), Some(hour + 70));
    }

    /// What was put off For later before 2027 has no end on the wire: it reads as an Indefinite
    /// snooze, so the Inbox lists it under Snoozed and nothing put aside is lost.
    #[test]
    fn what_was_put_off_for_later_is_snoozed_indefinitely() {
        let mut state = ChatState::default();
        *state.session.later_question_ids = vec!["old".to_string(), "timed".to_string()];
        state.session.later_question_until = [("timed".to_string(), 2 * snooze::HOUR_MS)].into();
        assert!(has_any_later_until(&state));
        assert_eq!(later_until(&state, "old"), Some(snooze::INDEFINITE_MS));
        assert_eq!(later_until(&state, "other"), None);
        let words = snoozed_words(&state, &["old".to_string(), "timed".to_string()], 0);
        assert_eq!(words["old"], "Snoozed");
        assert_eq!(words["timed"], "Snoozed \u{b7} 2h");
    }

    #[test]
    fn a_mark_shows_at_once_and_holds_until_the_wire_agrees() {
        let mut state = ChatState::default();
        let effects = set(&mut state, "page-a", true);
        assert_eq!(effects.len(), 1, "one call to gxserver");
        assert!(later_ids(&state).contains("page-a"));
        // A frame from before the write still says nothing: the mark stays.
        settle(&mut state);
        assert!(later_ids(&state).contains("page-a"));
        *state.session.later_question_ids = vec!["page-a".to_string()];
        state.session.later_question_until = [("page-a".to_string(), snooze::INDEFINITE_MS)].into();
        settle(&mut state);
        assert!(state.questions.later.pending.is_empty());
        assert!(later_ids(&state).contains("page-a"));
        // Bring back.
        set(&mut state, "page-a", false);
        assert!(!later_ids(&state).contains("page-a"));
        assert!(
            set(&mut state, "page-a", false).is_empty(),
            "already unanswered"
        );
    }

    #[test]
    fn a_refused_mark_is_dropped() {
        let mut state = ChatState::default();
        set(&mut state, "form-a", true);
        let request = state.questions.later.pending["form-a"].1;
        let effects = rpc_settled(
            &mut state,
            request,
            &RpcOutcome::Err {
                code: None,
                message: "no".to_string(),
                endpoint: None,
            },
        );
        assert!(matches!(effects.as_deref(), Some([Effect::Toast { .. }])));
        assert!(!later_ids(&state).contains("form-a"));
    }

    #[test]
    fn a_removal_shows_at_once_holds_until_the_wire_agrees_and_a_refusal_drops_it() {
        let mut state = ChatState::default();
        let effects = remove(&mut state, "page-a");
        assert_eq!(effects.len(), 1);
        assert!(removed_ids(&state).contains("page-a"));
        settle(&mut state);
        assert!(
            removed_ids(&state).contains("page-a"),
            "a frame from before the write"
        );
        *state.session.removed_question_ids = vec!["page-a".to_string()];
        settle(&mut state);
        assert!(state.questions.later.removing.is_empty());
        assert!(
            removed_ids(&state).contains("page-a"),
            "kept from the wire's list"
        );

        remove(&mut state, "form-a");
        let request = state.questions.later.removing["form-a"];
        let effects = rpc_settled(
            &mut state,
            request,
            &RpcOutcome::Err {
                code: None,
                message: "no".to_string(),
                endpoint: None,
            },
        );
        assert!(matches!(effects.as_deref(), Some([Effect::Toast { .. }])));
        assert!(!removed_ids(&state).contains("form-a"));
    }

    /// Opening a page that waits only to be looked at marks it opened, by its id or any address
    /// naming it, and keeps it listed; a page that asks questions, or one already opened, is left
    /// alone.
    #[test]
    fn opening_a_page_that_waits_to_be_seen_keeps_it_listed_but_counts_it_seen() {
        use crate::transcript::open_questions::{Asker, AskerKind};
        let page = |id: &str, seen_only: bool, tags: Vec<String>| Asker {
            id: id.to_string(),
            kind: AskerKind::Page,
            message_id: format!("m-{id}"),
            tags,
            answered: false,
            obsolete: false,
            withdrawn: Vec::new(),
            keys: Vec::new(),
            skipped: Vec::new(),
            superseded: Vec::new(),
            inherited: false,
            seen_only,
            source: None,
            replaced: false,
            prints: Vec::new(),
            rounds: Vec::new(),
            outside_answerers: Vec::new(),
            outside_answered_at: None,
            said: Vec::new(),
            title: id.to_string(),
            at: Some(1),
        };
        let unseen = "0123456789abcdef0123456789abcdef";
        let asks = "fedcba9876543210fedcba9876543210";
        let mut state = ChatState::default();
        *state.transcript_view.askers = vec![
            page(unseen, true, Vec::new()),
            page(asks, false, vec!["Q1".to_string()]),
        ];

        assert!(
            seen_on_open(&mut state, &format!("http://127.0.0.1:1/visual/{asks}")).is_empty(),
            "a page that asks questions keeps waiting for its answers"
        );
        assert!(!page_opened(&state, asks));

        let effects = seen_on_open(
            &mut state,
            &format!(
                "http://127.0.0.1:1/visual/{}?gx-readonly=1",
                unseen.to_uppercase()
            ),
        );
        let [Effect::SendRpc {
            request_id, params, ..
        }] = effects.as_slice()
        else {
            panic!("one call to gxserver: {effects:?}");
        };
        assert_eq!(params["kind"], "pageOpened");
        assert!(page_opened(&state, unseen));
        assert!(
            !removed_ids(&state).contains(unseen),
            "it keeps its dock row: opened is not removed"
        );
        assert!(
            crate::questions::open_questions::waiting(&state)
                .iter()
                .any(|asker| asker.id == unseen),
            "still listed until dismissed or marked seen"
        );
        assert!(
            seen_on_open(&mut state, unseen).is_empty(),
            "already opened"
        );

        // A refusal is dropped without a toast: the reader only opened a page.
        let effects = rpc_settled(
            &mut state,
            *request_id,
            &RpcOutcome::Err {
                code: None,
                message: "no".to_string(),
                endpoint: None,
            },
        );
        assert_eq!(effects, Some(Vec::new()));
        assert!(state.core.refusal_claimed, "no error card in the chat box");
        assert!(!page_opened(&state, unseen));

        // Once the wire carries it, the local mark is settled into gxserver's list.
        seen_on_open(&mut state, unseen);
        state.session.opened_page_ids = vec![unseen.to_string()];
        settle(&mut state);
        assert!(state.questions.later.opening.is_empty());
        assert!(page_opened(&state, unseen));
    }
}
