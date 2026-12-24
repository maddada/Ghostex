//! What a waiting page asks, for the rule that lets it leave Pings once its question is over
//! (server/src/session_chat_finished_pages.rs, where the user's words are), and the mark it leaves
//! with: `overAt` and `overBecause` on the page's record. A page is marked once: one the reader
//! brought back with Mark as unread waits until they answer it.

use std::{path::Path, sync::Arc};

use serde_json::{json, Value};

use super::{
    draft_carry::record_has_unsent_edits,
    markup::rendered_markup,
    questions::{answered_in, stored_page_questions, PageQuestion},
    store::{edit_record, read_page, read_record_shared, record_created_at},
};

/// A waiting page: its title and questions.
pub(crate) struct PageAsks {
    pub(crate) title: String,
    pub(crate) questions: Arc<Vec<PageQuestion>>,
}

/// Page `id` as it asks, with when it was made (epoch ms). `None` for a page that asks nothing or
/// is settled, one whose question was over before, and one with answers not sent yet.
pub(crate) fn page_asks(gxserver_state_dir: &Path, id: &str) -> Option<(PageAsks, i64)> {
    let record = read_record_shared(gxserver_state_dir, id)?;
    if !may_end(gxserver_state_dir, id, &record) {
        return None;
    }
    let questions = stored_page_questions(gxserver_state_dir, id)?;
    if questions.is_empty() {
        return None;
    }
    let title = record.get("title").and_then(Value::as_str)?.to_string();
    Some((
        PageAsks { title, questions },
        record_created_at(&record)?.timestamp_millis(),
    ))
}

/// The page's markup as the reader sees it, without its scripts.
pub(crate) fn page_markup(gxserver_state_dir: &Path, id: &str) -> Option<String> {
    let html = read_page(gxserver_state_dir, id)?;
    Some(rendered_markup(&String::from_utf8_lossy(&html)).into_owned())
}

fn may_end(gxserver_state_dir: &Path, id: &str, record: &Value) -> bool {
    let set = |key: &str| record.get(key).is_some_and(|value| !value.is_null());
    !answered_in(record)
        && !set("retiredAt")
        && !set("overAt")
        // The agent is changing the page now (Ask for changes): the new version decides.
        && !set("changeRequest")
        && !record_has_unsent_edits(gxserver_state_dir, id, record)
}

/// Marks page `id` over, with why. `false` when it no longer may be: answered, taken back, or
/// holding answers picked in the meantime.
pub(crate) fn note_page_over(gxserver_state_dir: &Path, id: &str, because: &str) -> bool {
    edit_record(gxserver_state_dir, id, |record| {
        if !may_end(gxserver_state_dir, id, record) {
            return false;
        }
        record["overAt"] =
            json!(chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true));
        record["overBecause"] = json!(because);
        true
    })
}
