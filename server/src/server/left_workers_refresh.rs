//! Sends workers' rows again when the coordinator they are shown under changes.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use super::presentation_delta::broadcast_session_delta;
use super::AppState;
use crate::coordinators::{
    is_stored_main, list_coordinators, main_coordinator_of, read_coordinator, rows_placed_by,
    SessionKey,
};
use crate::domain::DomainRepository;
use crate::presentation::effective_lifecycle_state;

/// What a coordinator was when its row was last sent.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct Place {
    open: bool,
    /// Its project's main coordinator on this computer.
    main: bool,
}

#[derive(Default)]
pub(crate) struct Places {
    known: HashMap<SessionKey, Place>,
    /// Coordinators whose change waits, by project, while a close there still closes workers.
    waiting: HashMap<String, BTreeSet<SessionKey>>,
    /// How many closes run in each project.
    closing: HashMap<String, usize>,
}

pub(crate) type CoordinatorPlaces = Arc<Mutex<Places>>;

fn place_of(repository: &DomainRepository<'_>, key: &SessionKey) -> Place {
    let open = matches!(
        repository.get_shared_session(&key.0, &key.1),
        Ok(Some(session)) if effective_lifecycle_state(&session) != "stopped"
            && !crate::session_delete::is_deleted(&key.0, &key.1)
    );
    Place {
        open,
        // The delta that was just built has kept the main one (`main_coordinator_of`).
        main: open && is_stored_main(repository.connection(), key),
    }
}

/// Learns every coordinator's place when gxserver starts, so the first row of each one after a
/// start is not taken for a change.
pub(super) fn remember_places(state: &AppState, repository: &DomainRepository<'_>) {
    let Ok(coordinators) = list_coordinators(repository.connection()) else {
        return;
    };
    let known: Vec<(SessionKey, Place)> = coordinators
        .iter()
        .map(|record| (record.key(), place_of(repository, &record.key())))
        .collect();
    if let Ok(mut places) = state.coordinator_places.lock() {
        places.known.extend(known);
    }
}

/// A worker's row names the coordinator it is shown under (coordinators/left_workers.rs), which
/// changes with that coordinator's row and not with its own: when it closes, comes back or becomes
/// the main one, the workers it moves are sent again. Any other change of a coordinator, and every
/// other session, sends nothing more.
pub(super) fn refresh_left_workers(
    state: &AppState,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
) {
    let db = repository.connection();
    let key = (project_id.to_string(), session_id.to_string());
    let is_coordinator = matches!(read_coordinator(db, &key.0, &key.1), Ok(Some(_)));
    let mut coordinators = {
        let Ok(mut places) = state.coordinator_places.lock() else {
            return;
        };
        // A coordinator deleted with its record is one the map still knows.
        if !is_coordinator && !places.known.contains_key(&key) {
            return;
        }
        if places.closing.contains_key(&key.0) {
            places.waiting.entry(key.0.clone()).or_default().insert(key);
            return;
        }
        places.waiting.remove(&key.0).unwrap_or_default()
    };
    coordinators.insert(key);
    send_moved(state, repository, project_id, coordinators);
}

/// Sends the rows that the changed ones among `coordinators`, all of one project, move.
fn send_moved(
    state: &AppState,
    repository: &DomainRepository<'_>,
    project_id: &str,
    coordinators: BTreeSet<SessionKey>,
) {
    let db = repository.connection();
    let mut rows = BTreeSet::new();
    let mut changed = false;
    for key in &coordinators {
        let place = place_of(repository, key);
        let before = {
            let Ok(mut places) = state.coordinator_places.lock() else {
                return;
            };
            places.known.insert(key.clone(), place)
        };
        if before == Some(place) {
            continue;
        }
        changed = true;
        if !place.open && !matches!(read_coordinator(db, &key.0, &key.1), Ok(Some(_))) {
            // Deleted, or its record moved to the session that replaced it.
            if let Ok(mut places) = state.coordinator_places.lock() {
                places.known.remove(key);
            }
        }
        let opened_or_closed = before.is_none_or(|before| before.open != place.open);
        rows.extend(rows_placed_by(db, repository, key, opened_or_closed).unwrap_or_default());
    }
    if !changed {
        return;
    }
    // The coordinator that is the main one now shows its crown and the workers it took over.
    if let Some(main) = main_coordinator_of(db, repository, project_id) {
        let place = place_of(repository, &main);
        let Ok(mut places) = state.coordinator_places.lock() else {
            return;
        };
        if places.known.insert(main.clone(), place) != Some(place) {
            rows.insert(main);
        }
    }
    // Only these rows' link moved, so nothing else follows from them (`session_change_committed`).
    for (project_id, session_id) in rows {
        let _ = broadcast_session_delta(state, db, repository, &project_id, &session_id);
    }
    state.live_activity.poke();
}

/// Held while a coordinator's close also closes its workers, so none of them is shown under the
/// main coordinator for the moment before it closes. What changed meanwhile is sent once by
/// `finish`; without it, by the project's next change of a coordinator.
pub(super) struct ClosingCoordinator {
    places: CoordinatorPlaces,
    project_id: String,
}

impl ClosingCoordinator {
    pub(super) fn start(state: &AppState, project_id: &str) -> Option<Self> {
        let mut places = state.coordinator_places.lock().ok()?;
        *places.closing.entry(project_id.to_string()).or_default() += 1;
        Some(Self {
            places: Arc::clone(&state.coordinator_places),
            project_id: project_id.to_string(),
        })
    }

    pub(super) fn finish(self, state: &AppState, repository: &DomainRepository<'_>) {
        let project_id = self.project_id.clone();
        drop(self);
        let waiting = {
            let Ok(mut places) = state.coordinator_places.lock() else {
                return;
            };
            if places.closing.contains_key(&project_id) {
                return;
            }
            places.waiting.remove(&project_id).unwrap_or_default()
        };
        send_moved(state, repository, &project_id, waiting);
    }
}

impl Drop for ClosingCoordinator {
    fn drop(&mut self) {
        let Ok(mut places) = self.places.lock() else {
            return;
        };
        if let Some(count) = places.closing.get_mut(&self.project_id) {
            *count -= 1;
            if *count == 0 {
                places.closing.remove(&self.project_id);
            }
        }
    }
}
