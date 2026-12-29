//! The main computer (Settings > Sync) as the sidebar needs it: `mainComputerId` on the home
//! project's presentation row, whose Ghostex AI the one row opens with computers combined
//! (packages/gx-core/src/sidebar_view/chief.rs `ghostex_ai_machine`).

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use ghostex_gx_core::settings_sync::{primary_of, SyncEntry};
use rusqlite::Connection;
use serde_json::{json, Value};

use crate::server::AppState;

use super::store::SyncStore;

/// The pick by database. The stored row holds whole skills, too much to parse for every snapshot,
/// so it is read once and then follows [`note_main_computer`].
fn known() -> &'static Mutex<HashMap<String, Option<String>>> {
    static KNOWN: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
    KNOWN.get_or_init(Default::default)
}

static MAIN_COMPUTER_GEN: AtomicU64 = AtomicU64::new(1);

pub(crate) fn main_computer_generation() -> u64 {
    MAIN_COMPUTER_GEN.load(Ordering::Acquire)
}

fn main_computer_id(db: &Connection) -> Option<String> {
    let path = db.path().unwrap_or_default().to_string();
    let mut known = known().lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(id) = known.get(&path) {
        return id.clone();
    }
    let id = primary_of(&SyncStore::load(db).ok()?.entries).map(|primary| primary.server_id);
    // An unnamed (in-memory) database is a test's own.
    if !path.is_empty() {
        known.insert(path, id.clone());
    }
    id
}

/// Names the main computer on a home project's presentation row.
pub(crate) fn insert_main_computer(row: &mut Value, db: &Connection) {
    if row["isHome"] != true {
        return;
    }
    let id = main_computer_id(db);
    if let (Some(row), Some(id)) = (row.as_object_mut(), id) {
        row.insert("mainComputerId".to_string(), json!(id));
    }
}

/// Takes over the pick a sync step just saved, and tells every open sidebar when it changed.
pub(super) fn note_main_computer(
    state: &AppState,
    db: &Connection,
    entries: &BTreeMap<String, SyncEntry>,
) {
    let id = primary_of(entries).map(|primary| primary.server_id);
    let path = db.path().unwrap_or_default().to_string();
    let before = known()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(path, id.clone());
    if before.is_none_or(|before| before == id) {
        return;
    }
    MAIN_COMPUTER_GEN.fetch_add(1, Ordering::AcqRel);
    let repository = crate::domain::DomainRepository::new(db, &state.metadata.server_id);
    let told = repository.list_projects().and_then(|projects| {
        let homes = projects.iter().filter(|p| crate::chief::is_home_project(p));
        for project in homes.filter_map(|project| project["projectId"].as_str()) {
            crate::server::schedule_presentation_project_delta(
                state,
                db,
                &repository,
                project,
                "projectUpdated",
            )?;
        }
        Ok(())
    });
    if let Err(error) = told {
        eprintln!(
            "The sidebar wasn't told the new main computer: {}",
            error.message
        );
    }
}
