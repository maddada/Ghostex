//! The list's groups and rows.

use super::*;

/// The list's two groups: what waits on the reader (Unanswered, then those put off For later), and
/// everything else.
///
/// CDXC:SessionChat 2026-10-29 DECISION:
/// User, of the Chat Resources list: "show 12 here when first opened please. and don't split pages from answered from withdrawn, just different icon or icon color is enough. Just split unanswered from the others". The list has two groups only: Unanswered (the waiting questions, then the For later ones, which still need an answer and carry their own marker and button) and "Earlier", every answered form, page, chart and withdrawn question in one list, newest first, told apart by the row's icon and `status` (a withdrawn row's icon is dimmed). "Earlier" has no header while nothing is unanswered. The first page is 12 rows (`LIST_PAGE`). Supersedes the 2026-10-27 sections (Unanswered, For later, Answered, Withdrawn, Pages, Charts).
///
/// CDXC:SessionChat 2026-12-24 DECISION:
/// User, of a coordinator's list: "why do i see split between worker pages and the main pages?" A page a thread posted is listed with all the others, by its time, with the thread's name on its row. Supersedes the coordinator's Worker pages group (2026-10-30).
const GROUPS: [(&str, &str); 2] = [("unanswered", "Unanswered"), ("earlier", "Earlier")];

/// The list status of a page that only waited to be seen and is done with: marked Seen in the
/// Inbox (or Archived before 2026-11-25), or seen on the page. The renderers draw it in the
/// answered rows' green with the word "Seen" (desktop `questions_list.rs`, phone `ChatPills.tsx`).
///
/// CDXC:Coordinators 2026-11-25 DECISION:
/// User, of pages cleared from the Inbox: "pages go in resources pill in chat box already marked
/// green thats all i need". A cleared seen-only page read Canceled in grey and was listed twice
/// (its asker row and a plain page row from the content scan); it now reads Seen in green, once.
pub const SEEN_STATUS: &str = "seen";

/// The pill's list: every form, page and chart in its group, all kinds, newest first.
///
/// CDXC:SessionChat 2026-12-24 DECISION:
/// User, of the Chat Resources list: "why do i see these sorted the wrong way". Both groups read newest first, by the time each row shows (`at_ms`): the waiting questions, then the For later ones, then everything else. Supersedes Unanswered's oldest first (2026-10-30, Q190).
pub fn list(state: &ChatState, context: &ChatContext) -> Vec<QuestionListSection> {
    list_rows(state, context, true)
}

/// `list`, with each row's time fields only when `labels` asks for them.
pub(super) fn list_rows(
    state: &ChatState,
    context: &ChatContext,
    labels: bool,
) -> Vec<QuestionListSection> {
    let waiting: std::collections::HashSet<&str> = waiting(state)
        .into_iter()
        .map(|asker| asker.id.as_str())
        .collect();
    let later = crate::questions::later::later_ids_at(state, context.now_millis());
    let removed = crate::questions::later::removed_ids(state);
    let opened = crate::questions::later::opened_page_ids(state);
    let on_the_way: Vec<String> = answers_on_the_way(state)
        .into_iter()
        .map(|answers| answers.page_id)
        .collect();
    let (settled_forms, settled_pages) = settled_by_index(state);
    let mut placed: Vec<(Option<i64>, usize, QuestionListRow)> = state
        .transcript_view
        .askers
        .iter()
        .enumerate()
        .filter_map(|(index, asker)| {
            let settled = match asker.kind {
                AskerKind::Form => &settled_forms,
                AskerKind::Page => &settled_pages,
            };
            let withdrawn = settled.get(asker.id.as_str()) == Some(&"withdrawn");
            let status = status_of(
                asker,
                &waiting,
                &later,
                &removed,
                &opened,
                &on_the_way,
                withdrawn,
            )?;
            let mut row = list_row(asker, context, labels);
            row.status = if status == "canceled" && over_because(state, &asker.id).is_some() {
                "withdrawn".to_string()
            } else {
                status.to_string()
            };
            row.thread = thread_of(state, asker.kind == AskerKind::Page, &asker.id);
            Some((asker.at, index, row))
        })
        .collect();
    let askers = state.transcript_view.askers.len();
    // A page that waits to be seen (`awaitsSeen`, no questions) is an asker, listed above with where
    // it stands, and also a page that asks nothing to the content scan (`questions::content`), which
    // listed it a second time as a plain page. Each page is listed once: the asker's row wins.
    let listed: std::collections::HashSet<String> = placed
        .iter()
        .filter(|(_, _, row)| row.kind == "page")
        .map(|(_, _, row)| row.id.clone())
        .collect();
    for (index, item) in state.questions.content.items.iter().enumerate() {
        if item.kind == crate::transcript::question_forms::ContentKind::Page
            && listed.contains(item.id.as_str())
        {
            continue;
        }
        let mut row = content_row(item, context, labels);
        row.status = "other".to_string();
        row.thread = thread_of(state, row.kind == "page", &item.id);
        placed.push((item.at, askers + index, row));
    }
    // What the whole conversation held beyond the loaded rows (the session's resource index), and
    // the pages the coordinator's threads posted.
    let entries = indexed_entries(state);
    let cards = crate::extras::work_cards::card_tags(state);
    let answered_pages = &state.extras.panels.answered_page_ids;
    for entry in index_only(state, &entries) {
        let mut status = indexed_status(entry, &later, &removed, &cards, answered_pages);
        // Answers sent from the modal wait in the queue: the form reads answered at once.
        if status == "waiting" && on_the_way.contains(&entry.id) {
            status = "answered".to_string();
        }
        if status == "waiting" && entry.seen_only() {
            status = look_status(&entry.id, &opened).to_string();
        }
        // A page still open in its thread's own chat waits there, not on this chat's reader: the
        // Inbox does not list it here either (`indexed_waiting_at`).
        if entry.thread.is_some() && matches!(status.as_str(), "waiting" | "later") {
            status = "other".to_string();
        }
        placed.push((entry.at_ms, 0, indexed_row(entry, status, context, labels)));
    }
    // Newest first; a row the transcript gave no time sorts by its place.
    placed.sort_by(|(a_at, a_index, _), (b_at, b_index, _)| {
        b_at.cmp(a_at).then(b_index.cmp(a_index))
    });
    // Waiting first, then the put-off ones, each newest first as `placed` is.
    let (mut waiting_rows, mut later_rows, mut earlier) = (Vec::new(), Vec::new(), Vec::new());
    for (_, _, row) in placed {
        match row.status.as_str() {
            "waiting" => waiting_rows.push(row),
            "later" => later_rows.push(row),
            _ => earlier.push(row),
        }
    }
    let mut unanswered = waiting_rows;
    unanswered.append(&mut later_rows);
    GROUPS
        .iter()
        .zip([unanswered, earlier])
        .filter_map(|((id, title), rows)| {
            (!rows.is_empty()).then(|| QuestionListSection {
                id: id.to_string(),
                title: title.to_string(),
                count: rows.len() as u32,
                rows,
                remaining: 0,
            })
        })
        .collect()
}

/// The thread that posted a loaded page, by the session's index: the reply that shows it does not
/// say. Empty for a form, a chart or the chat's own page.
fn thread_of(state: &ChatState, page: bool, id: &str) -> String {
    page.then(|| {
        state
            .session
            .resource_index
            .view()
            .page_by_id_ignore_ascii_case(id)
    })
    .flatten()
    .and_then(|entry| entry.from_thread.as_ref().or(entry.thread.as_ref()))
    .map(|thread| thread.title.clone())
    .unwrap_or_default()
}

fn age_of(at: Option<i64>, context: &ChatContext) -> String {
    at.map_or_else(String::new, |at| {
        crate::transcript::message_time::age_label(context.now_millis(), at)
    })
}

/// A row's `time`, `age` and `time_title`, all read from when it was asked; empty without `labels`.
pub(super) fn time_fields(
    at: Option<i64>,
    context: &ChatContext,
    labels: bool,
) -> (String, String, String) {
    if !labels {
        return Default::default();
    }
    let time = crate::transcript::message_time::message_time(at, context);
    (
        time["label"].as_str().unwrap_or_default().to_string(),
        age_of(at, context),
        time["title"].as_str().unwrap_or_default().to_string(),
    )
}

/// Fills the time fields of a row listed without them (`list_rows`), exactly as listing it with
/// them would have.
pub(super) fn label_row(row: &mut QuestionListRow, context: &ChatContext) {
    (row.time, row.age, row.time_title) = time_fields(row.at_ms, context, true);
}

fn list_row(asker: &Asker, context: &ChatContext, labels: bool) -> QuestionListRow {
    let (time, age, time_title) = time_fields(asker.at, context, labels);
    let title = if asker.title.is_empty() {
        match asker.kind {
            AskerKind::Form => "Ghostex form".to_string(),
            AskerKind::Page => "Live page".to_string(),
        }
    } else {
        plain_words(&asker.title)
    };
    QuestionListRow {
        id: asker.id.clone(),
        kind: match asker.kind {
            AskerKind::Form => "form",
            AskerKind::Page => "page",
        }
        .to_string(),
        title,
        status: String::new(),
        tags: asker.tags.clone(),
        time,
        age,
        at_ms: asker.at,
        time_title,
        thread: String::new(),
        starred: false,
    }
}

fn content_row(
    item: &crate::questions::content::ContentItem,
    context: &ChatContext,
    labels: bool,
) -> QuestionListRow {
    use crate::transcript::question_forms::ContentKind;
    let (time, age, time_title) = time_fields(item.at, context, labels);
    let (kind, fallback) = match item.kind {
        ContentKind::Chart => ("chart", "Ghostex visual"),
        _ => ("page", "Live page"),
    };
    QuestionListRow {
        id: item.id.clone(),
        kind: kind.to_string(),
        title: if item.title.is_empty() {
            fallback.to_string()
        } else {
            plain_words(&item.title)
        },
        status: String::new(),
        tags: Vec::new(),
        time,
        age,
        at_ms: item.at,
        time_title,
        thread: String::new(),
        starred: false,
    }
}

#[cfg(test)]
mod paged_labels_tests {
    use super::*;
    use crate::transcript::open_questions::{Asker, AskerKind};

    /// What `project` showed before it listed rows without their time fields: every row listed with
    /// them, then filtered and paged.
    fn sections_listed_whole(
        state: &ChatState,
        context: &ChatContext,
    ) -> (Vec<QuestionListSection>, u32) {
        let filter = state.questions.open_questions.filter.as_str();
        let mut sections = Vec::new();
        for mut section in list(state, context) {
            section
                .rows
                .retain(|row| filter_shows(filter, &row.kind, row.starred));
            if !section.rows.is_empty() {
                section.count = section.rows.len() as u32;
                sections.push(section);
            }
        }
        let (mut sections, remaining) =
            page_sections(sections, state.questions.open_questions.pages);
        if sections.len() == 1 {
            sections[0].title.clear();
        }
        (sections, remaining)
    }

    #[test]
    fn an_index_that_changes_in_place_is_read_again() {
        let entry = |status: &str| serde_json::json!({"id": "r1", "kind": "form", "title": "One", "atMs": 5, "status": status, "offset": 1});
        let mut state = ChatState::default();
        *state.session.resource_index = vec![entry("answered")].into();
        assert_eq!(project(&state, &ChatContext::default()).count, 0);
        *state.session.resource_index = vec![entry("waiting")].into();
        assert_eq!(project(&state, &ChatContext::default()).count, 1);
        *state.session.resource_index = vec![entry("answered")].into();
        assert_eq!(project(&state, &ChatContext::default()).count, 0);
        state.session.resource_index.clear();
        assert_eq!(project(&state, &ChatContext::default()).total, 0);
    }

    #[test]
    fn the_paged_list_reads_exactly_as_listing_every_row_with_its_time_would() {
        let now = 1_762_300_000_000_i64;
        let kinds = ["form", "page", "chart"];
        let mut state = ChatState::default();
        *state.session.resource_index = (0..120)
            .map(|n| {
                serde_json::json!({
                    "id": format!("r{n}"),
                    "kind": kinds[n as usize % 3],
                    "title": format!("Resource **{n}**"),
                    "atMs": now - n * 3_600_000,
                    "status": if n % 7 == 0 { "waiting" } else { "answered" },
                    "offset": n * 10,
                })
            })
            .collect();
        for n in 0..6 {
            state.transcript_view.askers.push(Asker {
                id: format!("a{n}"),
                kind: if n % 2 == 0 {
                    AskerKind::Form
                } else {
                    AskerKind::Page
                },
                message_id: format!("m-a{n}"),
                tags: vec![format!("Q-a{n}")],
                answered: n % 3 == 0,
                obsolete: false,
                withdrawn: Vec::new(),
                keys: Vec::new(),
                skipped: Vec::new(),
                superseded: Vec::new(),
                inherited: false,
                seen_only: false,
                source: None,
                replaced: false,
                prints: Vec::new(),
                rounds: Vec::new(),
                outside_answerers: Vec::new(),
                outside_answered_at: None,
                said: Vec::new(),
                title: format!("Asked {n}"),
                at: Some(now - n * 60_000),
            });
        }
        *state.session.later_question_ids = vec!["a1".to_string(), "r14".to_string()];
        let context = ChatContext {
            now_ms: now as f64,
            utc_offset_minutes: 240,
            ..Default::default()
        };
        for (filter, pages) in [("", 0), ("", 2), ("page", 0), ("form", 1), ("chart", 0)] {
            state.questions.open_questions.filter = filter.to_string();
            state.questions.open_questions.pages = pages;
            let projected = project(&state, &context);
            let (sections, remaining) = sections_listed_whole(&state, &context);
            assert_eq!(
                projected.sections, sections,
                "filter {filter:?}, pages {pages}"
            );
            assert_eq!(projected.remaining, remaining);
            assert!(projected
                .sections
                .iter()
                .flat_map(|section| &section.rows)
                .all(|row| !row.time.is_empty() && !row.time_title.is_empty()));
        }
    }
}
