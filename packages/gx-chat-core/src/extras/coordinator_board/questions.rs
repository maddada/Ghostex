//! The chat's own unanswered questions as rows.

use super::*;

/// A chip for each question this chat asked that an item names in its title or note (`Q12`),
/// tinted by where the question stands; a click jumps to it. It tells an item waiting on an answer
/// from a task for the user, and gxserver moves the item to Done once the question is settled
/// (server/src/coordinators/board.rs `settle_answered_items`).
pub(super) fn question_chips(state: &ChatState, row: &Value) -> Vec<BoardTag> {
    use crate::transcript::open_questions::{tag_state, tag_words, TagState, QUESTION_LINK_PREFIX};
    let askers = &state.transcript_view.askers;
    tag_words(&format!("{}\n\n{}", text(row, "title"), text(row, "note")).replace('`', ""))
        .into_iter()
        .filter_map(|word| {
            let tone = match tag_state(askers, &word)? {
                TagState::Open => "question",
                TagState::Answered => "good",
                TagState::Withdrawn | TagState::Skipped => "",
            };
            let mut chip = tag("question", word.clone(), tone);
            chip.command = json!({"type": "openMarkdownLink", "href": format!("{QUESTION_LINK_PREFIX}{word}")});
            chip.title = format!("Go to {word}");
            Some(chip)
        })
        .collect()
}

/// The chat's own unanswered questions (forms and question pages not put off For later, both
/// loaded and older entries from the resource index), as Needs you rows, newest first.
pub(super) fn question_rows(state: &ChatState, now_ms: i64) -> Vec<BoardRow> {
    let mut rows: Vec<(Option<i64>, BoardRow)> =
        crate::questions::open_questions::all_unanswered_at(state, now_ms)
            .into_iter()
            .map(|asker| {
                let unpasted = matches!(
                    asker.kind,
                    crate::transcript::open_questions::AskerKind::Page
                ) && crate::questions::resource_index::is_unpasted_published(
                    &state.session.resource_index,
                    &asker.id,
                );
                let mut tags = match asker.tags.as_slice() {
                    [] => Vec::new(),
                    [only] => vec![tag("question", only.clone(), "question")],
                    [first, .., last] => {
                        vec![tag(
                            "question",
                            format!("{first}\u{2013}{last}"),
                            "question",
                        )]
                    }
                };
                if unpasted {
                    tags.push(tag("livePage", "Live page", ""));
                }
                let questions = asker.tags.len().max(1);
                let title = crate::questions::form_links::plain_words(&asker.title);
                // Copy reference and Reference in chat name a page itself, or a form's questions
                // still waiting, as the dock's row does (work_cards/questions.rs `question_rows`).
                let shown = if title.is_empty() { "Questions for you" } else { title.as_str() };
                let (reference, copied_reference) = if matches!(
                    asker.kind,
                    crate::transcript::open_questions::AskerKind::Page
                ) {
                    let link = crate::transcript::item_references::page_link(shown, &asker.id)
                        .unwrap_or_default();
                    (link, String::new())
                } else {
                    let waiting = asker.waiting_tags();
                    let tags = if waiting.is_empty() { asker.tags.clone() } else { waiting };
                    crate::extras::work_cards::question_links(state, shown, &tags)
                };
                (
                    asker.at,
                    BoardRow {
                        key: format!("question:{}", asker.id),
                        title: if title.is_empty() {
                            "Questions for you".to_string()
                        } else {
                            title
                        },
                        detail: if unpasted {
                            if questions == 1 {
                                "Live page · 1 question · added automatically because the card was not pasted in chat".to_string()
                            } else {
                                format!("Live page · {questions} questions · added automatically because the card was not pasted in chat")
                            }
                        } else if questions == 1 {
                            "1 question waiting".to_string()
                        } else {
                            format!("{questions} questions waiting")
                        },
                        age: asker
                            .at
                            .map(|at| crate::transcript::message_time::age_label(now_ms, at))
                            .unwrap_or_default(),
                        tags,
                        command: json!({"type": "jumpToQuestion", "id": asker.id}),
                        needs_approval: false,
                        open_thread: Value::Null,
                        agent_icon: String::new(),
                        reference,
                        copied_reference,
                        note: String::new(),
                        answers: Vec::new(),
                        lead: String::new(),
                        item_pills: Value::Null,
                        open_line: String::new(),
                        body: String::new(),
                        title_runs: Value::Null,
                        replied: String::new(),
                        count: if matches!(
                            asker.kind,
                            crate::transcript::open_questions::AskerKind::Page
                        ) {
                            crate::extras::work_cards::page_count(state, &asker)
                        } else {
                            String::new()
                        },
                        // A question leaves by being answered, or put off For later in Resources.
                        remove: Value::Null,
                        restore: Value::Null,
                        // A question's card opens its form, which is where it is answered.
                        expanded: false,
                        // A click opens the card in place, as every card does (the user's "make it
                        // be cohesive, so clicking doesn't sometimes expand and sometimes just
                        // mentions"); Open and Reply are in it.
                        toggle: json!({
                            "type": "toggleCoordinatorBoardGroup",
                            "group": format!("{CARD_KEY_PREFIX}question:{}", asker.id),
                        }),
                        go: crate::extras::work_cards::open_resource(state, &asker),
                        dock: Value::Null,
                        open: json!({"type": "jumpToQuestion", "id": asker.id}),
                        open_label: "Go to question".to_string(),
                        done: Value::Null,
                        move_to: Value::Null,
                        tag: String::new(),
                        set_tag: Value::Null,
                        menu: Vec::new(),
                        actions: Value::Null,
                        landed_label: String::new(),
                        awaiting_rebuild: false,
                        asked_before: String::new(),
                        requests: Value::Null,
                        children: Value::Null,
                        escalated_ask: String::new(),
                        unpasted_page: unpasted,
                    },
                )
            })
            .collect();
    rows.sort_by(|left, right| right.0.cmp(&left.0));
    rows.into_iter().map(|(_, row)| row).collect()
}

/// A Needs you card's dock row (`BoardRow::dock`): the dock's row with its key (a work item ask,
/// a form or page as `dock-questions:<id>`), a line of work's Done row by its item, or for a thread
/// (which the dock never lists) a row in the dock's shape that opens it.
/// The keys of the rows the Inbox shows only as another row's sources (`duplicates`).
pub(super) fn merged_dock_keys(dock_rows: &[Value]) -> std::collections::HashSet<String> {
    dock_rows
        .iter()
        .flat_map(|dock| dock["duplicates"].as_array().into_iter().flatten())
        .map(|duplicate| text(duplicate, "key").to_string())
        .filter(|key| !key.is_empty())
        .collect()
}

pub(super) fn dock_row_of(row: &BoardRow, raw: &Value, dock_rows: &[Value]) -> Value {
    let key = match row.key.strip_prefix("question:") {
        Some(id) => format!("dock-questions:{id}"),
        None => row.key.clone(),
    };
    let item = (text(raw, "kind") == "item" && raw["askRow"] != true).then(|| text(raw, "ref"));
    let found = dock_rows.iter().find(|dock| {
        text(dock, "key") == key
            || item.is_some_and(|reference| {
                !reference.is_empty()
                    && ((text(dock, "kind") == "item" && text(&dock["reply"], "item") == reference)
                        || (text(dock, "kind") == "threadWait"
                            && text(dock, "itemRef") == reference))
            })
    });
    if let Some(found) = found {
        return found.clone();
    }
    if !row.open_thread.is_object() {
        return Value::Null;
    }
    json!({
        "key": row.key,
        "kind": "thread",
        "status": "needs",
        "title": row.title,
        "age": row.age,
        "agentIcon": row.agent_icon,
        "open": row.open_thread,
        "showInChat": row.actions["showInChat"],
        "buttons": [],
        "needs": true,
    })
}
