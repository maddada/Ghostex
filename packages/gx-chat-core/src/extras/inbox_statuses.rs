//! "Statuses" in the Inbox: the Live pages that ask nothing (`Asker::seen_only`, a page published
//! with no `<gx-questions>`), which only report what was done or answer something the user asked.
//! The dock lists them in their own section under the asks (`work_cards::dock_with`), newest
//! first, each with the thread that sent it and when it was sent. Opening one counts as reading
//! it: its row moves to Recent, and so does one read through Read, Catch up or Mark all read
//! ([`read_rows`]), so a status can be found again for a day. They never count among the pings, sound or notify: the dock's
//! header showed them as a small gray number (`statusCount`) until the user removed it on 2026-12-16 (work_cards/header.rs `work_dock_header`).
//!
//! CDXC:Coordinators 2026-12-06 DECISION:
//! User: "can we please make these live pages that are just reports about what was done or stuff
//! like that to answer questions i ask show as gray icon in the inbox and show in separate section
//! called "Statuses" and we need to show when the status was sent". A page with no question is a
//! status and a page with a question is an ask; Ghostex sorts them, agents label nothing. On the
//! mockups they picked B everywhere: its own section with the three newest statuses, the thread
//! name and the time, then "N more" and Mark all read (Q645, Q646), folding like Being built does
//! ("not always open. should be able to collapse statuses section like i can collapse being built
//! section"); a status opens like any page and opening it counts as reading it, so it moves to
//! Recent (Q647); a small gray number beside the pink pings, no sound, no notification, the pink
//! count staying asks only (Q648). Supersedes the 2026-11-19 rule that an opened page keeps its row
//! (questions/later.rs `seen_on_open`) and Q4683 A's "N pages from last turn" bundle.
//!
//! A status is either such a page or a to-do style status (`ghostex needs-you status`, the
//! session's `needsYou.statuses`, [`note_rows`]): the to-do's row and floating card with Seen in
//! place of Done, for a short report without pictures.
//!
//! Statuses the user should look at are marked for the Review section (`inbox_review`), whose rules
//! differ: opening one does not read it.
//!
//! CDXC:Coordinators 2026-12-06 DECISION:
//! User: "allow me to mark 'statuses' pages as seen please", then on the Inbox options page (Q706
//! "Check on hover"): "Remove right click and swipe no need". Every status row carries its Seen
//! (`seen`): the computer shows a check in place of the row's time under the pointer, tooltip
//! "Seen"; the phone a small check at the row's end. Status rows have no right-click menu and no
//! swipe; asks keep theirs (Q4917, work_cards/questions.rs).
//! SEE-ALSO: apps/desktop/src/app/native_chat/inbox_statuses.rs (desktop and web),
//! apps/mobile/app/src/chat/native/cards/InboxStatuses.tsx (the phone),
//! server/src/session_chat_open_questions/ (statuses leave the pink dot and never notify).

use ghostex_gx_protocol::{card_words, suggestion_types};
use serde_json::{json, Value};

use crate::state::{ChatContext, ChatState};

/// How many statuses the section shows before its "N more".
pub const SHOWN: usize = 3;

/// What this chat did to the Statuses section: folded to its header, or showing every status
/// instead of the first [`SHOWN`]. Kept per chat for as long as the app runs, as Being built's
/// open list is. `sections` holds the same for each kind's own section ([`KINDS`]); `folded` and
/// `all` stay for a renderer from before them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatusesState {
    pub folded: bool,
    pub all: bool,
    pub sections: std::collections::BTreeMap<String, SectionFold>,
}

/// One kind's section: folded to its header, or showing every row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SectionFold {
    pub folded: bool,
    pub all: bool,
}

impl StatusesState {
    /// Each kind's section's fold, for the dock's cache (a fold is a toggle it patches in place).
    pub fn folded_map(&self) -> std::collections::BTreeMap<String, bool> {
        self.sections
            .iter()
            .map(|(id, fold)| (id.clone(), fold.folded))
            .collect()
    }

    /// Each kind's section's "show all", for the dock's cache (it changes the rows shown).
    pub fn all_map(&self) -> std::collections::BTreeMap<String, bool> {
        self.sections
            .iter()
            .map(|(id, fold)| (id.clone(), fold.all))
            .collect()
    }

    fn fold_of(&self, id: &str) -> SectionFold {
        self.sections.get(id).copied().unwrap_or_default()
    }
}

/// The kinds Statuses is split into, in the order the Inbox shows them: what is for the user to
/// review (`inbox_review`), then everything else finished: one row per finished
/// piece of work, its report page when it has one, else its `Done:` card, and every other status;
/// then the coordinator's suggestions, last as in every list and Catch up (the user's order of
/// 2026-12-26 in `inbox_catch_up`).
///
/// CDXC:Coordinators 2026-12-10 DECISION:
/// User, on the Statuses page (W243): "right now im seeing a LOT show up there i think we can do
/// better than this", then picked "By kind" (Q1199) and Suggestions in their own section (Q1200).
/// Then (W261 Q1218 "One Finished section"), seeing the same "work finished" news split between Done
/// and Reports only by whether the thread made a page: one Finished section, one row per finished
/// item that opens its page when it has one; progress updates never go in it. Supersedes the Done
/// and Reports sections of Q1199.
pub const KINDS: [(&str, &str); 3] = [
    super::inbox_review::REVIEW,
    FINISHED,
    ("suggestions", "Suggestions"),
];
pub const FINISHED: (&str, &str) = ("finished", "Finished");

/// Which kind's section a status row goes in ([`KINDS`]).
pub fn kind_of(row: &Value) -> &'static str {
    if row["note"] == true && text(row, "noteKind") == "suggestion" {
        return "suggestions";
    }
    if super::inbox_review::is_review(row) {
        return super::inbox_review::REVIEW.0;
    }
    "finished"
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Whether a dock row is a status: a Live page that asks nothing.
pub fn is_status(row: &Value) -> bool {
    row["page"] == true && row["seenOnly"] == true && !text(row, "pageId").is_empty()
}

/// The thread that posted page `id` in a coordinator's chat (the resource index's `thread`), or
/// "" for the coordinator's own pages and a plain session's.
fn thread_title(state: &ChatState, id: &str) -> String {
    state
        .session
        .resource_index
        .view()
        .page_by_id_ignore_ascii_case(id)
        .and_then(|entry| entry.from_thread.as_ref().or(entry.thread.as_ref()))
        .map(|thread| thread.title.trim().to_string())
        .unwrap_or_default()
}

/// Whether page `id` fulfilled an explicit `--page` coming-page request (`ResourceEntry.requested`,
/// preserved across republishes; CDXC:Coordinators 2026-12-09 W151 Q1059).
fn is_requested_page(state: &ChatState, id: &str) -> bool {
    state
        .session
        .resource_index
        .view()
        .is_requested_page_ignore_ascii_case(id)
}

/// How long ago a status was sent, as its row says it: "30m", "23h", "3d".
///
/// CDXC:Inbox 2026-12-29 DECISION:
/// User, of the "12:01 AM" on a suggestion above the chat box: "please never show the time here like you show 12:01 AM, always say 30m 1h etc". Supersedes the clock time today, the weekday and the date.
pub fn sent_label(at: i64, context: &ChatContext) -> String {
    crate::transcript::message_time::age_label(context.now_millis(), at)
}

/// "Sent 26h ago", "Sent now", of a [`sent_label`].
pub(super) fn sent_words(sent: &str) -> String {
    let ago = if sent == "now" { "" } else { " ago" };
    format!("Sent {sent}{ago}")
}

/// A status's row: the dock's own row for the page, with the thread that sent it, when, and its
/// Seen.
fn status_row(state: &ChatState, context: &ChatContext, at: i64, mut row: Value) -> Value {
    let id = text(&row, "pageId").to_string();
    row["kind"] = json!("status");
    row["status"] = json!("status");
    row["thread"] = json!(thread_title(state, &id));
    row["sent"] = json!(sent_label(at, context));
    row["sentTitle"] =
        crate::transcript::message_time::message_time(Some(at), context)["title"].clone();
    row["at"] = json!(at);
    row["unread"] = json!(true);
    if is_requested_page(state, &id) {
        row["requested"] = json!(true);
    }
    // A status asks for nothing: it never counts among the pings.
    row["needs"] = json!(false);
    // The row's own Seen (its check); no toast, Recent's Mark as unread brings it back.
    row["seen"] = json!({ "type": "markAllInboxRead", "pageIds": [id], "todoTags": [] });
    row["seenLabel"] = json!("Seen");
    super::inbox_review::mark(state, &mut row, None);
    row
}

/// The optimistic mark of a to-do style status marked seen here, until gxserver's frame says so
/// (the to-dos' `board_answers`, keyed `status-note:S3`).
pub(super) fn note_key(id: &str) -> String {
    format!("status-note:{id}")
}

/// Marks to-do style status `id` seen (`seen`) or unseen again (Clear Inbox's Undo toast, Recent's Mark as unread): hidden or shown
/// at once, and gxserver told (`/api/coordinatorBoard {op: seen | restore, item: "S3"}`,
/// server/src/session_needs_you/api.rs `status_seen`), which tells the agent with its next
/// message. `None` when the session holds no such status.
pub fn mark_note_seen(
    state: &mut ChatState,
    id: &str,
    seen: bool,
    request_id: u64,
) -> Option<crate::effect::Effect> {
    settle_note(state, id, seen, false, request_id)
}

/// Takes an approved to-do style status out of the Inbox as [`mark_note_seen`] does, without
/// telling the agent it was only seen (`inbox_review`).
pub fn mark_note_approved(
    state: &mut ChatState,
    id: &str,
    request_id: u64,
) -> Option<crate::effect::Effect> {
    settle_note(state, id, true, true, request_id)
}

pub(crate) fn title_of(state: &ChatState, id: &str) -> Option<String> {
    let note = (notes(state).into_iter()).find(|note| text(note, "id").eq_ignore_ascii_case(id))?;
    Some(text(&note, "title").to_string())
}

/// Whether every one of these statuses is a suggestion.
pub(crate) fn all_suggestions(state: &ChatState, ids: &[String]) -> bool {
    let notes = notes(state);
    ids.iter().all(|id| {
        notes
            .iter()
            .any(|note| text(note, "id") == id && text(note, "kind") == "suggestion")
    })
}

fn settle_note(
    state: &mut ChatState,
    id: &str,
    seen: bool,
    approved: bool,
    request_id: u64,
) -> Option<crate::effect::Effect> {
    let note = notes(state)
        .into_iter()
        .find(|note| text(note, "id").eq_ignore_ascii_case(id))?;
    let key = note_key(id);
    let id_lower = id.to_ascii_lowercase();
    let sent_at = text(&note, "sentAt").to_string();
    let already_seen = !state
        .extras
        .panels
        .status_note_reopening
        .contains(&id_lower)
        && (super::work_cards::at_ms(text(&note, "seenAt")).is_some()
            || state
                .extras
                .panels
                .board_answer_for(&key, &sent_at)
                .is_some());
    let queued = !seen && super::suggestion_queue::is_waiting(state, &note);
    // Double-click / double-hotkey dedupe: no-op when already in the target state.
    if seen == already_seen {
        return None;
    }
    let previous_answer = state.extras.panels.board_answers.get(&key).cloned();
    let previous_version = state.extras.panels.board_answer_versions.get(&key).cloned();
    let was_reopening = state
        .extras
        .panels
        .status_note_reopening
        .contains(&id_lower);
    if seen {
        state.extras.panels.status_note_reopening.remove(&id_lower);
        state.extras.panels.board_answers.insert(
            key.clone(),
            if approved { "Approved" } else { "Seen" }.to_string(),
        );
        if sent_at.is_empty() {
            state.extras.panels.board_answer_versions.remove(&key);
        } else {
            state
                .extras
                .panels
                .board_answer_versions
                .insert(key.clone(), sent_at);
        }
    } else {
        state.extras.panels.board_answers.remove(&key);
        state.extras.panels.board_answer_versions.remove(&key);
        state
            .extras
            .panels
            .status_note_reopening
            .insert(id_lower.clone());
    }
    state.core.request_publish();
    let waits = note_call_runs(state, &id_lower, false, None);
    let params = json!({
        "projectId": state.identity.project_id,
        "sessionId": state.identity.session_id,
        "op": if seen { "seen" } else { "restore" },
        "item": id,
        "approved": approved,
        // Take back, which gxserver refuses once the queue was sent.
        "queued": queued,
    });
    if waits {
        (state.extras.panels.status_note_calls).push((
            id_lower.clone(),
            request_id,
            params.clone(),
        ));
    }
    state.extras.panels.board_change_requests.insert(
        request_id,
        crate::state::PendingBoardChange::MarkNoteSeen {
            key,
            id_lower,
            seen,
            previous_answer,
            previous_version,
            was_reopening,
        },
    );
    (!waits).then(|| note_call(request_id, params))
}

/// Whether a call for the status `id_lower` waits for one before it, so Queue it and Take back
/// arrive in the order they were pressed, and (`queues`) several queued ones in the order they stand
/// in. `at` is its place among the calls that wait, `None` for a new one.
fn note_call_runs(state: &ChatState, id_lower: &str, queues: bool, at: Option<usize>) -> bool {
    let panels = &state.extras.panels;
    let answering = note_key(id_lower);
    let calls = &panels.status_note_calls;
    let behind = &calls[at.unwrap_or(calls.len())..];
    let running = (panels.board_change_requests.iter())
        .filter(|(request_id, _)| !behind.iter().any(|(_, behind, _)| behind == *request_id))
        .map(|(_, request)| request);
    // One without an answer goes again (`coordinator_board::answers`), and still counts as before.
    let again = (panels.board_changes_waiting.iter()).map(|(request, ..)| request);
    running.chain(again).any(|request| match request {
        crate::state::PendingBoardChange::MarkNoteSeen { id_lower: own, .. } => own == id_lower,
        crate::state::PendingBoardChange::AnswerSuggestion { key, queued, .. } => {
            (queues && *queued) || key.eq_ignore_ascii_case(&answering)
        }
        _ => false,
    })
}

fn note_call(request_id: u64, params: Value) -> crate::effect::Effect {
    crate::effect::Effect::SendRpc {
        request_id,
        method: crate::wire::ChatRpcMethod::CoordinatorBoard,
        params: Box::new(params),
    }
}

/// The calls that waited for the one that was just answered.
pub fn next_note_calls(state: &mut ChatState) -> Vec<crate::effect::Effect> {
    let mut calls = Vec::new();
    let mut at = 0;
    while let Some((id, _, params)) = state.extras.panels.status_note_calls.get(at) {
        if note_call_runs(state, id, text(params, "op") == "do", Some(at)) {
            at += 1;
            continue;
        }
        let (_, request_id, params) = state.extras.panels.status_note_calls.remove(at);
        calls.push(note_call(request_id, params));
    }
    calls
}

/// The session's to-do style statuses as gxserver's frame carries them (`needsYou.statuses`).
pub(super) fn notes(state: &ChatState) -> Vec<Value> {
    state
        .session
        .needs_you
        .as_ref()
        .and_then(|value| value["statuses"].as_array())
        .cloned()
        .unwrap_or_default()
}

/// The id a note's open row is snoozed under (`row_snooze`).
pub(super) fn snooze_id(note: &Value) -> String {
    let title = match kind_of_note(note) {
        "suggestion" => {
            suggestion_types::plain_title(text(note, "title"), text(note, "suggestionType"))
        }
        _ => text(note, "title"),
    };
    super::row_snooze::id_of(&json!({
        "key": note_key(text(note, "id")),
        "title": title,
        "raisedAt": text(note, "raisedAt"),
    }))
}

/// A note's kind; an older gxserver tells a suggestion by its title alone.
fn kind_of_note(note: &Value) -> &str {
    let kind = text(note, "kind");
    let suggests = || {
        text(note, "title")
            .trim_start()
            .to_ascii_lowercase()
            .starts_with("suggestion:")
    };
    if kind.is_empty() && suggests() {
        "suggestion"
    } else {
        kind
    }
}

/// Whether gxserver takes `what` (`answerable`, a suggestion's Queue it and Reply; `replyable`, any
/// other status's Reply) on this note, which it says of an unseen one only.
///
/// CDXC:Coordinators 2026-12-26 DECISION:
/// User: "This reply button isn't there at the beginning when this card loads, and then it appears. Please make the buttons at the bottom always consistently appear and not pop in." A status brought back by Undo or Mark as unread shows here at once, while gxserver's list still has it seen and so without its Reply until the next frame, a while on another computer. A gxserver that keeps the Inbox's Review (`needsYou.review`) takes both on every unseen status, so the row has them from its first frame.
fn takes(state: &ChatState, note: &Value, what: &str) -> bool {
    if note[what] == true {
        return true;
    }
    let back_here = state
        .extras
        .panels
        .status_note_reopening
        .contains(&text(note, "id").to_ascii_lowercase());
    let knows = state
        .session
        .needs_you
        .as_ref()
        .is_some_and(|value| value["review"].is_object());
    back_here && knows && (what == "replyable" || kind_of_note(note) == "suggestion")
}

/// A status card's one footer link (`statusAction`): a pull request, issue, commit or other web
/// link opens in Ghostex's browser (the default browser on right-click); a Live page (`…/visual/<id>`) opens where Settings > Chat >
/// Open Live pages in says (the popup by default; the phone's own page viewer), with
/// `page: true` and a `menu` the renderers show on right-click (desktop, which adds its own Open
/// in Side Panel first) or long press (phone).
///
/// CDXC:Coordinators 2026-12-12 DECISION:
/// User, of a Done card's "Open Live page": "clicking this should please open is as pop up and i should be able to right click on this button to open it in the sidepanel and the default browser". Supersedes the card always sending its link to the default browser.
pub(super) fn status_action(label: &str, url: &str) -> Value {
    let page = url
        .split(['?', '#'])
        .next()
        .is_some_and(|path| path.contains("/visual/"));
    // CDXC:Coordinators 2026-12-15 DECISION:
    // User, of a Done card's "Open what was posted" that opened the system browser: "it should've
    // opened in embedded unless i right click and select open external". A web link opens in
    // Ghostex's browser as a chat link does; the system browser is only the right-click item.
    if !page {
        return json!({
            "label": label,
            "url": url,
            "command": { "type": "openMarkdownLink", "href": url, "external": false },
            "menu": [{
                "label": "Open in Default Browser",
                "iconPath": "titlebar/external-link.svg",
                "command": { "type": "openMarkdownLink", "href": url, "external": true },
            }],
        });
    }
    json!({
        "label": label,
        "url": url,
        "page": true,
        "command": { "type": "openMarkdownLink", "href": url, "external": false },
        "menu": [{
            "label": "Open in Default Browser",
            "iconPath": "titlebar/external-link.svg",
            "command": { "type": "openMarkdownLink", "href": url, "external": true },
        }],
    })
}

/// A note's words for the user, and those for agents only (`detailsBody`, the ⋯ menu's For agents).
///
/// CDXC:Inbox 2026-12-26 DECISION:
/// User, of a card whose day-by-day answer was folded under Details: "in this card here … the
/// details are pretty useful and they should have been not under details which is hidden, they
/// should have been directly in the card when I open it", while mostly "I just see some technical
/// jargon and like IDs". On the options page they picked: no Details button, links and numbers in
/// the three dots under For agents, and all of a long text on the card, which scrolls. Only what
/// gxserver writes on a finished work item (kind `done`: links, work number, where it landed, the
/// agent's `--note`) is for agents; `details` of any other kind was written for the user.
/// Supersedes the 2026-12-10 "everything else inside collapsed Details" (Q1089).
/// SEE-ALSO: server/src/session_needs_you/api.rs (joins them when an agent sends both),
/// server/src/coordinators/done_guard.rs.
fn words_of<'a>(
    kind: &str,
    detail: &'a str,
    details: &'a str,
) -> (std::borrow::Cow<'a, str>, &'a str) {
    if kind == "done" || details.trim().is_empty() {
        return (detail.into(), details);
    }
    if detail.trim().is_empty() {
        return (details.into(), "");
    }
    (format!("{detail}\n\n{details}").into(), "")
}

/// A to-do style status that was seen or answered, as a Recent row with its read-only view.
fn seen_row(note: &Value, answer: &str, at: i64, now_ms: i64) -> Value {
    let (id, title, kind) = (text(note, "id"), text(note, "title"), text(note, "kind"));
    let (detail, for_agents) = words_of(kind, text(note, "detail"), text(note, "details"));
    json!({
        "key": format!("answered:{}", note_key(id)),
        "kind": "answered",
        "askKind": "todo",
        // Its read-only view says "Seen 5m ago" where an answer's says "Answered".
        "settledWord": match (answer.is_empty(), kind) {
            (true, "suggestion") => "Discarded",
            (true, _) => "Seen",
            _ => "Answered",
        },
        "title": title,
        "titleRuns": crate::questions::form_links::word_runs(title),
        "outcome": answer,
        "age": crate::transcript::message_time::age_label(now_ms, at),
        "at": at,
        "body": crate::transcript::native_markdown::ask_markdown(&detail),
        "availability": text(note, "availability"),
        "detailsBody": crate::transcript::native_markdown::ask_markdown(for_agents),
        "statusAction": action_of(note),
        "readOnly": super::recent_answers::read_only(&[], "", ""),
        "showInChat": Value::Null,
        // Back under Statuses, unseen (`mark_note_seen`).
        "markUnread": { "type": "markInboxUnread", "statusId": id },
    })
}

/// A note's footer link (`statusAction`), or `null`.
fn action_of(note: &Value) -> Value {
    note.get("action")
        .and_then(Value::as_object)
        .and_then(|action| {
            let label = action.get("label").and_then(Value::as_str)?.trim();
            let url = action.get("url").and_then(Value::as_str)?.trim();
            (!label.is_empty() && !url.is_empty()).then(|| status_action(label, url))
        })
        .unwrap_or(Value::Null)
}

/// The card of the status `matches` picks, however long ago it was seen, for the chip of a
/// message that answered it (`reply_cards.rs`): its read-only view, or just the key of its open
/// card while it is unseen. `None` once the session no longer holds it.
pub(super) fn reply_card(
    state: &ChatState,
    now_ms: i64,
    matches: impl Fn(&Value) -> bool,
) -> Option<Value> {
    // The newest first: a suggestion is found by its title, which can come back.
    let note = notes(state).into_iter().rev().find(|note| matches(note))?;
    Some(match super::work_cards::at_ms(text(&note, "seenAt")) {
        Some(at) => seen_row(&note, text(&note, "answer"), at, now_ms),
        None => json!({ "key": note_key(text(&note, "id")), "title": text(&note, "title") }),
    })
}

/// The to-do style statuses: the unread ones as Statuses rows, in a to-do's shape (its row and
/// floating card: title, Markdown details, Seen in place of Done, and its Reply), and the ones seen
/// within Recent's day as Recent rows with their read-only view.
pub fn note_rows(
    state: &ChatState,
    context: &ChatContext,
) -> (Vec<(i64, Value)>, Vec<(i64, Value)>) {
    let now_ms = context.now_millis();
    let mut unread = Vec::new();
    let mut seen = Vec::new();
    for note in notes(state) {
        let id = text(&note, "id");
        // A queued one is in the queue at the chat box until it was sent (`suggestion_queue`).
        if id.is_empty() || super::suggestion_queue::is_waiting(state, &note) {
            continue;
        }
        let sent_at = super::work_cards::at_ms(text(&note, "sentAt")).unwrap_or(now_ms);
        let title = text(&note, "title");
        let raw_kind = text(&note, "kind");
        let (detail, for_agents) =
            words_of(raw_kind, text(&note, "detail"), text(&note, "details"));
        let availability = text(&note, "availability");
        // A suggestion others joined draws them on their own (`reports`), under its own words;
        // `wholeBody` has everything in one text, for whoever shows only that.
        let whole = crate::transcript::native_markdown::ask_markdown(&detail);
        let body = match note["words"].as_str() {
            Some(words) => crate::transcript::native_markdown::ask_markdown(words),
            None => whole.clone(),
        };
        let details_body = crate::transcript::native_markdown::ask_markdown(for_agents);
        let status_action = action_of(&note);
        let key = note_key(id);
        let id_lower = id.to_ascii_lowercase();
        let sent_at_raw = text(&note, "sentAt");
        let reopening = state
            .extras
            .panels
            .status_note_reopening
            .contains(&id_lower);
        let marked_here = if reopening {
            None
        } else {
            state.extras.panels.board_answer_for(&key, sent_at_raw)
        };
        let seen_here = marked_here.is_some();
        let seen_at = if reopening {
            None
        } else {
            super::work_cards::at_ms(text(&note, "seenAt"))
        };
        if seen_at.is_some() || seen_here {
            let at = seen_at.unwrap_or(now_ms);
            if now_ms - at > super::inbox_search::kept_ms(state) {
                continue;
            }
            // A suggestion the user queued or replied to says so in Recent ("Sent", "Replied:
            // words"); a plain Seen says Seen, a Dismiss says Dismissed.
            let answer = Some(text(&note, "answer"))
                .filter(|answer| !answer.is_empty())
                .or(marked_here.filter(|mark| *mark != "Seen"))
                .unwrap_or_default();
            seen.push((at, seen_row(&note, answer, at, now_ms)));
            continue;
        }
        let seen_command = json!({
            "type": "markAllInboxRead",
            "pageIds": [],
            "todoTags": [],
            "statusIds": [id],
        });
        let note_kind = kind_of_note(&note);
        // A suggestion's word and mark stand in front of its title, which then goes without them.
        // One without a type has only the bulb.
        let suggestion_type = suggestion_types::parse(text(&note, "suggestionType"));
        let stored_title = title;
        let title = if note_kind == "suggestion" {
            suggestion_types::plain_title(title, text(&note, "suggestionType"))
        } else {
            title
        };
        let seen_label = if note_kind == "suggestion" {
            suggestion_types::DISMISS
        } else {
            "Seen"
        };
        // gxserver offers Queue it and Reply on an unseen suggestion (`answerable`); an older one
        // does not, and its card keeps Seen.
        let answerable = takes(state, &note, "answerable");
        let suggestion = if answerable {
            suggestion_actions(state, &note, &key, title, &seen_command)
        } else {
            Value::Null
        };
        // Every other status takes the to-do's Reply beside its Seen, when gxserver says it takes
        // one (`replyable`); a suggestion's Reply is in its own foot, so it is never shown twice.
        let reply = if suggestion.is_null() && takes(state, &note, "replyable") {
            reply_of(id, &key, title)
        } else {
            Value::Null
        };
        // A `Done:` status names the work item it reports: Copy reference points at it, as a
        // to-do's does (`work_item_link`). Any other points at this chat, which knows its words.
        let link =
            crate::transcript::item_references::work_item_link(stored_title, text(&note, "item"))
                .unwrap_or_default();
        let reference = if link.is_empty() {
            chat_link(state, stored_title)
        } else {
            link.clone()
        };
        let mut row = json!({
            "key": key,
            "kind": "status",
            "status": "status",
            // A to-do style status: no page; a click opens its floating card.
            "note": true,
            "noteKind": note_kind,
            "statusId": id,
            "title": title,
            "titleRuns": crate::questions::form_links::word_runs(title),
            "body": body,
            "wholeBody": if whole == body { Value::Null } else { json!(whole) },
            "availability": availability,
            "detailsBody": details_body,
            "statusAction": status_action,
            "hasDetail": !detail.trim().is_empty() || !availability.is_empty() || !for_agents.trim().is_empty(),
            "detail": [],
            // A suggestion's row draws its word and title only; its card says who sent it (`foundBy`).
            "thread": text(&note, "thread"),
            "suggestionType": suggestion_type.map(|kind| json!({
                "id": kind.id,
                "word": kind.word,
                "icon": kind.icon,
            })),
            "foundBy": if note_kind == "suggestion" { found_by(&note) } else { String::new() },
            "reports": super::suggestion_reports::of(&note, context),
            "count": super::suggestion_reports::count_label(&note),
            // When something joined it that brought it back to the top (`row_snooze::id_of`).
            "raisedAt": text(&note, "raisedAt"),
            "sent": sent_label(sent_at, context),
            "sentTitle": crate::transcript::message_time::message_time(Some(sent_at), context)["title"].clone(),
            // CDXC:Coordinators 2026-12-21 DECISION: Finished shows the same elapsed
            // time as Pings (Q2169). Page rows already carry it. Keep sent for Catch up.
            "age": if note_kind == "suggestion" {
                sent_label(sent_at, context)
            } else {
                crate::transcript::message_time::age_label(now_ms, sent_at)
            },
            "at": sent_at,
            "unread": true,
            "needs": false,
            "seen": seen_command,
            "seenLabel": seen_label,
            // Its card's one button, where a to-do's Done stands. A suggestion's card draws its own
            // three (`suggestion`) in place of it; an older renderer keeps this one.
            "buttons": [{ "label": seen_label, "command": seen_command }],
            "dismissWhy": if answerable {
                super::suggestion_reports::dismiss_why(state, id, &key, title)
            } else {
                Value::Null
            },
            "suggestion": suggestion,
            "reply": reply,
            "showInChat": Value::Null,
            "mention": link,
            "reference": reference,
        });
        super::inbox_review::mark(state, &mut row, Some(&note));
        if note_kind == "suggestion" {
            super::suggestion_rating::mark(state, &mut row, &note);
        }
        unread.push((sent_at, row));
    }
    (unread, seen)
}

/// A link to this chat named by a status's title, empty until the session list names the chat.
fn chat_link(state: &ChatState, title: &str) -> String {
    let own = format!(
        ":{}:{}",
        state.identity.project_id, state.identity.session_id
    );
    state
        .transcript_view
        .session_directory
        .iter()
        .find(|entry| entry.global_ref.ends_with(&own))
        .map(|entry| crate::transcript::item_references::session_link(title, &entry.global_ref))
        .unwrap_or_default()
}

/// "Came up 3 times · Fix the sidebar": how many threads sent a suggestion, and the last of them.
fn found_by(note: &Value) -> String {
    // Its card lists each of them with its words (`suggestion_reports`).
    if note["reports"].is_object() {
        return String::new();
    }
    let times = note["times"].as_u64().unwrap_or(1);
    let thread = text(note, "thread");
    [
        (times > 1).then(|| format!("Came up {times} times")),
        (!thread.is_empty()).then(|| thread.to_string()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ")
}

/// A suggestion card's foot: Dismiss at the left (its Seen: the card goes and the same
/// suggestion is not sent again) and Tomorrow (`row_snooze::later`, added once the row is known to be
/// listed: away until tomorrow), Add to Chat, Reply and Handle it at the right. Add to Chat is its
/// `reply`: it puts `pill` in the chat box (the user's decision is at `ADD_TO_CHAT` in gx-protocol
/// suggestion_types.rs). A client from before it opens the floating reply box, which sends its words
/// through `send` as `text`.
///
/// CDXC:Coordinators 2026-12-08 DECISION:
/// User, of the first build's text field in the card: "this way of replying is different than the
/// usual way i have on todo ping modals here in ghostex ... pls use the floating reply we use
/// everywhere not this new one!!". Supersedes the 2026-12-07 box inside the card.
fn suggestion_actions(
    state: &ChatState,
    note: &Value,
    key: &str,
    title: &str,
    seen_command: &Value,
) -> Value {
    let id = text(note, "id");
    let answer = |answer: &str| json!({ "type": "inboxStatuses", "op": "answer", "id": id, "answer": answer });
    json!({
        "notNow": { "label": suggestion_types::DISMISS, "command": seen_command },
        "reply": {
            "key": key,
            "tag": "",
            "name": title,
            "send": answer("reply"),
            // Add to Chat: straight into the chat box, with no form (desktop row_reply.rs).
            "label": suggestion_types::ADD_TO_CHAT,
            "toChat": true,
            "pill": crate::questions::answer_pills::pill(title, id, false),
        },
        "doIt": {
            "label": super::suggestion_queue::do_it_label(state),
            "command": answer("do"),
            // It waits with the others, so the card shows the next one.
            "queues": super::suggestion_queue::queues(state),
        },
        // The same, but its row waits paused (`suggestion_queue::pause`).
        "pause": super::suggestion_queue::pause(state, id),
        // Queue it with the user's words, beside it (`suggestion_queue::comment`).
        "comment": super::suggestion_queue::comment(state, note, key, title),
    })
}

/// A status's Reply: every ping's floating reply box (desktop reply_popover.rs, the phone's
/// QuestionReply sheet) on the session's one Reply draft; its `send` takes the words as `text` to
/// gxserver, which sends them to the coordinator with the card named
/// (server/src/session_needs_you/suggestion_answers.rs, CDXC:Coordinators 2026-12-08).
fn reply_of(id: &str, key: &str, title: &str) -> Value {
    json!({
        "key": key,
        "tag": "",
        "name": super::work_cards::reply_name(title),
        "title": super::work_cards::reply_title(title),
        "send": { "type": "inboxStatuses", "op": "answer", "id": id, "answer": "reply" },
    })
}

/// A suggestion's Queue it (`answer: "do"`, with the user's comment as its `text`) or Reply (`answer: "reply"` with its `text`): the card goes
/// at once, as a Seen does, and gxserver queues it or sends the agent the words
/// (`/api/coordinatorBoard {op: "do" | "reply", item: "S3", text}`, server/src/session_needs_you/
/// suggestion_answers.rs), retrying on its own; a refusal comes back as a toast.
pub(super) fn answer_suggestion(
    state: &mut ChatState,
    context: &ChatContext,
    params: &serde_json::Map<String, Value>,
    request_id: u64,
) -> Option<crate::effect::Effect> {
    let field = |key: &str| {
        params
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    let (id, answer, words) = (field("id"), field("answer"), field("text"));
    let op = match answer.as_str() {
        "do" => "do",
        "reply" if !words.is_empty() => "reply",
        // Dismiss, with why when it says so: nothing goes to the agent now, the next one reads it.
        "dismiss" => "seen",
        _ => return None,
    };
    let note = notes(state).into_iter().find(|note| {
        text(note, "id").eq_ignore_ascii_case(&id)
            && (takes(state, note, "answerable")
                || (op == "reply" && takes(state, note, "replyable")))
    })?;
    let key = note_key(&id);
    let sent_at = text(&note, "sentAt").to_string();
    // Double-click / double-hotkey dedupe: ignore if this suggestion version was already answered.
    if state
        .extras
        .panels
        .board_answer_for(&key, &sent_at)
        .is_some()
    {
        return None;
    }
    let mark = match op {
        "do" => super::suggestion_queue::said(state).to_string(),
        "seen" => "Seen".to_string(),
        _ => format!("Replied: {words}"),
    };
    let previous_answer = state.extras.panels.board_answers.get(&key).cloned();
    let previous_version = state.extras.panels.board_answer_versions.get(&key).cloned();
    state
        .extras
        .panels
        .status_note_reopening
        .remove(&id.to_ascii_lowercase());
    state.extras.panels.board_answers.insert(key.clone(), mark);
    if sent_at.is_empty() {
        state.extras.panels.board_answer_versions.remove(&key);
    } else {
        state
            .extras
            .panels
            .board_answer_versions
            .insert(key.clone(), sent_at);
    }
    let bubble = (op == "reply")
        .then(|| {
            let message = reply_message(&note, &id, &words);
            crate::session::sends::begin_card_reply(state, context, &message)
        })
        .flatten();
    state.core.request_publish();
    let mut call = json!({
        "projectId": state.identity.project_id,
        "sessionId": state.identity.session_id,
        "op": op,
        "item": id,
        "text": words,
    });
    if let Some(undo_ms) = params.get("undoMs").filter(|_| op == "do") {
        call["undoMs"] = undo_ms.clone();
    }
    if op == "do" && params.get("paused") == Some(&Value::Bool(true)) {
        call["paused"] = json!(true);
    }
    let params = call;
    let id_lower = id.to_ascii_lowercase();
    let waits = note_call_runs(state, &id_lower, op == "do", None);
    if op == "do" {
        state.extras.panels.placed_suggestions.remove(&id_lower);
    }
    if waits {
        (state.extras.panels.status_note_calls).push((id_lower, request_id, params.clone()));
    }
    // Kept so that a call gxserver never answered goes again as it was.
    let calls = &mut state.extras.panels.board_answer_calls;
    calls.insert(request_id, params.clone());
    state.extras.panels.board_change_requests.insert(
        request_id,
        crate::state::PendingBoardChange::AnswerSuggestion {
            key,
            previous_answer,
            previous_version,
            bubble,
            // A comment goes back in the box it was written in.
            reply_text: (op != "do" || !words.is_empty()).then(|| words.clone()),
            queued: op == "do",
        },
    );
    (!waits).then(|| note_call(request_id, params))
}

/// What a Reply on `note` sends (server/src/session_needs_you/suggestion_answers.rs `answer`).
fn reply_message(note: &Value, id: &str, words: &str) -> String {
    let (kind, thread) = (text(note, "suggestionType"), text(note, "thread"));
    let title = suggestion_types::plain_title(text(note, "title"), kind);
    if kind_of_note(note) == "suggestion" {
        return card_words::suggestion(title, kind, thread, words);
    }
    let id = id.to_ascii_uppercase();
    card_words::status(title, &id, text(note, "item"), thread, words)
}

/// An opened or read status as a Recent row, as an answered page's row reads
/// (`work_cards::dock_with`). `unread` says whether Mark as unread can bring it back: a page read
/// only through its own Mark as read (answered on gxserver) cannot.
fn recent_row(at: i64, row: &Value, now_ms: i64, unread: bool) -> Value {
    let mark_unread = if unread {
        json!({ "type": "markInboxUnread", "pageId": text(row, "pageId") })
    } else {
        Value::Null
    };
    json!({
        "markUnread": mark_unread,
        "key": format!("answered:status:{}", text(row, "pageId")),
        "kind": "answered",
        "askKind": "page",
        "title": row["title"],
        "outcome": "",
        "age": crate::transcript::message_time::age_label(now_ms, at),
        "at": at,
        "open": row["open"],
        "showInChat": row["showInChat"],
    })
}

/// The statuses marked read (Read, Catch up, Mark all read, or the page's own Mark as read) within
/// Recent's day, as Recent rows: the session's resource index keeps every page with its title, the
/// time it was sent and whether it was seen, after its row leaves the Inbox. `shown` holds the
/// Recent keys already listed (an opened status still waiting), which are skipped.
///
/// CDXC:Coordinators 2026-12-06 DECISION:
/// The user (through the coordinator, after the first build): statuses read through Read, Catch up
/// or Mark all read also go to Recent, "so they can be found again", as opened ones do.
/// CDXC:Coordinators 2026-12-09 DECISION (W172):
/// Order and retain read/seen/opened status pages in Recent by when the user actually handled them
/// (`later::page_settled_at`, falling back to publish time `at_ms` for older records), never by
/// publish time alone (which buried a freshly-seen page below newer items past `RECENT_SHOWN = 5`
/// or dropped pages published >24h ago). Skip withdrawn/retired pages so superseded republishes do
/// not consume Recent slots, and include loaded transcript `seen_only` pages not yet in
/// `resource_index` so every place a page is marked Seen shows once under Recent.
pub fn read_rows(
    state: &ChatState,
    context: &ChatContext,
    shown: &[(i64, Value)],
) -> Vec<(i64, Value)> {
    let now_ms = context.now_millis();
    let removed: std::collections::BTreeSet<String> = crate::questions::later::removed_ids(state)
        .into_iter()
        .map(|id| id.to_ascii_lowercase())
        .collect();
    let retired: std::collections::BTreeSet<String> = state
        .session
        .retired_page_ids
        .iter()
        .map(|id| id.to_ascii_lowercase())
        .collect();
    let show_in_chat_for = |id: &str| -> Value {
        state
            .transcript_view
            .askers
            .iter()
            .find(|asker| asker.id.eq_ignore_ascii_case(id) && !asker.message_id.is_empty())
            .map(|asker| {
                json!({
                    "type": "showInChat",
                    "messageId": asker.message_id,
                    "target": asker.id,
                })
            })
            .unwrap_or(Value::Null)
    };
    let mut out: Vec<(i64, Value)> = Vec::new();
    for entry in state.session.resource_index.view().records().iter() {
        let lower_id = entry.id.to_ascii_lowercase();
        if entry.status == "withdrawn" || retired.contains(&lower_id) {
            continue;
        }
        let seen_only = entry.seen_only();
        let read = removed.contains(&lower_id) || entry.status == "answered";
        let Some(at) =
            crate::questions::later::page_settled_at(state, &entry.id, now_ms).or(entry.at_ms)
        else {
            continue;
        };
        if !seen_only || !read || now_ms - at > super::recent_answers::RECENT_KEPT_MS {
            continue;
        }
        let key = format!("answered:status:{}", entry.id);
        if shown
            .iter()
            .chain(out.iter())
            .any(|(_, row)| text(row, "key").eq_ignore_ascii_case(&key))
        {
            continue;
        }
        let open = match crate::questions::open_questions::page_url(state, &entry.id)
            .or_else(|| entry.url.clone())
        {
            Some(url) => json!({
                "type": "openResource",
                "id": entry.id,
                "page": { "url": url, "title": entry.title, "pageId": entry.id },
            }),
            None => json!({ "type": "openResource", "id": entry.id }),
        };
        let row = json!({
            "pageId": entry.id,
            "title": entry.title,
            "open": open,
            "showInChat": show_in_chat_for(&entry.id),
        });
        let restorable =
            removed.contains(&lower_id) || crate::questions::later::page_opened(state, &entry.id);
        out.push((at, recent_row(at, &row, now_ms, restorable)));
    }
    for asker in state.transcript_view.askers.iter() {
        if !matches!(
            asker.kind,
            crate::transcript::open_questions::AskerKind::Page
        ) || !asker.seen_only
            || asker.obsolete
        {
            continue;
        }
        let lower_id = asker.id.to_ascii_lowercase();
        if lower_id.is_empty() || retired.contains(&lower_id) {
            continue;
        }
        let read = removed.contains(&lower_id) || asker.answered;
        if !read {
            continue;
        }
        let Some(at) =
            crate::questions::later::page_settled_at(state, &asker.id, now_ms).or(asker.at)
        else {
            continue;
        };
        if now_ms - at > super::recent_answers::RECENT_KEPT_MS {
            continue;
        }
        let key = format!("answered:status:{}", asker.id);
        if shown
            .iter()
            .chain(out.iter())
            .any(|(_, row)| text(row, "key").eq_ignore_ascii_case(&key))
        {
            continue;
        }
        let title = if asker.title.is_empty() {
            "Live page"
        } else {
            asker.title.as_str()
        };
        let open = match crate::questions::open_questions::page_url(state, &asker.id) {
            Some(url) => json!({
                "type": "openResource",
                "id": asker.id,
                "page": { "url": url, "title": title, "pageId": asker.id },
            }),
            None => json!({ "type": "openResource", "id": asker.id }),
        };
        let show = if asker.message_id.is_empty() {
            Value::Null
        } else {
            json!({ "type": "showInChat", "messageId": asker.message_id, "target": asker.id })
        };
        let row = json!({
            "pageId": asker.id,
            "title": title,
            "open": open,
            "showInChat": show,
        });
        let restorable =
            removed.contains(&lower_id) || crate::questions::later::page_opened(state, &asker.id);
        out.push((at, recent_row(at, &row, now_ms, restorable)));
    }
    out
}

/// Extracts the lowercase Live page id from a `/visual/<id>` URL, if any.
fn visual_page_id_from_url(url: &str) -> Option<String> {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let mut segments = path.split('/').filter(|seg| !seg.is_empty());
    while let Some(seg) = segments.next() {
        if seg == "visual" {
            let id = segments.next()?.trim();
            if !id.is_empty() {
                return Some(id.to_ascii_lowercase());
            }
        }
    }
    None
}

/// Lowercase `/visual/<id>` page id referenced by a status note row's primary footer action link.
fn note_action_page_id(row: &Value) -> Option<String> {
    let url = row
        .get("statusAction")
        .and_then(|action| action.get("url"))
        .and_then(Value::as_str)?;
    visual_page_id_from_url(url)
}

/// Demotes a superseded/duplicate unread Done status note row into a read-only Recent row so the
/// user can still read it without seeing a second unread Finished card.
fn settled_note_recent_row(at: i64, row: &Value, now_ms: i64) -> Value {
    let key = text(row, "key");
    let status_id = text(row, "statusId");
    json!({
        "key": format!("answered:{key}"),
        "kind": "answered",
        "askKind": "todo",
        "settledWord": "Seen",
        "title": row["title"],
        "titleRuns": row["titleRuns"],
        "outcome": "",
        "age": crate::transcript::message_time::age_label(now_ms, at),
        "at": at,
        "body": row["body"],
        "availability": row["availability"],
        "detailsBody": row["detailsBody"],
        "statusAction": row["statusAction"],
        "readOnly": super::recent_answers::read_only(&[], "", ""),
        "showInChat": Value::Null,
        "markUnread": if status_id.is_empty() {
            Value::Null
        } else {
            json!({ "type": "markInboxUnread", "statusId": status_id })
        },
    })
}

/// Takes the statuses out of the dock's rows: what is left (the asks), the unread statuses as the
/// section's rows (newest first), and the opened ones as Recent rows within Recent's day.
///
/// CDXC:Coordinators 2026-12-12 DECISION (Q1114 `chat-core-dedup`):
/// Shared across desktop, web, and phone: never show an unread Finished `Done:` note row whose
/// primary Live page is already sitting unread in Pings or Finished, or whose Live page was
/// answered/opened/dismissed/retired after the note was sent (within a 60s skew grace). Those
/// duplicates stay out of unread Finished (and recently settled ones fold into Recent) so a Live
/// page already in Inbox never produces a second unread card.
#[allow(clippy::type_complexity)]
pub fn split(
    state: &ChatState,
    context: &ChatContext,
    rows: Vec<(bool, i64, Value)>,
) -> (
    Vec<(bool, i64, Value)>,
    Vec<(i64, Value)>,
    Vec<(i64, Value)>,
) {
    let now_ms = context.now_millis();
    let mut asks = Vec::new();
    let mut unread = Vec::new();
    let mut opened = Vec::new();
    let mut active_page_ids = std::collections::BTreeSet::new();
    let mut settled_page_at: std::collections::BTreeMap<String, Option<i64>> =
        std::collections::BTreeMap::new();
    let mut record_settled = |id: &str, at: Option<i64>| {
        let lower = id.trim().to_ascii_lowercase();
        if lower.is_empty() {
            return;
        }
        settled_page_at
            .entry(lower)
            .and_modify(|existing| {
                if let (Some(prev), Some(next)) = (*existing, at) {
                    if next > prev {
                        *existing = Some(next);
                    }
                } else if existing.is_none() {
                    *existing = at;
                }
            })
            .or_insert(at);
    };
    for (sinks, at, row) in rows {
        let row_page_id = text(&row, "pageId").trim().to_ascii_lowercase();
        if !is_status(&row) {
            if !row_page_id.is_empty() {
                active_page_ids.insert(row_page_id);
            }
            asks.push((sinks, at, row));
        } else if row["opened"] == true
            && !super::inbox_review::keeps_opened_page(state, text(&row, "pageId"))
        {
            let seen_at =
                crate::questions::later::page_settled_at(state, text(&row, "pageId"), now_ms)
                    .unwrap_or(at);
            if !row_page_id.is_empty() {
                record_settled(&row_page_id, Some(seen_at));
            }
            if now_ms - seen_at <= super::recent_answers::RECENT_KEPT_MS {
                opened.push((seen_at, recent_row(seen_at, &row, now_ms, true)));
            }
        } else {
            if !row_page_id.is_empty() {
                active_page_ids.insert(row_page_id);
            }
            unread.push((at, status_row(state, context, at, row)));
        }
    }
    // A page put off For later has no row here; its agent's Done note does not come up in its place.
    active_page_ids.extend(
        crate::questions::later::later_ids_at(state, now_ms)
            .into_iter()
            .map(|id| id.to_ascii_lowercase()),
    );
    for id in crate::questions::later::removed_ids(state) {
        let at = crate::questions::later::page_settled_at(state, &id, now_ms);
        record_settled(&id, at);
    }
    for id in &state.session.retired_page_ids {
        record_settled(id, None);
    }
    for entry in state.session.resource_index.view().records().iter() {
        if entry.kind == "page" && matches!(entry.status.as_str(), "answered" | "withdrawn") {
            let at = entry
                .settled_at_ms
                .or_else(|| crate::questions::later::page_settled_at(state, &entry.id, now_ms));
            record_settled(&entry.id, at);
        }
    }
    for asker in &state.transcript_view.askers {
        if matches!(
            asker.kind,
            crate::transcript::open_questions::AskerKind::Page
        ) && (asker.answered || asker.obsolete)
        {
            let at = crate::questions::later::page_settled_at(state, &asker.id, now_ms);
            record_settled(&asker.id, at);
        }
    }
    const SETTLE_SKEW_GRACE_MS: i64 = 60_000;
    let (notes_unread, notes_seen) = note_rows(state, context);
    for (at, row) in notes_unread {
        if kind_of(&row) != "suggestions" {
            if let Some(page_id) = note_action_page_id(&row) {
                if active_page_ids.contains(&page_id) {
                    continue;
                }
                if let Some(settled_at) = settled_page_at.get(&page_id) {
                    let supersedes = settled_at.is_none_or(|s| s + SETTLE_SKEW_GRACE_MS >= at);
                    if supersedes {
                        let recent_at = settled_at.unwrap_or(at);
                        if now_ms - recent_at <= super::recent_answers::RECENT_KEPT_MS {
                            opened.push((
                                recent_at,
                                settled_note_recent_row(recent_at, &row, now_ms),
                            ));
                        }
                        continue;
                    }
                }
            }
        }
        unread.push((at, row));
    }
    for (_, row) in unread.iter_mut() {
        row["section"] = json!(kind_of(row));
    }
    opened.extend(notes_seen);
    // What waits for a yes to merge comes first (row_asks.rs, CDXC:Inbox 2026-12-28).
    // Requested `--page` status pages stay ahead of unrequested proof/done rows before "N more",
    // ordered newest first within each group (W151 Q1059). Suggestions stand by their rating.
    unread.sort_by(|left, right| {
        let place = |row: &Value| (row["asksMerge"] == true, row["requested"] == true);
        place(&right.1)
            .cmp(&place(&left.1))
            .then_with(|| {
                let rank = |row: &Value| super::suggestion_rating::rank(row);
                rank(&left.1).cmp(&rank(&right.1))
            })
            .then_with(|| right.0.cmp(&left.0))
    });
    (asks, unread, opened)
}

/// The Statuses section: `{label, count, countLabel, folded, toggle, rows, shown, more,
/// markAllRead}`, `Null` with no unread status. The section draws the first `shown` of `rows`
/// ([`SHOWN`], or all after "N more"); `more` is `null` when they all fit.
pub fn section(state: &ChatState, statuses: &[Value]) -> Value {
    if statuses.is_empty() {
        return Value::Null;
    }
    let panel = &state.extras.panels.inbox_statuses;
    let count = statuses.len();
    let hidden = count.saturating_sub(SHOWN);
    let all = panel.all && hidden > 0;
    // What is for review is cleared only by its own button.
    let page_ids: Vec<&str> = statuses
        .iter()
        .filter(|row| !super::inbox_review::is_review(row))
        .map(|row| text(row, "pageId"))
        .filter(|id| !id.is_empty())
        .collect();
    let status_ids: Vec<&str> = statuses
        .iter()
        .filter(|row| !super::inbox_review::is_review(row))
        .map(|row| text(row, "statusId"))
        .filter(|id| !id.is_empty())
        .collect();
    json!({
        "label": "Statuses",
        "count": count,
        // What a screen reader says for the section's header, and the header count's tooltip.
        "countLabel": if count == 1 { "1 status".to_string() } else { format!("{count} statuses") },
        "folded": panel.folded,
        "toggle": { "type": "inboxStatuses", "op": if panel.folded { "unfold" } else { "fold" } },
        // Every unread status, newest first; the section shows the first `shown` (Catch up goes
        // through them all).
        "rows": statuses,
        "shown": if all { count } else { SHOWN.min(count) },
        "more": if hidden == 0 {
            Value::Null
        } else {
            json!({
                "label": if all { "Show fewer".to_string() } else { format!("{hidden} more") },
                "expanded": all,
                "command": { "type": "inboxStatuses", "op": if all { "fewer" } else { "all" } },
            })
        },
        "markAllRead": {
            "label": "Mark all read",
            "command": { "type": "markAllInboxRead", "pageIds": page_ids, "todoTags": [], "statusIds": status_ids, "undo": true },
        },
        // The same rows split by kind ([`KINDS`]), each its own section; a renderer that reads
        // them draws these in place of the one above.
        "sections": kind_sections(state, statuses),
    })
}

/// One section per kind that has unread rows ([`KINDS`]), each shaped like [`section`]'s value
/// with its `id`: its own count, fold, "N more" and Mark all read.
fn kind_sections(state: &ChatState, statuses: &[Value]) -> Vec<Value> {
    let panel = &state.extras.panels.inbox_statuses;
    KINDS
        .iter()
        .filter_map(|(id, label)| {
            let rows: Vec<Value> = statuses
                .iter()
                .filter(|row| kind_of(row) == *id)
                .cloned()
                .collect();
            if rows.is_empty() {
                return None;
            }
            let fold = panel.fold_of(id);
            let count = rows.len();
            // Everything to review shows: one behind "N more" is one the user misses.
            let is_review = *id == super::inbox_review::REVIEW.0;
            let shown = if is_review { count } else { SHOWN };
            let hidden = count.saturating_sub(shown);
            let all = fold.all && hidden > 0;
            let page_ids: Vec<&str> = rows
                .iter()
                .map(|row| text(row, "pageId"))
                .filter(|id| !id.is_empty())
                .collect();
            let status_ids: Vec<&str> = rows
                .iter()
                .map(|row| text(row, "statusId"))
                .filter(|id| !id.is_empty())
                .collect();
            let noun = match *id {
                "suggestions" => ("suggestion", "suggestions"),
                "review" => ("to review", "to review"),
                _ => ("finished item", "finished items"),
            };
            Some(json!({
                "id": id,
                "label": label,
                "count": count,
                "countLabel": if count == 1 { format!("1 {}", noun.0) } else { format!("{count} {}", noun.1) },
                "folded": fold.folded,
                "toggle": section_toggle(id, fold.folded),
                "rows": rows,
                "shown": if all { count } else { shown.min(count) },
                "more": if hidden == 0 {
                    Value::Null
                } else {
                    json!({
                        "label": if all { "Show fewer".to_string() } else { format!("{hidden} more") },
                        "expanded": all,
                        "command": { "type": "inboxStatuses", "op": if all { "fewer" } else { "all" }, "section": id },
                    })
                },
                // Its header's clock and the first row of its ⋯ (`inbox_snooze_all`).
                "snoozeAll": if is_review {
                    super::inbox_snooze_all::action(id, &rows)
                } else {
                    Value::Null
                },
                // Above Dismiss all in the ⋯ of Suggestions.
                "queueAll": super::suggestion_queue::queue_all_action(&rows),
                // What its header does with the whole section, and only with it (inbox_review.rs);
                // a section only lists unread statuses, so it always has one. Finished shows it as
                // two check marks, the others in a ⋯ (CDXC:Inbox 2026-12-26 on `clear_button` in
                // apps/desktop/src/app/native_inbox/parts.rs).
                "markAllRead": if is_review {
                    super::inbox_review::mark_all_seen(&rows)
                } else {
                    json!({
                        "label": if *id == FINISHED.0 { "Clear all" } else { ghostex_gx_protocol::suggestion_types::DISMISS_ALL },
                        "hint": if *id == FINISHED.0 { super::inbox_hints::FINISHED_CLEAR } else { super::inbox_hints::SUGGESTIONS_DISMISS },
                        "command": { "type": "markAllInboxRead", "pageIds": page_ids, "todoTags": [], "statusIds": status_ids, "undo": true },
                    })
                },
            }))
        })
        .collect()
}

/// A kind's section's header command.
pub fn section_toggle(id: &str, folded: bool) -> Value {
    json!({ "type": "inboxStatuses", "op": if folded { "unfold" } else { "fold" }, "section": id })
}

/// `inboxStatuses {op}`: fold or unfold the section, show every status or the first few, or answer
/// a suggestion (`op: "answer"`, [`answer_suggestion`]), or take something out of its card
/// (`suggestion_reports`).
pub fn handle(
    state: &mut ChatState,
    context: &ChatContext,
    params: &serde_json::Map<String, Value>,
    next_request_id: &mut impl FnMut() -> u64,
) -> Vec<crate::effect::Effect> {
    let op = params.get("op").and_then(Value::as_str).unwrap_or_default();
    if op == "answer" {
        return answer_suggestion(state, context, params, next_request_id())
            .into_iter()
            .collect();
    }
    if op == "rate" {
        return super::suggestion_rating::handle(state, params, next_request_id())
            .into_iter()
            .collect();
    }
    if matches!(op, "apart" | "together") {
        return super::suggestion_reports::handle(state, params, next_request_id())
            .into_iter()
            .collect();
    }
    let section = params
        .get("section")
        .and_then(Value::as_str)
        .filter(|id| KINDS.iter().any(|(kind, _)| kind == id));
    let panel = &mut state.extras.panels.inbox_statuses;
    if let Some(id) = section {
        let fold = panel.sections.entry(id.to_string()).or_default();
        match op {
            "fold" => fold.folded = true,
            "unfold" => fold.folded = false,
            "all" => fold.all = true,
            "fewer" => fold.all = false,
            _ => return Vec::new(),
        }
        state.core.request_publish();
        return Vec::new();
    }
    match op {
        "fold" => panel.folded = true,
        "unfold" => panel.folded = false,
        "all" => panel.all = true,
        "fewer" => panel.all = false,
        _ => return Vec::new(),
    }
    state.core.request_publish();
    Vec::new()
}
