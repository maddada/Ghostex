//! Builds the pill and the list, and keeps them until something on them changes.

use super::*;

/// Everything [`list_rows`] reads, kept beside the list it built (`document::AssembleCache`).
///
/// CDXC:SessionChat 2026-11-09 WHY:
/// User: "ghostex app gets slower with time until it becomes super slow". Every event of the Main Coordinator chat listed its ~1,300 forms, pages and charts again for the ? pill and the Resources panel, a fifth of an idle event, though the list only moves with the questions themselves. The rows without their time fields read no clock, so they are kept while what they are built from is equal; the page shown is cut from them and given its time fields on every event, as before.
#[derive(Clone, Debug, PartialEq)]
pub struct ListInputs {
    pub(super) askers: Stamped<Vec<Asker>>,
    pub(super) questions: crate::questions::forms::QuestionsInputs,
    pub(super) content: Stamped<Vec<crate::questions::content::ContentItem>>,
    pub(super) queue_prompts: Stamped<Option<Vec<serde_json::Value>>>,
    pub(super) resource_index: Stamped<crate::questions::resource_index::ResourceIndex>,
    pub(super) later_question_ids: Stamped<Vec<String>>,
    later_question_until: std::collections::BTreeMap<String, i64>,
    expired_snoozes: usize,
    removed_question_ids: Stamped<Vec<String>>,
    /// The status pages the reader opened (`look_status`); the ones opened here and not confirmed
    /// yet are in `questions`.
    pub(super) opened_page_ids: Vec<String>,
    /// The tags work items ask, which take a question off the list (`waiting`); read from the
    /// coordinator threads, so a work item that starts or stops asking a tag lists the rows again.
    pub(super) card_tags: crate::questions::forms::CardTags,
    /// Pages reported `answered: true` by `readVisualPageSource` (`PanelsState::answered_page_ids`).
    pub(super) answered_page_ids: std::collections::BTreeSet<String>,
    pub(super) pending_page_withdrawals:
        std::collections::BTreeMap<String, crate::state::PendingPageWithdrawal>,
    pub(super) pending_page_updates:
        std::collections::BTreeMap<String, crate::state::PendingPageUpdate>,
}

fn expired_snoozes_at(state: &ChatState, now_ms: i64) -> usize {
    if now_ms <= 0 {
        return 0;
    }
    state
        .session
        .later_question_until
        .values()
        .filter(|until| **until <= now_ms)
        .count()
}

impl ListInputs {
    fn of(state: &ChatState, now_ms: i64) -> Self {
        Self {
            askers: state.transcript_view.askers.clone(),
            questions: crate::questions::forms::QuestionsInputs::of(&state.questions),
            content: state.questions.content.items.clone(),
            queue_prompts: state.session.queue_prompts.clone(),
            resource_index: state.session.resource_index.clone(),
            later_question_ids: state.session.later_question_ids.clone(),
            later_question_until: state.session.later_question_until.clone(),
            expired_snoozes: expired_snoozes_at(state, now_ms),
            removed_question_ids: state.session.removed_question_ids.clone(),
            opened_page_ids: state.session.opened_page_ids.to_vec(),
            card_tags: crate::questions::forms::CardTags::of(state),
            answered_page_ids: state.extras.panels.answered_page_ids.clone(),
            pending_page_withdrawals: state.extras.panels.pending_page_withdrawals.clone(),
            pending_page_updates: state.extras.panels.pending_page_updates.clone(),
        }
    }

    /// By stamp where it can, by value where a stamp moved ([`Stamped::same_as`]).
    pub(super) fn matches(&mut self, state: &ChatState, now_ms: i64) -> bool {
        // CDXC:SessionChat 2026-11-11 WHY: every input is named (no `..`), so one added to this
        // struct fails the build here until it is compared below too: a kept part checked on fewer
        // inputs than it was built from would serve a stale value.
        let Self {
            askers,
            questions,
            content,
            queue_prompts,
            resource_index,
            later_question_ids,
            later_question_until,
            expired_snoozes,
            removed_question_ids,
            opened_page_ids,
            card_tags,
            answered_page_ids,
            pending_page_withdrawals,
            pending_page_updates,
        } = self;
        card_tags.matches(state)
            && *answered_page_ids == state.extras.panels.answered_page_ids
            && *pending_page_withdrawals == state.extras.panels.pending_page_withdrawals
            && *pending_page_updates == state.extras.panels.pending_page_updates
            && askers.same_as(&state.transcript_view.askers)
            && questions.matches(&state.questions)
            && content.same_as(&state.questions.content.items)
            && queue_prompts.same_as(&state.session.queue_prompts)
            && resource_index.same_as(&state.session.resource_index)
            && later_question_ids.same_as(&state.session.later_question_ids)
            && *later_question_until == state.session.later_question_until
            && *expired_snoozes == expired_snoozes_at(state, now_ms)
            && removed_question_ids.same_as(&state.session.removed_question_ids)
            && opened_page_ids[..] == state.session.opened_page_ids[..]
    }
}

/// Summary counts derived purely from [`ListInputs`] so [`project_with`] skips rescanning
/// `resource_index` and `all` on cache hits.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeptOpenSummary {
    /// Loaded unanswered questions plus older index-only waiting questions (before `asks`).
    pub form_page_count: usize,
    /// `?` pill count (older waiting entries that are neither `"form"` nor `"page"`).
    pub pill_count: u32,
    /// Newest waiting form or page (`(at_ms, id)`), matching `open.last()` fallback to
    /// `older_entries.max_by_key`.
    pub newest_form: Option<(Option<i64>, String)>,
    /// Total rows across all sections.
    pub total: u32,
    /// Number of rows with `status == "later"`.
    pub later_count: usize,
    /// Counts matching [`FILTERS`]: `[all, html, qa, charts]`.
    pub filter_counts: [u32; 4],
}

/// A kept unlabelled list, its derived summary, and the inputs they were built from.
pub type KeptList = (
    ListInputs,
    std::sync::Arc<Vec<QuestionListSection>>,
    KeptOpenSummary,
);

/// How many work item questions and to-dos the Inbox lists (`dock` is `extras::work_cards::dock`'s value): one
/// that points at a Live page still open there is only the page's row.
pub fn inbox_asks(dock: &serde_json::Value) -> usize {
    dock["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| row["kind"] == "ask" && row["needs"] == true && row["settled"] != true)
        .count()
}

/// The document's `openQuestions`.
pub fn project(state: &ChatState, context: &ChatContext) -> OpenQuestions {
    let asks = crate::extras::work_cards::open_asks(state, context);
    let inbox_asks = asks.len();
    project_with(state, context, &mut None, &asks, inbox_asks)
}

/// [`project`], listing the rows again only when what they are built from changed.
///
/// A coordinator's open work item asks (`extras::work_cards`) count as unanswered questions too:
/// the pill shows while one waits, and its newest one is `newest` when it is newer than every form
/// and page (the user's 2026-11-10 decision there). `inbox_asks` is how many of them the Inbox
/// lists ([`inbox_asks`]), which is what the header's count adds, so the two always agree.
pub fn project_with(
    state: &ChatState,
    context: &ChatContext,
    kept: &mut Option<KeptList>,
    asks: &[crate::extras::work_cards::OpenAsk],
    inbox_asks: usize,
) -> OpenQuestions {
    let now_ms = context.now_millis();
    let filter = state.questions.open_questions.filter.as_str();
    /*
    CDXC:SessionChat 2026-11-04 WHY:
    This runs on every chat event (each streamed token) to learn whether the document changed, and it listed every form, page and chart with its time labels and copied each row twice to keep the first page: on a coordinator chat with hundreds of them that was the chat worker's main cost while a visible chat streamed (issues-1027/macos-perf). Rows are listed without their time fields, moved rather than copied, and only the rows on the page get their time fields (`label_row`), which reads them exactly as listing them would.
    */
    let reused = kept.as_mut().and_then(|(inputs, all, summary)| {
        inputs
            .matches(state, now_ms)
            .then(|| (std::sync::Arc::clone(all), summary.clone()))
    });
    let (all, summary_data) = match reused {
        Some(pair) => pair,
        None => {
            // A page that asks nothing waits for a look, not an answer (`UNREAD_STATUS`).
            let open: Vec<&Asker> = unanswered_at(state, now_ms)
                .into_iter()
                .filter(|asker| !asker.seen_only)
                .collect();
            // The loaded rows' unanswered questions, plus the ones older than what the chat has
            // loaded, plus the coordinator's open asks.
            let entries = indexed_entries(state);
            let older_entries: Vec<&ResourceEntry> = indexed_waiting_at(state, &entries, now_ms)
                .into_iter()
                .filter(|entry| !entry.seen_only())
                .collect();
            let form_page_count = open.len() + older_entries.len();
            // Every unanswered form and page (loaded or older than the loaded rows) and every
            // coordinator open ask waits in the dock above the chat box (`extras::work_cards::dock`),
            // so the ? pill counts only anything the dock cannot show (none for forms and pages),
            // and nothing is counted in two places (the user's "This is a mess man ... wtf is this?",
            // 2026-11-10).
            let pill_count = older_entries
                .iter()
                .filter(|entry| !matches!(entry.kind.as_str(), "form" | "page"))
                .count() as u32;
            let newest_form = open
                .last()
                .map(|asker| (asker.at, asker.id.clone()))
                .or_else(|| {
                    older_entries
                        .iter()
                        .max_by_key(|entry| entry.at_ms.unwrap_or(i64::MIN))
                        .map(|entry| (entry.at_ms, entry.id.clone()))
                });
            let all = std::sync::Arc::new(list_rows(state, context, false));
            let mut total = 0u32;
            let mut later_count = 0usize;
            let mut filter_counts = [0u32; 4];
            for section in all.iter() {
                total += section.count;
                for row in &section.rows {
                    if row.status == "later" {
                        later_count += 1;
                    }
                    filter_counts[0] += 1;
                    match row.kind.as_str() {
                        "page" => filter_counts[1] += 1,
                        "form" => filter_counts[2] += 1,
                        "chart" => filter_counts[3] += 1,
                        _ => {}
                    }
                }
            }
            let summary_data = KeptOpenSummary {
                form_page_count,
                pill_count,
                newest_form,
                total,
                later_count,
                filter_counts,
            };
            *kept = Some((
                ListInputs::of(state, now_ms),
                std::sync::Arc::clone(&all),
                summary_data.clone(),
            ));
            (all, summary_data)
        }
    };
    let count = (summary_data.form_page_count + inbox_asks) as u32;
    // A question of the saved copy may be answered by now (`extras/saved_copy.rs`).
    let pill_count = if crate::extras::saved_copy::unconfirmed(state) {
        0
    } else {
        summary_data.pill_count
    };
    let total = summary_data.total;
    let later = summary_data.later_count;
    let summary = [
        Some(format!("{count} unanswered")),
        (later > 0).then(|| format!("{later} for later")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" \u{b7} ");
    // The starred pages: marked on their rows and listed by the Starred filter, on top of the
    // kept rows, so a star never lists the rows again.
    let stars = crate::questions::later::starred_page_ids(state);
    let starred = |row: &QuestionListRow| row.kind == "page" && stars.contains(&row.id);
    let starred_count = if stars.is_empty() {
        0
    } else {
        all.iter()
            .flat_map(|section| &section.rows)
            .filter(|row| starred(row))
            .count()
    };
    let mut kinds: Vec<(&str, &str)> = FILTERS.to_vec();
    if starred_count > 0 || filter == STARRED_FILTER.0 {
        kinds.insert(1, STARRED_FILTER);
    }
    let filters = kinds
        .iter()
        .map(|(id, label)| QuestionListFilter {
            id: id.to_string(),
            label: label.to_string(),
            count: match *id {
                "starred" => starred_count as u32,
                "all" => summary_data.filter_counts[0],
                "html" => summary_data.filter_counts[1],
                "qa" => summary_data.filter_counts[2],
                "charts" => summary_data.filter_counts[3],
                _ => 0,
            },
        })
        .collect();
    // `page_sections` over the filtered sections, copying only the rows the page keeps.
    let budget = (state.questions.open_questions.pages as usize + 1) * LIST_PAGE;
    let query = state.questions.open_questions.query.as_str();
    let words: Vec<String> = query
        .to_lowercase()
        .split_whitespace()
        .map(str::to_string)
        .collect();
    let is_all_filter = words.is_empty() && !matches!(filter, "starred" | "html" | "qa" | "charts");
    let mut remaining = 0u32;
    let mut sections: Vec<QuestionListSection> = all
        .iter()
        .filter_map(|section| {
            let whole = always_whole(&section.id);
            let (count, rows) = if is_all_filter {
                let count = section.rows.len();
                if count == 0 {
                    return None;
                }
                let keep = if whole { count } else { count.min(budget) };
                let rows = section.rows[..keep]
                    .iter()
                    .map(|row| QuestionListRow {
                        starred: starred(row),
                        ..row.clone()
                    })
                    .collect();
                (count, rows)
            } else {
                let mut count = 0usize;
                let mut rows = Vec::new();
                for row in &section.rows {
                    let is_starred = starred(row);
                    if !filter_shows(filter, &row.kind, is_starred) || !row_matches(row, &words) {
                        continue;
                    }
                    count += 1;
                    if whole || rows.len() < budget {
                        rows.push(QuestionListRow {
                            starred: is_starred,
                            ..row.clone()
                        });
                    }
                }
                if count == 0 {
                    return None;
                }
                (count, rows)
            };
            let keep = rows.len();
            remaining += (count - keep) as u32;
            Some(QuestionListSection {
                id: section.id.clone(),
                title: section.title.clone(),
                count: count as u32,
                rows,
                remaining: (count - keep) as u32,
            })
        })
        .collect();
    // "Earlier" has a header only beside another group.
    for row in sections
        .iter_mut()
        .flat_map(|section| section.rows.iter_mut())
    {
        label_row(row, context);
    }
    if sections.len() == 1 {
        for section in &mut sections {
            section.title.clear();
        }
    }
    OpenQuestions {
        count,
        pill_count,
        text: "Previous question \u{2191}".to_string(),
        accessibility_label: match count {
            0 => "No unanswered questions".to_string(),
            1 => "1 unanswered question: go to it".to_string(),
            _ => format!("{count} unanswered questions: go to the previous one"),
        },
        newest: {
            let form = summary_data
                .newest_form
                .as_ref()
                .map(|(at, id)| (*at, id.as_str()));
            let ask = asks.last();
            match (form, ask) {
                (Some((at, id)), Some(ask)) if at.is_some_and(|at| at > ask.at) => {
                    Some(id.to_string())
                }
                (_, Some(ask)) => Some(ask.key.clone()),
                (Some((_, id)), None) => Some(id.to_string()),
                (None, None) => None,
            }
        },
        jump: state.questions.open_questions.jump.clone(),
        total,
        summary,
        filters,
        filter: if filter.is_empty() {
            "all".to_string()
        } else {
            filter.to_string()
        },
        query: query.to_string(),
        sections,
        remaining,
        last_opened: state.questions.open_questions.last_opened.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pill_steps_back_from_the_newest_and_wraps() {
        assert_eq!(step(3, None), 2, "the first click goes to the newest");
        assert_eq!(step(3, Some(2)), 1);
        assert_eq!(step(3, Some(1)), 0);
        assert_eq!(
            step(3, Some(0)),
            2,
            "after the oldest it wraps to the newest"
        );
    }

    fn asker(id: &str, kind: AskerKind, at: Option<i64>) -> Asker {
        Asker {
            id: id.to_string(),
            kind,
            message_id: format!("m-{id}"),
            tags: vec![format!("Q-{id}")],
            answered: false,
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
            title: format!("About {id}"),
            at,
        }
    }

    fn section<'a>(pill: &'a OpenQuestions, id: &str) -> Vec<&'a str> {
        pill.sections
            .iter()
            .find(|section| section.id == id)
            .map(|section| section.rows.iter().map(|row| row.id.as_str()).collect())
            .unwrap_or_default()
    }

    /// The rows of `pill` with this `status`, across both groups, in the list's order.
    fn with_status<'a>(pill: &'a OpenQuestions, status: &str) -> Vec<&'a str> {
        pill.sections
            .iter()
            .flat_map(|section| &section.rows)
            .filter(|row| row.status == status)
            .map(|row| row.id.as_str())
            .collect()
    }

    fn pool_ids(state: &ChatState) -> Vec<String> {
        unanswered(state)
            .iter()
            .map(|asker| asker.id.clone())
            .collect()
    }

    /// A chat whose transcript holds one assistant message per asker, so a click can find the row.
    fn chat_asking(askers: Vec<Asker>) -> ChatState {
        let mut state = ChatState::default();
        for asker in &askers {
            state.messages.composed.push(
                serde_json::from_value(serde_json::json!({
                    "id": asker.message_id,
                    "role": "assistant",
                    "blocks": [{"type": "text", "text": "A question."}],
                    "timestamp": 1_700_000_000_000_i64,
                    "source": "claude",
                }))
                .unwrap(),
            );
        }
        *state.transcript_view.askers = askers;
        state
    }

    fn answered(id: &str, kind: AskerKind, at: i64) -> Asker {
        Asker {
            answered: true,
            ..asker(id, kind, Some(at))
        }
    }

    /// The question the last click went to.
    fn clicked(state: &mut ChatState) -> Option<String> {
        previous(state, &ChatContext::default());
        state.questions.open_questions.last.clone()
    }

    #[test]
    fn the_pill_steps_through_unanswered_questions_only() {
        let mut state = ChatState::default();
        let mut withdrawn = asker("gone", AskerKind::Page, Some(1_500));
        withdrawn.obsolete = true;
        state
            .transcript_view
            .askers
            .push(answered("done", AskerKind::Form, 1_000));
        state.transcript_view.askers.push(withdrawn);
        state
            .transcript_view
            .askers
            .push(asker("open", AskerKind::Form, Some(2_000)));
        assert_eq!(pool_ids(&state), ["open"]);
        assert_eq!(step(2, None), 1);
        assert_eq!(step(2, Some(1)), 0);
        assert_eq!(step(2, Some(0)), 1, "it wraps");
    }

    #[test]
    fn a_chat_with_only_answered_questions_has_no_pill() {
        let mut state = chat_asking(vec![
            answered("a", AskerKind::Form, 1_000),
            answered("b", AskerKind::Page, 2_000),
        ]);
        state.transcript_view.askers.push({
            let mut gone = asker("gone", AskerKind::Page, Some(3_000));
            gone.obsolete = true;
            gone
        });
        let pill = project(&state, &ChatContext::default());
        assert_eq!(
            pill.count, 0,
            "nothing waits, so the renderers hide the pill"
        );
        assert_eq!(pill.total, 3, "Resources still lists them all");
        assert_eq!(clicked(&mut state), None);
        assert!(state.questions.open_questions.jump.is_none());
    }

    #[test]
    fn the_index_settles_loaded_questions_whose_answer_is_outside_the_window() {
        let mut state = chat_asking(vec![
            asker("form", AskerKind::Form, Some(1_000)),
            asker("page", AskerKind::Page, Some(2_000)),
            asker("asked-again", AskerKind::Form, Some(3_000)),
        ]);
        *state.session.resource_index = vec![
            indexed("form", "form", "answered", 1_000),
            indexed("page", "page", "answered", 2_000),
            indexed("asked-again", "form", "withdrawn", 3_000),
        ]
        .into();
        // No form send state survives a reload, and no answer or withdrawal is in this window.
        assert!(state.questions.forms.is_empty());
        let pill = project(&state, &ChatContext::default());
        assert_eq!(pill.count, 0);
        assert_eq!(pill.total, 3);
        assert!(section(&pill, "unanswered").is_empty());
        assert_eq!(with_status(&pill, "answered"), vec!["page", "form"]);
        assert_eq!(with_status(&pill, "withdrawn"), vec!["asked-again"]);
        assert!(previous(&mut state, &ChatContext::default()).is_empty());
        assert!(state.questions.open_questions.jump.is_none());
    }

    #[test]
    fn a_counted_question_without_a_rendered_row_uses_its_indexed_offset() {
        let mut state = ChatState::default();
        state
            .transcript_view
            .askers
            .push(asker("old", AskerKind::Form, Some(1_000)));
        *state.session.resource_index = vec![indexed("old", "form", "waiting", 1_000)].into();
        assert_eq!(project(&state, &ChatContext::default()).count, 1);
        let effects = previous(&mut state, &ChatContext::default());
        assert!(
            !effects.is_empty(),
            "the click reads the form back for the popup"
        );
        assert!(state
            .questions
            .resource_modal
            .as_ref()
            .is_some_and(|modal| modal.id == "old" && modal.loading));
        assert!(state.questions.resource_go.is_none(), "nothing scrolls");
    }

    #[test]
    fn a_chat_where_only_for_later_questions_wait_has_no_pill() {
        let mut state = chat_asking(vec![
            answered("a", AskerKind::Form, 1_000),
            asker("later", AskerKind::Form, Some(2_000)),
        ]);
        crate::questions::later::set(&mut state, "later", true);
        let pill = project(&state, &ChatContext::default());
        assert_eq!(pill.count, 0);
        assert_eq!(pill.total, 2);
        assert_eq!(
            clicked(&mut state),
            None,
            "For later ones are reached from Resources"
        );
    }

    #[test]
    fn a_click_goes_only_to_the_unanswered_question_among_answered_and_for_later() {
        let mut state = chat_asking(vec![
            answered("a", AskerKind::Form, 1_000),
            asker("later", AskerKind::Form, Some(1_500)),
            asker("open", AskerKind::Form, Some(2_000)),
            answered("b", AskerKind::Page, 3_000),
        ]);
        crate::questions::later::set(&mut state, "later", true);
        let pill = project(&state, &ChatContext::default());
        assert_eq!(pill.count, 1);
        assert_eq!(clicked(&mut state).as_deref(), Some("open"));
        assert_eq!(
            clicked(&mut state).as_deref(),
            Some("open"),
            "the next click lands there again"
        );
        assert!(
            state.questions.open_questions.jump.is_none(),
            "nothing scrolls"
        );
    }

    #[test]
    fn the_pill_shows_while_a_question_is_unanswered() {
        let mut state = ChatState::default();
        state
            .transcript_view
            .askers
            .push(asker("form", AskerKind::Form, None));
        let pill = project(&state, &ChatContext::default());
        assert_eq!(pill.count, 1);
        assert_eq!(pill.total, 1);
        assert_eq!(pill.text, "Previous question \u{2191}");
    }

    #[test]
    fn the_for_later_button_marks_a_row_and_unmarks_it() {
        let mut state = ChatState::default();
        state
            .transcript_view
            .askers
            .push(asker("a", AskerKind::Form, Some(1_000)));
        let list = |state: &ChatState| project(state, &ChatContext::default());
        assert_eq!(section(&list(&state), "unanswered"), vec!["a"]);
        // The row's button sends `questionForLater {id, later: true}`: it shows at once.
        crate::questions::later::set(&mut state, "a", true);
        let pill = list(&state);
        // It stays in the Unanswered group, now marked For later.
        assert_eq!(section(&pill, "unanswered"), vec!["a"]);
        assert_eq!(with_status(&pill, "later"), vec!["a"]);
        assert!(with_status(&pill, "waiting").is_empty());
        assert_eq!(pill.count, 0, "a put-off question leaves the count");
        // "Not for later": `later: false`.
        crate::questions::later::set(&mut state, "a", false);
        let pill = list(&state);
        assert_eq!(section(&pill, "unanswered"), vec!["a"]);
        assert_eq!(with_status(&pill, "waiting"), vec!["a"]);
        assert!(with_status(&pill, "later").is_empty());
    }

    #[test]
    fn a_row_carries_how_long_ago_it_was_asked() {
        let mut state = ChatState::default();
        state
            .transcript_view
            .askers
            .push(asker("a", AskerKind::Form, Some(1_000)));
        state
            .transcript_view
            .askers
            .push(asker("b", AskerKind::Form, None));
        let pill = project(&state, &ChatContext::default());
        let row = |id: &str| {
            pill.sections
                .iter()
                .flat_map(|section| &section.rows)
                .find(|row| row.id == id)
                .unwrap()
        };
        assert_eq!(row("a").at_ms, Some(1_000));
        assert!(!row("a").age.is_empty());
        assert_eq!((row("b").at_ms, row("b").age.as_str()), (None, ""));
    }

    #[test]
    fn for_later_leaves_the_count_but_stays_in_the_list() {
        let mut state = ChatState::default();
        state
            .transcript_view
            .askers
            .push(asker("a", AskerKind::Page, Some(1_000)));
        state
            .transcript_view
            .askers
            .push(asker("b", AskerKind::Form, Some(2_000)));
        *state.session.later_question_ids = vec!["a".to_string()];
        let pill = project(&state, &ChatContext::default());
        assert_eq!(pill.count, 1, "only b waits");
        assert_eq!(pill.newest.as_deref(), Some("b"));
        assert_eq!(pill.summary, "1 unanswered \u{b7} 1 for later");
        // Waiting first, then the put-off ones, in one Unanswered group.
        assert_eq!(section(&pill, "unanswered"), vec!["b", "a"]);
        assert_eq!(with_status(&pill, "later"), vec!["a"]);
        assert_eq!(later_waiting(&state), vec!["a".to_string()]);
        // Everything put off: no count, no ping, but the list stays reachable.
        state.session.later_question_ids.push("b".to_string());
        let pill = project(&state, &ChatContext::default());
        assert_eq!(pill.count, 0);
        assert_eq!(pill.newest, None);
        assert_eq!(pill.total, 2);
        // Stepping skips For later questions.
        assert!(previous(&mut state, &ChatContext::default()).is_empty());
        assert!(state.questions.open_questions.jump.is_none());
    }

    #[test]
    fn answering_a_for_later_question_moves_it_to_the_earlier_group() {
        let mut state = ChatState::default();
        let mut answered = asker("a", AskerKind::Page, Some(1_000));
        answered.answered = true;
        state.transcript_view.askers.push(answered);
        *state.session.later_question_ids = vec!["a".to_string()];
        let pill = project(&state, &ChatContext::default());
        assert_eq!(section(&pill, "earlier"), vec!["a"]);
        assert_eq!(with_status(&pill, "answered"), vec!["a"]);
        assert!(section(&pill, "unanswered").is_empty());
        assert!(
            later_waiting(&state).is_empty(),
            "its card no longer says For later"
        );
    }

    /// Waiting questions newest first, then the For later ones newest first; the ? pill's own
    /// stepping is unchanged.
    #[test]
    fn unanswered_group_lists_newest_first() {
        let mut state = chat_asking(
            [
                ("q190", 1_000),
                ("q191", 2_000),
                ("q192", 3_000),
                ("q193", 4_000),
                ("q194", 5_000),
            ]
            .map(|(id, at)| asker(id, AskerKind::Form, Some(at)))
            .to_vec(),
        );
        *state.session.later_question_ids = vec!["q193".to_string(), "q191".to_string()];
        let pill = project(&state, &ChatContext::default());
        assert_eq!(
            section(&pill, "unanswered"),
            vec!["q194", "q192", "q190", "q193", "q191"]
        );
        assert_eq!(pill.newest.as_deref(), Some("q194"));
        // The click still starts at the newest waiting question and steps back.
        assert_eq!(clicked(&mut state).as_deref(), Some("q194"));
        assert_eq!(clicked(&mut state).as_deref(), Some("q192"));
    }

    /// The X on a For later row: the question leaves Unanswered, the counts and the ? pill's
    /// stepping at once, lands in Earlier marked canceled, and stays there once the wire carries it.
    #[test]
    fn a_removed_question_leaves_the_counts_and_lands_in_earlier_as_canceled() {
        let mut state = chat_asking(vec![
            asker("a", AskerKind::Form, Some(1_000)),
            asker("b", AskerKind::Page, Some(2_000)),
            asker("c", AskerKind::Form, Some(3_000)),
        ]);
        *state.session.later_question_ids = vec!["a".to_string(), "b".to_string()];
        let pill = project(&state, &ChatContext::default());
        assert_eq!(pill.summary, "1 unanswered \u{b7} 2 for later");
        assert_eq!(section(&pill, "unanswered"), vec!["c", "b", "a"]);

        let effects = crate::questions::later::remove(&mut state, "a");
        assert_eq!(effects.len(), 1, "one call to gxserver");
        assert!(
            crate::questions::later::remove(&mut state, "a").is_empty(),
            "already removed"
        );
        let pill = project(&state, &ChatContext::default());
        assert_eq!(pill.summary, "1 unanswered \u{b7} 1 for later");
        assert_eq!(pill.count, 1);
        assert_eq!(section(&pill, "unanswered"), vec!["c", "b"]);
        assert_eq!(section(&pill, "earlier"), vec!["a"]);
        assert_eq!(with_status(&pill, "canceled"), vec!["a"]);
        assert_eq!(pill.total, 3, "the list still holds it");
        assert!(later_waiting(&state).iter().all(|id| id != "a"));

        // The wire agrees: the pending removal settles and the row stays under Earlier.
        *state.session.removed_question_ids = vec!["a".to_string()];
        crate::questions::later::settle(&mut state);
        assert!(state.questions.later.removing.is_empty());
        let pill = project(&state, &ChatContext::default());
        assert_eq!(with_status(&pill, "canceled"), vec!["a"]);

        // Removing the waiting one too leaves no pill count, and the click has nowhere to go.
        crate::questions::later::remove(&mut state, "c");
        crate::questions::later::set(&mut state, "b", true);
        let pill = project(&state, &ChatContext::default());
        assert_eq!((pill.count, pill.newest), (0, None));
        assert_eq!(pill.summary, "0 unanswered \u{b7} 1 for later");
    }

    /// The ? pill never steps to a removed question, even one that was the newest.
    #[test]
    fn the_pill_click_skips_a_removed_question() {
        let mut state = chat_asking(vec![
            asker("old", AskerKind::Form, Some(1_000)),
            asker("new", AskerKind::Form, Some(2_000)),
        ]);
        *state.session.removed_question_ids = vec!["new".to_string()];
        assert_eq!(pool_ids(&state), ["old"]);
        assert_eq!(clicked(&mut state).as_deref(), Some("old"));
        assert_eq!(
            project(&state, &ChatContext::default()).newest.as_deref(),
            Some("old")
        );
    }

    /// A removed question that is answered afterwards is simply answered.
    #[test]
    fn an_answer_after_a_removal_still_reads_as_answered() {
        let mut state = chat_asking(vec![answered("a", AskerKind::Form, 1_000)]);
        *state.session.removed_question_ids = vec!["a".to_string()];
        let pill = project(&state, &ChatContext::default());
        assert_eq!(with_status(&pill, "answered"), vec!["a"]);
    }

    #[test]
    fn two_groups_unanswered_then_everything_else_newest_first() {
        let mut state = ChatState::default();
        let mut old_answer = asker("old-answer", AskerKind::Form, Some(1_000));
        old_answer.answered = true;
        let mut new_answer = asker("new-answer", AskerKind::Page, Some(5_000));
        new_answer.answered = true;
        let mut withdrawn = asker("withdrawn", AskerKind::Form, Some(2_000));
        withdrawn.obsolete = true;
        let mut inherited = asker("inherited", AskerKind::Form, Some(500));
        inherited.inherited = true;
        let mut undated_answer = asker("undated", AskerKind::Form, None);
        undated_answer.answered = true;
        for asker in [
            inherited,
            old_answer,
            withdrawn,
            asker("open-old", AskerKind::Page, Some(3_000)),
            new_answer,
            asker("open-new", AskerKind::Form, Some(6_000)),
            undated_answer,
        ] {
            state.transcript_view.askers.push(asker);
        }
        let pill = project(&state, &ChatContext::default());
        let order: Vec<&str> = pill
            .sections
            .iter()
            .map(|section| section.id.as_str())
            .collect();
        assert_eq!(order, vec!["unanswered", "earlier"], "two groups only");
        assert_eq!(
            section(&pill, "unanswered"),
            vec!["open-new", "open-old"],
            "Unanswered reads newest first"
        );
        assert_eq!(
            section(&pill, "earlier"),
            vec!["new-answer", "withdrawn", "old-answer", "undated"],
            "answered and withdrawn in one list, newest first; one without a time goes last"
        );
        assert_eq!(with_status(&pill, "withdrawn"), vec!["withdrawn"]);
        assert_eq!(
            with_status(&pill, "answered"),
            vec!["new-answer", "old-answer", "undated"]
        );
        assert_eq!(
            pill.total, 6,
            "an unanswered question from before a fork is the parent's"
        );
        let earlier = &pill.sections[1];
        assert_eq!((earlier.title.as_str(), earlier.count), ("Earlier", 4));
        let row = &earlier.rows[0];
        assert_eq!(row.kind, "page");
        assert_eq!(row.status, "answered");
        assert_eq!(row.title, "About new-answer");
        assert_eq!(row.tags, vec!["Q-new-answer".to_string()]);
        assert_eq!(row.time, "12:00 AM");
        // Nothing unanswered: the one group has no header.
        let mut settled = ChatState::default();
        let mut done = asker("done", AskerKind::Form, Some(1_000));
        done.answered = true;
        settled.transcript_view.askers.push(done);
        let pill = project(&settled, &ChatContext::default());
        assert_eq!(pill.sections.len(), 1);
        assert_eq!(
            (
                pill.sections[0].id.as_str(),
                pill.sections[0].title.as_str()
            ),
            ("earlier", "")
        );
    }

    #[test]
    fn filters_pick_pages_forms_or_charts_and_count_them() {
        use crate::questions::content::ContentItem;
        use crate::transcript::question_forms::ContentKind;
        let mut state = ChatState::default();
        let mut answered_form = asker("form", AskerKind::Form, Some(2_000));
        answered_form.answered = true;
        state.transcript_view.askers.push(answered_form);
        state
            .transcript_view
            .askers
            .push(asker("question-page", AskerKind::Page, Some(3_000)));
        for (id, kind, at) in [
            ("plain-page", ContentKind::Page, 4_000),
            ("chart-1", ContentKind::Chart, 1_000),
        ] {
            state.questions.content.items.push(ContentItem {
                id: id.to_string(),
                kind,
                message_id: format!("m-{id}"),
                title: String::new(),
                at: Some(at),
                source: None,
            });
        }
        let pill = project(&state, &ChatContext::default());
        let counts: Vec<(&str, u32)> = pill
            .filters
            .iter()
            .map(|f| (f.label.as_str(), f.count))
            .collect();
        assert_eq!(
            counts,
            vec![("All", 4), ("Pages", 2), ("Forms", 1), ("Visuals", 1)]
        );
        assert_eq!(pill.filter, "all");
        assert_eq!(
            pill.count, 1,
            "only the question page waits; pages and charts never count"
        );
        let order: Vec<&str> = pill.sections.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(order, vec!["unanswered", "earlier"]);
        // Forms, pages and charts share the Earlier list, newest first, told apart by kind.
        let earlier: Vec<(&str, &str, &str)> = pill.sections[1]
            .rows
            .iter()
            .map(|row| (row.id.as_str(), row.kind.as_str(), row.status.as_str()))
            .collect();
        assert_eq!(
            earlier,
            vec![
                ("plain-page", "page", "other"),
                ("form", "form", "answered"),
                ("chart-1", "chart", "other"),
            ]
        );
        assert_eq!(
            pill.sections[1].rows[0].title, "Live page",
            "a page without a title still reads as one"
        );

        pick_filter(&mut state, "html");
        let pill = project(&state, &ChatContext::default());
        assert_eq!(pill.filter, "html");
        let html: Vec<&str> = pill
            .sections
            .iter()
            .flat_map(|s| s.rows.iter().map(|r| r.id.as_str()))
            .collect();
        assert_eq!(
            html,
            vec!["question-page", "plain-page"],
            "pages with and without questions"
        );
        assert_eq!(pill.total, 4, "the pill stays while anything is listed");

        pick_filter(&mut state, "qa");
        let pill = project(&state, &ChatContext::default());
        assert_eq!(section(&pill, "earlier"), vec!["form"]);
        assert_eq!(pill.sections.len(), 1);

        pick_filter(&mut state, "bogus");
        assert_eq!(
            state.questions.open_questions.filter, "",
            "an unknown filter is All"
        );
    }

    /// A page gxserver took out of Pings because its question is over: the reader canceled nothing,
    /// so the list never says Canceled, and it is not counted.
    #[test]
    fn a_page_whose_question_is_over_is_not_called_canceled() {
        let mut state = ChatState::default();
        let mut over = indexed("over", "page", "waiting", 1);
        over["tags"] = serde_json::json!(["Q1"]);
        over["linkedFrom"] = serde_json::json!("published");
        over["overBecause"] = serde_json::json!("Merged");
        let mut dismissed = over.clone();
        dismissed["id"] = serde_json::json!("dismissed");
        dismissed.as_object_mut().unwrap().remove("overBecause");
        *state.session.resource_index = vec![over, dismissed].into();
        *state.session.removed_question_ids = vec!["over".to_string(), "dismissed".to_string()];
        let pill = project(&state, &ChatContext::default());
        assert_eq!(pill.count, 0);
        assert_eq!(with_status(&pill, "withdrawn"), ["over"]);
        assert_eq!(with_status(&pill, "canceled"), ["dismissed"]);
        assert_eq!(over_because(&state, "OVER").as_deref(), Some("Merged"));
    }

    /// The search field: every word must be in the title, the thread's name or the tags, whatever
    /// the case, under the picked filter; the counts stay the whole list's, and closing the list
    /// clears it.
    #[test]
    fn the_search_field_shows_only_the_rows_that_match() {
        let mut entries: Vec<serde_json::Value> = (0..800)
            .map(|n| indexed(&format!("p{n}"), "page", "answered", 1_000 + n))
            .collect();
        entries[700]["title"] = serde_json::json!("Weekly Churn proposals");
        entries[10]["title"] = serde_json::json!("Release notes");
        entries[10]["fromThread"] =
            serde_json::json!({"title": "Churn worker", "projectId": "p", "sessionId": "s"});
        let mut waiting = indexed("open", "page", "waiting", 5_000);
        waiting["title"] = serde_json::json!("Merge it?");
        waiting["tags"] = serde_json::json!(["Q2569"]);
        entries.push(waiting);
        let mut state = ChatState::default();
        *state.session.resource_index = entries.into();
        let mut kept = None;
        let mut find = |state: &mut ChatState, text: &str| {
            search(state, text);
            let pill = project_with(state, &ChatContext::default(), &mut kept, &[], 0);
            let ids: Vec<String> = pill
                .sections
                .iter()
                .flat_map(|section| section.rows.iter().map(|row| row.id.clone()))
                .collect();
            (ids, pill)
        };
        let (ids, pill) = find(&mut state, "  CHURN ");
        assert_eq!(ids, ["p700", "p10"], "a title and a thread's name");
        assert_eq!((pill.total, pill.count), (801, 1), "the counts stay");
        assert_eq!(pill.query, "  CHURN ", "the field keeps what was typed");
        assert_eq!(find(&mut state, "churn weekly").0, ["p700"]);
        assert_eq!(find(&mut state, "q2569").0, ["open"]);
        assert!(find(&mut state, "nothing like this").0.is_empty());
        pick_filter(&mut state, "qa");
        assert!(find(&mut state, "churn").0.is_empty(), "no form matches it");
        pick_filter(&mut state, "all");
        reset_pages(&mut state);
        assert_eq!(state.questions.open_questions.query, "");
    }

    #[test]
    fn a_question_link_names_its_tag() {
        assert_eq!(link_tag("#gx-question=Q80"), Some("Q80"));
        assert_eq!(link_tag("#gx-question=Q80;answered"), Some("Q80"));
        assert_eq!(link_tag("https://example.com"), None);
    }

    fn sized(id: &str, count: usize) -> QuestionListSection {
        QuestionListSection {
            id: id.to_string(),
            title: id.to_string(),
            count: count as u32,
            rows: (0..count)
                .map(|index| QuestionListRow {
                    id: format!("r{index}"),
                    ..QuestionListRow::default()
                })
                .collect(),
            remaining: 0,
        }
    }

    #[test]
    fn the_list_shows_twelve_rows_then_a_page_per_click() {
        assert_eq!(LIST_PAGE, 30, "user, 2026-11-10: the newest 30 per group");
        let long = || vec![sized("unanswered", 3), sized("earlier", 100)];
        let (first, left) = page_sections(long(), 0);
        // Unanswered whole, the Earlier list fills the first page, counts stay full.
        let shown: Vec<(usize, u32)> = first.iter().map(|s| (s.rows.len(), s.count)).collect();
        assert_eq!(shown, vec![(3, 3), (30, 100)]);
        assert_eq!(left, 70);
        let (second, left) = page_sections(long(), 1);
        assert_eq!((second[1].rows.len(), left), (60, 40));
        let (third, left) = page_sections(long(), 2);
        assert_eq!((third[1].rows.len(), left), (90, 10));
        // Enough pages shows everything and leaves nothing out.
        let (all, left) = page_sections(long(), 10);
        assert_eq!((all[1].rows.len(), left), (100, 0));
    }

    #[test]
    fn many_unanswered_are_never_cut() {
        let (paged, left) = page_sections(
            vec![sized("unanswered", 3 * LIST_PAGE), sized("earlier", 5)],
            0,
        );
        assert_eq!(paged[0].rows.len(), 3 * LIST_PAGE);
        assert_eq!(
            paged[1].rows.len(),
            5,
            "the Earlier rows still get their page"
        );
        assert_eq!(left, 0);
    }

    #[test]
    fn more_reset_and_the_filter_move_the_page() {
        let mut state = ChatState::default();
        for index in 0..80 {
            let mut done = asker(&format!("a{index}"), AskerKind::Form, Some(1_000 + index));
            done.answered = true;
            state.transcript_view.askers.push(done);
        }
        let list = |state: &ChatState| project(state, &ChatContext::default());
        let pill = list(&state);
        assert_eq!(section(&pill, "earlier").len(), LIST_PAGE);
        assert_eq!(pill.remaining as usize, 80 - LIST_PAGE);
        assert_eq!(pill.total, 80, "the totals stay full");
        assert_eq!(pill.sections[0].count, 80);
        // "Show all" loads the rest at once.
        more(&mut state);
        let pill = list(&state);
        assert_eq!((section(&pill, "earlier").len(), pill.remaining), (80, 0));
        // Reopening starts again from one page; so does a new filter.
        reset_pages(&mut state);
        assert_eq!(section(&list(&state), "earlier").len(), LIST_PAGE);
        more(&mut state);
        pick_filter(&mut state, "qa");
        assert_eq!(state.questions.open_questions.pages, 0);
        assert_eq!(section(&list(&state), "earlier").len(), LIST_PAGE);
    }

    /// An index record as gxserver writes it for a reply its transcript read holds: with the
    /// reply's place (`offset`).
    fn indexed(id: &str, kind: &str, status: &str, at: i64) -> serde_json::Value {
        serde_json::json!({"id": id, "kind": kind, "title": format!("About {id}"), "status": status, "atMs": at,
            "offset": at.max(0) * 10,
            "url": if kind == "page" { Some(format!("http://127.0.0.1:1/visual/{id}")) } else { None }})
    }

    /// The conversation held more than the chat has loaded: the pill's count, the list, the totals
    /// and the filters cover the index, and a loaded row still wins for its own id.
    #[test]
    fn the_index_adds_what_the_loaded_rows_do_not_hold() {
        let mut state = ChatState::default();
        let mut loaded = asker("loaded", AskerKind::Form, Some(9_000));
        loaded.answered = true;
        state.transcript_view.askers.push(loaded);
        *state.session.resource_index = vec![
            indexed("old-open", "form", "waiting", 1_000),
            indexed("old-done", "form", "answered", 2_000),
            indexed("old-page", "page", "other", 3_000),
            // The loaded row for this id says answered; the index record is stale.
            indexed("loaded", "form", "waiting", 9_000),
        ]
        .into();
        let pill = project(&state, &ChatContext::default());
        assert_eq!(
            pill.total, 4,
            "the loaded row once, plus the three older ones"
        );
        assert_eq!(pill.count, 1, "the older waiting question counts");
        assert_eq!(pill.summary, "1 unanswered");
        assert_eq!(section(&pill, "unanswered"), vec!["old-open"]);
        assert_eq!(
            section(&pill, "earlier"),
            vec!["loaded", "old-page", "old-done"],
            "newest first across loaded and indexed rows"
        );
        assert_eq!(with_status(&pill, "answered"), vec!["loaded", "old-done"]);
        let html = pill.filters.iter().find(|f| f.id == "html").unwrap();
        assert_eq!(html.count, 1);
        // The reader's marks apply to indexed rows too.
        *state.session.later_question_ids = vec!["old-open".to_string()];
        let pill = project(&state, &ChatContext::default());
        assert_eq!(
            (pill.count, pill.summary.as_str()),
            (0, "0 unanswered · 1 for later")
        );
        assert_eq!(with_status(&pill, "later"), vec!["old-open"]);
        *state.session.removed_question_ids = vec!["old-open".to_string()];
        assert_eq!(
            with_status(&project(&state, &ChatContext::default()), "canceled"),
            vec!["old-open"]
        );
    }

    /// The count survives a compaction and a partly loaded chat: nothing loaded, all in the index.
    #[test]
    fn a_chat_with_nothing_loaded_still_counts_the_whole_conversation() {
        let mut state = ChatState::default();
        *state.session.resource_index = (0..300)
            .map(|n| {
                indexed(
                    &format!("r{n}"),
                    if n % 3 == 0 { "page" } else { "form" },
                    "answered",
                    n,
                )
            })
            .collect();
        let pill = project(&state, &ChatContext::default());
        assert_eq!(pill.total, 300);
        assert_eq!(pill.filters[0].count, 300);
        assert_eq!(
            section(&pill, "earlier").len(),
            LIST_PAGE,
            "still one page of rows"
        );
        assert_eq!(pill.remaining as usize, 300 - LIST_PAGE);
    }

    /// The pages a coordinator's threads posted are listed among all the others by their time, each
    /// with its thread's name, also when the page is the coordinator's own copy or a loaded row.
    #[test]
    fn thread_pages_sit_in_the_one_list_with_the_threads_name() {
        let thread =
            serde_json::json!({"title": "Fix the sidebar", "projectId": "p", "sessionId": "s"});
        let mut state = ChatState::default();
        state
            .transcript_view
            .askers
            .push(answered("newest", AskerKind::Page, 9_000));
        state
            .transcript_view
            .askers
            .push(answered("oldest", AskerKind::Form, 5_000));
        let mut loaded = indexed("newest", "page", "answered", 9_000);
        loaded["fromThread"] = thread.clone();
        let mut posted = indexed("posted", "page", "waiting", 7_000);
        posted["thread"] = thread.clone();
        let mut forwarded = indexed("forwarded", "page", "answered", 6_000);
        forwarded["fromThread"] = thread;
        *state.session.resource_index = vec![loaded, posted, forwarded].into();
        let pill = project(&state, &ChatContext::default());
        assert_eq!(pill.sections.len(), 1, "no group of their own");
        let rows: Vec<(&str, &str)> = pill.sections[0]
            .rows
            .iter()
            .map(|row| (row.id.as_str(), row.thread.as_str()))
            .collect();
        assert_eq!(
            rows,
            [
                ("newest", "Fix the sidebar"),
                ("posted", "Fix the sidebar"),
                ("forwarded", "Fix the sidebar"),
                ("oldest", ""),
            ]
        );
        assert_eq!(pill.count, 0, "a thread's page never counts as waiting");
    }

    /// The coordinator list that read "82 unanswered" (2026-12-24): 767 pages, most settled, 64
    /// that ask nothing (59 of them opened), one For later and 17 that ask. Only the 17 count, and
    /// they come first, newest first, whatever was opened.
    #[test]
    fn a_long_coordinator_list_counts_only_the_pages_that_ask() {
        let ask = |id: String, at: i64| {
            let mut entry = indexed(&id, "page", "waiting", at);
            // Half carry Q tags, half ask without any (the pages from before #2140).
            if at % 2 == 0 {
                entry["tags"] = serde_json::json!(["Q1"]);
            } else {
                entry["untaggedQuestions"] = serde_json::json!(true);
            }
            entry
        };
        let mut entries: Vec<serde_json::Value> = (0..685)
            .map(|n| indexed(&format!("done{n}"), "page", "answered", 10_000 + n))
            .collect();
        entries.extend((0..64).map(|n| {
            let mut entry = indexed(&format!("status{n}"), "page", "waiting", 20_000 + n);
            entry["awaitsSeen"] = serde_json::json!(n % 2 == 0);
            entry
        }));
        entries.extend((0..17).map(|n| ask(format!("ask{n}"), 5_000 + n)));
        entries.push(ask("put-off".to_string(), 30_000));
        assert_eq!(entries.len(), 767);
        let mut state = ChatState::default();
        *state.session.resource_index = entries.into();
        *state.session.later_question_ids = vec!["put-off".to_string()];
        state.session.opened_page_ids = (0..59).map(|n| format!("STATUS{n}")).collect();

        let started = std::time::Instant::now();
        let mut kept = None;
        let pill = project_with(&state, &ChatContext::default(), &mut kept, &[], 0);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(1),
            "767 pages took {:?}",
            started.elapsed()
        );
        assert_eq!(pill.summary, "17 unanswered \u{b7} 1 for later");
        assert_eq!(pill.total, 767);
        let open = section(&pill, "unanswered");
        assert_eq!(open.len(), 18);
        assert_eq!((open[0], open[16], open[17]), ("ask16", "ask0", "put-off"));
        let earlier = &pill.sections[1];
        assert_eq!(earlier.count, 749);
        assert_eq!(earlier.rows[0].id, "status63", "newest first");
        assert_eq!(earlier.rows[0].status, UNREAD_STATUS);
        assert_eq!(earlier.rows[5].id, "status58");
        assert_eq!(earlier.rows[5].status, OPENED_STATUS);
        // Opening one is seen by the kept list.
        state.session.opened_page_ids.push("status63".to_string());
        let pill = project_with(&state, &ChatContext::default(), &mut kept, &[], 0);
        assert_eq!(pill.sections[1].rows[0].status, OPENED_STATUS);
    }

    /// A page that asks nothing never counts from a loaded reply either.
    #[test]
    fn a_loaded_page_that_asks_nothing_is_not_unanswered() {
        let mut status = asker("status", AskerKind::Page, Some(2_000));
        status.seen_only = true;
        let state = chat_asking(vec![asker("asks", AskerKind::Page, Some(1_000)), status]);
        let pill = project(&state, &ChatContext::default());
        assert_eq!((pill.count, pill.newest.as_deref()), (1, Some("asks")));
        assert_eq!(section(&pill, "unanswered"), vec!["asks"]);
        assert_eq!(with_status(&pill, UNREAD_STATUS), vec!["status"]);
    }

    /// The header adds the item questions the Inbox lists: not one it draws as its page's row.
    #[test]
    fn the_count_adds_the_item_questions_the_inbox_lists() {
        let dock = serde_json::json!({"rows": [
            {"kind": "ask", "needs": true},
            {"kind": "ask", "needs": true, "settled": true},
            {"kind": "ask", "needs": false},
            {"kind": "approval", "needs": true},
        ]});
        assert_eq!(inbox_asks(&dock), 1);
        assert_eq!(inbox_asks(&serde_json::Value::Null), 0);
        let state = chat_asking(vec![asker("a", AskerKind::Form, Some(1_000))]);
        let pill = project_with(&state, &ChatContext::default(), &mut None, &[], 1);
        assert_eq!(pill.count, 2);
    }

    /// Opening an indexed row: a page opens (a thread's read-only), a form older than the loaded
    /// rows is read in by its place, and one with no recorded place says so.
    #[test]
    fn opening_an_indexed_row_opens_the_page_or_says_why_not() {
        let mut state = ChatState::default();
        let mut thread_page = indexed("tp", "page", "other", 1);
        thread_page["thread"] =
            serde_json::json!({"title": "T", "projectId": "p", "sessionId": "s"});
        *state.session.resource_index = vec![
            indexed("own-page", "page", "other", 2),
            thread_page,
            indexed("old-form", "form", "waiting", 3),
            no_place("placeless", "waiting", 4),
        ]
        .into();
        let context = ChatContext::default();
        let open = |state: &mut ChatState, id: &str| jump_to_id(state, &context, id);
        match &open(&mut state, "own-page")[..] {
            [Effect::Open(crate::effect::OpenTarget::Url { url, .. })] => {
                assert_eq!(url, "http://127.0.0.1:1/visual/own-page");
            }
            other => panic!("{other:?}"),
        }
        match &open(&mut state, "tp")[..] {
            [Effect::Open(crate::effect::OpenTarget::Url { url, .. })] => {
                assert_eq!(
                    url,
                    &format!("http://127.0.0.1:1/visual/tp?{READ_ONLY_QUERY}")
                );
            }
            other => panic!("{other:?}"),
        }
        // One the index cannot place opens in the popup, which says why it cannot be read.
        open(&mut state, "placeless");
        assert!(state
            .questions
            .resource_modal
            .as_ref()
            .is_some_and(|modal| modal.id == "placeless"));
        crate::questions::resource_modal::close(&mut state);
        // The ? pill with only an older question waiting opens it in the popup.
        assert_eq!(
            project(&state, &context).count,
            1,
            "the placeless one is not counted"
        );
        assert!(!previous(&mut state, &context).is_empty());
        let modal = state.questions.resource_modal.as_ref().unwrap();
        assert_eq!((modal.id.as_str(), modal.loading), ("old-form", true));
        assert!(state.questions.resource_go.is_none(), "nothing scrolls");
    }

    /// A page opened from the list steps through the pages the list showed, in its order and past
    /// its "Show all", and the list opens again with the last one marked.
    #[test]
    fn an_opened_page_steps_through_the_list_as_it_was_searched() {
        let mut state = ChatState::default();
        let titled = |id: String, title: &str, at: i64| {
            let mut entry = indexed(&id, "page", "other", at);
            entry["title"] = title.into();
            entry
        };
        *state.session.resource_index = (0..80)
            .map(|at| {
                let title = if at % 2 == 0 { "Shop" } else { "Other" };
                titled(format!("p{at}"), title, at)
            })
            .collect::<Vec<_>>()
            .into();
        let context = ChatContext::default();
        let place = |effects: Vec<Effect>| {
            effects.into_iter().find_map(|effect| match effect {
                Effect::Open(crate::effect::OpenTarget::Url { step, .. }) => {
                    step.map(|step| (step.at, step.of, step.from_top))
                }
                _ => None,
            })
        };
        search(&mut state, "shop");
        // Newest first: p78, p76, … p0.
        let opened = open_from_list(&mut state, &context, "p78");
        assert_eq!(place(opened), Some((1, 40, false)));
        assert!(step_page(&mut state, &context, "p78", true).is_empty());
        let next = step_page(&mut state, &context, "p78", false);
        assert_eq!(place(next), Some((2, 40, true)));
        assert_eq!(
            project(&state, &context).last_opened.as_deref(),
            Some("p76")
        );
        // Row 31 is behind "Show all".
        step_page(&mut state, &context, "p20", false);
        let list = project(&state, &context);
        assert_eq!(list.last_opened.as_deref(), Some("p18"));
        assert_eq!((list.query.as_str(), list.remaining), ("shop", 0));
        assert!(step_page(&mut state, &context, "p0", false).is_empty());
        // A page the searched list didn't show steps through all of them.
        let all = step_page(&mut state, &context, "p79", false);
        assert_eq!(place(all), Some((2, 80, true)));
        // Opened from anywhere else, a page has no place.
        assert_eq!(place(jump_to_id(&mut state, &context, "p1")), None);
    }

    /// A record of a reply the transcript gxserver reads no longer holds: it has no place.
    fn no_place(id: &str, status: &str, at: i64) -> serde_json::Value {
        let mut entry = indexed(id, "form", status, at);
        entry.as_object_mut().unwrap().remove("offset");
        entry
    }

    /// A waiting record nothing can reach any more reads withdrawn: the ? pill neither counts it
    /// nor steps to it, and the list shows it under Earlier.
    #[test]
    fn a_waiting_record_with_no_place_is_not_counted() {
        let mut state = ChatState::default();
        *state.session.resource_index = vec![no_place("gone", "waiting", 5)].into();
        let pill = project(&state, &ChatContext::default());
        assert_eq!(pill.count, 0);
        assert_eq!(with_status(&pill, "withdrawn"), vec!["gone"]);
        assert!(previous(&mut state, &ChatContext::default()).is_empty());
        assert!(state.questions.resource_go.is_none());
    }

    /// Each group's Show more belongs to its own cut rows: Unanswered is always whole, so only
    /// Earlier is cut.
    #[test]
    fn each_group_counts_its_own_cut_rows() {
        let (paged, left) = page_sections(vec![sized("unanswered", 2), sized("earlier", 413)], 0);
        let remaining: Vec<(&str, u32)> =
            paged.iter().map(|s| (s.id.as_str(), s.remaining)).collect();
        assert_eq!(
            remaining,
            [("unanswered", 0), ("earlier", 413 - LIST_PAGE as u32)]
        );
        assert_eq!(
            left,
            413 - LIST_PAGE as u32,
            "the list-wide total is their sum"
        );
        let (later, _) = page_sections(vec![sized("earlier", 100)], 1);
        assert_eq!(later[0].remaining, 100 - 2 * LIST_PAGE as u32);
    }
}
