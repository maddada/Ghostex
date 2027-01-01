//! Answers that are sent and not yet in the chat.

use super::*;

/// The forms and pages whose answers are on their way but not in the transcript yet: a form whose
/// answers are sending or queued (as `unanswered` reads it), and a page or form whose answers wait
/// in the prompt queue. Their Q-tags read answered already, as the pill already skips them.
pub fn answers_on_the_way(state: &ChatState) -> Vec<PageAnswers> {
    let mut found: Vec<PageAnswers> = state
        .questions
        .forms
        .iter()
        .filter_map(|(id, form)| {
            let answers = form
                .send
                .as_ref()
                .map(|send| &send.answers)
                .or(form.sent.as_ref())?;
            Some(PageAnswers {
                page_id: id.clone(),
                title: String::new(),
                answers: answers.clone(),
                tags: Vec::new(),
                by: None,
                outside: false,
                autopilot: false,
            })
        })
        .collect();
    let form_count = found.len();
    for entry in state.session.queue_prompts.iter().flatten() {
        if entry.get("state").and_then(serde_json::Value::as_str) == Some("failed") {
            continue;
        }
        let text = entry["prompt"]["text"]
            .as_str()
            .or_else(|| entry["text"].as_str())
            .unwrap_or_default();
        if !text.contains("<ghostex-page-answers") {
            continue;
        }
        for answers in crate::transcript::page_answers::split_all_page_answers(text).0 {
            // Form answers keep precedence; a later queued answer replaces an earlier queued one.
            match found
                .iter()
                .position(|known| known.page_id == answers.page_id)
            {
                Some(index) if index >= form_count => found[index] = answers,
                Some(_) => {}
                None => found.push(answers),
            }
        }
    }
    found
}
