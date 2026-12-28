//! Live page search: every Live page of this computer by its title, headings, questions, text and
//! the user's own answers, with the filters of the Live pages place (project, answered, starred,
//! with a video).
//!
//! The words are kept in a file of their own in the state folder (`store.rs`), filled from the page
//! files by one background thread (`indexer.rs`), so nothing is written to `state.db` and the file
//! can be deleted at any time. A search (`query.rs`) also finds related words (`words.rs`).
//!
//! CDXC:LivePages 2026-12-29 DECISION:
//! User, on the page "Search for 15.1: find your Live pages": Live pages are a group of their own in
//! the search, found by the words inside them, by the user's answers and notes, and by the videos on
//! them; and a place for all of them with an icon in the rail: "i really want to be able to searhc my
//! typed answers and all the text in those and filter by projects in a dropdown and filter for
//! answered or not and filter by starred or not etc". Older versions were offered and not picked, so
//! a replaced page is not found.
//! SEE-ALSO: packages/gx-core/src/quick_access/ (the search), server/src/chat_search/ (messages).

mod indexer;
mod query;
mod store;
mod words;

#[cfg(test)]
mod tests;

use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use crate::domain::{sql_error, DomainStateError};
use crate::server::AppState;

/// `/api/searchLivePages`, for the user's own devices. No `ghostex` command calls it: it says which
/// pages are starred, which agents do not get to know (starred_pages.rs, Q3549).
pub(crate) const SEARCH_ENDPOINT: &str = "/api/searchLivePages";

/// How long a search waits for pages written a moment ago to be read.
const FRESH_WAIT: Duration = Duration::from_millis(120);

pub(crate) fn start_with_gxserver(state: &Arc<AppState>) {
    indexer::ensure_started(state);
}

fn reader() -> &'static Mutex<Option<Connection>> {
    static READER: OnceLock<Mutex<Option<Connection>>> = OnceLock::new();
    READER.get_or_init(Default::default)
}

/// Runs `work` while no search holds the index file open.
fn without_reader(work: impl FnOnce()) {
    let mut slot = reader().lock().unwrap_or_else(PoisonError::into_inner);
    *slot = None;
    work();
}

/// Answers `{ query?, projectId?, answered?, starred?, video?, limit?, offset? }` (`answered`:
/// `yes` or `no`, no meaning it asks something and waits) with
/// - `pages`: `id`, `title`, `createdAt`, `sessionRef`, `projectId`, `project`, `answered`,
///   `waiting`, `starred`, `video`, and where the words were found, `snippet` with its `highlights`
///   and `from` (`answers` or `page`), when that is not the title
/// - `total`, and `projects` (`id`, `name`, `count`), counted before the project filter
/// - `terms` to mark in titles, `corrected` when a word was read as another one
/// - `index` (`ready`, `checked`, `total`), `visualBase` and `tookMs`
///
/// Without a query the pages come newest first. An error while there is no index to look in: the
/// apps then find pages by the titles they know. Blocking.
pub(crate) fn search(
    state: &Arc<AppState>,
    domain: &Connection,
    params: &Map<String, Value>,
) -> Result<Value, DomainStateError> {
    indexer::ensure_started(state);
    let started = Instant::now();
    indexer::read_new_pages(FRESH_WAIT);
    let request = query::Query::from_params(params);
    let names = query::project_names(domain).map_err(sql_error)?;
    let mut slot = reader().lock().unwrap_or_else(PoisonError::into_inner);
    let found = match slot.take() {
        Some(index) => Ok(index),
        None => store::open_reader(&store::database_file(&state.paths)),
    }
    .and_then(|index| query::search(slot.insert(index), domain, &names, &request));
    if found.is_err() {
        *slot = None;
    }
    drop(slot);
    let mut answer = found.map_err(|error| {
        if store::is_damaged(&error) {
            indexer::make_again();
        }
        DomainStateError::corrupt_state(format!("Live pages could not be searched: {error}"))
    })?;
    answer["index"] = indexer::status();
    answer["visualBase"] = json!(format!("http://127.0.0.1:{}/visual/", state.metadata.port));
    answer["tookMs"] = json!(started.elapsed().as_secs_f64() * 1000.0);
    Ok(answer)
}
