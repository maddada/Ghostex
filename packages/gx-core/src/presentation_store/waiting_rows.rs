//! Workers no list draws while the coordinator they stand under is closing.

use std::collections::BTreeSet;

use ghostex_gx_protocol::{LifecycleState, PresentationSession};

use super::store::PresentationStore;
use crate::change::ChangeSummary;
use crate::keys::SessionKey;

impl PresentationStore {
    /// Whether the lists leave this session out for now. Its tab and everything else of it stay.
    pub(crate) fn waits_for_place(&self, key: &SessionKey) -> bool {
        self.machines.get(&key.machine).is_some_and(|entry| {
            !entry.waiting_rows.is_empty()
                && entry
                    .waiting_rows
                    .contains(&(key.project_id.clone(), key.session_id.clone()))
        })
    }

    /// Works out anew which rows wait, and reports the ones that go or come back as changed.
    ///
    /// CDXC:Coordinators 2026-12-31 WHY:
    /// A close hides the coordinator before gxserver has answered. The workers it only stood in for stay open, but which coordinator takes them next is gxserver's to say, and it says so right after the removals; until then they stood loose in the list with the thread mark. They are left out for that moment, together with the rows under them. Nothing has to end it: a new place, no place and a refused close each change what this reads.
    /// SEE-ALSO: server/src/server/coordinator_close.rs (`finish_closing` sends the new places), apps/mobile/app/src/inventory/optimistic.ts (the phone's).
    pub(crate) fn settle_waiting_rows(&mut self, changes: &mut ChangeSummary) {
        let waiting = self.rows_under_closing_coordinators();
        for (machine, entry) in &mut self.machines {
            let here: BTreeSet<(String, String)> = waiting
                .iter()
                .filter(|key| key.machine == *machine)
                .map(|key| (key.project_id.clone(), key.session_id.clone()))
                .collect();
            if here == entry.waiting_rows {
                continue;
            }
            for (project_id, session_id) in here.symmetric_difference(&entry.waiting_rows) {
                if entry.effective_session(project_id, session_id).is_some() {
                    changes.note_session_changed(SessionKey {
                        machine: machine.clone(),
                        project_id: project_id.clone(),
                        session_id: session_id.clone(),
                    });
                }
            }
            entry.waiting_rows = here;
        }
    }

    fn rows_under_closing_coordinators(&self) -> BTreeSet<SessionKey> {
        let mut waiting = BTreeSet::new();
        for (machine, entry) in &self.machines {
            let Some(loaded) = entry.loaded() else {
                continue;
            };
            waiting.extend(
                loaded
                    .server_sessions()
                    .filter(|row| row.coordinator_stands_in)
                    .filter(|row| {
                        parent_of(row).is_some_and(|(project_id, session_id)| {
                            !entry
                                .effective_session(project_id, session_id)
                                .is_some_and(|main| main.lifecycle_state != LifecycleState::Stopped)
                        })
                    })
                    .map(|row| SessionKey {
                        machine: machine.clone(),
                        project_id: row.project_id.clone(),
                        session_id: row.session_id.clone(),
                    }),
            );
            let hidden = &entry.overlays.hidden_sessions;
            let closing: Vec<&PresentationSession> = hidden
                .iter()
                .filter_map(|(project_id, session_id, _)| {
                    loaded.server_session(project_id, session_id)
                })
                .filter(|session| session.coordinator_remote_threads.is_some())
                .collect();
            // On another computer only the coordinators know: another one may list it already.
            let left_away = closing
                .iter()
                .flat_map(|coordinator| coordinator.coordinator_remote_threads.iter().flatten())
                .filter(|thread| thread.coordinator_stands_in)
                .filter(|thread| {
                    !loaded.server_sessions().any(|other| {
                        !hidden.contains(&other.project_id, &other.session_id)
                            && other
                                .coordinator_remote_threads
                                .iter()
                                .flatten()
                                .any(|listed| {
                                    listed.server_id == thread.server_id
                                        && listed.project_id == thread.project_id
                                        && listed.session_id == thread.session_id
                                })
                    })
                });
            waiting.extend(left_away.filter_map(|thread| {
                self.key_of_server_session(
                    &thread.server_id,
                    &thread.project_id,
                    &thread.session_id,
                )
            }));
        }
        self.add_rows_below(&mut waiting);
        waiting
    }

    /// Adds the threads and subworkers under `rows`, at any depth.
    fn add_rows_below(&self, rows: &mut BTreeSet<SessionKey>) {
        let mut next: Vec<SessionKey> = rows.iter().cloned().collect();
        while let Some(above) = next.pop() {
            let Some(loaded) = self.loaded(&above.machine) else {
                continue;
            };
            let mut below: Vec<SessionKey> = loaded
                .server_sessions()
                .filter(|row| {
                    parent_of(row) == Some((above.project_id.as_str(), above.session_id.as_str()))
                })
                .map(|row| SessionKey {
                    machine: above.machine.clone(),
                    project_id: row.project_id.clone(),
                    session_id: row.session_id.clone(),
                })
                .collect();
            let away = loaded
                .server_session(&above.project_id, &above.session_id)
                .and_then(|row| row.coordinator_remote_threads.as_ref());
            below.extend(away.into_iter().flatten().filter_map(|thread| {
                self.key_of_server_session(
                    &thread.server_id,
                    &thread.project_id,
                    &thread.session_id,
                )
            }));
            for key in below {
                if rows.insert(key.clone()) {
                    next.push(key);
                }
            }
        }
    }

    fn key_of_server_session(
        &self,
        server_id: &str,
        project_id: &str,
        session_id: &str,
    ) -> Option<SessionKey> {
        Some(SessionKey {
            machine: self.machine_for_server_session(server_id, project_id, session_id)?,
            project_id: project_id.to_string(),
            session_id: session_id.to_string(),
        })
    }
}

/// The session a row is nested under (`sidebar_view::rows::resolve_coordinator_parent`).
fn parent_of(row: &PresentationSession) -> Option<(&str, &str)> {
    let coordinator = row
        .coordinator_project_id
        .as_deref()
        .zip(row.coordinator_session_id.as_deref());
    coordinator.or_else(|| {
        row.lead_project_id
            .as_deref()
            .zip(row.lead_session_id.as_deref())
    })
}
