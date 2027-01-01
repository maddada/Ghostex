//! Sorts what already waited in Finished when this computer got the Review section, once.
//!
//! CDXC:Coordinators 2026-12-24 DECISION:
//! User, with about 25 items in Finished from before the Review section, doesn't want to go through
//! them all: the unread ones that need a look move to Review, by the rule a new one follows
//! (review.rs `settle_why`), and the rest stay under Finished. Unread pages get there by
//! themselves (gx-chat-core `inbox_review::mark`); only whether they show pictures is filled in.

use serde_json::Value;

use crate::domain::DomainRepository;
use crate::server::AppState;

use super::api::{changed, session_of};
use super::review::{pull_requests_of, records_holding, settle_why};
use super::store::{self, NeedsYouRecord, StatusNote};

/// Set once every unread status here was sorted.
const DONE_KEY: &str = "inboxReviewSortedOld";

/// The links of a finished work item's card as its Details list them (`build_done_card`'s first
/// block), and its button's. The note under them may only mention a pull request, so it is left out.
fn links_of(note: &StatusNote) -> Vec<&str> {
    let listed = note
        .details
        .split("\n\n")
        .next()
        .filter(|block| !block.starts_with("Note: "))
        .unwrap_or_default();
    let mut links: Vec<&str> = note
        .action
        .iter()
        .map(|action| action.url.as_str())
        .collect();
    if note.kind == "done" {
        links.extend(
            listed
                .split("](")
                .skip(1)
                .filter_map(|rest| rest.split(')').next()),
        );
    }
    links
}

fn sort(note: &mut StatusNote) -> bool {
    if !note.seen_at.is_empty() || !note.review_why.is_empty() || !note.pull_requests.is_empty() {
        return false;
    }
    // A pull request not read yet moves its card once the links pass knows its state.
    note.pull_requests = pull_requests_of(links_of(note));
    settle_why(note) || !note.pull_requests.is_empty()
}

/// Blocking.
pub(super) fn sort_once(state: &AppState) {
    let Ok(db) = crate::storage::open_gxserver_database(&state.paths) else {
        return;
    };
    let done = db
        .query_row("SELECT 1 FROM metadata WHERE key = ?1", [DONE_KEY], |_| {
            Ok(())
        })
        .is_ok();
    if done {
        return;
    }
    crate::visual_pages::note_pictures_of_unread_pages(&state.paths.root_dir);
    let repository = DomainRepository::new(&db, state.metadata.server_id.as_str());
    let mut failed = false;
    for (project_id, session_id, _) in records_holding(&db, "%\"statuses\"%") {
        let _lock = store::write_lock();
        let Ok(session) = session_of(&repository, &project_id, &session_id) else {
            continue;
        };
        let mut record = NeedsYouRecord::of(&session);
        let moved = record
            .statuses
            .iter_mut()
            .fold(false, |moved, note| sort(note) || moved);
        if !moved {
            continue;
        }
        match store::write(&db, &project_id, &session_id, &record) {
            Ok(_) => changed(state, &db, &repository, &project_id, &session_id, &record),
            Err(_) => failed = true,
        }
    }
    if !failed {
        let _ = db.execute(
            "INSERT INTO metadata (key, value, updatedAt) VALUES (?1, ?2, ?3) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt",
            rusqlite::params![
                DONE_KEY,
                Value::Bool(true).to_string(),
                crate::coordinators::now_iso()
            ],
        );
    }
}
