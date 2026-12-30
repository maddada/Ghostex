//! Change my answer: another of a question's own choices, after it was answered.

use rusqlite::Connection;

use super::work::{list_work_items, parse_answers, question_tag, write_work_item};
use super::{item_number_of, now_iso, SessionKey};
use crate::domain::DomainStateError;

/// The question whose answer was changed, and the answer it had.
pub struct ChangedAnswer {
    pub tag: String,
    pub was: String,
}

/// Keeps `answer` in place of the one the user gave to question `tag` of work item `item`. Nothing
/// else of the item changes: whoever asked hears it and decides what to do.
pub fn change_ask_answer(
    db: &Connection,
    key: &SessionKey,
    item: &str,
    tag: &str,
    answer: &str,
) -> Result<ChangedAnswer, DomainStateError> {
    let gone =
        || DomainStateError::bad_request("This question is gone. Write to the agent instead.");
    let number = item_number_of(item).ok_or_else(gone)?;
    let tag = question_tag(tag).ok_or_else(gone)?;
    super::playbook::in_write_transaction(db, |db| {
        let mut item = list_work_items(db, key)?
            .into_iter()
            .find(|item| item.number == number)
            .ok_or_else(gone)?;
        let ask = (item.asks.iter_mut())
            .find(|ask| ask.tag == tag && !ask.is_open() && !ask.withdrawn)
            .ok_or_else(gone)?;
        let offered = parse_answers(&ask.answers)
            .iter()
            .any(|choice| choice["label"] == answer);
        if !offered {
            return Err(DomainStateError::bad_request(format!(
                "This question has no answer \"{answer}\"."
            )));
        }
        let was = std::mem::replace(&mut ask.answered, answer.to_string());
        // The note was about the answer it stood beside.
        ask.answer_note.clear();
        if was == answer {
            return Err(DomainStateError::bad_request(
                "That is your answer already.",
            ));
        }
        item.record("answer", format!("{tag}: {answer} (was {was})"), &now_iso());
        write_work_item(db, key, &item)?;
        Ok(ChangedAnswer { tag, was })
    })
}
