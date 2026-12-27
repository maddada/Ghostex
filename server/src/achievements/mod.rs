//! What the user has done in Ghostex so far: the achievements, how far each is, and when it was
//! earned. The sidebar's Getting started card and the Achievements page both read this one count.
//!
//! CDXC:Achievements 2026-12-27 DECISION:
//! User: "we need to show a checklist for getting started with ghostex ... start a coordinator
//! thread -> ask agent for live page -> open live page from inbox -> reply to the live page -> ask
//! for changes on live page -> get first review in your inbox / then we unlock these: 10 worker
//! threads, cloud machine, launch a different provider worker from a different coordinator
//! provider". Those nine count what was done before this version too (Q3170, "The list, with their
//! steps already ticked"); an achievement with `past: None` starts at zero for everyone.
//!
//! CDXC:Achievements 2026-12-27 DECISION:
//! User (Q3169 page): "let's have anonymous stats on PostHog about this getting started and
//! achievements so we can track how people are using ghostex". One event when an achievement is
//! earned (never for one from the past) and one for what is done with the card
//! (telemetry/taxonomy.rs); both hold only ids from the closed tables here.
//!
//! - `catalog`: the table of achievements. A new one is a row there.
//! - `store`: the counts in SQLite.
//! - `past`: what was done before the first count.
//! - `endpoint`: `/api/achievements`.

mod catalog;
mod endpoint;
mod past;
mod store;

pub use catalog::{ACHIEVEMENT_IDS, GETTING_STARTED_ACTIONS};
pub(crate) use endpoint::{handle_achievements_http, ACHIEVEMENTS_ENDPOINT};
pub(crate) use store::earned_ids;

use std::sync::Arc;

use crate::server::AppState;

/// Counts one more `id` in the background, for what no table remembers. Never fails and never
/// holds up the caller: a missed count is not worth an error where a page is opened or answered.
pub(crate) fn note(state: &AppState, id: &'static str) {
    // Called from places that also run without a runtime (one-shot verbs).
    if store::settled(id) || tokio::runtime::Handle::try_current().is_err() {
        return;
    }
    let paths = state.paths.clone();
    tokio::task::spawn_blocking(move || {
        let Ok(db) = crate::storage::open_gxserver_database(&paths) else {
            return;
        };
        if let Err(error) = store::note(&db, &paths, id) {
            eprintln!("[achievements] could not count {id}: {error}");
        }
    });
}

/// Counts again in the background, for what the tables do remember.
pub(crate) fn refresh(state: &Arc<AppState>) {
    let paths = state.paths.clone();
    tokio::task::spawn_blocking(move || {
        if let Ok(db) = crate::storage::open_gxserver_database(&paths) {
            let _ = store::count(&db, &paths);
        }
    });
}
