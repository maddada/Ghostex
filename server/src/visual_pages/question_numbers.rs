//! The Q numbers of a page prepared again from its file, or for the first time by a link: a
//! question written `tag="auto"` keeps the number the page already shows, and one that is new gets
//! the next free number in the chat the page answers to, as `ghostex show` numbers a page it
//! publishes (publish.rs).
//!
//! CDXC:LivePages 2026-12-24 WHY:
//! Only `ghostex show` numbered questions. A section opened through a cover's link, and any page refreshed from its file, was stored with `tag="auto"` as written, so its answers reached the agent with "auto" for a tag, and the agent could not name or withdraw its questions.

use std::{collections::HashMap, path::Path};

use super::{
    markup::{tokens, Token},
    publish::{find_tag_attr_value, rewrite_question_tags_if_needed},
    questions::{attribute, decode, parse_questions},
};
use crate::server::AppState;

/// `html` (prepared from `file`) with every question numbered in the chat of `session_ref`, those
/// the stored page `id` already numbered keeping theirs. `id` is empty for a page not stored yet;
/// a page that answers to no session keeps what it has and gets nothing new.
pub(super) fn numbered(
    state: &AppState,
    session_ref: Option<&str>,
    id: &str,
    html: &str,
    file: &Path,
) -> String {
    let stored = super::store::read_page(&state.paths.root_dir, id).unwrap_or_default();
    let html = keep_question_numbers(&String::from_utf8_lossy(&stored), html);
    let (Some(project), Some(session)) = session_ref
        .map(crate::agent_hooks::probing::parse_global_session_ref)
        .unwrap_or_default()
    else {
        return html;
    };
    let owner = (project, session);
    rewrite_question_tags_if_needed(state, &owner, &html, Some(file), false, &[]).0
}

/// `html` with each question it leaves unnumbered given the number the same question (by its
/// answer key) has on `stored`, unless `html` uses that number for another question.
pub(super) fn keep_question_numbers(stored: &str, html: &str) -> String {
    let written: Vec<String> = parse_questions(html)
        .into_iter()
        .map(|question| question.tag.to_ascii_uppercase())
        .collect();
    let mut numbers: HashMap<String, String> = parse_questions(stored)
        .into_iter()
        .filter(|question| is_number(&question.tag))
        .filter(|question| !written.contains(&question.tag.to_ascii_uppercase()))
        .map(|question| (question.key, question.tag))
        .collect();
    if numbers.is_empty() {
        return html.to_string();
    }
    let mut out = String::with_capacity(html.len() + 32);
    let mut copied = 0;
    for token in tokens(html) {
        let Token::Start(tag) = token else {
            continue;
        };
        if tag.name != "gx-question" {
            continue;
        }
        let named = |name: &str| decode(attribute(tag.head, name).unwrap_or_default().trim());
        let key = Some(named("name"))
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| named("title"));
        let tag_text = &html[tag.start..tag.end];
        let place = match find_tag_attr_value(tag_text) {
            Some((value, from, to)) if is_placeholder(value) => Some((from, to)),
            Some(_) => continue,
            None => None,
        };
        let Some(number) = numbers.remove(&key) else {
            continue;
        };
        let (from, to, text) = match place {
            Some((from, to)) => (tag.start + from, tag.start + to, number),
            None => {
                let at = tag.start + "<gx-question".len();
                (at, at, format!(" tag=\"{number}\""))
            }
        };
        out.push_str(&html[copied..from]);
        out.push_str(&text);
        copied = to;
    }
    out.push_str(&html[copied..]);
    out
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
}
