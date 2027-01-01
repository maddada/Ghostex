//! What you asked: the line under a Catch up item with the user's own words that led to it, and the
//! thread it came from.
//!
//! CDXC:Coordinators 2026-12-23 DECISION:
//! User, on the Catch up page, picked "What you asked": one line under each item, plus the thread's
//! name. In a coordinator's chat it is the request its line of work was opened for; in any other
//! chat it is the user's last message before the item came. An item neither is known for has no line.

use ghostex_gx_protocol::chat::{ChatBlock, ChatMessage, ChatRole, ChatSource};
use serde_json::{json, Value};

use crate::extras::work_cards::at_ms;
use crate::state::ChatState;
use crate::transcript::reference_words::{
    one_line, pieces_value, reference_pieces, words_of, Piece,
};

use super::text;

/// The most of the words the line and its tooltip carry.
const MAX_CHARS: usize = 600;

/// `{label, text, pieces}`, or `null` when what was asked is not known.
pub(super) fn asked(state: &ChatState, row: &Value) -> Value {
    let words = match crate::extras::work_source::work_of(state) {
        Some(work) => item_of(state, work, row).and_then(|item| request_of(item, row)),
        None => own_message(state, row),
    };
    match words {
        // `pieces` only when a picture is among the words; an older phone draws `text`.
        Some(words) => json!({
            "label": "You asked for this",
            "text": words_of(&words),
            "pieces": pieces_value(&words),
        }),
        None => Value::Null,
    }
}

/// Which of Catch up's items `from` names.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Item {
    Finished,
    Ask,
    /// An ask whose only answer is Done.
    ToDo,
    Suggestion,
}

/// What an item is and the thread it came from: "Finished by Opening hours", "Question from Cake
/// orders", "Approval" when no thread is known. `named` is the thread's title when the caller has it.
pub(super) fn from(state: &ChatState, row: &Value, named: &str, item: Item) -> String {
    let thread = if named.is_empty() {
        thread(state, row)
    } else {
        named.to_string()
    };
    from_thread(row, &thread, item)
}

/// `from` for a card, which names a sender of its own on the next line (`inbox_sender`): only what
/// the item is.
pub(super) fn on_card(state: &ChatState, row: &Value, named: &str, item: Item) -> String {
    if row["sender"]["own"] == false {
        from_thread(row, "", item)
    } else {
        from(state, row, named, item)
    }
}

fn from_thread(row: &Value, thread: &str, item: Item) -> String {
    let (kind, by) = if item == Item::Finished && row["asksMerge"] == true {
        ("Waits for your yes", "from")
    } else if item == Item::Finished {
        ("Finished", "by")
    } else if item == Item::Suggestion {
        (suggestion_kind(row), "from")
    } else if text(row, "kind") == "secret" {
        ("Secret requested", "by")
    } else if text(row, "kind") == "approval" || text(row, "waitKind") == "approval" {
        ("Approval", "from")
    } else if !page_id(row).is_empty() {
        ("Question on a page", "from")
    } else {
        match text(row, "kind") {
            _ if item == Item::ToDo || row["needsYou"] == true => ("To-do", "from"),
            "blocked" | crate::extras::owner_asks::KIND => ("Blocked", "in"),
            "item" => ("Done", "by"),
            "threadWait" => ("Waiting", "in"),
            _ => ("Question", "from"),
        }
    };
    let words = if thread.is_empty() {
        kind.to_string()
    } else {
        format!("{kind} {by} {thread}")
    };
    match text(row, "priorityWord") {
        // "P1 · Risk suggestion from Fix the sidebar"
        rating if item == Item::Suggestion && !rating.is_empty() => {
            format!("{rating} \u{b7} {words}")
        }
        _ => words,
    }
}

/// "Bug suggestion", or "Suggestion" for one without a type.
fn suggestion_kind(row: &Value) -> &'static str {
    match row["suggestionType"]["id"].as_str().unwrap_or_default() {
        "save-time" => "Save time suggestion",
        "bug" => "Bug suggestion",
        "risk" => "Risk suggestion",
        "save-usage" => "Save usage suggestion",
        "clean-up" => "Clean up suggestion",
        "idea" => "Idea",
        _ => "Suggestion",
    }
}

/// The thread that sent the row: a status's own, else the one its line of work runs in.
fn thread(state: &ChatState, row: &Value) -> String {
    let own = text(row, "thread").trim();
    if !own.is_empty() {
        return own.to_string();
    }
    let page = page_id(row);
    if !page.is_empty() {
        let title = page_thread(state, page).map(|thread| thread.0);
        return title.unwrap_or_default();
    }
    let Some(work) = crate::extras::work_source::work_of(state) else {
        return String::new();
    };
    let Some(item) = item_of(state, work, row) else {
        return String::new();
    };
    let tag = row["reply"]["tag"].as_str().unwrap_or_default();
    let asker = item["asks"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|ask| !tag.is_empty() && text(ask, "tag") == tag)
        .map(|ask| text(&ask["fromThread"], "title").trim())
        .filter(|title| !title.is_empty());
    let waits = row["open"]["sessionId"].as_str().unwrap_or_default();
    let threads = || item["threads"].as_array().into_iter().flatten();
    asker
        .or_else(|| {
            threads()
                .find(|thread| !waits.is_empty() && text(thread, "sessionId") == waits)
                .or_else(|| threads().next())
                .map(|thread| text(thread, "title").trim())
        })
        .unwrap_or_default()
        .to_string()
}

fn page_id(row: &Value) -> &str {
    match text(row, "pageId") {
        "" => text(&row["open"]["page"], "pageId"),
        id => id,
    }
}

/// The title and session of the thread that published page `id`.
fn page_thread(state: &ChatState, id: &str) -> Option<(String, String)> {
    state
        .session
        .resource_index
        .view()
        .page_by_id_ignore_ascii_case(id)
        .and_then(|entry| entry.from_thread.as_ref().or(entry.thread.as_ref()))
        .map(|thread| (thread.title.trim().to_string(), thread.session_id.clone()))
}

/// The line of work a row belongs to: the one it names, else the one its page's or wait's thread
/// works on.
fn item_of<'a>(state: &ChatState, work: &'a Value, row: &Value) -> Option<&'a Value> {
    let items = || {
        work["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|item| text(item, "kind") != "thread")
    };
    let named = [
        text(row, "item"),
        text(row, "itemRef"),
        row["reply"]["item"].as_str().unwrap_or_default(),
    ]
    .into_iter()
    .find(|name| !name.is_empty())
    .and_then(|name| items().find(|item| text(item, "ref").eq_ignore_ascii_case(name)));
    if named.is_some() {
        return named;
    }
    let runs = |item: &Value, field: &str, value: &str| {
        !value.is_empty()
            && item["threads"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|thread| text(thread, field).trim() == value)
    };
    let page = page_id(row);
    let session = if page.is_empty() {
        text(&row["open"], "sessionId").to_string()
    } else {
        page_thread(state, page)
            .map(|thread| thread.1)
            .unwrap_or_default()
    };
    if let Some(item) = items().find(|item| runs(item, "sessionId", &session)) {
        return Some(item);
    }
    // A to-do style status names its thread by title alone: only a title one line of work has.
    let mut titled = items().filter(|item| runs(item, "title", text(row, "thread").trim()));
    titled.next().filter(|_| titled.next().is_none())
}

/// The request behind a line of work when the row came: its newest one from before, else its first.
fn request_of(item: &Value, row: &Value) -> Option<Vec<Piece>> {
    let rows = item["requests"]["rows"].as_array()?;
    let came = row["at"].as_i64();
    let before = rows.iter().rev().find(|request| {
        came.is_none_or(|came| at_ms(text(request, "at")).is_none_or(|asked| asked <= came))
    });
    line(text(before.or_else(|| rows.first())?, "text"))
}

/// The user's last message before the row came, in a chat with no lines of work.
fn own_message(state: &ChatState, row: &Value) -> Option<Vec<Piece>> {
    let messages = &state.messages.composed;
    let from = row["messageId"]
        .as_str()
        .or_else(|| row["showInChat"]["messageId"].as_str())
        .filter(|id| !id.is_empty())
        .and_then(|id| messages.iter().rposition(|message| message.id == id));
    let came = row["at"].as_i64();
    messages
        .iter()
        .enumerate()
        .rev()
        .filter(|(index, message)| match (from, came) {
            (Some(from), _) => *index < from,
            (None, Some(came)) => message.timestamp.is_none_or(|sent| sent <= came),
            (None, None) => true,
        })
        .find_map(
            |(_, message)| match crate::composer::sent_history::card(message) {
                // Merge and Not yet are presses about other work, not what this was asked with.
                Some(card) if is_merge_answer(&card.text) => None,
                Some(card) => {
                    let words =
                        crate::transcript::page_answers::split_all_page_answers(&card.text).1;
                    line(&crate::transcript::page_change::plain_text(&words))
                }
                None => pictures_only(message),
            },
        )
}

/// Whether a message is only the press of a merge question's button, with no words of the user's.
fn is_merge_answer(text: &str) -> bool {
    crate::transcript::card_reply::read(text).is_some_and(|answer| {
        matches!(answer.note.as_str(), "Approved" | "Not yet")
            && answer.reply.is_some_and(|reply| reply.pressed)
    })
}

/// "Image #1 Image #2" for a message of the user's that is pictures and no words, which
/// `sent_history::card` skips.
fn pictures_only(message: &ChatMessage) -> Option<Vec<Piece>> {
    if message.role != ChatRole::User || message.source != ChatSource::Transcript || message.queued
    {
        return None;
    }
    let mut pieces = Vec::new();
    for (index, block) in message.blocks.iter().enumerate() {
        let ChatBlock::ImageRef { path, .. } = block else {
            return None;
        };
        if index > 0 {
            pieces.push(Piece {
                text: " ".to_string(),
                path: None,
            });
        }
        pieces.push(Piece {
            text: format!("Image #{}", index + 1),
            path: path.clone().filter(|path| !path.is_empty()),
        });
    }
    (!pieces.is_empty()).then_some(pieces)
}

fn line(words: &str) -> Option<Vec<Piece>> {
    let line = one_line(&reference_pieces(words), MAX_CHARS);
    (!line.is_empty()).then_some(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PICTURE: &str = "[Image #1](/home/m/.local/share/ghostex/i/1.png)";

    fn message(id: &str, blocks: Value) -> ChatMessage {
        serde_json::from_value(json!({
            "id": id, "role": "user", "source": "transcript", "timestamp": 1, "blocks": blocks,
        }))
        .unwrap()
    }

    fn asked_in(blocks: Value) -> Option<String> {
        let mut state = ChatState::default();
        state.messages.composed = vec![std::sync::Arc::new(message("a", blocks))];
        own_message(&state, &json!({ "at": 5 })).map(|words| words_of(&words))
    }

    #[test]
    fn a_request_stored_with_links_reads_as_words() {
        let of = |words: String| {
            let item = json!({ "requests": { "rows": [{ "text": words }] } });
            request_of(&item, &json!({})).map(|words| words_of(&words))
        };
        assert_eq!(
            of(format!("{PICTURE} I went ahead")).unwrap(),
            "Image #1 I went ahead"
        );
        assert_eq!(of(PICTURE.to_string()).unwrap(), "Image #1");
        let long = of(format!("{}{PICTURE} after", "a".repeat(MAX_CHARS - 9))).unwrap();
        assert!(long.ends_with("Image #1\u{2026}"), "{long}");
        assert_eq!(long.chars().count(), MAX_CHARS);
    }

    #[test]
    fn the_users_last_message_reads_as_words() {
        let words = json!([{ "type": "text", "text": format!("look {PICTURE}") }]);
        assert_eq!(asked_in(words).unwrap(), "look Image #1");
        let pictures = json!([
            { "type": "image-ref", "path": "/a.png" }, { "type": "image-ref", "path": "/b.png" }
        ]);
        assert_eq!(asked_in(pictures).unwrap(), "Image #1 Image #2");
    }

    #[test]
    fn the_answer_to_a_merge_is_not_what_was_asked() {
        let before = |answer: &str| {
            let mut state = ChatState::default();
            state.messages.composed = [("a", "make the shade beds clearer"), ("b", answer)]
                .map(|(id, words)| {
                    std::sync::Arc::new(message(id, json!([{ "type": "text", "text": words }])))
                })
                .to_vec();
            own_message(&state, &json!({ "at": 5 })).map(|words| words_of(&words))
        };
        for pressed in [
            "The user approved S1 \"Plant photos\" (https://github.com/acme/web/pull/431). Go ahead: merge what is still waiting to be merged. That is only pull request 431.",
            "The user said Not yet to merging S5 \"Seed list\" (https://github.com/acme/web/pull/434). Don't merge it. Leave it open, and ask again when something changed.",
        ] {
            assert_eq!(before(pressed).unwrap(), "make the shade beds clearer");
        }
        assert_eq!(before("and the frost").unwrap(), "and the frost");
    }
}
