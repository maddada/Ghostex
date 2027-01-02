//! Going to a question, a page or a tag.

use super::*;

/// `previousQuestion`: the pill's click. It goes to the unanswered question before the one it went
/// to last (wrapping to the newest after the oldest), or to the newest when it has not gone
/// anywhere yet or the last one is no longer waiting. For later ones are left out: the pill is not
/// on screen without an unanswered question, and Resources reaches the rest.
///
/// CDXC:SessionChat 2026-10-14 WHY:
/// Starting again from the newest whenever the reader sat at the bottom was tried and dropped: the newest question usually sits at the bottom, so the second click landed on it again instead of stepping back.
pub fn previous(state: &mut ChatState, context: &ChatContext) -> Vec<Effect> {
    let open: Vec<Asker> = all_unanswered_at(state, context.now_millis())
        .into_iter()
        .filter(|asker| !asker.seen_only)
        .collect();
    // A coordinator's open work item asks are stops too, in time order among the forms and pages:
    // each is shown in the Work panel, the chat staying where it is.
    let asks = crate::extras::work_cards::open_asks(state, context);
    // Every stop, oldest first: (time, the form, page or ask, whether it is an ask).
    let mut stops: Vec<(i64, String, bool)> = open
        .iter()
        .map(|asker| (asker.at.unwrap_or(i64::MIN), asker.id.clone(), false))
        .chain(asks.iter().map(|ask| (ask.at, ask.key.clone(), true)))
        .collect();
    if stops.is_empty() {
        return Vec::new();
    }
    stops.sort_by_key(|stop| stop.0);
    let last = state.questions.open_questions.last.as_deref();
    let at = stops.iter().position(|stop| Some(stop.1.as_str()) == last);
    let (_, target, is_ask) = stops[step(stops.len(), at)].clone();
    state.questions.open_questions.last = Some(target.clone());
    if is_ask {
        return crate::extras::coordinator_board::focus_row(state, &target);
    }
    show(state, context, &target)
}

/// Shows a form, chart or question page without moving the chat: a form or chart opens in the
/// floating popup (`resource_modal.rs`), read back from the transcript when it is older than the
/// loaded rows; a page opens as itself, where the reader's Open chat pages in setting says.
///
/// CDXC:SessionChat 2026-11-10 DECISION:
/// User: "if i click on anything that needs me to see the question card don't scroll me up to it.
/// no more scrolling up to stuff please show it to me in a popup instead please (we already
/// implemented this). if it's an inline html just open that inline html. i shouldn't be scrolled up
/// to different places in the chat anymore please. also same when i click on a inline html from the
/// resources pill in the composer". The ? pill and its stepping, a Q-tag link, a row of the
/// Resources list, the Work panel's and the dock's questions and the In progress list all come
/// here; nothing scrolls the transcript to a question any more. Supersedes the jumps of the
/// 2026-10-14 and 2026-11-05 decisions in this file.
pub fn show(state: &mut ChatState, context: &ChatContext, id: &str) -> Vec<Effect> {
    let _ = context;
    if let Some(url) = page_url(state, id) {
        // Opening a page that waits only to be looked at marks it seen (`later::seen_on_open`).
        let mut effects = crate::questions::later::seen_on_open(state, id);
        effects.push(Effect::Open(crate::effect::OpenTarget::Url {
            url,
            external: false,
            step: None,
        }));
        return effects;
    }
    let effects = crate::questions::resource_modal::open(state, id);
    if state
        .questions
        .resource_modal
        .as_ref()
        .is_some_and(|modal| modal.id == id)
    {
        return effects;
    }
    vec![Effect::Toast {
        level: "info".to_string(),
        message: "That isn't in this chat any more.".to_string(),
    }]
}

/// A question page's address, by its id: from the reply that holds it when it is loaded, else
/// from the session's resource index (a thread's page read-only).
pub(crate) fn page_url(state: &ChatState, id: &str) -> Option<String> {
    let loaded = state
        .transcript_view
        .askers
        .iter()
        .find(|asker| {
            asker.id == id
                && matches!(
                    asker.kind,
                    crate::transcript::open_questions::AskerKind::Page
                )
        })
        .map(|asker| asker.message_id.clone())
        .or_else(|| {
            state
                .questions
                .content
                .items
                .iter()
                .find(|item| {
                    item.id == id
                        && item.kind == crate::transcript::question_forms::ContentKind::Page
                })
                .map(|item| item.message_id.clone())
        });
    // A section opened through a link on the cover is an asker of the cover's reply, whose blocks
    // do not name it: its address is the index's (`resource_index::add_linked_pages`).
    let found = loaded.and_then(|message_id| {
        let message = state
            .messages
            .composed
            .iter()
            .find(|message| message.id == message_id)?;
        let markdown = crate::transcript::prose::prose_markdown(&message.blocks);
        crate::transcript::question_forms::content_fences(&markdown)
            .into_iter()
            .filter(|fence| fence.kind == crate::transcript::question_forms::ContentKind::Page)
            .filter_map(|fence| ghostex_gx_visual::page_reference(&fence.body))
            .find(|page| page.page_id().map_or(page.url.as_str(), |page_id| page_id) == id)
            .map(|page| page.url.clone())
    });
    if found.is_some() {
        return found;
    }
    let entry = state
        .session
        .resource_index
        .view()
        .records()
        .iter()
        .find(|entry| entry.id == id)?;
    if entry.kind != "page" {
        return None;
    }
    let url = entry.url.as_deref()?;
    Some(if entry.thread.is_some() {
        read_only_url(url)
    } else {
        url.to_string()
    })
}

/// Which of `count` unanswered questions (oldest first) the pill goes to, given where the last
/// jump went (`at`).
pub(super) fn step(count: usize, at: Option<usize>) -> usize {
    match at {
        Some(index) => index.checked_sub(1).unwrap_or(count - 1),
        None => count - 1,
    }
}

/// `jumpToQuestion {id}`: a row of the pill's list (a form or page, answered or not, or a chart),
/// shown where it is without moving the chat (`show`).
pub fn jump_to_id(state: &mut ChatState, context: &ChatContext, id: &str) -> Vec<Effect> {
    state.questions.open_questions.last = Some(id.to_string());
    show(state, context, id)
}

/// `jumpToQuestion {id, list: true}`: a row of Chat Resources clicked. The list marks it as last
/// opened, and a page gets Previous and Next through the pages the list shows now.
pub fn open_from_list(state: &mut ChatState, context: &ChatContext, id: &str) -> Vec<Effect> {
    let steps = listed_pages(state, context, true);
    let page = steps.iter().any(|step| step == id);
    let list = &mut state.questions.open_questions;
    list.last_opened = Some(id.to_string());
    list.steps = steps;
    state.core.request_publish();
    // A form or chart opens in the floating modal, and the ? pill's next step stays where it was.
    if !page {
        return show(state, context, id);
    }
    let effects = jump_to_id(state, context, id);
    with_place(state, id, false, effects)
}

/// `stepPage {from, back}`: Previous or Next pressed on the page `from`. A page that can no longer
/// be opened is passed over; past the ends nothing happens.
///
/// CDXC:SessionChat 2027-01-01 DECISION:
/// User, of the page "Going through your Live pages", picked "Yes, with arrows": a Live page opened from Chat Resources has Previous and Next, which go through the list as it was filtered.
/// User, later that day: "please when i click here to switch between pages we should just show the next page from the very top" (`PageStep::from_top`). A page opened by its row still goes back to where it was left.
pub fn step_page(
    state: &mut ChatState,
    context: &ChatContext,
    from: &str,
    back: bool,
) -> Vec<Effect> {
    // A page brought back from its pill after the list opened something else, under other words.
    if !state
        .questions
        .open_questions
        .steps
        .iter()
        .any(|id| id == from)
    {
        state.questions.open_questions.steps = listed_pages(state, context, false);
    }
    let steps = &state.questions.open_questions.steps;
    let Some(at) = steps.iter().position(|id| id == from) else {
        return Vec::new();
    };
    let opens = |id: &&String| page_url(state, id).is_some();
    let ahead = if back {
        steps[..at].iter().rfind(opens)
    } else {
        steps[at + 1..].iter().find(opens)
    };
    let Some(id) = ahead.cloned() else {
        return Vec::new();
    };
    // Stepped past the rows the list shows before its "Show all": it opens again with that row in it.
    let past_first_page = listed_rows(state, context, true)
        .filter(|(section, _)| !always_whole(section))
        .position(|(_, row)| row.id == id)
        .is_some_and(|at| at >= LIST_PAGE);
    if past_first_page {
        more(state);
    }
    state.questions.open_questions.last_opened = Some(id.clone());
    state.core.request_publish();
    let effects = jump_to_id(state, context, &id);
    with_place(state, &id, true, effects)
}

/// The ids of the list's pages in the order it shows them (`listed_rows`).
fn listed_pages(state: &ChatState, context: &ChatContext, filtered: bool) -> Vec<String> {
    listed_rows(state, context, filtered)
        .filter(|(_, row)| row.kind == "page")
        .map(|(_, row)| row.id)
        .collect()
}

/// The list's rows in the order it shows them, each with its section's id, under the list's filter
/// and search words when `filtered`, the rows behind "Show all" included.
fn listed_rows(
    state: &ChatState,
    context: &ChatContext,
    filtered: bool,
) -> impl Iterator<Item = (String, QuestionListRow)> {
    let list = &state.questions.open_questions;
    let (filter, query) = if filtered {
        (list.filter.clone(), list.query.to_lowercase())
    } else {
        Default::default()
    };
    let words: Vec<String> = query.split_whitespace().map(str::to_string).collect();
    let stars = crate::questions::later::starred_page_ids(state);
    list_rows(state, context, false)
        .into_iter()
        .flat_map(|section| {
            let id = section.id;
            section.rows.into_iter().map(move |row| (id.clone(), row))
        })
        .filter(move |(_, row)| {
            let starred = row.kind == "page" && stars.contains(&row.id);
            filter_shows(&filter, &row.kind, starred) && row_matches(row, &words)
        })
}

/// Says on the opened page `id` where it stands among the pages to step through.
fn with_place(
    state: &ChatState,
    id: &str,
    from_top: bool,
    mut effects: Vec<Effect>,
) -> Vec<Effect> {
    let steps = &state.questions.open_questions.steps;
    if let Some(at) = steps.iter().position(|step| step == id) {
        for effect in &mut effects {
            if let Effect::Open(crate::effect::OpenTarget::Url { step, .. }) = effect {
                *step = Some(crate::effect::PageStep {
                    at: at as u32 + 1,
                    of: steps.len() as u32,
                    from_top,
                });
            }
        }
    }
    effects
}

/// `openResource {id}`: a row of the list clicked. A form or chart opens in the floating modal and
/// the chat stays where it is (`resource_modal.rs`); a page opens as it always did (an older one,
/// or a thread's, by its address; a loaded one by scrolling to its card).
pub fn open_resource(state: &mut ChatState, context: &ChatContext, id: &str) -> Vec<Effect> {
    show(state, context, id)
}

/// The query a coordinator's chat opens its threads' pages with (server/src/visual_pages/serve.rs).
/// gxserver decides what it means: a v1 coordinator's thread page opens read-only, because its
/// answers would go to the thread and not to the coordinator the reader is talking to; a v2
/// coordinator's thread page takes answers and sends them straight to that thread
/// (CDXC:Coordinators 2026-12-08 in server/src/visual_pages/thread_answers.rs).
pub const READ_ONLY_QUERY: &str = "gx-readonly=1";

fn read_only_url(url: &str) -> String {
    let separator = if url.contains('?') { '&' } else { '?' };
    format!("{url}{separator}{READ_ONLY_QUERY}")
}

/// A Q-tag link's click (`#gx-question=Q80`, `transcript/open_questions.rs`): the latest form or
/// page that asked the tag, answered or not.
///
/// CDXC:SessionChat 2026-11-05 DECISION:
/// User: "clicking Q1289 even tho the question is right there infront of me takes me up to the first time this q was asked ... shouldn't jump me up there". A tag pill on the question it names (`;here`, `HERE_SUFFIX`) never scrolls: the desktop and the phone open the Reply popover for that question instead, so the reader can answer in their own words. A tag pill elsewhere (a later message, the composer) goes to the newest reply that asks the tag: a one-click question asked again in the same words is one form, whose asker keeps the reply that first asked it, so the newest reply holding it is looked up here.
pub fn jump_to_tag(state: &mut ChatState, context: &ChatContext, tag: &str) -> Vec<Effect> {
    // A tag a work item asks is shown in the Work panel (`show`'s decision: nothing scrolls).
    if crate::extras::work_cards::card_tags(state).contains(&tag.to_uppercase()) {
        if let Some(key) = crate::extras::work_cards::ask_key_of_tag(state, tag) {
            return crate::extras::coordinator_board::focus_row(state, &key);
        }
    }
    if let Some((_, form_id)) = newest_one_click_ask(state, tag) {
        return show(state, context, &form_id);
    }
    let Some(asker) = tag_target(&state.transcript_view.askers, tag).cloned() else {
        return vec![Effect::Toast {
            level: "info".to_string(),
            message: "Question not loaded. Scroll up to load older messages, then try again."
                .to_string(),
        }];
    };
    show(state, context, &asker.id)
}

/// The newest reply asking `tag` as a one-click question, with that question's form id, when it is
/// newer than the reply of the tag's latest asker.
pub(crate) fn newest_one_click_ask(state: &ChatState, tag: &str) -> Option<(String, String)> {
    use crate::transcript::inline_answers::{inline_questions, ANSWER_SCHEME};
    let asker = tag_target(&state.transcript_view.askers, tag);
    for message in state.messages.composed.iter().rev() {
        if asker.is_some_and(|asker| asker.message_id == message.id) {
            return None;
        }
        if message.role != ghostex_gx_protocol::ChatRole::Assistant {
            continue;
        }
        let prose = crate::transcript::prose::prose_markdown(&message.blocks);
        if !prose.contains(ANSWER_SCHEME) {
            continue;
        }
        if let Some(question) = inline_questions(&prose)
            .into_iter()
            .find(|question| question.tag.eq_ignore_ascii_case(tag))
        {
            return Some((message.id.clone(), question.form().id));
        }
    }
    None
}

#[cfg(test)]
pub(crate) fn newest_one_click_ask_for_test(
    state: &ChatState,
    tag: &str,
) -> Option<(String, String)> {
    newest_one_click_ask(state, tag)
}

/// Scrolls to the row holding `message_id` and flashes `target` there; false when no row holds it.
pub(crate) fn jump_to_row(
    state: &mut ChatState,
    context: &ChatContext,
    message_id: &str,
    target: &str,
    question: Option<String>,
) -> bool {
    let rows = crate::transcript::rows(state, context);
    let Some(item) = crate::composer::files_links::row_of(&rows, message_id, None) else {
        return false;
    };
    let revision = state
        .questions
        .open_questions
        .jump
        .as_ref()
        .map_or(1, |jump| jump.revision + 1);
    let open_questions = &mut state.questions.open_questions;
    open_questions.last = Some(target.to_string());
    open_questions.jump = Some(OpenQuestionJump {
        revision,
        item,
        target: target.to_string(),
        question,
    });
    state.core.request_publish();
    true
}

/// The tag a Markdown link names, when it is a Q-tag link (`#gx-question=Q80;open`).
pub fn link_tag(href: &str) -> Option<&str> {
    href.trim()
        .strip_prefix(crate::transcript::open_questions::QUESTION_LINK_PREFIX)
        .map(|rest| rest.split(';').next().unwrap_or_default().trim())
        .filter(|tag| !tag.is_empty())
}
