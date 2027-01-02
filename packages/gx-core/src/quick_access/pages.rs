//! Live pages in the search: each computer looks through its own (`/api/searchLivePages`), by
//! their words, the user's answers and the videos on them. Until its answer lands, and for a
//! computer from before that search, pages are matched by title from the names held here.
//!
//! CDXC:LivePages 2026-12-29 DECISION:
//! User picked "group" for finding Live pages: a group of their own right under Chats, five rows
//! with a small picture and a play sign for videos, and a kind "Pages" that lists them all. The
//! other groups stay as they were (CDXC:QuickAccess 2026-12-25 in search_rows.rs, whose order this
//! changes: the pages leave the Inbox's group).
//! SEE-ALSO: server/src/page_search/, apps/desktop/src/app/native_live_pages/ (their own place).

use serde_json::{json, Value};

use super::controller::{
    QuickAccessContext, QuickAccessController, QuickAccessEffect, QuickAccessTab,
};
use super::data::QuickAccessData;
use super::search::{for_machine, searched_machines, Unsearched};
use super::search_rows::{found_row, joined, with_time, Block, Matcher, Ranked, NEARLY};
use super::text::parse_timestamp;
use super::wire::{QuickAccessChatMatch, QuickAccessIcon, QuickAccessPicture, QuickAccessRow};
use crate::sidebar_view::text::js_trim;
use crate::text_search::word_start_highlights;

/// Pages asked of each computer for the group, and for the kind that lists only them (the most
/// gxserver answers).
const PAGE_HITS: u64 = 50;
const PAGES_LISTED: u64 = 100;

/// One computer's page search.
#[derive(Clone, Debug, Default)]
pub(crate) struct PageSearch {
    /// The request out now: its id and query.
    running: Option<(String, String)>,
    /// How many pages the last request asked for.
    asked: u64,
    /// The query `hits` answer; `None` before the first answer.
    query: Option<String>,
    pub(crate) hits: Vec<Value>,
    total: usize,
    /// The words the hits were found by, folded: related ones and a corrected one too.
    terms: Vec<String>,
    unsearched: Option<Unsearched>,
    /// Pages read so far and in all, while its index is still being built.
    building: Option<(u64, u64)>,
    pub(crate) visual_base: String,
}

impl PageSearch {
    pub(crate) fn hit(&self, page_id: &str) -> Option<&Value> {
        self.hits
            .iter()
            .find(|hit| hit["id"].as_str() == Some(page_id))
    }
}

/// One page as a row needs it, from a search or from the names.
struct FoundPage<'a> {
    machine: &'a str,
    id: &'a str,
    title: &'a str,
    project: &'a str,
    state: &'static str,
    video: bool,
    at: i64,
    found_in: Option<QuickAccessChatMatch>,
    marks: Vec<[usize; 2]>,
}

impl QuickAccessController {
    /// Whether the kind on screen lists Live pages.
    pub(crate) fn searches_pages(&self) -> bool {
        matches!(self.tab, QuickAccessTab::All | QuickAccessTab::Pages)
    }

    /// Sends the query to every computer not already searching. The Pages kind lists them all
    /// before anything is typed.
    pub(crate) fn request_pages(
        &mut self,
        context: &QuickAccessContext<'_>,
        effects: &mut Vec<QuickAccessEffect>,
    ) {
        let query = js_trim(&self.query).to_string();
        if !self.searches_pages() || (query.is_empty() && self.tab != QuickAccessTab::Pages) {
            return;
        }
        let limit = if self.tab == QuickAccessTab::Pages {
            PAGES_LISTED
        } else {
            PAGE_HITS
        };
        for machine in searched_machines(context) {
            let search = self.search.pages.entry(machine.clone()).or_default();
            if search.running.is_some() {
                continue;
            }
            // Changing to the kind that lists more asks again only when there was more.
            if search.query.as_ref() == Some(&query)
                && (search.asked >= limit || search.total <= search.hits.len())
            {
                continue;
            }
            let request_id = self.next_request_id("page-search", context.clock);
            if let Some(search) = self.search.pages.get_mut(&machine) {
                search.running = Some((request_id.clone(), query.clone()));
                search.asked = limit;
            }
            effects.push(QuickAccessEffect::Post(for_machine(
                json!({
                    "limit": limit,
                    "query": query,
                    "requestId": request_id,
                    "type": "requestPageSearch",
                }),
                &machine,
            )));
        }
    }

    /// `pageSearchResult`: the hits, or why there are none (`error`: `offline`, `old`, `failed`).
    pub(crate) fn receive_pages(
        &mut self,
        message: &Value,
        context: &QuickAccessContext<'_>,
        effects: &mut Vec<QuickAccessEffect>,
    ) -> bool {
        let machine = message["machineId"].as_str().unwrap_or("");
        let Some(search) = self.search.pages.get_mut(machine) else {
            return false;
        };
        let Some((_, query)) = search
            .running
            .take_if(|(id, _)| Some(id.as_str()) == message["requestId"].as_str())
        else {
            return false;
        };
        search.query = Some(query);
        search.hits = message["pages"].as_array().cloned().unwrap_or_default();
        search.total = message["total"].as_u64().unwrap_or(0) as usize;
        search.terms = message["terms"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|term| term.as_str().map(str::to_string))
            .collect();
        search.unsearched = message["error"].as_str().map(Unsearched::parse);
        let index = &message["index"];
        search.building = (index["ready"] == Value::Bool(false)).then(|| {
            (
                index["checked"].as_u64().unwrap_or(0),
                index["total"].as_u64().unwrap_or(0),
            )
        });
        if let Some(base) = message["visualBase"].as_str() {
            search.visual_base = base.to_string();
        }
        self.request_pages(context, effects);
        true
    }

    pub(crate) fn pages_loading(&self) -> bool {
        self.search
            .pages
            .values()
            .any(|search| search.running.is_some())
    }

    /// The Live pages, each computer's in the order it ranked them.
    pub(crate) fn page_block(
        &self,
        matcher: &Matcher<'_>,
        data: &QuickAccessData,
        now_ms: i64,
    ) -> Block {
        let query = js_trim(&self.query);
        let mut found: Vec<Ranked<FoundPage<'_>>> = Vec::new();
        // The pages that matched and were not sent.
        let mut unsent = 0;
        for (machine, names) in self.computers(data) {
            let search = self.search.pages.get(machine);
            // The answer for what is typed now, or for the words before while that one is out.
            let answer = search.filter(|search| {
                search.unsearched.is_none()
                    && (search.query.as_deref() == Some(query)
                        || (search
                            .query
                            .as_deref()
                            .is_some_and(|before| !before.is_empty())
                            && !matcher.is_empty()))
            });
            // A computer that still reads its pages does not know all of them yet: the names do.
            let listed = found.len();
            let reading = answer.is_some_and(|search| search.building.is_some());
            if answer.is_none() || (reading && !matcher.is_empty()) {
                for page in &names.pages {
                    if answer.is_some_and(|search| search.hit(&page.id).is_some()) {
                        continue;
                    }
                    let Some(score) = matcher
                        .score(&page.title.folded, "live page")
                        .or_else(|| matcher.nearly(&page.title.folded).then_some(NEARLY))
                    else {
                        continue;
                    };
                    found.push(Ranked {
                        score,
                        at: page.created_at,
                        item: FoundPage {
                            machine,
                            id: &page.id,
                            title: &page.title.text,
                            project: "",
                            state: "",
                            video: false,
                            at: page.created_at,
                            found_in: None,
                            marks: matcher.mark(&page.title.text),
                        },
                    });
                }
            }
            let Some(answer) = answer else {
                continue;
            };
            let current = answer.query.as_deref() == Some(query);
            if current {
                let named = found.len() - listed;
                unsent += answer.total.saturating_sub(answer.hits.len() + named);
            }
            for hit in &answer.hits {
                let text = |key: &str| hit[key].as_str().unwrap_or("");
                // An older answer's pages stay only while they hold what is typed now.
                if !current && matcher.score_text(text("title"), text("snippet")).is_none() {
                    continue;
                }
                let at = hit["createdAt"]
                    .as_i64()
                    .or_else(|| parse_timestamp(hit["createdAt"].as_str()))
                    .unwrap_or(0);
                let snippet = text("snippet");
                found.push(Ranked {
                    // Every computer scores alike, so their pages mix by it.
                    score: hit["score"].as_f64().unwrap_or(0.0),
                    at,
                    item: FoundPage {
                        machine,
                        id: text("id"),
                        title: text("title"),
                        project: text("project"),
                        state: if hit["waiting"] == Value::Bool(true) {
                            "Not answered"
                        } else if hit["answered"] == Value::Bool(true) {
                            "Answered"
                        } else {
                            ""
                        },
                        video: hit["video"] == Value::Bool(true),
                        at,
                        found_in: (!snippet.is_empty()).then(|| QuickAccessChatMatch {
                            who: if text("from") == "answers" { "You" } else { "" }.to_string(),
                            text: snippet.to_string(),
                            highlights: word_start_highlights(snippet, &answer.terms),
                        }),
                        marks: title_marks(text("title"), snippet, &answer.terms, matcher),
                    },
                });
            }
        }
        let mut block = Block::new(
            "pages",
            "Live pages",
            QuickAccessTab::Pages,
            5,
            found,
            |page| page_row(page, data, now_ms),
        );
        block.total += unsent;
        // For the best match, a page counts by its title like everything else.
        block.best = match block.rows.first() {
            Some(QuickAccessRow::Found { title, .. }) if !matcher.is_empty() => {
                matcher.score_text(title, "").unwrap_or(0.0)
            }
            _ => 0.0,
        };
        block
    }

    /// Lines under the Pages kind: what is not found yet, and why.
    pub(crate) fn page_notes(&self, context: &QuickAccessContext<'_>) -> Vec<String> {
        if self.tab != QuickAccessTab::Pages {
            return Vec::new();
        }
        let mut notes = Vec::new();
        let (listed, total) = self
            .search
            .pages
            .values()
            .fold((0, 0), |(listed, total), search| {
                (listed + search.hits.len(), total + search.total)
            });
        if total > listed {
            notes.push(format!(
                "{listed} of {total} are listed. Live pages in the sidebar shows them all."
            ));
        }
        for machine in context
            .data
            .machines
            .iter()
            .filter(|machine| machine.online)
        {
            let why = self
                .search
                .pages
                .get(&machine.id)
                .and_then(|search| search.unsearched);
            let name = &machine.name;
            match why {
                Some(Unsearched::Old) => notes.push(format!(
                    "{name} needs a newer Ghostex. Its Live pages are found by title only."
                )),
                Some(Unsearched::Failed) => notes.push(format!(
                    "{name} did not answer. Its Live pages are found by title only."
                )),
                _ => {}
            }
        }
        if let Some((checked, total)) = self
            .search
            .pages
            .get("")
            .and_then(|search| search.building)
            .filter(|(_, total)| *total > 0)
        {
            notes.push(format!(
                "Still reading your Live pages ({checked} of {total}). Some are not found yet."
            ));
        }
        notes
    }

    /// The link of a Live page and the chat it belongs to.
    pub(crate) fn page_link(&self, machine: &str, page_id: &str) -> Option<(String, String)> {
        let search = self.search.pages.get(machine);
        let names = self.search.names.get(machine);
        let base = search
            .map(|search| search.visual_base.as_str())
            .filter(|base| !base.is_empty())
            .or_else(|| names.map(|names| names.visual_base.as_str()))
            .filter(|base| !base.is_empty())?;
        let session_ref = search
            .and_then(|search| search.hit(page_id))
            .and_then(|hit| hit["sessionRef"].as_str())
            .or_else(|| {
                let page = names?.pages.iter().find(|page| page.id == page_id)?;
                Some(page.session_ref.as_str())
            })
            .unwrap_or_default();
        Some((format!("{base}{page_id}"), session_ref.to_string()))
    }
}

/// The found words in a page's title: where they start a word, or, when nothing else shows why the
/// page was found, inside one ("hub" in GitHub).
fn title_marks(
    title: &str,
    snippet: &str,
    terms: &[String],
    typed: &Matcher<'_>,
) -> Vec<[usize; 2]> {
    let marks = word_start_highlights(title, terms);
    if marks.is_empty() && snippet.is_empty() {
        return typed.mark(title);
    }
    marks
}

fn page_row(page: FoundPage<'_>, data: &QuickAccessData, now_ms: i64) -> QuickAccessRow {
    let detail = joined([page.project, data.machine_name(page.machine), page.state]);
    let mut row = found_row(
        format!("page:{}\u{1f}{}", page.machine, page.id),
        page.title,
        if detail.is_empty() {
            "Live page".to_string()
        } else {
            detail
        },
        QuickAccessIcon::asset("file-type-html", None),
        &Matcher::new(&[]),
    );
    if let QuickAccessRow::Found {
        title_highlights,
        chat_match,
        picture,
        ..
    } = &mut row
    {
        *title_highlights = page.marks;
        *chat_match = page.found_in;
        *picture = Some(QuickAccessPicture {
            page_id: page.id.to_string(),
            machine_id: page.machine.to_string(),
            video: page.video,
        });
    }
    with_time(row, page.at, now_ms)
}
