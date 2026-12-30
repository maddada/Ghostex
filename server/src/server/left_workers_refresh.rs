//! Sends workers' rows again when the coordinator they are shown under changes.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use super::{schedule_presentation_session_delta, AppState};
use crate::coordinators::{main_coordinator_of, read_coordinator, rows_placed_by, SessionKey};
use crate::domain::DomainRepository;
use crate::presentation::effective_lifecycle_state;

/// Whether each coordinator was open and its project's main one when its row was last sent.
pub(crate) type CoordinatorPlaces = Arc<Mutex<HashMap<SessionKey, (bool, bool)>>>;

/// A worker's row names the coordinator it is shown under (coordinators/left_workers.rs), which
/// changes with that coordinator's row and not with its own: when it closes, comes back or becomes
/// the main one, the workers it moves are sent again. Any other change of a coordinator sends
/// nothing more.
pub(super) fn refresh_left_workers(
    state: &AppState,
    repository: &DomainRepository<'_>,
    project_id: &str,
    session_id: &str,
) {
    let db = repository.connection();
    let key = (project_id.to_string(), session_id.to_string());
    let is_coordinator = matches!(read_coordinator(db, &key.0, &key.1), Ok(Some(_)));
    let Ok(session) = repository.get_shared_session(&key.0, &key.1) else {
        return;
    };
    let is_open = is_coordinator
        && session.is_some_and(|session| effective_lifecycle_state(&session) != "stopped");
    let is_main = is_open && main_coordinator_of(db, repository, &key.0).as_ref() == Some(&key);
    {
        let Ok(mut places) = state.coordinator_places.lock() else {
            return;
        };
        // A coordinator deleted with its record is one this map still knows.
        if !is_coordinator && !places.contains_key(&key) {
            return;
        }
        let place = (is_open, is_main);
        if places.insert(key.clone(), place) == Some(place) {
            return;
        }
    }
    let Ok(rows) = rows_placed_by(db, repository, &key) else {
        return;
    };
    for (project_id, session_id) in rows {
        let _ =
            schedule_presentation_session_delta(state, db, repository, &project_id, &session_id);
    }
}
