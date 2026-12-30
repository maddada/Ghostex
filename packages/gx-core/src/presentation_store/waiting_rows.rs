//! Workers no list draws while the coordinator they stand under is closing.

use std::collections::{BTreeMap, BTreeSet};

use ghostex_gx_protocol::{LifecycleState, PresentationSession};

use super::store::{MachinePresentation, PresentationStore};
use crate::change::ChangeSummary;
use crate::keys::{MachineId, SessionKey};

/// How long a worker waits once its coordinator is gone. The server's answer takes far less.
const NEXT_PLACE_MS: u64 = 3_000;

/// Rows that wait, and until when: `None` while the close itself has no answer yet.
type Waiting = BTreeMap<SessionKey, Option<u64>>;

impl PresentationStore {
    /// Whether the lists leave this session out at `now_ms`, and the time it is back at the latest,
    /// if there is one. Its tab and everything else of it stay.
    pub(crate) fn waits_for_place(&self, key: &SessionKey, now_ms: u64) -> Option<Option<u64>> {
        let entry = self.machines.get(&key.machine)?;
        if entry.waiting_rows.is_empty() {
            return None;
        }
        (entry.waiting_rows)
            .get(&(key.project_id.clone(), key.session_id.clone()))
            .copied()
            .filter(|until| until.is_none_or(|until| now_ms < until))
    }

    /// Works out anew which rows wait, and reports the ones that go or come back as changed.
    ///
    /// CDXC:Coordinators 2026-12-31 WHY:
    /// A close hides the coordinator before gxserver has answered. The workers it only stood in for stay open, but which coordinator takes them next is gxserver's to say, and it says so right after the removals; until then they stood loose in the list with the thread mark. They are left out for that moment, together with the rows under them. A new place, no place and a refused close each end it, and so does `NEXT_PLACE_MS` once the coordinator is gone: a worker must never stay out of the list because an answer was lost. A coordinator that is missing for another reason (its project was closed, a fresh snapshot has none) is not waited for.
    /// SEE-ALSO: server/src/server/coordinator_close.rs (`finish_closing` sends the new places), apps/mobile/app/src/inventory/optimistic.ts (the phone's).
    pub(crate) fn settle_waiting_rows(&mut self, changes: &mut ChangeSummary, now_ms: u64) {
        for (machine, entry) in &mut self.machines {
            let reloaded = changes.machines_reloaded.contains(machine);
            entry.stand_ins = entry.stand_ins_now(reloaded, now_ms);
        }
        let waiting = self.rows_under_closing_coordinators();
        for (machine, entry) in &mut self.machines {
            let here: BTreeMap<(String, String), Option<u64>> = waiting
                .iter()
                .filter(|(key, _)| key.machine == *machine)
                .map(|(key, until)| ((key.project_id.clone(), key.session_id.clone()), *until))
                .collect();
            if here == entry.waiting_rows {
                continue;
            }
            let gone = (entry.waiting_rows.keys()).filter(|key| !here.contains_key(*key));
            let new = (here.keys()).filter(|key| !entry.waiting_rows.contains_key(*key));
            for (project_id, session_id) in gone.chain(new) {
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

    fn rows_under_closing_coordinators(&self) -> Waiting {
        let mut waiting = Waiting::new();
        for (machine, entry) in &self.machines {
            let Some(loaded) = entry.loaded() else {
                continue;
            };
            for row in loaded
                .server_sessions()
                .filter(|row| row.coordinator_stands_in)
            {
                if let Some(until) = parent_of(row).and_then(|main| entry.waits_under(main)) {
                    waiting.insert(key_on(machine, row), until);
                }
            }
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
                let key = self.key_of_server_session(
                    &thread.server_id,
                    &thread.project_id,
                    &thread.session_id,
                )?;
                Some((key, None))
            }));
        }
        self.add_rows_below(&mut waiting);
        waiting
    }

    /// Adds the threads and subworkers under `rows`, at any depth.
    fn add_rows_below(&self, rows: &mut Waiting) {
        let mut next: Vec<(SessionKey, Option<u64>)> = rows
            .iter()
            .map(|(key, until)| (key.clone(), *until))
            .collect();
        while let Some((above, until)) = next.pop() {
            let Some(loaded) = self.loaded(&above.machine) else {
                continue;
            };
            let mut below: Vec<SessionKey> = loaded
                .server_sessions()
                .filter(|row| {
                    parent_of(row) == Some((above.project_id.as_str(), above.session_id.as_str()))
                })
                .map(|row| key_on(&above.machine, row))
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
                if !rows.contains_key(&key) {
                    rows.insert(key.clone(), until);
                    next.push((key, until));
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

impl MachinePresentation {
    /// The coordinators its rows name as a stand-in. One that was here, or is only hidden, and is
    /// gone now gets the time until which its workers wait.
    fn stand_ins_now(
        &self,
        reloaded: bool,
        now_ms: u64,
    ) -> BTreeMap<(String, String), Option<u64>> {
        let Some(loaded) = self.loaded() else {
            return BTreeMap::new();
        };
        let named: BTreeSet<(&str, &str)> = loaded
            .server_sessions()
            .filter(|row| row.coordinator_stands_in)
            .filter_map(parent_of)
            .collect();
        let mut stand_ins = BTreeMap::new();
        for (project_id, session_id) in named {
            if loaded.project(project_id).is_none() || self.is_project_hidden(project_id) {
                continue;
            }
            let key = (project_id.to_string(), session_id.to_string());
            let is_here = loaded
                .server_session(project_id, session_id)
                .is_some_and(|main| main.lifecycle_state != LifecycleState::Stopped);
            if is_here {
                stand_ins.insert(key, None);
            } else if let Some(until) = self.stand_ins.get(&key).filter(|_| !reloaded) {
                stand_ins.insert(key, Some(until.unwrap_or(now_ms + NEXT_PLACE_MS)));
            }
        }
        stand_ins
    }

    /// Whether the workers under this stand-in wait, and until when.
    fn waits_under(&self, (project_id, session_id): (&str, &str)) -> Option<Option<u64>> {
        let until = *(self.stand_ins).get(&(project_id.to_string(), session_id.to_string()))?;
        let hidden = (self.overlays.hidden_sessions).contains(project_id, session_id);
        (until.is_some() || hidden).then_some(until)
    }
}

fn key_on(machine: &MachineId, row: &PresentationSession) -> SessionKey {
    SessionKey {
        machine: machine.clone(),
        project_id: row.project_id.clone(),
        session_id: row.session_id.clone(),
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
