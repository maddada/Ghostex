//! The Q numbers of a page prepared again from its file, or for the first time by a link: a
//! question written `tag="auto"` keeps the number the page already shows, and one that is new gets
//! the next free number in the chat the page answers to, as `ghostex show` numbers a page it
//! publishes (publish.rs).
//!
//! CDXC:LivePages 2026-12-24 WHY:
//! Only `ghostex show` numbered questions. A section opened through a cover's link, and any page refreshed from its file, was stored with `tag="auto"` as written, so its answers reached the agent with "auto" for a tag, and the agent could not name or withdraw its questions.

use std::{collections::HashMap, ops::Range, path::Path};

use serde_json::Value;

use super::{
    markup::{tokens, Token},
    publish::{find_tag_attr_value, rewrite_question_tags_if_needed, taken_tag_refusal},
    questions::{page_tags, parse_questions, PageQuestion},
    store::{read_page, read_record_shared, replace_page_html},
};
use crate::server::AppState;

/// `html` (prepared from `file`) with every question numbered in the chat of `session_ref`, those
/// the stored page `id` already numbered keeping theirs. `id` is empty for a page not stored yet;
/// a page that answers to no session keeps what it has and gets nothing new.
///
/// A page made by a cover's link has no author at hand to refuse a tag to, as `ghostex show` does:
/// a tag it writes that another question of the chat has gets a free number instead, and keeps that
/// number when the file is read again.
pub(super) fn numbered(
    state: &AppState,
    session_ref: Option<&str>,
    id: &str,
    html: &str,
    file: &Path,
) -> String {
    let root = &state.paths.root_dir;
    let stored = read_page(root, id).unwrap_or_default();
    let stored = String::from_utf8_lossy(&stored);
    let linked = id.is_empty()
        || read_record_shared(root, id)
            .is_some_and(|record| super::file_page::linked_from(&record).is_some());
    let html = keep(&stored, html, linked);
    let (Some(project), Some(session)) = session_ref
        .map(crate::agent_hooks::probing::parse_global_session_ref)
        .unwrap_or_default()
    else {
        return html;
    };
    let owner = (project, session);
    let mut taken: Vec<String> = Vec::new();
    if linked {
        let own = page_tags(&stored);
        for tag in page_tags(&html) {
            if !own.contains(&tag)
                && taken_tag_refusal(state, &owner, &[tag.clone()], Some(file), &[]).is_some()
            {
                taken.push(tag);
            }
        }
    }
    let freed = retagged(&html, |question| {
        taken
            .contains(&question.tag.to_ascii_uppercase())
            .then(|| "auto".to_string())
    });
    let out = rewrite_question_tags_if_needed(state, &owner, &freed, Some(file), false, &[]).0;
    let highest = page_tags(&out)
        .iter()
        .filter_map(|tag| tag.strip_prefix('Q')?.parse::<u64>().ok())
        .max();
    if let (true, Some(highest)) = (linked, highest) {
        if let Ok(db) = crate::storage::open_gxserver_database(&state.paths) {
            let _ = crate::session_needs_you::hold_tags(&db, &owner, highest);
        }
    }
    out
}

/// Numbers the questions the stored page `id` still leaves unnumbered: a page a link made before
/// links numbered them, or one read again from Files, where nobody knows the chat's numbers. A
/// page that was answered or taken back stays as it was sent.
pub(crate) fn number_stored_page(state: &AppState, id: &str) {
    // Two opens at once would each give the same question a number of its own.
    static NUMBERING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let root = &state.paths.root_dir;
    let unnumbered = || {
        super::questions::stored_page_questions(root, id)
            .is_some_and(|all| all.iter().any(|question| is_placeholder(&question.tag)))
    };
    if !unnumbered() {
        return;
    }
    let _guard = NUMBERING
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let Some(record) = read_record_shared(root, id) else {
        return;
    };
    let settled = |key: &str| record.get(key).is_some_and(|at| !at.is_null());
    let (Some(session_ref), Some(source)) = (
        record.get("sessionRef").and_then(Value::as_str),
        record.get("sourcePath").and_then(Value::as_str),
    ) else {
        return;
    };
    if settled("answeredAt") || settled("retiredAt") || !unnumbered() {
        return;
    }
    let Some(html) = read_page(root, id).and_then(|bytes| String::from_utf8(bytes).ok()) else {
        return;
    };
    let out = numbered(state, Some(session_ref), id, &html, Path::new(source));
    if out != html {
        let modified = record.get("sourceModifiedMs").and_then(Value::as_u64);
        let _ = replace_page_html(root, id, &out, modified);
    }
}

/// `html` with each question it leaves unnumbered given the number the same question (by its
/// answer key) has on `stored`, unless `html` uses that number for another question.
pub(super) fn keep_question_numbers(stored: &str, html: &str) -> String {
    keep(stored, html, false)
}

/// [`keep_question_numbers`]; `always` gives a question its stored number even when `html` writes
/// another tag for it, and takes a stored number away from any other question that writes it.
fn keep(stored: &str, html: &str, always: bool) -> String {
    let mut numbers: HashMap<String, String> = parse_questions(stored)
        .into_iter()
        .filter(|question| is_number(&question.tag))
        .map(|question| (question.key, question.tag))
        .collect();
    if numbers.is_empty() {
        return html.to_string();
    }
    if !always {
        for question in parse_questions(html) {
            if !is_placeholder(&question.tag) {
                numbers.retain(|_, tag| !tag.eq_ignore_ascii_case(&question.tag));
            }
        }
    }
    retagged(html, |question| {
        if !always && !is_placeholder(&question.tag) {
            return None;
        }
        numbers.get(&question.key).cloned().or_else(|| {
            numbers
                .values()
                .any(|number| number.eq_ignore_ascii_case(&question.tag))
                .then(|| "auto".to_string())
        })
    })
}

/// `html` with each question given the tag `tag` answers for it, and the rows that name a question
/// by a tag it loses (`data-question`, `question`) naming it by its key instead, which the page reads the same.
fn retagged(html: &str, tag: impl Fn(&PageQuestion) -> Option<String>) -> String {
    let renamed: HashMap<String, String> = parse_questions(html)
        .into_iter()
        .filter(|question| {
            is_number(&question.tag) && tag(question).is_some_and(|new| new != question.tag)
        })
        .map(|question| (question.tag, question.key))
        .collect();
    let out = with_tags(html, tag);
    rename_references(&out, &renamed)
}

/// `html` with each row that names a question (`data-question`, or `question` on a row) by a key
/// of `renamed` naming it by that entry's value instead. Each is changed once, so Q1 to Q2 beside
/// Q2 to Q3 mixes nothing up.
pub(super) fn rename_references(html: &str, renamed: &HashMap<String, String>) -> String {
    if renamed.is_empty() {
        return html.to_string();
    }
    let mut out = String::with_capacity(html.len());
    let mut copied = 0;
    for token in tokens(html) {
        let Token::Start(tag) = token else { continue };
        if tag.name == "gx-question" {
            continue;
        }
        let mut found: Vec<Range<usize>> = ["question", "data-question"]
            .into_iter()
            .filter_map(|name| attribute_value(&html[tag.start..tag.end], name))
            .collect();
        found.sort_by_key(|range| range.start);
        for range in found {
            let (from, to) = (tag.start + range.start, tag.start + range.end);
            if let Some(new) = renamed.get(html[from..to].trim()) {
                out.push_str(&html[copied..from]);
                out.push_str(&escaped(new));
                copied = to;
            }
        }
    }
    out.push_str(&html[copied..]);
    out
}

/// Where the quoted value of attribute `name` sits in a start tag, as questions.rs `attribute`
/// reads it.
fn attribute_value(head: &str, name: &str) -> Option<Range<usize>> {
    let mut at = 0;
    while let Some(found) = head[at..].find(name) {
        let start = at + found;
        at = start + name.len();
        if !head[..start].ends_with(char::is_whitespace) {
            continue;
        }
        let Some(value) = head[at..].trim_start().strip_prefix('=') else {
            continue;
        };
        let value = value.trim_start();
        let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let from = head.len() - value.len() + 1;
        return Some(from..from + head[from..].find(quote)?);
    }
    None
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// `html` with the tag of each question `tag` answers for set to that answer.
fn with_tags(html: &str, tag: impl Fn(&PageQuestion) -> Option<String>) -> String {
    let questions = parse_questions(html);
    let places = question_places(html);
    if places.len() != questions.len() {
        return html.to_string();
    }
    let mut out = String::with_capacity(html.len() + 32);
    let mut copied = 0;
    for (question, place) in questions.iter().zip(places) {
        let Some(new) = tag(question).filter(|new| *new != question.tag) else {
            continue;
        };
        let (from, to, text) = match find_tag_attr_value(&html[place.clone()]) {
            Some((_, from, to)) => (place.start + from, place.start + to, new),
            None => {
                let at = place.start + "<gx-question".len();
                (at, at, format!(" tag=\"{new}\""))
            }
        };
        out.push_str(&html[copied..from]);
        out.push_str(&text);
        copied = to;
    }
    out.push_str(&html[copied..]);
    out
}

/// Where the start tag of each question [`parse_questions`] reads sits in `html`, in its order:
/// those inside the first `<gx-questions>`, none inside a `<template>`.
fn question_places(html: &str) -> Vec<Range<usize>> {
    let mut places = Vec::new();
    let mut templates = 0usize;
    let mut forms = 0usize;
    for token in tokens(html) {
        match token {
            Token::Start(tag) if tag.name == "template" => templates += 1,
            Token::End(tag) if tag.name == "template" => templates = templates.saturating_sub(1),
            _ if templates > 0 => {}
            Token::Start(tag) if tag.name == "gx-questions" => forms += 1,
            Token::End(tag) if tag.name == "gx-questions" && forms > 0 => {
                forms -= 1;
                if forms == 0 {
                    break;
                }
            }
            Token::Start(tag) if tag.name == "gx-question" && forms > 0 => {
                places.push(tag.start..tag.end)
            }
            _ => {}
        }
    }
    places
}

/// [`number_stored_page`] for a page about to be opened at its own address (`/visual/<id>`).
pub(crate) async fn number_opened_page(state: &std::sync::Arc<AppState>, path: &str) {
    let Some(id) = path
        .strip_prefix(super::VISUAL_PAGE_ROUTE_PREFIX)
        .filter(|id| super::store::is_page_id(id))
        .map(str::to_string)
    else {
        return;
    };
    let state = state.clone();
    let _ = tokio::task::spawn_blocking(move || number_stored_page(&state, &id)).await;
}

/// Whether a written tag only asks for a number (`auto`, `Q?`, or nothing).
pub(super) fn is_placeholder(tag: &str) -> bool {
    let tag = tag.trim();
    tag.is_empty() || tag.eq_ignore_ascii_case("auto") || tag.eq_ignore_ascii_case("q?")
}

fn is_number(tag: &str) -> bool {
    tag.strip_prefix(['Q', 'q'])
        .is_some_and(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(questions: &str) -> String {
        format!("<script>\"<gx-question tag='auto' name='a'>\"</script><gx-questions>{questions}</gx-questions>")
    }

    #[test]
    fn a_question_keeps_its_number_and_a_new_one_stays_unnumbered() {
        let stored = page("<gx-question tag=\"Q7\" name=\"a\"></gx-question><gx-question tag=\"Q8\" title=\"B?\"></gx-question><gx-question tag=\"Q9\" name=\"c\"></gx-question>");
        let again = page("<gx-question tag=\"auto\" name=\"new\"></gx-question><gx-question name=\"a\"></gx-question><gx-question tag='Q?' title=\"B?\"></gx-question><gx-question tag=\"Q12\" name=\"c\"></gx-question>");
        assert_eq!(
            keep_question_numbers(&stored, &again),
            page("<gx-question tag=\"auto\" name=\"new\"></gx-question><gx-question tag=\"Q7\" name=\"a\"></gx-question><gx-question tag='Q8' title=\"B?\"></gx-question><gx-question tag=\"Q12\" name=\"c\"></gx-question>")
        );
    }

    #[test]
    fn a_number_the_new_version_gives_another_question_is_not_used_twice() {
        let stored = page("<gx-question tag=\"Q7\" name=\"a\"></gx-question>");
        let again = page("<gx-question tag=\"auto\" name=\"a\"></gx-question><gx-question tag=\"Q7\" name=\"b\"></gx-question>");
        assert_eq!(keep_question_numbers(&stored, &again), again);
    }

    #[test]
    fn repeated_and_untitled_questions_keep_their_numbers_and_unasked_ones_get_none() {
        let written = page("<template><gx-question tag=\"auto\" title=\"Which?\"></gx-question></template><gx-question tag=\"auto\" title=\"Which?\"></gx-question><gx-question tag=\"auto\" title=\"Which?\"></gx-question><gx-question tag=\"auto\"></gx-question>");
        let stored = page("<gx-question tag=\"Q7\" title=\"Which?\"></gx-question><gx-question tag=\"Q8\" title=\"Which?\"></gx-question><gx-question tag=\"Q9\"></gx-question>");
        assert_eq!(
            keep_question_numbers(&stored, &written),
            page("<template><gx-question tag=\"auto\" title=\"Which?\"></gx-question></template><gx-question tag=\"Q7\" title=\"Which?\"></gx-question><gx-question tag=\"Q8\" title=\"Which?\"></gx-question><gx-question tag=\"Q9\"></gx-question>")
        );
    }

    #[test]
    fn a_linked_page_keeps_the_number_it_was_given_over_the_one_its_file_writes() {
        let stored = page("<gx-question tag=\"Q5\" name=\"a\"></gx-question>");
        let again = page("<gx-question tag=\"Q1\" name=\"a\"></gx-question><gx-pick data-question=\"Q1\"></gx-pick>");
        assert_eq!(
            keep(&stored, &again, true),
            page("<gx-question tag=\"Q5\" name=\"a\"></gx-question><gx-pick data-question=\"a\"></gx-pick>")
        );
    }

    #[test]
    fn a_new_question_on_a_linked_page_never_takes_a_number_another_one_has() {
        let stored = page("<gx-question tag=\"Q2\" name=\"a\"></gx-question>");
        let again = page("<gx-question tag=\"Q1\" name=\"a\"></gx-question><gx-question tag=\"Q2\" title=\"B's?\"></gx-question><gx-pick data-question=\"Q2\"></gx-pick><gx-pick question = 'Q1'></gx-pick>");
        assert_eq!(
            keep(&stored, &again, true),
            page("<gx-question tag=\"Q2\" name=\"a\"></gx-question><gx-question tag=\"auto\" title=\"B's?\"></gx-question><gx-pick data-question=\"B&#39;s?\"></gx-pick><gx-pick question = 'a'></gx-pick>")
        );
    }

    #[test]
    fn references_are_renamed_once() {
        let renamed = [("Q1", "Q2"), ("Q2", "Q3")]
            .map(|(old, new)| (old.to_string(), new.to_string()))
            .into();
        assert_eq!(
            rename_references(
                "<p data-question=\"Q1\"></p><gx-pick question='Q2'></gx-pick><p>question=\"Q1\"</p>",
                &renamed
            ),
            "<p data-question=\"Q2\"></p><gx-pick question='Q3'></gx-pick><p>question=\"Q1\"</p>"
        );
    }
}
