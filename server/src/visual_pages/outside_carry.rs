//! The answers of people outside (`outsideAnswers`) on the page that replaces theirs.
//!
//! CDXC:Sharing 2026-12-26 DECISION:
//! On the page "Shared pages: apply answers from different people" the user was told "when a newer version of the page replaces this one, people's answers come along for the questions that stayed the same. Today they stay behind on the old page", and sent it with their pick (Q2976). Only the owner's page has them: visitors and Collab guests never see each other's (shared.rs, guest.rs).

use std::path::Path;

use serde_json::{json, Map, Value};

use super::draft_carry::{newest_replacement, question_on_replacement};
use super::questions::stored_page_questions;
use super::store::{read_record, update_record};

/// The most answers a page keeps, as in store.rs.
const MAX_RECORDS: usize = 50;

/// Puts what people answered on `from` onto `to`, for the questions both ask. Run again after a late
/// answer on `from`, it brings that one along and changes nothing else.
pub(super) fn carry(gxserver_state_dir: &Path, from: &str, to: &str) {
    let Some(old) = read_record(gxserver_state_dir, from) else {
        return;
    };
    let Some(entries) = old["outsideAnswers"].as_array().filter(|e| !e.is_empty()) else {
        return;
    };
    let old_questions = stored_page_questions(gxserver_state_dir, from).unwrap_or_default();
    let new_questions = stored_page_questions(gxserver_state_dir, to).unwrap_or_default();
    let carried: Vec<Value> = entries
        .iter()
        .filter_map(|entry| {
            let given = entry["answers"].as_object()?;
            let mut answers = Map::new();
            for question in old_questions.iter() {
                if let Some(now) = question_on_replacement(question, &old_questions, &new_questions)
                {
                    answers.extend(super::cards::own_answers(given, &question.key, &now.key));
                }
            }
            (!answers.is_empty()).then(|| {
                // No `deliveryId`: the agent has them from the page they were sent on.
                json!({
                    "by": entry["by"],
                    "answeredAt": entry["answeredAt"],
                    "answers": answers,
                    "from": from,
                })
            })
        })
        .collect();
    if carried.is_empty() {
        return;
    }
    update_record(gxserver_state_dir, to, |record| {
        let mut all: Vec<Value> = record["outsideAnswers"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|entry| entry["from"].as_str() != Some(from))
            .cloned()
            .collect();
        all.extend(carried);
        all.sort_by_key(|entry| entry["answeredAt"].as_str().unwrap_or_default().to_string());
        // An answer sent on this page may still be on its way to the agent, so only carried ones go.
        while all.len() > MAX_RECORDS {
            let Some(at) = all.iter().position(|entry| !entry["from"].is_null()) else {
                break;
            };
            all.remove(at);
        }
        if record["outsideAnswers"].as_array() == Some(&all) {
            return None;
        }
        record["outsideAnswers"] = json!(all);
        Some(())
    });
}

/// An answer that arrives on a page already replaced (its share link stays open) goes along too.
pub(super) fn forward_late(gxserver_state_dir: &Path, id: &str) {
    if let Some(newest) = newest_replacement(gxserver_state_dir, id) {
        carry(gxserver_state_dir, id, &newest);
    }
}
