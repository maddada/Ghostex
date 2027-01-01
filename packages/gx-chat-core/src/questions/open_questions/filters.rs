//! The list's filters, its search and its pages of rows.

use super::*;

/// The Starred filter (`questions::later::starred_page_ids`), listed after All while a page is
/// starred (or while it is the picked filter), so the dropdown is as it was in a chat with none.
pub(super) const STARRED_FILTER: (&str, &str) = ("starred", "Starred");

pub(super) const FILTERS: [(&str, &str); 4] = [
    ("all", "All"),
    ("html", "Pages"),
    ("qa", "Forms"),
    ("charts", "Visuals"),
];

/// Whether the filter `filter` shows a row of kind `kind` (`form`, `page`, `chart`); `starred`
/// says the row is a starred page.
pub(super) fn filter_shows(filter: &str, kind: &str, starred: bool) -> bool {
    match filter {
        "starred" => starred,
        "html" => kind == "page",
        "qa" => kind == "form",
        "charts" => kind == "chart",
        _ => true,
    }
}

/// How many rows of the long group the list shows before "Show all" (user, 2026-10-29: "show 12 here
/// when first opened please"; 2026-11-10: the newest 30 per group, then one quiet "Show all N" row that
/// loads the rest, after a chat showed 867 resources).
pub const LIST_PAGE: usize = 30;

/// `pages` once "Show all" was asked: more than any list has rows, so nothing is left out.
const ALL_PAGES: u32 = 1_000_000;

/// The group whose rows are always all listed: what waits on the reader (waiting and For later),
/// which is few, and which the cards and the phone's flags read whole.
pub(super) fn always_whole(section: &str) -> bool {
    section == "unanswered"
}

/// The list paged: Unanswered and For later whole, then each other group's rows up to `pages` pages
/// of `LIST_PAGE` (page 0 is the first), the rest left out. A section keeps
/// its `count` (the full total) even when its rows are cut. Returns the sections and how many rows
/// were left out.
///
/// CDXC:SessionChat 2026-10-28 DECISION:
/// User, of a chat with 356 resources: "make this not show all those resources like this, make it show just 1 scroll worth then i need to click show more to load 1 more page of them then scrolling to the bottom loads more (to make that thing lighter)". The panel builds one page of rows, then a Show more row adds a page, and after that click scrolling to the bottom adds the next by itself (`questionListMore`); changing the filter starts again from one page. Counts stay the full totals. Since 2027-01-01 closing the panel keeps what it showed (the DECISION on `reset_pages`).
pub fn page_sections(
    sections: Vec<QuestionListSection>,
    pages: u32,
) -> (Vec<QuestionListSection>, u32) {
    let budget = (pages as usize + 1).saturating_mul(LIST_PAGE);
    let mut left_out = 0usize;
    let paged = sections
        .into_iter()
        .map(|mut section| {
            if !always_whole(&section.id) {
                let keep = section.rows.len().min(budget);
                left_out += section.rows.len() - keep;
                section.remaining = (section.rows.len() - keep) as u32;
                section.rows.truncate(keep);
            }
            section
        })
        .collect();
    (paged, left_out as u32)
}

/// `questionListMore`: "Show all", the list shows every row.
pub fn more(state: &mut ChatState) {
    state.questions.open_questions.pages = ALL_PAGES;
    state.core.request_publish();
}

/// `questionListReset`: back to the first page, with nothing searched. Phone apps from before
/// 2027-01-01 send it when the panel closes.
///
/// CDXC:SessionChat 2027-01-01 DECISION:
/// User: "for resources dropdown that we have please make it rememebr where i was in the scroll and what i had typed there and indicate what i last opened so i can scroll through and look at live pages easily there", then picked "A. The Resources list remembers". Closing the list keeps its search words, its "Show all" and its place, and the row last opened from it (or stepped to with a page's Previous and Next, `step_page`) is marked. This supersedes closing starting over from one page (2026-10-28).
pub fn reset_pages(state: &mut ChatState) {
    let list = &mut state.questions.open_questions;
    if list.pages != 0 || !list.query.is_empty() {
        list.pages = 0;
        list.query.clear();
        state.core.request_publish();
    }
}

/// `questionListSearch {text}`: the list shows only the rows that match, from its first page.
///
/// CDXC:SessionChat 2026-12-24 DECISION:
/// User, of the Chat Resources list: "we need also a search field i think at the top there that i type in and it filters as fast as possible (prefereably instantly) in the restults shown there". Every key press filters the rows kept by [`project_with`], under the picked filter; nothing is read again or asked of gxserver.
pub fn search(state: &mut ChatState, text: &str) {
    let list = &mut state.questions.open_questions;
    if list.query != text {
        list.query = text.to_string();
        list.pages = 0;
        state.core.request_publish();
    }
}

/// Whether `row` holds every one of `words` (lowercase) in its title, the name of the thread that
/// posted it or its question tags.
pub(super) fn row_matches(row: &QuestionListRow, words: &[String]) -> bool {
    if words.is_empty() {
        return true;
    }
    let title = row.title.to_lowercase();
    let thread = row.thread.to_lowercase();
    words.iter().all(|word| {
        title.contains(word)
            || thread.contains(word)
            || row.tags.iter().any(|tag| tag.to_lowercase() == *word)
    })
}

/// `questionListFilter {filter}`: the list shows what the filter picks, from its first page.
pub fn pick_filter(state: &mut ChatState, filter: &str) {
    let known = FILTERS.iter().any(|(id, _)| *id == filter) || filter == STARRED_FILTER.0;
    let filter = if known && filter != "all" {
        filter.to_string()
    } else {
        String::new()
    };
    if state.questions.open_questions.filter != filter {
        state.questions.open_questions.filter = filter;
        state.questions.open_questions.pages = 0;
        state.core.request_publish();
    }
}
